use crate::{file_ops::Row, model::valid_path, AppResult};
use std::{path::{Path, PathBuf}, ptr};
use windows::{
    core::{w, Interface, GUID, HSTRING, PCWSTR, PWSTR, Result as WinResult},
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{CoCreateInstance, CoTaskMemFree, IBindCtx, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ},
        UI::{Shell::{Common::{COMDLG_FILTERSPEC, ITEMIDLIST}, *}, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

pub struct Pidl(pub *mut ITEMIDLIST);

impl Pidl {
    pub fn parse(path: &str) -> WinResult<Self> {
        let mut pidl = ptr::null_mut();
        unsafe { SHParseDisplayName(&HSTRING::from(path), None::<&IBindCtx>, &mut pidl, 0, None)?; }
        Ok(Self(pidl))
    }
}

impl Drop for Pidl {
    fn drop(&mut self) { unsafe { CoTaskMemFree(Some(self.0.cast())); } }
}

pub(crate) fn take(value: PWSTR) -> String {
    unsafe {
        let text = value.to_string().unwrap_or_default();
        CoTaskMemFree(Some(value.0.cast()));
        text
    }
}

pub fn known(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().map(take).map(PathBuf::from) }
}

pub fn desktops() -> Vec<PathBuf> {
    [known(&FOLDERID_Desktop), known(&FOLDERID_PublicDesktop)].into_iter().flatten().collect()
}

pub fn apps() -> Vec<Row> {
    let mut folders: Vec<_> = [known(&FOLDERID_Programs), known(&FOLDERID_CommonPrograms)].into_iter().flatten().collect();
    let mut apps = Vec::new();
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|f| f.is_dir()) {
                folders.push(path);
            } else if path.extension().and_then(|e| e.to_str()).is_some_and(|s| ["lnk", "url", "exe"].contains(&s.to_lowercase().as_str())) {
                if let Some(path) = path.to_str() { apps.push(Row::read(path)); }
            }
        }
    }
    apps
}

pub fn link_target(path: &str) -> Option<String> {
    if !path.to_ascii_lowercase().ends_with(".lnk") { return None; }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut text = vec![0; 32768];
        link.GetPath(&mut text, ptr::null_mut(), SLGP_RAWPATH.0 as u32).ok()?;
        let len = text.iter().position(|&x| x == 0).unwrap_or(text.len());
        Some(String::from_utf16_lossy(&text[..len]))
    }
}

// 只读取系统“最近使用”目录的已有链接，不解析网络共享、不触发 Shell 快捷方式修复。
pub fn recent_documents() -> Vec<Row> {
    let Some(dir) = known(&FOLDERID_Recent) else { return vec![] };
    let Ok(files) = std::fs::read_dir(dir) else { return vec![] };
    let mut links: Vec<_> = files.flatten().filter_map(|f| {
        let path = f.path();
        if !path.extension()?.eq_ignore_ascii_case("lnk") { return None; }
        Some((f.metadata().ok()?.modified().ok()?, path))
    }).collect();
    links.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    let mut seen = std::collections::HashSet::new();
    links.into_iter().take(150).filter_map(|(_, link)| {
        let path = link_target(link.to_str()?)?;
        if !crate::gadgets::local(&path) || !seen.insert(crate::model::key(&path)) { return None; }
        let row = Row::read(&path);
        (!row.is_dir && !row.missing && !row.inaccessible).then_some(row)
    }).take(50).collect()
}

pub fn open(owner: HWND, path: &str) -> AppResult {
    if !valid_path(path) || !Path::new(path).try_exists()? { return Err(format!("文件不可访问，请重新定位\n{path}").into()); }
    let result = unsafe { ShellExecuteW(Some(owner), PCWSTR::null(), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    if result.0 as isize <= 32 { return Err(format!("没有可用的打开方式或访问被拒绝\n{path}").into()); }
    Ok(())
}

pub fn location(path: &str) -> AppResult {
    let pidl = Pidl::parse(path)?;
    unsafe { SHOpenFolderAndSelectItems(pidl.0, None, 0)?; }
    Ok(())
}

pub fn properties(owner: HWND, path: &str) -> AppResult {
    unsafe { SHObjectProperties(Some(owner), SHOP_FILEPATH, &HSTRING::from(path), PCWSTR::null()).ok()?; }
    Ok(())
}

pub fn item_path(item: &IShellItem) -> WinResult<String> {
    unsafe { item.GetDisplayName(SIGDN_FILESYSPATH).map(take) }
}

pub fn paths(array: &IShellItemArray) -> WinResult<Vec<String>> {
    unsafe { (0..array.GetCount()?).map(|i| item_path(&array.GetItemAt(i)?)).collect() }
}

pub fn pick(owner: HWND, title: &str, folders: bool, multi: bool) -> WinResult<Vec<String>> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut opts = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_NODEREFERENCELINKS;
        if folders { opts |= FOS_PICKFOLDERS; } else { opts |= FOS_FILEMUSTEXIST; }
        if multi { opts |= FOS_ALLOWMULTISELECT; }
        dialog.SetOptions(opts)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        if let Err(err) = dialog.Show(Some(owner)) {
            if err.code() == ERROR_CANCELLED.to_hresult() { return Ok(Vec::new()); }
            return Err(err);
        }
        paths(&dialog.GetResults()?)
    }
}

pub fn save_as(owner: HWND, name: &str) -> WinResult<Option<PathBuf>> {
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_OVERWRITEPROMPT | FOS_NOCHANGEDIR | FOS_FORCEFILESYSTEM)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("JSON 文件"), pszSpec: w!("*.json") }])?;
        dialog.SetDefaultExtension(w!("json"))?;
        dialog.SetFileName(&HSTRING::from(name))?;
        if let Err(err) = dialog.Show(Some(owner)) {
            if err.code() == ERROR_CANCELLED.to_hresult() { return Ok(None); }
            return Err(err);
        }
        Ok(Some(PathBuf::from(item_path(&dialog.GetResult()?)?)))
    }
}

#[derive(Default)]
pub struct Watches(Vec<(u32, Pidl)>);

impl Watches {
    pub fn reset(&mut self, hwnd: HWND, dirs: &[(String, u32)]) {
        self.clear();
        for (dir, message) in dirs {
            let Ok(pidl) = Pidl::parse(dir) else { continue };
            let entry = SHChangeNotifyEntry { pidl: pidl.0, fRecursive: false.into() };
            let flags = SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery;
            let events = SHCNE_CREATE | SHCNE_DELETE | SHCNE_RENAMEITEM | SHCNE_RENAMEFOLDER | SHCNE_MKDIR | SHCNE_RMDIR | SHCNE_UPDATEITEM | SHCNE_UPDATEDIR;
            let id = unsafe { SHChangeNotifyRegister(hwnd, flags, events.0 as i32, *message, 1, &entry) };
            if id != 0 { self.0.push((id, pidl)); }
        }
    }

    fn clear(&mut self) {
        for (id, _path) in self.0.drain(..) { unsafe { let _ = SHChangeNotifyDeregister(id); } }
    }
}

impl Drop for Watches {
    fn drop(&mut self) { self.clear(); }
}
