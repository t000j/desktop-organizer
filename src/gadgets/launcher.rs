use super::{Options, Shortcut, is_url, local};
use crate::{file_ops::Row, model::PanelConfig, shell, AppResult};
use std::{collections::{HashMap, HashSet}, fs, path::Path, process::Command};
use windows::{core::{HSTRING, PCWSTR}, Win32::{Foundation::HWND, UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL}}};

pub fn icons(options: &Options) -> Vec<Option<Row>> {
    let mut pack = HashMap::new();
    if local(&options.icon_pack) {
        if let Ok(files) = fs::read_dir(&options.icon_pack) {
            for item in files.flatten().take(4096) {
                let path = item.path();
                let ext = path.extension().and_then(|v| v.to_str()).unwrap_or_default().to_ascii_lowercase();
                if !matches!(ext.as_str(), "png" | "ico" | "jpg" | "webp") { continue; }
                if let (Some(stem), Some(path)) = (path.file_stem().and_then(|s| s.to_str()), path.to_str()) {
                    pack.insert(stem.to_lowercase(), path.to_string());
                }
            }
        }
    }
    options.shortcuts.iter().map(|s| {
        let stem = Path::new(&s.target).file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        let path = if !s.icon.is_empty() { &s.icon } else {
            pack.get(&s.label.to_lowercase()).or_else(|| pack.get(&stem)).unwrap_or(&s.target)
        };
        local(path).then(|| Row::read(path))
    }).collect()
}

pub fn counter(p: &PanelConfig, item: &Shortcut) -> String {
    format!("{}|{}", p.id, item.id)
}

pub struct Tile {
    pub label: String,
    pub indices: Vec<usize>,
}

pub fn tiles(p: &PanelConfig, counts: &HashMap<String, u64>) -> Vec<Tile> {
    let mut groups = HashSet::new();
    let entries = &p.options.shortcuts;
    let mut items = vec![];
    for (idx, item) in entries.iter().enumerate() {
        if !item.group.is_empty() && groups.insert(item.group.clone()) {
            let indices = entries.iter().enumerate().filter_map(|(i, s)| (item.group == s.group).then_some(i)).collect();
            items.push(Tile { label: format!("启动 · {}", item.group), indices });
        }
        items.push(Tile { label: item.label.clone(), indices: vec![idx] });
    }
    if p.options.frequent {
        items.sort_by_key(|tile| std::cmp::Reverse(tile.indices.iter().map(|&i| {
            counts.get(&counter(p, &entries[i])).copied().unwrap_or_default()
        }).max().unwrap_or_default()));
    }
    items
}

pub fn launch(hwnd: HWND, item: &Shortcut) -> AppResult {
    item.validate()?;
    if is_url(&item.target) {
        let result = unsafe { ShellExecuteW(Some(hwnd), PCWSTR::null(), &HSTRING::from(&item.target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
        if result.0 as isize <= 32 { return Err("无法使用默认浏览器打开此网址".into()); }
    } else if item.args.is_empty() {
        shell::open(hwnd, &item.target)?;
    } else {
        let path = Path::new(&item.target);
        if !path.is_file() { return Err("找不到目标程序".into()); }
        let mut cmd = Command::new(path);
        if let Some(folder) = path.parent() { cmd.current_dir(folder); }
        cmd.args(&item.args).spawn()?;
    }
    Ok(())
}
