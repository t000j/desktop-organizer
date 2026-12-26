use crate::model::{new_id, AppConfig, LayoutSnapshot, Monitor, VERSION};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    env, fs, io::{self, Write}, path::{Path, PathBuf},
};
use windows::{core::HSTRING, Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH}};

pub fn data_dir() -> PathBuf {
    env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(env::temp_dir).join("RustDesktopOrganizer")
}

pub fn local_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(env::temp_dir).join("RustDesktopOrganizer")
}

pub fn config_path() -> PathBuf { data_dir().join("config.json") }
pub fn journal() -> PathBuf { local_dir().join("pending-operation.json") }

pub fn read<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    if fs::metadata(path)?.len() > 128 * 1024 * 1024 { return Err(io::Error::other("JSON 文件超过 128 MB")); }
    let content = fs::read_to_string(path)?;
    serde_json::from_str(content.trim_start_matches('\u{feff}')).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

// 在同一目录写完并落盘，再用一次替换提交。旧配置在提交失败时仍可读取。
fn atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| io::Error::other("文件缺少父目录"))?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".{}.tmp", new_id("rdo")));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        unsafe {
            MoveFileExW(&HSTRING::from(tmp.as_os_str()), &HSTRING::from(path.as_os_str()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
                .map_err(io::Error::other)
        }
    })();
    if result.is_err() { let _ = fs::remove_file(&tmp); }
    result
}

pub fn write<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    if bytes.len() > 128 * 1024 * 1024 { return Err(io::Error::other("数据太大，写入已取消")); }
    atomic(path, &bytes)
}

fn decode(path: &Path) -> io::Result<AppConfig> {
    let mut value: serde_json::Value = read(path)?;
    if !value.is_object() { return Err(io::Error::new(io::ErrorKind::InvalidData, "配置必须是 JSON 对象")); }
    let version = value["schema_version"].as_u64().unwrap_or(1);
    if version > VERSION as u64 { return Err(io::Error::new(io::ErrorKind::Unsupported, "配置来自更高版本，已停止写入")); }
    if version < VERSION as u64 {
        value["schema_version"] = serde_json::json!(VERSION);
        value["undo_history"] = serde_json::json!([]);
        if let Some(panels) = value.get_mut("panels").and_then(|v| v.as_array_mut()) {
            for p in panels {
                if !p.is_object() { return Err(io::Error::new(io::ErrorKind::InvalidData, "旧面板数据格式无效")); }
                if p["real_folder"].is_string() { p["items"] = serde_json::json!([]); }
                if let Some(items) = p.get_mut("items").and_then(|items| items.as_array_mut()) {
                    for item in items {
                        if let Some(path) = item.as_str() { *item = serde_json::json!({"path":path}); }
                    }
                }
                if p["color"].as_u64().is_some_and(|x| x < 0x500000) { p["color"] = 0.into(); }
            }
        }
    }
    let mut cfg: AppConfig = serde_json::from_value(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    cfg.schema_version = VERSION;
    cfg.space.normalize().map_err(io::Error::other)?;
    cfg.preferences.snap_distance = cfg.preferences.snap_distance.clamp(0, 40);
    cfg.undo_history.retain_mut(|u| u.before.normalize().is_ok() &&
        u.saved.as_mut().and_then(|d| d.previous.as_mut()).is_none_or(|item| item.space.normalize().is_ok()));
    for s in cfg.layouts.iter_mut().chain(&mut cfg.timeline) { s.space.normalize().map_err(io::Error::other)?; }
    Ok(cfg)
}

pub fn load(screens: &[Monitor]) -> io::Result<(AppConfig, Option<String>)> {
    let path = config_path();
    let backup = path.with_extension("json.bak");
    if !path.try_exists()? && !backup.try_exists()? { return Ok((AppConfig::fresh(screens), None)); }
    match decode(&path) {
        Ok(cfg) => Ok((cfg, None)),
        Err(e) if e.kind() == io::ErrorKind::Unsupported => Err(e),
        Err(e) => {
            let cfg = decode(&backup).map_err(|_| io::Error::other(format!("无法读取 {}，原配置和备份已保留。{e}", path.display())))?;
            if path.exists() { fs::rename(&path, path.with_extension(format!("{}.json", new_id("damaged"))))?; }
            Ok((cfg, Some(format!("主配置无法读取，已恢复上次备份。{e}"))))
        }
    }
}

pub fn save(cfg: &AppConfig) -> io::Result<()> {
    let path = config_path();
    if path.try_exists()? { atomic(&path.with_extension("json.bak"), &fs::read(&path)?)?; }
    write(&path, cfg)
}

pub fn layout(path: &Path) -> io::Result<LayoutSnapshot> {
    let mut layout: LayoutSnapshot = read(path)?;
    layout.name = layout.name.trim().chars().take(80).collect();
    if layout.name.is_empty() || layout.name.chars().any(char::is_control) { return Err(io::Error::other("布局名称无效")); }
    layout.space.normalize().map_err(io::Error::other)?;
    layout.id = new_id("layout");
    Ok(layout)
}

pub fn sync_dir(folder: &str) -> PathBuf { Path::new(folder).join("RustDesktopOrganizer").join("layouts") }

pub fn publish(folder: &str, item: &LayoutSnapshot) -> io::Result<()> {
    let file = format!("{}-{}.json", item.saved, new_id("share"));
    write(&sync_dir(folder).join(file), item)
}

pub fn remote(folder: &str) -> io::Result<Vec<PathBuf>> {
    let dir = sync_dir(folder);
    if !dir.try_exists()? { return Ok(vec![]); }
    let mut files: Vec<_> = fs::read_dir(dir)?.flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json") && p.is_file()).collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    files.truncate(100);
    Ok(files)
}
