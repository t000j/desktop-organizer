use super::media::Transport;
use crate::{model::PanelConfig, view::{Frame, Hit, Rect}, widgets::Widgets};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Control {
    Media(Transport), Seek, MusicMode, Focus, Reset, Skip, Month(i32), Day(usize),
    Weather, Refresh, Launch(usize), Recent(usize), Locate(usize), Copy(usize), Star(usize), Clear, Edit,
    Slide(i32), Pause, Apply, Details, Pin,
}

pub fn mini(f: &Frame, p: &PanelConfig) -> bool { p.options.style == "mini" || f.content.h < 132 }

pub fn month_grid(content: Rect) -> Rect {
    let gap = if content.h >= 202 { 54 } else { 34 };
    Rect::new(content.x, content.y + gap, content.w, (content.h - gap).max(1))
}

pub fn month_scroll(content: Rect) -> i32 { (6 * 22 - month_grid(content).h).max(0) }

pub fn month_cell(f: &Frame, index: i32) -> Rect {
    let r = month_grid(f.content);
    let cell_h = (r.h / 6).max(22);
    let col = index % 7;
    Rect::new(r.x + col * r.w / 7, r.y + index / 7 * cell_h - f.offset, (col + 1) * r.w / 7 - col * r.w / 7, cell_h)
}

pub fn parts(f: &Frame, p: &PanelConfig, widgets: &Widgets) -> Vec<(Control, Rect)> {
    use Control::*;
    let r = f.content.inset(5);
    let (x, y, w, h) = (r.x, r.y, r.w, r.h);
    let mid = x + w / 2;
    let right = x + w;
    let bottom = y + h;
    let mut result = Vec::new();
    let mut add = |button, x, y, w, h| result.push((button, Rect::new(x, y, w, h)));
    match p.widget.as_deref() {
        Some("music") => {
            let small = mini(f, p);
            let cx = if small { right - 53 } else { mid };
            let cy = if small { y + h / 2 } else { bottom - 20 };
            let delta = if small { 35 } else { 56 };
            for (n, action) in [(-1, Transport::Previous), (0, Transport::Toggle), (1, Transport::Next)] {
                let size = if n == 0 && !small { 38 } else { 32 };
                add(Media(action), cx + delta * n - size / 2, cy - size / 2, size, size);
            }
            if !small { add(Seek, x + 45, bottom - 62, w - 90, 20); }
            add(MusicMode, x, y, if small { (w - 112).max(0) } else { w }, if small { h } else { h - 66 });
        }
        Some("focus") => {
            let bw = (w / 3).min(104);
            add(Reset, mid - bw / 2 - 64, bottom - 34, 60, 32);
            add(Focus, mid - bw / 2, bottom - 34, bw, 32);
            add(Skip, mid + bw / 2 + 4, bottom - 34, 60, 32);
        }
        Some("calendar") => {
            add(Month(-1), right - 94, y - 3, 26, 27);
            add(Month(0), right - 66, y - 3, 36, 27);
            add(Month(1), right - 28, y - 3, 26, 27);
            if let Some(month) = widgets.agenda.months.get(&p.id) {
                for i in 0..month.days.len() { result.push((Day(i), month_cell(f, month.first + i as i32))); }
            }
        }
        Some("weather") => {
            if p.options.city.is_none() { result.push((Edit, r)); }
            else {
                add(Refresh, right - 29, bottom - 24, 29, 24);
                result.push((Weather, r));
            }
        }
        Some("photos" | "wallpaper") => {
            let wallpaper = p.widget.as_deref() == Some("wallpaper");
            if p.options.source.is_empty() { result.push((Edit, r)); }
            else {
                let album = widgets.albums.get(&p.id);
                let timed = album.is_some_and(|a| a.automatic && a.paths.len() > 1);
                let offset = if timed { 38 } else { 20 };
                let center = if wallpaper { x + 20 + offset } else { mid };
                add(Slide(-1), center - offset - 16, bottom - 29, 32, 28);
                if timed { add(Pause, center - 16, bottom - 29, 32, 28); }
                add(Slide(1), center + offset - 16, bottom - 29, 32, 28);
                if wallpaper && album.is_some_and(|a| a.current().is_some()) { add(Apply, right - 86, bottom - 29, 86, 28); }
            }
        }
        Some("recent") => for n in f.visible(widgets.rows(p)) {
            let cell = f.cell(n);
            add(Locate(n), cell.x + cell.w - 34, cell.y, 32, cell.h);
            add(Recent(n), cell.x, cell.y, cell.w - 34, cell.h);
        },
        Some("launcher") => {
            for n in f.visible(widgets.rows(p)) { result.push((Launch(n), f.cell(n))); }
            if widgets.rows(p) == 0 { result.push((Edit, r)); }
        }
        Some("clipboard") if widgets.clipboard.history => {
            for n in f.visible(widgets.rows(p)) {
                let cell = f.cell(n);
                add(Star(n), cell.x + cell.w - 34, cell.y, 32, cell.h);
                add(Copy(n), cell.x, cell.y, cell.w - 34, cell.h);
            }
        }
        Some("activity") => result.push((Details, r)),
        _ => {}
    }
    result
}

pub fn hit(f: &Frame, p: &PanelConfig, widgets: &Widgets, x: i32, y: i32) -> Hit {
    if !f.content.contains(x, y) || p.collapsed { return Hit::Empty; }
    parts(f, p, widgets).into_iter().find_map(|(b, r)| {
        if matches!(b, Control::Day(_)) && !month_grid(f.content).contains(x, y) { return None; }
        r.contains(x, y).then_some(Hit::Button(b))
    }).unwrap_or_default()
}
