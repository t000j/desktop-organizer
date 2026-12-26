use crate::model::{new_id, Monitor, PanelConfig, Workspace};
use std::mem::size_of;
use windows::{
    core::BOOL,
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW},
        UI::{HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI}, WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN}},
    },
};

pub const HEADER: i32 = 48;
pub const SHADOW: i32 = 16;

pub fn px(dip: i32, dpi: u32) -> i32 { (dip as f64 * dpi as f64 / 96.).round() as i32 }
pub fn dip(px: i32, dpi: u32) -> i32 { (px as f64 * 96. / dpi.max(1) as f64).round() as i32 }

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn collect(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let screens = &mut *(data.0 as *mut Vec<Monitor>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(handle, &mut info.monitorInfo).as_bool() {
            let work = info.monitorInfo.rcWork;
            let (mut dx, mut dy) = (96, 96);
            let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let len = info.szDevice.iter().position(|&x| x == 0).unwrap_or(info.szDevice.len());
            screens.push(Monitor {
                name: String::from_utf16_lossy(&info.szDevice[..len]), dpi: dx.clamp(48, 768),
                x: work.left, y: work.top, w: work.right - work.left, h: work.bottom - work.top, primary: info.monitorInfo.dwFlags & 1 != 0,
            });
        }
        BOOL(1)
    }
    let mut list: Vec<Monitor> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut list as *mut _ as isize));
        if list.is_empty() {
            list.push(Monitor {
                name: "Primary".into(), w: GetSystemMetrics(SM_CXSCREEN), h: GetSystemMetrics(SM_CYSCREEN),
                dpi: 96, primary: true, ..Default::default()
            });
        }
    }
    list.sort_by_key(|m| (!m.primary, m.x, m.y));
    list
}

pub fn nearest(screens: &[Monitor], x: i32, y: i32) -> &Monitor {
    screens.iter().min_by_key(|m| {
        let dx = x as i64 - x.clamp(m.x, m.x + m.w) as i64;
        let dy = y as i64 - y.clamp(m.y, m.y + m.h) as i64;
        dx * dx + dy * dy
    }).expect("Windows 始终提供一个主工作区")
}

pub fn monitor<'a>(list: &'a [Monitor], p: &PanelConfig) -> &'a Monitor {
    list.iter().find(|m| m.name == p.monitor).unwrap_or_else(|| nearest(list, p.x + p.width / 2, p.y + p.height / 2))
}

pub fn visible_h(p: &PanelConfig, dpi: u32) -> i32 { if p.collapsed { px(HEADER, dpi) } else { p.height } }

pub fn fit(p: &mut PanelConfig, m: &Monitor) {
    p.monitor.clone_from(&m.name);
    p.width = p.width.clamp(px(240, m.dpi), px(3840, m.dpi)).min(m.w);
    p.height = p.height.clamp(px(156, m.dpi), px(2160, m.dpi)).min(m.h);
    p.x = p.x.clamp(m.x, m.x + (m.w - p.width).max(0));
    p.y = p.y.clamp(m.y, m.y + (m.h - visible_h(p, m.dpi)).max(0));
}

pub fn anchor(p: &mut PanelConfig, m: &Monitor, slot: u8) {
    fit(p, m);
    let place = |room: i32, side: u8| {
        let inset = px(16, m.dpi).min(room / 2);
        match side { 0 => inset, 1 => room / 2, _ => room - inset }
    };
    p.x = m.x + place((m.w - p.width).max(0), slot % 3);
    p.y = m.y + place((m.h - visible_h(p, m.dpi)).max(0), slot / 3);
}

pub fn restore(space: &mut Workspace, screens: &[Monitor]) {
    for p in &mut space.panels {
        let dest = monitor(screens, p);
        if let Some(old) = space.monitors.iter().find(|m| m.name == p.monitor && m.dpi > 0) {
            if old != dest {
                let rx = (p.x - old.x) as f64 / (old.w - p.width).max(1) as f64;
                let ry = (p.y - old.y) as f64 / (old.h - visible_h(p, old.dpi)).max(1) as f64;
                p.width = px(dip(p.width, old.dpi), dest.dpi);
                p.height = px(dip(p.height, old.dpi), dest.dpi);
                p.x = dest.x + (rx.clamp(0., 1.) * (dest.w - p.width) as f64).round() as i32;
                p.y = dest.y + (ry.clamp(0., 1.) * (dest.h - visible_h(p, dest.dpi)) as f64).round() as i32;
            }
        } else if p.monitor.is_empty() {
            p.width = px(p.width, dest.dpi);
            p.height = px(p.height, dest.dpi);
        }
        fit(p, dest);
    }
    space.monitors = screens.to_vec();
    space.repair_groups();
    align_groups(space);
}

pub fn place_new(m: &Monitor) -> PanelConfig {
    let off = px(28, m.dpi);
    let mut panel = PanelConfig {
        x: m.x + off, y: m.y + off, width: px(338, m.dpi), height: px(272, m.dpi), ..Default::default()
    };
    fit(&mut panel, m);
    panel
}

// 在组件确定实际尺寸之后选位置。优先避开已有面板，再留出间距和屏幕中央的空白。
pub fn place_free(space: &Workspace, p: &mut PanelConfig, m: &Monitor) {
    fit(p, m);
    let (w, h) = (p.width, visible_h(p, m.dpi));
    let (gap, inset) = (px(16, m.dpi), px(28, m.dpi));
    let (max_x, max_y) = (m.x + m.w - w, (m.y + m.h - h).max(m.y));
    let left = (m.x + inset).min(max_x);
    let right = (max_x - inset).max(m.x);
    let top = (m.y + inset).min(max_y);
    let bottom = (max_y - inset).max(m.y);
    let mut xs = vec![left, right, m.x, max_x];
    let mut ys = vec![top, bottom, m.y, max_y];
    let occupied: Vec<_> = space.panels.iter().filter(|q| q.id != p.id && q.visible() && q.monitor == m.name)
        .map(|q| (q.x, q.y, q.x + q.width, q.y + visible_h(q, m.dpi))).collect();
    for &(l, t, r, b) in &occupied {
        xs.extend([l - gap - w, r + gap, l - w, r]);
        ys.extend([t - gap - h, b + gap, t - h, b]);
    }
    xs.retain(|&x| x >= m.x && x <= max_x);
    ys.retain(|&y| y >= m.y && y <= max_y);
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    let mut best = (i64::MAX, i64::MAX, i32::MAX, i32::MAX);
    for &x in &xs {
        for &y in &ys {
            let mut cover = 0i64;
            let mut margin = 0i64;
            for &(l, t, r, b) in &occupied {
                let dx = (x + w).min(r) - x.max(l);
                let dy = (y + h).min(b) - y.max(t);
                cover += i64::from(dx.max(0)) * i64::from(dy.max(0));
                if cover > best.0 { break; }
                margin += i64::from((dx + gap).max(0)) * i64::from((dy + gap).max(0));
            }
            let edge = (x - left).abs().min((x - right).abs());
            let score = (cover, margin, edge, (y - top).abs());
            if score < best { best = score; p.x = x; p.y = y; }
        }
    }
}

pub fn align_groups(space: &mut Workspace) {
    let active: Vec<_> = space.panels.iter().filter(|p| p.group.is_some() && p.active)
        .map(|p| (p.group.clone(), p.x, p.y, p.width, p.height, p.monitor.clone(), p.stacked)).collect();
    for (g, x, y, w, h, m, stack) in active {
        for p in space.panels.iter_mut().filter(|p| p.group == g) {
            (p.x, p.y, p.width, p.height, p.stacked) = (x, y, w, h, stack);
            p.monitor.clone_from(&m);
        }
    }
}

pub fn group(space: &mut Workspace, id: &str, other: Option<&str>, stacked: bool) {
    if let Some(p) = space.panel_mut(id) { p.group = None; p.active = true; p.stacked = false; }
    space.repair_groups();
    if let Some(base) = other.filter(|&v| v != id).and_then(|v| space.panel_mut(v)) {
        let group = base.group.get_or_insert_with(|| new_id("tabs")).clone();
        base.stacked = stacked;
        let base_id = base.id.clone();
        if let Some(p) = space.panel_mut(id) { p.group = Some(group); p.active = false; p.hidden = false; }
        space.activate(&base_id);
        align_groups(space);
    } else if let Some(p) = space.panel_mut(id) {
        p.x += 32;
        p.y += 32;
    }
}

pub fn template(space: &mut Workspace, name: &str) {
    if space.monitors.is_empty() { return; }
    if name == "studio" {
        let screen = &space.monitors[0];
        for (kind, title) in [("launcher", "开发工具"), ("monitor", "系统监控"), ("weather", "时间与天气"), ("todo", "今日待办"), ("music", "正在播放")] {
            if !space.panels.iter().any(|p| p.widget.as_deref() == Some(kind)) {
                let mut panel = place_new(screen);
                panel.title = title.into();
                crate::gadgets::init(&mut panel, kind, screen, "medium");
                space.panels.push(panel);
            }
        }
    }
    let focus = space.panel("inbox").or_else(|| space.panels.iter().find(|p| p.virtual_files()))
        .or_else(|| space.panels.first()).map(|p| p.id.clone());
    if name == "focus" {
        if let Some(id) = &focus { space.activate(id); }
    }
    if name != "studio" {
        for p in &mut space.panels { p.hidden = name == "focus" && Some(&p.id) != focus.as_ref(); }
    }
    space.repair_groups();
    let mut slots = vec![Vec::new(); space.monitors.len()];
    let mut visible: Vec<_> = space.panels.iter().enumerate().filter(|(_, p)| p.visible()).map(|(i, _)| i).collect();
    if name == "project" {
        visible.sort_by_key(|&i| match space.panels[i].id.as_str() { "working" => 0, "inbox" => 1, "archive" => 3, _ => 2 });
    } else if name == "studio" {
        visible.sort_by_key(|&i| {
            let p = &space.panels[i];
            match (p.widget.as_deref(), p.id.as_str()) {
                (_, "apps") | (Some("weather"), _) => 0,
                (Some("launcher"), _) | (_, "working") => 1,
                (Some("monitor"), _) | (Some("todo"), _) => 2,
                (_, "inbox") | (Some("music"), _) => 3,
                _ => 4,
            }
        });
    }
    for (i, idx) in visible.into_iter().enumerate() {
        let screen = if name == "multi" { i % slots.len() } else { 0 };
        slots[screen].push(idx);
    }
    for (screen, mut list) in slots.into_iter().enumerate() {
        let m = &space.monitors[screen];
        let u = |v| px(v, m.dpi);
        let (gap, inset, header, min_h) = (u(16), u(28), u(HEADER), u(156));
        let (width, height) = (m.w - 2 * inset, m.h - 2 * inset);
        let max_rows = ((height + gap) / (header + gap)).max(1) as usize;
        if name == "studio" && width >= u(1070) && height >= u(300) && list.len() <= 2 * max_rows + 1 {
            if let Some(i) = list.iter().position(|&idx| space.panels[idx].widget.as_deref() == Some("music")) {
                let music = &mut space.panels[list.remove(i)];
                music.width = u(368).min(width - u(696));
                music.height = u(228);
                music.collapsed = false;
                music.x = m.x + (m.w - music.width) / 2;
                music.y = m.y + m.h - inset - music.height;
                fit(music, m);
            }
        }
        let max_cols = ((width + gap) / (u(240) + gap)).max(1) as usize;
        let cols = if name == "focus" { 1 } else { list.len().div_ceil(max_rows).max(2).min(max_cols) };
        let target = u(match name { "project" => 396, "focus" => 282, _ => 332 });
        let panel_w = target.min((width + gap) / cols as i32 - gap).max(u(240));
        let mut lanes = vec![Vec::<usize>::new(); cols];
        for (i, idx) in list.into_iter().enumerate() {
            let preferred = match name {
                "work" if cols == 2 && i < 4 => (i != 0) as usize,
                "studio" if cols == 2 => {
                    let p = &space.panels[idx];
                    match (p.widget.as_deref(), p.id.as_str()) {
                        (Some("launcher" | "monitor"), _) | (_, "apps") => 0,
                        (Some("weather" | "todo"), _) | (_, "working" | "inbox") => 1,
                        _ => (lanes[0].len() > lanes[1].len()) as usize,
                    }
                }
                "write" if cols == 2 => 1 - i % 2,
                "project" | "multi" => i % cols,
                _ => (0..cols).min_by_key(|&n| lanes[n].len()).unwrap_or(0),
            };
            let target = if lanes[preferred].len() < max_rows { Some(preferred) }
                else { (0..cols).find(|&n| lanes[n].len() < max_rows) };
            if let Some(lane) = target {
                let p = &mut space.panels[idx];
                p.collapsed = match name {
                    "focus" | "project" | "multi" => false,
                    "studio" => p.id == "archive" || lanes[lane].len() >= 4,
                    "write" => !matches!(p.id.as_str(), "inbox" | "working"),
                    _ => p.id == "archive" || i >= 3,
                };
                lanes[lane].push(idx);
            } else if let Some(&base) = lanes[preferred].last() {
                // 所有列连标题栏都放不下时，保留原有组成员并把余下的面板收进同一叠。
                let group = space.panels[base].group.get_or_insert_with(|| new_id("tabs")).clone();
                space.panels[base].stacked = true;
                let old = space.panels[idx].group.clone();
                for (n, p) in space.panels.iter_mut().enumerate() {
                    if n == idx || (old.is_some() && p.group == old) {
                        p.group = Some(group.clone());
                        p.active = false;
                        p.stacked = true;
                    }
                }
            }
        }
        for (col, lane) in lanes.into_iter().enumerate() {
            if lane.is_empty() { continue; }
            let count = lane.len() as i32;
            let spare = (height - count * header - (count - 1) * gap).max(0);
            let budget = spare / (min_h - header).max(1);
            let mut expanded = 0;
            for &i in &lane {
                let panel = &mut space.panels[i];
                if expanded >= budget { panel.collapsed = true; }
                if !panel.collapsed { expanded += 1; }
            }
            let h = (header + spare / expanded.max(1)).min(u(if name == "focus" { 166 } else { 270 })).max(min_h);
            let offset = if cols > 1 { col as i32 * (width - panel_w) / (cols - 1) as i32 }
                else if name == "focus" { width - panel_w } else { 0 };
            let mut y = m.y + inset;
            for idx in lane {
                let p = &mut space.panels[idx];
                p.width = panel_w;
                p.height = h;
                p.x = m.x + inset + offset;
                p.y = y;
                fit(p, m);
                y += visible_h(p, m.dpi) + gap;
            }
        }
    }
    space.repair_groups();
    align_groups(space);
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Guides {
    pub x: Option<i32>,
    pub y: Option<i32>,
}

pub fn snap(space: &Workspace, p: &mut PanelConfig, m: &Monitor, threshold: i32) -> Guides {
    let d = px(threshold.clamp(0, 40), m.dpi);
    let gap = px(16, m.dpi);
    let (w, h) = (p.width, visible_h(p, m.dpi));
    let mut xs = vec![(m.x, m.x), (m.x + m.w - w, m.x + m.w), (m.x + (m.w - w) / 2, m.x + m.w / 2)];
    let mut ys = vec![(m.y, m.y), (m.y + m.h - h, m.y + m.h), (m.y + (m.h - h) / 2, m.y + m.h / 2)];
    for other in space.panels.iter().filter(|q| q.id != p.id && q.visible() && q.monitor == m.name) {
        let (l, t, r, b) = (other.x, other.y, other.x + other.width, other.y + visible_h(other, m.dpi));
        xs.extend([(l, l), (r - w, r), (r + gap, r + gap), (l - gap - w, l - gap)]);
        ys.extend([(t, t), (b - h, b), (b + gap, b + gap), (t - gap - h, t - gap)]);
    }
    let mut guides = Guides::default();
    if d > 0 {
        let find = |values: Vec<(i32, i32)>, v: i32| values.into_iter().min_by_key(|(x, _)| (x - v).abs()).filter(|(x, _)| (x - v).abs() <= d);
        if let Some((x, line)) = find(xs, p.x) { p.x = x; guides.x = Some(line); }
        if let Some((y, line)) = find(ys, p.y) { p.y = y; guides.y = Some(line); }
    }
    fit(p, m);
    guides
}

pub fn snap_resize(space: &Workspace, p: &mut PanelConfig, m: &Monitor, edge: (i32, i32), distance: i32) -> Guides {
    let (ex, ey) = edge;
    let threshold = px(distance.clamp(0, 40), m.dpi);
    let gap = px(16, m.dpi);
    let mut xs = vec![m.x, m.x + m.w];
    let mut ys = vec![m.y, m.y + m.h];
    for q in space.panels.iter().filter(|q| q.id != p.id && q.visible() && q.monitor == m.name) {
        let (right, bottom) = (q.x + q.width, q.y + visible_h(q, m.dpi));
        xs.extend([q.x, right, if ex > 0 { q.x - gap } else { right + gap }]);
        ys.extend([q.y, bottom, if ey > 0 { q.y - gap } else { bottom + gap }]);
    }
    let adjust = |start: &mut i32, len: &mut i32, side: i32, values: Vec<i32>, min: i32| -> Option<i32> {
        if side == 0 || threshold == 0 { return None; }
        let edge = if side > 0 { *start + *len } else { *start };
        let best = values.into_iter().filter(|&v| (v - edge).abs() <= threshold && *len + (v - edge) * side >= min)
            .min_by_key(|v| (v - edge).abs())?;
        *len += (best - edge) * side;
        if side < 0 { *start = best; }
        Some(best)
    };
    let x = adjust(&mut p.x, &mut p.width, ex, xs, px(240, m.dpi));
    let y = adjust(&mut p.y, &mut p.height, ey, ys, px(156, m.dpi));
    fit(p, m);
    Guides { x: x.filter(|v| *v == if ex < 0 { p.x } else { p.x + p.width }),
        y: y.filter(|v| *v == if ey < 0 { p.y } else { p.y + p.height }) }
}
