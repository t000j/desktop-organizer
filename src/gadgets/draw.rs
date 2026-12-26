use super::*;
use crate::gadgets::{agenda, controls::{self, Control::*}, markdown::{self, Block}, media::Transport, weather};
use chrono::{Datelike, Local, Timelike};
use std::f32::consts::TAU;

struct Card<'a> {
    d: &'a Renderer, f: &'a Frame, p: &'a PanelConfig, ui: &'a Ui, look: &'a Appearance, c: Palette, data: &'a Widgets, r: Rect,
}

impl Renderer {
    pub(super) fn widget(&self, f: &Frame, p: &PanelConfig, ui: &Ui, look: &Appearance, c: Palette, widgets: &Widgets, assets: &mut Assets) {
        let card = Card { d: self, f, p, ui, look, c, data: widgets, r: f.content.inset(5) };
        match p.widget.as_deref().unwrap_or_default() {
            "clock" => card.clock(),
            "music" => card.music(),
            "weather" => card.weather(),
            "calendar" => card.calendar(),
            "note" => card.note(),
            "todo" => card.todos(),
            "focus" => card.focus(),
            "countdown" => card.countdown(),
            "monitor" => card.monitor(),
            "clipboard" => card.clipboard(),
            "activity" => card.activity(),
            "launcher" => card.launcher(assets),
            "recent" => card.recent(assets),
            "photos" | "wallpaper" => card.album(),
            kind => {
                let result = widgets.plugins.get(kind.trim_start_matches("plugin:")).map(String::as_str).unwrap_or("请在组件中心启用这个插件");
                self.text(&look.font, result, card.r.inset(4), 15, false, false, c.ink, 0.95);
            }
        }
    }
}

impl Card<'_> {
    fn center(&self, s: &str, r: Rect, size: i32, bold: bool, alpha: f32) {
        self.d.text(&self.look.font, s, r, size, bold, true, self.c.ink, alpha);
    }

    fn label(&self, s: &str, r: Rect, size: i32, bold: bool, alpha: f32) {
        self.d.text(&self.look.font, s, r, size, bold, false, self.c.ink, alpha);
    }

    fn hint(&self, s: &str) { self.center(s, self.r, 13, false, 0.75); }

    fn emphasis(&self, button: Control) -> f32 { self.ui.emphasis(&Hit::Button(button)) }

    fn button(&self, rect: Rect, item: Control, text: &str, solid: bool) {
        let hot = self.emphasis(item);
        let (bg, fg) = if solid { (self.c.accent, self.c.accent_ink()) } else { (self.c.ink, self.c.ink) };
        if solid {
            self.d.fill(Rect::new(rect.x + 2, rect.y + 3, rect.w - 4, rect.h), 10, bg, 0.17 + hot * 0.08);
        }
        self.d.fill(rect, 10, bg, if solid { 0.93 + hot * 0.07 } else { 0.055 + hot * 0.09 });
        self.d.outline(rect.inset(1), 9, if solid { 0xFFFFFF } else { self.c.accent }, if solid { 0.19 } else { 0.24 * hot }, 1.);
        self.d.text(&self.look.font, text, rect, 12, true, true, fg, 1.);
    }

    fn bar(&self, r: Rect, progress: f32, color: u32) {
        self.d.fill(r, r.h / 2, self.c.ink, 0.12);
        let filled = (r.w as f32 * progress.clamp(0., 1.)).round() as i32;
        self.d.fill(Rect::new(r.x, r.y, filled, r.h), r.h / 2, color, 0.95);
    }

    fn clock(&self) {
        let (r, c, o) = (self.r, self.c, &self.p.options);
        let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
        let stamp = |s: &str| if o.seconds { s.to_owned() } else { s.get(..5).unwrap_or_default().to_owned() };
        let time = stamp(&self.data.time);
        if o.style == "analog" {
            let side = r.w.min(r.h - 23).max(32);
            let radius = side / 2;
            let y = y - 12;
            let dial = Rect::new(x - radius, y - radius, side, side);
            self.d.fill(dial, radius, if c.light { 0xFFFFFF } else { 0x101D37 }, 0.42);
            self.d.outline(dial.inset(1), radius, c.accent, 0.25, 1.4);
            self.d.outline(dial.inset(4), radius, c.ink, 0.08, 1.);
            let coord = |turn: f32, length: f32| {
                let a = turn * TAU;
                (x + (a.sin() * length).round() as i32, y - (a.cos() * length).round() as i32)
            };
            let rr = radius as f32;
            for i in 0..60 {
                let major = i % 5 == 0;
                if !major && radius < 60 { continue; }
                let angle = i as f32 / 60.;
                let quarter = i % 15 == 0;
                self.d.line(coord(angle, rr * if major { 0.8 } else { 0.87 }), coord(angle, rr * 0.92),
                    if quarter { c.accent } else { c.ink }, if major { 0.91 } else { 0.24 }, if quarter { 2.8 } else if major { 1.8 } else { 1. });
            }
            let now = Local::now();
            let minute = now.minute() as f32 + if o.seconds { now.second() as f32 / 60. } else { 0. };
            self.d.line((x, y), coord((now.hour() as f32 + minute / 60.) / 12., rr * 0.48), c.ink, 0.97, 3.6);
            self.d.line((x, y), coord(minute / 60., rr * 0.73), c.ink, 0.97, 2.5);
            if o.seconds {
                let seconds = now.second() as f32 / 60.;
                self.d.line(coord(seconds, -rr * 0.15), coord(seconds, rr * 0.78), c.accent, 1., 1.4);
            }
            self.d.fill(Rect::new(x - 4, y - 4, 8, 8), 4, c.accent, 1.);
            self.d.fill(Rect::new(x - 2, y - 2, 4, 4), 2, c.accent_ink(), 1.);
            self.center(&self.data.date, Rect::new(r.x, r.y + r.h - 21, r.w, 21), 12, false, 0.72);
            return;
        }
        if o.style == "flip" {
            let previous = stamp(&self.data.previous_time);
            let n = if o.seconds { 3 } else { 2 };
            let gap = 9;
            let w = ((r.w - gap * (n - 1)) / n).min(138);
            let h = (r.h - 32).clamp(32, 102);
            let top = y - h / 2 - 13;
            let t = self.data.flip.map_or(1., |v| (v.elapsed().as_secs_f32() / 0.20).min(1.));
            for (i, num) in time.split(':').enumerate() {
                let left = x - (n * w + (n - 1) * gap) / 2 + i as i32 * (w + gap);
                let tile = Rect::new(left, top, w, h);
                let old = previous.split(':').nth(i).unwrap_or(num);
                let blend = if num != old { t } else { 1. };
                let scale = (1. - 0.72 * (blend * std::f32::consts::PI).sin()).max(0.18);
                self.d.fill(Rect::new(left + 1, top + 3, w - 2, h), 11, c.ink, 0.09);
                self.d.fill(tile, 11, if c.light { 0xFFFFFF } else { 0x121C2E }, 0.78);
                self.d.outline(tile, 11, c.ink, 0.12, 1.);
                let center = point(left + w / 2, top + h / 2);
                unsafe { self.d.rt.SetTransform(&Matrix3x2::scale_around(1., scale, center)); }
                self.d.text("Segoe UI", if blend < 0.5 { old } else { num }, tile, (w * 2 / 3).min(h * 4 / 5), true, true, c.ink, 1.);
                unsafe { self.d.rt.SetTransform(&Matrix3x2::identity()); }
                self.d.line((left, top + h / 2), (left + w, top + h / 2), c.ink, 0.22, 1.);
                for dx in [0, w - 3] { self.d.fill(Rect::new(left + dx, top + h / 2 - 4, 3, 8), 2, c.ink, 0.34); }
            }
            self.center(&self.data.date, Rect::new(r.x, top + h + 5, r.w, 22), 12, false, 0.75);
        } else {
            let size = (r.w / if o.seconds { 5 } else { 3 }).min((r.h - 36).max(28)).min(72);
            self.d.text("Segoe UI", &time, Rect::new(r.x, y - size / 2 - 24, r.w, size + 19), size, true, true, c.ink, 1.);
            let date = Rect::new(x - 75, y + size / 2 - 3, 150, 24);
            self.d.fill(date, 12, c.accent, 0.095);
            self.center(&self.data.date, date, 12, true, 0.84);
        }
    }

    fn music(&self) {
        let (song, r, c) = (&self.data.player.song, self.r, self.c);
        let mini = controls::mini(self.f, self.p);
        let immersive = !mini && self.p.options.style == "immersive" && r.h >= 194;
        let title = if !song.title.is_empty() { song.title.as_str() } else if !song.status.is_empty() { song.status.as_str() }
            else if !song.app.is_empty() { song.app.as_str() } else { "正在连接系统播放器" };
        let artist = if !song.artist.is_empty() { song.artist.as_str() } else if !song.app.is_empty() { song.app.as_str() } else { "Windows 媒体会话" };
        let info = if mini { r.h } else { r.h - 66 };
        let pair = immersive && r.h >= 218 && !self.p.options.source.is_empty();
        let artwork_height = info - if pair { 49 } else if immersive { 30 } else { 0 };
        let side = if mini { if r.w < 265 { 0 } else { 44 } }
            else { (artwork_height - 8).clamp(40, if immersive { 132 } else { 98 }).min(r.w / 2) };
        let rotate = self.p.options.rotate && self.look.motion;
        let art = Rect::new(r.x + 2, r.y + (artwork_height - side) / 2, side, side);
        if side > 0 {
            let radius = if rotate { side / 2 } else { 11 };
            self.d.fill(Rect::new(art.x + 1, art.y + 3, side, side), radius, 0x081530, if c.light { 0.12 } else { 0.3 });
            self.d.fill(art, radius, c.accent, 0.15);
            if let Some(pic) = &song.cover {
                let print = if rotate && side >= 64 {
                    self.d.fill(art, radius, 0x141824, 1.);
                    for n in (3..side / 9).step_by(3) { self.d.outline(art.inset(n), radius, 0xCDD3FD, 0.17, 1.); }
                    art.inset(side / 9)
                } else { art };
                let _ = self.d.photo(print, print, &pic.image, radius, 1., if rotate { self.data.player.angle } else { 0. });
                if rotate && side >= 64 {
                    self.d.fill(Rect::new(art.x + radius - 4, art.y + radius - 4, 8, 8), 4, 0x0A1220, 0.96);
                    self.d.outline(Rect::new(art.x + radius - 4, art.y + radius - 4, 8, 8), 4, 0xFFFFFF, 0.45, 1.);
                }
            } else {
                let gap = (side / 10).max(4);
                for (i, v) in [2, 4, 6, 3, 2].into_iter().enumerate() {
                    let height = v * gap;
                    self.d.fill(Rect::new(art.x + side / 2 + (i as i32 - 2) * gap - gap / 4, art.y + (side - height) / 2,
                        gap / 2, height), gap / 4, if c.light { mix(c.ink, c.accent) } else { c.ink }, 0.86);
                }
            }
            self.d.outline(art, radius, c.ink, 0.13, 1.);
        }
        let tx = r.x + if side == 0 { 0 } else { side + 16 };
        let tw = r.x + r.w - tx - if mini { 112 } else { 2 };
        let y = r.y + artwork_height / 2;
        self.label(title, Rect::new(tx, y - 24, tw, 25), if immersive { 18 } else { 14 }, true, 1.);
        self.label(artist, Rect::new(tx, y + 3, tw, 21), 12, false, 0.72);
        if immersive {
            let lyrics = self.data.lyrics.get(&self.p.id);
            let line = |offset| lyrics.map_or("", |l| l.line(offset));
            let text = if self.p.options.source.is_empty() { "在组件设置里选择本地 LRC" } else { line(0) };
            let color = if c.light { mix(c.accent, c.ink) } else { c.accent };
            let clip = Rect::new(r.x, r.y + artwork_height, r.w, info - artwork_height);
            let t = lyrics.and_then(|l| l.transition).map_or(1., |v| (v.elapsed().as_secs_f32() / 0.18).min(1.));
            let shift = (22. * (1. - t).powi(2)).round() as i32;
            let row = |dy| Rect::new(r.x, clip.y + shift + dy, r.w, 24);
            unsafe { self.d.rt.PushAxisAlignedClip(&bounds(clip), D2D1_ANTIALIAS_MODE_ALIASED); }
            if shift > 0 { self.center(line(-1), row(-22), 13, false, 1. - t); }
            self.d.text(&self.look.font, text, row(0), 14, true, true, color, 0.55 + 0.43 * t);
            if pair { self.center(line(1), row(22), 12, false, 0.6); }
            unsafe { self.d.rt.PopAxisAlignedClip(); }
        }
        for (button, rect) in controls::parts(self.f, self.p, self.data) {
            match button {
                Media(action) => {
                    let main = action == Transport::Toggle;
                    let hot = self.emphasis(button);
                    if main {
                        let rim = rect.inset(-(hot * 3.).round() as i32);
                        self.d.fill(rim, 23, c.accent, 0.19 * hot);
                        self.d.fill(rect, 20, c.accent, 0.94 + hot * 0.06);
                        self.d.outline(rect.inset(1), 20, 0xFFFFFF, 0.25, 1.);
                    }
                    else { self.d.fill(rect, 16, c.ink, hot * 0.12); }
                    let (x, y) = (rect.x + rect.w / 2, rect.y + rect.h / 2);
                    let fg = if main { c.accent_ink() } else { c.ink };
                    if main && song.playing {
                        for dx in [-5, 2] { self.d.fill(Rect::new(x + dx, y - 7, 4, 14), 1, fg, 1.); }
                    } else {
                        let direction = if action == Transport::Previous { -1 } else { 1 };
                        let size = if main { 7 } else { 6 };
                        for i in 0..size * 2 {
                            let length = size * 2 - i;
                            let x = x + (i - size + if main { 2 } else { -1 }) * direction;
                            self.d.line((x, y - length / 2), (x, y + (length + 1) / 2), fg, 0.99, 1.4);
                        }
                        if !main { self.d.line((x + 6 * direction, y - 6), (x + 6 * direction, y + 6), fg, 1., 2.); }
                    }
                }
                Seek => {
                    let f = if song.length > 0 { song.position() as f32 / song.length as f32 } else { 0. };
                    self.bar(Rect::new(rect.x, rect.y + 8, rect.w, 4), f, c.accent);
                    if song.seekable && self.emphasis(button) > 0. {
                        self.d.fill(Rect::new(rect.x + (f * rect.w as f32) as i32 - 4, rect.y + 6, 8, 8), 4, c.accent, 1.);
                    }
                    self.center(&agenda::clock(song.position() / 1000), Rect::new(r.x, rect.y, 42, 20), 11, false, 0.7);
                    let total = if song.length == 0 { "—".into() } else { agenda::clock(song.length / 1000) };
                    self.center(&total, Rect::new(rect.x + rect.w + 3, rect.y, 42, 20), 11, false, 0.7);
                }
                _ => {}
            }
        }
    }

    fn sky(&self, x: i32, y: i32, code: u32, day: bool) {
        let sun = if day { if self.c.light { 0xE99427 } else { 0xFFDA85 } } else { 0xDFE7FA };
        if code < 3 {
            let (cx, cy) = if code == 0 { (x, y) } else { (x - 8, y - 7) };
            self.d.fill(Rect::new(cx - 19, cy - 19, 38, 38), 19, sun, 0.13);
            self.d.fill(Rect::new(cx - 11, cy - 11, 22, 22), 11, sun, 0.98);
            if day {
                for i in 0..8 {
                    let a = TAU * i as f32 / 8.;
                    let at = |length: f32| (cx + (a.sin() * length).round() as i32, cy - (a.cos() * length).round() as i32);
                    self.d.line(at(14.), at(18.), sun, 0.96, 2.);
                }
            } else { self.d.fill(Rect::new(cx - 4, cy - 14, 18, 18), 9, 0x374570, 0.94); }
        }
        if code > 0 {
            let cloud = if self.c.light { 0x7798B1 } else { 0xDBECFF };
            self.d.fill(Rect::new(x - 10, y - 11, 22, 22), 11, cloud, 1.);
            self.d.fill(Rect::new(x - 18, y - 3, 38, 16), 8, cloud, 1.);
            if code >= 51 {
                for dx in [-10, 0, 10] {
                    if matches!(code, 71..=77 | 85 | 86) { self.d.fill(Rect::new(x + dx, y + 16, 4, 4), 2, cloud, 1.); }
                    else { self.d.line((x + dx, y + 16), (x + dx - 3, y + 22), if code >= 95 { sun } else { cloud }, 0.97, 1.6); }
                }
            }
        }
    }

    fn weather(&self) {
        let (r, o) = (self.r, &self.p.options);
        let Some(city) = &o.city else { self.hint("选择城市，显示本地时间和天气"); return };
        let Some(slot) = self.data.weather.get(city) else { self.hint("点击前往系统与隐私，开启联网天气"); return };
        let Some(data) = &slot.data else {
            self.hint(if slot.error.is_empty() { "正在更新天气…" } else { "更新失败，点击查看详情" });
            self.center("↻", Rect::new(r.x + r.w - 29, r.y + r.h - 24, 29, 24), 18, false, 0.9);
            return;
        };
        let (x, y, w, h) = (r.x, r.y, r.w, r.h);
        let city_name = city.name.split(" · ").next().unwrap_or(&city.name);
        let condition = weather::condition(data.code);
        let time = self.data.time.get(..5).unwrap_or_default();
        let text = o.style == "text" || h < 126;
        let air = data.air.map_or_else(|| "AQI —".to_owned(), |aqi| format!("US AQI {aqi}"));
        let cached = !slot.error.is_empty() || crate::model::now().saturating_sub(data.updated) > 3700;
        if h < 80 {
            self.center(&format!("{time}   {city_name}   {condition}  {}°", data.degrees), Rect::new(x, y, w, h - 25), 14, true, 1.);
            let info = if cached { "缓存" } else { "Open-Meteo" };
            self.label(&format!("{info}   ·   {air}"), Rect::new(x + 4, y + h - 24, w - 37, 24), 11, false, 0.8);
            self.button(Rect::new(x + w - 29, y + h - 24, 29, 24), Refresh, "↻", false);
            return;
        }
        if text {
            self.center(&format!("{time}    {city_name}    {condition}   {}°", data.degrees),
                Rect::new(x, y + h / 2 - 38, w, 36), if w > 270 { 19 } else { 15 }, true, 1.);
            self.center(&format!("{}    {air}", self.data.date), Rect::new(x, y + h / 2 - 2, w, 21), 12, false, 0.76);
        } else {
            let forecast = h >= 157;
            let hh = if forecast { (h - 103).clamp(54, 94) } else { (h - 45).min(80) };
            if o.style == "combined" {
                self.d.text("Segoe UI", time, Rect::new(x + 3, y, w / 2, hh - 17), (hh * 3 / 5).clamp(22, 40), true, false, self.c.ink, 1.);
                self.label(&self.data.date, Rect::new(x + 5, y + hh - 20, w / 2, 20), 12, false, 0.8);
            } else {
                self.label(city_name, Rect::new(x + 4, y, w / 2, hh - 18), 20, true, 0.99);
                self.label(&format!("湿度 {}%", data.humidity), Rect::new(x + 5, y + hh - 20, w / 2, 20), 12, false, 0.77);
            }
            if w >= 268 { self.sky(x + w - 104, y + hh / 2, data.code, data.day); }
            self.center(&format!("{}°", data.degrees), Rect::new(x + w - 74, y, 74, hh - 17), 30, true, 1.);
            self.center(condition, Rect::new(x + w - 74, y + hh - 20, 74, 20), 12, false, 0.84);
            self.label(&format!("{city_name}     {air}     {} km/h", data.wind), Rect::new(x + 5, y + hh, w - 10, 23), 11, false, 0.74);
            if forecast {
                let count = if w >= 294 { 7 } else { 4 };
                let top = y + hh + 26;
                for (index, day) in data.days.iter().take(count).enumerate() {
                    let cw = w / count as i32;
                    let left = x + index as i32 * cw;
                    let day_card = Rect::new(left + 1, top, cw - 2, 53);
                    self.d.fill(day_card, 9, if self.c.light { 0xFFFFFF } else { 0xE3F2FF },
                        if self.c.light { 0.45 } else { 0.085 });
                    if index == 0 { self.d.outline(day_card.inset(1), 8, self.c.accent, 0.54, 1.3); }
                    self.center(day.weekday(), Rect::new(left, top, cw, 17), 10, false, 0.74);
                    self.center(weather::condition(day.code), Rect::new(left, top + 17, cw, 17), 11, true, 0.95);
                    self.center(&format!("{}°/{}°", day.high, day.low), Rect::new(left, top + 34, cw, 17), 10, false, 0.86);
                }
            }
        }
        let line = if cached { "离线缓存 · Open-Meteo · CAMS" } else { "Open-Meteo · CAMS" };
        self.label(line, Rect::new(x + 4, y + h - 20, w - 38, 20), 10, false, 0.79);
        self.button(Rect::new(x + w - 29, y + h - 24, 29, 24), Refresh, "↻", false);
    }

    fn calendar(&self) {
        let (r, c) = (self.r, self.c);
        let Some(month) = self.data.agenda.months.get(&self.p.id) else { return };
        let today = Local::now().date_naive();
        self.label(&format!("{} 年 {} 月", month.start.year(), month.start.month()), Rect::new(r.x, r.y - 3, r.w - 96, 26), 16, true, 0.98);
        for (button, rect) in controls::parts(self.f, self.p, self.data) {
            if let Month(n) = button { self.button(rect, button, match n { -1 => "‹", 0 => "今天", _ => "›" }, false); }
        }
        let content = self.f.content;
        if content.h >= 202 {
            for (n, label) in ["一", "二", "三", "四", "五", "六", "日"].into_iter().enumerate() {
                let x = content.x + n as i32 * content.w / 7;
                self.center(label, Rect::new(x, content.y + 31, content.w / 7, 20), 11, false, 0.58);
            }
        }
        let tasks: std::collections::HashSet<_> = self.p.tasks.iter().filter(|v| !v.done).filter_map(|v| agenda::in_local_time(v.due?))
            .map(|dt| dt.date_naive()).collect();
        let viewport = controls::month_grid(content);
        unsafe { self.d.rt.PushAxisAlignedClip(&bounds(viewport), D2D1_ANTIALIAS_MODE_ALIASED); }
        for (idx, day) in month.days.iter().enumerate() {
            let rect = controls::month_cell(self.f, month.first + idx as i32);
            if !rect.intersects(viewport) { continue; }
            let today = day.date == today;
            let mut fg = if today { c.accent_ink() } else { c.ink };
            let hot = self.emphasis(Day(idx));
            if today { self.d.fill(rect.inset(1), 10, c.accent, 0.99); }
            else if hot > 0. { self.d.fill(rect.inset(1), 9, c.ink, hot * 0.12); }
            let custom = self.p.options.holidays.get(&day.date.to_string());
            let label = custom.unwrap_or(&day.label);
            let special = custom.is_some() || day.holiday;
            let detail = !label.is_empty() && rect.h >= 34;
            let date = Rect::new(rect.x, rect.y, rect.w, if detail { rect.h - 15 } else { rect.h });
            if special && !today { fg = if c.light { 0xAB4157 } else { 0xFFB5BC }; }
            let font = (date.h - 3).clamp(9, 14);
            self.d.text("Segoe UI", &day.date.day().to_string(), date, font, today || special, true, fg, 1.);
            if detail {
                self.d.text(&self.look.font, label, Rect::new(rect.x, rect.y + rect.h - 18, rect.w, 16), 10, special, true, fg, 0.76);
            }
            if tasks.contains(&day.date) {
                self.d.fill(Rect::new(rect.x + rect.w - 8, rect.y + 5, 4, 4), 2, if today { fg } else { c.accent }, 1.);
            }
        }
        unsafe { self.d.rt.PopAxisAlignedClip(); }
    }

    fn note(&self) {
        if self.p.note.is_empty() { self.hint("双击写下备忘"); return; }
        let lines = markdown::lines(&self.p.note, self.f.content.w);
        for n in self.f.visible(lines.len()) {
            let line = &lines[n];
            let mut r = self.f.cell(n);
            r.x += 7;
            r.w -= 14;
            let heading = matches!(line.block, Block::Title | Block::Subtitle);
            let color = match line.block {
                Block::Divider => {
                    self.d.line((r.x, r.y + 10), (r.x + r.w, r.y + 10), self.c.ink, 0.15, 1.);
                    continue;
                }
                Block::Quote => {
                    self.d.fill(Rect::new(r.x, r.y, 3, r.h), 1, self.c.accent, 0.83);
                    r.x += 9; r.w -= 9;
                    self.c.ink
                }
                Block::Code => { self.d.fill(r.inset(-2), 3, self.c.ink, 0.08); self.c.ink }
                _ => self.c.ink,
            };
            if line.text.is_empty() { continue; }
            let face = if line.block == Block::Code { "Consolas" } else { self.look.font.as_str() };
            let Ok(font) = self.d.font(face, line.size(), heading, false, false) else { continue };
            unsafe {
                let Ok(layout) = self.d.dw.CreateTextLayout(&line.text, &font, r.w as f32, r.h as f32) else { continue };
                for &(style, start, length) in &line.runs {
                    let range = DWRITE_TEXT_RANGE { startPosition: start, length };
                    let _ = match style {
                        'b' => layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range),
                        'i' => layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range),
                        'c' => layout.SetFontFamilyName(w!("Consolas"), range),
                        _ => layout.SetStrikethrough(true, range),
                    };
                }
                self.d.brush.SetColor(&rgba(color, if line.block == Block::Quote { 0.7 } else { 0.98 }));
                self.d.rt.DrawTextLayout(point(r.x, r.y), &layout, &self.d.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    fn todos(&self) {
        let (tasks, c) = (&self.p.tasks, self.c);
        if tasks.is_empty() { self.hint("点击 ＋ 添加第一件待办"); return; }
        let done = tasks.iter().filter(|v| v.done).count();
        self.bar(Rect::new(self.r.x, self.f.content.y, self.r.w, 2), done as f32 / tasks.len() as f32, c.accent);
        for pos in self.f.visible(tasks.len()) {
            let task = &tasks[pos];
            let cell = self.f.cell(pos);
            let hover = self.ui.emphasis(&Hit::Task(pos));
            if hover > 0. { self.d.fill(cell, 8, c.ink, 0.08 * hover); }
            let check = Rect::new(cell.x + 6, cell.y + 11, 16, 16);
            self.d.outline(check, 5, c.accent, 0.92, 1.4);
            if task.done {
                self.d.fill(check, 5, c.accent, 1.);
                self.d.text("Segoe UI Symbol", "✓", check, 11, true, true, c.accent_ink(), 1.);
            }
            let h = if task.due.is_some() { 22 } else { cell.h };
            self.label(&task.text, Rect::new(cell.x + 32, cell.y, cell.w - 37, h), 14, false, if task.done { 0.48 } else { 0.96 });
            if let Some(due) = task.due {
                let overdue = !task.done && due < crate::model::now();
                let color = if overdue { if c.light { 0xA22744 } else { 0xFFADB3 } } else { c.ink };
                let text = format!("{}{}", if overdue { "已逾期 · " } else { "" }, widgets::modified(due));
                self.d.text(&self.look.font, &text, Rect::new(cell.x + 32, cell.y + 21, cell.w - 36, 16), 11, false, false, color, 0.75);
            }
        }
    }

    fn focus(&self) {
        let timer = self.data.agenda.timer(&self.p.id);
        let left = timer.remaining(&self.p.options);
        let (r, c) = (self.r, self.c);
        let label = if timer.rest { "休息" } else { "专注" };
        let today = self.data.agenda.history.days.get(&self.data.agenda.today);
        if r.h >= 120 {
            self.center(&format!("{label}   ·   今天完成 {} 轮", today.map_or(0, |day| day.sessions)),
                Rect::new(r.x, r.y, r.w, 22), 12, false, 0.72);
        }
        let top = if r.h >= 120 { r.y + 21 } else { r.y };
        let height = (r.y + r.h - top - if r.h >= 74 { 49 } else { 34 }).max(16);
        self.d.text("Segoe UI", &agenda::clock(left), Rect::new(r.x, top, r.w, height),
            (height * 3 / 4).clamp(16, 54), true, true, c.ink, 1.);
        if r.h >= 74 {
            self.bar(Rect::new(r.x + 12, r.y + r.h - 46, r.w - 24, 4), 1. - left as f32 / timer.total(&self.p.options).max(1) as f32, c.accent);
        }
        for (action, rect) in controls::parts(self.f, self.p, self.data) {
            let text = match action { Reset => "重置", Skip => "跳过", _ if timer.end.is_some() => "暂停", _ if timer.rest => "开始休息", _ => "开始专注" };
            self.button(rect, action, text, action == Focus);
        }
    }

    fn countdown(&self) {
        let Some(target) = agenda::deadline(&self.p.options) else { self.hint("双击选择纪念日或截止日期"); return };
        let now = crate::model::now();
        let seconds = target.abs_diff(now);
        let remaining = seconds % 86400;
        let days = seconds / 86400;
        let value = if days == 0 { format!("{:02}:{:02}:{:02}", remaining / 3600, remaining / 60 % 60, remaining % 60) }
            else { format!("{days} 天  {:02} 时  {:02} 分", remaining / 3600, remaining / 60 % 60) };
        let r = self.r;
        let y = r.y + r.h / 2;
        let size = if days > 0 { (r.w / 12).clamp(15, 32) } else { 34 };
        self.center(&value, Rect::new(r.x, (y - 37).max(r.y), r.w, 49.min(r.h - 21)), size.min((r.h - 22) * 3 / 4), true, 1.);
        let label = if now > target { "已过去" } else { "倒计时" };
        self.center(&format!("{label}    {}", widgets::modified(target)), Rect::new(r.x, (y + 15).min(r.y + r.h - 21), r.w, 21), 12, false, 0.73);
    }

    fn monitor(&self) {
        let d = &self.data.monitor.data;
        let (r, c) = (self.r, self.c);
        let compact = r.h < 145;
        let cards = r.w >= 250 && r.h >= 151;
        let step = ((r.h - 26) / if compact { 2 } else { 4 }).clamp(20, 52);
        let tones = if c.light { [c.accent, 0x825CCC, 0x188875, 0xC7762A] } else { [mix(c.accent, 0xC1E0FF), 0xBBA5FF, 0x8EDBC4, 0xEFB97F] };
        for (i, (name, value)) in [("CPU", d.cpu), ("GPU", d.gpu), ("内存", d.memory), ("系统盘", d.disk)].into_iter().enumerate() {
            let color = tones[i];
            let value_text = value.map_or("—".into(), |v| format!("{v}%"));
            if cards {
                let (w, h) = ((r.w - 8) / 2, (r.h - 36) / 2);
                let x = r.x + (i as i32 % 2) * (w + 8);
                let y = r.y + (i as i32 / 2) * (h + 8);
                let tile = Rect::new(x, y, w, h);
                self.d.fill(tile, 11, if c.light { 0xFFFFFF } else { 0xD4E2FF }, if c.light { 0.55 } else { 0.069 });
                self.d.outline(tile, 11, c.ink, 0.075, 1.);
                self.label(name, Rect::new(x + 11, y + 5, w - 74, 21), 12, true, 0.77);
                self.center(&value_text, Rect::new(x + w - 61, y + 4, 55, 23), 15, true, 0.99);
                let history = &self.data.monitor.recent;
                let base = y + h - 10;
                self.d.line((x + 11, base), (x + w - 11, base), c.ink, 0.11, 1.);
                let mut last = None;
                for (n, values) in history.iter().enumerate() {
                    let Some(v) = values[i] else { last = None; continue };
                    let sx = x + w - 11 - (history.len() - n - 1) as i32 * (w - 22) / 35;
                    let sy = base - (h - 41) * v.min(100) as i32 / 100;
                    if let Some(prev) = last { self.d.line(prev, (sx, sy), color, 0.89, 1.7); }
                    last = Some((sx, sy));
                }
                if let Some((sx, sy)) = last { self.d.fill(Rect::new(sx - 2, sy - 2, 4, 4), 2, color, 1.); }
                continue;
            }
            let (col, row, width) = if compact { (i as i32 % 2, i as i32 / 2, r.w / 2) } else { (0, i as i32, r.w) };
            let (x, y) = (r.x + width * col, r.y + step * row);
            self.label(name, Rect::new(x + 2, y, width - 54, 20), 12, true, 0.83);
            self.center(&value_text, Rect::new(x + width - 45, y, 43, 20), 12, true, 0.95);
            if step >= 26 { self.bar(Rect::new(x + 2, y + 21, width - 12, 4), value.unwrap_or_default() as f32 / 100., color); }
        }
        let hint = if d.speed.is_empty() { "正在采集网络速率…" } else { &d.speed };
        self.center(hint, Rect::new(r.x, r.y + r.h - 22, r.w, 22), 12, false, 0.85);
    }

    fn activity(&self) {
        let (r, c) = (self.r, self.c);
        let today = self.data.agenda.history.days.get(&self.data.agenda.today);
        let detail = format!("今日专注   {}    ·    {} 轮", agenda::duration(today.map_or(0, |v| v.focus)), today.map_or(0, |v| v.sessions));
        self.label(&detail, Rect::new(r.x + 3, r.y, r.w - 6, 30), 15, true, 1.);
        let mut apps: Vec<_> = today.filter(|_| self.data.usage_enabled).into_iter().flat_map(|day| day.apps.iter()).collect();
        apps.sort_by_key(|(_, v)| std::cmp::Reverse(**v));
        let sum = apps.iter().fold(0u64, |acc, (_, seconds)| acc.saturating_add(**seconds));
        if apps.is_empty() {
            let text = if self.data.usage_enabled { "等待活跃应用记录" } else { "前台应用统计已关闭" };
            self.center(text, Rect::new(r.x, r.y + 33, r.w, 26), 12, false, 0.65);
        }
        for (i, (name, seconds)) in apps.into_iter().take(((r.h - 50) / 36).max(0) as usize).enumerate() {
            let y = r.y + 34 + i as i32 * 36;
            self.label(name, Rect::new(r.x + 3, y, r.w - 110, 22), 12, true, 0.95);
            self.label(&agenda::duration(*seconds), Rect::new(r.x + r.w - 106, y, 106, 22), 11, false, 0.7);
            self.bar(Rect::new(r.x + 3, y + 24, r.w - 6, 4), *seconds as f32 / sum.max(1) as f32, c.accent);
        }
        if r.h > 90 { self.center("查看本机记录  ›", Rect::new(r.x, r.y + r.h - 20, r.w, 20), 11, false, 0.6); }
    }

    fn clipboard(&self) {
        let clips = &self.data.clipboard;
        if !clips.enabled { self.hint("请在系统与隐私中开启剪贴板"); return; }
        if !clips.history {
            if clips.current.is_empty() { self.hint("没有可显示的文本"); }
            else { self.label(&clips.current, self.r.inset(4), 14, false, 0.93); }
            return;
        }
        if clips.lines.is_empty() { self.hint("复制文本后会显示在这里"); return; }
        for (button, rect) in controls::parts(self.f, self.p, self.data) {
            let hot = self.emphasis(button);
            if hot > 0. { self.d.fill(rect, 8, self.c.ink, 0.09 * hot); }
            match button {
                Copy(n) => self.label(&clips.lines[n].text.replace(['\r', '\n'], " "), rect.inset(5), 13, false, 0.93),
                Star(n) => {
                    let star = if clips.lines[n].favorite { "★" } else { "☆" };
                    self.d.text("Segoe UI Symbol", star, rect, 16, true, true, self.c.accent, 1.);
                }
                _ => {}
            }
        }
    }

    fn recent(&self, assets: &mut Assets) {
        let rows = self.data.recent.get(&self.p.id).map(Vec::as_slice).unwrap_or_default();
        if rows.is_empty() {
            self.hint(match self.p.options.style.as_str() {
                "favorites" => "在文件右键菜单中添加收藏", "modified" => "暂无可用文件",
                "windows" if !self.data.recent_enabled => "请在系统与隐私中开启最近访问",
                "windows" => "Windows 暂无可用的最近文档",
                _ => "从整理器打开的文件会显示在这里",
            });
            return;
        }
        for (button, rect) in controls::parts(self.f, self.p, self.data) {
            let hot = self.emphasis(button);
            if hot > 0. { self.d.fill(rect, 8, self.c.ink, 0.09 * hot); }
            match button {
                Locate(_) => self.center("↗", rect, 15, false, 0.79),
                Recent(n) => {
                    let row = &rows[n];
                    if let Some(image) = assets.get(row, px(32, self.f.dpi), true) {
                        let _ = self.d.image(Rect::new(rect.x + 3, rect.y + 6, 32, 32), image);
                    }
                    self.label(&row.name, Rect::new(rect.x + 44, rect.y + 2, rect.w - 48, 22), 13, true, 0.95);
                    let info = format!("修改于 {}  ·  {}", widgets::modified(row.modified), row.size_text());
                    self.label(&info, Rect::new(rect.x + 44, rect.y + 23, rect.w - 48, 18), 11, false, 0.6);
                }
                _ => {}
            }
        }
    }

    fn launcher(&self, assets: &mut Assets) {
        let tiles = self.data.tiles.get(&self.p.id).map(Vec::as_slice).unwrap_or_default();
        if tiles.is_empty() { self.hint("拖入程序，或点击添加启动项"); return; }
        let dock = self.p.options.style == "dock";
        let icons = self.data.icons.get(&self.p.id);
        if dock { self.d.fill(self.f.content.inset(1), 18, self.c.ink, 0.055); }
        for pos in self.f.visible(tiles.len()) {
            let tile = &tiles[pos];
            let cell = self.f.cell(pos);
            let hot = self.emphasis(Launch(pos));
            let nearby = if dock {
                [pos.checked_sub(1), Some(pos + 1)].into_iter().flatten()
                    .filter(|n| *n / self.f.cols == pos / self.f.cols).map(|i| self.emphasis(Launch(i))).fold(0., f32::max)
            } else { 0. };
            let side = (self.f.icon + (hot * 8. + nearby * 3.) as i32).min(cell.w - 4);
            let pic = Rect::new(cell.x + (cell.w - side) / 2, cell.y + self.f.icon + 8 - side, side, side);
            if hot > 0. { self.d.fill(cell, 11, self.c.ink, hot * 0.08); }
            let index = tile.indices[0];
            let group = tile.indices.len() > 1 || tile.label != self.p.options.shortcuts[index].label;
            if group {
                self.d.fill(pic.inset(2), 11, self.c.accent, 0.23);
                let mini = (side - 12) / 2;
                for (n, &idx) in tile.indices.iter().take(4).enumerate() {
                    let icon = icons.and_then(|icons| icons.get(idx)).and_then(Option::as_ref);
                    let target = Rect::new(pic.x + 5 + n as i32 % 2 * (mini + 2), pic.y + 5 + n as i32 / 2 * (mini + 2), mini, mini);
                    if let Some(image) = icon.and_then(|v| assets.get(v, px(32, self.f.dpi), true)) {
                        let _ = self.d.image(target, image);
                    } else { self.d.fill(target.inset(1), 4, self.c.accent, 0.8); }
                }
            } else {
                let icon = icons.and_then(|icons| icons.get(index)).and_then(Option::as_ref);
                if let Some(image) = icon.and_then(|v| assets.get(v, px(self.f.icon + 8, self.f.dpi), true)) {
                    let _ = self.d.image(pic, image);
                } else {
                    self.d.fill(pic.inset(3), 11, self.c.accent, 0.22);
                    self.center(&tile.label.chars().take(1).collect::<String>(), pic, side / 2, true, 0.94);
                }
            }
            self.center(&tile.label, Rect::new(cell.x, cell.y + self.f.icon + 9, cell.w, 22), 12, false, 0.95);
        }
    }

    fn album(&self) {
        let (r, c) = (self.r, self.c);
        let Some(album) = self.data.albums.get(&self.p.id) else { return };
        if self.p.options.source.is_empty() { self.hint("点击选择本地图片文件夹"); return; }
        let polaroid = self.p.options.style == "polaroid" && r.h > 155;
        let area = Rect::new(r.x, r.y, r.w, r.h - 36);
        let pic = if polaroid { Rect::new(area.x + 8, area.y + 8, area.w - 16, area.h - 40) } else { area };
        if polaroid {
            self.d.fill(area, 6, 0xFFFBF1, 0.96);
            let caption = album.current().map(name).unwrap_or_default();
            self.d.text(&self.look.font, &caption, Rect::new(area.x + 7, area.y + area.h - 31, area.w - 14, 28), 12, false, true, 0x26323F, 0.94);
        }
        let radius = if polaroid { 2 } else { 13 };
        if let Some(prior) = &album.previous { let _ = self.d.photo(pic, pic, &prior.image, radius, 1., 0.); }
        if let Some(photo) = &album.photo {
            let _ = self.d.photo(pic, pic, &photo.image, radius, album.fade(), 0.);
            let number = format!("{} / {}", album.index + 1, album.paths.len());
            let position = Rect::new(pic.x + pic.w - 77, pic.y + 9, 68, 22);
            if pic.h >= 40 {
                self.d.fill(position, 11, 0x111824, 0.55);
                self.d.text("Segoe UI", &number, position, 11, true, true, 0xFFFFFF, 1.);
            }
            if self.p.widget.as_deref() == Some("wallpaper") && pic.h >= 40 {
                let mode = if !album.automatic { "仅预览" } else if album.paths.len() < 2 { "单张图片" }
                    else if album.paused { "已暂停" } else { "自动轮换" };
                let badge = Rect::new(pic.x + 9, position.y, 68, 22);
                self.d.fill(badge, 11, 0x111824, 0.55);
                self.d.text(&self.look.font, mode, badge, 11, false, true, 0xFFFFFF, 1.);
            }
        } else if album.previous.is_none() {
            let label = if album.error.is_empty() { "正在读取照片…" } else { &album.error };
            self.d.text(&self.look.font, label, pic, 12, false, true, if polaroid { 0x253143 } else { c.ink }, 0.85);
        }
        for (action, rect) in controls::parts(self.f, self.p, self.data) {
            let title = match action {
                Slide(-1) => "‹", Slide(_) => "›", Apply => "设为壁纸", Pause if album.paused => "▶", _ => "Ⅱ",
            };
            self.button(rect, action, title, action == Apply);
        }
    }
}
