use crate::{config, layout::px, model::Monitor, window::{self, emit, Event}, AppResult};
use serde_json::Value;
use std::{sync::mpsc, time::{Duration, Instant}};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::*, take_pwstr, wait_with_pump, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
};
use windows::{
    core::{w, BOOL, HSTRING, Interface, PCWSTR, PWSTR},
    Win32::{Foundation::{HWND, RECT}, UI::{Shell::SHCreateMemStream, WindowsAndMessaging::*}},
};

const WORKSPACE_URL: &str = "https://desktop-organizer.invalid/index.html";

fn environment() -> AppResult<ICoreWebView2Environment> {
    let (tx, rx) = mpsc::channel();
    let ready = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |status, env| {
        let _ = tx.send(status.map(|_| env));
        Ok(())
    }));
    let folder = config::local_dir().join("WebView");
    std::fs::create_dir_all(&folder)?;
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(folder.as_path()),
            None::<&ICoreWebView2EnvironmentOptions>, &ready)?;
    }
    Ok(wait_with_pump(rx)??.ok_or("没有可用的 Microsoft Edge WebView2 运行时")?)
}

fn controller(hwnd: HWND, env: &ICoreWebView2Environment) -> AppResult<ICoreWebView2Controller> {
    let (tx, rx) = mpsc::channel();
    let ready = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |status, view| {
        let _ = tx.send(status.map(|_| view));
        Ok(())
    }));
    unsafe { env.CreateCoreWebView2Controller(hwnd, &ready)?; }
    Ok(wait_with_pump(rx)??.ok_or("无法初始化本地设置页")?)
}

// 和页面底色保持一致，避免 WebView 首帧在浅色窗口中闪黑。
fn set_background(control: &ICoreWebView2Controller, dark: bool) {
    if let Ok(c) = control.cast::<ICoreWebView2Controller2>() {
        let (r, g, b) = if dark { (0x10, 0x17, 0x22) } else { (0xF5, 0xF7, 0xFC) };
        unsafe { let _ = c.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: r, G: g, B: b }); }
    }
}

// 每个工作区只加载一次内嵌文档。导航、资源拦截和消息校验使用同一个精确地址。
fn load_workspace(hwnd: HWND, env: &ICoreWebView2Environment, view: &ICoreWebView2, dark: bool) -> AppResult {
    let html = include_str!("ui.html")
        .replace("/*WORKSPACE_MODE*/", if dark { "dark" } else { "light" })
        .replace("/*CSS*/", concat!(include_str!("ui.css"), "\n", include_str!("widgets.css")))
        .replace("/*JS*/", concat!(include_str!("ui.js"), "\n", include_str!("widgets.js"), "\npost('ready');"));
    let url = HSTRING::from(WORKSPACE_URL);
    unsafe {
        let stream = SHCreateMemStream(Some(html.as_bytes())).ok_or("无法创建工作区页面数据流")?;
        let response = env.CreateWebResourceResponse(&stream, 200, w!("OK"),
            w!("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff"))?;
        let mut token = 0;
        view.AddWebResourceRequestedFilter(&url, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT)?;
        view.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args { args.SetResponse(&response)?; }
            Ok(())
        })), &mut token)?;
        let mut first = true;
        view.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                if take_pwstr(uri) == WORKSPACE_URL && first { first = false; }
                else { args.SetCancel(true)?; }
            }
            Ok(())
        })), &mut token)?;
        view.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                let mut success = BOOL::default();
                args.IsSuccess(&mut success)?;
                if !success.as_bool() {
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    args.WebErrorStatus(&mut status)?;
                    if status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                        emit(Event::WebFailed(hwnd, format!("本地页面加载失败，WebView2 错误码 {}", status.0)));
                    }
                }
            }
            Ok(())
        })), &mut token)?;
        view.Navigate(&url)?;
    }
    Ok(())
}

pub struct Web {
    pub hwnd: HWND,
    control: ICoreWebView2Controller,
    view: ICoreWebView2,
    ready: bool,
    waiting: Option<Instant>,
    pending: Vec<Value>,
    pub visible: bool,
    compact: bool,
    hidden_since: Instant,
}

impl Web {
    pub fn new(dark: bool) -> AppResult<Self> {
        let hwnd = window::create_settings(dark)?;
        match Self::init(hwnd, dark) {
            Ok(web) => Ok(web),
            Err(e) => {
                unsafe { let _ = DestroyWindow(hwnd); }
                Err(format!("无法初始化工作区。\n{e}").into())
            }
        }
    }

    fn init(hwnd: HWND, dark: bool) -> AppResult<Self> {
        let env = environment()?;
        let control = controller(hwnd, &env)?;
        set_background(&control, dark);
        let view = unsafe { control.CoreWebView2()? };
        unsafe {
            control.SetIsVisible(false)?;
            if let Ok(c) = control.cast::<ICoreWebView2Controller4>() { let _ = c.SetAllowExternalDrop(false); }
            let settings = view.Settings()?;
            settings.SetIsWebMessageEnabled(true)?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsZoomControlEnabled(false)?;
            let mut token = 0;
            view.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args { args.SetHandled(true)?; }
                Ok(())
            })), &mut token)?;
            view.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?; }
                Ok(())
            })), &mut token)?;
            view.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut source = PWSTR::null();
                    args.Source(&mut source)?;
                    if take_pwstr(source) != WORKSPACE_URL { return Ok(()); }
                    let mut data = PWSTR::null();
                    args.WebMessageAsJson(&mut data)?;
                    let message = take_pwstr(data);
                    if message.len() <= 2_000_000 {
                        if let Ok(v) = serde_json::from_str::<Value>(&message) { emit(Event::Web(hwnd, v)); }
                    }
                }
                Ok(())
            })), &mut token)?;
        }
        load_workspace(hwnd, &env, &view, dark)?;
        Ok(Self { hwnd, control, view, ready: false, waiting: Some(Instant::now()), pending: vec![], visible: false, compact: false,
            hidden_since: Instant::now() })
    }

    pub fn set_mode(&mut self, dark: bool) -> AppResult {
        window::set_workspace_mode(self.hwnd, dark);
        set_background(&self.control, dark);
        self.send(serde_json::json!({"type":"workspaceMode","dark":dark}))
    }

    pub fn ready(&mut self) -> AppResult {
        if self.ready { return Ok(()); }
        self.ready = true;
        self.waiting = None;
        for value in std::mem::take(&mut self.pending) { self.send(value)?; }
        Ok(())
    }

    pub fn rendered(&mut self) { if self.ready { self.waiting = None; } }

    pub fn timed_out(&self) -> bool {
        self.waiting.is_some_and(|start| start.elapsed() >= Duration::from_secs(15))
    }

    pub fn send(&mut self, v: Value) -> AppResult {
        if self.ready {
            if v["type"] == "page" { self.waiting = Some(Instant::now()); }
            unsafe { self.view.PostWebMessageAsJson(&HSTRING::from(v.to_string()))?; }
        } else {
            if v["type"] == "page" { self.pending.retain(|item| item["type"] == "plugins"); }
            if v["type"] == "plugins" { self.pending.retain(|item| item["type"] != "plugins"); }
            self.pending.push(v);
        }
        Ok(())
    }

    pub fn resize(&self) -> AppResult {
        let mut rect = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut rect)?;
            if rect.right > 0 && rect.bottom > 0 { self.control.SetBounds(rect)?; }
            self.control.NotifyParentWindowPositionChanged()?;
        }
        Ok(())
    }

    pub fn keep_visible(&self, screens: &[Monitor]) -> AppResult {
        unsafe {
            if !self.visible || IsIconic(self.hwnd).as_bool() || IsZoomed(self.hwnd).as_bool() || screens.is_empty() { return Ok(()); }
            let mut rect = RECT::default();
            GetWindowRect(self.hwnd, &mut rect)?;
            if screens.iter().any(|m| rect.top >= m.y - px(10, m.dpi) && rect.top + px(32, m.dpi) <= m.y + m.h &&
                rect.right.min(m.x + m.w) - rect.left.max(m.x) >= px(120, m.dpi)) { return Ok(()); }
            let m = crate::layout::nearest(screens, rect.left, rect.top);
            let w = (rect.right - rect.left).min(m.w);
            let h = (rect.bottom - rect.top).min(m.h);
            SetWindowPos(self.hwnd, None, m.x + (m.w - w) / 2, m.y + (m.h - h) / 2, w, h, SWP_NOACTIVATE | SWP_NOZORDER)?;
            self.resize()
        }
    }

    pub fn show(&mut self, screen: &Monitor, compact: bool) -> AppResult {
        unsafe {
            if !self.visible || self.compact != compact || IsIconic(self.hwnd).as_bool() {
                let w = px(if compact { 760 } else { 1070 }, screen.dpi).min(screen.w);
                let h = px(if compact { 550 } else { 768 }, screen.dpi).min(screen.h);
                let y = (screen.h - h) / if compact { 3 } else { 2 };
                if IsIconic(self.hwnd).as_bool() || IsZoomed(self.hwnd).as_bool() { let _ = ShowWindow(self.hwnd, SW_RESTORE); }
                SetWindowPos(self.hwnd, Some(HWND_TOP), screen.x + (screen.w - w) / 2, screen.y + y, w, h, SWP_SHOWWINDOW)?;
            }
            self.resize()?;
            self.control.SetIsVisible(true)?;
            let _ = SetForegroundWindow(self.hwnd);
            self.control.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?;
        }
        self.visible = true;
        self.compact = compact;
        Ok(())
    }

    pub fn hide(&mut self) {
        if self.visible { self.hidden_since = Instant::now(); }
        self.visible = false;
        unsafe { let _ = self.control.SetIsVisible(false); let _ = ShowWindow(self.hwnd, SW_HIDE); }
    }

    pub fn idle(&self) -> bool { !self.visible && self.hidden_since.elapsed() >= Duration::from_secs(90) }
}

impl Drop for Web {
    fn drop(&mut self) {
        unsafe {
            let _ = self.control.Close();
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
