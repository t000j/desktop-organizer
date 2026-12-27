use crate::{
    assets::Assets, catalog::{Catalog, Scan}, commands::Preview, config, desktop::{self, DoubleClick, Mask},
    file_ops::{self, Row}, input::Gesture, layout::{self, px, SHADOW}, model::{key, AppConfig, Appearance, LayoutSnapshot, UndoSnapshot},
    renderer::Renderer, rules, search::Index, shell::{self, Watches}, startup, tray,
    view::{Frame, Ui}, web::Web, widgets::Widgets, window::{self, Event}, AppResult,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet}, path::{Path, PathBuf}, time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM}, System::{Com::IDataObject, DataExchange::GetClipboardSequenceNumber, Ole::OleFlushClipboard},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub struct Clipboard {
    pub _object: IDataObject,
    pub sequence: u32,
    pub panel: String,
    pub cut: bool,
}

pub struct App {
    pub host: HWND,
    pub cfg: AppConfig,
    pub windows: HashMap<String, HWND>,
    pub ui: HashMap<String, Ui>,
    pub folders: HashMap<String, Vec<Row>>,
    pub desktop: Vec<Row>,
    pub own_changes: HashSet<String>,
    pub apps: Vec<Row>,
    pub history: HashMap<String, Row>,
    pub web: Option<Web>,
    pub page: String,
    pub editing: Option<String>,
    pub preview: Option<Preview>,
    pub incoming: Vec<String>,
    pub remote: Vec<PathBuf>,
    pub look_preview: Option<Appearance>,
    pub widgets: Widgets,
    pub mask: Mask,
    pub clipboard: Option<Clipboard>,
    pub renderer: Renderer,
    pub gesture: Option<Gesture>,
    pub job: Option<crate::jobs::Job>,
    pub guides: [Option<HWND>; 2],
    pub tooltip: Option<HWND>,
    pub hint: Option<(Instant, String, usize)>,
    pub index: Index,
    pub updater: crate::update::Updater,
    pub ticket: u64,
    pub query: String,
    pub scope: String,
    pub indexed: Vec<Row>,
    pub notice: String,
    pub unavailable: Vec<String>,
    pub desktop_id: Option<String>,
    pub exiting: bool,
    pub scanned: bool,
    pub revision: u64,
    catalog: Catalog,
    watches: Watches,
    watched: Vec<(String, u32)>,
    assets: Assets,
    clicks: DoubleClick,
    pub mask_problem: Option<String>,
    last_second: u64,
    fast_timer: bool,
    last_scan: Instant,
    last_apps: Instant,
    scan_due: Option<Instant>,
    shell_due: Option<Instant>,
    shell_retries: u8,
    desktop_layer: Option<desktop::DesktopLayer>,
    last_layer_check: Instant,
    virtual_sessions: HashMap<String, LayoutSnapshot>,
    tray_ok: bool,
}

impl App {
    pub fn new(host: HWND) -> AppResult<Self> {
        let screens = layout::monitors();
        let (mut cfg, msg) = config::load(&screens)?;
        layout::restore(&mut cfg.space, &screens);
        (cfg.preferences.startup, cfg.preferences.explorer) = startup::current();
        cfg.preferences.widget_menu = startup::has_widget_menu();
        let now = Instant::now();
        Ok(Self {
            host, cfg, windows: HashMap::new(), ui: HashMap::new(), folders: HashMap::new(), desktop: vec![], apps: vec![],
            own_changes: HashSet::new(), history: HashMap::new(),
            web: None, page: String::new(), editing: None, preview: None, incoming: vec![], remote: vec![],
            look_preview: None, widgets: Widgets::default(), mask: Mask::default(), clipboard: None, renderer: Renderer::new()?,
            gesture: None, job: None, guides: [None; 2], hint: None, tooltip: None, index: Index::new(),
            updater: crate::update::Updater::new(),
            ticket: 0, query: String::new(), scope: String::new(), indexed: vec![],
            notice: msg.unwrap_or_default(), unavailable: vec![], desktop_id: None, exiting: false, scanned: false, revision: 0,
            catalog: Catalog::new(), watches: Watches::default(), watched: vec![], assets: Assets::new(), clicks: DoubleClick::default(),
            mask_problem: None, last_second: crate::model::now(), fast_timer: false, last_scan: now, last_apps: now, scan_due: None,
            virtual_sessions: HashMap::new(), tray_ok: false, shell_due: None, shell_retries: 0, desktop_layer: None, last_layer_check: now,
        })
    }

    pub fn start(&mut self) -> AppResult {
        if let Err(e) = self.recover() {
            self.notice = format!("上次操作暂时无法恢复，已保留日志。请在系统设置中查看恢复记录。\n{e}");
        }
        if config::journal().try_exists().unwrap_or(true) { self.cfg.auto_rules = false; }
        if self.cfg.auto_rules && rules::validate(&self.cfg.rules, &self.cfg).is_err() {
            self.cfg.auto_rules = false;
            self.notice = "当前布局的规则目标已变化，自动整理已暂停".into();
        }
        if !config::config_path().exists() { config::save(&self.cfg)?; }
        self.tray_ok = tray::add(self.host).is_ok();
        for (id, key, label) in window::HOTKEYS {
            if unsafe { RegisterHotKey(Some(self.host), id, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, key) }.is_err() {
                self.unavailable.push(label.into());
            }
        }
        if self.cfg.preferences.double_click_hide && desktop::listen(self.host, true).is_err() {
            self.unavailable.push("桌面双击".into());
        }
        if !self.unavailable.is_empty() {
            if !self.notice.is_empty() { self.notice.push('\n'); }
            self.notice.push_str(&format!("以下入口不可用，仍可使用托盘菜单\n{}", self.unavailable.join("\n")));
        }
        self.desktop_id = desktop::virtual_id();
        if let Some(id) = self.desktop_id.as_ref().and_then(|id| self.cfg.preferences.desktops.get(id)) {
            if self.cfg.active_layout.as_ref() != Some(id) {
                if let Some(item) = self.cfg.layouts.iter().find(|s| s.id == *id).cloned() { self.use_layout(item, true)?; }
            }
        }
        self.sync(true)?;
        if !self.notice.is_empty() { tray::notify(self.host, &self.notice); }
        else if self.cfg.hidden { tray::notify(self.host, "分区和组件已隐藏，按 Ctrl + Alt + H 恢复"); }
        Ok(())
    }

    pub fn recover(&mut self) -> AppResult {
        if let Some(operation) = file_ops::recover(&self.cfg, false)? {
            let message = format!("检测到未结束的{operation}。\n是否按操作日志还原？遇到同名或已变化的文件会停止。");
            if window::confirm(self.owner(), &message) {
                file_ops::recover(&self.cfg, true)?;
                self.notice = "已按操作日志还原上次未完成的文件操作".into();
            }
            else { self.notice = "上次的文件操作尚未恢复，可在设置中继续恢复".into(); }
        }
        Ok(())
    }

    pub fn owner(&self) -> HWND { self.web.as_ref().filter(|w| w.visible).map_or(self.host, |w| w.hwnd) }

    pub fn report(&mut self, msg: &str) {
        self.notice = msg.to_owned();
        if let Some(web) = self.web.as_mut().filter(|web| web.visible) {
            if web.send(json!({"type":"error","message":msg})).is_ok() { return; }
        }
        window::error(Some(self.host), msg);
    }

    pub fn inform(&mut self, text: &str) {
        self.notice = text.into();
        if let Some(web) = self.web.as_mut().filter(|w| w.visible) {
            let _ = web.send(json!({"type":"notice","message":text}));
        } else { tray::notify(self.host, text); }
    }

    pub fn scan(&mut self, force: bool, apps: bool) {
        self.catalog.request(&self.cfg, &self.ui, force, apps);
        self.last_scan = Instant::now();
        if apps { self.last_apps = Instant::now(); }
    }

    fn update_watchers(&mut self) {
        // 桌面目录优先注册，避免引用目录很多时把用户桌面或公共桌面挤出监听范围。
        let mut dirs = Vec::new();
        let mut seen = HashSet::new();
        let mut watch = |path: &str, message| {
            if dirs.len() < 128 && seen.insert(key(path)) { dirs.push((path.to_owned(), message)); }
        };
        for path in shell::desktops() { watch(&path.to_string_lossy(), window::DESKTOP_CHANGE); }
        for panel in &self.cfg.space.panels {
            if let Some(root) = &panel.real_folder {
                let folder = self.ui.get(&panel.id).and_then(|ui| ui.folder.as_deref()).unwrap_or(root);
                watch(folder, window::SHELL_CHANGE);
            }
            for item in &panel.items {
                if let Some(path) = Path::new(&item.path).parent().and_then(Path::to_str) { watch(path, window::SHELL_CHANGE); }
            }
        }
        dirs.sort_unstable();
        if self.watched != dirs {
            self.watches.reset(self.host, &dirs);
            self.watched = dirs;
        }
    }

    pub fn refresh_mask(&mut self) {
        if !self.cfg.preferences.hide_managed || self.cfg.hidden || self.shell_due.is_some() {
            self.mask.clear();
        } else {
            self.mask.configure(&self.cfg.space, &self.desktop);
        }
        if !self.mask.enabled() {
            if let Some(preview) = &mut self.preview { preview.restoring = None; }
            self.set_mask_problem(None);
        }
    }

    fn set_mask_problem(&mut self, problem: Option<String>) {
        if self.mask_problem == problem { return; }
        let first = self.mask_problem.is_none();
        self.mask_problem.clone_from(&problem);
        if matches!(self.page.as_str(), "preview" | "settings" | "panels") {
            let _ = self.send(json!({"type":"maskStatus","problem":problem}));
        } else if let Some(text) = problem.filter(|_| first) { self.inform(&text); }
    }

    pub fn poll_mask(&mut self) -> AppResult {
        let restoring = self.preview.as_ref().and_then(|p| p.restoring);
        let result = match self.mask.poll() {
            Some(result) => result,
            None if restoring.is_some_and(|start| start.elapsed() >= Duration::from_secs(6)) => Err("桌面仍在变化，稍后会自动重试".into()),
            None => return Ok(()),
        };
        let problem = match result {
            Ok(0) => None,
            Ok(n) => Some(format!("{n} 个原图标无法准确匹配，已保留")),
            Err(e) if !self.mask.enabled() => Some(e.to_string()),
            Err(e) => Some(format!("未能隐藏原图标。{e}")),
        };
        // 恢复操作只属于发起它的空预览。离开页面或生成新预览后，旧结果不能关闭新窗口。
        if let Some(preview) = self.preview.as_mut().filter(|p| p.restoring.is_some() && p.kind == "organize") {
            preview.restoring = None;
            self.mask_problem = problem;
            if self.page == "preview" && self.mask_problem.is_none() && preview.revision == self.revision && !self.cfg.hidden {
                return self.hide_web();
            }
            return self.refresh_organize(true);
        }
        self.set_mask_problem(problem);
        Ok(())
    }

    pub fn id_for(&self, hwnd: HWND) -> Option<String> {
        self.windows.iter().find_map(|(id, &h)| (h == hwnd).then(|| id.clone()))
    }

    pub fn rows(&self, id: &str) -> &[Row] { self.folders.get(id).map(Vec::as_slice).unwrap_or_default() }

    pub fn frame(&self, id: &str) -> Frame {
        let space = &self.cfg.space;
        Frame::new(space, self.look_preview.as_ref().unwrap_or(&space.look), space.panel(id).unwrap(), &self.ui[id])
    }

    pub fn paint(&mut self, id: &str) -> AppResult {
        let Some(&hwnd) = self.windows.get(id) else { return Ok(()) };
        let space = &self.cfg.space;
        let Some(p) = space.panel(id).filter(|p| p.visible() && !self.cfg.hidden) else { return Ok(()) };
        let look = self.look_preview.as_ref().unwrap_or(&space.look);
        let rows = self.folders.get(id).map(Vec::as_slice).unwrap_or_default();
        let ui = &self.ui[id];
        window::pad(hwnd, px(SHADOW, layout::monitor(&space.monitors, p).dpi));
        if self.renderer.paint(hwnd, space, look, p, ui, rows, &mut self.assets, &self.widgets).is_err() {
            self.renderer = Renderer::new()?;
            self.renderer.paint(hwnd, space, look, p, ui, rows, &mut self.assets, &self.widgets)?;
        }
        Ok(())
    }

    pub fn paint_all(&mut self) -> AppResult {
        let ids: Vec<_> = self.windows.keys().cloned().collect();
        for id in ids { self.paint(&id)?; }
        Ok(())
    }

    pub fn refresh_wallpaper(&mut self) { self.assets.refresh_wallpaper(); }

    pub fn recreate(&mut self) {
        self.cancel_gesture();
        self.mask.clear();
        self.clear_hint();
        if let Some(hwnd) = self.tooltip.take() { unsafe { let _ = DestroyWindow(hwnd); } }
        self.web.take();
        self.page.clear();
        self.editing = None;
        self.query.clear();
        self.indexed.clear();
        self.scope.clear();
        self.ticket += 1;
        self.preview = None;
        self.look_preview = None;
        for (_, hwnd) in self.windows.drain() { window::close_panel(hwnd); }
        for hwnd in self.guides.iter_mut().filter_map(Option::take) { unsafe { let _ = DestroyWindow(hwnd); } }
    }

    pub fn sync(&mut self, reset: bool) -> AppResult {
        self.clear_hint();
        if reset || self.cfg.hidden || !self.cfg.preferences.hide_managed { self.mask.clear(); }
        if reset || self.cfg.hidden { self.renderer.clear_images(); }
        if self.cfg.hidden { self.assets.release_icons(); }
        if reset {
            // 整体切换和撤销已先确认放弃草稿。仅在操作成功后才清除它，避免旧草稿写回同 ID 的新面板。
            if let Some(id) = self.editing.take() { let _ = self.send(json!({"type":"panelDiscarded","id":id})); }
            self.ui.clear();
            self.folders.clear();
        }
        let space = &self.cfg.space;
        if self.editing.as_deref().is_some_and(|id| space.panel(id).is_none()) { self.editing = None; }
        self.windows.retain(|id, hwnd| {
            if space.panel(id).is_some() { true } else { window::close_panel(*hwnd); false }
        });
        self.ui.retain(|id, _| space.panel(id).is_some());
        self.folders.retain(|id, _| space.panel(id).is_some());
        for p in &space.panels {
            let ui = self.ui.entry(p.id.clone()).or_default();
            if ui.folder.as_deref().is_some_and(|dir| !p.real_folder.as_deref().is_some_and(|root| Path::new(dir).starts_with(root))) {
                ui.navigate(None);
                self.folders.remove(&p.id);
            }
            if let Some(rows) = self.folders.get_mut(&p.id) {
                if p.virtual_files() {
                    let refs: HashMap<_, _> = p.items.iter().map(|i| (i.path.as_str(), i)).collect();
                    rows.retain_mut(|r| {
                        if let Some(item) = refs.get(r.path.as_str()) {
                            r.pinned = item.pinned;
                            r.tag.clone_from(&item.tag);
                            true
                        } else { false }
                    });
                }
                file_ops::sort(rows, p);
                ui.reindex(rows);
            } else { ui.reindex(&[]); }
            if !self.windows.contains_key(&p.id) {
                let hwnd = window::create_panel()?;
                self.windows.insert(p.id.clone(), hwnd);
            }
            let hwnd = self.windows[&p.id];
            crate::transfer::configure(hwnd, (p.visible() && !self.cfg.hidden).then_some(p));
            unsafe { let _ = SetWindowTextW(hwnd, &windows::core::HSTRING::from(p.title.as_str())); }
            if !p.visible() || self.cfg.hidden { window::show(hwnd, false, true); }
        }
        if self.cfg.space.look.samples_wallpaper() && !self.assets.sampled { self.assets.refresh_wallpaper(); }
        self.widgets.tiles.clear();
        if reset {
            self.widgets.icons.clear();
            self.widgets.lyrics.clear();
            self.widgets.albums.clear();
            self.widgets.agenda.months.clear();
        }
        self.refresh_widget_files();
        self.widget_tick(true, false)?;
        self.paint_all()?;
        for p in self.cfg.space.panels.iter().filter(|p| p.visible() && !self.cfg.hidden) {
            window::show_panel(self.windows[&p.id], p);
        }
        self.update_watchers();
        self.scan(true, false);
        self.refresh_mask();
        self.push_state()?;
        self.send_plugins()?;
        Ok(())
    }

    // 任何持久化失败都保留之前的配置，布局和规则一起恢复。
    pub fn change<F>(&mut self, label: &str, reset: bool, action: F) -> AppResult
    where F: FnOnce(&mut AppConfig) -> AppResult {
        if reset && !self.can_leave_editor() { return Ok(()); }
        self.cancel_gesture();
        let mut next = self.cfg.clone();
        let mut before = next.checkpoint(label);
        action(&mut next)?;
        next.space.normalize()?;
        layout::restore(&mut next.space, &self.cfg.space.monitors);
        if next.rules != before.rules { next.auto_rules = false; }
        if next.auto_rules && rules::validate(&next.rules, &next).is_err() { next.auto_rules = false; }
        before.saved = self.cfg.layout_change(&next);
        if !label.is_empty() && (before.saved.is_some() || next.space != before.before || next.rules != before.rules || next.pending != before.pending ||
            next.active_layout != before.active_layout) { next.record(before); }
        config::save(&next)?;
        self.widgets.icons.retain(|id, _| {
            self.cfg.space.panel(id).zip(next.space.panel(id)).is_some_and(|(a, b)| {
                a.options.shortcuts == b.options.shortcuts && a.options.icon_pack == b.options.icon_pack
            })
        });
        self.cfg = next;
        self.revision += 1;
        self.sync(reset)
    }

    pub fn commit_position(&mut self, step: UndoSnapshot) -> AppResult {
        if step.before == self.cfg.space { return Ok(()); }
        let mut next = self.cfg.clone();
        next.record(step.clone());
        if let Err(e) = config::save(&next) {
            self.cfg.space = step.before;
            self.paint_all()?;
            return Err(e.into());
        }
        self.cfg = next;
        self.revision += 1;
        self.push_state()
    }

    fn accept(&mut self, mut scan: Scan) -> AppResult {
        let old: HashSet<_> = self.desktop.iter().map(|r| key(&r.path)).collect();
        let offline: HashSet<_> = scan.offline.iter().map(|d| key(d)).collect();
        for old in &self.desktop {
            if Path::new(&old.path).parent().is_some_and(|p| offline.contains(&key(&p.to_string_lossy()))) {
                scan.desktop.push(old.clone());
            }
        }
        let changed = !self.scanned || self.desktop != scan.desktop;
        self.desktop = scan.desktop;
        let added: Vec<_> = if self.scanned && self.cfg.auto_rules {
            self.desktop.iter().filter(|row| {
                let path = key(&row.path);
                !old.contains(&path) && !self.own_changes.contains(&path) && !row.missing && !row.inaccessible
            }).cloned().collect()
        } else { vec![] };
        if offline.is_empty() { self.own_changes.clear(); }
        self.scanned = true;
        let apps_changed = scan.apps.is_some() || self.history != scan.history;
        self.widgets.windows_recent = scan.recent;
        self.history = scan.history;
        if let Some(apps) = scan.apps { self.apps = apps; }
        let mut redraw = vec![];
        if self.widgets.icons != scan.icons {
            self.widgets.icons = scan.icons;
            redraw.extend(self.widgets.icons.keys().cloned());
        }
        for p in &self.cfg.space.panels {
            if p.widget.is_some() { continue; }
            let mut rows = scan.folders.remove(&p.id).unwrap_or_default();
            file_ops::sort(&mut rows, p);
            let ui = self.ui.get_mut(&p.id).unwrap();
            let error = scan.errors.remove(&p.id);
            if self.folders.get(&p.id) != Some(&rows) || ui.error != error {
                ui.error = error;
                ui.reindex(&rows);
                self.folders.insert(p.id.clone(), rows);
                redraw.push(p.id.clone());
            }
        }
        if !added.is_empty() {
            let plans = rules::automatic(&self.cfg, &added);
            if !plans.is_empty() {
                if let Err(err) = file_ops::apply(&mut self.cfg, &plans, "自动整理新项目", file_ops::PlanMode::Files) {
                    self.cfg.auto_rules = false;
                    config::save(&self.cfg)?;
                    self.inform(&format!("自动整理已暂停 · {err}"));
                } else {
                    self.revision += 1;
                    if !self.cfg.pending.is_empty() {
                        self.inform(&format!("有 {} 项需要在整理规则中确认", self.cfg.pending.len()));
                    }
                    self.sync(false)?;
                    return Ok(());
                }
            }
        }
        redraw.extend(self.refresh_widget_files());
        for id in &redraw {
            let offset = self.frame(id).offset;
            self.ui.get_mut(id).unwrap().scroll = offset;
            self.paint(id)?;
        }
        if changed {
            self.refresh_mask();
            self.mask.audit();
        }
        self.refresh_organize(changed)?;
        if self.page == "search" && (apps_changed || changed || !redraw.is_empty()) { self.search_results(None)?; }
        if !redraw.is_empty() { self.push_counts()?; }
        Ok(())
    }

    fn virtual_switch(&mut self) -> AppResult {
        let Some(id) = desktop::virtual_id() else { return Ok(()) };
        if self.desktop_id.as_ref() == Some(&id) { return Ok(()); }
        let old = self.desktop_id.replace(id.clone());
        let bindings = &self.cfg.preferences.desktops;
        // 登录时可能尚无可识别的前台窗口，首次取得桌面标识不代表用户切换了桌面。
        if old.is_none() && !self.windows.values().any(|&hwnd| desktop::on_current(hwnd) == Some(false)) {
            if let Some(target) = bindings.get(&id).filter(|target| self.cfg.active_layout.as_ref() != Some(*target)) {
                if let Some(item) = self.cfg.layouts.iter().find(|s| &s.id == target).cloned() { return self.use_layout(item, true); }
            }
            return self.push_state();
        }
        if let Some(prev) = old.filter(|v| bindings.contains_key(v)) {
            let mut snapshot = self.cfg.snapshot("虚拟桌面会话");
            snapshot.id = self.cfg.active_layout.clone().unwrap_or_default();
            self.virtual_sessions.insert(prev, snapshot);
        }
        let target = bindings.get(&id).and_then(|link| self.virtual_sessions.get(&id).filter(|s| s.id == *link)
            .or_else(|| self.cfg.layouts.iter().find(|s| &s.id == link))).cloned();
        self.recreate();
        if let Some(item) = target { self.use_layout(item, true) } else { self.sync(false) }
    }

    pub fn animation_timer(&mut self, fast: bool) {
        if self.fast_timer == fast { return; }
        let interval = if fast { 16 } else { window::POLL_MS };
        if unsafe { SetTimer(Some(self.host), 1, interval, None) } != 0 { self.fast_timer = fast; }
    }

    fn workspace_failed(&mut self, reason: &str) -> AppResult {
        let visible = self.web.take().is_some_and(|web| web.visible);
        self.hide_web()?;
        let message = format!("工作区没有加载成功。\n{reason}\n请从托盘菜单重新打开“设置与工作区”。");
        if visible { self.report(&message); } else { self.inform(&message); }
        Ok(())
    }

    fn schedule_shell_restore(&mut self) {
        self.cancel_gesture();
        self.clear_hint();
        self.mask.clear();
        self.shell_retries = 5;
        self.shell_due = Some(Instant::now() + Duration::from_millis(350));
    }

    fn restore_shell(&mut self) -> AppResult {
        self.shell_due = None;
        // Explorer 发出 TaskbarCreated 时，桌面图标视图和工作区可能还没恢复。
        if !desktop::available() && self.shell_retries > 0 {
            self.shell_retries -= 1;
            self.shell_due = Some(Instant::now() + Duration::from_secs(1));
            return Ok(());
        }
        let screens = layout::monitors();
        if screens != self.cfg.space.monitors {
            let step = self.cfg.checkpoint("恢复显示器布局");
            layout::restore(&mut self.cfg.space, &screens);
            self.commit_position(step)?;
        }
        if let Some(web) = &self.web { let _ = web.keep_visible(&screens); }
        self.watched.clear();
        self.assets.sampled = false;
        self.renderer.clear_images();
        if self.cfg.preferences.double_click_hide { let _ = desktop::listen(self.host, true); }
        self.sync(false)
    }

    // 显示桌面并不一定触发分区的 WM_ACTIVATE。沿用主定时器，只在桌面切换或窗口掉层时恢复。
    fn maintain_desktop(&mut self) -> AppResult {
        if self.cfg.hidden || self.shell_due.is_some() || self.last_layer_check.elapsed() < Duration::from_millis(200) { return Ok(()); }
        self.last_layer_check = Instant::now();
        let foreground = unsafe { GetForegroundWindow() };
        let previous = self.desktop_layer;
        self.desktop_layer = desktop::DesktopLayer::current(foreground);
        if previous != self.desktop_layer { self.mask.check_surface(); }
        let Some(layer) = self.desktop_layer else { return Ok(()) };
        if layer.entered(previous) { self.mask.audit(); }
        let mut redraw = Vec::new();
        for panel in self.cfg.space.panels.iter().filter(|p| p.visible()) {
            let Some(&hwnd) = self.windows.get(&panel.id) else { continue };
            let invisible = unsafe { IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() };
            match layer.update(previous, hwnd == foreground, invisible) {
                desktop::LayerUpdate::Keep => continue,
                desktop::LayerUpdate::Repaint => redraw.push(panel.id.clone()),
                desktop::LayerUpdate::Position => {}
            }
            window::show_panel(hwnd, panel);
        }
        for id in redraw { self.paint(&id)?; }
        Ok(())
    }

    fn tick(&mut self) -> AppResult {
        self.update_tick()?;
        if self.web.as_ref().is_some_and(Web::timed_out) {
            self.workspace_failed("等待页面响应超过 15 秒。")?;
        }
        self.show_hint()?;
        if self.gesture.is_none() {
            if self.shell_due.is_some_and(|due| Instant::now() >= due) { self.restore_shell()?; }
            self.maintain_desktop()?;
            if self.scan_due.is_some_and(|due| Instant::now() >= due) || self.last_scan.elapsed().as_secs() >= 8 {
                self.scan_due = None;
                self.scan(false, self.last_apps.elapsed().as_secs() >= 300);
            }
            if let Some(scan) = self.catalog.poll() { self.accept(scan)?; }
        }
        self.poll_mask()?;
        let changed = self.assets.drain(self.cfg.hidden);
        if !changed.is_empty() {
            let ids: Vec<_> = self.windows.keys().filter(|id| changed.contains("") ||
                self.rows(id).iter().any(|v| changed.contains(&v.path)) ||
                self.widgets.icons.get(*id).into_iter().flatten().flatten().any(|r| changed.contains(&r.path)) ||
                self.widgets.recent.get(*id).into_iter().flatten().any(|r| changed.contains(&r.path))).cloned().collect();
            for id in ids { self.paint(&id)?; }
        }
        while let Some((ticket, result)) = self.index.poll() {
            if ticket != self.ticket || self.page != "search" { continue; }
            match result {
                Ok(rows) => { self.indexed = rows; self.search_results(None)?; }
                Err(msg) => self.search_results(Some(&format!("Windows Search 未返回结果 · {msg}")))?,
            }
        }
        let second = crate::model::now();
        let slow = self.last_second != second;
        self.widget_tick(slow, true)?;
        if !slow { return Ok(()); }
        self.last_second = second;
        if self.web.as_ref().is_some_and(Web::idle) && self.page.is_empty() && !self.cfg.space.panels.iter().any(|p| {
            !self.cfg.hidden && p.visible() && !p.collapsed && p.widget.as_deref().and_then(|kind| kind.strip_prefix("plugin:"))
                .is_some_and(|id| self.cfg.preferences.plugins.iter().any(|plugin| plugin.enabled && plugin.id == id))
        }) { self.web.take(); }
        if !self.tray_ok { self.tray_ok = tray::add(self.host).is_ok(); }
        if self.gesture.is_none() && self.editing.is_none() { self.virtual_switch()?; }
        if self.clipboard.as_ref().is_some_and(|c| c.sequence != unsafe { GetClipboardSequenceNumber() }) { self.clipboard = None; }
        Ok(())
    }

    fn host_message(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> AppResult {
        match msg {
            WM_TIMER => self.tick()?,
            WM_CLOSE => self.exiting = self.can_leave_editor(),
            WM_POWERBROADCAST => self.schedule_shell_restore(),
            WM_COMPACTING => {
                self.renderer.clear_images();
                self.assets.release_icons();
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                self.mask.check_surface();
                self.mask.request();
                let screens = layout::monitors();
                if let Some(web) = &self.web { let _ = web.keep_visible(&screens); }
                self.assets.sampled = false;
                if self.cfg.space.look.samples_wallpaper() || self.look_preview.as_ref().is_some_and(Appearance::samples_wallpaper) {
                    self.assets.refresh_wallpaper();
                    self.paint_all()?;
                }
                if screens != self.cfg.space.monitors {
                    self.cancel_gesture();
                    let step = self.cfg.checkpoint("切换显示器");
                    layout::restore(&mut self.cfg.space, &screens);
                    self.commit_position(step)?;
                    self.sync(false)?;
                } else { self.scan_due = Some(Instant::now() + Duration::from_millis(250)); }
            }
            WM_HOTKEY => match w.0 {
                1 => self.open_page("search", "", Value::Null)?,
                2 => self.command(json!({"cmd":"toggle"}))?,
                4 => self.open_page("new", "", Value::Null)?,
                _ => {}
            },
            tray::MESSAGE => match l.0 as u32 {
                WM_LBUTTONDBLCLK => self.open_page("search", "", Value::Null)?,
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    if let Some(v) = tray::main_menu(self.host, window::cursor(), &self.cfg)? { self.command(v)?; }
                }
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }

    pub fn dispatch(&mut self, event: Event) -> AppResult {
        match event {
            Event::Web(hwnd, message) => {
                let Some(web) = self.web.as_mut().filter(|web| web.hwnd == hwnd) else { return Ok(()); };
                match message["cmd"].as_str() {
                    Some("ready") => web.ready()?,
                    Some("rendered") => web.rendered(),
                    Some("startupError") => self.workspace_failed(message["reason"].as_str().unwrap_or("页面脚本执行失败。"))?,
                    _ if self.job.is_none() => self.command(message)?,
                    _ => {}
                }
            }
            Event::WebFailed(hwnd, reason) => if self.web.as_ref().is_some_and(|web| web.hwnd == hwnd) { self.workspace_failed(&reason)?; },
            Event::IconLayout(list) => self.mask.layout_changed(Some(list)),
            Event::ShellChange(desktop) => {
                if desktop { self.mask.layout_changed(None); }
                self.scan_due = Some(Instant::now() + Duration::from_millis(240));
            }
            event if self.job.is_some() => return self.during_job(event),
            Event::Exit => self.exiting = true,
            Event::Explorer => {
                self.tray_ok = tray::add(self.host).is_ok();
                self.schedule_shell_restore();
            }
            Event::DesktopClick(point) => {
                if self.cfg.preferences.double_click_hide && self.clicks.hit(point) {
                    self.command(json!({"cmd":"toggle"}))?;
                    if self.cfg.hidden { self.inform("分区和组件已隐藏。再次双击桌面空白处或按 Ctrl + Alt + H 恢复。"); }
                }
            }
            Event::Cli(args) => self.cli(args)?,
            Event::Hover(hwnd, enter) => if let Some(id) = self.id_for(hwnd) {
                self.ui.get_mut(&id).unwrap().drop_over = enter;
                self.paint(&id)?;
            },
            Event::DropFiles(hwnd, paths, from, copy) => if let Some(id) = self.id_for(hwnd) {
                if self.cfg.space.panel(&id).is_some_and(|p| p.widget.as_deref() == Some("launcher")) {
                    self.drop_launchers(&id, paths)?;
                } else { self.add_files(&id, paths, from, copy, false)?; }
            },
            Event::DesktopDrop(id, paths, copy) => self.to_desktop(&id, paths, copy)?,
            Event::Message(hwnd, msg, w, l) if hwnd == self.host => self.host_message(msg, w, l)?,
            Event::Message(hwnd, msg, _, _) if self.web.as_ref().is_some_and(|v| v.hwnd == hwnd) => {
                match msg {
                    WM_SIZE | WM_MOVE | WM_DPICHANGED => self.web.as_ref().unwrap().resize()?,
                    WM_CLOSE => self.hide_web()?,
                    _ => {}
                }
            }
            Event::Message(hwnd, msg, w, l) => if let Some(id) = self.id_for(hwnd) { self.panel_message(&id, hwnd, msg, w, l)?; },
        }
        Ok(())
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.recreate();
        self.watches = Watches::default();
        let _ = desktop::listen(self.host, false);
        tray::remove(self.host);
        unsafe {
            if self.clipboard.as_ref().is_some_and(|c| c.sequence == GetClipboardSequenceNumber()) { let _ = OleFlushClipboard(); }
            for (id, ..) in window::HOTKEYS { let _ = UnregisterHotKey(Some(self.host), id); }
            let _ = KillTimer(Some(self.host), 1);
            let _ = DestroyWindow(self.host);
        }
    }
}
