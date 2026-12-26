use crate::{file_ops::Row, model::{key, Workspace}, AppResult};
use std::{
    collections::{HashMap, HashSet}, mem::size_of, os::windows::{io::AsRawHandle, process::CommandExt},
    path::Path, process::{Child, Command}, time::Instant,
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WAIT_OBJECT_0},
        Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, EqualRgn, GetWindowRgn, SetWindowRgn, HRGN, RGN_DIFF, RGN_ERROR},
        System::{Com::{CoCreateInstance, IBindCtx, CLSCTX_ALL, CLSCTX_INPROC_SERVER}, Threading::*},
        UI::{
            Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Children, UIA_ListItemControlTypeId},
            Input::{KeyboardAndMouse::GetDoubleClickTime, *},
            Shell::{IShellItem, IVirtualDesktopManager, SHCreateItemFromParsingName, VirtualDesktopManager, SIGDN_NORMALDISPLAY},
            WindowsAndMessaging::*,
        },
    },
};

const MARK: PCWSTR = w!("RustDesktopOrganizer.MaskOwner.v3");

unsafe fn icon_list() -> Option<HWND> {
    for class in [w!("Progman"), w!("WorkerW")] {
        let mut prev = None;
        while let Ok(host) = FindWindowExW(None, prev, class, PCWSTR::null()) {
            prev = Some(host);
            if let Ok(view) = FindWindowExW(Some(host), None, w!("SHELLDLL_DefView"), PCWSTR::null()) {
                if let Ok(list) = FindWindowExW(Some(view), None, w!("SysListView32"), PCWSTR::null()) { return Some(list); }
            }
        }
    }
    None
}

pub fn available() -> bool { unsafe { icon_list().is_some() } }

pub fn is_surface(point: POINT) -> bool {
    unsafe {
        let hwnd = WindowFromPoint(point);
        let Some(list) = icon_list() else { return false };
        if hwnd == list { return true; }
        let Ok(view) = GetParent(list) else { return false };
        hwnd == view || GetParent(view).ok() == Some(hwnd)
    }
}

// 保留顶层窗口的 OLE 和键盘能力，在 Explorer 的桌面宿主上方、普通应用下方定位。
pub fn anchor(hwnd: HWND) -> Option<HWND> {
    unsafe {
        let Some(list) = icon_list() else { return Some(HWND_BOTTOM) };
        let root = GetAncestor(list, GA_ROOT);
        if root.is_invalid() { return Some(HWND_BOTTOM); }
        let previous = GetWindow(root, GW_HWNDPREV).unwrap_or(HWND_BOTTOM);
        (previous != hwnd).then_some(previous)
    }
}

pub fn listen(hwnd: HWND, enabled: bool) -> windows::core::Result<()> {
    let request = RAWINPUTDEVICE {
        usUsagePage: 1, usUsage: 2,
        dwFlags: if enabled { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
        hwndTarget: if enabled { hwnd } else { HWND::default() },
    };
    unsafe { RegisterRawInputDevices(&[request], size_of::<RAWINPUTDEVICE>() as u32) }
}

// 只保留桌面区域的左键按下事件。其他窗口和键盘不参与双击判断。
pub unsafe fn click(lparam: LPARAM) -> Option<POINT> {
    let mut input = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let handle = HRAWINPUT(lparam.0 as _);
    if GetRawInputData(handle, RID_INPUT, Some((&mut input as *mut RAWINPUT).cast()), &mut size, size_of::<RAWINPUTHEADER>() as u32) == u32::MAX {
        return None;
    }
    if input.header.dwType != RIM_TYPEMOUSE.0 || input.data.mouse.Anonymous.Anonymous.usButtonFlags as u32 & RI_MOUSE_LEFT_BUTTON_DOWN == 0 {
        return None;
    }
    let mut pos = POINT::default();
    GetCursorPos(&mut pos).ok()?;
    is_surface(pos).then_some(pos)
}

fn automation() -> windows::core::Result<IUIAutomation> {
    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
}

#[derive(Default)]
pub struct DoubleClick(Option<(Instant, POINT)>);

impl DoubleClick {
    pub fn hit(&mut self, point: POINT) -> bool {
        unsafe {
            let now = Instant::now();
            let twice = self.0.take().is_some_and(|(t, prev)| {
                now.duration_since(t).as_millis() <= GetDoubleClickTime() as u128
                    && (point.x - prev.x).abs() <= GetSystemMetrics(SM_CXDOUBLECLK)
                    && (point.y - prev.y).abs() <= GetSystemMetrics(SM_CYDOUBLECLK)
            });
            if !twice { self.0 = Some((now, point)); return false; }
            let Ok(element) = automation().and_then(|a| a.ElementFromPoint(point)) else { return false };
            element.CurrentControlType().is_ok_and(|kind| kind != UIA_ListItemControlTypeId) && is_surface(point)
        }
    }
}

fn display_name(row: &Row) -> String {
    unsafe {
        let item: windows::core::Result<IShellItem> = SHCreateItemFromParsingName(&HSTRING::from(&row.path), None::<&IBindCtx>);
        if let Ok(buf) = item.and_then(|v| v.GetDisplayName(SIGDN_NORMALDISPLAY)) {
            let text = buf.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(buf.0.cast()));
            if !text.is_empty() { return text.to_lowercase(); }
        }
    }
    row.name.to_lowercase()
}

type Area = (i32, i32, i32, i32);

struct Region(HRGN);

impl Region {
    fn rect((l, t, r, b): Area) -> AppResult<Self> {
        let region = unsafe { CreateRectRgn(l, t, r, b) };
        if region.is_invalid() { return Err("无法创建桌面图标区域".into()); }
        Ok(Self(region))
    }

    fn build(areas: &[Area]) -> AppResult<Self> {
        let (bounds, holes) = areas.split_last().ok_or("缺少桌面范围")?;
        let result = Self::rect(*bounds)?;
        for &hole in holes {
            let cut = Self::rect(hole)?;
            if unsafe { CombineRgn(Some(result.0), Some(result.0), Some(cut.0), RGN_DIFF) } == RGN_ERROR {
                return Err("无法生成桌面图标区域".into());
            }
        }
        Ok(result)
    }

    fn current(list: HWND) -> AppResult<Option<Self>> {
        let region = Self::rect((0, 0, 0, 0))?;
        Ok((unsafe { GetWindowRgn(list, region.0) } != RGN_ERROR).then_some(region))
    }
}

impl Drop for Region {
    fn drop(&mut self) { unsafe { let _ = DeleteObject(self.0.into()); } }
}

fn mask_path(pid: u32) -> std::path::PathBuf { crate::config::local_dir().join(format!("icon-region-{pid}.json")) }

unsafe fn restore(list: HWND, pid: u32) {
    if GetPropW(list, MARK).0 as usize == pid as usize && pid != 0 {
        // 写入后若有第三方接管同一窗口，不能把对方的裁剪区域一并移除。
        let file = mask_path(pid);
        let Ok(actual) = Region::current(list) else { return };
        if let Some(actual) = actual {
            let ours = crate::config::read::<Vec<Vec<Area>>>(&file).is_ok_and(|versions| {
                versions.iter().any(|areas| Region::build(areas).is_ok_and(|expected| EqualRgn(actual.0, expected.0).as_bool()))
            });
            if ours && SetWindowRgn(list, None, true) == 0 { return; }
        }
        let _ = RemovePropW(list, MARK);
        let _ = std::fs::remove_file(file);
    }
}

fn shutdown_event(pid: u32) -> windows::core::Result<HANDLE> {
    let name = HSTRING::from(format!(r"Local\RustDesktopOrganizer.ReleaseIcons.{pid}"));
    unsafe { CreateEventW(None, true, false, &name) }
}

pub fn watchdog(pid: u32) {
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let waited = if let Ok(stop) = shutdown_event(pid) {
                let result = WaitForMultipleObjects(&[handle, stop], false, INFINITE);
                let _ = CloseHandle(stop);
                result
            } else { WaitForSingleObject(handle, INFINITE) };
            let _ = CloseHandle(handle);
            if waited != WAIT_OBJECT_0 { return; }
        }
        if let Some(list) = icon_list() { restore(list, pid); }
    }
}

#[derive(Default)]
pub struct Mask {
    list: Option<HWND>,
    keeper: Option<Child>,
    last: Vec<Area>,
}

impl Mask {
    // 更新器需要替换主程序和同一 EXE 启动的图标守护进程。先恢复图标，再让助手正常结束。
    pub fn prepare_update(&mut self) -> AppResult {
        self.clear();
        let Some(child) = self.keeper.as_mut() else { return Ok(()) };
        let pid = std::process::id();
        if unsafe { icon_list().is_some_and(|list| GetPropW(list, MARK).0 as usize == pid as usize) } {
            return Err("原始桌面图标尚未恢复，已暂停更新".into());
        }
        if child.try_wait()?.is_none() {
            let event = shutdown_event(pid)?;
            unsafe {
                let sent = SetEvent(event);
                let result = WaitForSingleObject(HANDLE(child.as_raw_handle()), 3000);
                let _ = CloseHandle(event);
                sent?;
                if result != WAIT_OBJECT_0 { return Err("图标恢复助手暂时无法退出，请稍后重试".into()); }
            }
        }
        self.keeper = None;
        Ok(())
    }

    pub fn clear(&mut self) {
        if let Some(list) = self.list.take() { unsafe { restore(list, std::process::id()); } }
        self.last.clear();
    }

    // Explorer 只临时裁掉能唯一对应到文件的图标。已有的第三方窗口区域保持不动。
    pub fn refresh(&mut self, space: &Workspace, desktop: &[Row]) -> AppResult {
        let managed: HashSet<_> = space.panels.iter().filter(|p| p.virtual_files() && !p.hidden)
            .flat_map(|p| p.items.iter().map(|v| key(&v.path))).collect();
        if !desktop.iter().any(|row| managed.contains(&key(&row.path))) { self.clear(); return Ok(()); }
        let mut names = HashMap::<String, Option<bool>>::new();
        for item in desktop {
            let present = managed.contains(&key(&item.path));
            let mut labels = HashSet::from([display_name(item), item.name.to_lowercase()]);
            if item.extension == "lnk" || item.extension == "url" {
                if let Some(stem) = Path::new(&item.name).file_stem() { labels.insert(stem.to_string_lossy().to_lowercase()); }
            }
            for label in labels { names.entry(label).and_modify(|v| *v = None).or_insert(Some(present)); }
        }
        unsafe {
            let list = icon_list().ok_or("暂时无法访问桌面图标")?;
            if self.list != Some(list) { self.clear(); }
            let mut bounds = RECT::default();
            GetWindowRect(list, &mut bounds)?;
            let automation = automation()?;
            let children = automation.ElementFromHandle(list)?.FindAll(TreeScope_Children, &automation.CreateTrueCondition()?)?;
            let mut holes = Vec::new();
            let mut labels = HashMap::<String, Vec<RECT>>::new();
            for i in 0..children.Length()? {
                let item = children.GetElement(i)?;
                if item.CurrentControlType()? != UIA_ListItemControlTypeId { continue; }
                let name = item.CurrentName()?.to_string().to_lowercase();
                if names.get(&name) == Some(&Some(true)) { labels.entry(name).or_default().push(item.CurrentBoundingRectangle()?); }
            }
            let width = bounds.right - bounds.left;
            let height = bounds.bottom - bounds.top;
            for rect in labels.values().filter(|v| v.len() == 1).map(|v| v[0]) {
                let (l, t) = (rect.left.max(bounds.left), rect.top.max(bounds.top));
                let (r, b) = (rect.right.min(bounds.right), rect.bottom.min(bounds.bottom));
                if r <= l || b <= t || r - l > 768 || b - t > 768 { continue; }
                holes.push((l - bounds.left, t - bounds.top, r - bounds.left, b - bounds.top));
            }
            if holes.is_empty() { self.clear(); return Ok(()); }
            holes.sort_unstable();
            holes.push((0, 0, width, height));
            let pid = std::process::id();
            let owner = GetPropW(list, MARK).0 as usize;
            if let Some(region) = Region::current(list)? {
                if owner != pid as usize || self.last.is_empty() || !EqualRgn(region.0, Region::build(&self.last)?.0).as_bool() {
                    return Err("检测到其他工具已管理桌面区域，原图标保持可见".into());
                }
            } else if owner != 0 && owner != pid as usize {
                return Err("桌面图标正在由其他进程管理".into());
            }
            if !self.keeper.as_mut().is_some_and(|p| p.try_wait().ok() == Some(None)) {
                self.keeper = Some(Command::new(std::env::current_exe()?).arg("--recover-icons").arg(pid.to_string())
                    .creation_flags(CREATE_NO_WINDOW.0).spawn()?);
            }
            if self.last == holes && owner == pid as usize && Region::current(list)?.is_some() { return Ok(()); }
            let region = Region::build(&holes)?;
            // 先记录前后两个区域，覆盖写日志到提交窗口之间的崩溃间隙。
            crate::config::write(&mask_path(pid), &[&self.last, &holes])?;
            if SetPropW(list, MARK, Some(HANDLE(pid as usize as _))).is_err() || SetWindowRgn(list, Some(region.0), true) == 0 {
                restore(list, pid);
                return Err("系统未允许裁剪桌面图标，原图标保持可见".into());
            }
            std::mem::forget(region); // SetWindowRgn 成功后由 Windows 持有句柄。
            self.list = Some(list);
            self.last = holes;
        }
        Ok(())
    }
}

impl Drop for Mask {
    fn drop(&mut self) { self.clear(); }
}

pub fn on_current(window: HWND) -> Option<bool> {
    unsafe {
        let manager: IVirtualDesktopManager = CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok()?;
        Some(manager.IsWindowOnCurrentVirtualDesktop(window).ok()?.as_bool())
    }
}

pub fn virtual_id() -> Option<String> {
    unsafe {
        let manager: IVirtualDesktopManager = CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok()?;
        let window = GetForegroundWindow();
        if window.is_invalid() || !manager.IsWindowOnCurrentVirtualDesktop(window).ok()?.as_bool() { return None; }
        let id = manager.GetWindowDesktopId(window).ok()?;
        if id == windows::core::GUID::zeroed() { return None; }
        Some(format!("{id:?}"))
    }
}
