#![windows_subsystem = "windows"]

#[path = "../src/installation.rs"]
mod installation;

use installation::{APP_ID, CHANNEL};
use semver::Version;
use std::{
    cell::RefCell,
    env, fs, io::{self, Write}, mem::size_of,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Child, Command},
};
use velopack::locator::{auto_locate_app_manifest, LocationContext};
use windows::{
    core::{w, Error, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ},
        System::{
            Com::{CoCreateGuid, CoCreateInstance, CoTaskMemFree, IBindCtx, CLSCTX_INPROC_SERVER},
            LibraryLoader::GetModuleHandleW,
            Ole::{OleInitialize, OleUninitialize},
            Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ},
            Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
        },
        UI::{
            Controls::{CheckDlgButton, InitCommonControlsEx, IsDlgButtonChecked, BST_CHECKED, ICC_PROGRESS_CLASS, INITCOMMONCONTROLSEX, PBM_SETMARQUEE},
            Input::KeyboardAndMouse::EnableWindow,
            Shell::{FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
                FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH},
            WindowsAndMessaging::*,
        },
    },
};

type AppResult<T = ()> = Result<T, Box<dyn std::error::Error>>;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const SETUP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/setup.bin"));
const EXE: &str = r"current\desktop-organizer.exe";
const UNINSTALL: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\RustDesktopOrganizer.App");
const CAPTION: PCWSTR = w!("Rust 桌面整理器");
const LOCATION: i32 = 103;
const BROWSE: i32 = 104;
const DESKTOP: i32 = 105;
const LAUNCH: i32 = 106;
const STATUS: i32 = 107;
const PROGRESS: i32 = 108;

// Velopack 的静默安装会替换已有目录。新安装只允许独立空目录，升级只调用原目录的 Update.exe。
fn registered_root() -> AppResult<Option<PathBuf>> {
    let mut buf = vec![0u16; 32768];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, UNINSTALL, w!("InstallLocation"), RRF_RT_REG_SZ, None,
        Some(buf.as_mut_ptr().cast()), Some(&mut size)) };
    if status == ERROR_FILE_NOT_FOUND { return Ok(None); }
    status.ok()?;
    let dir = PathBuf::from(String::from_utf16(&buf[..(size as usize / 2).saturating_sub(1)])?);
    if !dir.is_absolute() { return Err("安装记录中的目录无效。请先在 Windows 设置中卸载旧版。".into()); }
    Ok(Some(dir))
}

fn installed_version(root: &Path) -> AppResult<Version> {
    let app = auto_locate_app_manifest(LocationContext::FromSpecifiedRootDir(root.to_owned(), None))
        .map_err(|_| "无法读取原安装。请先在 Windows 设置中卸载旧版，再重新安装。")?;
    let exe = root.join(EXE);
    if app.get_is_portable() || app.get_manifest_id() != APP_ID || app.get_manifest_channel() != CHANNEL ||
        app.get_main_exe_path() != exe || !exe.is_file() || !app.get_update_path().is_file() {
        return Err("原安装与当前版本不匹配，已停止安装。".into());
    }
    Ok(app.get_manifest_version())
}

fn find_installation() -> AppResult<(PathBuf, Option<Version>)> {
    let registered = registered_root()?;
    let root = match &registered {
        Some(path) => path.clone(),
        None => velopack::known_path::get_local_app_data()?.join(APP_ID),
    };
    let existing = if registered.is_some() || root.join(r"current\sq.version").is_file() {
        Some(installed_version(&root)?)
    } else { None };
    Ok((root, existing))
}

fn prepare_directory(root: &Path) -> AppResult {
    let parent = root.parent().ok_or("请选择本地磁盘的文件夹")?;
    let drive = root.ancestors().last().ok_or("无法识别磁盘")?;
    if !root.is_absolute() || !root.file_name().is_some_and(|v| v.eq_ignore_ascii_case(APP_ID)) ||
        unsafe { GetDriveTypeW(&HSTRING::from(drive.as_os_str())) } != 3 {
        return Err("请选择本地固定磁盘的文件夹。".into());
    }
    if root.as_os_str().len() > 180 { return Err("安装路径太长，请选择层级更浅的文件夹。".into()); }
    if !parent.is_dir() { return Err("找不到上级文件夹，请重新选择。".into()); }
    match fs::create_dir(root) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err("无法创建安装目录。请选择当前用户可以写入的文件夹。".into()),
    }
    let info = root.symlink_metadata()?;
    if !info.is_dir() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || fs::read_dir(root)?.next().is_some() {
        return Err("安装目录不是空文件夹。请更改位置，已有内容会保留。".into());
    }
    Ok(())
}

fn browse(hwnd: HWND, current: &Path) -> AppResult<Option<PathBuf>> {
    unsafe {
        let picker: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        picker.SetTitle(w!("选择安装位置 · 将自动创建 RustDesktopOrganizer.App 文件夹"))?;
        picker.SetOptions(picker.GetOptions()? | FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)?;
        if let Some(parent) = current.parent() {
            if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(parent.as_os_str()), None::<&IBindCtx>) {
                let _ = picker.SetFolder(&folder);
            }
        }
        if let Err(e) = picker.Show(Some(hwnd)) {
            if e.code() == ERROR_CANCELLED.to_hresult() { return Ok(None); }
            return Err(e.into());
        }
        let name = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        let mut path = PathBuf::from(text?);
        if !path.file_name().is_some_and(|v| v.eq_ignore_ascii_case(APP_ID)) { path.push(APP_ID); }
        Ok(Some(path))
    }
}

fn require_app_closed() -> AppResult {
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!(r"Local\RustDesktopOrganizer.Desktop.3")) } {
        Ok(handle) => { unsafe { let _ = CloseHandle(handle); } }
        Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    Err("请先右键单击系统托盘中的桌面整理器，选择「退出」，再继续安装。".into())
}

struct Payload {
    path: PathBuf,
    lock: Option<fs::File>,
}

impl Payload {
    fn extract(upgrade: bool) -> AppResult<Self> {
        let (name, data) = if upgrade {
            let size: usize = option_env!("ORGANIZER_PACKAGE_SIZE").unwrap_or("0").parse()?;
            if size == 0 || size >= SETUP.len() { return Err("安装包不完整，请重新下载。".into()); }
            (format!("{APP_ID}-{VERSION}-{CHANNEL}-full.nupkg"), &SETUP[SETUP.len() - size..])
        } else {
            ("Setup.exe".to_owned(), SETUP)
        };
        let folder = env::temp_dir().join(format!("Organizer-{:?}", unsafe { CoCreateGuid()? }));
        fs::create_dir(&folder)?;
        let mut result = Self { path: folder.join(name), lock: None };
        let mut file = fs::File::create_new(&result.path)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        // 子进程读取期间禁止覆写或删除临时文件。
        result.lock = Some(fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(&result.path)?);
        if fs::read(&result.path)? != data { return Err("安装文件写入不完整，请重试。".into()); }
        Ok(result)
    }
}

impl Drop for Payload {
    fn drop(&mut self) {
        drop(self.lock.take());
        let _ = fs::remove_file(&self.path);
        if let Some(folder) = self.path.parent() { let _ = fs::remove_dir(folder); }
    }
}

struct Running {
    child: Child,
    _payload: Payload,
}

struct Wizard {
    root: PathBuf,
    previous: Option<Version>,
    running: Option<Running>,
    headline: HFONT,
}

impl Drop for Wizard {
    fn drop(&mut self) {
        if !self.headline.is_invalid() { unsafe { let _ = DeleteObject(self.headline.into()); } }
    }
}

fn message(hwnd: Option<HWND>, text: &str) {
    unsafe { MessageBoxW(hwnd, &HSTRING::from(text), CAPTION, MB_OK | MB_ICONWARNING); }
}

fn text(hwnd: HWND, id: i32, value: &str) {
    unsafe { let _ = SetDlgItemTextW(hwnd, id, &HSTRING::from(value)); }
}

fn enable(hwnd: HWND, id: i32, value: bool) {
    unsafe { if let Ok(control) = GetDlgItem(Some(hwnd), id) { let _ = EnableWindow(control, value); } }
}

fn checked(hwnd: HWND, id: i32) -> bool {
    unsafe { IsDlgButtonChecked(hwnd, id) == BST_CHECKED.0 }
}

impl Wizard {
    fn current(&self) -> bool {
        self.previous.as_ref().is_some_and(|v| v.to_string() == VERSION)
    }

    fn init(&mut self, hwnd: HWND) -> AppResult {
        unsafe {
            let base = SendDlgItemMessageW(hwnd, 101, WM_GETFONT, WPARAM(0), LPARAM(0));
            let mut style = LOGFONTW::default();
            if GetObjectW(HGDIOBJ(base.0 as _), size_of::<LOGFONTW>() as i32, Some((&mut style as *mut LOGFONTW).cast())) != 0 {
                style.lfHeight = style.lfHeight * 3 / 2;
                style.lfWeight = 600;
                self.headline = CreateFontIndirectW(&style);
                if !self.headline.is_invalid() {
                    SendDlgItemMessageW(hwnd, 101, WM_SETFONT, WPARAM(self.headline.0 as usize), LPARAM(1));
                }
            }
            let icon = SendDlgItemMessageW(hwnd, 100, STM_GETICON, WPARAM(0), LPARAM(0));
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(icon.0)));
            CheckDlgButton(hwnd, LAUNCH, BST_CHECKED)?;
        }
        text(hwnd, LOCATION, &self.root.to_string_lossy());
        let subtitle = match &self.previous {
            Some(version) if !self.current() => format!("v{version}  →  v{VERSION}     ·     Windows x64"),
            _ => format!("v{VERSION}     ·     Windows x64"),
        };
        text(hwnd, 102, &subtitle);
        if self.previous.is_some() {
            enable(hwnd, BROWSE, false);
            text(hwnd, IDOK.0, if self.current() { "完成" } else { "更新" });
        }
        let exists = installation::desktop_shortcut().is_ok_and(|link| link.exists());
        if exists {
            text(hwnd, DESKTOP, "保留已有桌面快捷方式");
            enable(hwnd, DESKTOP, false);
        }
        if exists || self.previous.is_none() { unsafe { CheckDlgButton(hwnd, DESKTOP, BST_CHECKED)?; } }
        self.hint(hwnd);
        Ok(())
    }

    fn hint(&self, hwnd: HWND) {
        let hint = if self.current() {
            "已安装此版本。可以补建桌面快捷方式，无需重复安装。"
        } else if self.previous.is_some() {
            "更新会保留安装位置和个人设置。更换位置需先卸载。"
        } else {
            "只为当前用户安装，并添加到开始菜单。缺少运行库时需要联网。"
        };
        text(hwnd, STATUS, hint);
    }

    fn busy(&self, hwnd: HWND, busy: bool) {
        for id in [IDOK.0, IDCANCEL.0, LAUNCH] { enable(hwnd, id, !busy); }
        enable(hwnd, BROWSE, !busy && self.previous.is_none());
        enable(hwnd, DESKTOP, !busy && !installation::desktop_shortcut().is_ok_and(|p| p.exists()));
        unsafe {
            if let Ok(bar) = GetDlgItem(Some(hwnd), PROGRESS) {
                let _ = ShowWindow(bar, if busy { SW_SHOW } else { SW_HIDE });
                SendMessageW(bar, PBM_SETMARQUEE, Some(WPARAM(busy as usize)), Some(LPARAM(28)));
            }
        }
        if busy { text(hwnd, STATUS, "正在安装，请稍候…"); } else { self.hint(hwnd); }
    }

    fn start(&mut self, hwnd: HWND) -> AppResult {
        let (detected, previous) = find_installation()?;
        if previous != self.previous || previous.is_some() && detected != self.root {
            return Err("安装状态已变化，请关闭并重新打开安装向导。".into());
        }
        if self.current() { return self.finish(hwnd); }
        require_app_closed()?;
        let upgrade = previous.is_some();
        let payload = Payload::extract(upgrade)?;
        let mut command = if upgrade {
            let mut cmd = Command::new(self.root.join("Update.exe"));
            cmd.args(["apply", "--norestart", "--package"]).arg(&payload.path);
            cmd
        } else {
            prepare_directory(&self.root)?;
            let mut cmd = Command::new(&payload.path);
            cmd.args(["--silent", "--installto"]).arg(&self.root);
            cmd
        };
        if unsafe { SetTimer(Some(hwnd), 1, 150, None) } == 0 { return Err(Error::from_thread().into()); }
        let child = match command.current_dir(payload.path.parent().unwrap()).spawn() {
            Ok(child) => child,
            Err(e) => {
                unsafe { let _ = KillTimer(Some(hwnd), 1); }
                return Err(e.into());
            }
        };
        self.running = Some(Running { child, _payload: payload });
        self.busy(hwnd, true);
        Ok(())
    }

    fn poll(&mut self, hwnd: HWND) -> AppResult {
        let Some(running) = &mut self.running else { return Ok(()) };
        let status = match running.child.try_wait() {
            Ok(None) => return Ok(()),
            result => result,
        };
        unsafe { let _ = KillTimer(Some(hwnd), 1); }
        self.running = None;
        self.busy(hwnd, false);
        if !status?.is_some_and(|exit| exit.success()) {
            return Err("安装未完成，请检查目录权限、可用空间和网络连接后重试。".into());
        }
        if registered_root()?.as_ref() != Some(&self.root) {
            return Err("安装尚未完成。请确认 WebView2 和 Visual C++ x64 运行库已安装，再重试。".into());
        }
        self.finish(hwnd)
    }

    fn finish(&self, hwnd: HWND) -> AppResult {
        if installed_version(&self.root)?.to_string() != VERSION {
            return Err("安装后的版本与预期不符，请重新打开安装向导。".into());
        }
        let exe = self.root.join(EXE);
        if checked(hwnd, DESKTOP) {
            if let Err(e) = installation::create_desktop_shortcut(&exe) {
                message(Some(hwnd), &format!("程序已安装，未能创建桌面快捷方式。可在「设置 → 版本与更新」重试。\n{e}"));
            }
        }
        if checked(hwnd, LAUNCH) {
            if let Err(e) = Command::new(&exe).current_dir(self.root.join("current")).arg("--settings").spawn() {
                message(Some(hwnd), &format!("安装已完成，请从开始菜单打开桌面整理器。\n{e}"));
            }
        } else if !self.current() {
            unsafe { MessageBoxW(Some(hwnd), w!("安装完成。可从开始菜单打开桌面整理器。"), CAPTION, MB_OK | MB_ICONINFORMATION); }
        }
        unsafe { EndDialog(hwnd, 0)?; }
        Ok(())
    }

    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM) -> AppResult<isize> {
        match msg {
            WM_INITDIALOG => self.init(hwnd)?,
            WM_TIMER if wp.0 == 1 => self.poll(hwnd)?,
            WM_COMMAND | WM_CLOSE if self.running.is_some() => {}
            WM_CLOSE => unsafe { EndDialog(hwnd, 2)?; },
            WM_COMMAND => match (wp.0 & 0xffff) as i32 {
                BROWSE if self.previous.is_none() => if let Some(root) = browse(hwnd, &self.root)? {
                    self.root = root;
                    text(hwnd, LOCATION, &self.root.to_string_lossy());
                },
                id if id == IDOK.0 => self.start(hwnd)?,
                id if id == IDCANCEL.0 => unsafe { EndDialog(hwnd, 2)?; },
                _ => return Ok(0),
            },
            _ => return Ok(0),
        }
        Ok(1)
    }
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if msg == WM_INITDIALOG { SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp.0); }
    if !matches!(msg, WM_INITDIALOG | WM_COMMAND | WM_CLOSE | WM_TIMER) { return 0; }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Wizard>;
    // DialogBoxParamW 返回前状态始终有效。文件选择器和消息框可能嵌套派发窗口消息。
    let Some(state) = ptr.as_ref() else { return 0 };
    let Ok(mut state) = state.try_borrow_mut() else { return 1 };
    match state.handle(hwnd, msg, wp) {
        Ok(result) => result,
        Err(e) => {
            message(Some(hwnd), &e.to_string());
            if msg == WM_INITDIALOG { let _ = EndDialog(hwnd, 1); }
            1
        }
    }
}

fn show() -> AppResult<isize> {
    if SETUP.is_empty() { return Err("此程序未包含安装包，请使用 packaging/Pack.ps1 打包。".into()); }
    let (root, previous) = find_installation()?;
    let version = Version::parse(VERSION)?;
    if previous.as_ref().is_some_and(|v| v > &version) { return Err("已安装更高版本，无需再次安装。".into()); }
    let state = RefCell::new(Wizard { root, previous, running: None, headline: HFONT::default() });
    unsafe {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_PROGRESS_CLASS }).ok()?;
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let code = DialogBoxParamW(Some(instance), PCWSTR(101usize as _), None, Some(dialog), LPARAM(&state as *const _ as isize));
        if code == -1 { return Err(Error::from_thread().into()); }
        Ok(code)
    }
}

fn run() -> AppResult<isize> {
    unsafe {
        let mutex = CreateMutexW(None, false, w!(r"Local\RustDesktopOrganizer.Setup"))?;
        let active = GetLastError() == ERROR_ALREADY_EXISTS;
        if active {
            let _ = CloseHandle(mutex);
            return Err("安装向导已打开。".into());
        }
        OleInitialize(None)?;
        let result = show();
        OleUninitialize();
        let _ = CloseHandle(mutex);
        result
    }
}

fn main() {
    match run() {
        Ok(code) => std::process::exit(code as i32),
        Err(e) => {
            message(None, &e.to_string());
            std::process::exit(1);
        }
    }
}
