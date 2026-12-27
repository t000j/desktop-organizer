use crate::{app::App, desktop, transfer, tray, AppResult};
use serde_json::Value;
use std::{cell::{Cell, RefCell}, collections::{HashMap, VecDeque}, mem::size_of, thread, time::Duration};
use windows::{
    core::{w, Error, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_EXCLUDED_FROM_PEEK, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND},
        System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Ole::*, Threading::CreateMutexW},
        UI::{
            HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Controls::WM_MOUSELEAVE, Shell::{SHChangeNotification_Lock, SHChangeNotification_Unlock, SHCNE_INTERRUPT, SHCNE_UPDATEITEM},
            WindowsAndMessaging::*,
        },
    },
};

const CLASS: PCWSTR = w!("RustDesktopOrganizer.Window.3");
const HOST_NAME: PCWSTR = w!("RustDesktopOrganizer.Control.3");
const IPC_ID: usize = 0x534F0003;
pub const SHELL_CHANGE: u32 = WM_APP + 19;
pub const DESKTOP_CHANGE: u32 = WM_APP + 21;
pub const POLL_MS: u32 = 64;
pub const HOTKEYS: [(i32, u32, &str); 3] = [
    (1, 32, "搜索 · Ctrl + Alt + Space"), (2, 72, "显示或隐藏 · Ctrl + Alt + H"),
    (4, 78, "新建文件分区 · Ctrl + Alt + N"),
];

pub enum Event {
    Message(HWND, u32, WPARAM, LPARAM),
    DesktopClick(POINT),
    Hover(HWND, bool),
    DropFiles(HWND, Vec<String>, Option<String>, bool),
    DesktopDrop(String, Vec<String>, bool),
    Cli(Vec<String>),
    Web(HWND, Value),
    WebFailed(HWND, String),
    Explorer,
    ShellChange(bool),
    IconLayout(HWND),
    Exit,
}

// COM 拖放、菜单和文件选择器可能嵌套分发消息。回调只复制事件，不持有应用指针或可变借用。
thread_local! {
    static QUEUE: RefCell<VecDeque<Event>> = RefCell::new(VecDeque::new());
    static TASKBAR: Cell<u32> = const { Cell::new(0) };
    static PADS: RefCell<HashMap<usize, i32>> = RefCell::new(HashMap::new());
}

pub fn emit(event: Event) {
    QUEUE.with(|events| {
        let mut queue = events.borrow_mut();
        match (&event, queue.back()) {
            (Event::Message(a, m, ..), Some(Event::Message(b, n, ..))) if a == b && m == n &&
                matches!(*m, WM_TIMER | WM_MOUSEMOVE | WM_SIZE | WM_MOVE | WM_DISPLAYCHANGE) => { queue.pop_back(); }
            (Event::ShellChange(desktop), Some(Event::ShellChange(previous))) if !*desktop || *previous => return,
            (Event::IconLayout(a), Some(Event::IconLayout(b))) if a == b => return,
            _ => {}
        }
        queue.push_back(event);
    });
}

pub fn cursor() -> POINT {
    let mut point = POINT::default();
    unsafe { let _ = GetCursorPos(&mut point); }
    point
}

pub fn point(value: LPARAM) -> POINT {
    POINT { x: value.0 as i16 as i32, y: (value.0 >> 16) as i16 as i32 }
}

pub fn error(owner: Option<HWND>, text: &str) {
    unsafe { MessageBoxW(owner, &HSTRING::from(text), w!("桌面整理器"), MB_ICONERROR | MB_OK); }
}

pub fn confirm(owner: HWND, text: &str) -> bool {
    unsafe { MessageBoxW(Some(owner), &HSTRING::from(text), w!("请确认操作"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES }
}

pub fn pad(hwnd: HWND, pixels: i32) { PADS.with(|p| { p.borrow_mut().insert(hwnd.0 as usize, pixels); }); }

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg != 0 && TASKBAR.with(|v| v.get() == msg) {
        if FindWindowW(CLASS, HOST_NAME).ok() == Some(hwnd) { emit(Event::Explorer); }
        return LRESULT(0);
    }
    match msg {
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {
            if let Some(result) = crate::shell_menu::message(hwnd, msg, w, l) { return result; }
        }
        WM_COPYDATA => {
            if l.0 == 0 { return LRESULT(0); }
            let data = &*(l.0 as *const COPYDATASTRUCT);
            if data.dwData == IPC_ID && !data.lpData.is_null() && (1..=1_048_576).contains(&data.cbData) {
                let bytes = std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
                if let Ok(args) = serde_json::from_slice::<Vec<String>>(bytes) {
                    emit(Event::Cli(args));
                    return LRESULT(1);
                }
            }
            return LRESULT(0);
        }
        WM_INPUT => if let Some(pt) = desktop::click(l) { emit(Event::DesktopClick(pt)); },
        SHELL_CHANGE | DESKTOP_CHANGE => {
            let mut items = std::ptr::null_mut();
            let mut change = 0;
            let lock = SHChangeNotification_Lock(HANDLE(w.0 as _), l.0 as u32, Some(&mut items), Some(&mut change));
            if !lock.is_invalid() { let _ = SHChangeNotification_Unlock(lock); }
            // 持续写入同一个文件时，不能反复作废整张桌面的坐标。
            let item_update = (change as u32 & !SHCNE_INTERRUPT.0) == SHCNE_UPDATEITEM.0;
            emit(Event::ShellChange(msg == DESKTOP_CHANGE && !item_update));
            return LRESULT(0);
        }
        WM_NCHITTEST => {
            if let Some(pad) = PADS.with(|p| p.borrow().get(&(hwnd.0 as usize)).copied()) {
                let mut rect = RECT::default();
                let pt = point(l);
                if GetWindowRect(hwnd, &mut rect).is_ok() && (pt.x < rect.left + pad || pt.x >= rect.right - pad
                    || pt.y < rect.top + pad || pt.y >= rect.bottom - pad) {
                    return LRESULT(HTTRANSPARENT as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
        }
        WM_SYSCOMMAND if w.0 & 0xfff0 == SC_MINIMIZE as usize && PADS.with(|p| p.borrow().contains_key(&(hwnd.0 as usize))) => return LRESULT(0),
        WM_QUERYENDSESSION => return LRESULT(1),
        WM_ENDSESSION if w.0 != 0 => emit(Event::Exit),
        WM_POWERBROADCAST if matches!(w.0 as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => {
            emit(Event::Message(hwnd, WM_POWERBROADCAST, w, LPARAM(0)));
            return LRESULT(1);
        }
        WM_SYSKEYDOWN if w.0 == 13 => {
            emit(Event::Message(hwnd, WM_KEYDOWN, w, l));
            return LRESULT(0);
        }
        WM_CLOSE | WM_TIMER | WM_HOTKEY | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONUP |
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_KEYDOWN | WM_CAPTURECHANGED | WM_CANCELMODE | tray::MESSAGE => {
            emit(Event::Message(hwnd, msg, w, l));
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED | WM_SIZE | WM_MOVE | WM_KILLFOCUS | WM_ACTIVATE | WM_COMPACTING => {
            // 不在队列中保存 WM_DPICHANGED/SETTINGCHANGE 携带的临时指针。
            emit(Event::Message(hwnd, msg, w, LPARAM(0)));
        }
        WM_NCDESTROY => { PADS.with(|p| { p.borrow_mut().remove(&(hwnd.0 as usize)); }); }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}

fn create(title: PCWSTR, style: WINDOW_STYLE, ex: WINDOW_EX_STYLE) -> AppResult<HWND> {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        Ok(CreateWindowExW(ex, CLASS, title, style, 0, 0, 650, 480, None, None, Some(instance), None)?)
    }
}

pub fn set_workspace_mode(hwnd: HWND, dark: bool) {
    let value = dark as i32;
    unsafe { let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&value as *const i32).cast(), size_of::<i32>() as u32); }
}

pub fn create_settings(dark: bool) -> AppResult<HWND> {
    let hwnd = create(w!("桌面整理器"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, WS_EX_APPWINDOW)?;
    set_workspace_mode(hwnd, dark);
    unsafe {
        let corner = DWMWCP_ROUND.0;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&corner as *const i32).cast(), size_of::<i32>() as u32);
    }
    Ok(hwnd)
}

pub fn create_panel() -> AppResult<HWND> {
    let hwnd = create(w!("桌面分区"), WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_LAYERED)?;
    unsafe {
        let value = 1i32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_EXCLUDED_FROM_PEEK, (&value as *const i32).cast(), size_of::<i32>() as u32);
        if let Err(e) = transfer::register(hwnd) { let _ = DestroyWindow(hwnd); return Err(e.into()); }
    }
    Ok(hwnd)
}

pub fn close_panel(hwnd: HWND) {
    transfer::configure(hwnd, None);
    unsafe { let _ = RevokeDragDrop(hwnd); let _ = DestroyWindow(hwnd); }
}

pub fn create_guide() -> AppResult<HWND> {
    create(w!("对齐线"), WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE)
}

pub fn show_panel(hwnd: HWND, p: &crate::model::PanelConfig) {
    let pinned = p.widget.as_deref() == Some("note") && p.options.pinned;
    unsafe {
        if pinned && IsIconic(hwnd).as_bool() { let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
        let current = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        if pinned || current {
            let after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }
    if !pinned { show(hwnd, true, true); }
}

pub fn show(hwnd: HWND, visible: bool, bottom: bool) {
    unsafe {
        if !visible {
            if IsWindowVisible(hwnd).as_bool() { let _ = ShowWindow(hwnd, SW_HIDE); }
        } else {
            if IsIconic(hwnd).as_bool() { let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
            let after = if bottom { desktop::anchor(hwnd) } else { Some(HWND_TOP) };
            let mut flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            if after.is_none() { flags |= SWP_NOZORDER; }
            let _ = SetWindowPos(hwnd, after, 0, 0, 0, 0, flags);
        }
    }
}

struct Runtime(HANDLE);

impl Drop for Runtime {
    fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); OleUninitialize(); } }
}

fn forward(args: &[String]) -> AppResult {
    let mut bytes = serde_json::to_vec(args)?;
    let data = COPYDATASTRUCT { dwData: IPC_ID, cbData: bytes.len() as u32, lpData: bytes.as_mut_ptr().cast() };
    unsafe {
        for _ in 0..80 {
            if let Ok(host) = FindWindowW(CLASS, HOST_NAME) {
                let mut result = 0;
                let status = SendMessageTimeoutW(host, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize),
                    SMTO_ABORTIFHUNG | SMTO_BLOCK, 4000, Some(&mut result));
                if status.0 != 0 && result == 1 { return Ok(()); }
                return Err("正在运行的整理器暂时无法接受操作".into());
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    Err("已有实例正在启动，请稍后再试".into())
}

pub fn run(args: Vec<String>) -> AppResult {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
        let mutex = CreateMutexW(None, false, w!(r"Local\RustDesktopOrganizer.Desktop.3"))?;
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let _runtime = Runtime(mutex);
        if exists { return forward(&args); }
        let class = WNDCLASSW {
            style: CS_DBLCLKS, lpfnWndProc: Some(procedure), hInstance: HINSTANCE(GetModuleHandleW(None)?.0),
            hCursor: LoadCursorW(None, IDC_ARROW)?, hIcon: tray::icon().or_else(|_| LoadIconW(None, IDI_APPLICATION))?, lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 { return Err(Error::from_thread().into()); }
        TASKBAR.with(|v| v.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
        let host = create(HOST_NAME, WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)?;
        let mut app = App::new(host)?;
        app.start()?;
        if !args.is_empty() { emit(Event::Cli(args)); }
        if SetTimer(Some(host), 1, POLL_MS, None) == 0 { return Err(Error::from_thread().into()); }
        let mut msg = MSG::default();
        loop {
            while let Some(event) = QUEUE.with(|queue| queue.borrow_mut().pop_front()) {
                if let Err(e) = app.dispatch(event) { app.report(&e.to_string()); }
                if app.exiting { return Ok(()); }
            }
            match GetMessageW(&mut msg, None, 0, 0).0 {
                0 => break,
                -1 => return Err(Error::from_thread().into()),
                _ => { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
            }
        }
        Ok(())
    }
}
