//! 桌面组件的持久配置和公共尺寸。运行时数据不随布局导出。
pub mod agenda;
pub mod gallery;
pub mod media;
pub mod launcher;
pub mod markdown;
pub mod metrics;
pub mod weather;
pub mod controls;
mod actions;

use crate::{layout, model::{valid_path, Monitor, PanelConfig}};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::{Component, Path, Prefix}};

pub const BUILTIN: &[&str] = &[
    "clock", "music", "weather", "calendar", "note", "todo", "monitor", "focus",
    "recent", "clipboard", "photos", "launcher", "countdown", "activity", "wallpaper",
];

pub fn local(path: &str) -> bool {
    valid_path(path) && matches!(Path::new(path).components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
}

pub fn is_url(value: &str) -> bool {
    value.strip_prefix("https://").or_else(|| value.strip_prefix("http://")).is_some_and(|v| {
        !v.starts_with(['/', '?', '#']) && !v.is_empty() && !v.contains(['\\', '"']) && !v.chars().any(char::is_whitespace)
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Shortcut {
    pub id: String,
    pub label: String,
    pub target: String,
    pub icon: String,
    pub args: Vec<String>,
    pub group: String,
}

impl Shortcut {
    pub fn validate(&self) -> Result<(), String> {
        if self.label.trim().is_empty() || self.label.chars().count() > 64 || self.group.chars().count() > 32
            || self.label.chars().chain(self.group.chars()).any(char::is_control) {
            return Err("请填写启动项名称，组名最多 32 字".into());
        }
        if self.target.len() > 4096 || (!local(&self.target) && !is_url(&self.target)) || self.target.chars().any(char::is_control) {
            return Err("启动目标应为本机绝对路径或 http(s) 网址".into());
        }
        if !self.icon.is_empty() && !local(&self.icon) { return Err("请选择本机图标文件".into()); }
        if !self.args.is_empty() && (!local(&self.target) || !self.target.to_ascii_lowercase().ends_with(".exe")
            || self.args.len() > 64 || self.args.iter().any(|v| v.len() > 4096 || v.contains('\0'))) {
            return Err("只有本机 .exe 支持传入独立参数，最多 64 项".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Options {
    pub style: String,
    pub seconds: bool,
    pub rotate: bool,
    pub compact_on_pause: bool,
    pub pinned: bool,
    pub city: Option<weather::City>,
    pub source: String,
    pub interval: u32,
    pub focus: u32,
    pub rest: u32,
    pub target: Option<i64>,
    pub repeat: bool,
    pub frequent: bool,
    pub icon_pack: String,
    pub shortcuts: Vec<Shortcut>,
    pub holidays: BTreeMap<String, String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            style: String::new(), seconds: true, rotate: false, compact_on_pause: false, pinned: false,
            city: None, source: String::new(), interval: 0, focus: 25, rest: 5, target: None,
            repeat: false, frequent: false, icon_pack: String::new(), shortcuts: vec![], holidays: BTreeMap::new(),
        }
    }
}

impl Options {
    pub fn is_default(&self) -> bool { self == &Self::default() }

    pub fn normalize(&mut self) -> Result<(), String> {
        if self.style.len() > 32 { return Err("组件样式标识过长".into()); }
        for path in [&self.source, &self.icon_pack] {
            if !path.is_empty() && (!local(path) || path.len() > 4096) { return Err("组件仅支持本机盘符下的路径".into()); }
        }
        if let Some(city) = &self.city { city.validate()?; }
        if self.target.is_some_and(|v| v > 253402300799 || v < -2209075200 || (v < 0 && !self.repeat)) {
            return Err("请使用 1970 年之后的日期，按年重复的生日或纪念日可从 1900 年开始".into());
        }
        self.interval = self.interval.min(86400);
        self.focus = self.focus.clamp(1, 180);
        self.rest = self.rest.clamp(1, 60);
        if self.shortcuts.len() > 100 { return Err("每个启动器最多可保存 100 个项目".into()); }
        if self.holidays.len() > 730 || self.holidays.iter().any(|(day, label)| {
            chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err() || label.is_empty() || label.chars().count() > 16
        }) { return Err("请使用 年-月-日 和 1 至 16 个字的节假日标注".into()); }
        let mut ids = std::collections::HashSet::new();
        for item in &mut self.shortcuts {
            item.validate()?;
            if !crate::model::valid_id(&item.id) || !ids.insert(item.id.clone()) { item.id = crate::model::new_id("link"); }
        }
        Ok(())
    }
}

pub fn init(p: &mut PanelConfig, kind: &str, screen: &Monitor, size: &str) {
    p.widget = Some(kind.to_string());
    let o = &mut p.options;
    match kind {
        "clock" => o.style = "digital".into(),
        "music" => o.style = if size == "small" { "mini" } else if size == "large" { "immersive" } else { "standard" }.into(),
        "weather" => o.style = if size == "small" { "text" } else { "combined" }.into(),
        "photos" => { o.style = "polaroid".into(); o.interval = 60; }
        "launcher" => o.style = "grid".into(),
        "recent" => o.style = "opened".into(),
        _ => {}
    }
    resize(p, screen, size);
}

pub fn resize(p: &mut PanelConfig, m: &Monitor, size: &str) {
    let (w, h) = match p.widget.as_deref() {
        Some("calendar") => (366, 390),
        Some("launcher") if p.options.style == "dock" => (520, 172),
        Some("music") if p.options.style == "mini" => (360, 156),
        Some("music") if p.options.style == "immersive" => (396, 332),
        Some("music") => (360, 230),
        Some("monitor") => (344, 262),
        Some("weather") if p.options.style == "text" => (350, 164),
        Some("weather") => (402, 286),
        Some("clock") if p.options.style == "analog" => (272, 290),
        Some("clock" | "countdown") => (326, 190),
        Some("focus") => (330, 235),
        Some("photos" | "wallpaper") => (340, 338),
        _ => (340, 282),
    };
    let scale = match size { "small" => 80, "large" => 125, _ => 100 };
    p.width = layout::px((w * scale / 100).max(240), m.dpi);
    p.height = layout::px((h * scale / 100).max(156), m.dpi);
    layout::fit(p, m);
}
