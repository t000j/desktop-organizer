mod icons;

use crate::{file_ops::Row, model::{key, Workspace}, AppResult};
use icons::{Probe, Surface, Watch};
use std::{
    collections::HashSet, mem::size_of, os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command}, time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, WAIT_OBJECT_0},
        Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, EqualRgn, GetWindowRgn, SetWindowRgn, HRGN, RGN_DIFF, RGN_ERROR},
        System::{Com::{CoCreateInstance, CLSCTX_ALL, CLSCTX_INPROC_SERVER}, Threading::*},
        UI::{
            Accessibility::{CUIAutomation, IUIAutomation, UIA_ListControlTypeId},
            Input::{KeyboardAndMouse::GetDoubleClickTime, *},
            Shell::{IVirtualDesktopManager, VirtualDesktopManager},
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

fn surface() -> Option<HWND> {
    let root = unsafe { GetAncestor(icon_list()?, GA_ROOT) };
    (!root.is_invalid()).then_some(root)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DesktopLayer {
    root: HWND,
    focused: bool,
    below: Option<HWND>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LayerUpdate { Keep, Position, Repaint }

impl DesktopLayer {
    pub fn current(foreground: HWND) -> Option<Self> {
        let root = surface()?;
        // Win+D 的动画可能晚于前台切换。跟踪桌面下方的相邻窗口，不遍历其他应用。
        let below = unsafe { GetWindow(root, GW_HWNDNEXT).ok() };
        let focused = foreground == root || foreground == unsafe { GetShellWindow() };
        Some(Self { root, focused, below })
    }

    pub fn entered(self, previous: Option<Self>) -> bool {
        self.focused && !previous.is_some_and(|old| old.focused && old.root == self.root)
    }

    pub fn update(self, previous: Option<Self>, active: bool, invisible: bool) -> LayerUpdate {
        if invisible { return LayerUpdate::Repaint; }
        if active || previous == Some(self) { return LayerUpdate::Keep; }
        if self.entered(previous) { return LayerUpdate::Repaint; }
        LayerUpdate::Position
    }
}

// Win+D 有时把桌面宿主移到普通窗口的最前面。此时不能把分区送到它背后，也不能跟随置顶窗口。
pub fn anchor(hwnd: HWND) -> Option<HWND> {
    unsafe {
        let Some(root) = surface() else { return Some(HWND_BOTTOM) };
        let Ok(previous) = GetWindow(root, GW_HWNDPREV) else { return Some(HWND_TOP) };
        if previous == hwnd { return None; }
        if GetWindowLongW(previous, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 { return Some(HWND_TOP); }
        Some(previous)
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
            // 桌面图标内的文本、图片子元素也会收到双击，只有列表本身才是空白。
            element.CurrentControlType().is_ok_and(|kind| kind == UIA_ListControlTypeId) && is_surface(point)
        }
    }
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

unsafe fn restore(list: HWND, pid: u32, last: &[Area]) {
    if GetPropW(list, MARK).0 as usize == pid as usize && pid != 0 {
        // 写入后若有第三方接管同一窗口，不能把对方的裁剪区域一并移除。
        let file = mask_path(pid);
        let Ok(actual) = Region::current(list) else { return };
        if let Some(actual) = actual {
            let matches = |areas: &[Area]| Region::build(areas).is_ok_and(|expected| EqualRgn(actual.0, expected.0).as_bool());
            let ours = if last.is_empty() {
                crate::config::read::<Vec<Vec<Area>>>(&file).is_ok_and(|versions| versions.iter().any(|areas| matches(areas)))
            } else { matches(last) };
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
        if let Some(list) = icon_list() { restore(list, pid, &[]); }
    }
}

#[derive(Default)]
pub struct Mask {
    list: Option<HWND>,
    keeper: Option<Child>,
    last: Vec<Area>,
    wanted: HashSet<String>,
    watch: Option<Watch>,
    probe: Option<Probe>,
    due: Option<Instant>,
    stale_since: Option<Instant>,
    confirming: bool,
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

    fn release(&mut self) {
        if let Some(list) = self.list {
            let pid = std::process::id();
            unsafe {
                restore(list, pid, &self.last);
                if GetPropW(list, MARK).0 as usize == pid as usize { return; }
            }
            self.list = None;
        }
        self.last.clear();
        self.stale_since = None;
    }

    pub fn clear(&mut self) {
        self.watch = None;
        self.wanted.clear();
        self.due = None;
        self.confirming = false;
        if let Some(probe) = &mut self.probe { probe.obsolete = true; }
        self.release();
    }

    pub fn enabled(&self) -> bool { !self.wanted.is_empty() }

    pub fn check_surface(&mut self) {
        if let Some(watch) = &self.watch {
            if Surface::current().ok() != Some(watch.surface) {
                self.watch = None;
                self.release();
                self.request();
            }
        }
    }

    pub fn configure(&mut self, space: &Workspace, desktop: &[Row]) {
        let managed: HashSet<_> = space.panels.iter().filter(|p| p.virtual_files() && !p.hidden)
            .flat_map(|p| p.items.iter().map(|v| key(&v.path))).collect();
        let wanted: HashSet<_> = desktop.iter().filter(|r| !r.missing && !r.inaccessible)
            .map(|r| key(&r.path)).filter(|path| managed.contains(path)).collect();
        if wanted.is_empty() { self.clear(); return; }
        if self.wanted == wanted { return; }
        // 移出分区时先归还原图标，新增引用则可保留旧区域直到取得新结果。
        if !self.wanted.is_subset(&wanted) { self.release(); }
        self.wanted = wanted;
        self.confirming = false;
        self.request();
    }

    pub fn request(&mut self) {
        if !self.enabled() { return; }
        if let Some(probe) = &mut self.probe { probe.obsolete = true; }
        self.due = Some(Instant::now());
    }

    // 返回桌面、重新打开收纳页时主动核对一次。已有读取或重排任务时沿用该任务。
    pub fn audit(&mut self) {
        if self.probe.is_none() && self.stale_since.is_none() { self.request(); }
    }

    pub fn layout_changed(&mut self, list: Option<HWND>) {
        if !self.enabled() { return; }
        if let Some(list) = list {
            if self.watch.as_ref().is_none_or(|watch| watch.surface.list() != list) { return; }
        }
        self.request();
        let now = Instant::now();
        // 批量重排只读一次。若桌面迟迟未稳定，先恢复原图标，不能一直沿用旧坐标。
        self.stale_since.get_or_insert(now);
        self.due = Some(now + Duration::from_millis(90));
    }

    pub fn poll(&mut self) -> Option<AppResult<usize>> {
        let now = Instant::now();
        if !self.enabled() {
            // 取消收纳后若系统暂时不允许还原，保留所有权并重试。
            if self.list.is_none() || self.due.is_some_and(|due| due > now) { return None; }
            self.release();
            self.due = Some(now + Duration::from_secs(1));
            return Some(if self.list.is_none() { Ok(0) } else { Err("系统暂未恢复桌面图标，将自动重试".into()) });
        }
        match self.advance(now) {
            Ok(None) if self.stale_since.is_some_and(|start| now.duration_since(start) >= Duration::from_millis(350)) => {
                self.release();
                None
            }
            Ok(count) => count.map(Ok),
            Err(error) => {
                self.release();
                self.confirming = false;
                self.due = Some(now + Duration::from_secs(3));
                Some(Err(error))
            }
        }
    }

    fn advance(&mut self, now: Instant) -> AppResult<Option<usize>> {
        if let Some(mut probe) = self.probe.take() {
            let expired = now.duration_since(probe.started) >= Duration::from_secs(5);
            let Some(reading) = probe.poll() else {
                // 即使 COM 调用阻塞也不再并行创建新的等待线程。
                let timeout = expired && self.due.is_none_or(|due| now >= due);
                probe.obsolete |= timeout;
                self.probe = Some(probe);
                if timeout { return Err("读取桌面图标超时".into()); }
                return Ok(None);
            };
            if !probe.obsolete {
                if expired || Surface::current()? != probe.surface {
                    self.release();
                    self.request();
                    return Ok(None);
                }
                let interval = self.watch.as_ref().ok_or("桌面视图已更换")?.audit_interval();
                let holes = reading?;
                let unmatched = self.wanted.len().saturating_sub(holes.len());
                if holes.is_empty() { self.release(); } else { self.install(probe.surface, holes)?; }
                self.stale_since = None;
                // Explorer 创建和重命名项目时，路径与图标可能分两次更新。先保留，再复核一次。
                if unmatched != 0 && !self.confirming {
                    self.confirming = true;
                    self.due = Some(now + Duration::from_millis(450));
                    return Ok(None);
                }
                self.confirming = false;
                self.due = Some(now + interval);
                return Ok(Some(unmatched));
            }
        }
        if self.due.is_none_or(|due| now < due) { return Ok(None); }
        let surface = Surface::current()?;
        if !self.watch.as_ref().is_some_and(|watch| watch.surface == surface) {
            self.release();
            self.watch = Some(Watch::new(surface));
        } else if self.watch.as_ref().is_some_and(|watch| !watch.connected()) {
            self.watch = Some(Watch::new(surface));
        }
        if !surface.visible {
            // 尊重 Windows 自身的“显示桌面图标”开关。
            self.release();
            self.due = Some(now + Duration::from_secs(3));
            return Ok(Some(0));
        }
        self.probe = Some(Probe::start(surface, &self.wanted)?);
        self.due = None;
        Ok(None)
    }

    fn owns_region(&self, list: HWND, pid: u32) -> AppResult<bool> {
        let owner = unsafe { GetPropW(list, MARK) }.0 as usize;
        if let Some(region) = Region::current(list)? {
            if owner != pid as usize || self.list != Some(list) || self.last.is_empty() ||
                !unsafe { EqualRgn(region.0, Region::build(&self.last)?.0).as_bool() } {
                return Err("检测到其他工具已管理桌面区域".into());
            }
            return Ok(true);
        }
        if owner != 0 && owner != pid as usize { return Err("桌面图标正在由其他进程管理".into()); }
        Ok(false)
    }

    fn install(&mut self, surface: Surface, mut holes: Vec<Area>) -> AppResult {
        let list = surface.list();
        if self.list.is_some_and(|old| old != list) {
            self.release();
            if self.list.is_some() { return Err("正在还原先前的桌面图标".into()); }
        }
        let (l, t, r, b) = surface.bounds;
        holes.push((0, 0, r - l, b - t));
        let pid = std::process::id();
        let applied = self.owns_region(list, pid)?;
        if !self.keeper.as_mut().is_some_and(|p| p.try_wait().ok() == Some(None)) {
            self.keeper = Some(Command::new(std::env::current_exe()?).arg("--recover-icons").arg(pid.to_string())
                .creation_flags(CREATE_NO_WINDOW.0).spawn()?);
        }
        if applied && self.last == holes { return Ok(()); }
        let region = Region::build(&holes)?;
        // 记录前后两个区域。写入期间宿主或其他工具可能已接管桌面，提交前再次核对。
        crate::config::write(&mask_path(pid), &[&self.last, &holes])?;
        if Surface::current()? != surface || self.owns_region(list, pid)? != applied {
            return Err("桌面视图已变化".into());
        }
        unsafe {
            SetPropW(list, MARK, Some(HANDLE(pid as usize as _)))?;
            if SetWindowRgn(list, Some(region.0), true) == 0 {
                restore(list, pid, &self.last);
                return Err("系统未允许裁剪桌面图标".into());
            }
        }
        std::mem::forget(region); // SetWindowRgn 成功后由 Windows 持有句柄。
        self.list = Some(list);
        self.last = holes;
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
