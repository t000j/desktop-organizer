use crate::{
    file_ops::Row, gadgets::{agenda::{self, Agenda}, gallery::{self, Album, Background}, launcher, media::{Lyrics, Player}, metrics::Monitor, weather::Weather},
    model::{key, AppConfig, Appearance, PanelConfig, Plugin, valid_id}, transfer, view::Ui, AppResult,
};
use chrono::{Datelike, Local};
use std::{collections::{HashMap, HashSet}, time::Instant};
use windows::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::{DataExchange::GetClipboardSequenceNumber,
    Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}}};

pub fn validate(plugin: &Plugin) -> AppResult {
    if !valid_id(&plugin.id) || plugin.name.trim().is_empty() || plugin.name.chars().count() > 48
        || plugin.source.trim().is_empty() || plugin.source.len() > 64 * 1024 {
        return Err("小组件包需要有效的 id、名称和不超过 64 KiB 的 JavaScript 源码".into());
    }
    Ok(())
}

pub fn modified(unix: u64) -> String {
    let ticks = unix.saturating_add(11_644_473_600).saturating_mul(10_000_000);
    let time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if unix == 0 || FileTimeToSystemTime(&time, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            return "—".into();
        }
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute)
}

#[derive(Default)]
pub struct Clip {
    pub text: String,
    pub favorite: bool,
}

#[derive(Default)]
pub struct Clipboard {
    pub lines: Vec<Clip>,
    pub current: String,
    pub history: bool,
    pub enabled: bool,
    sequence: Option<u32>,
}

impl Clipboard {
    pub fn clear(&mut self) {
        self.lines.clear();
        self.current.clear();
        self.sequence = Some(unsafe { GetClipboardSequenceNumber() });
    }

    pub fn favorite(&mut self, idx: usize) {
        if let Some(item) = self.lines.get_mut(idx) {
            item.favorite = !item.favorite;
            self.lines.sort_by_key(|c| !c.favorite);
        }
    }

    fn update(&mut self, cfg: &AppConfig, visible: bool) -> bool {
        if !cfg.preferences.clipboard || !cfg.space.panels.iter().any(|p| p.widget.as_deref() == Some("clipboard")) {
            *self = Self::default();
            return false;
        }
        self.enabled = true;
        if self.history != cfg.preferences.clipboard_history {
            self.history = cfg.preferences.clipboard_history;
            self.lines.clear();
            self.sequence = None;
        }
        if !visible { return false; }
        let sequence = unsafe { GetClipboardSequenceNumber() };
        if self.sequence == Some(sequence) { return false; }
        let Ok(value) = transfer::clipboard_text(self.history) else { return false };
        self.sequence = Some(sequence);
        self.current = value.unwrap_or_default();
        if !self.history || self.current.is_empty() { return true; }
        let prior = self.lines.iter().position(|v| v.text == self.current).map(|idx| self.lines.remove(idx));
        let entry = prior.unwrap_or_else(|| Clip { text: self.current.clone(), favorite: false });
        let pos = if entry.favorite { 0 } else { self.lines.partition_point(|v| v.favorite) };
        self.lines.insert(pos, entry);
        self.lines.truncate(30);
        true
    }
}

#[derive(Default)]
pub struct Widgets {
    pub time: String,
    pub previous_time: String,
    pub flip: Option<Instant>,
    pub date: String,
    pub clipboard: Clipboard,
    pub monitor: Monitor,
    pub weather: Weather,
    pub player: Player,
    pub lyrics: HashMap<String, Lyrics>,
    pub albums: HashMap<String, Album>,
    pub background: Background,
    pub agenda: Agenda,
    pub tiles: HashMap<String, Vec<launcher::Tile>>,
    pub icons: HashMap<String, Vec<Option<Row>>>,
    pub recent: HashMap<String, Vec<Row>>,
    pub windows_recent: Vec<Row>,
    pub recent_enabled: bool,
    pub plugins: HashMap<String, String>,
    pub trusted: HashSet<String>,
    pub usage_enabled: bool,
    last_minute: Option<i64>,
    focus_running: HashSet<String>,
}

#[derive(Default)]
pub struct Delta {
    pub paint: HashSet<String>,
    pub notices: Vec<String>,
    pub background: bool,
    pub animating: bool,
}

impl Widgets {
    pub fn refresh_files(&mut self, cfg: &AppConfig, desktop: &[Row], folders: &HashMap<String, Vec<Row>>, history: &HashMap<String, Row>) -> Vec<String> {
        let mut paint = Vec::new();
        self.recent_enabled = cfg.preferences.windows_recent;
        if !self.recent_enabled || cfg.hidden { self.windows_recent.clear(); }
        self.recent.retain(|id, _| !cfg.hidden && cfg.space.panel(id).is_some_and(|p| p.visible() && !p.collapsed && p.widget.as_deref() == Some("recent")));
        for p in cfg.space.panels.iter().filter(|p| !cfg.hidden && p.visible() && !p.collapsed && p.widget.as_deref() == Some("recent")) {
            let mut rows: Vec<_> = match p.options.style.as_str() {
                "modified" => desktop.iter().chain(folders.values().flatten()).chain(history.values()).filter(|r| !r.is_dir).cloned().collect(),
                "favorites" => cfg.favorites.iter().filter_map(|path| history.get(&key(path)).cloned()).collect(),
                "windows" => self.windows_recent.clone(),
                _ => cfg.recent_items.iter().filter_map(|path| history.get(&key(path)).cloned()).collect(),
            };
            let mut seen = HashSet::new();
            rows.retain(|row| !row.missing && !row.inaccessible && seen.insert(key(&row.path)));
            if p.options.style == "modified" {
                rows.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.name.cmp(&b.name)).then(a.path.cmp(&b.path)));
            }
            rows.truncate(50);
            if self.recent.get(&p.id) != Some(&rows) {
                self.recent.insert(p.id.clone(), rows);
                paint.push(p.id.clone());
            }
        }
        paint
    }

    pub fn rows(&self, p: &PanelConfig) -> usize {
        match p.widget.as_deref() {
            Some("launcher") => self.tiles.get(&p.id).map_or(0, Vec::len),
            Some("clipboard") if self.clipboard.history => self.clipboard.lines.len(),
            Some("recent") => self.recent.get(&p.id).map_or(0, Vec::len),
            Some("todo") => p.tasks.len(),
            _ => 0,
        }
    }

    pub fn update(&mut self, cfg: &AppConfig, look: &Appearance, ui: &mut HashMap<String, Ui>, slow: bool) -> Delta {
        let mut delta = Delta::default();
        let shown = |p: &PanelConfig| !cfg.hidden && p.visible() && !p.collapsed;
        let active = |kind: &str| cfg.space.panels.iter().any(|p| p.widget.as_deref() == Some(kind) && shown(p));
        let music = active("music");
        let rotate = music && look.motion && cfg.space.panels.iter().any(|p| shown(p) && p.widget.as_deref() == Some("music") && p.options.rotate);
        let song = self.player.update(music, rotate, &mut delta.notices);
        let clips = self.clipboard.update(cfg, active("clipboard"));
        let monitor = slow && self.monitor.update(active("monitor"));
        delta.background = self.background.update(if !cfg.hidden && look.theme == "anime" { &look.background } else { "" });
        let weather = slow && self.weather.update(cfg);
        let mut minute = false;
        let mut activity_changed = false;
        if slow {
            let time = Local::now();
            let current_minute = time.timestamp().div_euclid(60);
            minute = self.last_minute.replace(current_minute) != Some(current_minute);
            self.usage_enabled = cfg.preferences.usage;
            let notices = delta.notices.len();
            self.agenda.update(cfg, &mut delta.notices);
            activity_changed = delta.notices.len() > notices || minute || self.usage_enabled;
            if active("clock") || active("weather") {
                let label = time.format("%H:%M:%S").to_string();
                if label != self.time {
                    self.previous_time = std::mem::replace(&mut self.time, label);
                    if look.motion && !self.previous_time.is_empty() { self.flip = Some(Instant::now()); }
                    let weekday = ["一", "二", "三", "四", "五", "六", "日"][time.weekday().num_days_from_monday() as usize];
                    self.date = format!("{} 月 {} 日   星期{weekday}", time.month(), time.day());
                }
            }
            let keep = |id: &String, kinds: &[&str]| cfg.space.panel(id).is_some_and(|p| shown(p) && kinds.contains(&p.widget.as_deref().unwrap_or_default()));
            self.albums.retain(|id, _| keep(id, &["photos", "wallpaper"]));
            self.lyrics.retain(|id, _| keep(id, &["music"]));
            self.tiles.retain(|id, _| keep(id, &["launcher"]));
            self.icons.retain(|id, _| keep(id, &["launcher"]));
            self.focus_running.retain(|id| keep(id, &["focus"]));
        }
        let flipping = self.flip.is_some();
        if self.flip.is_some_and(|t| t.elapsed().as_millis() >= 200) { self.flip = None; }
        for p in cfg.space.panels.iter().filter(|p| !cfg.hidden && p.visible()) {
            let Some(state) = ui.get_mut(&p.id) else { continue };
            let animated = state.transition.is_some();
            if !look.motion || state.transition.is_some_and(|t| t.elapsed().as_millis() >= 180) { state.transition = None; }
            delta.animating |= state.transition.is_some();
            if p.collapsed {
                if animated || delta.background { delta.paint.insert(p.id.clone()); }
                continue;
            }
            let redraw = match p.widget.as_deref() {
                Some("clock") => (slow && (p.options.seconds || minute)) || (p.options.style == "flip" && flipping &&
                    (p.options.seconds || self.previous_time.get(..5) != self.time.get(..5))),
                Some("weather") => weather || minute,
                Some("music") => {
                    state.compact_music = p.options.compact_on_pause && !self.player.song.playing && p.group.is_none();
                    let source = if p.options.style == "immersive" { p.options.source.as_str() } else { "" };
                    let lyrics = self.lyrics.entry(p.id.clone()).or_default();
                    let lines = lyrics.update(source, &self.player.song, look.motion);
                    delta.animating |= lyrics.transition.is_some();
                    let spin = rotate && p.options.rotate && self.player.song.cover.is_some();
                    lines || song || ((slow || spin) && self.player.song.playing)
                }
                Some("monitor") => monitor,
                Some("clipboard") => clips,
                Some("calendar" | "todo") => minute,
                Some("activity") => activity_changed,
                Some("countdown") => slow && p.options.target.is_some() && (minute || agenda::deadline(&p.options)
                    .is_some_and(|t| t.abs_diff(crate::model::now()) <= 86401)),
                Some("focus") if slow => {
                    if self.agenda.timer(&p.id).end.is_some() {
                        if !self.focus_running.contains(&p.id) { self.focus_running.insert(p.id.clone()); }
                        true
                    } else { self.focus_running.remove(&p.id) }
                }
                Some("photos" | "wallpaper") => {
                    let auto = p.widget.as_deref() == Some("wallpaper") && cfg.preferences.wallpaper_source.is_some()
                        && cfg.preferences.wallpaper_source.as_ref() == Some(&gallery::permission(p));
                    self.albums.entry(p.id.clone()).or_default().poll(p, auto, look.motion, &mut delta.notices)
                }
                Some("launcher") if slow && !self.tiles.contains_key(&p.id) => {
                    self.tiles.insert(p.id.clone(), launcher::tiles(p, &self.agenda.history.launches));
                    true
                }
                _ => false,
            };
            state.widget_rows = self.rows(p);
            if redraw && look.motion {
                delta.animating |= match p.widget.as_deref() {
                    Some("clock") => p.options.style == "flip" && self.flip.is_some(),
                    Some("photos" | "wallpaper") => self.albums.get(&p.id).is_some_and(|a| a.switched.is_some()),
                    _ => false,
                };
            }
            if redraw || animated || delta.background { delta.paint.insert(p.id.clone()); }
        }
        delta
    }
}
