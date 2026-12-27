use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub const VERSION: u32 = 3;

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub fn new_id(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let ticks = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{prefix}-{ticks:x}-{:x}", NEXT.fetch_add(1, Ordering::Relaxed))
}

pub fn key(path: &str) -> String {
    let path = path.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    if let Some(unc) = path.strip_prefix(r"\\?\unc\") { return format!(r"\\{unc}"); }
    path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ViewMode { #[default] Grid, List, Details }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortMode { #[default] Name, Type, Size, Modified }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuleActionKind { #[default] VirtualPanel, RealFolder, Tag, Confirm, Ignore }

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RuleCondition {
    pub extensions: Vec<String>,
    pub name_contains: Option<String>,
    pub pattern: Option<String>,
    pub folder_contains: Option<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub created_after: Option<u64>,
    pub created_before: Option<u64>,
    pub modified_after: Option<u64>,
    pub modified_before: Option<u64>,
    pub only_folders: bool,
    pub only_files: bool,
    pub shortcut_target_contains: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RuleConfig {
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub condition: RuleCondition,
    pub action: RuleActionKind,
    pub target_panel_id: Option<String>,
    pub target_path: Option<String>,
    pub tag: Option<String>,
    #[serde(default)]
    pub require_confirmation: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ItemReference {
    pub path: String,
    #[serde(default)]
    pub pinned: bool,
    pub tag: Option<String>,
    pub added_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PanelConfig {
    pub id: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub monitor: String,
    pub color: u32,
    pub collapsed: bool,
    pub hidden: bool,
    pub locked: bool,
    pub real_folder: Option<String>,
    pub view: ViewMode,
    pub sort: SortMode,
    pub descending: bool,
    pub icon_size: Option<u32>,
    pub opacity_override: Option<u8>,
    pub thumbnails: bool,
    pub group: Option<String>,
    pub stacked: bool,
    pub active: bool,
    pub widget: Option<String>,
    #[serde(skip_serializing_if = "crate::gadgets::Options::is_default")]
    pub options: crate::gadgets::Options,
    pub note: String,
    pub tasks: Vec<Task>,
    pub items: Vec<ItemReference>,
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            id: new_id("panel"), title: "新分区".into(), x: 56, y: 72, width: 338, height: 272, monitor: String::new(),
            color: 0, collapsed: false, hidden: false, locked: false, real_folder: None, view: ViewMode::Grid,
            sort: SortMode::Name, descending: false, icon_size: None, opacity_override: None, thumbnails: true,
            group: None, stacked: false, active: true, widget: None, options: Default::default(), note: String::new(), tasks: vec![], items: vec![],
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Task {
    pub id: String,
    pub text: String,
    pub done: bool,
    pub due: Option<u64>,
}

impl PanelConfig {
    pub fn virtual_files(&self) -> bool { self.real_folder.is_none() && self.widget.is_none() }

    pub fn visible(&self) -> bool { !self.hidden && (self.group.is_none() || self.active) }

    pub fn add(&mut self, value: ItemReference) -> bool {
        let path = key(&value.path);
        if !self.virtual_files() || self.items.iter().any(|i| key(&i.path) == path) { return false; }
        self.items.push(value);
        true
    }

    pub fn add_path(&mut self, path: &str) -> bool {
        self.add(ItemReference { path: path.into(), added_at: Some(now().to_string()), ..Default::default() })
    }

    pub fn sanitize(&mut self) -> Result<(), String> {
        self.title = self.title.trim().chars().take(64).collect();
        if self.title.is_empty() || !valid_id(&self.id) { return Err("面板名称或标识无效".into()); }
        self.width = self.width.clamp(240, 7680);
        self.height = self.height.clamp(156, 4320);
        self.x = self.x.clamp(-100_000, 100_000);
        self.y = self.y.clamp(-100_000, 100_000);
        self.opacity_override = self.opacity_override.map(|v| v.max(80));
        self.icon_size = self.icon_size.map(|v| v.clamp(24, 96));
        self.options.normalize()?;
        if self.tasks.len() > 1000 { return Err("单个面板最多支持 1000 项待办或日程".into()); }
        let mut ids = HashSet::new();
        for task in &mut self.tasks {
            if !valid_id(&task.id) || !ids.insert(task.id.clone()) { task.id = new_id("task"); }
            if task.due.is_some_and(|v| v > 253402300799) { return Err("日程时间超出范围".into()); }
        }
        if let Some(folder) = &self.real_folder {
            if self.widget.is_some() || !valid_path(folder) { return Err("文件夹面板需要有效的绝对路径".into()); }
        }
        if !self.virtual_files() && !self.items.is_empty() { return Err("请将文件引用保留在虚拟面板中".into()); }
        let mut seen = HashSet::new();
        if self.items.iter().any(|i| !valid_path(&i.path)) { return Err("布局包含无效文件路径".into()); }
        self.items.retain(|i| seen.insert(key(&i.path)));
        Ok(())
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub fn valid_path(path: &str) -> bool {
    use std::path::{Component, Prefix};
    let p = Path::new(path);
    if !p.is_absolute() || path.contains('\0') { return false; }
    let mut parts = p.components();
    let Some(Component::Prefix(prefix)) = parts.next() else { return false };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(..) | Prefix::VerbatimUNC(..)) {
        return false;
    }
    parts.all(|part| match part {
        Component::RootDir => true,
        Component::Normal(s) => !s.to_string_lossy().contains(':'),
        _ => false,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Appearance {
    pub theme: String,
    pub opacity: u8,
    pub radius: u32,
    pub border: u32,
    pub shadow: u32,
    pub font: String,
    pub title_size: u32,
    pub icon_size: u32,
    pub accent: u32,
    pub auto_contrast: bool,
    pub auto_accent: bool,
    pub background: String,
    pub motion: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: "light-glass".into(), opacity: 226, radius: 18, border: 1, shadow: 14,
            auto_accent: false, background: String::new(), motion: true,
            font: "Microsoft YaHei UI".into(), title_size: 15, icon_size: 48, accent: 0x405DD5, auto_contrast: false,
        }
    }
}

impl Appearance {
    pub fn samples_wallpaper(&self) -> bool {
        self.auto_contrast || self.auto_accent || matches!(self.theme.as_str(), "dark-glass" | "light-glass" | "aurora" | "clear")
    }

    pub fn normalize(&mut self) {
        if !matches!(self.theme.as_str(), "light-glass" | "dark-glass" | "minimal" | "aurora" | "clear" | "anime") {
            self.theme = Self::default().theme;
        }
        if !self.background.is_empty() && !crate::gadgets::local(&self.background) { self.background.clear(); }
        self.opacity = self.opacity.max(80);
        self.radius = self.radius.min(32);
        self.border = self.border.min(4);
        self.shadow = self.shadow.min(24);
        self.title_size = self.title_size.clamp(12, 22);
        self.icon_size = self.icon_size.clamp(24, 96);
        if self.font.trim().is_empty() || self.font.contains('\0') { self.font = Self::default().font; }
        self.font = self.font.chars().take(64).collect();
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dpi: u32,
    pub primary: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Workspace {
    pub panels: Vec<PanelConfig>,
    #[serde(default)]
    pub monitors: Vec<Monitor>,
    #[serde(default)]
    pub locked: bool,
    #[serde(flatten)]
    pub look: Appearance,
}

impl Workspace {
    pub fn normalize(&mut self) -> Result<(), String> {
        if self.panels.len() > 128 { return Err("一个工作区最多支持 128 个面板".into()); }
        self.look.normalize();
        let mut ids = HashSet::new();
        for p in &mut self.panels {
            p.sanitize()?;
            if !ids.insert(p.id.clone()) { return Err("布局中存在重复面板标识".into()); }
        }
        self.monitors.retain(|m| (48..=768).contains(&m.dpi) && (1..100_000).contains(&m.w) && (1..100_000).contains(&m.h)
            && (-100_000..=100_000).contains(&m.x) && (-100_000..=100_000).contains(&m.y));
        self.repair_groups();
        Ok(())
    }

    pub fn repair_groups(&mut self) {
        let groups: HashSet<_> = self.panels.iter().filter_map(|p| p.group.clone()).collect();
        for id in groups {
            let group: Vec<_> = self.panels.iter_mut().filter(|p| p.group.as_ref() == Some(&id)).collect();
            let single = group.len() == 1;
            let active = group.iter().position(|p| p.active && !p.hidden).or_else(|| group.iter().position(|p| !p.hidden)).unwrap_or(0);
            for (idx, p) in group.into_iter().enumerate() {
                p.active = idx == active;
                if single { p.group = None; p.stacked = false; }
            }
        }
    }

    pub fn activate(&mut self, id: &str) {
        let Some(p) = self.panels.iter_mut().find(|p| p.id == id) else { return };
        p.hidden = false;
        p.active = true;
        if let Some(group) = p.group.clone() {
            for tab in &mut self.panels {
                if tab.group.as_ref() == Some(&group) { tab.active = tab.id == id; }
            }
        }
    }

    pub fn panel(&self, id: &str) -> Option<&PanelConfig> { self.panels.iter().find(|p| p.id == id) }
    pub fn panel_mut(&mut self, id: &str) -> Option<&mut PanelConfig> { self.panels.iter_mut().find(|p| p.id == id) }

    pub fn position_locked(&self, p: &PanelConfig) -> bool {
        self.locked || p.locked || (p.group.is_some() && self.panels.iter().any(|q| q.group == p.group && q.locked))
    }

    pub fn set_lock(&mut self, id: &str, locked: bool) {
        let group = self.panel(id).and_then(|p| p.group.clone());
        for p in &mut self.panels {
            if p.id == id || (group.is_some() && p.group == group) { p.locked = locked; }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LayoutSnapshot {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub saved: u64,
    #[serde(flatten)]
    pub space: Workspace,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Change {
    pub source: String,
    pub target: String,
    pub copied: bool,
    #[serde(default)]
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LayoutChange {
    pub id: String,
    pub previous: Option<LayoutSnapshot>,
    pub bindings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UndoSnapshot {
    pub description: String,
    pub before: Workspace,
    pub rules: Vec<RuleConfig>,
    pub pending: Vec<String>,
    pub active_layout: Option<String>,
    pub changes: Vec<Change>,
    #[serde(default)]
    pub saved: Option<LayoutChange>,
    #[serde(default)]
    pub automatic: bool,
    #[serde(default)]
    pub redirects: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub source: String,
    #[serde(default)]
    pub enabled: bool,
}

fn yes() -> bool { true }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub workspace_dark: bool,
    pub hide_managed: bool,
    pub double_click_hide: bool,
    pub native_menu: bool,
    pub snap_distance: i32,
    pub startup: bool,
    pub explorer: bool,
    pub clipboard: bool,
    pub clipboard_history: bool,
    pub usage: bool,
    pub windows_recent: bool,
    pub weather: bool,
    pub widget_menu: bool,
    pub wallpaper_source: Option<String>,
    pub sync_folder: Option<String>,
    pub index_folder: Option<String>,
    pub everything_exe: Option<String>,
    pub auto_update: bool,
    pub plugins: Vec<Plugin>,
    pub desktops: BTreeMap<String, String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            workspace_dark: false, hide_managed: true, double_click_hide: false, native_menu: true, snap_distance: 14, startup: false, explorer: false,
            clipboard: false, clipboard_history: false, usage: false, windows_recent: false, weather: false, widget_menu: false, wallpaper_source: None,
            sync_folder: None, index_folder: None, everything_exe: None, auto_update: true, plugins: vec![], desktops: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub schema_version: u32,
    #[serde(default)]
    pub last_tx: String,
    #[serde(flatten)]
    pub space: Workspace,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub preferences: Preferences,
    #[serde(default)]
    pub active_layout: Option<String>,
    #[serde(default)]
    pub layouts: Vec<LayoutSnapshot>,
    #[serde(default)]
    pub timeline: Vec<LayoutSnapshot>,
    #[serde(default)]
    pub rules: Vec<RuleConfig>,
    #[serde(default)]
    pub auto_rules: bool,
    #[serde(default)]
    pub pending: Vec<String>,
    #[serde(default)]
    pub recent_items: Vec<String>,
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default)]
    pub undo_history: Vec<UndoSnapshot>,
}

impl AppConfig {
    pub fn fresh(monitors: &[Monitor]) -> Self {
        let mut space = Workspace { monitors: monitors.to_vec(), ..Default::default() };
        for (id, title, color) in [
            ("apps", "常用软件", 0x8066D6), ("inbox", "收件箱", 0x4776DC),
            ("working", "进行中", 0xD47A28), ("archive", "归档", 0x199585),
        ] {
            let recent = matches!(id, "inbox" | "working");
            space.panels.push(PanelConfig {
                id: id.into(), title: title.into(), color, collapsed: id == "archive", descending: recent,
                sort: if recent { SortMode::Modified } else { SortMode::Name }, ..Default::default()
            });
        }
        crate::layout::template(&mut space, "work");
        let mut config = Self {
            schema_version: VERSION, last_tx: String::new(), space, hidden: false, preferences: Preferences::default(), active_layout: None,
            layouts: vec![], timeline: vec![], rules: vec![], auto_rules: false, pending: vec![],
            recent_items: vec![], favorites: vec![], undo_history: vec![],
        };
        config.save_named("默认布局");
        config
    }

    pub fn snapshot(&self, name: &str) -> LayoutSnapshot {
        LayoutSnapshot { id: new_id("layout"), saved: now(), name: name.into(), space: self.space.clone() }
    }

    pub fn save_named(&mut self, name: &str) {
        let mut snapshot = self.snapshot(name);
        if let Some(existing) = self.layouts.iter_mut().find(|p| p.name == name) {
            snapshot.id = existing.id.clone();
            *existing = snapshot.clone();
        } else {
            self.layouts.push(snapshot.clone());
        }
        self.active_layout = Some(snapshot.id);
    }

    pub fn checkpoint(&self, label: &str) -> UndoSnapshot {
        UndoSnapshot {
            description: label.into(), before: self.space.clone(), rules: self.rules.clone(),
            active_layout: self.active_layout.clone(), pending: self.pending.clone(), changes: Vec::new(),
            saved: None, automatic: self.auto_rules, redirects: Vec::new(),
        }
    }

    pub fn layout_change(&self, next: &Self) -> Option<LayoutChange> {
        if self.layouts == next.layouts { return None; }
        let old = self.layouts.iter().find(|item| !next.layouts.contains(item));
        let id = if let Some(item) = old { item.id.clone() }
            else { next.layouts.iter().find(|item| !self.layouts.contains(item))?.id.clone() };
        let bindings = self.preferences.desktops.iter().filter(|(_, target)| **target == id).map(|(k, _)| k.clone()).collect();
        Some(LayoutChange { id, previous: old.cloned(), bindings })
    }

    pub fn record(&mut self, step: UndoSnapshot) {
        if step.before != self.space {
            self.timeline.insert(0, LayoutSnapshot {
                id: new_id("version"), name: step.description.clone(), saved: now(), space: step.before.clone(),
            });
            self.timeline.truncate(40);
        }
        self.undo_history.push(step);
        if self.undo_history.len() > 30 { self.undo_history.remove(0); }
    }

    pub fn recent(&mut self, path: &str) {
        self.recent_items.retain(|v| key(v) != key(path));
        self.recent_items.insert(0, path.into());
        self.recent_items.truncate(50);
    }
}
