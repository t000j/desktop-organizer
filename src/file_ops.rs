use crate::{
    config,
    model::{key, new_id, valid_path, AppConfig, Change, ItemReference, PanelConfig, SortMode},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet, fs, io,
    os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle},
    path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH},
};
use windows::{core::HSTRING, Win32::{Foundation::HANDLE, Storage::FileSystem::{
    CopyFileW, GetFileInformationByHandle, MoveFileExW, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, MOVEFILE_WRITE_THROUGH,
}}};

pub const RECOVERY: &str = ".RustDesktopOrganizer-Recovery";

pub fn name(path: &str) -> String {
    Path::new(path).file_name().and_then(|v| v.to_str()).unwrap_or(path).to_owned()
}

pub fn seconds(t: io::Result<SystemTime>) -> u64 {
    t.ok().and_then(|v| v.duration_since(UNIX_EPOCH).ok()).map_or(0, |v| v.as_secs())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Row {
    pub path: String,
    pub name: String,
    pub extension: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
    pub created: u64,
    pub missing: bool,
    pub inaccessible: bool,
    pub pinned: bool,
    pub tag: Option<String>,
    pub cloud: bool,
}

impl Row {
    pub fn read(path: &str) -> Self {
        let meta = fs::metadata(path);
        let mut row = Self {
            path: path.to_owned(), name: name(path),
            extension: Path::new(path).extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase(),
            ..Default::default()
        };
        match meta {
            Ok(info) => {
                row.is_dir = info.is_dir();
                row.modified = seconds(info.modified());
                row.created = seconds(info.created());
                row.size = if row.is_dir { 0 } else { info.len() };
                // 不为按需下载的云文件主动读取内容或生成缩略图。
                row.cloud = info.file_attributes() & (0x1000 | 0x40000 | 0x400000) != 0;
                if row.is_dir { row.extension.clear(); }
            }
            Err(e) => { row.missing = e.kind() == io::ErrorKind::NotFound; row.inaccessible = !row.missing; }
        }
        row
    }

    pub fn from_ref(item: &ItemReference) -> Self {
        let mut row = Self::read(&item.path);
        row.pinned = item.pinned;
        row.tag.clone_from(&item.tag);
        row
    }

    // 只在展示时省略快捷方式后缀。复制、重命名和路径提示仍使用真实文件名。
    pub fn display_name(&self) -> &str {
        if !self.is_dir && matches!(self.extension.as_str(), "lnk" | "url" | "appref-ms") {
            if let Some((stem, _)) = self.name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()) { return stem; }
        }
        &self.name
    }

    pub fn image(&self) -> bool {
        !self.cloud && matches!(self.extension.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "heic" | "tif" | "tiff")
    }

    pub fn matches(&self, needle: &str) -> bool {
        if needle.is_empty() { return true; }
        let path = self.path.to_lowercase();
        let tag = self.tag.as_deref().unwrap_or_default().to_lowercase();
        needle.split_whitespace().all(|word| path.contains(word) || tag.contains(word))
    }

    pub fn size_text(&self) -> String {
        if self.is_dir { "文件夹".into() } else if self.size >= 1_073_741_824 { format!("{:.1} GB", self.size as f64 / 1_073_741_824.) }
        else if self.size >= 1_048_576 { format!("{:.1} MB", self.size as f64 / 1_048_576.) }
        else if self.size >= 1024 { format!("{} KB", self.size.div_ceil(1024)) } else { format!("{} B", self.size) }
    }
}

pub fn list(dir: &Path) -> io::Result<Vec<Row>> {
    let mut rows = vec![];
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(path) = path.to_str() else { continue };
        if matches!(name(path).to_lowercase().as_str(), "desktop.ini" | "thumbs.db" | ".rustdesktoporganizer-recovery") { continue; }
        if fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & 6 != 0) { continue; }
        rows.push(Row::read(path));
    }
    Ok(rows)
}

pub fn sort(rows: &mut [Row], p: &PanelConfig) {
    rows.sort_by(|a, b| {
        let order = match p.sort {
            SortMode::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortMode::Type => (a.is_dir, &a.extension).cmp(&(b.is_dir, &b.extension)),
            SortMode::Size => a.size.cmp(&b.size),
            SortMode::Modified => a.modified.cmp(&b.modified),
        };
        b.pinned.cmp(&a.pinned).then(if p.descending { order.reverse() } else { order }).then_with(|| a.path.cmp(&b.path))
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action { Reference, Move, Copy, Delete, Tag, Review, Ignore, Rename, Detach }

#[derive(Clone, Copy)]
pub enum PlanMode { Files, Rules(bool), Pending, Organize { hide_icons: bool } }

#[derive(Debug, Clone, Serialize)]
pub struct Proposal {
    pub source: String,
    pub action: Action,
    pub target: String,
    pub panel: String,
    pub from: String,
    pub reason: String,
    pub conflict: bool,
    pub review: bool,
    #[serde(skip)]
    pub expected_source: Option<String>,
    #[serde(skip)]
    pub expected_target: Option<String>,
    #[serde(skip)]
    pub expected_parent: Option<String>,
    #[serde(skip)]
    pub keep_reference: bool,
}

impl Proposal {
    pub fn new(path: &str, action: Action, target: &str) -> Self {
        Self {
            source: path.into(), action, target: target.into(), panel: String::new(), from: String::new(),
            reason: String::new(), conflict: false, review: false,
            expected_source: None, expected_target: None, expected_parent: None, keep_reference: false,
        }
    }

    pub fn to_panel(path: &str, panel: &PanelConfig, folder: Option<&str>, copy: bool) -> Self {
        let mut row = if let Some(folder) = folder.or(panel.real_folder.as_deref()) {
            let target = Path::new(folder).join(name(path));
            Self::new(path, if copy { Action::Copy } else { Action::Move }, &target.to_string_lossy())
        } else { Self::new(path, Action::Reference, &panel.title) };
        row.panel.clone_from(&panel.id);
        row
    }

    pub fn disk(&self) -> bool { matches!(self.action, Action::Move | Action::Copy | Action::Delete | Action::Rename) }
}

pub fn detect_conflicts(rows: &mut [Proposal]) {
    let mut planned = HashSet::new();
    for r in rows {
        if r.disk() && r.action != Action::Delete {
            r.conflict = Path::new(&r.target).try_exists().unwrap_or(true) || !planned.insert(key(&r.target));
        }
    }
}

// 同一批任务中，先移动目录再操作它的子项会使后续路径失效。先检查用户最终勾选的集合。
fn validate_batch(plans: &[Proposal]) -> io::Result<()> {
    if plans.iter().filter(|p| p.disk()).take(2).count() < 2 { return Ok(()); }
    let mut paths = HashSet::new();
    for p in plans.iter().filter(|p| p.disk()) {
        for value in std::iter::once(&p.source).chain((p.action != Action::Delete).then_some(&p.target)) {
            let path = Path::new(value);
            let parent = path.parent().ok_or_else(|| io::Error::other("不能操作根目录"))?;
            let leaf = path.file_name().ok_or_else(|| io::Error::other("文件名无效"))?;
            let resolved = fs::canonicalize(parent)?.join(leaf);
            if !paths.insert(PathBuf::from(key(&resolved.to_string_lossy()))) {
                return Err(io::Error::other(format!("同一路径参与了多次文件操作，请分批处理\n{value}")));
            }
        }
    }
    for path in &paths {
        if let Some(parent) = path.ancestors().skip(1).find(|dir| paths.contains(*dir)) {
            return Err(io::Error::other(format!("同时选中了目录及其子项，请只选择一层\n{}\n{}", parent.display(), path.display())));
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct Decision {
    pub row: usize,
    pub choice: String,
    #[serde(default)]
    pub panel: String,
}

pub fn decide(rows: &[Proposal], choices: &[Decision], cfg: &AppConfig) -> io::Result<Vec<Proposal>> {
    let mut output = vec![];
    let mut seen = HashSet::new();
    let mut targets = HashSet::new();
    for decision in choices {
        if decision.choice == "skip" || !seen.insert(decision.row) { continue; }
        if !matches!(decision.choice.as_str(), "apply" | "replace" | "rename" | "ignore") {
            return Err(io::Error::other("无法识别冲突处理方式"));
        }
        let Some(mut p) = rows.get(decision.row).cloned() else { return Err(io::Error::other("预览已变化，请重新确认")); };
        if decision.choice == "ignore" {
            p = Proposal::new(&p.source, Action::Ignore, "忽略");
        } else if !decision.panel.is_empty() {
            let panel = cfg.space.panel(&decision.panel).filter(|p| p.virtual_files()).ok_or_else(|| io::Error::other("目标分区已变化"))?;
            p = Proposal::to_panel(&p.source, panel, None, false);
        }
        if p.disk() && p.action != Action::Delete {
            let target = Path::new(&p.target);
            let exists = target.try_exists()? || targets.contains(&key(&p.target));
            if decision.choice == "rename" && exists {
                let stem = target.file_stem().unwrap_or_default().to_string_lossy();
                let suffix = target.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
                let mut n = 2;
                loop {
                    let candidate = target.with_file_name(format!("{stem} ({n}){suffix}"));
                    if !candidate.try_exists()? && !targets.contains(&key(&candidate.to_string_lossy())) {
                        p.target = candidate.to_string_lossy().into_owned();
                        break;
                    }
                    n += 1;
                }
            } else if exists && (!p.conflict || decision.choice != "replace" || targets.contains(&key(&p.target))) {
                return Err(io::Error::other(format!("目标已存在或在批次中重复，请改名或跳过\n{}", p.target)));
            }
            p.conflict = exists && p.conflict && decision.choice == "replace";
            targets.insert(key(&p.target));
        }
        output.push(p);
    }
    Ok(output)
}

pub fn rename_target(source: &str, name: &str) -> io::Result<String> {
    let name = name.trim();
    if name.is_empty() || name.ends_with('.') || name.chars().any(|v| v.is_control() || r#"\/:*?"<>|"#.contains(v)) {
        return Err(io::Error::other("请输入合法的文件名，不要包含目录"));
    }
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONOUT$" | "CONIN$") ||
        ["COM", "LPT"].iter().any(|prefix| stem.strip_prefix(*prefix).is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())) {
        return Err(io::Error::other("这个名称已被 Windows 保留"));
    }
    Ok(Path::new(source).with_file_name(name).to_string_lossy().into_owned())
}

fn removable(path: &Path) -> io::Result<()> {
    if !valid_path(&path.to_string_lossy()) || path.file_name().is_none() || path.parent().is_none() {
        return Err(io::Error::other("不允许操作磁盘根目录或无效路径"));
    }
    let data = config::data_dir();
    let local = config::local_dir();
    if path.components().any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(RECOVERY)) ||
        ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"].into_iter()
            .filter_map(std::env::var_os).any(|root| within(path, Path::new(&root))) ||
        crate::shell::desktops().iter().any(|dir| within(dir, path)) {
        return Err(io::Error::other("不允许操作系统目录、恢复区或桌面根目录"));
    }
    if [data.as_path(), local.as_path()].iter().any(|dir| within(path, dir) || within(dir, path)) {
        return Err(io::Error::other("不允许通过面板移动或删除整理器自己的配置和恢复文件"));
    }
    Ok(())
}

fn within(child: &Path, parent: &Path) -> bool {
    Path::new(&key(&child.to_string_lossy())).starts_with(key(&parent.to_string_lossy()))
}

pub fn validate_export(path: &Path) -> io::Result<()> {
    if !valid_path(&path.to_string_lossy()) { return Err(io::Error::other("导出位置无效")); }
    let parent = path.parent().ok_or_else(|| io::Error::other("请选择导出目录"))?;
    // 文件可能还未创建。检查目标父目录和解析联接后的实际目录，防止覆盖配置、历史或恢复副本。
    let resolved = fs::canonicalize(parent)?;
    let recovery = [parent, resolved.as_path()].iter().any(|dir| {
        dir.components().any(|part| part.as_os_str().to_string_lossy().eq_ignore_ascii_case(RECOVERY))
    });
    let internal = [config::data_dir(), config::local_dir()].iter().any(|root| {
        within(parent, root) || within(&resolved, root) || fs::canonicalize(root).is_ok_and(|actual| within(&resolved, &actual))
    });
    if recovery || internal { return Err(io::Error::other("请将导出文件保存到整理器数据目录和恢复区以外的位置")); }
    Ok(())
}

pub fn recovery_path(source: &Path) -> io::Result<PathBuf> {
    let local = config::local_dir();
    let root = if local.components().next() == source.components().next() {
        local.join("Recovery")
    } else {
        source.parent().ok_or_else(|| io::Error::other("无法为根目录建立恢复区"))?.join(RECOVERY)
    };
    Ok(root.join(new_id("restore")).join(source.file_name().ok_or_else(|| io::Error::other("找不到文件名"))?))
}

fn prepare_stash(stash: &Path, reuse: bool) -> io::Result<()> {
    let dir = stash.parent().ok_or_else(|| io::Error::other("恢复路径无效"))?;
    let root = dir.parent().ok_or_else(|| io::Error::other("缺少恢复区目录"))?;
    if !dir.file_name().is_some_and(|v| v.to_string_lossy().starts_with("restore-")) ||
        !(root == config::local_dir().join("Recovery") || root.file_name().is_some_and(|v| v == RECOVERY)) {
        return Err(io::Error::other("恢复路径与原操作不一致"));
    }
    fs::create_dir_all(root)?;
    let check = |path: &Path| -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(io::Error::other(format!("恢复目录不可用或已被重定向\n{}", path.display())));
        }
        Ok(())
    };
    check(root)?;
    match fs::create_dir(dir) {
        Err(e) if reuse && e.kind() == io::ErrorKind::AlreadyExists => {}
        result => result?,
    }
    check(dir)
}

fn move_new(src: &Path, dst: &Path) -> io::Result<()> {
    // 只允许同卷、无覆盖的重命名。挂载点导致实际跨卷时不能隐式复制后删除。
    unsafe { MoveFileExW(&HSTRING::from(src.as_os_str()), &HSTRING::from(dst.as_os_str()), MOVEFILE_WRITE_THROUGH).map_err(io::Error::other) }
}

fn copy_new(src: &Path, dst: &Path, depth: usize) -> io::Result<()> {
    if depth > 128 || src.file_name().is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(RECOVERY)) {
        return Err(io::Error::other(format!("文件夹层级过深或包含整理器恢复区，已停止复制\n{}", src.display())));
    }
    let info = fs::symlink_metadata(src)?;
    let before = fingerprint(src)?;
    if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && (info.is_dir() || info.is_symlink()) {
        return Err(io::Error::other("目录联接或符号链接请在资源管理器中复制，以免循环"));
    }
    if info.is_dir() {
        fs::create_dir(dst)?;
        for child in fs::read_dir(src)? {
            let child = child?;
            copy_new(&child.path(), &dst.join(child.file_name()), depth + 1)?;
        }
    } else {
        unsafe { CopyFileW(&HSTRING::from(src.as_os_str()), &HSTRING::from(dst.as_os_str()), true).map_err(io::Error::other)?; }
    }
    if fingerprint(src)? != before { return Err(io::Error::other(format!("复制期间文件已变化，原件已保留\n{}", src.display()))); }
    Ok(())
}

pub fn fingerprint(path: &Path) -> io::Result<String> {
    // 仅查询属性，身份与时间从同一打开的对象取得，避免同名、同大小的替换文件被当作原件。
    let file = fs::OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)?;
    let meta = file.metadata()?;
    let mut id = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut id).map_err(io::Error::other)?; }
    Ok(format!("{}:{}:{}:{}@{:x}-{:08x}{:08x}", meta.is_dir(), meta.len(), meta.creation_time(), meta.last_write_time(),
        id.dwVolumeSerialNumber, id.nFileIndexHigh, id.nFileIndexLow))
}

pub fn parent_identity(path: &Path) -> io::Result<String> {
    let parent = path.parent().ok_or_else(|| io::Error::other("目标缺少父目录"))?;
    let resolved = fs::canonicalize(parent)?;
    let stamp = fingerprint(&resolved)?;
    let (_, identity) = stamp.split_once('@').ok_or_else(|| io::Error::other("无法取得目标目录标识"))?;
    // 同目录下创建其他文件会改变时间。只比较解析后的目录和卷内身份。
    Ok(format!("{}@{identity}", key(&resolved.to_string_lossy())))
}

fn unchanged(path: &Path, expected: Option<&str>) -> io::Result<bool> {
    let Some(expected) = expected else { return Ok(false) };
    Ok(matches_stamp(&fingerprint(path)?, expected))
}

fn matches_stamp(actual: &str, expected: &str) -> bool {
    // 旧版日志只记录了类型、大小和时间，继续允许恢复这些操作。
    actual == expected || (!expected.contains('@') && actual.split_once('@').is_some_and(|(old, _)| old == expected))
}

fn redirect(value: &mut String, from: &str, to: &str) {
    if key(value) == key(from) { *value = to.to_owned(); }
    else if let Ok(end) = Path::new(value).strip_prefix(from) { *value = Path::new(to).join(end).to_string_lossy().into_owned(); }
}

fn redirect_refs(cfg: &mut AppConfig, from: &str, to: &str) {
    for p in &mut cfg.space.panels {
        if let Some(dir) = &mut p.real_folder { redirect(dir, from, to); }
        for item in &mut p.items { redirect(&mut item.path, from, to); }
        let mut visited = HashSet::new();
        p.items.retain(|i| visited.insert(key(&i.path)));
    }
    for path in cfg.recent_items.iter_mut().chain(&mut cfg.favorites).chain(&mut cfg.pending) { redirect(path, from, to); }
}

// 每次落盘变更都可还原为“不覆盖地移动”。复制先在目标卷的恢复区生成副本，再提交。
// 撤销复制会把副本移回恢复区，因此即使目录中后来添加过文件也不会被递归删除。
#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    id: String,
    label: String,
    moves: Vec<Change>,
}

impl Journal {
    fn begin(label: &str) -> io::Result<Self> {
        if config::journal().try_exists()? { return Err(io::Error::other("上次操作未结束，请先恢复上次操作")); }
        Ok(Self { id: new_id("batch"), label: label.into(), moves: Vec::new() })
    }

    fn relocate(&mut self, source: &Path, target: &Path, copied: bool, expected: Option<&str>) -> io::Result<()> {
        if target.try_exists()? { return Err(io::Error::other(format!("冲突，未覆盖 {}", target.display()))); }
        let identity = fingerprint(source)?;
        if let Some(previous) = expected {
            if !matches_stamp(&identity, previous) { return Err(io::Error::other(format!("项目已变化，已停止操作\n{}", source.display()))); }
        }
        let step = Change {
            source: source.to_string_lossy().into_owned(), target: target.to_string_lossy().into_owned(), copied,
            fingerprint: Some(identity),
        };
        self.moves.push(step);
        config::write(&config::journal(), self)?;
        move_new(source, target).map_err(|e| io::Error::other(format!("{} → {}\n{e}", source.display(), target.display())))?;
        Ok(())
    }

    fn stage(&mut self, source: &Path, expected: Option<&str>) -> io::Result<()> {
        let stash = recovery_path(source)?;
        prepare_stash(&stash, false)?;
        self.relocate(source, &stash, false, expected)
    }

    fn transfer(&mut self, p: &Proposal) -> io::Result<()> {
        let source = Path::new(&p.source);
        removable(source)?;
        // 一批操作可能持续很久，逐项落盘前再次核对预览时的源和覆盖对象。
        if p.expected_source.as_ref() != Some(&fingerprint(source)?) {
            return Err(io::Error::other(format!("源项目已变化，请重新预览\n{}", p.source)));
        }
        let source_real = fs::canonicalize(source)?;
        removable(&source_real)?;
        if p.action == Action::Delete {
            let stash = Path::new(&p.target);
            let root = recovery_path(source)?;
            if stash.parent().and_then(Path::parent) != root.parent().and_then(Path::parent) || stash.file_name() != source.file_name() {
                return Err(io::Error::other("删除恢复区不匹配"));
            }
            prepare_stash(stash, false)?;
            return self.relocate(source, stash, false, p.expected_source.as_deref());
        }
        let target = Path::new(&p.target);
        removable(target)?;
        if p.expected_parent.as_ref() != Some(&parent_identity(target)?) {
            return Err(io::Error::other(format!("目标目录已变化，请重新预览\n{}", p.target)));
        }
        let parent = target.parent().ok_or_else(|| io::Error::other("无效的目标路径"))?;
        if !parent.is_dir() { return Err(io::Error::other(format!("目标目录不存在\n{}", parent.display()))); }
        let target_real = fs::canonicalize(parent)?.join(target.file_name().unwrap());
        removable(&target_real)?;
        if within(&target_real, &source_real) || within(&source_real, &target_real) {
            return Err(io::Error::other("不能把项目放到自己、子目录或覆盖其上级目录"));
        }
        if p.conflict {
            if p.expected_target.as_ref() != Some(&fingerprint(target)?) {
                return Err(io::Error::other(format!("覆盖目标已变化，已停止操作\n{}", p.target)));
            }
            self.stage(target, p.expected_target.as_deref())?;
        } else if target.try_exists()? {
            return Err(io::Error::other(format!("出现同名项目，已停止操作\n{}", p.target)));
        }
        if source.components().next() == target.components().next() && p.action != Action::Copy {
            self.relocate(source, target, false, p.expected_source.as_deref())
        } else {
            let copy = recovery_path(target)?;
            prepare_stash(&copy, false)?;
            copy_new(source, &copy, 0)?;
            if !unchanged(source, p.expected_source.as_deref())? { return Err(io::Error::other("复制期间源文件已变化，已保留原始文件")); }
            self.relocate(&copy, target, true, None)?;
            if p.action != Action::Copy { self.stage(source, p.expected_source.as_deref())?; }
            Ok(())
        }
    }

    fn revert(&self) -> io::Result<()> {
        for step in self.moves.iter().rev() {
            let (from, to) = (Path::new(&step.target), Path::new(&step.source));
            if to.try_exists()? && unchanged(to, step.fingerprint.as_deref())? { continue; }
            if !from.try_exists()? || to.try_exists()? || !unchanged(from, step.fingerprint.as_deref())? {
                return Err(io::Error::other(format!("恢复路径已变化，请先处理冲突\n{} → {}", from.display(), to.display())));
            }
            move_new(from, to)?;
        }
        Ok(())
    }

    fn commit(&self, cfg: &mut AppConfig) -> io::Result<()> {
        if !self.moves.is_empty() {
            config::write(&config::local_dir().join("operations").join(format!("{}.json", self.id)), self)?;
            cfg.last_tx.clone_from(&self.id);
        }
        config::save(cfg)?;
        if !self.moves.is_empty() { let _ = fs::remove_file(config::journal()); }
        Ok(())
    }
}

pub fn recover(cfg: &AppConfig, confirm: bool) -> io::Result<Option<String>> {
    if !config::journal().try_exists()? { return Ok(None); }
    let pending: Journal = config::read(&config::journal())?;
    if !pending.id.starts_with("batch-") || pending.moves.is_empty() ||
        pending.moves.iter().any(|mv| !valid_path(&mv.source) || !valid_path(&mv.target) || mv.fingerprint.is_none()) {
        return Err(io::Error::other("恢复记录不完整，原日志和文件均已保留"));
    }
    if cfg.last_tx != pending.id {
        if !confirm { return Ok(Some(format!("{}（{} 项）", pending.label, pending.moves.len()))); }
        pending.revert()?;
    }
    fs::remove_file(config::journal())?;
    Ok(None)
}

fn transaction<F>(cfg: &mut AppConfig, label: &str, work: F) -> io::Result<()>
where F: FnOnce(&mut AppConfig, &mut Journal) -> io::Result<()> {
    let mut journal = Journal::begin(label)?;
    let mut next = cfg.clone();
    if let Err(err) = work(&mut next, &mut journal).and_then(|_| journal.commit(&mut next)) {
        if !journal.moves.is_empty() {
            if let Err(rollback) = journal.revert() {
                return Err(io::Error::other(format!("{err}\n{rollback}\n恢复记录保存在 {}", config::journal().display())));
            }
            let _ = fs::remove_file(config::journal());
        }
        return Err(err);
    }
    *cfg = next;
    Ok(())
}

pub fn apply(cfg: &mut AppConfig, plans: &[Proposal], label: &str, mode: PlanMode) -> io::Result<()> {
    validate_batch(plans)?;
    transaction(cfg, label, |next, journal| {
        let mut undo = next.checkpoint(label);
        for p in plans {
            let path = key(&p.source);
            if p.disk() { journal.transfer(p)?; }
            let source = next.space.panel(&p.from).and_then(|panel| panel.items.iter().find(|v| key(&v.path) == path)).cloned();
            match p.action {
                Action::Reference => {
                    let panel = next.space.panel_mut(&p.panel).filter(|v| v.virtual_files()).ok_or_else(|| io::Error::other("目标虚拟分区不存在"))?;
                    if matches!(mode, PlanMode::Organize { .. }) { panel.hidden = false; }
                    if let Some(item) = source { panel.add(item); } else { panel.add_path(&p.source); }
                }
                Action::Move | Action::Rename => {
                    undo.redirects.push((p.source.clone(), p.target.clone()));
                    redirect_refs(next, &p.source, &p.target);
                }
                Action::Detach => {
                    if let Some(panel) = next.space.panel_mut(&p.from) { panel.items.retain(|v| key(&v.path) != path); }
                }
                Action::Delete => {
                    for panel in &mut next.space.panels { panel.items.retain(|v| key(&v.path) != path); }
                }
                Action::Tag => {
                    let mut tagged = false;
                    for item in next.space.panels.iter_mut().flat_map(|v| &mut v.items).filter(|v| key(&v.path) == path) {
                        item.tag = Some(p.target.clone());
                        tagged = true;
                    }
                    if !tagged {
                        let panel = next.space.panels.iter_mut().find(|v| v.virtual_files() && (p.panel.is_empty() || p.panel == v.id))
                            .ok_or_else(|| io::Error::other("没有可以保存标签的虚拟面板"))?;
                        panel.add(ItemReference { path: p.source.clone(), tag: Some(p.target.clone()), ..Default::default() });
                    }
                }
                Action::Review => {
                    if !next.pending.iter().any(|v| key(v) == path) { next.pending.push(p.source.clone()); }
                }
                Action::Copy | Action::Ignore => {}
            }
            if p.action != Action::Review { next.pending.retain(|v| key(v) != path && key(v) != key(&p.target)); }
            if !p.keep_reference && !p.from.is_empty() && p.from != p.panel && matches!(p.action, Action::Reference | Action::Move) {
                if let Some(panel) = next.space.panel_mut(&p.from) {
                    panel.items.retain(|v| key(&v.path) != path && !(p.action == Action::Move && key(&v.path) == key(&p.target)));
                }
            }
        }
        match mode {
            PlanMode::Rules(enabled) => next.auto_rules = enabled,
            PlanMode::Organize { hide_icons } => {
                next.hidden = false;
                next.space.repair_groups();
                if hide_icons { next.preferences.hide_managed = true; }
            }
            _ => {}
        }
        undo.changes = journal.moves.clone();
        if undo.before != next.space || undo.pending != next.pending || !undo.changes.is_empty() || undo.automatic != next.auto_rules {
            next.record(undo);
        }
        Ok(())
    })
}

pub fn undo(cfg: &mut AppConfig) -> io::Result<()> {
    transaction(cfg, "撤销", |next, journal| {
        let step = next.undo_history.pop().ok_or_else(|| io::Error::other("没有可以撤销的操作"))?;
        for mv in step.changes.iter().rev() {
            let (src, dst) = (Path::new(&mv.target), Path::new(&mv.source));
            if !unchanged(src, mv.fingerprint.as_deref())? {
                return Err(io::Error::other(format!("项目已被修改，未自动撤销\n{}", mv.target)));
            }
            if mv.copied { prepare_stash(dst, true)?; }
            journal.relocate(src, dst, false, mv.fingerprint.as_deref())?;
        }
        for (source, target) in step.redirects.iter().rev() { redirect_refs(next, target, source); }
        if let Some(saved) = step.saved {
            let index = next.layouts.iter().position(|item| item.id == saved.id);
            if let Some(previous) = saved.previous {
                if let Some(i) = index { next.layouts[i] = previous; } else { next.layouts.push(previous); }
                for guid in saved.bindings { next.preferences.desktops.entry(guid).or_insert_with(|| saved.id.clone()); }
            } else {
                next.layouts.retain(|item| item.id != saved.id);
                next.preferences.desktops.retain(|_, id| *id != saved.id);
            }
        }
        let snapshot = next.snapshot("撤销前");
        next.timeline.insert(0, snapshot);
        next.timeline.truncate(40);
        next.space = step.before;
        if !step.automatic || next.rules != step.rules || step.active_layout != next.active_layout { next.auto_rules = false; }
        next.rules = step.rules;
        next.pending = step.pending;
        next.active_layout = step.active_layout;
        Ok(())
    })
}
