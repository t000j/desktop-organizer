use std::{env, io};
use windows::{
    core::{w, PCWSTR},
    Win32::{Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS}, System::Registry::*, UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST}},
};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: PCWSTR = w!("RustDesktopOrganizer");
const VERB: PCWSTR = w!(r"Software\Classes\AllFilesystemObjects\shell\RustDesktopOrganizer");
const COMMAND: PCWSTR = w!(r"Software\Classes\AllFilesystemObjects\shell\RustDesktopOrganizer\command");

fn set(path: PCWSTR, name: PCWSTR, value: Option<&str>) -> io::Result<()> {
    let mut handle = HKEY::default();
    unsafe {
        RegCreateKeyExW(HKEY_CURRENT_USER, path, None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut handle, None)
            .ok().map_err(io::Error::other)?;
        let status = if let Some(text) = value {
            let bytes: Vec<_> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            RegSetValueExW(handle, name, None, REG_SZ, Some(&bytes))
        } else { RegDeleteValueW(handle, name) };
        let _ = RegCloseKey(handle);
        if status == ERROR_SUCCESS || (value.is_none() && status == ERROR_FILE_NOT_FOUND) { Ok(()) } else {
            Err(io::Error::from_raw_os_error(status.0 as i32))
        }
    }
}

fn query(path: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut value = vec![0u16; 32768];
    let mut len = (value.len() * 2) as u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, path, name, RRF_RT_REG_SZ, None, Some(value.as_mut_ptr().cast()), Some(&mut len)).ok().ok()?;
    }
    Some(String::from_utf16_lossy(&value[..(len as usize / 2).saturating_sub(1)]))
}

pub fn current() -> (bool, bool) {
    let Ok(exe) = env::current_exe() else { return (false, false) };
    let quoted = format!("\"{}\"", exe.display());
    (query(RUN, VALUE).as_deref() == Some(quoted.as_str()), query(COMMAND, PCWSTR::null()) == Some(format!("{quoted} --send \"%1\"")))
}

// 只清除仍指向当前安装的入口，保留便携版、其他安装和用户的数据。
pub fn remove_owned_entries() {
    let (autorun, menu) = current();
    if autorun { let _ = startup(false); }
    if menu { let _ = explorer(false); }
    if has_widget_menu() { let _ = widget_menu(false); }
}

pub fn startup(enabled: bool) -> io::Result<()> {
    let path = format!("\"{}\"", env::current_exe()?.display());
    set(RUN, VALUE, enabled.then_some(path.as_str()))
}

pub fn explorer(enabled: bool) -> io::Result<()> {
    let exe = env::current_exe()?;
    if enabled {
        set(VERB, PCWSTR::null(), Some("发送到桌面分区…"))?;
        set(VERB, w!("Icon"), Some(&format!("\"{}\",0", exe.display())))?;
        set(VERB, w!("MultiSelectModel"), Some("Document"))?;
        set(COMMAND, PCWSTR::null(), Some(&format!("\"{}\" --send \"%1\"", exe.display())))?;
    } else {
        let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, VERB) };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND { return Err(io::Error::from_raw_os_error(status.0 as i32)); }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); }
    Ok(())
}

const WIDGET: PCWSTR = w!(r"Software\Classes\DesktopBackground\Shell\RustDesktopOrganizerWidgets");
const WIDGET_COMMAND: PCWSTR = w!(r"Software\Classes\DesktopBackground\Shell\RustDesktopOrganizerWidgets\command");

pub fn has_widget_menu() -> bool {
    let Ok(exe) = env::current_exe() else { return false };
    query(WIDGET_COMMAND, PCWSTR::null()) == Some(format!("\"{}\" --widgets", exe.display()))
}

pub fn widget_menu(enabled: bool) -> io::Result<()> {
    if enabled {
        let exe = env::current_exe()?;
        let install = || -> io::Result<()> {
            set(WIDGET, PCWSTR::null(), Some("添加桌面组件…"))?;
            set(WIDGET, w!("Icon"), Some(&format!("\"{}\",0", exe.display())))?;
            set(WIDGET_COMMAND, PCWSTR::null(), Some(&format!("\"{}\" --widgets", exe.display())))
        };
        if let Err(e) = install() { let _ = widget_menu(false); return Err(e); }
    } else {
        let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, WIDGET) };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND { return Err(io::Error::from_raw_os_error(status.0 as i32)); }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); }
    Ok(())
}
