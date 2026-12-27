use super::{agenda, controls::{self, Control}, gallery, launcher, media::Transport, weather, Shortcut};
use crate::{
    app::App, commands::string, layout, model::{key, PanelConfig}, shell,
    transfer, tray, view::Hit, window, AppResult,
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

impl App {
    pub fn refresh_widget_files(&mut self) -> Vec<String> {
        let ids = self.widgets.refresh_files(&self.cfg, &self.desktop, &self.folders, &self.history);
        for id in &ids {
            if let (Some(p), Some(state)) = (self.cfg.space.panel(id), self.ui.get_mut(id)) { state.widget_rows = self.widgets.rows(p); }
        }
        ids
    }

    pub fn widget_tick(&mut self, slow: bool, paint: bool) -> AppResult {
        let look = self.look_preview.as_ref().unwrap_or(&self.cfg.space.look);
        let delta = self.widgets.update(&self.cfg, look, &mut self.ui, slow);
        if paint { self.animation_timer(delta.animating); }
        if !delta.notices.is_empty() {
            let mut message = delta.notices.iter().take(3).map(String::as_str).collect::<Vec<_>>().join("\n");
            if delta.notices.len() > 3 { message.push_str(&format!("\n另有 {} 条提醒", delta.notices.len() - 3)); }
            tray::notify(self.host, &message);
            if self.web.as_ref().is_some_and(|v| v.visible) { self.inform(&message); }
        }
        if let Some((id, query, result)) = self.widgets.weather.cities() {
            if self.page == "panels" {
                match result {
                    Ok(cities) => self.send(json!({"type":"cities","id":id,"query":query,"cities":cities}))?,
                    Err(error) => self.send(json!({"type":"cities","id":id,"query":query,"error":error}))?,
                }
            }
        }
        if paint {
            for id in delta.paint { self.paint(&id)?; }
        }
        Ok(())
    }

    fn launch_items(&mut self, panel: &PanelConfig, index: usize) -> AppResult {
        let tile = self.widgets.tiles.get(&panel.id).and_then(|v| v.get(index)).ok_or("启动项已改变")?;
        let items = tile.indices.iter().map(|&idx| panel.options.shortcuts.get(idx).ok_or("找不到启动项"))
            .collect::<Result<Vec<_>, _>>()?;
        let trust = serde_json::to_string(&items)?;
        if !self.widgets.trusted.contains(&trust) {
            let list = items.iter().map(|s| {
                let args = if s.args.is_empty() { String::new() } else { format!("  参数 {:?}", s.args) };
                format!("{}    {}{args}", s.label, s.target)
            }).collect::<Vec<_>>().join("\n");
            if items.len() > 20 || list.chars().count() > 3000 { return Err("一次启动最多 20 项，目标和参数合计不能超过 3000 字".into()); }
            if !window::confirm(self.owner(), &format!("允许启动以下项目？\n本次运行期间，相同目标和参数无需再次确认。\n\n{list}")) {
                return Ok(());
            }
            self.widgets.trusted.insert(trust);
        }
        let mut errors = vec![];
        for item in items {
            match launcher::launch(self.owner(), item) {
                Ok(()) if panel.options.frequent => {
                    let name = launcher::counter(panel, item);
                    let count = self.widgets.agenda.history.launches.entry(name).or_default();
                    *count = count.saturating_add(1);
                }
                Ok(()) => {}
                Err(e) => errors.push(format!("{} · {e}", item.label)),
            }
        }
        if panel.options.frequent { self.widgets.agenda.save()?; }
        self.widgets.tiles.insert(panel.id.clone(), launcher::tiles(panel, &self.widgets.agenda.history.launches));
        self.paint(&panel.id)?;
        if !errors.is_empty() { return Err(errors.join("\n").into()); }
        Ok(())
    }

    pub fn drop_launchers(&mut self, id: &str, paths: Vec<String>) -> AppResult {
        self.change("添加启动项", false, |cfg| {
            let p = cfg.space.panel_mut(id).ok_or("启动器已不存在")?;
            if p.widget.as_deref() != Some("launcher") { return Err("请选择快捷启动组件".into()); }
            let mut known: HashSet<_> = p.options.shortcuts.iter().map(|s| key(&s.target)).collect();
            for path in paths {
                if !known.insert(key(&path)) { continue; }
                let label = Path::new(&path).file_stem().unwrap_or_default().to_string_lossy().chars().take(64).collect();
                let item = Shortcut { label, target: path, ..Default::default() };
                item.validate()?;
                p.options.shortcuts.push(item);
            }
            Ok(())
        })
    }

    fn widget_text(&mut self, title: &str, text: &str) -> AppResult {
        if !self.web.as_ref().is_some_and(|w| w.visible) { self.open_page("widgets", "", Value::Null)?; }
        self.send(json!({"type":"source","name":title,"source":text}))
    }

    fn weather_details(&mut self, p: &PanelConfig) -> AppResult {
        if !self.cfg.preferences.weather { return self.open_page("settings", "privacy", Value::Null); }
        let Some(city) = &p.options.city else { return self.open_page("panels", &p.id, Value::Null) };
        if self.cfg.hidden || !p.visible() || p.collapsed {
            self.inform("请先显示并展开天气组件，再查看预报。");
            return Ok(());
        }
        let slot = self.widgets.weather.get(city);
        let Some(data) = slot.and_then(|s| s.data.as_ref()) else {
            let message = slot.map(|s| s.error.as_str()).filter(|s| !s.is_empty()).unwrap_or("正在更新天气").to_owned();
            self.inform(&message);
            return Ok(());
        };
        let mut info = format!("{}    {} °C    湿度 {}%    风速 {} km/h\n美国 AQI  {}    本机更新时间 {}\n",
            weather::condition(data.code), data.degrees, data.humidity, data.wind,
            data.air.map_or_else(|| "暂无".into(), |v| v.to_string()), crate::widgets::modified(data.updated));
        if let Some(s) = slot.filter(|s| !s.error.is_empty()) { info.push_str(&format!("上次更新失败，以下为缓存\n{}\n", s.error)); }
        else if crate::model::now().saturating_sub(data.updated) > 3700 { info.push_str("以下为较早的缓存，正在等待更新。\n"); }
        for day in &data.days {
            info.push_str(&format!("\n{}   {}    {}   {}° ~ {}°", day.date, day.weekday(), weather::condition(day.code), day.low, day.high));
        }
        info.push_str("\n\n天气数据来自 Open-Meteo · 空气质量来自 CAMS / Open-Meteo\n城市来自 GeoNames");
        self.widget_text(&city.name, &info)
    }

    fn activity_details(&mut self) -> AppResult {
        let mut text = String::new();
        for (date, day) in self.widgets.agenda.history.days.iter().rev() {
            text.push_str(&format!("{date}    专注 {} 轮 · {}\n", day.sessions, agenda::duration(day.focus)));
            if self.cfg.preferences.usage {
                let mut apps: Vec<_> = day.apps.iter().collect();
                apps.sort_by_key(|(_, v)| std::cmp::Reverse(**v));
                for (name, t) in apps { text.push_str(&format!("  {name}    {}\n", agenda::duration(*t))); }
            }
            text.push('\n');
        }
        if text.is_empty() { text.push_str("暂无记录。可在「设置 → 组件权限与隐私」开启使用时长统计。"); }
        self.widget_text("近 31 个记录日", &text)
    }

    pub fn widget_press(&mut self, id: &str, action: Control, x: i32) -> AppResult {
        use Control::*;
        let panel = self.cfg.space.panel(id).ok_or("组件已关闭")?.clone();
        let o = &panel.options;
        match action {
            Edit => return self.open_page("panels", id, Value::Null),
            Pin => return self.change("调整便签置顶", false, |cfg| {
                cfg.space.panel_mut(id).unwrap().options.pinned = !o.pinned;
                Ok(())
            }),
            Media(cmd) => self.widgets.player.send(cmd)?,
            Seek => {
                if !self.widgets.player.song.seekable { self.inform("播放器未提供进度定位"); return Ok(()); }
                let parts = controls::parts(&self.frame(id), &panel, &self.widgets);
                let (_, r) = parts.into_iter().find(|(button, _)| *button == Seek).ok_or("找不到进度条")?;
                let value = ((x - r.x) * 1000 / r.w.max(1)).clamp(0, 1000) as u16;
                self.widgets.player.send(Transport::Seek(value))?;
            }
            MusicMode => return self.change("切换播放器视图", false, |cfg| {
                let m = layout::monitor(&cfg.space.monitors, &panel).clone();
                let locked = cfg.space.locked;
                let p = cfg.space.panel_mut(id).unwrap();
                p.options.style = match o.style.as_str() { "standard" => "immersive", "immersive" => "mini", _ => "standard" }.into();
                if p.group.is_none() && !p.locked && !locked { super::resize(p, &m, "medium"); }
                Ok(())
            }),
            Focus | Reset | Skip => {
                let timer = self.widgets.agenda.history.timers.entry(id.into()).or_default();
                match action { Focus => timer.toggle(o), Skip => timer.skip(), _ => *timer = agenda::Timer::default() }
                self.widgets.agenda.save()?;
            }
            Month(direction) => if let Some(month) = self.widgets.agenda.months.get_mut(id) { *month = month.shift(direction); },
            Day(index) => {
                let date = self.widgets.agenda.months.get(id).and_then(|m| m.days.get(index)).ok_or("日期已更新")?.date;
                return self.open_page("panels", id, json!({"date":date.to_string()}));
            }
            Weather => return self.weather_details(&panel),
            Refresh => {
                if !self.cfg.preferences.weather { return self.open_page("settings", "privacy", Value::Null); }
                if let Some(city) = &o.city { self.widgets.weather.refresh(city); self.inform("正在更新天气"); }
            }
            Details => return self.activity_details(),
            Launch(idx) => return self.launch_items(&panel, idx),
            Locate(idx) | Recent(idx) => {
                let row = self.widgets.recent.get(id).and_then(|v| v.get(idx)).ok_or("最近项目已更新")?;
                let command = if matches!(action, Locate(_)) { "location" } else { "open" };
                return self.command(json!({"cmd":command, "path":row.path, "single":true}));
            }
            Copy(n) => {
                let line = self.widgets.clipboard.lines.get(n).ok_or("剪贴板历史已更新")?;
                transfer::copy_text(self.host, &line.text)?;
                self.clipboard = None;
                self.inform("已复制所选文本");
            }
            Star(n) => self.widgets.clipboard.favorite(n),
            Clear => self.widgets.clipboard.clear(),
            Slide(_) | Pause => {
                if let Some(album) = self.widgets.albums.get_mut(id) {
                    if let Slide(step) = action { album.advance(step, false); } else { album.pause(); }
                }
            }
            Apply => {
                let path = self.widgets.albums.get(id).and_then(|v| v.current()).ok_or("请等待壁纸预览完成")?;
                if window::confirm(self.owner(), &format!("将所有屏幕的系统壁纸设置为以下图片？\n{path}")) {
                    gallery::set_wallpaper(path, &o.source)?;
                    self.refresh_wallpaper();
                }
            }
        }
        if matches!(action, Star(_) | Clear) {
            let ids: Vec<_> = self.cfg.space.panels.iter().filter(|p| p.widget.as_deref() == Some("clipboard"))
                .map(|p| p.id.clone()).collect();
            for clip in ids {
                if let Some(ui) = self.ui.get_mut(&clip) {
                    ui.hover = Hit::Empty;
                    ui.scroll = 0;
                    ui.widget_rows = self.widgets.clipboard.lines.len();
                }
                self.paint(&clip)?;
            }
            return Ok(());
        }
        if let Some(ui) = self.ui.get_mut(id) {
            ui.hover = Hit::Empty;
            ui.widget_rows = self.widgets.rows(&panel);
        }
        self.paint(id)
    }

    pub fn widget_command(&mut self, cmd: &str, id: &str, v: &Value) -> AppResult {
        match cmd {
            "cityLookup" => {
                let query = string(v, "query").trim();
                let result = if self.cfg.preferences.weather { self.widgets.weather.lookup(id, query) }
                    else { Err("请先在「设置 → 组件权限与隐私」开启联网天气".into()) };
                if let Err(e) = result { self.send(json!({"type":"cities","id":id,"query":query,"error":e.to_string()}))?; }
            }
            "widgetPick" => {
                let folder = v["folder"] == true;
                let items = shell::pick(self.owner(), if folder { "选择本机目录" } else { "选择本机文件" }, folder, v["multi"] == true)?;
                if items.iter().any(|path| !super::local(path)) { return Err("请使用本机盘符下的目录或文件".into()); }
                if !items.is_empty() {
                    self.send(json!({"type":"widgetPick","field":string(v,"field"),"id":id,"paths":items}))?;
                }
            }
            "wallpaperAuto" => {
                let panel = self.cfg.space.panel(id).filter(|p| p.widget.as_deref() == Some("wallpaper")).ok_or("找不到壁纸组件")?;
                let enable = v["value"] == true;
                let permit = if enable {
                    let o = &panel.options;
                    if o.interval < 60 || o.source.is_empty() || !Path::new(&o.source).is_dir() {
                        return Err("请先保存本机壁纸目录，并设置至少 60 秒的轮换间隔".into());
                    }
                    if !window::confirm(self.owner(), &format!("当前组件显示时，每 {} 秒修改一次所有屏幕的系统壁纸？\n{}\n仅此组件会自动换壁纸。", o.interval, o.source)) {
                        return Ok(());
                    }
                    Some(gallery::permission(panel))
                } else { None };
                self.change("", false, |cfg| { cfg.preferences.wallpaper_source = permit; Ok(()) })?;
                if let Some(album) = self.widgets.albums.get_mut(id) { if album.paused && enable { album.pause(); } }
            }
            "clearWeather" => {
                if window::confirm(self.owner(), "关闭联网天气并清空本机天气和空气质量缓存？\n已保存的组件城市和坐标会保留。") {
                    if self.cfg.preferences.weather {
                        self.change("", false, |cfg| { cfg.preferences.weather = false; Ok(()) })?;
                    }
                    let removed = weather::clear_cache()?;
                    self.inform(&format!("联网天气已关闭，已清空 {removed} 份天气缓存"));
                }
            }
            "clearUsage" => {
                if window::confirm(self.owner(), "清空本机应用使用时长？已完成的专注记录会保留。") {
                    self.widgets.agenda.reset_usage()?;
                    self.paint_all()?;
                    self.inform("本机应用使用时长已清空");
                }
            }
            "clearClips" => {
                self.widgets.clipboard.clear();
                self.widget_tick(true, true)?;
                self.paint_all()?;
                self.inform("组件内的文本和收藏已清空，系统剪贴板保持不变");
            }
            "activityDetails" => self.activity_details()?,
            "weatherDetails" => {
                let p = self.cfg.space.panel(id).ok_or("找不到天气组件")?.clone();
                self.weather_details(&p)?;
            }
            _ => return Err("未识别的组件命令".into()),
        }
        Ok(())
    }
}
