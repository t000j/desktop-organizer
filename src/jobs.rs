use crate::{app::App, file_ops::{self, Proposal}, layout, model::AppConfig, tray, window::{emit, Event}, AppResult};
use serde_json::{json, Value};
use std::{io, sync::mpsc, thread};
use windows::Win32::{
    System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
    UI::WindowsAndMessaging::{WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_MOVE, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER},
};

enum Completion {
    Plan { cut: Option<u32>, rules_page: bool, message: String },
    Undo,
}

pub struct Job {
    result: mpsc::Receiver<io::Result<AppConfig>>,
    finish: Completion,
    deferred: Vec<Event>,
}

impl App {
    fn begin_job<F>(&mut self, title: &str, finish: Completion, operation: F) -> AppResult
    where F: FnOnce(&mut AppConfig) -> io::Result<()> + Send + 'static {
        if self.job.is_some() { return Err("请等当前文件操作完成".into()); }
        self.cancel_gesture();
        let mut cfg = self.cfg.clone();
        let (send, result) = mpsc::channel();
        thread::Builder::new().name("file-transaction".into()).spawn(move || {
            let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let status = operation(&mut cfg);
            if initialized { unsafe { CoUninitialize(); } }
            let _ = send.send(status.map(|_| cfg));
        })?;
        self.job = Some(Job { result, finish, deferred: vec![] });
        crate::transfer::busy(true);
        let _ = self.send(json!({"type":"busy","title":title}));
        if self.page.is_empty() { tray::notify(self.host, title); }
        Ok(())
    }

    pub fn start_plan(&mut self, plans: Vec<Proposal>, label: String, auto: Option<bool>, rules_page: bool, cut: Option<u32>) -> AppResult {
        let count = plans.len();
        let disk = plans.iter().filter(|p| p.disk()).count();
        let extra = if auto == Some(true) { " · 已开启新文件规则" } else { "" };
        let message = format!("已处理 {count} 项，其中 {disk} 项涉及实际文件{extra}");
        let title = format!("正在处理 {count} 项 · {label}");
        self.begin_job(&title, Completion::Plan { cut, rules_page, message }, move |cfg| file_ops::apply(cfg, &plans, &label, auto))
    }

    pub fn start_undo(&mut self) -> AppResult {
        if !self.can_leave_editor() { return Ok(()); }
        self.begin_job("正在还原文件和工作区", Completion::Undo, file_ops::undo)
    }

    // 写入期间只有后台任务持有配置的可提交副本。UI 继续泵消息，不重放过时的点击或拖放。
    pub fn during_job(&mut self, event: Event) -> AppResult {
        match event {
            Event::Message(hwnd, WM_TIMER, ..) if hwnd == self.host => self.poll_job()?,
            Event::Message(hwnd, WM_SIZE | WM_MOVE | WM_DPICHANGED, ..) if self.web.as_ref().is_some_and(|web| web.hwnd == hwnd) => {
                self.web.as_ref().unwrap().resize()?;
            }
            Event::Message(hwnd, WM_CLOSE, ..) if hwnd != self.host => {
                if let Some(web) = self.web.as_mut().filter(|web| web.hwnd == hwnd) { web.hide(); }
            }
            Event::Explorer | Event::Message(_, WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_POWERBROADCAST, ..) => {
                let deferred = &mut self.job.as_mut().unwrap().deferred;
                if !deferred.iter().any(|e| matches!(e, Event::Explorer)) { deferred.push(Event::Explorer); }
            }
            Event::Exit | Event::Cli(_) | Event::Message(_, WM_CLOSE, ..) => self.job.as_mut().unwrap().deferred.push(event),
            Event::DropFiles(..) | Event::DesktopDrop(..) => tray::notify(self.host, "文件操作尚未完成，请稍后重新拖入"),
            _ => {}
        }
        Ok(())
    }

    fn poll_job(&mut self) -> AppResult {
        let result = match self.job.as_ref().unwrap().result.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other("文件任务意外结束，请在系统设置中查看恢复记录")),
        };
        let job = self.job.take().unwrap();
        crate::transfer::busy(false);
        for pending in job.deferred { emit(pending); }
        let _ = self.send(json!({"type":"busy","title":""}));
        let mut cfg = match result {
            Ok(value) => value,
            Err(e) => {
                self.scan(true, false);
                if crate::config::journal().try_exists().unwrap_or(true) {
                    self.cfg.auto_rules = false;
                    self.push_state()?;
                }
                if self.web.as_ref().is_some_and(|w| !w.visible) { self.hide_web()?; }
                return Err(e.into());
            }
        };
        layout::restore(&mut cfg.space, &layout::monitors());
        let new_step = match &job.finish {
            Completion::Undo => self.cfg.undo_history.last(),
            Completion::Plan { .. } if cfg.last_tx != self.cfg.last_tx => cfg.undo_history.last(),
            _ => None,
        };
        if let Some(step) = new_step {
            for change in &step.changes {
                self.own_changes.insert(crate::model::key(&change.source));
                self.own_changes.insert(crate::model::key(&change.target));
            }
        }
        self.cfg = cfg;
        self.revision += 1;
        self.preview = None;
        self.look_preview = None;
        match job.finish {
            Completion::Plan { cut, rules_page, message } => {
                self.finish_cut(cut);
                let show_rules = rules_page && self.web.as_ref().is_some_and(|w| w.visible);
                if !show_rules { self.hide_web()?; }
                self.sync(false)?;
                if show_rules { self.open_page("rules", "", Value::Null)?; }
                self.inform(&message);
            }
            Completion::Undo => {
                if self.page == "preview" || self.web.as_ref().is_some_and(|w| !w.visible) { self.hide_web()?; }
                self.sync(true)?;
                self.inform("已撤销上一步");
            }
        }
        Ok(())
    }
}
