use crate::{shell::Pidl, AppResult};
use std::{cell::RefCell, mem::size_of, path::Path, ptr};
use windows::{
    core::{HSTRING, Interface, PCSTR, PCWSTR, PSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT}, Shell::*, WindowsAndMessaging::*},
    },
};

// 低位编号留给整理器的子菜单。Shell 返回的命令号必须减去起始值才能作为动词序号。
const FIRST: u32 = 0x1000;
const LAST: u32 = 0x7fff;

pub struct ShellMenu {
    context: IContextMenu,
    _folder: IShellFolder,
    items: Vec<Pidl>,
    directory: HSTRING,
}

#[derive(Clone)]
struct Handler {
    hwnd: HWND,
    v2: Option<IContextMenu2>,
    v3: Option<IContextMenu3>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

// 菜单绘制与动态子菜单必须在窗口过程里同步处理，不能把临时指针放进普通事件队列。
pub fn message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    if matches!(msg, WM_DRAWITEM | WM_MEASUREITEM) && w.0 != 0 { return None; }
    let handler = ACTIVE.with(|slot| slot.borrow().as_ref().filter(|h| h.hwnd == hwnd).cloned())?;
    unsafe {
        let mut result = LRESULT(0);
        if let Some(v3) = handler.v3 {
            if v3.HandleMenuMsg2(msg, w, l, Some(&mut result)).is_ok() { return Some(result); }
        }
        if msg != WM_MENUCHAR {
            handler.v2?.HandleMenuMsg(msg, w, l).ok()?;
            return Some(LRESULT(0));
        }
    }
    None
}

struct ActiveGuard(Option<Handler>);

impl Drop for ActiveGuard {
    fn drop(&mut self) { ACTIVE.with(|slot| slot.replace(self.0.take())); }
}

pub enum Choice {
    Cancel,
    Organizer(usize),
    File(&'static str),
    Executed,
}

impl ShellMenu {
    pub fn populate(hwnd: HWND, menu: HMENU, paths: &[String]) -> AppResult<Self> {
        let parent = paths.first().and_then(|s| Path::new(s).parent()).ok_or("路径没有父目录")?;
        if paths.iter().any(|s| Path::new(s).parent() != Some(parent)) {
            return Err("跨目录多选使用分区菜单".into());
        }
        let items: Vec<_> = paths.iter().map(|s| Pidl::parse(s)).collect::<windows::core::Result<_>>()?;
        unsafe {
            let folder: IShellFolder = SHBindToParent(items[0].0, None)?;
            let children: Vec<_> = items.iter().map(|pidl| ILFindLastID(pidl.0).cast_const()).collect();
            if children.iter().any(|p| p.is_null()) { return Err("无法识别所选项目".into()); }
            let context: IContextMenu = folder.GetUIObjectOf(hwnd, &children, None)?;
            let mut flags = CMF_ITEMMENU;
            if paths.len() == 1 { flags |= CMF_CANRENAME; }
            if GetKeyState(VK_SHIFT.0 as i32) < 0 { flags |= CMF_EXTENDEDVERBS; }
            context.QueryContextMenu(menu, 0, FIRST, LAST, flags).ok()?;
            if GetMenuItemCount(Some(menu)) <= 0 { return Err("系统菜单为空".into()); }
            Ok(Self { context, _folder: folder, items, directory: HSTRING::from(parent.as_os_str()) })
        }
    }

    fn verb(&self, offset: usize) -> String {
        unsafe {
            let mut wide = [0u16; 260];
            let output = PSTR(wide.as_mut_ptr().cast());
            if self.context.GetCommandString(offset, GCS_VERBW, None, output, wide.len() as u32).is_ok() && wide[0] != 0 {
                let n = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
                return String::from_utf16_lossy(&wide[..n]).to_ascii_lowercase();
            }
            let mut ansi = [0u8; 260];
            if self.context.GetCommandString(offset, GCS_VERBA, None, PSTR(ansi.as_mut_ptr()), ansi.len() as u32).is_ok() {
                let n = ansi.iter().position(|&c| c == 0).unwrap_or(ansi.len());
                return String::from_utf8_lossy(&ansi[..n]).to_ascii_lowercase();
            }
        }
        String::new()
    }

    pub fn choose(&self, hwnd: HWND, menu: HMENU, pt: POINT) -> AppResult<Choice> {
        let handler = Handler { hwnd, v2: self.context.cast().ok(), v3: self.context.cast().ok() };
        let guard = ActiveGuard(ACTIVE.with(|slot| slot.replace(Some(handler))));
        unsafe {
            let _ = SetForegroundWindow(hwnd);
            let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, hwnd, None).0 as u32;
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            drop(guard);
            if id == 0 || id > LAST { return Ok(Choice::Cancel); }
            if id < FIRST { return Ok(Choice::Organizer((id - 1) as usize)); }
            let offset = (id - FIRST) as usize;
            // 保留文件操作预览、恢复副本、剪切跟踪及引用更新。第三方扩展由 Shell 执行。
            match self.verb(offset).as_str() {
                "delete" => return Ok(Choice::File("delete")),
                "rename" => return Ok(Choice::File("rename")),
                "copy" => return Ok(Choice::File("copy")),
                "cut" => return Ok(Choice::File("cut")),
                "open" if self.items.len() == 1 => return Ok(Choice::File("open")),
                _ => {}
            }
            let mut flags = SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE;
            if GetKeyState(VK_CONTROL.0 as i32) < 0 { flags |= CMIC_MASK_CONTROL_DOWN; }
            if GetKeyState(VK_SHIFT.0 as i32) < 0 { flags |= CMIC_MASK_SHIFT_DOWN; }
            let invoke = CMINVOKECOMMANDINFOEX {
                cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32, fMask: flags, hwnd,
                lpVerb: PCSTR(offset as *const u8), lpVerbW: PCWSTR(offset as *const u16),
                lpDirectoryW: PCWSTR(self.directory.as_ptr()), nShow: SW_SHOWNORMAL.0, ptInvoke: pt, ..Default::default()
            };
            self.context.InvokeCommand(ptr::from_ref(&invoke).cast())?;
            Ok(Choice::Executed)
        }
    }
}
