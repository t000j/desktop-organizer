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
    let layouts = cfg.layouts.iter().map(|l| check(&l.name, json!({"cmd":"loadLayout","id":l.id}), cfg.active_layout.as_ref() == Some(&l.id))).collect();
    let panels = cfg.space.panels.iter().map(|p| check(&p.title, json!({"cmd":"activate","id":p.id}), p.visible() && !cfg.hidden)).collect();
    popup(hwnd, pt, vec![
        item("搜索文件和应用\tCtrl+Alt+Space", json!({"cmd":"page","page":"search"})),
        item(if cfg.hidden { "显示面板\tCtrl+Alt+H" } else { "隐藏面板\tCtrl+Alt+H" }, json!({"cmd":"toggle"})),
        check("锁定布局", json!({"cmd":"lockAll"}), cfg.space.locked),
        item("新建面板\tCtrl+Alt+N", json!({"cmd":"page","page":"new"})),
        item("添加组件…", json!({"cmd":"page","page":"widgets"})),
        sub("切换面板", panels), sub("项目布局", layouts), Entry::Separator,
        item("快速收纳桌面…", json!({"cmd":"organize"})),
        item("预览整理规则…", json!({"cmd":"rulesPreview"})),
        item("本地分类建议…", json!({"cmd":"suggest"})),
        item(&format!("待确认  ·  {}", cfg.pending.len()), json!({"cmd":"pending"})),
        item("撤销上一步\tCtrl+Alt+Z", json!({"cmd":"undo"})), Entry::Separator,
        item("设置与工作区", json!({"cmd":"page","page":"panels"})),
        item("检查更新…", json!({"cmd":"checkUpdate"})),
        item("恢复原始桌面图标", json!({"cmd":"pref","key":"hide_managed","value":false})),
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
        item(if widget { "配置组件…\tEnter" } else { "面板设置…\tF2" }, json!({"cmd":"page","page":"panels","id":id})),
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
        entries.push(sub("对齐到屏幕", slots));
        entries.push(sub(if p.group.is_some() { "整组尺寸" } else { "调整尺寸" }, sizes));
    }
    if p.widget.is_none() {
        let views = [(ViewMode::Grid, "网格"), (ViewMode::List, "列表"), (ViewMode::Details, "详细信息")];
        let sorts = [(SortMode::Name, "名称"), (SortMode::Type, "类型"), (SortMode::Size, "大小"), (SortMode::Modified, "修改时间")];
        let mut sort: Vec<_> = sorts.into_iter().map(|(v, s)| check(s, json!({"cmd":"sort","id":id,"value":v}), p.sort == v)).collect();
        sort.push(Entry::Separator);
        sort.push(check("降序排列", command("desc"), p.descending));
        entries.extend([
            Entry::Separator, item("面板内搜索\tCtrl+F", command("filter")), item("添加文件…", command("pick")),
            item("添加文件夹…", json!({"cmd":"pick","id":id,"folder":true})), item("粘贴\tCtrl+V", command("paste")),
            sub("视图", views.into_iter().map(|(v, s)| check(s, json!({"cmd":"view","id":id,"value":v}), p.view == v)).collect()),
            sub("排序", sort), check("图片缩略图", command("thumbs"), p.thumbnails),
        ]);
        if p.virtual_files() { entries.push(item("清理失效引用…", command("cleanup"))); }
        else { entries.push(item("在资源管理器打开当前目录", command("directory"))); }
    }
    if let Some(group) = &p.group {
        let tabs = cfg.space.panels.iter().filter(|q| q.group.as_ref() == Some(group)).map(|q| {
            check(&q.title, json!({"cmd":"activate","id":q.id}), q.id == *id)
        }).collect();
        entries.push(sub("切换同组面板", tabs));
        if !locked { entries.push(item("移出这组", command("ungroup"))); }
    }
    entries.extend([
        Entry::Separator, item("新建面板…", json!({"cmd":"page","page":"new"})),
        item("添加组件…", json!({"cmd":"page","page":"widgets"})),
        item("主题与外观…", json!({"cmd":"page","page":"theme"})), item("布局与历史…", json!({"cmd":"page","page":"layouts"})),
        item("撤销\tCtrl+Z", command("undo")), item("隐藏此面板", command("hidePanel")), item("删除面板…", command("deletePanel")),
    ]);
    popup(hwnd, pt, entries)
}

pub fn file_menu(hwnd: HWND, pt: POINT, cfg: &AppConfig, p: &PanelConfig, row: &Row) -> AppResult<Option<Value>> {
    let command = |cmd: &str| json!({"cmd":cmd,"id":p.id,"path":row.path});
    let targets = |copy: bool| cfg.space.panels.iter().filter(|other| other.widget.is_none() && other.id != p.id).map(|other| {
        let action = match (other.real_folder.is_some(), copy, p.virtual_files()) {
            (true, true, _) => "预览复制…", (true, false, _) => "预览移动…",
            (false, false, true) => "转移引用", _ => "添加引用",
        };
        item(&format!("{} · {action}", other.title), json!({"cmd":"transfer","id":p.id,"target":other.id,"copy":copy}))
    }).collect();
    let mut entries = vec![item("打开\tEnter", command("open")), item("打开所在位置\tCtrl+Enter", command("location"))];
    if row.is_dir && !p.virtual_files() { entries.push(item("在资源管理器中打开", command("external"))); }
    entries.extend([
        Entry::Separator, item("复制\tCtrl+C", command("copy")), item("剪切\tCtrl+X", command("cut")),
        item("复制完整路径\tCtrl+Shift+C", command("copyPath")), item("粘贴到当前面板\tCtrl+V", command("paste")),
        sub("移到面板", targets(false)), sub("复制到面板", targets(true)),
        item("重命名…\tF2", command("rename")), item("属性\tAlt+Enter", command("properties")), Entry::Separator,
        check("收藏", command("favorite"), cfg.favorites.contains(&row.path)),
    ]);
    if p.virtual_files() {
        entries.extend([check("固定到顶部", command("pin"), row.pinned), item("编辑标签…", command("tag")),
            item("重新定位文件…", command("relink")),
            item("重新定位文件夹…", json!({"cmd":"relink","id":p.id,"path":row.path,"folder":true})),
            item("移除引用\tDelete", command("remove"))]);
    }
    entries.push(item("删除实际文件…", command("delete")));
    popup(hwnd, pt, entries)
}
