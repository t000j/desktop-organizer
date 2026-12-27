use crate::{
    file_ops::{self, Action, Proposal, Row},
    model::{key, valid_id, valid_path, AppConfig, RuleActionKind as Kind, RuleCondition, RuleConfig},
    shell, AppResult,
};
use std::{collections::HashSet, path::Path};

pub fn validate(rules: &[RuleConfig], cfg: &AppConfig) -> AppResult {
    let mut ids = HashSet::new();
    for r in rules {
        if !valid_id(&r.id) || !ids.insert(&r.id) || r.name.trim().is_empty() { return Err("请为每条规则填写名称并使用唯一标识".into()); }
        let c = &r.condition;
        if c.min_size.zip(c.max_size).is_some_and(|(a, b)| a > b)
            || c.modified_after.zip(c.modified_before).is_some_and(|(a, b)| a > b)
            || c.created_after.zip(c.created_before).is_some_and(|(a, b)| a > b)
            || c.only_files && c.only_folders {
            return Err(format!("“{}”的条件范围不成立", r.name).into());
        }
        if !r.enabled { continue; }
        let ok = match r.action {
            Kind::VirtualPanel => r.target_panel_id.as_deref().and_then(|id| cfg.space.panel(id)).is_some_and(|p| p.virtual_files()),
            Kind::RealFolder => r.target_path.as_deref().is_some_and(valid_path),
            Kind::Tag => r.tag.as_ref().is_some_and(|s| !s.trim().is_empty()),
            _ => true,
        };
        if !ok { return Err(format!("请检查“{}”的目标或标签", r.name).into()); }
    }
    Ok(())
}

// * 匹配任意长度，? 按 Unicode 字符匹配，不把用户输入当作正则表达式。
fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<_> = pattern.to_lowercase().chars().collect();
    let s: Vec<_> = text.to_lowercase().chars().collect();
    let (mut i, mut j, mut star, mut resume) = (0, 0, None, 0);
    while i < s.len() {
        if p.get(j) == Some(&'*') { star = Some(j); j += 1; resume = i; }
        else if p.get(j) == Some(&'?') || p.get(j) == Some(&s[i]) { i += 1; j += 1; }
        else if let Some(pos) = star { resume += 1; i = resume; j = pos + 1; }
        else { return false; }
    }
    p[j..].iter().all(|ch| *ch == '*')
}

fn contains(haystack: &str, value: &Option<String>) -> bool {
    value.as_deref().is_none_or(|text| haystack.to_lowercase().contains(&text.trim().to_lowercase()))
}

fn matches(row: &Row, c: &RuleCondition, shortcut: &mut Option<Option<String>>) -> bool {
    if row.missing || row.inaccessible || (c.only_folders && !row.is_dir) || (c.only_files && row.is_dir) { return false; }
    let folder = Path::new(&row.path).parent().and_then(Path::to_str).unwrap_or_default();
    if !c.extensions.is_empty() && !c.extensions.iter().any(|s| s.trim().trim_start_matches('.').eq_ignore_ascii_case(&row.extension)) {
        return false;
    }
    if !contains(&row.name, &c.name_contains) || !contains(folder, &c.folder_contains) { return false; }
    if c.pattern.as_deref().is_some_and(|pattern| !pattern.is_empty() && !glob(pattern, &row.name)) { return false; }
    for (min, max, val) in [
        (c.min_size, c.max_size, row.size), (c.created_after, c.created_before, row.created), (c.modified_after, c.modified_before, row.modified),
    ] {
        if min.is_some_and(|a| val < a) || max.is_some_and(|a| val > a) { return false; }
    }
    if c.shortcut_target_contains.as_ref().is_some_and(|v| !v.trim().is_empty()) {
        let target = shortcut.get_or_insert_with(|| shell::link_target(&row.path));
        return target.as_deref().is_some_and(|s| contains(s, &c.shortcut_target_contains));
    }
    true
}

pub fn preview(cfg: &AppConfig, rows: &[Row]) -> Vec<Proposal> {
    let mut result = Vec::new();
    for row in rows {
        let mut target = None;
        let found: Vec<_> = cfg.rules.iter().filter(|r| r.enabled && matches(row, &r.condition, &mut target)).collect();
        let Some(r) = found.first() else { continue };
        let dest = r.target_panel_id.as_deref().and_then(|id| cfg.space.panel(id)).filter(|p| p.virtual_files());
        let mut p = if found.len() > 1 {
            Proposal::new(&row.path, Action::Review, "多条规则命中")
        } else {
            match r.action {
                Kind::VirtualPanel => dest.map(|p| Proposal::to_panel(&row.path, p, None, false))
                    .unwrap_or_else(|| Proposal::new(&row.path, Action::Review, "面板不存在")),
                Kind::RealFolder => {
                    let dir = r.target_path.as_deref().unwrap_or_default();
                    if valid_path(dir) { Proposal::new(&row.path, Action::Move, &Path::new(dir).join(&row.name).to_string_lossy()) }
                    else { Proposal::new(&row.path, Action::Review, "目录不存在") }
                }
                Kind::Tag => {
                    let mut plan = Proposal::new(&row.path, Action::Tag, r.tag.as_deref().unwrap_or_default());
                    if let Some(p) = dest { plan.panel.clone_from(&p.id); }
                    plan
                }
                Kind::Confirm => Proposal::new(&row.path, Action::Review, "待确认"),
                Kind::Ignore => Proposal::new(&row.path, Action::Ignore, "忽略"),
            }
        };
        p.review = r.require_confirmation || p.disk() || p.action == Action::Review;
        p.reason = found.iter().map(|rule| rule.name.as_str()).collect::<Vec<_>>().join("、");
        result.push(p);
    }
    file_ops::detect_conflicts(&mut result);
    result
}

pub fn automatic(cfg: &AppConfig, rows: &[Row]) -> Vec<Proposal> {
    preview(cfg, rows).into_iter().filter(|p| p.action != Action::Ignore).map(|p| {
        if p.review || p.conflict { Proposal::new(&p.source, Action::Review, "等待确认") } else { p }
    }).collect()
}

pub fn pending(cfg: &AppConfig) -> Vec<Proposal> {
    let rows: Vec<_> = cfg.pending.iter().map(|s| Row::read(s)).collect();
    let mut found = preview(cfg, &rows);
    for r in rows {
        if !found.iter().any(|p| key(&p.source) == key(&r.path)) {
            found.push(Proposal::new(&r.path, Action::Review, "请选择目标"));
        }
    }
    found
}

pub fn organize(cfg: &AppConfig, rows: &[Row]) -> AppResult<Vec<Proposal>> {
    let space = &cfg.space;
    let inbox = space.panel("inbox").filter(|p| p.virtual_files()).or_else(|| space.panels.iter().find(|p| p.virtual_files()))
        .ok_or("请先新建文件分区")?;
    let managed: HashSet<_> = space.panels.iter().filter(|p| p.virtual_files()).flat_map(|p| &p.items).map(|item| key(&item.path)).collect();
    let mut items = Vec::new();
    for row in rows.iter().filter(|r| !r.missing && !r.inaccessible && !managed.contains(&key(&r.path))) {
        let (id, reason) = match row.extension.as_str() {
            "lnk" | "url" | "appref-ms" | "exe" => ("apps", "软件或快捷方式"),
            "zip" | "rar" | "7z" | "tar" | "gz" => ("archive", "压缩资料"),
            "doc" | "docx" | "ppt" | "pptx" | "pdf" | "xlsx" | "xls" | "csv" | "md"
                if row.modified >= crate::model::now().saturating_sub(14 * 86400) => ("working", "近两周修改的工作文档"),
            _ => ("inbox", "暂存待整理"),
        };
        let panel = space.panel(id).filter(|p| p.virtual_files()).unwrap_or(inbox);
        let mut plan = Proposal::to_panel(&row.path, panel, None, false);
        plan.reason = reason.into();
        items.push(plan);
    }
    items.sort_by(|a, b| (&a.panel, &a.source).cmp(&(&b.panel, &b.source)));
    Ok(items)
}

// 只统计当前桌面中可访问的项目。同一文件可以被多个分区引用。
pub fn organized(cfg: &AppConfig, rows: &[Row]) -> (usize, HashSet<String>) {
    let desktop: HashSet<_> = rows.iter().filter(|r| !r.missing && !r.inaccessible).map(|r| key(&r.path)).collect();
    let mut paths = HashSet::new();
    let mut hidden = HashSet::new();
    for panel in cfg.space.panels.iter().filter(|p| p.virtual_files()) {
        for item in &panel.items {
            let path = key(&item.path);
            if desktop.contains(&path) {
                paths.insert(path);
                if panel.hidden { hidden.insert(panel.id.clone()); }
            }
        }
    }
    (paths.len(), hidden)
}
