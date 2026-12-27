use crate::{
    app::App, config, file_ops::Proposal, layout, model::{now, valid_path, Appearance, LayoutSnapshot},
    search, shell, web::Web, window, AppResult,
};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, path::Path};

pub struct Preview {
    pub token: String,
    pub kind: String,
    pub label: String,
    pub plans: Vec<Proposal>,
    pub revision: u64,
    pub restoring: Option<std::time::Instant>,
    pub cut: Option<u32>,
    pub signatures: HashMap<String, Option<String>>,
}

pub fn string<'a>(v: &'a Value, field: &str) -> &'a str { v[field].as_str().unwrap_or_default() }

pub fn required<'a>(v: &'a Value, field: &str) -> AppResult<&'a str> {
    let text = string(v, field).trim();
    if text.is_empty() || text.contains('\0') { return Err(format!("请填写有效的 {field}").into()); }
    Ok(text)
}

fn summaries(list: &[LayoutSnapshot]) -> Vec<Value> {
    list.iter().map(|v| json!({"id":v.id,"name":v.name,"saved":v.saved,"count":v.space.panels.len(),"screens":v.space.monitors.len()})).collect()
}

impl App {
    fn state(&self) -> Value {
        let cfg = &self.cfg;
        let prefs = &cfg.preferences;
        if self.page == "search" {
            // 搜索窗口只用到当前面板名称和几个开关，不复制便签、任务、启动参数或布局历史。
            let panels: Vec<_> = cfg.space.panel(&self.scope).into_iter().map(|p| json!({"id":p.id,"title":p.title})).collect();
            return json!({"panels":panels,"hidden":cfg.hidden,
                "prefs":{"workspace_dark":prefs.workspace_dark,"everything_exe":prefs.everything_exe.is_some()}});
        }
        let panels: Vec<_> = cfg.space.panels.iter().map(|p| {
            let mut value = json!({
                "id":p.id,"title":p.title,"x":p.x,"y":p.y,"width":p.width,"height":p.height,"monitor":p.monitor,
                "color":p.color,"collapsed":p.collapsed,"hidden":p.hidden,"locked":p.locked,"real_folder":p.real_folder,
                "view":p.view,"sort":p.sort,"descending":p.descending,"icon_size":p.icon_size,"opacity_override":p.opacity_override,
                "thumbnails":p.thumbnails,"group":p.group,"stacked":p.stacked,"active":p.active,"widget":p.widget
            });
            if self.page == "panels" && p.widget.is_some() {
                value["note"] = json!(p.note);
                value["tasks"] = json!(p.tasks);
                value["options"] = json!(p.options);
                value["rotating"] = json!(p.widget.as_deref() == Some("wallpaper")
                    && prefs.wallpaper_source.as_ref() == Some(&crate::gadgets::gallery::permission(p)));
            }
            value["count"] = json!(self.rows(&p.id).len());
            value["positionLocked"] = json!(cfg.space.position_locked(p));
            value["filter"] = json!(self.ui.get(&p.id).map(|u| &u.filter));
            value["error"] = json!(self.ui.get(&p.id).and_then(|u| u.error.as_ref()));
            value["missing"] = json!(self.rows(&p.id).iter().filter(|r| r.missing).count());
            value
        }).collect();
        let plugins: Vec<_> = prefs.plugins.iter().map(|p| json!({"id":p.id,"name":p.name,"enabled":p.enabled})).collect();
        let preferences = json!({
            "workspace_dark":prefs.workspace_dark,"startup":prefs.startup,"explorer":prefs.explorer,"auto_update":prefs.auto_update,
            "clipboard":prefs.clipboard,"snap_distance":prefs.snap_distance,"clipboard_history":prefs.clipboard_history,
            "usage":prefs.usage,"weather":prefs.weather,"widget_menu":prefs.widget_menu,"windows_recent":prefs.windows_recent,
            "hide_managed":prefs.hide_managed,"double_click_hide":prefs.double_click_hide,"native_menu":prefs.native_menu,
            "sync_folder":prefs.sync_folder,"index_folder":prefs.index_folder,"everything_exe":prefs.everything_exe,"desktops":prefs.desktops
        });
        json!({
            "panels":panels,"look":cfg.space.look,"defaults":Appearance::default(),"monitors":cfg.space.monitors,
            "locked":cfg.space.locked,"hidden":cfg.hidden,"rules":cfg.rules,"automatic":cfg.auto_rules,"pending":cfg.pending.len(),
            "layouts":summaries(&cfg.layouts),"timeline":summaries(&cfg.timeline),"active":cfg.active_layout,"desktopId":self.desktop_id,
            "undo":cfg.undo_history.last().map(|v| &v.description),"notice":self.notice,"unavailable":self.unavailable,
            "folder":config::data_dir(),"localFolder":config::local_dir(),"recovery":config::journal().try_exists().unwrap_or(true),
            "plugins":plugins,"scanned":self.scanned,"maskProblem":self.mask_problem,
            "restoring":self.preview.as_ref().is_some_and(|p| p.restoring.is_some()),
            "update":self.updater.status(),
            "prefs":preferences
        })
    }

    pub fn push_state(&mut self) -> AppResult {
        if self.page.is_empty() { return Ok(()); }
        let state = self.state();
        self.send(json!({"type":"state","state":state}))
    }

    pub fn push_counts(&mut self) -> AppResult {
        if !matches!(self.page.as_str(), "panels" | "rules" | "send") { return Ok(()); }
        let counts: Vec<_> = self.cfg.space.panels.iter().map(|p| json!({
            "id":p.id,"count":self.rows(&p.id).len(),"missing":self.rows(&p.id).iter().filter(|r| r.missing).count(),
            "error":self.ui.get(&p.id).and_then(|u| u.error.as_ref())
        })).collect();
        self.send(json!({"type":"counts","counts":counts}))
    }

    pub fn send(&mut self, v: Value) -> AppResult {
        if let Some(web) = &mut self.web { web.send(v)?; }
        Ok(())
    }

    pub fn send_plugins(&mut self) -> AppResult {
        let active: HashSet<_> = self.cfg.space.panels.iter().filter(|p| !self.cfg.hidden && !p.collapsed && p.visible())
            .filter_map(|p| p.widget.as_deref()?.strip_prefix("plugin:")).collect();
        let enabled: Vec<_> = self.cfg.preferences.plugins.iter().filter(|p| p.enabled && active.contains(p.id.as_str())).cloned().collect();
        self.widgets.plugins.retain(|id, _| enabled.iter().any(|p| &p.id == id));
        if enabled.is_empty() && self.web.is_none() { return Ok(()); }
        if self.web.is_none() {
            match Web::new(self.cfg.preferences.workspace_dark) {
                Ok(web) => self.web = Some(web),
                Err(e) => { self.inform(&format!("脚本组件未运行 · {e}")); return Ok(()); }
            }
        }
        self.send(json!({"type":"plugins","plugins":enabled}))
    }

    pub fn can_leave_editor(&self) -> bool {
        let Some(id) = self.editing.as_ref() else { return true };
        if self.page != "panels" || !self.web.as_ref().is_some_and(|w| w.visible) { return true; }
        let name = self.cfg.space.panel(id).map_or("此面板", |p| p.title.as_str());
        window::confirm(self.owner(), &format!("“{name}”还有未保存的修改。\n放弃这些修改并继续吗？选择“否”可返回编辑，按 Ctrl+S 保存。"))
    }

    pub fn open_page(&mut self, page: &str, id: &str, mut data: Value) -> AppResult {
        if !self.can_leave_editor() {
            if page == "preview" { self.preview = None; }
            return Ok(());
        }
        self.cancel_gesture();
        self.clear_hint();
        if self.look_preview.take().is_some() { self.paint_all()?; }
        if page != "preview" { self.preview = None; }
        if self.web.is_none() { self.web = Some(Web::new(self.cfg.preferences.workspace_dark)?); }
        let point = window::cursor();
        let screen = layout::nearest(&self.cfg.space.monitors, point.x, point.y);
        let compact = matches!(page, "search" | "send" | "rename" | "tag");
        self.web.as_mut().unwrap().show(screen, compact)?;
        self.editing = None;
        self.page = page.to_owned();
        self.index.cancel();
        if page == "search" {
            self.query = string(&data, "q").chars().take(256).collect();
            data = json!({"q":self.query});
            self.scope = id.into();
            self.indexed.clear();
            self.ticket += 1;
        }
        self.send_page(id, data)?;
        if page == "search" {
            self.search_results(None)?;
            self.search_index()?;
        }
        Ok(())
    }

    pub fn send_page(&mut self, id: &str, data: Value) -> AppResult {
        self.send(json!({"type":"page","page":self.page,"id":id,"state":self.state(),"data":data}))
    }

    pub fn hide_web(&mut self) -> AppResult {
        if !self.can_leave_editor() { return Ok(()); }
        self.editing = None;
        if let Some(web) = &mut self.web { web.hide(); }
        self.page.clear();
        self.preview = None;
        self.index.cancel();
        self.indexed.clear();
        self.query.clear();
        self.scope.clear();
        self.ticket += 1;
        if self.look_preview.take().is_some() { self.paint_all()?; }
        Ok(())
    }

    pub fn search_results(&mut self, warning: Option<&str>) -> AppResult {
        let results = search::search(&self.cfg, &self.folders, &self.desktop, &self.apps, &self.indexed, &self.history, &self.query, &self.scope);
        self.send(json!({"type":"results","hits":results,"q":self.query,"warning":warning}))
    }

    fn search_index(&mut self) -> AppResult {
        self.index.cancel();
        if let Some(folder) = &self.cfg.preferences.index_folder {
            if self.scope.is_empty() && !self.query.trim().is_empty() {
                if let Err(e) = self.index.request(self.ticket, folder, &self.query) {
                    self.search_results(Some(&format!("系统索引暂不可用 · {e}")))?;
                }
            }
        }
        Ok(())
    }

    pub fn set_filter(&mut self, id: &str, query: &str) -> AppResult {
        let ui = self.ui.get_mut(id).ok_or("面板已不存在")?;
        ui.filter = query.trim().chars().take(256).collect();
        ui.reindex(self.folders.get(id).map(Vec::as_slice).unwrap_or_default());
        ui.scroll = 0;
        ui.reset_selection();
        if self.cfg.space.panel(id).is_some_and(|p| p.collapsed) {
            self.change("展开筛选面板", false, |cfg| { cfg.space.panel_mut(id).unwrap().collapsed = false; Ok(()) })?;
        }
        self.paint(id)
    }

    pub fn command(&mut self, v: Value) -> AppResult {
        let cmd = string(&v, "cmd");
        let id = string(&v, "id");
        match cmd {
            "close" => self.hide_web()?,
            "checkUpdate" | "downloadUpdate" | "installUpdate" | "releases" | "openInstallDir" | "desktopShortcut" =>
                self.update_command(cmd)?,
            "exit" => self.exiting = self.can_leave_editor(),
            "editing" if self.page == "panels" && self.cfg.space.panel(id).is_some() => self.editing = Some(id.into()),
            "editing" => {}
            "page" => self.open_page(required(&v, "page")?, id, v["data"].clone())?,
            "search" => {
                if self.page != "search" { return Ok(()); }
                self.query = string(&v, "q").chars().take(256).collect();
                self.indexed.clear();
                self.ticket += 1;
                self.search_results(None)?;
                self.search_index()?;
            }
            "everything" => {
                if self.page != "search" || !self.scope.is_empty() || !self.web.as_ref().is_some_and(|w| w.visible) { return Ok(()); }
                let path = self.cfg.preferences.everything_exe.as_deref().ok_or("请先在「设置 → 搜索与同步」选择 Everything.exe")?;
                search::open_everything(path, required(&v, "q")?)?;
                self.hide_web()?;
            }
            "filter" => {
                let q = &self.ui.get(id).ok_or("找不到面板")?.filter;
                self.open_page("search", id, json!({"q":q}))?;
            }
            "setFilter" => { self.set_filter(id, string(&v, "q"))?; self.hide_web()?; }
            "widgetResult" => {
                if !self.cfg.preferences.plugins.iter().any(|p| p.id == id && p.enabled) { return Ok(()); }
                let result: String = string(&v, "text").chars().take(768).collect();
                if self.widgets.plugins.get(id) != Some(&result) {
                    self.widgets.plugins.insert(id.into(), result);
                    let kind = format!("plugin:{id}");
                    let ids: Vec<_> = self.cfg.space.panels.iter().filter(|p| p.widget.as_ref() == Some(&kind)).map(|p| p.id.clone()).collect();
                    for panel in ids { self.paint(&panel)?; }
                }
            }
            "chooseFolder" => {
                if let Some(dir) = shell::pick(self.owner(), "选择文件夹", true, false)?.first() {
                    self.send(json!({"type":"folder","field":v["field"],"path":dir}))?;
                }
            }
            "cityLookup" | "widgetPick" | "wallpaperAuto" | "clearUsage" | "clearClips" | "clearWeather" | "activityDetails" | "weatherDetails" =>
                self.widget_command(cmd, id, &v)?,
            "recover" => {
                self.recover()?;
                if !config::journal().try_exists()? { self.inform("未完成的文件操作已处理，正在刷新面板"); }
                self.scanned = false;
                self.scan(true, false);
                self.push_state()?;
            }
            "undo" => {
                let step = self.cfg.undo_history.last().ok_or("还没有可以撤销的操作")?;
                if !step.changes.is_empty() && !window::confirm(self.owner(), &format!("撤销“{}”将还原实际文件位置。\n是否继续？", step.description)) {
                    return Ok(());
                }
                self.start_undo()?;
            }
            "open" | "external" | "location" | "properties" | "directory" | "favorite" | "pin" | "tag" | "setTag" |
            "copy" | "copyPath" | "cut" | "paste" | "transfer" | "remove" | "delete" | "rename" | "setName" | "relink" | "cleanup" | "pick" |
            "organize" | "restoreOrganized" | "rulesPreview" | "pending" | "clearPending" | "apply" | "receive" => self.file_command(cmd, id, &v)?,
            _ => self.manage(cmd, id, &v)?,
        }
        Ok(())
    }

    pub fn cli(&mut self, args: Vec<String>) -> AppResult {
        let flags = args.first().map(String::as_str).unwrap_or("--settings");
        let value = args.get(1).map(String::as_str).unwrap_or("");
        let paths = |offset: usize| -> AppResult<Vec<String>> {
            let mut list = vec![];
            for path in args.iter().skip(offset) {
                if !valid_path(path) || !Path::new(path).try_exists()? { return Err(format!("需要存在的绝对路径\n{path}").into()); }
                list.push(path.clone());
            }
            if list.is_empty() { return Err("没有收到文件路径".into()); }
            Ok(list)
        };
        match flags {
            "--show" | "--hide" => self.command(json!({"cmd":"show","value":flags=="--show"})),
            "--settings" => self.open_page("panels", "", Value::Null),
            "--widgets" => self.open_page("widgets", "", Value::Null),
            "--search" => self.open_page("search", "", json!({"q":value})),
            "--layout" => {
                let item = self.cfg.layouts.iter().find(|l| l.name == value || l.id == value).ok_or("没有此布局")?.clone();
                self.use_layout(item, true)
            }
            "--send" => {
                let files = paths(1)?;
                if self.page != "send" { self.incoming.clear(); }
                for path in files { if !self.incoming.contains(&path) { self.incoming.push(path); } }
                self.open_page("send", "", json!({"paths":self.incoming}))
            }
            "--add" => {
                let id = self.cfg.space.panels.iter().find(|p| p.id == value || p.title == value).ok_or("没有此面板")?.id.clone();
                self.add_files(&id, paths(2)?, None, false, false)
            }
            "--set" => {
                let input = args.get(2).ok_or("需要配置值")?;
                let mut look = self.cfg.space.look.clone();
                match value {
                    "theme" if matches!(input.as_str(), "dark-glass" | "light-glass" | "minimal" | "aurora" | "clear" | "anime") =>
                        look.theme.clone_from(input),
                    "opacity" => look.opacity = input.parse()?,
                    "icon-size" => look.icon_size = input.parse()?,
                    "title-size" => look.title_size = input.parse()?,
                    "radius" => look.radius = input.parse()?,
                    "shadow" => look.shadow = input.parse()?,
                    "border" => look.border = input.parse()?,
                    "accent" => look.accent = u32::from_str_radix(input.trim_start_matches('#'), 16)?,
                    "font" => look.font.clone_from(input),
                    "lock" => {
                        let lock: bool = input.parse()?;
                        return self.change("调整布局锁", false, |cfg| { cfg.space.locked = lock; Ok(()) });
                    }
                    _ => return Err("不支持的配置项或主题，请查看 README".into()),
                }
                self.change("命令行调整外观", false, |cfg| { cfg.space.look = look; Ok(()) })
            }
            "--help" => self.open_page("help", "", json!({"time":now()})),
            _ => Err(format!("无法识别 {flags}，使用 --help 查看可用命令").into()),
        }
    }
}
