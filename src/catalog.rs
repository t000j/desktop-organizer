use crate::{
    file_ops::{self, Row}, gadgets::{launcher, Options}, model::{key, AppConfig, ItemReference}, shell, view::Ui,
};
use std::{collections::HashMap, path::Path, sync::mpsc, thread};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

struct Request {
    version: u64,
    panels: Vec<(String, Option<String>, Vec<ItemReference>)>,
    apps: bool,
    history: Vec<String>,
    launchers: Vec<(String, Options)>,
    windows_recent: bool,
}

#[derive(Default)]
pub struct Scan {
    pub version: u64,
    pub desktop: Vec<Row>,
    pub folders: HashMap<String, Vec<Row>>,
    pub errors: HashMap<String, String>,
    pub apps: Option<Vec<Row>>,
    pub history: HashMap<String, Row>,
    pub offline: Vec<String>,
    pub icons: HashMap<String, Vec<Option<Row>>>,
    pub recent: Vec<Row>,
}

fn scan(job: Request) -> Scan {
    let mut out = Scan { version: job.version, ..Default::default() };
    for path in shell::desktops() {
        match file_ops::list(&path) {
            Ok(rows) => out.desktop.extend(rows),
            Err(_) => out.offline.push(path.to_string_lossy().into_owned()),
        }
    }
    for (id, path, refs) in job.panels {
        let rows = if let Some(folder) = path {
            file_ops::list(Path::new(&folder)).unwrap_or_else(|e| {
                out.errors.insert(id.clone(), format!("无法读取文件夹 · {e}"));
                vec![]
            })
        } else { refs.iter().map(Row::from_ref).collect() };
        out.folders.insert(id, rows);
    }
    if job.apps { out.apps = Some(shell::apps()); }
    if job.windows_recent { out.recent = shell::recent_documents(); }
    for (id, options) in job.launchers { out.icons.insert(id, launcher::icons(&options)); }
    for path in job.history {
        out.history.entry(key(&path)).or_insert_with(|| Row::read(&path));
    }
    out
}

pub struct Catalog {
    send: mpsc::SyncSender<Request>,
    recv: mpsc::Receiver<Scan>,
    pending: Option<Request>,
    version: u64,
    running: bool,
    refresh_apps: bool,
}

impl Catalog {
    pub fn new() -> Self {
        let (send, jobs) = mpsc::sync_channel::<Request>(1);
        let (ready, recv) = mpsc::sync_channel(1);
        thread::spawn(move || unsafe {
            let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            while let Ok(job) = jobs.recv() {
                if ready.send(scan(job)).is_err() { break; }
            }
            if initialized { CoUninitialize(); }
        });
        Self { send, recv, pending: None, version: 0, running: false, refresh_apps: true }
    }

    pub fn request(&mut self, cfg: &AppConfig, ui: &HashMap<String, Ui>, force: bool, apps: bool) {
        self.refresh_apps |= apps;
        if self.running && !force { return; }
        self.version += 1;
        let panels = cfg.space.panels.iter().filter(|p| p.widget.is_none()).map(|p| {
            let dir = p.real_folder.as_ref().map(|root| ui.get(&p.id).and_then(|v| v.folder.clone()).unwrap_or_else(|| root.clone()));
            (p.id.clone(), dir, p.items.clone())
        }).collect();
        let history = cfg.recent_items.iter().chain(&cfg.favorites).cloned().collect();
        let launchers = cfg.space.panels.iter().filter(|p| !cfg.hidden && p.visible() && !p.collapsed && p.widget.as_deref() == Some("launcher"))
            .map(|p| (p.id.clone(), p.options.clone())).collect();
        let windows_recent = cfg.preferences.windows_recent && !cfg.hidden && cfg.space.panels.iter().any(|p| {
            p.visible() && !p.collapsed && p.widget.as_deref() == Some("recent") && p.options.style == "windows"
        });
        let req = Request { version: self.version, panels, history, launchers, windows_recent, apps: self.refresh_apps };
        // 在途扫描和最新一次请求各占一份，不让连续刷新积压多份完整目录快照。
        if self.running { self.pending = Some(req); } else { self.running = self.send.try_send(req).is_ok(); }
    }

    pub fn poll(&mut self) -> Option<Scan> {
        let result = match self.recv.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                *self = Self::new();
                return None;
            }
        };
        if let Some(req) = self.pending.take() {
            self.running = self.send.try_send(req).is_ok();
            return None;
        }
        self.running = false;
        if result.version != self.version { return None; }
        if result.apps.is_some() { self.refresh_apps = false; }
        Some(result)
    }
}
