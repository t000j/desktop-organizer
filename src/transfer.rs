use crate::{desktop, model::PanelConfig, renderer::Renderer, shell, window::{self, emit, Event}, AppResult};
use std::{cell::{Cell, RefCell}, collections::HashMap, mem::ManuallyDrop, ptr};
use windows::{
    core::{implement, w, BOOL, HRESULT, Ref, Result as WinResult},
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, POINT, POINTL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK},
        System::{
            Com::{IBindCtx, IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL},
            DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
            Ole::*,
            SystemServices::{MK_CONTROL, MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::{Shell::{BHID_DataObject, CFSTR_PREFERREDDROPEFFECT, IShellItemArray, SHCreateShellItemArrayFromDataObject, SHCreateShellItemArrayFromIDLists},
            HiDpi::GetDpiForWindow, WindowsAndMessaging::{DestroyWindow, GetCursorPos, GetWindowRect}},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination { Reference, Folder, Launcher }

thread_local! {
    static DRAG: RefCell<Option<(String, Vec<String>, bool)>> = const { RefCell::new(None) };
    static SITES: RefCell<HashMap<usize, (String, Destination)>> = RefCell::new(HashMap::new());
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

pub fn busy(value: bool) { BUSY.with(|v| v.set(value)); }

pub fn configure(hwnd: HWND, panel: Option<&PanelConfig>) {
    SITES.with(|sites| {
        let mut sites = sites.borrow_mut();
        let key = hwnd.0 as usize;
        sites.remove(&key);
        let Some(panel) = panel else { return };
        let dest = match panel.widget.as_deref() {
            Some("launcher") => Destination::Launcher,
            Some(_) => return,
            None if panel.real_folder.is_some() => Destination::Folder,
            None => Destination::Reference,
        };
        sites.insert(key, (panel.id.clone(), dest));
    });
}

struct Tip(HWND, &'static str);

impl Drop for Tip {
    fn drop(&mut self) { if !self.0.is_invalid() { unsafe { let _ = DestroyWindow(self.0); } } }
}

impl Tip {
    fn show(parent: HWND, text: &'static str) -> AppResult<Self> {
        let mut rect = Default::default();
        let dpi = unsafe { GetWindowRect(parent, &mut rect)?; GetDpiForWindow(parent) }.max(96);
        let tip = Self(window::create_guide()?, text);
        Renderer::new()?.drop_hint(tip.0, rect, dpi, text)?;
        window::show(tip.0, true, false);
        Ok(tip)
    }
}

fn object(paths: &[String]) -> WinResult<IDataObject> {
    let pidls = paths.iter().map(|v| shell::Pidl::parse(v)).collect::<WinResult<Vec<_>>>()?;
    let pointers: Vec<_> = pidls.iter().map(|p| p.0.cast_const()).collect();
    unsafe { SHCreateShellItemArrayFromIDLists(&pointers)?.BindToHandler(None::<&IBindCtx>, &BHID_DataObject) }
}

fn files(data: &IDataObject) -> WinResult<Vec<String>> {
    let array: IShellItemArray = unsafe { SHCreateShellItemArrayFromDataObject(data)? };
    shell::paths(&array)
}

fn effect_format() -> FORMATETC {
    FORMATETC {
        cfFormat: unsafe { RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) } as u16,
        dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32, ..Default::default()
    }
}

pub fn copy(paths: &[String], cut: bool) -> AppResult<IDataObject> {
    let data = object(paths)?;
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, 4)?;
        let bits = GlobalLock(memory).cast::<u32>();
        if bits.is_null() {
            let _ = GlobalFree(Some(memory));
            return Err("无法写入剪贴板".into());
        }
        ptr::write_unaligned(bits, if cut { DROPEFFECT_MOVE.0 } else { DROPEFFECT_COPY.0 });
        let _ = GlobalUnlock(memory);
        let mut medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: memory }, pUnkForRelease: ManuallyDrop::new(None),
        };
        if let Err(e) = data.SetData(&effect_format(), &medium, true) {
            ReleaseStgMedium(&mut medium);
            return Err(e.into());
        }
        OleSetClipboard(&data)?;
    }
    Ok(data)
}

pub fn paste() -> AppResult<(Vec<String>, bool)> {
    unsafe {
        let obj = OleGetClipboard()?;
        let paths = files(&obj)?;
        let mut cut = false;
        if let Ok(mut medium) = obj.GetData(&effect_format()) {
            if medium.tymed == TYMED_HGLOBAL.0 as u32 && GlobalSize(medium.u.hGlobal) >= 4 {
                let mem = medium.u.hGlobal;
                let bits = GlobalLock(mem).cast::<u32>();
                if !bits.is_null() {
                    cut = ptr::read_unaligned(bits) & DROPEFFECT_MOVE.0 != 0;
                    let _ = GlobalUnlock(mem);
                }
            }
            ReleaseStgMedium(&mut medium);
        }
        Ok((paths, cut))
    }
}

pub fn clipboard_text(history: bool) -> WinResult<Option<String>> {
    unsafe {
        OpenClipboard(None)?;
        let value = (|| {
            let excluded = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
            if excluded != 0 && IsClipboardFormatAvailable(excluded).is_ok() { return None; }
            let allowed = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
            if allowed != 0 && IsClipboardFormatAvailable(allowed).is_ok() {
                let flag = HGLOBAL(GetClipboardData(allowed).ok()?.0);
                if GlobalSize(flag) < 4 { return None; }
                let data = GlobalLock(flag).cast::<u32>();
                if data.is_null() { return None; }
                let can_use = ptr::read_unaligned(data) != 0;
                let _ = GlobalUnlock(flag);
                if !can_use { return None; }
            }
            let handle = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?.0);
            let len = (GlobalSize(handle) / 2).min(if history { 8193 } else { 512 });
            let p = GlobalLock(handle).cast::<u16>();
            if p.is_null() { return None; }
            let buf = std::slice::from_raw_parts(p, len);
            let end = buf.iter().position(|&x| x == 0).unwrap_or(len);
            let text = (end > 0 && end <= 8192).then(|| String::from_utf16_lossy(&buf[..end]));
            let _ = GlobalUnlock(handle);
            text
        })();
        let _ = CloseClipboard();
        Ok(value)
    }
}

pub fn copy_text(hwnd: HWND, text: &str) -> AppResult {
    let words: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, words.len() * 2)?;
        let buffer = GlobalLock(memory).cast::<u16>();
        if buffer.is_null() { let _ = GlobalFree(Some(memory)); return Err("无法分配剪贴板缓冲区".into()); }
        ptr::copy_nonoverlapping(words.as_ptr(), buffer, words.len());
        let _ = GlobalUnlock(memory);
        if let Err(e) = OpenClipboard(Some(hwnd)) { let _ = GlobalFree(Some(memory)); return Err(e.into()); }
        let result = EmptyClipboard().and_then(|_| SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0))));
        let _ = CloseClipboard();
        if let Err(e) = result { let _ = GlobalFree(Some(memory)); return Err(e.into()); }
        Ok(())
    }
}

// 从不向源进程报告 MOVE。真实移动由预览确认后在本程序内执行一次。
#[implement(IDropTarget)]
struct Target {
    hwnd: HWND,
    allowed: Cell<DROPEFFECT>,
    tip: RefCell<Option<Tip>>,
}

impl Target_Impl {
    fn intent(&self, keys: MODIFIERKEYS_FLAGS) -> Option<(DROPEFFECT, bool, &'static str)> {
        let mask = self.allowed.get().0;
        if mask == 0 || BUSY.with(Cell::get) { return None; }
        let (id, dest) = SITES.with(|v| v.borrow().get(&(self.hwnd.0 as usize)).cloned())?;
        let source = DRAG.with(|v| v.borrow().as_ref().map(|(src, _, virtual_files)| (src == &id, *virtual_files)));
        let copy = keys.0 & MK_CONTROL.0 != 0;
        if dest == Destination::Folder {
            if mask & DROPEFFECT_COPY.0 == 0 { return None; }
            let copy = copy || (source.is_none() && mask & DROPEFFECT_MOVE.0 == 0);
            if !copy && source.is_some_and(|(same, _)| same) { return None; }
            return Some((DROPEFFECT_COPY, copy, if copy { "松开预览复制" } else { "预览移动 · Ctrl 复制" }));
        }
        if source.is_some_and(|(same, _)| same) { return None; }
        let effect = if mask & DROPEFFECT_LINK.0 != 0 { DROPEFFECT_LINK }
            else if mask & DROPEFFECT_COPY.0 != 0 { DROPEFFECT_COPY } else { return None };
        let label = if dest == Destination::Launcher { "添加到快捷启动" }
            else if !copy && source.is_some_and(|(_, virtual_files)| virtual_files) { "转移引用 · Ctrl 保留" }
            else { "添加引用 · 原件不动" };
        Some((effect, copy, label))
    }

    // DoDragDrop 内部有自己的消息循环。只更新独立提示窗，不重入外层 App 的可变借用。
    fn feedback(&self, keys: MODIFIERKEYS_FLAGS) -> DROPEFFECT {
        let Some((effect, _, text)) = self.intent(keys) else {
            self.clear_tip();
            return DROPEFFECT_NONE;
        };
        if self.tip.borrow().as_ref().is_none_or(|tip| tip.1 != text) {
            let next = Tip::show(self.hwnd, text);
            if self.tip.borrow().is_none() && DRAG.with(|v| v.borrow().is_none()) { emit(Event::Hover(self.hwnd, true)); }
            self.tip.replace(Some(next.unwrap_or_else(|_| Tip(HWND::default(), text))));
        }
        effect
    }

    fn clear_tip(&self) {
        if self.tip.take().is_some() && DRAG.with(|v| v.borrow().is_none()) { emit(Event::Hover(self.hwnd, false)); }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, _: &POINTL, out: *mut DROPEFFECT) -> WinResult<()> {
        let supported = data.as_ref().is_some_and(|d| unsafe { SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(d).is_ok() });
        self.allowed.set(if supported { unsafe { *out } } else { DROPEFFECT_NONE });
        unsafe { *out = self.feedback(keys); }
        Ok(())
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, _: &POINTL, out: *mut DROPEFFECT) -> WinResult<()> {
        unsafe { *out = self.feedback(keys); }
        Ok(())
    }

    fn DragLeave(&self) -> WinResult<()> {
        self.clear_tip();
        self.allowed.set(DROPEFFECT_NONE);
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, _: &POINTL, out: *mut DROPEFFECT) -> WinResult<()> {
        self.clear_tip();
        unsafe { *out = DROPEFFECT_NONE; }
        let Some((effect, copy, _)) = self.intent(keys) else { return Ok(()) };
        self.allowed.set(DROPEFFECT_NONE);
        let paths = files(data.ok()?)?;
        let from = DRAG.with(|v| v.borrow().as_ref().map(|(id, ..)| id.clone()));
        emit(Event::DropFiles(self.hwnd, paths, from, copy));
        unsafe { *out = effect; }
        Ok(())
    }
}

pub fn register(hwnd: HWND) -> WinResult<()> {
    let target: IDropTarget = Target { hwnd, allowed: Cell::new(DROPEFFECT_NONE), tip: RefCell::new(None) }.into();
    unsafe { RegisterDragDrop(hwnd, &target) }
}

#[implement(IDropSource)]
struct Source;

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() { return DRAGDROP_S_CANCEL; }
        if keys.0 & MK_LBUTTON.0 != 0 { return S_OK; }
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_ok() && desktop::is_surface(cursor) {
            if let Some((from, paths, _)) = DRAG.with(|v| v.borrow().clone()) {
                emit(Event::DesktopDrop(from, paths, keys.0 & MK_CONTROL.0 != 0));
                return DRAGDROP_S_CANCEL;
            }
        }
        DRAGDROP_S_DROP
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT { DRAGDROP_S_USEDEFAULTCURSORS }
}

pub fn drag(panel: &str, paths: Vec<String>, virtual_files: bool) -> AppResult {
    if paths.is_empty() { return Ok(()); }
    let data = object(&paths)?;
    let source: IDropSource = Source.into();
    DRAG.with(|v| *v.borrow_mut() = Some((panel.into(), paths, virtual_files)));
    let mut effect = DROPEFFECT_NONE;
    let result = unsafe { DoDragDrop(&data, &source, DROPEFFECT_COPY | DROPEFFECT_LINK, &mut effect) };
    DRAG.with(|v| *v.borrow_mut() = None);
    result.ok()?;
    Ok(())
}
