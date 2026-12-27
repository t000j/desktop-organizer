use crate::{file_ops::Row, model::{AppConfig, PanelConfig, SortMode, ViewMode}, AppResult};
use serde_json::{json, Value};
use std::mem::size_of;
use windows::{
    core::{Error, HSTRING, PCWSTR},
    Win32::{Foundation::{HWND, LPARAM, POINT, WPARAM}, UI::{Shell::*, WindowsAndMessaging::*}},
};

pub const MESSAGE: u32 = WM_APP + 20;

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 0x5041, ..Default::default() }
}

fn label(dst: &mut [u16], text: &str) {
    let n = dst.len().saturating_sub(1);
    for (d, s) in dst.iter_mut().take(n).zip(text.encode_utf16()) { *d = s; }
}

pub fn icon() -> windows::core::Result<HICON> {
    let mut mask = [255u8; 128];
    let mut pixels = [0u8; 4096];
    for y in 0..32usize {
        for x in 0..32usize {
            let dx = x.abs_diff(x.clamp(7, 24));
            let dy = y.abs_diff(y.clamp(7, 24));
            if dx * dx + dy * dy > 47 { continue; }
            mask[y * 4 + x / 8] &= !(128 >> (x % 8));
            let offset = (y * 32 + x) * 4;
            let color = match (x, y) {
                (6..=13, 6..=25) => [255, 255, 255, 255],
                (17..=25, 6..=13) => [255, 225, 204, 255],
                (17..=25, 17..=25) => [222, 237, 138, 255],
                _ => [218, 96, 67, 255],
            };
            pixels[offset..offset + 4].copy_from_slice(&color);
        }
    }
    unsafe { CreateIcon(None, 32, 32, 1, 32, mask.as_ptr(), pixels.as_ptr()) }
}

pub fn add(hwnd: HWND) -> AppResult {
    let mut item = data(hwnd);
    item.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    item.uCallbackMessage = MESSAGE;
    item.hIcon = icon()?;
    label(&mut item.szTip, "桌面整理器 · 双击搜索，右键管理");
    unsafe {
        let result = Shell_NotifyIconW(NIM_ADD, &item).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &item).as_bool();
        let _ = DestroyIcon(item.hIcon);
        if !result { return Err(Error::from_thread().into()); }
    }
    Ok(())
}

pub fn remove(hwnd: HWND) { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd)); } }

pub fn notify(hwnd: HWND, text: &str) {
    let mut item = data(hwnd);
    item.uFlags = NIF_INFO;
    item.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
    label(&mut item.szInfoTitle, "桌面整理器");
    label(&mut item.szInfo, text);
    unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &item); }
}

enum Entry { Separator, Item(String, Value, bool), Sub(String, Vec<Entry>) }

fn item(text: &str, cmd: Value) -> Entry { Entry::Item(text.into(), cmd, false) }
fn check(text: &str, cmd: Value, yes: bool) -> Entry { Entry::Item(text.into(), cmd, yes) }
fn sub(text: &str, items: Vec<Entry>) -> Entry { Entry::Sub(text.into(), items) }

struct Menu(HMENU);
impl Drop for Menu { fn drop(&mut self) { unsafe { let _ = DestroyMenu(self.0); } } }

fn menu(items: Vec<Entry>, actions: &mut Vec<Value>) -> AppResult<Menu> {
    unsafe {
        let menu = Menu(CreatePopupMenu()?);
        for entry in items {
            match entry {
                Entry::Separator => AppendMenuW(menu.0, MF_SEPARATOR, 0, PCWSTR::null())?,
                Entry::Item(title, cmd, checked) => {
                    actions.push(cmd);
                    let flags = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
                    AppendMenuW(menu.0, flags, actions.len(), &HSTRING::from(title.replace('&', "&&")))?;
                }
                Entry::Sub(title, values) if !values.is_empty() => {
                    let nested = self::menu(values, actions)?;
                    AppendMenuW(menu.0, MF_POPUP, nested.0.0 as usize, &HSTRING::from(title))?;
                    std::mem::forget(nested);
                }
                _ => {}
            }
        }
        Ok(menu)
    }
}

fn popup(hwnd: HWND, pt: POINT, items: Vec<Entry>) -> AppResult<Option<Value>> {
    let mut cmds = vec![];
    let m = menu(items, &mut cmds)?;
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(m.0, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, hwnd, None).0;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        Ok(id.checked_sub(1).and_then(|n| cmds.get(n as usize)).cloned())
    }
}

pub fn main_menu(hwnd: HWND, pt: POINT, cfg: &AppConfig) -> AppResult<Option<Value>> {
    popup(hwnd, pt, vec![
        item("快速收纳桌面…", json!({"cmd":"organize"})),
        item("搜索文件和应用\tCtrl+Alt+Space", json!({"cmd":"page","page":"search"})),
        Entry::Separator,
        item("新建文件分区…\tCtrl+Alt+N", json!({"cmd":"page","page":"new"})),
        item("添加组件…", json!({"cmd":"page","page":"widgets"})),
        item(if cfg.hidden { "显示分区和组件\tCtrl+Alt+H" } else { "隐藏分区和组件\tCtrl+Alt+H" }, json!({"cmd":"toggle"})),
        Entry::Separator,
        item("设置与工作区", json!({"cmd":"page","page":"panels"})),
        item("退出", json!({"cmd":"exit"})),
    ])
}

pub fn add_menu(hwnd: HWND, pt: POINT, id: &str) -> AppResult<Option<Value>> {
    popup(hwnd, pt, vec![
        item("快速收纳桌面…", json!({"cmd":"organize"})),
        item("添加文件…", json!({"cmd":"pick","id":id})),
        item("添加文件夹…", json!({"cmd":"pick","id":id,"folder":true})),
        item("从剪贴板粘贴\tCtrl+V", json!({"cmd":"paste","id":id})),
    ])
}

pub fn panel_menu(hwnd: HWND, pt: POINT, cfg: &AppConfig, p: &PanelConfig) -> AppResult<Option<Value>> {
    let id = &p.id;
    let command = |cmd: &str| json!({"cmd":cmd,"id":id});
    let widget = p.widget.is_some();
    let locked = cfg.space.position_locked(p);
    let mut entries = vec![
        item(if widget { "组件设置…\tEnter" } else { "分区设置…" }, json!({"cmd":"page","page":"panels","id":id})),
        item(if p.collapsed { "展开" } else { "折叠" }, command("collapse")),
        if cfg.space.locked { item("解锁整个布局", command("lockAll")) }
        else { check(if p.group.is_some() { "锁定整组位置" } else { "锁定位置" }, command("lock"), locked) },
    ];
    if !locked {
        let positions = ["左上角", "顶部居中", "右上角", "靠左居中", "屏幕中央", "靠右居中", "左下角", "底部居中", "右下角"];
        let slots = positions.iter().enumerate().map(|(slot, title)| item(title, json!({"cmd":"anchor","id":id,"slot":slot}))).collect();
        let sizes = [("small", "紧凑"), ("medium", "标准"), ("large", "宽大")].into_iter().map(|(size, title)| {
            item(title, json!({"cmd":"sizePanel","id":id,"size":size}))
        }).collect();
        entries.push(sub("位置与尺寸", vec![sub("对齐到屏幕", slots), sub(if p.group.is_some() { "整组尺寸" } else { "调整尺寸" }, sizes)]));
    }
    if p.widget.is_none() {
        let views = [(ViewMode::Grid, "网格"), (ViewMode::List, "列表"), (ViewMode::Details, "详细信息")];
        let sorts = [(SortMode::Name, "名称"), (SortMode::Type, "类型"), (SortMode::Size, "大小"), (SortMode::Modified, "修改时间")];
        let mut sort: Vec<_> = sorts.into_iter().map(|(v, s)| check(s, json!({"cmd":"sort","id":id,"value":v}), p.sort == v)).collect();
        sort.push(Entry::Separator);
        sort.push(check("降序排列", command("desc"), p.descending));
        let mut view: Vec<_> = views.into_iter().map(|(v, s)| check(s, json!({"cmd":"view","id":id,"value":v}), p.view == v)).collect();
        view.extend([Entry::Separator, check("图片缩略图", command("thumbs"), p.thumbnails)]);
        entries.extend([Entry::Separator, sub("视图", view), sub("排序", sort), item("粘贴\tCtrl+V", command("paste"))]);
        if !p.virtual_files() { entries.push(item("打开当前文件夹", command("directory"))); }
    }
    if let Some(group) = &p.group {
        let tabs = cfg.space.panels.iter().filter(|q| q.group.as_ref() == Some(group)).map(|q| {
            check(&q.title, json!({"cmd":"activate","id":q.id}), q.id == *id)
        }).collect();
        entries.push(sub("切换分组内项目", tabs));
        if !locked { entries.push(item("移出这组", command("ungroup"))); }
    }
    entries.extend([
        Entry::Separator, item(if widget { "隐藏此组件" } else { "隐藏此分区" }, command("hidePanel")),
        item(if widget { "移除此组件…" } else { "删除分区…" }, command("deletePanel")),
    ]);
    popup(hwnd, pt, entries)
}

pub fn file_menu(hwnd: HWND, pt: POINT, cfg: &AppConfig, p: &PanelConfig, row: &Row, selected: &[&Row]) -> AppResult<Option<Value>> {
    use crate::shell_menu::{Choice, ShellMenu};

    let command = |cmd: &str| json!({"cmd":cmd,"id":p.id,"path":row.path});
    let single = selected.len() == 1;
    if selected.iter().any(|r| r.missing || r.inaccessible) {
        let mut entries = Vec::new();
        if single && p.virtual_files() {
            entries.extend([item("重新定位文件…", command("relink")),
                item("重新定位文件夹…", json!({"cmd":"relink","id":p.id,"path":row.path,"folder":true}))]);
        }
        entries.push(item("复制完整路径\tCtrl+Shift+C", command("copyPath")));
        if p.virtual_files() { entries.push(item("从分区移除（保留文件）\tDelete", command("remove"))); }
        return popup(hwnd, pt, entries);
    }
    let targets = |copy: bool| cfg.space.panels.iter().filter(|other| {
        other.widget.is_none() && other.id != p.id && (copy || p.virtual_files() || other.real_folder.is_some())
    }).map(|other| {
        let action = match (other.real_folder.is_some(), copy, p.virtual_files()) {
            (true, true, _) => " · 复制文件…", (true, false, _) => " · 移动文件…",
            (false, false, true) => "", _ => " · 保留原件",
        };
        item(&format!("{}{action}", other.title), json!({"cmd":"transfer","id":p.id,"target":other.id,"copy":copy}))
    }).collect();
    let mut extra = vec![sub("移到分区", targets(false)), sub("复制到分区", targets(true))];
    if p.virtual_files() { extra.push(item("从分区移除（保留文件）\tDelete", command("remove"))); }
    if single {
        extra.push(item("打开所在位置\tCtrl+Enter", command("location")));
        if row.is_dir && !p.virtual_files() { extra.push(item("在资源管理器中打开", command("external"))); }
    }
    extra.push(item("复制完整路径\tCtrl+Shift+C", command("copyPath")));
    if single {
        extra.extend([Entry::Separator, check("收藏", command("favorite"), cfg.favorites.contains(&row.path))]);
        if p.virtual_files() {
            extra.extend([check("固定到顶部", command("pin"), row.pinned), item("编辑标签…", command("tag"))]);
        }
    }

    // 只有创建系统菜单失败时才回退。用户取消或扩展执行失败都不会再弹第二个菜单。
    if cfg.preferences.native_menu {
        let paths: Vec<_> = selected.iter().map(|r| r.path.clone()).collect();
        let shell;
        let native = Menu(unsafe { CreatePopupMenu()? });
        if let Ok(context) = ShellMenu::populate(hwnd, native.0, &paths) {
            shell = context;
            let mut commands = Vec::new();
            let organizer = menu(extra, &mut commands)?;
            unsafe {
                let count = GetMenuItemCount(Some(native.0)) as u32;
                let at = (1..count).find(|&i| GetMenuState(native.0, i, MF_BYPOSITION) & MF_SEPARATOR.0 != 0).unwrap_or(count.min(1));
                InsertMenuW(native.0, at, MF_BYPOSITION | MF_POPUP, organizer.0.0 as usize, &HSTRING::from("桌面整理器"))?;
                std::mem::forget(organizer);
            }
            return Ok(match shell.choose(hwnd, native.0, pt)? {
                Choice::Organizer(index) => commands.get(index).cloned(),
                Choice::File(cmd) => Some(command(cmd)),
                Choice::Executed | Choice::Cancel => None,
            });
        }
    }
    let mut entries = Vec::new();
    if single { entries.push(item("打开\tEnter", command("open"))); }
    entries.push(sub("桌面整理器", extra));
    entries.extend([Entry::Separator, item("复制\tCtrl+C", command("copy")), item("剪切\tCtrl+X", command("cut"))]);
    if single { entries.extend([item("重命名…\tF2", command("rename")), item("属性\tAlt+Enter", command("properties"))]); }
    entries.push(item("删除实际文件…", command("delete")));
    popup(hwnd, pt, entries)
}
