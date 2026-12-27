use super::{icon_list, Area};
use crate::{model::key, shell::{item_path, take, Pidl}, AppResult};
use std::{collections::{HashMap, HashSet}, path::Path, sync::mpsc, thread, time::{Duration, Instant}};
use windows::{
    core::Interface,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        System::{Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, IServiceProvider, CLSCTX_ALL, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED}, Variant::VARIANT},
        UI::{
            Accessibility::{AutomationElementMode_None, CUIAutomation8, HWINEVENTHOOK, IUIAutomation2, SetWinEventHook, TreeScope_Children,
                TreeScope_Element, UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId, UIA_ListItemControlTypeId,
                UIA_NamePropertyId, UnhookWinEvent},
            Shell::{IFolderView, IFolderView2, IShellBrowser, IShellFolder, IShellItem, IShellWindows, SHCreateItemWithParent,
                ShellWindows, CSIDL_DESKTOP, FVM_ICON, SID_STopLevelBrowser, SIGDN_NORMALDISPLAY, SVGIO_ALLVIEW, SWC_DESKTOP, SWFO_NEEDDISPATCH},
            WindowsAndMessaging::*,
        },
    },
};

// 只跨线程传递窗口标识和数值。结果返回时重新检查宿主、尺寸和桌面原点。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Surface {
    handle: usize,
    process: u32,
    thread: u32,
    pub bounds: Area,
    origin: (i32, i32),
    pub visible: bool,
}

impl Surface {
    pub fn current() -> AppResult<Self> {
        unsafe {
            let list = icon_list().ok_or("暂时无法访问桌面图标")?;
            let mut process = 0;
            let thread = GetWindowThreadProcessId(list, Some(&mut process));
            let mut rect = RECT::default();
            let mut origin = POINT::default();
            GetWindowRect(list, &mut rect)?;
            if process == 0 || thread == 0 || !ClientToScreen(list, &mut origin).as_bool() {
                return Err("桌面视图正在切换".into());
            }
            let bounds = (rect.left, rect.top, rect.right, rect.bottom);
            let visible = IsWindowVisible(list).as_bool() && rect.right > rect.left && rect.bottom > rect.top;
            Ok(Self { handle: list.0 as usize, process, thread, bounds, origin: (origin.x, origin.y), visible })
        }
    }

    pub fn list(self) -> HWND { HWND(self.handle as _) }
}

struct Icon {
    point: (i32, i32),
    target: Option<(String, String)>,
}

// 从同一个桌面视图取得相对 PIDL、文件路径和位置。快捷方式使用自身路径，不解析链接目标。
fn shell_icons(surface: Surface, wanted: &HashSet<String>) -> AppResult<Vec<Icon>> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let mut handle = 0;
        let desktop = windows.FindWindowSW(&VARIANT::from(CSIDL_DESKTOP as i32), &VARIANT::default(),
            SWC_DESKTOP, &mut handle, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = desktop.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let host = view.GetWindow()?;
        if host != surface.list() && !IsChild(host, surface.list()).as_bool() { return Err("桌面视图已更换".into()); }
        let folder_view: IFolderView = view.cast()?;
        let folder: IShellFolder = folder_view.GetFolder()?;
        // 图标视图取图标内部的点，避免缩放取整或图文留白让左上角恰好落到边界之外。
        let (mut mode, mut size) = (FVM_ICON, 0);
        let inset = match folder_view.cast::<IFolderView2>() {
            Ok(v) if v.GetViewModeAndIconSize(&mut mode, &mut size).is_ok() && mode == FVM_ICON => size.max(0) / 2,
            _ => 0,
        };
        let count = folder_view.ItemCount(SVGIO_ALLVIEW)?;
        let mut icons = Vec::new();
        for index in 0..count {
            let pidl = Pidl(folder_view.Item(index)?);
            if pidl.0.is_null() { return Err("桌面项目正在变化".into()); }
            let Ok(pos) = folder_view.GetItemPosition(pidl.0) else { continue };
            let x = pos.x.saturating_add(surface.origin.0).saturating_add(inset);
            let y = pos.y.saturating_add(surface.origin.1).saturating_add(inset);
            // 回收站等虚拟对象没有文件系统路径，仍保留它们的位置用于排除冲突。
            let item: windows::core::Result<IShellItem> = SHCreateItemWithParent(None, &folder, pidl.0);
            let target = item.ok().and_then(|item| {
                let path = key(&item_path(&item).ok()?);
                if !wanted.contains(&path) { return None; }
                let label = take(item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?);
                Some((path, label.to_lowercase()))
            });
            icons.push(Icon { point: (x, y), target });
        }
        if count != folder_view.ItemCount(SVGIO_ALLVIEW)? { return Err("桌面项目正在变化".into()); }
        Ok(icons)
    }
}

struct Tile {
    rect: Area,
    label: String,
}

// Shell 提供位置，UI Automation 提供图文实际边界。一次取回属性，避免逐项跨进程查询。
fn rectangles(list: HWND) -> AppResult<Vec<Tile>> {
    unsafe {
        let client: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        client.SetConnectionTimeout(1500)?;
        client.SetTransactionTimeout(2000)?;
        let cache = client.CreateCacheRequest()?;
        cache.SetTreeScope(TreeScope_Element)?;
        cache.SetAutomationElementMode(AutomationElementMode_None)?;
        for property in [UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_NamePropertyId] {
            cache.AddProperty(property)?;
        }
        let children = client.ElementFromHandle(list)?.FindAllBuildCache(TreeScope_Children, &client.CreateTrueCondition()?, &cache)?;
        let mut tiles = Vec::new();
        for index in 0..children.Length()? {
            let child = children.GetElement(index)?;
            if child.CachedControlType()? != UIA_ListItemControlTypeId { continue; }
            let r = child.CachedBoundingRectangle()?;
            if r.right <= r.left || r.bottom <= r.top { continue; }
            let rect = (r.left, r.top, r.right, r.bottom);
            tiles.push(Tile { rect, label: child.CachedName()?.to_string().to_lowercase() });
        }
        tiles.sort_unstable_by_key(|tile| tile.rect.0);
        Ok(tiles)
    }
}

fn same_label(path: &str, shell: &str, visible: &str) -> bool {
    if shell == visible { return true; }
    // Explorer 的“显示扩展名”设置不一定同时反映在 Shell 和辅助功能名称中。
    let path = Path::new(path);
    let file = path.file_name().and_then(|s| s.to_str());
    let stem = path.file_stem().and_then(|s| s.to_str());
    (file == Some(shell) && stem == Some(visible)) || (file == Some(visible) && stem == Some(shell))
}

// 不依赖 Shell 与 UIA 的枚举顺序。先按空间位置确定唯一归属，再用显示名排除采样期间换位的图标。
fn match_icons(surface: Surface, mut icons: Vec<Icon>, tiles: Vec<Tile>) -> Vec<Area> {
    icons.sort_unstable_by_key(|icon| icon.point.0);
    let mut paths = HashMap::new();
    for (path, _) in icons.iter().filter_map(|icon| icon.target.as_ref()) {
        *paths.entry(path.as_str()).or_insert(0usize) += 1;
    }
    let mut overlap = vec![false; tiles.len()];
    for (i, tile) in tiles.iter().enumerate() {
        let (_, top, right, bottom) = tile.rect;
        for (j, other) in tiles.iter().enumerate().skip(i + 1) {
            if other.rect.0 >= right { break; }
            if top < other.rect.3 && other.rect.1 < bottom { overlap[i] = true; overlap[j] = true; }
        }
    }

    let (left, top, right, bottom) = surface.bounds;
    let mut holes = Vec::new();
    for (i, Tile { rect: (l, t, r, b), label }) in tiles.into_iter().enumerate() {
        if overlap[i] || label.is_empty() || r.saturating_sub(l) > 768 || b.saturating_sub(t) > 768 { continue; }
        let first = icons.partition_point(|icon| icon.point.0 < l);
        let mut inside = icons[first..].iter().take_while(|icon| icon.point.0 < r)
            .filter(|icon| (t..b).contains(&icon.point.1));
        let Some(icon) = inside.next() else { continue };
        let Some((path, name)) = &icon.target else { continue };
        if inside.next().is_some() || paths.get(path.as_str()) != Some(&1) || !same_label(path, name, &label) { continue; }
        let (l, t, r, b) = (l.max(left), t.max(top), r.min(right), b.min(bottom));
        if l < r && t < b { holes.push((l - left, t - top, r - left, b - top)); }
    }
    holes.sort_unstable();
    holes
}

fn measure(surface: Surface, wanted: &HashSet<String>) -> AppResult<Vec<Area>> {
    let icons = shell_icons(surface, wanted)?;
    let tiles = rectangles(surface.list())?;
    Ok(match_icons(surface, icons, tiles))
}

// 钩子只绑定图标列表所属的 Explorer 线程。回调只入队，避免在系统回调中查询 COM 或更改窗口。
unsafe extern "system" fn layout_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    let item_change = object == OBJID_CLIENT.0;
    let view_change = object == OBJID_WINDOW.0 && matches!(event, EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE | EVENT_OBJECT_SHOW);
    if item_change || view_change { crate::window::emit(crate::window::Event::IconLayout(hwnd)); }
}

pub(super) struct Watch {
    pub surface: Surface,
    hooks: [HWINEVENTHOOK; 2],
}

impl Watch {
    pub fn new(surface: Surface) -> Self {
        let hook = |first, last| unsafe {
            SetWinEventHook(first, last, None, Some(layout_event), surface.process, surface.thread,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
        };
        // 跳过选中、焦点和悬停变化，避免每次单击都重新读取整个桌面。
        let hooks = [hook(EVENT_OBJECT_CREATE, EVENT_OBJECT_REORDER), hook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE)];
        Self { surface, hooks }
    }

    pub fn connected(&self) -> bool { self.hooks.iter().all(|hook| !hook.is_invalid()) }

    pub fn audit_interval(&self) -> Duration {
        if self.connected() { Duration::from_secs(30) } else { Duration::from_secs(3) }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for hook in self.hooks {
            if !hook.is_invalid() { unsafe { let _ = UnhookWinEvent(hook); } }
        }
    }
}

type Measurement = Result<Vec<Area>, String>;

// 一次只读取一份快照。读取期间收到的多条变更由主线程合并成下一次请求。
pub(super) struct Probe {
    pub surface: Surface,
    pub started: Instant,
    pub obsolete: bool,
    result: mpsc::Receiver<Measurement>,
}

impl Probe {
    pub fn start(surface: Surface, paths: &HashSet<String>) -> AppResult<Self> {
        let wanted = paths.clone();
        let (send, result) = mpsc::sync_channel(1);
        thread::Builder::new().name("desktop-icons".into()).spawn(move || {
            let reading = match unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
                Ok(()) => {
                    let result = measure(surface, &wanted).map_err(|err| err.to_string());
                    unsafe { CoUninitialize(); }
                    result
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = send.send(reading);
        })?;
        Ok(Self { surface, started: Instant::now(), obsolete: false, result })
    }

    pub fn poll(&self) -> Option<Measurement> {
        match self.result.try_recv() {
            Ok(reading) => Some(reading),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("桌面图标读取已中断".into())),
        }
    }
}
