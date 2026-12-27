use crate::{
    app::App, layout::{self, dip, px, Guides, SHADOW}, model::{Monitor, UndoSnapshot},
    transfer, tray, view::{Frame, Hit, Rect}, window, AppResult,
};
use serde_json::{json, Value};
use std::{collections::HashSet, mem::size_of, time::{Duration, Instant}};
use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub struct Gesture {
    id: String,
    start: POINT,
    mode: Mode,
}

enum Mode {
    Armed(i32, i32),
    Move(Box<UndoSnapshot>, i32, i32),
    Files(Option<(usize, bool)>),
    Box(POINT, HashSet<String>, bool),
    Scroll(i32),
}

fn down(key: VIRTUAL_KEY) -> bool { unsafe { GetKeyState(key.0 as i32) < 0 } }

fn track(hwnd: HWND, hit: &Hit, locked: bool) {
    let cursor = match hit {
        Hit::Resize(x, y) if *x == 0 && *y != 0 => IDC_SIZENS,
        Hit::Resize(_, 0) => IDC_SIZEWE,
        Hit::Resize(x, y) if x == y => IDC_SIZENWSE,
        Hit::Resize(..) => IDC_SIZENESW,
        Hit::Header => if locked { IDC_ARROW } else { IDC_SIZEALL },
        Hit::Empty | Hit::Item(_) => IDC_ARROW,
        _ => IDC_HAND,
    };
    unsafe {
        if let Ok(cursor) = LoadCursorW(None, cursor) { SetCursor(Some(cursor)); }
        let mut tracking = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, ..Default::default() };
        let _ = TrackMouseEvent(&mut tracking);
    }
}

impl App {
    pub fn clear_hint(&mut self) {
        self.hint = None;
        if let Some(hwnd) = self.tooltip { window::show(hwnd, false, false); }
    }

    pub fn show_hint(&mut self) -> AppResult {
        if self.hint.as_ref().is_none_or(|(due, ..)| *due > Instant::now()) { return Ok(()); }
        let (_, id, pos) = self.hint.take().unwrap();
        let pt = window::cursor();
        if self.gesture.is_some() || self.cfg.hidden || self.windows.get(&id).copied() != Some(unsafe { WindowFromPoint(pt) }) {
            return Ok(());
        }
        let f = self.frame(&id);
        let Some(&index) = f.order.get(pos) else { return Ok(()) };
        let m = layout::nearest(&self.cfg.space.monitors, pt.x, pt.y);
        let width = dip(m.w, m.dpi).clamp(120, 408);
        let (w, h, gap) = (px(width, m.dpi), px(112, m.dpi), px(22, m.dpi));
        let x = (pt.x + gap).clamp(m.x, m.x + (m.w - w).max(0));
        let y = if pt.y + h + gap <= m.y + m.h { pt.y + gap } else { (pt.y - h - gap).max(m.y) };
        if self.tooltip.is_none() { self.tooltip = Some(window::create_guide()?); }
        let hwnd = self.tooltip.unwrap();
        self.renderer.tooltip(hwnd, x, y, m.dpi, &self.cfg.space.look, &self.rows(&id)[index], width)?;
        window::show(hwnd, true, false);
        Ok(())
    }

    pub fn selected(&self, id: &str) -> Vec<String> {
        let Some(ui) = self.ui.get(id) else { return vec![] };
        self.rows(id).iter().filter(|r| ui.selected.contains(&r.path)).map(|r| r.path.clone()).collect()
    }

    fn select(&mut self, id: &str, frame: &Frame, pos: usize, ctrl: bool, shift: bool) {
        let Some(rows) = self.folders.get(id) else { return };
        let ui = self.ui.get_mut(id).unwrap();
        ui.select(frame, rows, pos, ctrl, shift);
    }

    fn begin_gesture(&mut self, id: &str, hwnd: HWND, mode: Mode) {
        self.gesture = Some(Gesture { id: id.into(), mode, start: window::cursor() });
        unsafe { SetCapture(hwnd); }
    }

    fn hide_guides(&self) {
        for &hwnd in self.guides.iter().flatten() { window::show(hwnd, false, false); }
    }

    pub fn cancel_gesture(&mut self) {
        if let Some(drag) = self.gesture.take() {
            match drag.mode {
                Mode::Move(before, ..) => self.cfg.space = before.before,
                Mode::Box(_, previous, _) => if let Some(ui) = self.ui.get_mut(&drag.id) { ui.selected = previous; },
                _ => {}
            }
            if let Some(ui) = self.ui.get_mut(&drag.id) { ui.marquee = None; ui.placement = None; }
            self.hide_guides();
            unsafe { if self.windows.get(&drag.id) == Some(&GetCapture()) { let _ = ReleaseCapture(); } }
            let _ = self.paint(&drag.id);
        }
    }

    fn draw_guides(&mut self, guides: Guides, m: &Monitor) -> AppResult {
        let thick = px(2, m.dpi).max(1);
        let lines = [
            guides.x.map(|x| Rect::new(x.min(m.x + m.w - thick), m.y, thick, m.h)),
            guides.y.map(|y| Rect::new(m.x, y.min(m.y + m.h - thick), m.w, thick)),
        ];
        for (slot, line) in self.guides.iter_mut().zip(lines) {
            if let Some(rect) = line {
                if slot.is_none() { *slot = Some(window::create_guide()?); }
                let hwnd = slot.unwrap();
                self.renderer.guide(hwnd, rect, self.cfg.space.look.accent)?;
                window::show(hwnd, true, false);
            } else if let Some(hwnd) = *slot { window::show(hwnd, false, false); }
        }
        Ok(())
    }

    fn drag_move(&mut self, id: &str, pt: POINT, frame: &Frame) -> AppResult {
        let Some(g) = self.gesture.as_mut().filter(|g| g.id == id) else { return Ok(()) };
        let mouse = window::cursor();
        let (dx, dy) = (mouse.x - g.start.x, mouse.y - g.start.y);
        if let Mode::Armed(ex, ey) = g.mode {
            if dx.abs().max(dy.abs()) < px(4, frame.dpi).max(2) { return Ok(()); }
            let step = self.cfg.checkpoint(if (ex, ey) == (0, 0) { "移动面板" } else { "调整大小" });
            g.mode = Mode::Move(Box::new(step), ex, ey);
        }
        match &g.mode {
            Mode::Armed(..) => return Ok(()),
            Mode::Move(before, ex, ey) => {
                let Some(origin) = before.before.panel(id) else { return Ok(()) };
                // 拖动时只处理几何信息，避免每次鼠标消息都复制所有文件引用和组件内容。
                let mut panel = crate::model::PanelConfig { id: origin.id.clone(), x: origin.x, y: origin.y,
                    width: origin.width, height: origin.height, collapsed: origin.collapsed, ..Default::default() };
                let screens = &self.cfg.space.monitors;
                let start = layout::monitor(screens, origin);
                let moving = *ex == 0 && *ey == 0;
                let m = if moving { layout::nearest(screens, mouse.x, mouse.y) } else { start }.clone();
                if moving {
                    let scale = |v: i32| (v as f64 * m.dpi as f64 / start.dpi as f64).round() as i32;
                    panel.width = scale(origin.width);
                    panel.height = scale(origin.height);
                    panel.x = mouse.x - scale(g.start.x - origin.x);
                    panel.y = mouse.y - scale(g.start.y - origin.y);
                } else {
                    let max_w = if *ex < 0 { origin.x + origin.width - m.x } else { m.x + m.w - origin.x };
                    let max_h = if *ey < 0 { origin.y + origin.height - m.y } else { m.y + m.h - origin.y };
                    let w = (origin.width + ex * dx).max(px(240, m.dpi)).min(max_w);
                    let h = (origin.height + ey * dy).max(px(156, m.dpi)).min(max_h);
                    if *ex < 0 { panel.x += origin.width - w; }
                    if *ey < 0 { panel.y += origin.height - h; }
                    (panel.width, panel.height) = (w, h);
                }
                let threshold = if down(VK_SHIFT) { 0 } else { self.cfg.preferences.snap_distance };
                let guides = if moving { layout::snap(&self.cfg.space, &mut panel, &m, threshold) }
                    else { layout::snap_resize(&self.cfg.space, &mut panel, &m, (*ex, *ey), threshold) };
                let Some(dest) = self.cfg.space.panel_mut(id) else { return Ok(()) };
                (dest.x, dest.y, dest.width, dest.height, dest.monitor) = (panel.x, panel.y, panel.width, panel.height, panel.monitor);
                let label = if moving { format!("X {}    Y {}", dip(dest.x - m.x, m.dpi), dip(dest.y - m.y, m.dpi)) }
                    else { format!("{} × {}", dip(dest.width, m.dpi), dip(dest.height, m.dpi)) };
                self.ui.get_mut(id).unwrap().placement = Some(label);
                layout::align_groups(&mut self.cfg.space);
                self.draw_guides(guides, &m)?;
            }
            Mode::Files(..) => {
                if dx.abs().max(dy.abs()) < px(5, frame.dpi) { return Ok(()); }
                let paths = self.selected(id);
                self.gesture = None;
                unsafe { let _ = ReleaseCapture(); }
                transfer::drag(id, paths, self.cfg.space.panel(id).is_some_and(|p| p.virtual_files()))?;
            }
            Mode::Box(start, base, additive) => {
                let rect = Rect::new(pt.x.min(start.x), pt.y.min(start.y), (pt.x - start.x).abs(), (pt.y - start.y).abs());
                let mut selection = if *additive { base.clone() } else { HashSet::new() };
                let rows = self.rows(id);
                for pos in frame.visible(frame.order.len()) {
                    if frame.cell(pos).intersects(rect) {
                        let path = &rows[frame.order[pos]].path;
                        if !selection.remove(path) { selection.insert(path.clone()); }
                    }
                }
                let ui = self.ui.get_mut(id).unwrap();
                ui.marquee = Some(rect);
                ui.selected = selection;
            }
            Mode::Scroll(delta) => {
                let track = frame.content.h - frame.thumb().h;
                let y = (pt.y - frame.content.y - delta).clamp(0, track.max(0));
                self.ui.get_mut(id).unwrap().scroll = (y as i64 * frame.max_scroll as i64 / track.max(1) as i64) as i32;
            }
        }
        self.paint(id)
    }

    fn release(&mut self, id: &str) -> AppResult {
        let Some(gesture) = self.gesture.take() else { return Ok(()) };
        unsafe { let _ = ReleaseCapture(); }
        self.hide_guides();
        if gesture.id != id {
            self.gesture = Some(gesture);
            self.cancel_gesture();
            return Ok(());
        }
        self.ui.get_mut(id).unwrap().placement = None;
        match gesture.mode {
            Mode::Move(before, ..) => self.commit_position(*before)?,
            Mode::Files(Some((pos, ctrl))) => { let frame = self.frame(id); self.select(id, &frame, pos, ctrl, false); }
            Mode::Box(_, _, false) => {
                let ui = self.ui.get_mut(id).unwrap();
                ui.anchor = None;
                ui.focus = None;
            }
            _ => {}
        }
        self.ui.get_mut(id).unwrap().marquee = None;
        self.paint(id)
    }

    fn press(&mut self, id: &str, hwnd: HWND, frame: &Frame, hit: Hit, pt: POINT) -> AppResult {
        unsafe { let _ = SetFocus(Some(hwnd)); }
        let panel = self.cfg.space.panel(id).unwrap();
        let ctrl = down(VK_CONTROL);
        let shift = down(VK_SHIFT);
        match hit {
            Hit::Header | Hit::Resize(..) | Hit::Empty if hit != Hit::Empty || panel.widget.is_some() => {
                if self.cfg.space.position_locked(panel) { return Ok(()); }
                let (ex, ey) = if let Hit::Resize(x, y) = hit { (x, y) } else { (0, 0) };
                self.begin_gesture(id, hwnd, Mode::Armed(ex, ey));
            }
            Hit::Fold => self.command(json!({"cmd":"collapse","id":id}))?,
            Hit::Menu => {
                if let Some(cmd) = tray::panel_menu(hwnd, window::cursor(), &self.cfg, panel)? { self.command(cmd)?; }
            }
            Hit::Search => self.command(json!({"cmd":"filter","id":id}))?,
            Hit::Add => if let Some(cmd) = tray::add_menu(hwnd, window::cursor(), id)? { self.command(cmd)?; },
            Hit::Tab(tab) => self.command(json!({"cmd":"activate","id":tab}))?,
            Hit::Next => self.command(json!({"cmd":"next","id":id}))?,
            Hit::Filter => self.set_filter(id, "")?,
            Hit::Up => self.up(id)?,
            Hit::Task(n) => self.command(json!({"cmd":"task","id":id,"index":n}))?,
            Hit::Button(action) => self.widget_press(id, action, pt.x)?,
            Hit::Item(pos) => {
                let path = &self.rows(id)[frame.order[pos]].path;
                // 在已选项上按 Ctrl 可能是要复制整组选项，等确认没有拖动后才切换选中状态。
                let deferred = (!shift && self.ui[id].selected.contains(path)).then_some((pos, ctrl));
                if deferred.is_none() { self.select(id, frame, pos, ctrl, shift); }
                self.begin_gesture(id, hwnd, Mode::Files(deferred));
                self.paint(id)?;
            }
            Hit::Scroll => {
                let thumb = frame.thumb();
                let delta = if pt.y >= thumb.y && pt.y < thumb.y + thumb.h { pt.y - thumb.y } else { thumb.h / 2 };
                self.begin_gesture(id, hwnd, Mode::Scroll(delta));
                self.drag_move(id, pt, frame)?;
            }
            Hit::Empty if panel.widget.is_none() => {
                let ui = self.ui.get_mut(id).unwrap();
                let previous = if ctrl { ui.selected.clone() } else { std::mem::take(&mut ui.selected) };
                self.begin_gesture(id, hwnd, Mode::Box(pt, previous, ctrl));
                self.paint(id)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn context_menu(&mut self, id: &str, pt: POINT, frame: &Frame, hit: Hit) -> AppResult {
        self.clear_hint();
        let hwnd = self.windows[id];
        let command = if let Hit::Item(pos) = hit {
            let row = self.rows(id)[frame.order[pos]].clone();
            if !self.ui[id].selected.contains(&row.path) {
                self.select(id, frame, pos, false, false);
                self.paint(id)?;
            }
            let selected: Vec<_> = self.rows(id).iter().filter(|v| self.ui[id].selected.contains(&v.path)).collect();
            tray::file_menu(hwnd, pt, &self.cfg, self.cfg.space.panel(id).unwrap(), &row, &selected)?
        } else { tray::panel_menu(hwnd, pt, &self.cfg, self.cfg.space.panel(id).unwrap())? };
        if let Some(v) = command { self.command(v)?; }
        Ok(())
    }

    fn keypress(&mut self, id: &str, key: VIRTUAL_KEY) -> AppResult {
        let ctrl = down(VK_CONTROL);
        let shift = down(VK_SHIFT);
        let p = self.cfg.space.panel(id).unwrap();
        let command = |cmd: &str| json!({"cmd":cmd,"id":id});
        if key == VK_ESCAPE {
            if self.gesture.is_some() { self.cancel_gesture(); }
            else if !self.ui[id].filter.is_empty() { self.set_filter(id, "")?; }
            else { self.ui.get_mut(id).unwrap().reset_selection(); }
            return self.paint(id);
        }
        if self.gesture.is_some() { return Ok(()); }
        let f = self.frame(id);
        match key {
            VK_APPS | VK_F10 if key == VK_APPS || shift => {
                let ui = &self.ui[id];
                let focus = ui.focus.as_ref().filter(|path| ui.selected.contains(*path));
                let pos = f.order.iter().position(|&i| {
                    let path = &self.rows(id)[i].path;
                    focus.map_or_else(|| ui.selected.contains(path), |focused| focused == path)
                });
                let (x, y, hit) = if let Some(pos) = pos.filter(|_| !p.collapsed) {
                    let cell = f.cell(pos);
                    (cell.x + cell.w / 2, (cell.y + cell.h / 2).clamp(0, f.h), Hit::Item(pos))
                } else { (24, 24, Hit::Header) };
                self.context_menu(id, POINT { x: p.x + px(x, f.dpi), y: p.y + px(y, f.dpi) }, &f, hit)
            }
            VK_Z if ctrl => self.command(command("undo")),
            VK_N if ctrl => self.open_page("new", "", Value::Null),
            VK_SPACE if !p.collapsed && p.widget.as_deref() == Some("focus") =>
                self.widget_press(id, crate::gadgets::controls::Control::Focus, 0),
            VK_SPACE if !p.collapsed && p.widget.as_deref() == Some("music") =>
                self.widget_press(id, crate::gadgets::controls::Control::Media(crate::gadgets::media::Transport::Toggle), 0),
            VK_LEFT | VK_RIGHT if !p.collapsed && p.widget.as_deref() == Some("calendar") =>
                self.widget_press(id, crate::gadgets::controls::Control::Month(if key == VK_LEFT { -1 } else { 1 }), 0),
            VK_LEFT | VK_RIGHT if !p.collapsed && matches!(p.widget.as_deref(), Some("photos" | "wallpaper")) =>
                self.widget_press(id, crate::gadgets::controls::Control::Slide(if key == VK_LEFT { -1 } else { 1 }), 0),
            VK_LEFT | VK_RIGHT if !p.collapsed && p.widget.as_deref() == Some("music") => {
                use crate::gadgets::{controls::Control, media::Transport};
                self.widget_press(id, Control::Media(if key == VK_LEFT { Transport::Previous } else { Transport::Next }), 0)
            }
            VK_RETURN if p.widget.is_some() => self.open_page("panels", id, Value::Null),
            VK_DELETE | VK_X | VK_C | VK_A if p.widget.is_some() => Ok(()),
            VK_F if ctrl && p.widget.is_none() => self.command(command("filter")),
            VK_TAB if ctrl && p.group.is_some() => self.command(command("next")),
            VK_F5 => { self.mask.request(); self.scan(true, true); Ok(()) }
            VK_BACK if p.real_folder.is_some() => self.up(id),
            VK_A if ctrl => {
                let all = f.order.iter().map(|&i| self.rows(id)[i].path.clone()).collect();
                self.ui.get_mut(id).unwrap().selected = all;
                self.paint(id)
            }
            VK_V if ctrl && p.widget.is_none() => self.command(command("paste")),
            VK_C if ctrl && shift => self.command(command("copyPath")),
            VK_C if ctrl => self.command(command("copy")),
            VK_X if ctrl => self.command(command("cut")),
            VK_DELETE => self.command(command(if p.virtual_files() { "remove" } else { "delete" })),
            VK_F2 if self.ui[id].selected.is_empty() => self.open_page("panels", id, Value::Null),
            VK_F2 => self.command(command("rename")),
            VK_RETURN if self.ui[id].selected.is_empty() => self.command(command("collapse")),
            VK_RETURN => self.command(command(if down(VK_MENU) { "properties" } else if ctrl { "location" } else { "open" })),
            VK_SPACE if self.ui[id].selected.is_empty() => self.command(command("collapse")),
            VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_SPACE if !f.order.is_empty() => {
                let ui = &self.ui[id];
                let focus = f.order.iter().position(|&i| ui.focus.as_ref() == Some(&self.rows(id)[i].path));
                let pos = focus.unwrap_or(0);
                let page_size = f.cols * (f.content.h / f.cell_h).max(1) as usize;
                let next = match key {
                    VK_HOME => 0,
                    VK_END => f.order.len() - 1,
                    VK_UP => pos.saturating_sub(f.cols),
                    VK_DOWN => pos + f.cols,
                    VK_LEFT => pos.saturating_sub(1),
                    VK_RIGHT => pos + 1,
                    VK_PRIOR => pos.saturating_sub(page_size),
                    VK_NEXT => pos + page_size,
                    _ => pos,
                };
                let next = if focus.is_none() && key != VK_END { 0 } else { next.min(f.order.len() - 1) };
                self.select(id, &f, next, ctrl || key == VK_SPACE, shift);
                self.ui.get_mut(id).unwrap().scroll = f.reveal(next);
                self.paint(id)
            }
            _ => Ok(()),
        }
    }

    pub fn panel_message(&mut self, id: &str, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> AppResult {
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONUP | WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_KEYDOWN | WM_KILLFOCUS) {
            self.clear_hint();
        }
        match msg {
            WM_CLOSE => return self.command(json!({"cmd":"hidePanel","id":id})),
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                if self.gesture.as_ref().is_some_and(|v| v.id == id) && (msg == WM_CANCELMODE || unsafe { GetCapture() } != hwnd) {
                    self.cancel_gesture();
                }
                return Ok(());
            }
            WM_ACTIVATE if w.0 & 0xffff == WA_INACTIVE as usize => {
                if let Some(p) = self.cfg.space.panel(id).filter(|p| !self.cfg.hidden && p.visible()) { window::show_panel(hwnd, p); }
                return Ok(());
            }
            WM_MOUSELEAVE => {
                self.ui.get_mut(id).unwrap().hover_to(Hit::Empty, self.cfg.space.look.motion);
                if self.cfg.space.look.motion { self.animation_timer(true); }
                return self.paint(id);
            }
            WM_KEYDOWN => return self.keypress(id, VIRTUAL_KEY(w.0 as u16)),
            WM_DPICHANGED if self.gesture.is_none() => {
                let screens = layout::monitors();
                if screens != self.cfg.space.monitors {
                    let step = self.cfg.checkpoint("更新显示比例");
                    layout::restore(&mut self.cfg.space, &screens);
                    self.commit_position(step)?;
                    self.sync(false)?;
                }
                return Ok(());
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSEWHEEL => {}
            _ => return Ok(()),
        }
        if self.cfg.hidden { return Ok(()); }
        if msg == WM_LBUTTONUP { return self.release(id); }
        let f = self.frame(id);
        let pos = window::point(l);
        let pt = POINT { x: dip(pos.x, f.dpi) - SHADOW, y: dip(pos.y, f.dpi) - SHADOW };
        let p = self.cfg.space.panel(id).unwrap();
        let locked = self.cfg.space.position_locked(p);
        let mut hit = f.hit(p, pt.x, pt.y, locked);
        if hit == Hit::Empty && p.widget.is_some() {
            hit = crate::gadgets::controls::hit(&f, p, &self.widgets, pt.x, pt.y);
        }
        match msg {
            WM_MOUSEMOVE if self.gesture.is_some() => {
                if let Err(error) = self.drag_move(id, pt, &f) { self.cancel_gesture(); return Err(error); }
            }
            WM_MOUSEMOVE => {
                track(hwnd, &hit, locked);
                if self.ui[id].hover != hit {
                    self.clear_hint();
                    if let Hit::Item(pos) = hit { self.hint = Some((Instant::now() + Duration::from_millis(650), id.into(), pos)); }
                    self.ui.get_mut(id).unwrap().hover_to(hit, self.cfg.space.look.motion);
                    if self.cfg.space.look.motion { self.animation_timer(true); }
                    self.paint(id)?;
                }
            }
            WM_MOUSEWHEEL => {
                if self.gesture.is_some() { return Ok(()); }
                let dy = (w.0 >> 16) as i16 as i32;
                let above_header = pos.y >= p.y && pos.y < p.y + px(layout::HEADER, f.dpi);
                if (p.collapsed && dy < 0) || (!p.collapsed && dy > 0 && above_header) {
                    self.command(json!({"cmd":"collapse","id":id}))?;
                } else if !p.collapsed {
                    let ui = self.ui.get_mut(id).unwrap();
                    ui.hover = Hit::Empty;
                    ui.scroll = (f.offset - dy * 62 / 120).clamp(0, f.max_scroll);
                    self.paint(id)?;
                }
            }
            WM_LBUTTONDOWN => self.press(id, hwnd, &f, hit, pt)?,
            WM_LBUTTONDBLCLK => match hit {
                Hit::Item(pos) => {
                    let path = self.rows(id)[f.order[pos]].path.clone();
                    self.command(json!({"cmd":"open","path":path,"id":id}))?;
                }
                Hit::Header => self.command(json!({"cmd":"collapse","id":id}))?,
                Hit::Empty if p.widget.is_some() => self.open_page("panels", id, Value::Null)?,
                _ => {}
            }
            WM_RBUTTONUP if self.gesture.is_some() => self.cancel_gesture(),
            WM_RBUTTONUP => self.context_menu(id, window::cursor(), &f, hit)?,
            _ => {}
        }
        Ok(())
    }
}
