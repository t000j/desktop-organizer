use crate::{
    file_ops::Row, layout::{dip, monitor, visible_h, HEADER}, model::{Appearance, PanelConfig, ViewMode, Workspace},
};
use crate::gadgets::controls::Control;
use std::{collections::HashSet, sync::Arc, time::Instant};

#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: i32, pub y: i32, pub w: i32, pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self { Self { x, y, w, h } }
    pub fn contains(self, x: i32, y: i32) -> bool { x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h }
    pub fn intersects(self, other: Rect) -> bool {
        self.x < other.x + other.w && self.y < other.y + other.h && other.x < self.x + self.w && other.y < self.y + self.h
    }
    pub fn inset(self, d: i32) -> Self { Self::new(self.x + d, self.y + d, self.w - d * 2, self.h - d * 2) }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Hit {
    #[default] Empty, Header, Fold, Add, Menu, Search, Up, Filter, Next, Tab(String), Item(usize), Task(usize), Scroll, Resize(i32, i32),
    Button(Control),
}

#[derive(Default)]
pub struct Ui {
    pub selected: HashSet<String>,
    pub anchor: Option<String>,
    pub focus: Option<String>,
    pub filter: String,
    order: Arc<[usize]>,
    unfiltered: bool,
    pub folder: Option<String>,
    pub scroll: i32,
    pub hover: Hit,
    pub drop_over: bool,
    pub placement: Option<String>,
    pub marquee: Option<Rect>,
    pub error: Option<String>,
    pub widget_rows: usize,
    pub compact_music: bool,
    pub previous_hover: Hit,
    pub transition: Option<Instant>,
}

impl Ui {
    // 排序和筛选结果只随目录内容或筛选条件改变，鼠标移动和动画帧共享这一份映射。
    pub fn reindex(&mut self, rows: &[Row]) {
        let query = self.filter.trim().to_lowercase();
        if query.is_empty() {
            if !self.unfiltered || self.order.len() != rows.len() { self.order = (0..rows.len()).collect::<Vec<_>>().into(); }
            self.unfiltered = true;
        } else {
            self.order = rows.iter().enumerate().filter_map(|(i, r)| r.matches(&query).then_some(i)).collect::<Vec<_>>().into();
            self.unfiltered = false;
        }
        if !self.selected.is_empty() || self.focus.is_some() || self.anchor.is_some() {
            // 目录刷新和标签变更也会改变筛选结果，文件操作只能作用于仍在列表里的项目。
            let visible: HashSet<_> = self.order.iter().map(|&i| rows[i].path.as_str()).collect();
            self.selected.retain(|path| visible.contains(path.as_str()));
            if self.focus.as_deref().is_some_and(|path| !visible.contains(path)) { self.focus = None; }
            if self.anchor.as_deref().is_some_and(|path| !visible.contains(path)) { self.anchor = None; }
        }
    }

    pub fn hover_to(&mut self, next: Hit, animate: bool) {
        self.previous_hover = std::mem::replace(&mut self.hover, next);
        self.transition = animate.then(Instant::now);
    }

    pub fn emphasis(&self, item: &Hit) -> f32 {
        let t = self.transition.map_or(1., |start| (start.elapsed().as_secs_f32() / 0.18).min(1.));
        let ease = 1. - (1. - t).powi(3);
        if *item == self.hover { ease } else if *item == self.previous_hover { 1. - ease } else { 0. }
    }

    pub fn reset_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.focus = None;
        self.marquee = None;
    }

    pub fn navigate(&mut self, dir: Option<String>) {
        self.folder = dir;
        self.scroll = 0;
        self.filter.clear();
        self.reindex(&[]);
        self.reset_selection();
        self.error = None;
    }

    pub fn select(&mut self, frame: &Frame, rows: &[Row], pos: usize, ctrl: bool, shift: bool) {
        let Some(&idx) = frame.order.get(pos) else { return };
        let path = &rows[idx].path;
        if !ctrl { self.selected.clear(); }
        if shift {
            let anchor = frame.order.iter().position(|&n| self.anchor.as_ref() == Some(&rows[n].path)).unwrap_or(pos);
            for &n in &frame.order[anchor.min(pos)..=anchor.max(pos)] { self.selected.insert(rows[n].path.clone()); }
        } else {
            if !ctrl || !self.selected.remove(path) { self.selected.insert(path.clone()); }
            self.anchor = Some(path.clone());
        }
        self.focus = Some(path.clone());
    }
}

// 所有绘制、点击、滚动和键盘定位共用同一套 DIP 几何。order 把过滤后的位置映射到原始行。
pub struct Frame {
    pub w: i32, pub h: i32, pub dpi: u32,
    pub icon: i32, pub cols: usize, pub cell_h: i32,
    pub content: Rect, pub order: Arc<[usize]>, pub offset: i32, pub max_scroll: i32,
    pub actions: Vec<(Hit, Rect)>,
    pub tabs: Vec<(String, String, Rect)>,
}

impl Frame {
    pub fn new(space: &Workspace, look: &Appearance, p: &PanelConfig, ui: &Ui) -> Self {
        let dpi = monitor(&space.monitors, p).dpi;
        let w = dip(p.width, dpi);
        let mut h = dip(visible_h(p, dpi), dpi);
        if ui.compact_music && p.widget.as_deref() == Some("music") { h = h.min(156); }
        let mut actions = vec![(Hit::Fold, Rect::new(8, 9, 28, 30)), (Hit::Menu, Rect::new(w - 39, 9, 30, 30))];
        let mut top = HEADER;
        let mut tabs = vec![];
        let mut end = w - 39;
        if p.widget.is_none() && !p.collapsed {
            actions.push((Hit::Add, Rect::new(w - 71, 9, 30, 30)));
            actions.push((Hit::Search, Rect::new(w - 103, 9, 30, 30)));
            end = w - 103;
        } else if !p.collapsed {
            let shortcut = match p.widget.as_deref() {
                Some("clipboard") if ui.widget_rows > 0 => Some(Control::Clear),
                Some("note") => Some(Control::Pin),
                Some("launcher" | "todo" | "calendar") => Some(Control::Edit),
                _ => None,
            };
            if let Some(button) = shortcut {
                end -= 32;
                actions.push((Hit::Button(button), Rect::new(end, 9, 30, 30)));
            }
        }
        if p.group.is_some() {
            let group: Vec<_> = space.panels.iter().filter(|a| a.group == p.group && !a.hidden).collect();
            if p.stacked || p.collapsed {
                actions.push((Hit::Next, Rect::new(end - 34, 9, 32, 30)));
            } else if !group.is_empty() {
                let count = group.len().min(((w - 24) / 72).max(2) as usize);
                let more = group.len() > count;
                let offset = group.iter().position(|a| a.id == p.id).unwrap_or(0) / count * count;
                let width = (w - 24 - if more { 34 } else { 0 }) / count as i32;
                for (i, item) in group.iter().skip(offset).take(count).enumerate() {
                    let rect = Rect::new(12 + i as i32 * width, top, width - 3, 26);
                    actions.push((Hit::Tab(item.id.clone()), rect));
                    tabs.push((item.id.clone(), item.title.clone(), rect));
                }
                if more { actions.push((Hit::Next, Rect::new(w - 42, top, 30, 26))); }
                top += 32;
            }
        }
        if !p.collapsed {
            if p.real_folder.is_some() {
                actions.push((Hit::Up, Rect::new(12, top, w - 24, 26)));
                top += 30;
            }
            if !ui.filter.is_empty() {
                actions.push((Hit::Filter, Rect::new(12, top, w - 24, 26)));
                top += 30;
            }
        }
        let content = Rect::new(10, top + 4, (w - 20).max(1), (h - top - 14).max(1));
        let grid = p.view == ViewMode::Grid;
        let icon = p.icon_size.unwrap_or(look.icon_size) as i32;
        let (cols, cell_h, icon) = if p.widget.as_deref() == Some("launcher") {
                let icon = icon.min(64);
                ((content.w / (icon + 28)).max(1) as usize, icon + 37, icon)
            } else if p.widget.as_deref() == Some("recent") { (1, 48, 32) }
            else if p.widget.as_deref() == Some("todo") { (1, 42, 0) }
            else if p.widget.as_deref() == Some("note") { (1, 26, 0) }
            else if p.widget.is_some() { (1, 36, 0) }
            else if grid { ((content.w / (icon + 32).max(76)).max(1) as usize, icon + 44, icon) }
            else if p.view == ViewMode::Details { (1, 56, 34) } else { (1, 38, 24) };
        let order = ui.order.clone();
        let count = match p.widget.as_deref() {
            None => order.len(),
            Some("note") => crate::gadgets::markdown::lines(&p.note, content.w).len(),
            Some(_) => ui.widget_rows,
        };
        let max_scroll = if p.widget.as_deref() == Some("calendar") { crate::gadgets::controls::month_scroll(content) }
            else { (count.div_ceil(cols) as i32 * cell_h - content.h).max(0) };
        let offset = ui.scroll.clamp(0, max_scroll);
        Self { w, h, dpi, icon, cols, cell_h, content, order, offset, max_scroll, actions, tabs }
    }

    pub fn cell(&self, pos: usize) -> Rect {
        let col = (pos % self.cols) as i32;
        let n = self.cols as i32;
        let x = col * self.content.w / n;
        let y = self.content.y + (pos / self.cols) as i32 * self.cell_h - self.offset;
        Rect::new(self.content.x + x, y, (col + 1) * self.content.w / n - x, self.cell_h).inset(2)
    }

    pub fn visible(&self, count: usize) -> std::ops::Range<usize> {
        let start = self.offset / self.cell_h;
        let end = (self.offset + self.content.h) / self.cell_h + 1;
        (start as usize * self.cols).min(count)..(end as usize * self.cols).min(count)
    }

    pub fn reveal(&self, pos: usize) -> i32 {
        let rect = self.cell(pos);
        let delta = if rect.y < self.content.y { rect.y - self.content.y }
            else { (rect.y + rect.h - self.content.y - self.content.h).max(0) };
        (self.offset + delta).clamp(0, self.max_scroll)
    }

    pub fn thumb(&self) -> Rect {
        let h = self.content.h;
        let height = ((h as f64 * h as f64 / (h + self.max_scroll) as f64) as i32).max(20).min(h);
        let y = self.content.y + (self.offset as i64 * (h - height) as i64 / self.max_scroll.max(1) as i64) as i32;
        Rect::new(self.w - 7, y, 3, height)
    }

    pub fn hit(&self, p: &PanelConfig, x: i32, y: i32, locked: bool) -> Hit {
        if !p.collapsed && self.max_scroll > 0 && x >= self.w - 11 && x < self.w - 3 &&
            y >= self.content.y && y < self.content.y + self.content.h { return Hit::Scroll; }
        if !p.collapsed && !p.locked && !locked {
            let edge = |a, len| if a <= 5 { -1 } else if a >= len - 6 { 1 } else { 0 };
            let (ex, ey) = (edge(x, self.w), edge(y, self.h));
            if ex != 0 || ey != 0 { return Hit::Resize(ex, ey); }
        }
        for (hit, rect) in &self.actions {
            if rect.contains(x, y) { return hit.clone(); }
        }
        if y < HEADER || p.collapsed { return Hit::Header; }
        if self.content.contains(x, y) {
            let pos = ((y - self.content.y + self.offset) / self.cell_h) as usize * self.cols
                + ((x - self.content.x) * self.cols as i32 / self.content.w) as usize;
            if self.cell(pos).contains(x, y) {
                if p.widget.as_deref() == Some("todo") && pos < p.tasks.len() { return Hit::Task(pos); }
                if pos < self.order.len() { return Hit::Item(pos); }
            }
        }
        Hit::Empty
    }
}
