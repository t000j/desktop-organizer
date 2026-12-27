use std::{fs::File, io::{self, Write}, path::{Path, PathBuf}};
use windows::{
    core::{w, Interface, HSTRING},
    Win32::{
        System::Com::{CoCreateInstance, CoTaskMemFree, IPersistStream, CLSCTX_INPROC_SERVER, STREAM_SEEK_END, STREAM_SEEK_SET},
        UI::Shell::{FOLDERID_Desktop, IShellLinkW, SHCreateMemStream, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT},
    },
};

pub const APP_ID: &str = "RustDesktopOrganizer.App";
pub const CHANNEL: &str = "win-x64";

pub fn desktop_shortcut() -> crate::AppResult<PathBuf> {
    unsafe {
        let dir = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
        let path = dir.to_string();
        CoTaskMemFree(Some(dir.0.cast()));
        Ok(PathBuf::from(path?).join("Rust 桌面整理器.lnk"))
    }
}

// 安装向导和应用内补建共用同一条路径。先在内存生成完整链接，再用 CREATE_NEW 写入，绝不替换同名文件。
pub fn create_desktop_shortcut(exe: &Path) -> crate::AppResult<bool> {
    let dest = desktop_shortcut()?;
    if dest.try_exists()? { return Ok(false); }
    if !exe.is_file() { return Err("找不到已安装的桌面整理器".into()); }
    let data = unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let target = HSTRING::from(exe.as_os_str());
        link.SetPath(&target)?;
        link.SetWorkingDirectory(&HSTRING::from(exe.parent().ok_or("安装路径无效")?.as_os_str()))?;
        link.SetIconLocation(&target, 0)?;
        link.SetDescription(w!("Rust 桌面整理器"))?;
        let stream = SHCreateMemStream(None).ok_or("无法创建快捷方式")?;
        link.cast::<IPersistStream>()?.Save(&stream, true)?;
        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        if !(1..=1024 * 1024).contains(&size) { return Err("快捷方式大小异常".into()); }
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut data = vec![0u8; size as usize];
        let mut read = 0;
        stream.Read(data.as_mut_ptr().cast(), size as u32, Some(&mut read)).ok()?;
        if u64::from(read) != size { return Err("快捷方式内容不完整".into()); }
        data
    };
    let mut file = match File::create_new(&dest) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if let Err(e) = file.write_all(&data) {
        drop(file);
        let _ = std::fs::remove_file(dest);
        return Err(e.into());
    }
    Ok(true)
}
