use crate::{
    app::App, commands::{required, string}, config, desktop, gadgets, layout,
    model::{self, new_id, valid_path, Appearance, LayoutSnapshot, Plugin, RuleConfig, Task},
    rules, shell, startup, widgets, window, AppResult,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use windows::Win32::UI::Shell::FOLDERID_OneDrive;

fn value<T: DeserializeOwned>(v: &Value, field: &str) -> AppResult<T> { Ok(serde_json::from_value(v[field].clone())?) }

fn panel_title(v: &Value) -> AppResult<String> {
    let label: String = required(v, "title")?.chars().take(64).collect();
    if label.chars().any(char::is_control) { return Err("面板名称不能包含换行符".into()); }
    Ok(label)
}

fn import_path(app: &App, title: &str) -> AppResult<Option<PathBuf>> {
    Ok(shell::pick(app.owner(), title, false, false)?.into_iter().next().map(PathBuf::from))
}

fn export<T: Serialize + ?Sized>(app: &mut App, file: &str, data: &T) -> AppResult {
    if let Some(path) = shell::save_as(app.owner(), file)? {
        if path.extension().is_none_or(|ext| !ext.eq_ignore_ascii_case("json")) { return Err("请选择 .json 文件".into()); }
        crate::file_ops::validate_export(&path)?;
        config::write(&path, data)?;
        app.inform(&format!("已导出到 {}", path.display()));
    }
    Ok(())
}

impl App {
    fn new_panel(&mut self, v: &Value) -> AppResult {
        let title = panel_title(v)?;
        let point = window::cursor();
        let space = &self.cfg.space;
        let screen = space.monitors.iter().find(|m| m.name == string(v, "monitor"))
            .unwrap_or_else(|| layout::nearest(&space.monitors, point.x, point.y));
        let mut panel = layout::place_new(screen);
        panel.title = title;
        match string(v, "mode") {
            "virtual" => {}
            "folder" | "onedrive" => {
                let folder = if v["mode"] == "onedrive" {
                    shell::known(&FOLDERID_OneDrive).filter(|s| s.is_dir()).ok_or("没有找到本机 OneDrive 目录，请手动选择云盘目录")?
                        .to_string_lossy().into_owned()
                } else { required(v, "folder")?.to_owned() };
                if !valid_path(&folder) || !Path::new(&folder).is_dir() { return Err("请选择存在的目录".into()); }
                if !window::confirm(self.owner(), &format!("在桌面显示这个文件夹？\n{folder}\n\n拖入文件时，将先预览移动或复制操作。")) {
                    return Ok(());
                }
                panel.real_folder = Some(folder);
                panel.view = model::ViewMode::Details;
            }
            kind if gadgets::BUILTIN.contains(&kind) => gadgets::init(&mut panel, kind, screen, string(v, "size")),
            kind if kind.strip_prefix("plugin:").is_some_and(|id| self.cfg.preferences.plugins.iter().any(|p| p.id == id)) => {
                panel.widget = Some(kind.into());
            }
            _ => return Err("请选择支持的面板类型".into()),
        }
        layout::place_free(space, &mut panel, screen);
        let id = panel.id.clone();
        self.change("创建面板", false, |cfg| {
            cfg.hidden = false;
            cfg.space.panels.push(panel);
            Ok(())
        })?;
        self.open_page("panels", &id, Value::Null)
    }

    fn edit_panel(&mut self, id: &str, v: &Value) -> AppResult {
        let title = panel_title(v)?;
        let monitor = self.cfg.space.monitors.iter().find(|m| m.name == string(v, "monitor")).cloned();
        let lock: bool = value(v, "locked")?;
        self.change("编辑面板", false, |cfg| {
            let old = cfg.space.panel(id).ok_or("面板已不存在")?;
            let locked = cfg.space.position_locked(old) || (old.group.is_some() && !old.active);
            let lock_changed = lock != old.locked;
            let screen = layout::monitor(&cfg.space.monitors, old).clone();
            let old_dpi = screen.dpi;
            let authorized = cfg.preferences.wallpaper_source.as_ref() == Some(&gadgets::gallery::permission(old));
            let p = cfg.space.panel_mut(id).ok_or("面板已不存在")?;
            p.title = title;
            p.color = value(v, "color")?;
            p.opacity_override = value(v, "opacity")?;
            p.icon_size = value(v, "icon")?;
            p.collapsed = value(v, "collapsed")?;
            if p.widget.is_none() {
                p.sort = value(v, "sort")?;
                p.view = value(v, "view")?;
                p.descending = value(v, "descending")?;
                p.thumbnails = value(v, "thumbnails")?;
            }
            if p.widget.is_some() && v["options"].is_object() {
                p.options = value(v, "options")?;
                p.options.normalize()?;
                if p.widget.as_deref() == Some("wallpaper") && authorized &&
                    cfg.preferences.wallpaper_source.as_ref() != Some(&gadgets::gallery::permission(p)) {
                    cfg.preferences.wallpaper_source = None;
                }
                if !locked && p.group.is_none() && matches!(string(v, "size"), "small" | "medium" | "large") {
                    gadgets::resize(p, &screen, string(v, "size"));
                }
            }
            if p.widget.as_deref() == Some("note") { p.note = string(v, "note").chars().take(8000).collect(); }
            if matches!(p.widget.as_deref(), Some("todo" | "calendar")) {
                let mut tasks: Vec<Task> = value(v, "tasks")?;
                tasks.retain(|t| !t.text.trim().is_empty());
                for t in &mut tasks { t.text = t.text.trim().chars().take(320).collect(); }
                if p.widget.as_deref() == Some("calendar") {
                    if tasks.iter().any(|t| t.due.is_none()) { return Err("日程需要日期和时间".into()); }
                    tasks.sort_by_key(|t| t.due);
                }
                p.tasks = tasks;
            }
            if v["geometry"].is_object() {
                if locked { return Err("位置已锁定或同组面板已切换，请重新打开面板设置".into()); }
                let m = monitor.ok_or("显示器已变化，请重新选择所在屏幕")?;
                let geo = &v["geometry"];
                let at = |key: &str| -> AppResult<i32> {
                    let n: i32 = value(geo, key)?;
                    if !(0..=200_000).contains(&n) { return Err("请填写有效的位置或尺寸".into()); }
                    Ok(layout::px(n, m.dpi))
                };
                if m.name != p.monitor {
                    p.x = m.x + layout::px(layout::dip(p.x - screen.x, old_dpi), m.dpi);
                    p.y = m.y + layout::px(layout::dip(p.y - screen.y, old_dpi), m.dpi);
                    p.width = layout::px(layout::dip(p.width, old_dpi), m.dpi);
                    p.height = layout::px(layout::dip(p.height, old_dpi), m.dpi);
                }
                if geo["width"].is_number() { p.width = at("width")?; }
                if geo["height"].is_number() { p.height = at("height")?; }
                if geo["x"].is_number() { p.x = m.x + at("x")?; }
                if geo["y"].is_number() { p.y = m.y + at("y")?; }
                layout::fit(p, &m);
            }
            if lock_changed { cfg.space.set_lock(id, lock); }
            Ok(())
        })?;
        self.editing = None;
        self.send(json!({"type":"panelSaved","id":id,"seq":v["editSeq"]}))?;
        self.inform("面板设置已保存");
        Ok(())
    }

    fn panel_action(&mut self, cmd: &str, id: &str, v: &Value) -> AppResult {
        let existing = self.cfg.space.panel(id).ok_or("这个面板不存在")?;
        let locked = self.cfg.space.position_locked(existing);
        if matches!(cmd, "anchor" | "sizePanel" | "group" | "ungroup") && locked { return Err("请先解锁面板或布局".into()); }
        let screen = layout::monitor(&self.cfg.space.monitors, existing).clone();
        if cmd == "deletePanel" {
            let name = &existing.title;
            let text = if existing.widget.is_some() {
                format!("移除组件「{name}」？\n组件内的内容和设置将一并移除。")
            } else {
                format!("删除分区「{name}」？\n原文件会保留。")
            };
            if !window::confirm(self.owner(), &text) { return Ok(()); }
        }
        let label = match cmd {
            "deletePanel" => "删除面板", "group" | "ungroup" => "组合面板", "task" => "更新待办",
            "activate" | "next" => "切换面板", "hidePanel" => "隐藏面板", "collapse" => "折叠或展开面板",
            "lock" => "锁定面板", "anchor" => "对齐面板", "sizePanel" => "调整面板大小", _ => "调整面板视图",
        };
        self.change(label, false, |cfg| {
            let space = &mut cfg.space;
            let p = space.panel_mut(id).unwrap();
            match cmd {
                "deletePanel" => {
                    if p.widget.as_deref() == Some("wallpaper") && cfg.preferences.wallpaper_source.as_ref() == Some(&gadgets::gallery::permission(p)) {
                        cfg.preferences.wallpaper_source = None;
                    }
                    space.panels.retain(|p| p.id != id);
                    for rule in &mut cfg.rules {
                        if rule.target_panel_id.as_deref() == Some(id) { rule.enabled = false; }
                    }
                }
                "group" => {
                    let other = required(v, "target")?;
                    if other == id || space.panel(other).is_none() { return Err("请选择另一个面板".into()); }
                    if space.panel(other).is_some_and(|p| space.position_locked(p)) { return Err("请先解锁目标面板".into()); }
                    layout::group(space, id, Some(other), v["stack"] == true);
                }
                "ungroup" => layout::group(space, id, None, false),
                "activate" => {
                    cfg.hidden = false;
                    if v["reveal"] == true { p.collapsed = false; }
                    space.activate(id);
                }
                "next" => {
                    let group = p.group.clone().ok_or("没有关联面板")?;
                    let ids: Vec<_> = space.panels.iter().filter(|a| !a.hidden && a.group.as_ref() == Some(&group)).map(|a| a.id.clone()).collect();
                    if let Some(i) = ids.iter().position(|v| v == id) { space.activate(&ids[(i + 1) % ids.len()]); }
                }
                "hidePanel" => p.hidden = true,
                "collapse" => p.collapsed = !p.collapsed,
                "lock" => {
                    if space.locked { return Err("请先解除全局布局锁定".into()); }
                    space.set_lock(id, !locked);
                }
                "anchor" => {
                    let slot: u8 = value(v, "slot")?;
                    if slot > 8 { return Err("对齐位置无效".into()); }
                    layout::anchor(p, &screen, slot);
                }
                "sizePanel" => {
                    let size = required(v, "size")?;
                    if !matches!(size, "small" | "medium" | "large") { return Err("请选择有效的面板尺寸".into()); }
                    p.collapsed = false;
                    gadgets::resize(p, &screen, size);
                }
                "sort" => p.sort = value(v, "value")?,
                "view" => p.view = value(v, "value")?,
                "desc" => p.descending = !p.descending,
                "thumbs" => p.thumbnails = !p.thumbnails,
                "task" => {
                    let i: usize = value(v, "index")?;
                    let task = p.tasks.get_mut(i).ok_or("找不到这项待办")?;
                    task.done = !task.done;
                }
                _ => return Err("不支持的面板命令".into()),
            }
            Ok(())
        })?;
        if cmd == "activate" && self.page == "search" { self.hide_web()?; }
        if cmd == "deletePanel" && self.page == "panels" { self.open_page("panels", "", Value::Null)?; }
        Ok(())
    }

    pub fn use_layout(&mut self, item: LayoutSnapshot, named: bool) -> AppResult {
        self.look_preview = None;
        self.change("切换工作区", true, |cfg| {
            cfg.active_layout = named.then_some(item.id);
            cfg.space = item.space;
            cfg.auto_rules = false;
            cfg.hidden = false;
            Ok(())
        })
    }

    fn save_layout(&mut self, name: &str) -> AppResult {
        let name: String = name.trim().chars().take(80).collect();
        if self.cfg.layouts.iter().any(|l| l.name == name) && !window::confirm(self.owner(), &format!("用当前工作区更新已保存的“{name}”？")) {
            return Ok(());
        }
        self.change("保存命名布局", false, |cfg| { cfg.save_named(&name); Ok(()) })?;
        if let Some(folder) = &self.cfg.preferences.sync_folder {
            let item = self.cfg.layouts.iter().find(|l| l.name == name).unwrap();
            if let Err(e) = config::publish(folder, item) {
                self.inform(&format!("本机已保存，写入同步目录失败 · {e}"));
                return Ok(());
            }
        }
        self.inform("布局已保存");
        Ok(())
    }

    fn import_layout(&mut self, path: &Path) -> AppResult {
        let mut item = config::layout(path)?;
        let refs: usize = item.space.panels.iter().map(|p| p.items.len()).sum();
        let portals = item.space.panels.iter().filter(|p| p.real_folder.is_some()).count();
        let text = format!("导入并切换到“{}”？\n{} 个面板，{refs} 个引用，{portals} 个真实目录。\n请仅导入可信布局。将读取面板路径，原文件保持原位。\n{}",
            item.name, item.space.panels.len(), path.display());
        if !window::confirm(self.owner(), &text) { return Ok(()); }
        let original = item.name.clone();
        let mut n = 2;
        while self.cfg.layouts.iter().any(|l| l.name == item.name) { item.name = format!("{original} ({n})"); n += 1; }
        self.change("导入布局", true, |cfg| {
            cfg.active_layout = Some(item.id.clone());
            cfg.space = item.space.clone();
            cfg.layouts.push(item);
            cfg.auto_rules = false;
            cfg.hidden = false;
            Ok(())
        })
    }

    fn layout_action(&mut self, cmd: &str, id: &str, v: &Value) -> AppResult {
        match cmd {
            "template" => {
                if self.cfg.space.locked { return Err("请先解除布局锁定".into()); }
                let name = required(v, "value")?;
                if !matches!(name, "work" | "project" | "focus" | "multi" | "write" | "studio") { return Err("未找到这个布局模板".into()); }
                if name == "studio" && !window::confirm(self.owner(),
                    "应用留白桌面？\n将重新排列面板，并补齐快捷启动、天气、待办、系统监控和音乐。联网天气仍需单独开启，可撤销本次布局。") {
                    return Ok(());
                }
                self.change("应用布局模板", false, |cfg| {
                    cfg.hidden = false;
                    layout::template(&mut cfg.space, name);
                    Ok(())
                })?;
            }
            "saveLayout" => self.save_layout(required(v, "name")?)?,
            "loadLayout" | "restore" => {
                let named = cmd == "loadLayout";
                let list = if named { &self.cfg.layouts } else { &self.cfg.timeline };
                let item = list.iter().find(|l| l.id == id).ok_or("找不到该版本")?.clone();
                self.use_layout(item, named)?;
            }
            "deleteLayout" => {
                if !window::confirm(self.owner(), "删除这个已保存的布局和对应的虚拟桌面绑定？当前工作区会保留。") { return Ok(()); }
                self.change("移除命名布局", false, |cfg| {
                    let i = cfg.layouts.iter().position(|l| l.id == id).ok_or("找不到该布局")?;
                    let mut old = cfg.layouts.remove(i);
                    old.id = new_id("version");
                    old.saved = model::now();
                    old.name = format!("删除前 · {}", old.name);
                    cfg.timeline.insert(0, old);
                    cfg.timeline.truncate(40);
                    cfg.preferences.desktops.retain(|_, v| v != id);
                    if cfg.active_layout.as_deref() == Some(id) { cfg.active_layout = None; }
                    Ok(())
                })?;
            }
            "bind" => {
                let guid = desktop::virtual_id().or_else(|| self.desktop_id.clone()).ok_or("无法识别当前 Windows 虚拟桌面")?;
                self.desktop_id = Some(guid.clone());
                self.change("", false, |cfg| {
                    if id.is_empty() { cfg.preferences.desktops.remove(&guid); }
                    else if cfg.layouts.iter().any(|l| l.id == id) { cfg.preferences.desktops.insert(guid, id.into()); }
                    else { return Err("未找到绑定布局".into()); }
                    Ok(())
                })?;
            }
            "exportLayout" => {
                let item = self.cfg.snapshot(string(v, "name").trim());
                let item = if item.name.is_empty() { self.cfg.snapshot("导出的工作区") } else { item };
                export(self, "桌面布局.json", &item)?;
            }
            "importLayout" => if let Some(path) = import_path(self, "导入布局 JSON")? { self.import_layout(&path)?; },
            "remote" => {
                let folder = self.cfg.preferences.sync_folder.as_deref().ok_or("请先选择共享目录")?;
                self.remote = config::remote(folder)?;
                let files: Vec<_> = self.remote.iter().enumerate().filter_map(|(i, path)| {
                    let item = config::layout(path).ok()?;
                    Some(json!({"index":i,"file":path.file_name()?.to_string_lossy(),"name":item.name,"saved":item.saved,"count":item.space.panels.len()}))
                }).collect();
                self.send(json!({"type":"remote","files":files}))?;
            }
            "pull" => {
                let index: usize = value(v, "index")?;
                let path = self.remote.get(index).ok_or("请刷新同步目录")?.clone();
                self.import_layout(&path)?;
            }
            _ => return Err("未知布局命令".into()),
        }
        Ok(())
    }

    fn preferences(&mut self, v: &Value) -> AppResult {
        let key = required(v, "key")?;
        let enabled = v["value"].as_bool().unwrap_or(false);
        let old = self.cfg.preferences.clone();
        let mut next = self.cfg.clone();
        let prefs = &mut next.preferences;
        match key {
            "workspace_dark" => prefs.workspace_dark = enabled,
            "auto_update" => prefs.auto_update = enabled,
            "startup" => { startup::startup(enabled)?; prefs.startup = enabled; }
            "explorer" => { startup::explorer(enabled)?; prefs.explorer = enabled; }
            "widget_menu" => { startup::widget_menu(enabled)?; prefs.widget_menu = enabled; }
            "weather" => {
                if enabled && !window::confirm(self.owner(),
                    "允许联网天气？\n查询城市时向 Open-Meteo 发送城市名，更新天气和空气质量时发送所选坐标。结果缓存在本机。") {
                    return self.push_state();
                }
                prefs.weather = enabled;
            }
            "usage" => {
                if enabled && !window::confirm(self.owner(),
                    "允许统计前台应用？\n仅在工作统计组件展开可见时，按程序文件名累加活跃时长。数据保存在本机，保留最近 31 个记录日。") {
                    return self.push_state();
                }
                prefs.usage = enabled;
            }
            "windows_recent" => {
                if enabled && !window::confirm(self.owner(),
                    "允许最近文件组件使用 Windows 最近访问记录？\n仅在显示方式选为 Windows 最近访问且组件可见时读取。列表不会写入布局。") {
                    return self.push_state();
                }
                prefs.windows_recent = enabled;
            }
            "clipboard_history" => {
                if enabled && !window::confirm(self.owner(),
                    "允许读取并暂存最多 30 条剪贴板文本？\n每条最多 8192 个 UTF-16 单元，可能包含隐私信息。仅在组件可见时读取，收藏和历史会在关闭权限或退出时清空。") {
                    return self.push_state();
                }
                if enabled { prefs.clipboard = true; }
                prefs.clipboard_history = enabled;
            }
            "double_click_hide" => { desktop::listen(self.host, enabled)?; prefs.double_click_hide = enabled; }
            "hide_managed" => prefs.hide_managed = enabled,
            "native_menu" => prefs.native_menu = enabled,
            "clipboard" => {
                if enabled && !window::confirm(self.owner(), "允许剪贴板面板显示当前文本的前 512 个 UTF-16 单元？\n只在组件可见时读取，不写入配置或同步目录。") {
                    return self.push_state();
                }
                prefs.clipboard = enabled;
                if !enabled { prefs.clipboard_history = false; }
            }
            "snap_distance" => prefs.snap_distance = value::<i32>(v, "value")?.clamp(0, 40),
            "everything_exe" => {
                prefs.everything_exe = if enabled {
                    let Some(path) = shell::pick(self.owner(), "选择已安装的 Everything.exe", false, false)?.into_iter().next() else {
                        return self.push_state();
                    };
                    crate::search::everything_path(&path)?;
                    if !window::confirm(self.owner(), &format!("使用这个程序搜索？\n{path}\n\n请确认它来自可信来源。只有在全局搜索主动选择 Everything 时，才会把当前关键词传给它。")) {
                        return self.push_state();
                    }
                    Some(path)
                } else { None };
            }
            "sync_folder" | "index_folder" => {
                let dir = if enabled {
                    let sync = key == "sync_folder";
                    let title = if sync { "选择由其他工具同步的目录" } else { "选择 Windows Search 的检索范围" };
                    let Some(folder) = shell::pick(self.owner(), title, true, false)?.into_iter().next() else { return self.push_state() };
                    if sync && !window::confirm(self.owner(),
                        "命名布局包含路径、标签、便签、日程、组件城市和启动参数。\n云盘客户端可能上传这些数据，不要在参数中存放密钥。是否开启？") {
                        return self.push_state();
                    }
                    Some(folder)
                } else { None };
                if key == "sync_folder" { prefs.sync_folder = dir; self.remote.clear(); }
                else { prefs.index_folder = dir; self.ticket += 1; self.indexed.clear(); self.index = crate::search::Index::new(); }
            }
            _ => return Err("无效的偏好设置".into()),
        }
        if let Err(err) = config::save(&next) {
            match key {
                "startup" => { let _ = startup::startup(old.startup); }
                "explorer" => { let _ = startup::explorer(old.explorer); }
                "widget_menu" => { let _ = startup::widget_menu(old.widget_menu); }
                "double_click_hide" => { let _ = desktop::listen(self.host, old.double_click_hide); }
                _ => {}
            }
            return Err(err.into());
        }
        self.cfg = next;
        if key == "workspace_dark" {
            if let Some(web) = &mut self.web { web.set_mode(enabled)?; }
            return Ok(());
        }
        self.sync(false)
    }

    fn plugin(&mut self, cmd: &str, id: &str, v: &Value) -> AppResult {
        match cmd {
            "pluginInstall" => {
                let Some(path) = import_path(self, "选择 JavaScript 小组件包 JSON")? else { return Ok(()) };
                let mut plugin: Plugin = config::read(&path)?;
                widgets::validate(&plugin)?;
                plugin.enabled = false;
                self.change("", false, |cfg| {
                    if cfg.preferences.plugins.iter().any(|p| p.id == plugin.id) { return Err("同名标识已经存在，请先移除旧包".into()); }
                    cfg.preferences.plugins.push(plugin);
                    Ok(())
                })?;
                self.inform("小组件已导入，尚未启用");
            }
            "pluginSource" => {
                let p = self.cfg.preferences.plugins.iter().find(|p| p.id == id).ok_or("插件不存在")?;
                self.send(json!({"type":"source","source":p.source,"name":p.name}))?;
            }
            "pluginEnable" | "pluginDelete" => {
                let enabled = v["value"] == true;
                if cmd == "pluginEnable" && enabled && !window::confirm(self.owner(),
                    "只启用来源可信的代码。脚本在独立 Web Worker 中运行，输出纯文本，未提供文件、剪贴板或系统命令接口。是否继续？") {
                    return self.push_state();
                }
                if cmd == "pluginDelete" && !window::confirm(self.owner(), "移除此小组件包？使用它的面板会保留。") { return Ok(()); }
                self.widgets.plugins.remove(id);
                self.change("", false, |cfg| {
                    if cmd == "pluginDelete" { cfg.preferences.plugins.retain(|p| p.id != id); }
                    else {
                        let plugin = cfg.preferences.plugins.iter_mut().find(|p| p.id == id).ok_or("插件不存在")?;
                        widgets::validate(plugin)?;
                        plugin.enabled = enabled;
                    }
                    Ok(())
                })?;
            }
            _ => return Err("未知小组件命令".into()),
        }
        Ok(())
    }

    fn rule_action(&mut self, cmd: &str, id: &str, v: &Value) -> AppResult {
        let mut list = self.cfg.rules.clone();
        match cmd {
            "saveRule" => {
                let mut rule: RuleConfig = value(v, "rule")?;
                if rule.id.is_empty() { rule.id = new_id("rule"); list.push(rule); }
                else {
                    let index = list.iter().position(|item| item.id == rule.id).ok_or("没有找到原规则")?;
                    list[index] = rule;
                }
            }
            "deleteRule" => {
                if !window::confirm(self.owner(), "删除这条规则？已经整理的文件会保留。") { return Ok(()); }
                list.retain(|r| r.id != id);
            }
            "ruleToggle" => {
                let rule = list.iter_mut().find(|r| r.id == id).ok_or("规则已不存在")?;
                rule.enabled = !rule.enabled;
            }
            "ruleMove" => {
                let old = list.iter().position(|r| r.id == id).ok_or("规则已不存在")?;
                let new = if v["up"] == true { old.saturating_sub(1) } else { (old + 1).min(list.len() - 1) };
                list.swap(old, new);
            }
            "pauseRules" => return self.change("", false, |cfg| { cfg.auto_rules = false; Ok(()) }),
            "exportRules" => return export(self, "整理规则.json", &list),
            "importRules" => {
                let Some(path) = import_path(self, "导入规则 JSON")? else { return Ok(()) };
                let mut incoming: Vec<RuleConfig> = config::read(&path)?;
                if !window::confirm(self.owner(), &format!("追加 {} 条规则？\n导入的规则默认停用，确认目标后再逐条开启。", incoming.len())) {
                    return Ok(());
                }
                for rule in &mut incoming { rule.enabled = false; rule.id = new_id("rule"); }
                list.extend(incoming);
            }
            _ => return Err("未知规则命令".into()),
        }
        rules::validate(&list, &self.cfg)?;
        self.change("编辑整理规则", false, |cfg| { cfg.rules = list; cfg.auto_rules = false; Ok(()) })?;
        self.open_page("rules", "", Value::Null)?;
        self.inform("已保存规则，预览后可以重新开启自动整理");
        Ok(())
    }

    pub fn manage(&mut self, cmd: &str, id: &str, v: &Value) -> AppResult {
        match cmd {
            "newPanel" => self.new_panel(v)?,
            "editPanel" => self.edit_panel(id, v)?,
            "activate" | "next" | "deletePanel" | "group" | "ungroup" | "hidePanel" | "collapse" | "lock" | "task" |
            "sort" | "view" | "desc" | "thumbs" | "sizePanel" | "anchor" => self.panel_action(cmd, id, v)?,
            "toggle" | "show" => {
                let hidden = if cmd == "toggle" { !self.cfg.hidden } else { !value::<bool>(v, "value")? };
                // 显隐不更改文件或布局，不应令用户已勾选的收纳预览失效。
                if hidden != self.cfg.hidden {
                    self.cancel_gesture();
                    let mut next = self.cfg.clone();
                    next.hidden = hidden;
                    config::save(&next)?;
                    self.cfg = next;
                }
                self.sync(false)?;
            }
            "lockAll" => self.change("锁定布局", false, |cfg| { cfg.space.locked = !cfg.space.locked; Ok(()) })?,
            "template" | "saveLayout" | "loadLayout" | "restore" | "deleteLayout" | "bind" |
            "exportLayout" | "importLayout" | "remote" | "pull" => self.layout_action(cmd, id, v)?,
            "previewTheme" | "saveTheme" => {
                let mut look: Appearance = value(v, "look")?;
                look.normalize();
                if cmd == "previewTheme" && self.page == "theme" {
                    if look.samples_wallpaper() && !self.look_preview.as_ref().unwrap_or(&self.cfg.space.look).samples_wallpaper() {
                        self.refresh_wallpaper();
                    }
                    self.look_preview = Some(look);
                    self.paint_all()?;
                } else if cmd == "saveTheme" {
                    self.look_preview = None;
                    self.change("调整主题", false, |cfg| { cfg.space.look = look; Ok(()) })?;
                    self.inform("外观已应用");
                }
            }
            "exportTheme" => {
                let look = self.look_preview.clone().unwrap_or_else(|| self.cfg.space.look.clone());
                export(self, "桌面主题.json", &look)?;
            }
            "importTheme" => if let Some(path) = import_path(self, "导入主题包 JSON")? {
                let mut look: Appearance = config::read(&path)?;
                look.normalize();
                self.look_preview = Some(look.clone());
                if look.samples_wallpaper() { self.refresh_wallpaper(); }
                self.paint_all()?;
                self.send(json!({"type":"theme","look":look}))?;
            },
            "pref" => self.preferences(v)?,
            "pluginInstall" | "pluginSource" | "pluginEnable" | "pluginDelete" => self.plugin(cmd, id, v)?,
            "saveRule" | "deleteRule" | "ruleToggle" | "ruleMove" | "pauseRules" | "exportRules" | "importRules" =>
                self.rule_action(cmd, id, v)?,
            "openConfig" | "openLocal" => {
                let dir = if cmd == "openConfig" { config::data_dir() } else { config::local_dir() };
                std::fs::create_dir_all(&dir)?;
                shell::open(self.owner(), &dir.to_string_lossy())?;
            }
            _ => return Err(format!("未知命令 {cmd}").into()),
        }
        Ok(())
    }
}
