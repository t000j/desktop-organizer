use crate::{
    app::{App, Clipboard}, commands::{required, string, Preview}, config,
    file_ops::{self, Action, Decision, PlanMode, Proposal, Row}, model::{key, new_id, valid_path},
    rules, shell, transfer, window, AppResult,
};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, path::Path};
use windows::Win32::System::{Com::IDataObject, DataExchange::GetClipboardSequenceNumber, Ole::OleSetClipboard};

fn stamp(path: &str) -> AppResult<Option<String>> {
    match file_ops::fingerprint(Path::new(path)) {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法读取文件状态\n{path}\n{e}").into()),
    }
}

fn child(folder: &str, path: &str) -> bool {
    Path::new(path).parent().is_some_and(|parent| key(&parent.to_string_lossy()) == key(folder))
}

impl App {
    fn plan(&mut self, label: &str, kind: &str, plans: Vec<Proposal>, cut: Option<u32>) -> AppResult {
        let data = self.preview_data(label, kind, plans, cut)?;
        self.open_page("preview", "", data)
    }

    // 只刷新空的收纳页，不覆盖用户勾选的文件，也不把窗口从后台激活。
    pub fn refresh_organize(&mut self, changed: bool) -> AppResult {
        if self.page != "preview" || !self.preview.as_ref().is_some_and(|p| {
            p.kind == "organize" && p.plans.is_empty() && (changed || p.revision != self.revision)
        }) { return Ok(()); }
        if !self.cfg.space.panels.iter().any(|p| p.virtual_files()) { return Ok(()); }
        let plans = rules::organize(&self.cfg, &self.desktop)?;
        if plans.is_empty() && self.preview.as_ref().is_some_and(|p| p.restoring.is_some() && p.revision == self.revision) {
            return Ok(());
        }
        let data = self.preview_data("快速收纳桌面", "organize", plans, None)?;
        self.send_page("", data)
    }

    fn preview_data(&mut self, label: &str, kind: &str, mut plans: Vec<Proposal>, cut: Option<u32>) -> AppResult<Value> {
        file_ops::detect_conflicts(&mut plans);
        let token = new_id("preview");
        let mut signatures = HashMap::new();
        let mut parents = HashMap::new();
        for row in plans.iter_mut().filter(|p| p.disk()) {
            for path in [&row.source, &row.target] {
                if !signatures.contains_key(path) { signatures.insert(path.clone(), stamp(path)?); }
            }
            if row.action != Action::Delete {
                let target = Path::new(&row.target);
                let parent = target.parent().ok_or("目标路径缺少父目录")?.to_owned();
                row.expected_parent = parents.entry(parent).or_insert_with(|| file_ops::parent_identity(target).ok()).clone();
            }
        }
        let mut data = json!({"token":token,"label":label,"kind":kind,"plans":plans});
        if kind == "organize" && self.scanned && plans.is_empty() {
            let (count, hidden) = rules::organized(&self.cfg, &self.desktop);
            data["organizedCount"] = json!(count);
            data["hiddenOrganizedPanels"] = json!(hidden.len());
        }
        self.preview = Some(Preview { token, label: label.into(), kind: kind.into(), plans, cut, signatures, revision: self.revision, restoring: None });
        Ok(data)
    }

    fn commit_plan(&mut self, v: &Value) -> AppResult {
        let preview = self.preview.as_ref().filter(|p| p.token == string(v, "token")).ok_or("预览已失效，请重新打开")?;
        if preview.revision != self.revision { return Err("布局或文件引用已经变化，请重新预览".into()); }
        let decisions: Vec<Decision> = serde_json::from_value(v["choices"].clone())?;
        let mut plans = file_ops::decide(&preview.plans, &decisions, &self.cfg)?;
        let auto = preview.kind == "rules" && v["auto"] == true;
        if auto { rules::validate(&self.cfg.rules, &self.cfg)?; }
        if plans.is_empty() && !auto { return Err("请至少选择一项操作".into()); }
        let dangerous = plans.iter().filter(|p| p.action == Action::Delete || p.conflict).count();
        if dangerous > 0 && !window::confirm(self.owner(),
            &format!("其中 {dangerous} 项将删除实际文件或替换同名项目。\n原件会移入恢复区，可在「桌面布局 → 操作与恢复」中还原。\n确定继续吗？")) {
            return Ok(());
        }
        for row in plans.iter_mut().filter(|p| p.disk()) {
            let before = preview.signatures.get(&row.source).ok_or("未预览的文件操作")?;
            if before.is_none() || &stamp(&row.source)? != before { return Err(format!("文件状态已变化，请重新预览\n{}", row.source).into()); }
            if row.action != Action::Delete && row.expected_parent.is_none() {
                return Err(format!("预览时无法访问目标目录，请检查后重新预览\n{}", row.target).into());
            }
            let target = stamp(&row.target)?;
            if preview.signatures.get(&row.target).is_some_and(|s| *s != target) || (target.is_some() && !row.conflict) {
                return Err(format!("目标状态已变化，请重新预览\n{}", row.target).into());
            }
            row.expected_source = before.clone();
            row.expected_target = target;
        }
        let cut = preview.cut;
        let mode = match preview.kind.as_str() {
            "organize" => PlanMode::Organize { hide_icons: v["hideManaged"] == true },
            "rules" => PlanMode::Rules(auto),
            "pending" => PlanMode::Pending,
            _ => PlanMode::Files,
        };
        self.start_plan(plans, preview.label.clone(), mode, cut)
    }

    pub fn finish_cut(&mut self, sequence: Option<u32>) {
        if let Some(seq) = sequence {
            if self.clipboard.as_ref().is_some_and(|c| c.cut && c.sequence == seq) && unsafe { GetClipboardSequenceNumber() } == seq {
                unsafe { let _ = OleSetClipboard(None::<&IDataObject>); }
                self.clipboard = None;
            }
        }
    }

    pub fn add_files(&mut self, id: &str, paths: Vec<String>, from: Option<String>, copy: bool, pasted: bool) -> AppResult {
        let p = self.cfg.space.panel(id).filter(|p| p.widget.is_none()).ok_or("请选择文件面板")?;
        let current = self.ui.get(id).and_then(|u| u.folder.as_deref());
        let mut seen = HashSet::new();
        let mut plans = vec![];
        for path in paths {
            if !valid_path(&path) || !Path::new(&path).try_exists()? { return Err(format!("文件已不可用\n{path}").into()); }
            if !seen.insert(key(&path)) { continue; }
            let mut row = Proposal::to_panel(&path, p, current, copy);
            if row.disk() && key(&row.source) == key(&row.target) && !copy { continue; }
            if !copy || p.virtual_files() {
                if let Some(src) = from.as_ref().filter(|s| s.as_str() != id && self.cfg.space.panel(s).is_some_and(|p| p.virtual_files())) {
                    row.from = src.clone();
                    row.keep_reference = copy;
                }
            }
            plans.push(row);
        }
        if plans.is_empty() { return Ok(()); }
        let sequence = if pasted && !copy { self.clipboard.as_ref().filter(|c| c.cut).map(|c| c.sequence) } else { None };
        if p.real_folder.is_some() {
            return self.plan(if copy { "复制到真实目录" } else { "移动到真实目录" }, "files", plans, sequence);
        }
        file_ops::apply(&mut self.cfg, &plans, "添加或转移引用", PlanMode::Files)?;
        self.finish_cut(sequence);
        self.revision += 1;
        self.sync(false)
    }

    pub fn to_desktop(&mut self, id: &str, paths: Vec<String>, copy: bool) -> AppResult {
        let desktop = shell::desktops();
        let dest = shell::known(&windows::Win32::UI::Shell::FOLDERID_Desktop).ok_or("找不到当前用户的桌面目录")?;
        let detach = self.cfg.space.panel(id).is_some_and(|p| p.virtual_files()) && !copy;
        let mut plans = Vec::new();
        for path in paths {
            if desktop.iter().any(|d| child(&d.to_string_lossy(), &path)) {
                if detach {
                    let mut row = Proposal::new(&path, Action::Detach, "桌面 · 只移除面板引用");
                    row.from = id.into();
                    plans.push(row);
                }
            } else {
                let target = dest.join(file_ops::name(&path));
                plans.push(Proposal::new(&path, Action::Copy, &target.to_string_lossy()));
            }
        }
        if plans.is_empty() { return Ok(()); }
        if plans.iter().any(Proposal::disk) { return self.plan("复制到桌面", "files", plans, None); }
        file_ops::apply(&mut self.cfg, &plans, "移回桌面", PlanMode::Files)?;
        self.revision += 1;
        self.sync(false)
    }

    fn selected_or_path(&self, id: &str, v: &Value) -> AppResult<Vec<String>> {
        let path = string(v, "path");
        let mut paths = self.selected(id);
        if !path.is_empty() && (!paths.iter().any(|p| p == path) || v["single"] == true) { paths = vec![path.into()]; }
        if paths.is_empty() || paths.iter().any(|p| !valid_path(p)) { return Err("请先选择一个文件或文件夹".into()); }
        Ok(paths)
    }

    fn browse(&mut self, id: &str, dir: Option<String>) -> AppResult {
        let root = self.cfg.space.panel(id).and_then(|p| p.real_folder.as_deref()).ok_or("面板没有绑定目录")?;
        if let Some(path) = &dir {
            if !valid_path(path) || !Path::new(path).starts_with(root) { return Err("不能越过面板的根目录".into()); }
        }
        self.ui.get_mut(id).ok_or("面板已关闭")?.navigate(dir);
        self.folders.remove(id);
        self.sync(false)
    }

    pub fn up(&mut self, id: &str) -> AppResult {
        let root = self.cfg.space.panel(id).and_then(|p| p.real_folder.as_deref()).ok_or("找不到目录")?;
        let folder = self.ui.get(id).and_then(|u| u.folder.as_deref());
        if let Some(dir) = folder {
            let parent = Path::new(dir).parent().and_then(Path::to_str).filter(|p| key(p) != key(root)).map(str::to_owned);
            self.browse(id, parent)
        } else { shell::open(self.owner(), root) }
    }

    fn favorite(&mut self, path: &str) -> AppResult {
        let k = key(path);
        let mut next = self.cfg.clone();
        if next.favorites.iter().any(|p| key(p) == k) { next.favorites.retain(|p| key(p) != k); }
        else { next.favorites.insert(0, path.into()); }
        config::save(&next)?;
        self.cfg = next;
        self.scan(true, false);
        if self.page == "search" { self.search_results(None)?; }
        Ok(())
    }

    fn pin(&mut self, id: &str, path: &str) -> AppResult {
        self.change("固定文件", false, |cfg| {
            let target = cfg.space.panel(id).filter(|p| p.virtual_files())
                .or_else(|| cfg.space.panels.iter().find(|p| p.virtual_files() && p.items.iter().any(|r| key(&r.path) == key(path))))
                .or_else(|| cfg.space.panel("inbox").filter(|p| p.virtual_files()))
                .or_else(|| cfg.space.panels.iter().find(|p| p.virtual_files())).ok_or("请先创建虚拟面板")?.id.clone();
            let panel = cfg.space.panel_mut(&target).unwrap();
            panel.add_path(path);
            let item = panel.items.iter_mut().find(|r| key(&r.path) == key(path)).ok_or("未找到引用")?;
            item.pinned = !item.pinned;
            Ok(())
        })?;
        if self.page == "search" { self.search_results(None)?; }
        Ok(())
    }

    fn remove_refs(&mut self, id: &str, paths: &[String]) -> AppResult {
        let keys: HashSet<_> = paths.iter().map(|v| key(v)).collect();
        self.change("移除引用", false, |cfg| {
            let p = cfg.space.panel_mut(id).filter(|p| p.virtual_files()).ok_or("只可从虚拟面板移除引用")?;
            p.items.retain(|v| !keys.contains(&key(&v.path)));
            Ok(())
        })
    }

    fn relink(&mut self, id: &str, path: &str, folder: bool) -> AppResult {
        let Some(new) = shell::pick(self.owner(), "重新定位引用", folder, false)?.into_iter().next() else { return Ok(()) };
        self.change("重新定位引用", false, |cfg| {
            let p = cfg.space.panel_mut(id).filter(|p| p.virtual_files()).ok_or("找不到虚拟面板")?;
            if p.items.iter().any(|r| key(&r.path) == key(&new)) { return Err("这个位置已经在面板中".into()); }
            let item = p.items.iter_mut().find(|v| key(&v.path) == key(path)).ok_or("没有找到原引用")?;
            item.path = new;
            Ok(())
        })
    }

    pub fn file_command(&mut self, cmd: &str, id: &str, v: &Value) -> AppResult {
        match cmd {
            "organize" if !self.cfg.space.panels.iter().any(|p| p.virtual_files()) => return self.open_page("new", "", Value::Null),
            "organize" | "rulesPreview" | "pending" => {
                if !self.scanned && cmd == "rulesPreview" { return Err("正在读取桌面，请稍后再打开预览".into()); }
                let (title, kind, plans) = match cmd {
                    "organize" if !self.scanned => ("快速收纳桌面", "organize", Vec::new()),
                    "organize" => ("快速收纳桌面", "organize", rules::organize(&self.cfg, &self.desktop)?),
                    "rulesPreview" => {
                        rules::validate(&self.cfg.rules, &self.cfg)?;
                        ("规则预览", "rules", rules::preview(&self.cfg, &self.desktop))
                    }
                    _ => ("待确认项目", "pending", rules::pending(&self.cfg)),
                };
                if kind == "organize" && plans.is_empty() { self.mask.audit(); }
                return self.plan(title, kind, plans, None);
            }
            "restoreOrganized" => {
                let preview = self.preview.as_ref().filter(|p| p.kind == "organize" && p.plans.is_empty() && p.token == string(v, "token"))
                    .ok_or("收纳结果已变化，请重新打开快速收纳")?;
                if preview.restoring.is_some() { return Ok(()); }
                let (count, hidden) = rules::organized(&self.cfg, &self.desktop);
                if preview.revision != self.revision || count == 0 || !rules::organize(&self.cfg, &self.desktop)?.is_empty() {
                    return self.file_command("organize", "", v);
                }
                if self.cfg.hidden || !hidden.is_empty() || !self.cfg.preferences.hide_managed {
                    self.change("恢复收纳", false, |cfg| {
                        cfg.hidden = false;
                        cfg.preferences.hide_managed = true;
                        for panel in &mut cfg.space.panels {
                            if hidden.contains(&panel.id) { panel.hidden = false; }
                        }
                        Ok(())
                    })?;
                }
                self.refresh_mask();
                if !self.mask.enabled() { return self.hide_web(); }
                self.mask.request();
                if let Some(preview) = &mut self.preview {
                    preview.revision = self.revision;
                    preview.restoring = Some(std::time::Instant::now());
                }
                return self.push_state();
            }
            "clearPending" => {
                if !window::confirm(self.owner(), "清空待确认列表？原始文件和面板引用都会保留。") { return Ok(()); }
                self.change("清空待确认", false, |cfg| { cfg.pending.clear(); Ok(()) })?;
                return self.open_page("rules", "", Value::Null);
            }
            "apply" => return self.commit_plan(v),
            "pick" => {
                let folder = v["folder"] == true;
                let files = shell::pick(self.owner(), if folder { "添加文件夹" } else { "添加文件或快捷方式" }, folder, true)?;
                return self.add_files(id, files, None, v["copy"] == true, false);
            }
            "receive" => {
                let paths = self.incoming.clone();
                self.add_files(id, paths, None, v["copy"] == true, false)?;
                self.incoming.clear();
                if self.page == "send" { self.hide_web()?; }
                return Ok(());
            }
            "paste" => {
                let (paths, cut) = transfer::paste()?;
                let source = self.clipboard.as_ref().filter(|c| c.sequence == unsafe { GetClipboardSequenceNumber() })
                    .map(|c| c.panel.clone());
                return self.add_files(id, paths, source, !cut, true);
            }
            "directory" => {
                let dir = self.ui.get(id).and_then(|u| u.folder.as_deref())
                    .or_else(|| self.cfg.space.panel(id).and_then(|p| p.real_folder.as_deref())).ok_or("目录已解绑")?;
                return shell::open(self.owner(), dir);
            }
            "cleanup" => {
                let p = self.cfg.space.panel(id).filter(|p| p.virtual_files()).ok_or("请选择虚拟面板")?;
                let missing: Vec<_> = p.items.iter().filter(|r| Row::read(&r.path).missing).map(|v| v.path.clone()).collect();
                if missing.is_empty() { self.inform("没有检测到失效引用"); return Ok(()); }
                let list = missing.iter().take(6).map(String::as_str).collect::<Vec<_>>().join("\n");
                if window::confirm(self.owner(), &format!("移除 {} 个失效引用？\n原文件不会被删除。\n\n{list}", missing.len())) {
                    self.remove_refs(id, &missing)?;
                }
                return Ok(());
            }
            _ => {}
        }
        let paths = self.selected_or_path(id, v)?;
        let path = v["path"].as_str().filter(|s| valid_path(s)).unwrap_or(&paths[0]);
        match cmd {
            "open" | "external" => {
                let portal = cmd == "open" && self.cfg.space.panel(id).is_some_and(|p| p.real_folder.is_some()) && Path::new(path).is_dir();
                if portal {
                    self.browse(id, Some(path.into()))?;
                    self.command(json!({"cmd":"activate","id":id}))?;
                } else { shell::open(self.owner(), path)?; }
                self.cfg.recent(path);
                config::save(&self.cfg)?;
                self.scan(true, false);
                if self.page == "search" { self.hide_web()?; }
            }
            "location" => { shell::location(path)?; if self.page == "search" { self.hide_web()?; } }
            "properties" => shell::properties(self.owner(), path)?,
            "favorite" => self.favorite(path)?,
            "pin" => self.pin(id, path)?,
            "relink" => self.relink(id, path, v["folder"] == true || Path::new(path).is_dir())?,
            "remove" => self.remove_refs(id, &paths)?,
            "copyPath" => {
                transfer::copy_text(self.owner(), &paths.join("\r\n"))?;
                self.clipboard = None;
                self.inform(&format!("已复制 {} 个完整路径", paths.len()));
            }
            "copy" | "cut" => {
                let cut = cmd == "cut";
                let object = transfer::copy(&paths, cut)?;
                self.clipboard = Some(Clipboard { _object: object, cut, panel: id.into(), sequence: unsafe { GetClipboardSequenceNumber() } });
            }
            "transfer" => self.add_files(required(v, "target")?, paths, Some(id.to_owned()), v["copy"] == true, false)?,
            "delete" => {
                let mut plans = Vec::new();
                for path in paths {
                    let target = file_ops::recovery_path(Path::new(&path))?;
                    plans.push(Proposal::new(&path, Action::Delete, &target.to_string_lossy()));
                }
                self.plan("删除实际文件并保留恢复副本", "files", plans, None)?;
            }
            "rename" => self.open_page("rename", id, json!({"path":path,"value":file_ops::name(path)}))?,
            "setName" => {
                let target = file_ops::rename_target(path, required(v, "value")?)?;
                if key(path) == key(&target) { return Err("请使用不同的文件名".into()); }
                self.plan("重命名实际文件", "files", vec![Proposal::new(path, Action::Rename, &target)], None)?;
            }
            "tag" => {
                let tag = self.cfg.space.panel(id).and_then(|p| p.items.iter().find(|r| r.path == path)).and_then(|r| r.tag.clone());
                self.open_page("tag", id, json!({"path":path,"value":tag}))?;
            }
            "setTag" => {
                let value = string(v, "value").trim();
                self.change("编辑标签", false, |cfg| {
                    let panel = cfg.space.panel_mut(id).ok_or("面板已不存在")?;
                    let r = panel.items.iter_mut().find(|r| r.path == path).ok_or("引用已移除")?;
                    r.tag = (!value.is_empty()).then(|| value.chars().take(50).collect());
                    Ok(())
                })?;
                self.hide_web()?;
            }
            _ => return Err("未知的文件命令".into()),
        }
        Ok(())
    }
}
