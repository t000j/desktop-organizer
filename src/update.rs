use crate::{app::App, config, installation::{self, APP_ID, CHANNEL}, model::{new_id, now}, shell, tray, window, AppResult};
use aws_lc_rs::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
use semver::Version;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::mpsc::{self, Receiver, Sender, TryRecvError}, thread, time::Duration};
use velopack::{locator::{auto_locate_app_manifest, LocationContext}, sources::HttpSource, HttpOptions,
    UpdateInfo, UpdateManager, VelopackAsset, VelopackAssetFeed};
use windows::{core::{HSTRING, PCWSTR}, Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL}};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
const DAY: u64 = 24 * 60 * 60;
const PUBLIC_KEY: &str = include_str!("../packaging/update-public-key.hex");

#[derive(Deserialize)]
struct SignedIndex {
    feed: String,
    signature: Vec<u8>,
}

// 只从公开仓库的最新正式版获取一个小文件。先验证原始 UTF-8 字节，再解析其中的包名、说明和摘要。
fn latest() -> AppResult<VelopackAsset> {
    let url = format!("{RELEASES}/latest/download/updates.{CHANNEL}.json");
    let bytes = ureq::get(&url).config().https_only(true).timeout_global(Some(Duration::from_secs(25))).build()
        .call()?.body_mut().with_config().limit(512 * 1024).read_to_vec()?;
    let signed: SignedIndex = serde_json::from_slice(&bytes)?;
    let hex = PUBLIC_KEY.trim();
    if hex.len() != 130 || !hex.is_ascii() || signed.signature.len() != 64 { return Err("签名格式不正确".into()); }
    let public = (0..130).step_by(2).map(|n| u8::from_str_radix(&hex[n..n + 2], 16)).collect::<Result<Vec<_>, _>>()?;
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public).verify(signed.feed.as_bytes(), &signed.signature)
        .map_err(|_| "更新清单签名无效，已拒绝该版本")?;
    let mut feed: VelopackAssetFeed = serde_json::from_str(&signed.feed)?;
    if feed.Assets.len() != 1 { return Err("该更新清单不含唯一的完整安装包".into()); }
    let asset = feed.Assets.remove(0);
    let version = Version::parse(&asset.Version)?;
    let name = &asset.FileName;
    let filename_ok = name == &format!("{APP_ID}-{version}-full.nupkg") ||
        name == &format!("{APP_ID}-{version}-{CHANNEL}-full.nupkg");
    if !filename_ok || asset.PackageId != APP_ID || !asset.Type.eq_ignore_ascii_case("full") ||
        !version.pre.is_empty() || !version.build.is_empty() || !(1..=256 * 1024 * 1024).contains(&asset.Size) ||
        asset.SHA256.len() != 64 || !asset.SHA256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("更新包不匹配当前应用、架构或稳定版通道".into());
    }
    Ok(asset)
}

fn manager(version: &str) -> AppResult<UpdateManager> {
    // 固定到已签名版本的标签，检查和下载之间发布新版本也不会取错包。
    let source = HttpSource::new_with_options(format!("{RELEASES}/download/v{version}"),
        HttpOptions { TimeoutMilliseconds: 300_000, ..Default::default() });
    let mgr = UpdateManager::new(source, None, None)?;
    if mgr.get_app_id() != APP_ID || mgr.get_is_portable() || mgr.get_current_version() != Version::parse(VERSION)? {
        return Err("请从 GitHub Releases 安装 Windows x64 正式版".into());
    }
    Ok(mgr)
}

fn package(asset: &VelopackAsset) -> AppResult<PathBuf> {
    let locator = auto_locate_app_manifest(LocationContext::FromCurrentExe)?;
    if locator.get_manifest_channel() != CHANNEL || locator.get_manifest_id() != APP_ID {
        return Err("本机安装通道不匹配".into());
    }
    Ok(locator.get_packages_dir().join(&asset.FileName))
}

fn verified(asset: &VelopackAsset) -> AppResult<bool> {
    let path = package(asset)?;
    if !path.try_exists()? { return Ok(false); }
    let info = path.symlink_metadata()?;
    if !info.is_file() || info.len() != asset.Size { return Ok(false); }
    // Velopack 会复用同名的已下载文件，复用及最终应用时都要重新核对签名清单中的摘要。
    Ok(velopack::misc::calculate_sha1_sha256(&path)?.1.eq_ignore_ascii_case(&asset.SHA256))
}

fn download(asset: &VelopackAsset, progress: Sender<i16>) -> AppResult {
    let mgr = manager(&asset.Version)?;
    if verified(asset)? { return Ok(()); }
    let path = package(asset)?;
    if path.try_exists()? {
        if !path.symlink_metadata()?.is_file() { return Err("已缓存的更新包路径异常".into()); }
        fs::rename(&path, path.with_extension(new_id("invalid")))?;
    }
    let info = UpdateInfo { TargetFullRelease: asset.clone(), ..Default::default() };
    mgr.download_updates(&info, Some(progress))?;
    if !verified(asset)? { return Err("更新包校验失败，未安装".into()); }
    Ok(())
}

enum ResultState {
    Current,
    Available(VelopackAsset, bool),
}

struct Pending {
    result: Receiver<Result<ResultState, String>>,
    progress: Receiver<i16>,
    manual: bool,
    downloading: bool,
}

pub struct Updater {
    installed: bool,
    pending: Option<Pending>,
    release: Option<VelopackAsset>,
    ready: bool,
    progress: i16,
    checked: u64,
    due: u64,
    message: String,
}

fn record() -> PathBuf { config::local_dir().join("update-check.json") }

impl Updater {
    pub fn new() -> Self {
        let installed = manager(VERSION).is_ok();
        let checked = config::read::<u64>(&record()).unwrap_or(0).min(now());
        let due = (now() + 20).max(checked + DAY);
        Self { installed, pending: None, release: None, ready: false, progress: 0, checked, due, message: String::new() }
    }

    pub fn status(&self) -> Value {
        let phase = if let Some(task) = &self.pending { if task.downloading { "downloading" } else { "checking" } }
            else if self.ready { "ready" } else if self.release.is_some() { "available" } else { "idle" };
        json!({"version":VERSION,"installed":self.installed,"phase":phase,"message":self.message,"progress":self.progress,
            "checked":self.checked,"latest":self.release.as_ref().map(|v| &v.Version),"bytes":self.release.as_ref().map(|v| v.Size),
            "notes":self.release.as_ref().map(|v| v.NotesMarkdown.chars().take(1600).collect::<String>())})
    }

    fn begin(&mut self, downloading: bool, manual: bool) -> AppResult {
        if self.pending.is_some() { return Ok(()); }
        let asset = if downloading {
            if !self.installed { return Err("当前运行的是独立 EXE，请先安装正式版".into()); }
            Some(self.release.clone().ok_or("请先检查更新")?)
        } else { None };
        let installed = self.installed;
        let (respond, result) = mpsc::sync_channel(1);
        let (report, progress) = mpsc::channel();
        thread::Builder::new().name("release-update".into()).spawn(move || {
            let work = || -> AppResult<ResultState> {
                if let Some(asset) = asset {
                    download(&asset, report)?;
                    return Ok(ResultState::Available(asset, true));
                }
                let latest = latest()?;
                if Version::parse(&latest.Version)? <= Version::parse(VERSION)? { return Ok(ResultState::Current); }
                let ready = installed && verified(&latest)?;
                Ok(ResultState::Available(latest, ready))
            };
            let outcome = work().map_err(|error| {
                let label = if downloading { "下载未完成" } else { "暂时无法检查更新" };
                let detail = if error.is::<ureq::Error>() || matches!(error.downcast_ref::<velopack::Error>(), Some(velopack::Error::Network(_))) {
                    "请检查与 GitHub 的网络连接，稍后重试".to_string()
                } else { error.to_string().chars().take(180).collect() };
                format!("{label} · {detail}")
            });
            let _ = respond.send(outcome);
        })?;
        self.progress = 0;
        self.message.clear();
        self.pending = Some(Pending { result, progress, manual, downloading });
        Ok(())
    }

    // 返回 UI 是否变化、是否需要托盘通知。网络断开时推迟重试，后台失败不弹对话框。
    fn poll(&mut self, automatic: bool) -> (bool, bool) {
        let Some(task) = &self.pending else {
            if automatic && self.installed && !self.ready && now() >= self.due {
                self.due = now() + 3600;
                if let Err(e) = self.begin(false, false) { self.message = e.to_string(); }
                return (true, false);
            }
            return (false, false);
        };
        let old = self.progress;
        if let Some(value) = task.progress.try_iter().last() { self.progress = value.clamp(0, 99); }
        let result = match task.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return (old != self.progress, false),
            Err(TryRecvError::Disconnected) => Err("更新任务意外停止，请重试".into()),
        };
        let (manual, downloading) = (task.manual, task.downloading);
        self.pending = None;
        if result.is_ok() && !downloading {
            self.checked = now();
            self.due = self.checked + DAY;
            // 有待处理的新版本时，下次启动仍需重新验签，不能仅凭缓存启动安装。
            let _ = config::write(&record(), &if matches!(result, Ok(ResultState::Current)) { self.checked } else { 0 });
        }
        match result {
            Ok(ResultState::Current) => {
                self.message = "已是最新正式版".into();
                self.release = None;
                self.ready = false;
            }
            Ok(ResultState::Available(asset, ready)) => {
                self.message = if ready { format!("v{} 已下载并通过校验，可重启安装", asset.Version) }
                    else { format!("发现新版 v{}，可在设置中查看", asset.Version) };
                self.release = Some(asset);
                self.ready = ready;
            }
            Err(error) => { self.message = error; self.due = now() + 3600; }
        }
        (true, manual || (automatic && self.release.is_some()))
    }
}

impl App {
    fn send_update(&mut self) -> AppResult {
        if self.page == "settings" { self.send(json!({"type":"update","value":self.updater.status()}))?; }
        Ok(())
    }

    pub fn update_tick(&mut self) -> AppResult {
        let (changed, notify) = self.updater.poll(self.cfg.preferences.auto_update);
        if changed { self.send_update()?; }
        if notify && self.page != "settings" { tray::notify(self.host, &self.updater.message); }
        Ok(())
    }

    pub fn update_command(&mut self, cmd: &str) -> AppResult {
        match cmd {
            "openInstallDir" | "desktopShortcut" if self.page == "settings" && self.updater.installed => {
                let locator = auto_locate_app_manifest(LocationContext::FromCurrentExe)?;
                if cmd == "openInstallDir" {
                    shell::open(self.owner(), &locator.get_root_dir().to_string_lossy())?;
                } else if installation::create_desktop_shortcut(&locator.get_main_exe_path())? {
                    self.inform("已创建桌面快捷方式");
                } else {
                    self.inform("桌面已有同名快捷方式，已保留原件");
                }
                return Ok(());
            }
            "releases" => {
                let target = HSTRING::from(format!("{RELEASES}/latest"));
                let result = unsafe { ShellExecuteW(Some(self.owner()), PCWSTR::null(), &target, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
                if result.0 as isize <= 32 { return Err("无法打开 GitHub 下载页".into()); }
            }
            "checkUpdate" => {
                if self.page != "settings" {
                    self.open_page("settings", "version", Value::Null)?;
                    if self.page != "settings" { return Ok(()); }
                }
                self.updater.begin(false, true)?;
            }
            "downloadUpdate" if self.page == "settings" => self.updater.begin(true, true)?,
            "installUpdate" if self.page == "settings" => {
                if self.updater.pending.is_some() || !self.updater.ready { return Err("请先下载并校验更新".into()); }
                if self.gesture.is_some() || self.job.is_some() || self.editing.is_some() || self.preview.is_some() || config::journal().try_exists()? {
                    return Err("请先完成拖放、保存编辑并处理未完成的文件操作".into());
                }
                let asset = self.updater.release.as_ref().ok_or("更新清单已失效，请重新检查")?;
                if !window::confirm(self.owner(), &format!("现在重启并安装 v{}？\n将暂时退出整理器，保留配置、布局和恢复文件。", asset.Version)) {
                    return Ok(());
                }
                if !verified(asset)? {
                    self.updater.ready = false;
                    self.updater.message = "本地更新包发生变化，请重新下载".into();
                    return self.send_update();
                }
                let mgr = manager(&asset.Version)?;
                config::save(&self.cfg)?;
                if let Err(err) = self.mask.prepare_update() { self.refresh_mask(); return Err(err); }
                if let Err(err) = mgr.wait_exit_then_apply_updates(asset, false, true, Vec::<String>::new()) {
                    self.refresh_mask();
                    return Err(err.into());
                }
                self.exiting = true;
            }
            _ => return Ok(()),
        }
        self.send_update()
    }
}
