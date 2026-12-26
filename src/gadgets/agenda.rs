use super::Options;
use crate::{config, model::{now, AppConfig, PanelConfig}};
use chrono::{DateTime, Datelike, Local, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use windows::{core::HSTRING, Foundation::DateTime as WinTime, Globalization::{Calendar, CalendarIdentifiers, ClockIdentifiers}};
use windows_collections::IIterable;

fn lunar_calendar() -> windows::core::Result<Calendar> {
    let languages: IIterable<HSTRING> = vec![HSTRING::from("zh-CN")].into();
    Calendar::CreateCalendar(&languages, &CalendarIdentifiers::ChineseLunar()?, &ClockIdentifiers::TwentyFourHour()?)
}

fn lunar(cal: &Calendar, date: NaiveDate) -> Option<(String, &'static str)> {
    let noon = date.and_hms_opt(12, 0, 0)?.and_local_timezone(Local).single()?;
    let ticks = (noon.timestamp() + 11_644_473_600).checked_mul(10_000_000)?;
    cal.SetDateTime(WinTime { UniversalTime: ticks }).ok()?;
    let day = cal.Day().ok()?;
    let month = cal.MonthAsFullSoloString().or_else(|_| cal.MonthAsFullString()).ok()?.to_string();
    let festival = match (month.as_str(), day) {
        ("正月" | "一月" | "1月", 1) => "春节",
        ("正月" | "一月" | "1月", 15) => "元宵",
        ("五月" | "5月", 5) => "端午",
        ("七月" | "7月", 7) => "七夕",
        ("八月" | "8月", 15) => "中秋",
        ("九月" | "9月", 9) => "重阳",
        ("腊月" | "十二月" | "12月", 8) => "腊八",
        ("腊月" | "十二月" | "12月", _) if cal.NumberOfDaysInThisMonth().ok() == Some(day) => "除夕",
        _ => "",
    };
    let digits = ["十", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    let name = match day {
        1 => month, 20 => "二十".into(), 30 => "三十".into(),
        2..=29 => format!("{}{}", if day <= 10 { "初" } else if day < 20 { "十" } else { "廿" }, digits[day as usize % 10]),
        _ => return None,
    };
    Some((name, festival))
}

fn holiday(date: NaiveDate) -> &'static str {
    match (date.month(), date.day()) {
        (1, 1) => "元旦", (2, 14) => "情人节", (3, 8) => "妇女节", (5, 1) => "劳动节", (5, 4) => "青年节",
        (6, 1) => "儿童节", (8, 1) => "建军节", (9, 10) => "教师节", (10, 1) => "国庆", (12, 25) => "圣诞",
        _ => "",
    }
}

pub struct Day {
    pub date: NaiveDate, pub label: String, pub holiday: bool,
}

pub struct Month {
    pub start: NaiveDate, pub first: i32, pub days: Vec<Day>,
}

impl Month {
    pub fn new(date: NaiveDate) -> Self {
        let start = date.with_day(1).unwrap_or(date);
        let first = start.weekday().num_days_from_monday() as i32;
        let cal = lunar_calendar().ok();
        let days = (1..=31).filter_map(|n| {
            let date = start.with_day(n)?;
            let (mut label, festival) = cal.as_ref().and_then(|c| lunar(c, date)).unwrap_or_default();
            let special = if festival.is_empty() { holiday(date) } else { festival };
            if !special.is_empty() { label = special.into(); }
            Some(Day { date, label, holiday: !special.is_empty() })
        }).collect();
        Self { start, first, days }
    }
    pub fn shift(&self, delta: i32) -> Self {
        let next = if delta < 0 { self.start.checked_sub_months(Months::new(1)) }
            else if delta > 0 { self.start.checked_add_months(Months::new(1)) } else { Some(Local::now().date_naive()) };
        Self::new(next.filter(|d| (1901..=2099).contains(&d.year())).unwrap_or(self.start))
    }
}

pub fn in_local_time(unix: u64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp(i64::try_from(unix).ok()?, 0).map(|v| v.with_timezone(&Local))
}

pub fn deadline(o: &Options) -> Option<u64> {
    let when = o.target?;
    if !o.repeat { return u64::try_from(when).ok(); }
    let base = DateTime::from_timestamp(when, 0)?.with_timezone(&Local);
    let today = Local::now();
    if base.date_naive() >= today.date_naive() { return u64::try_from(when).ok(); }
    for delta in 0..=8 {
        let Some(next) = base.naive_local().with_year(today.year() + delta).and_then(|v| v.and_local_timezone(Local).earliest()) else { continue };
        if next.date_naive() >= today.date_naive() { return u64::try_from(next.timestamp()).ok(); }
    }
    None
}

pub fn clock(seconds: u64) -> String { format!("{:02}:{:02}", seconds / 60, seconds % 60) }

pub fn duration(seconds: u64) -> String {
    match seconds { 0..=59 => format!("{seconds} 秒"), 60..=3599 => format!("{} 分钟", seconds / 60),
        _ => format!("{} 小时 {} 分", seconds / 3600, seconds / 60 % 60) }
}

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Timer {
    pub rest: bool,
    pub end: Option<u64>,
    paused: Option<u64>,
    length: u64,
}

impl Timer {
    pub fn total(&self, options: &Options) -> u64 {
        if self.length != 0 { self.length } else { (if self.rest { options.rest } else { options.focus }) as u64 * 60 }
    }

    pub fn remaining(&self, options: &Options) -> u64 {
        self.end.map(|end| end.saturating_sub(now())).or(self.paused).unwrap_or_else(|| self.total(options))
    }

    pub fn toggle(&mut self, options: &Options) {
        let remaining = self.remaining(options);
        if self.end.is_some() {
            self.paused = Some(remaining);
            self.end = None;
        } else {
            self.length = self.total(options);
            self.end = Some(now().saturating_add(remaining));
            self.paused = None;
        }
    }

    pub fn skip(&mut self) { *self = Self { rest: !self.rest, ..Default::default() }; }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Daily {
    pub focus: u64,
    pub sessions: u32,
    pub apps: BTreeMap<String, u64>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub timers: HashMap<String, Timer>,
    pub days: BTreeMap<String, Daily>,
    pub launches: HashMap<String, u64>,
    reminders: HashMap<String, u64>,
}

#[derive(Default)]
pub struct Agenda {
    pub history: History,
    pub months: HashMap<String, Month>,
    loaded: bool,
    read_error: Option<String>,
    last_seen: Option<u64>,
    dirty: bool,
    saved: u64,
    pub today: String,
}

impl Agenda {
    fn path() -> std::path::PathBuf { config::local_dir().join("widget-history.json") }

    fn load(&mut self) -> Option<String> {
        if self.loaded { return None; }
        self.loaded = true;
        self.today = Local::now().date_naive().to_string();
        let path = Self::path();
        match config::read(&path) {
            Ok(data) => self.history = data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                if e.kind() == std::io::ErrorKind::InvalidData {
                    let backup = path.with_extension(format!("{}.json", crate::model::new_id("damaged")));
                    if std::fs::rename(&path, &backup).is_ok() {
                        return Some(format!("组件记录格式损坏，原文件已保留到 {}", backup.display()));
                    }
                }
                self.read_error = Some(format!("组件记录读取失败，新记录仅保留到退出。{e}"));
            }
        }
        self.read_error.clone()
    }

    pub fn save(&mut self) -> crate::AppResult {
        if let Some(error) = &self.read_error { return Err(error.clone().into()); }
        if self.loaded {
            self.dirty = true;
            config::write(&Self::path(), &self.history)?;
            self.saved = now();
            self.dirty = false;
        }
        Ok(())
    }

    pub fn reset_usage(&mut self) -> crate::AppResult {
        if let Some(message) = self.load() { return Err(message.into()); }
        if let Some(error) = &self.read_error { return Err(error.clone().into()); }
        for day in self.history.days.values_mut() { day.apps.clear(); }
        self.last_seen = None;
        self.save()
    }

    pub fn timer(&self, id: &str) -> Timer { self.history.timers.get(id).cloned().unwrap_or_default() }

    fn notify(&mut self, panel: &PanelConfig, key: &str, title: &str, due: u64, notices: &mut Vec<String>) {
        let t = now();
        if due > t || t.saturating_sub(due) > 86400 { return; }
        let tag = format!("{}:{key}", panel.id);
        if self.history.reminders.get(&tag) == Some(&due) { return; }
        self.history.reminders.insert(tag, due);
        self.dirty = true;
        notices.push(format!("{} · {title}", panel.title));
    }

    pub fn update(&mut self, cfg: &AppConfig, notices: &mut Vec<String>) {
        let visible = |p: &PanelConfig| !cfg.hidden && p.visible() && !p.collapsed;
        let panels = &cfg.space.panels;
        self.months.retain(|id, _| panels.iter().any(|p| p.id == *id && p.widget.as_deref() == Some("calendar")));
        if !panels.iter().any(|p| matches!(p.widget.as_deref(), Some("activity" | "todo" | "calendar" | "countdown" | "focus" | "launcher"))) {
            self.last_seen = None;
            return;
        }
        if let Some(message) = self.load() { notices.push(message); }
        let today = Local::now().date_naive();
        let t = now();
        let rollover = today.to_string() != self.today;
        if rollover {
            for month in self.months.values_mut() {
                if self.today.starts_with(&month.start.format("%Y-%m").to_string()) { *month = Month::new(today); }
            }
            self.today = today.to_string();
        }
        let old_notices = notices.len();
        if cfg.preferences.usage && panels.iter().any(|p| visible(p) && p.widget.as_deref() == Some("activity")) {
            let elapsed = self.last_seen.replace(t).map_or(0, |v| t.saturating_sub(v));
            if (1..=5).contains(&elapsed) {
                if let Some(app) = super::metrics::foreground() {
                    let day = self.history.days.entry(self.today.clone()).or_default();
                    let counter = day.apps.entry(app).or_default();
                    *counter = counter.saturating_add(elapsed);
                    self.dirty = true;
                }
            }
        } else { self.last_seen = None; }
        let mut paused = false;
        for p in panels {
            if p.hidden {
                if p.widget.as_deref() == Some("focus") {
                    if let Some(timer) = self.history.timers.get_mut(&p.id).filter(|v| v.end.is_some()) {
                        timer.toggle(&p.options);
                        paused = true;
                        self.dirty = true;
                    }
                }
                continue;
            }
            match p.widget.as_deref() {
                Some("todo" | "calendar") => {
                    if p.widget.as_deref() == Some("calendar") && visible(p) {
                        self.months.entry(p.id.clone()).or_insert_with(|| Month::new(today));
                    }
                    for task in p.tasks.iter().filter(|t| !t.done) {
                        if let Some(due) = task.due { self.notify(p, &task.id, &task.text, due, notices); }
                    }
                }
                Some("countdown") => if let Some(due) = deadline(&p.options) {
                    self.notify(p, "target", "已到目标时间", due, notices);
                },
                Some("focus") => {
                    let timer = self.history.timers.entry(p.id.clone()).or_default();
                    if let Some(end) = timer.end.filter(|e| *e <= t) {
                        if !timer.rest {
                            let date = in_local_time(end).map(|v| v.date_naive().to_string()).unwrap_or_else(|| self.today.clone());
                            let day = self.history.days.entry(date).or_default();
                            day.sessions = day.sessions.saturating_add(1);
                            day.focus = day.focus.saturating_add(timer.total(&p.options));
                        }
                        notices.push(format!("{} · {}", p.title, if timer.rest { "休息结束，可以开始下一轮了" } else { "专注完成，起来走走吧" }));
                        timer.skip();
                        self.dirty = true;
                    }
                }
                _ => {}
            }
        }
        while self.history.days.len() > 31 { self.history.days.pop_first(); }
        self.history.reminders.retain(|_, due| t.saturating_sub(*due) <= 2 * 86400);
        if self.dirty && self.read_error.is_none() && (paused || notices.len() != old_notices || t.abs_diff(self.saved) >= 60) {
            if let Err(e) = self.save() { self.saved = t; notices.push(format!("本机组件记录写入失败 · {e}")); }
        }
    }
}

impl Drop for Agenda {
    fn drop(&mut self) { if self.dirty { let _ = self.save(); } }
}
