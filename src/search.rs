use crate::{file_ops::Row, model::{key, AppConfig}};
use serde::Serialize;
use std::{collections::{HashMap, HashSet}, path::{Component, Path, PathBuf, Prefix}, process::Command, sync::{mpsc, Arc, Mutex}, thread};
use windows::{
    core::{HSTRING, Result as WinResult},
    Storage::{StorageFolder, Search::{FolderDepth, IndexerOption, QueryOptions}},
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

// 用户手动选择完整路径。不扫描 PATH、不下载辅助文件，也不在键入关键词时启动第三方程序。
pub fn everything_path(input: &str) -> crate::AppResult<PathBuf> {
    let name_ok = |p: &Path| p.file_name().is_some_and(|v| v.eq_ignore_ascii_case("Everything.exe") || v.eq_ignore_ascii_case("Everything64.exe"));
    let path = Path::new(input);
    if !crate::gadgets::local(input) || !name_ok(path) { return Err("请选择本机的 Everything.exe 或 Everything64.exe".into()); }
    let resolved = path.canonicalize().map_err(|_| "请在「设置 → 搜索与同步」重新选择 Everything")?;
    if !matches!(resolved.components().next(), Some(Component::Prefix(v)) if matches!(v.kind(), Prefix::VerbatimDisk(_) | Prefix::Disk(_)))
        || !name_ok(&resolved) || !resolved.is_file() {
        return Err("Everything 路径无效，请重新选择本机程序".into());
    }
    Ok(resolved)
}

pub fn open_everything(path: &str, text: &str) -> crate::AppResult {
    let query = text.trim();
    if query.is_empty() || query.chars().count() > 256 || query.starts_with(['-', '/']) || query.contains('"') || query.chars().any(char::is_control) {
        return Err("请使用 1 至 256 个字符的搜索词，去掉双引号和开头的 - 或 /".into());
    }
    let exe = everything_path(path)?;
    Command::new(&exe).arg("-search").arg(query).spawn().map_err(|e| format!("无法启动 Everything，仍可使用本地搜索。{e}"))?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct Hit {
    pub title: String,
    pub subtitle: String,
    pub path: Option<String>,
    pub panel: Option<String>,
    pub favorite: bool,
    pub pinned: bool,
    pub detail: String,
    #[serde(skip)]
    rank: i32,
}

pub fn search(cfg: &AppConfig, folders: &HashMap<String, Vec<Row>>, desktop: &[Row], apps: &[Row], extra: &[Row],
    history: &HashMap<String, Row>, q: &str, scope: &str) -> Vec<Hit> {
    const LIMIT: usize = 150;
    let needle = q.trim().to_lowercase();
    let mut hits = Vec::with_capacity(LIMIT + 1);
    let mut seen = HashSet::with_capacity(LIMIT);
    let favorites: HashSet<_> = cfg.favorites.iter().map(|s| key(s)).collect();
    let pins: HashMap<_, _> = cfg.space.panels.iter().flat_map(|p| p.items.iter().filter(|i| i.pinned)
        .map(move |i| (key(&i.path), p.id.as_str()))).collect();
    let recent: HashMap<_, _> = cfg.recent_items.iter().enumerate().map(|(i, p)| (key(p), 50 - i as i32)).collect();
    for p in &cfg.space.panels {
        let title = p.title.to_lowercase();
        if scope.is_empty() && needle.split_whitespace().all(|word| title.contains(word)) {
            hits.push(Hit {
                title: p.title.clone(), subtitle: if p.widget.is_some() { "组件" } else { "文件分区" }.into(), path: None, panel: Some(p.id.clone()),
                pinned: false, favorite: false, rank: if needle.is_empty() { 35 } else { 150 },
                detail: p.real_folder.clone().unwrap_or_else(|| if p.widget.is_some() { "在桌面显示".into() } else { format!("{} 项", p.items.len()) }),
            });
        }
    }
    let mut add = |r: &Row, bucket: &str, panel: Option<&str>| {
        if !r.matches(&needle) { return; }
        let id = key(&r.path);
        if seen.contains(&id) { return; }
        let favorite = favorites.contains(&id);
        let pinned = r.pinned || (scope.is_empty() && pins.contains_key(&id));
        let score = if needle.is_empty() { 30 } else {
            let name = r.name.to_lowercase();
            if name == needle { 110 } else if name.starts_with(&needle) { 55 }
            else if needle.split_whitespace().all(|word| name.contains(word)) { 30 } else { 0 }
        };
        let rank = score + 120 * favorite as i32 + 90 * pinned as i32 + recent.get(&id).copied().unwrap_or(0);
        // 按分数稳定插入。只为最终能显示的结果分配标题、路径和说明。
        if hits.len() == LIMIT && hits[LIMIT - 1].rank >= rank { return; }
        let index = hits.partition_point(|h| h.rank >= rank);
        let panel = if pinned && scope.is_empty() { pins.get(&id).map(|p| (*p).to_owned()) } else { panel.map(str::to_owned) };
        let detail = if r.missing { "引用失效".into() } else if r.inaccessible { "无法访问".into() } else { r.size_text() };
        let subtitle = if recent.contains_key(&id) && bucket != "最近打开" { format!("{bucket} · 最近打开") } else { bucket.into() };
        seen.insert(id);
        hits.insert(index, Hit {
            title: r.display_name().into(), subtitle, path: Some(r.path.clone()), panel, favorite, pinned, detail, rank,
        });
        if hits.len() > LIMIT {
            if let Some(path) = hits.pop().and_then(|h| h.path) { seen.remove(&key(&path)); }
        }
    };
    for p in cfg.space.panels.iter().filter(|p| scope.is_empty() || p.id == scope) {
        if let Some(files) = folders.get(&p.id) { for r in files { add(r, &p.title, Some(&p.id)); } }
    }
    if scope.is_empty() {
        for r in desktop { add(r, "桌面", None); }
        for r in apps { add(r, "应用", None); }
        for r in extra { add(r, "Windows Search", None); }
        for path in cfg.recent_items.iter().chain(&cfg.favorites) {
            let id = key(path);
            if let Some(row) = history.get(&id) { add(row, if recent.contains_key(&id) { "最近打开" } else { "收藏" }, None); }
        }
    }
    hits
}

fn indexed(folder: &str, q: &str) -> WinResult<Vec<Row>> {
    let root = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(folder))?.join()?;
    let options = QueryOptions::new()?;
    options.SetFolderDepth(FolderDepth::Deep)?;
    options.SetIndexerOption(IndexerOption::OnlyUseIndexer)?;
    options.SetUserSearchFilter(&HSTRING::from(q))?;
    let result = root.CreateFileQueryWithOptions(&options)?.GetFilesAsync(0, 80)?.join()?;
    let mut rows = Vec::new();
    for i in 0..result.Size()? {
        let file = result.GetAt(i)?;
        let path = file.Path()?.to_string();
        if !path.is_empty() { rows.push(Row::read(&path)); }
    }
    Ok(rows)
}

type Request = (u64, String, String);
type Reply = (u64, Result<Vec<Row>, String>);

struct Worker {
    signal: mpsc::SyncSender<()>,
    latest: Arc<Mutex<Option<Request>>>,
    recv: mpsc::Receiver<Reply>,
}

impl Worker {
    fn new() -> std::io::Result<Self> {
        let (signal, requests) = mpsc::sync_channel(1);
        let (results, recv) = mpsc::sync_channel(1);
        let latest = Arc::new(Mutex::new(None::<Request>));
        let incoming = latest.clone();
        thread::Builder::new().name("windows-search".into()).spawn(move || {
            let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            while requests.recv().is_ok() {
                let request = incoming.lock().unwrap_or_else(|e| e.into_inner()).take();
                let Some((ticket, folder, q)) = request else { continue };
                let result = indexed(&folder, &q).map_err(|e| e.to_string());
                if results.send((ticket, result)).is_err() { break; }
            }
            if initialized { unsafe { RoUninitialize(); } }
        })?;
        Ok(Self { signal, latest, recv })
    }
}

pub struct Index(Option<Worker>);

impl Index {
    pub fn new() -> Self { Self(None) }

    pub fn request(&mut self, ticket: u64, folder: &str, query: &str) -> crate::AppResult {
        if self.0.is_none() { self.0 = Some(Worker::new()?); }
        let worker = self.0.as_ref().unwrap();
        *worker.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some((ticket, folder.into(), query.into()));
        if let Err(mpsc::TrySendError::Disconnected(_)) = worker.signal.try_send(()) {
            self.0 = None;
            return Err("系统索引暂不可用，已保留本地结果".into());
        }
        Ok(())
    }

    pub fn cancel(&self) {
        if let Some(w) = &self.0 { w.latest.lock().unwrap_or_else(|e| e.into_inner()).take(); }
    }

    pub fn poll(&mut self) -> Option<Reply> {
        match self.0.as_ref()?.recv.try_recv() {
            Ok(reply) => Some(reply),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => { self.0 = None; None }
        }
    }
}
