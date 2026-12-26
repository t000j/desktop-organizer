use crate::{assets::Pixels, file_ops::Row, model::{key, now, PanelConfig}, AppResult};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use std::{fs, io::{Cursor, Read}, path::Path, sync::{mpsc, Arc, OnceLock}, thread, time::Instant};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{System::Com::{CoCreateInstance, CLSCTX_ALL}, UI::Shell::{DesktopWallpaper, IDesktopWallpaper}},
};

pub struct Picture {
    pub image: Pixels,
    pub frost: Pixels,
    pub accent: u32,
}

fn pixels(img: DynamicImage) -> Pixels {
    let (width, height) = (img.width(), img.height());
    let mut bytes = img.into_rgba8().into_raw();
    for p in bytes.chunks_exact_mut(4) {
        p.swap(0, 2);
        let alpha = p[3] as u16;
        for c in &mut p[..3] { *c = ((*c as u16 * alpha + 127) / 255) as u8; }
    }
    Pixels::new(width, height, bytes)
}

// 从缩略图中优先选取明度适中、有颜色的像素。灰度壁纸也有确定的回退色。
pub fn accent(image: &Pixels) -> u32 {
    let mut rgb = [0u64; 3];
    let mut total = 0;
    for p in image.bytes.chunks_exact(4).step_by((image.bytes.len() / 4096).max(1)) {
        let max = *p[..3].iter().max().unwrap() as u64;
        let min = *p[..3].iter().min().unwrap() as u64;
        if p[3] < 160 || max < 28 || min > 242 { continue; }
        let weight = 1 + (max - min).pow(2);
        total += weight;
        for n in 0..3 { rgb[n] += p[2 - n] as u64 * weight; }
    }
    if total == 0 { return 0x9FC9FF; }
    let channel = |n: usize| ((rgb[n] / total * 3 + 420) / 4).min(255) as u32;
    channel(0) << 16 | channel(1) << 8 | channel(2)
}

pub fn decode(bytes: Vec<u8>, limit: u32) -> AppResult<Picture> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(192 * 1024 * 1024);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    if decoder.total_bytes() > 160 * 1024 * 1024 { return Err("图片解码后过大".into()); }
    let orientation = decoder.orientation().ok();
    let mut full = DynamicImage::from_decoder(decoder)?;
    if let Some(orientation) = orientation { full.apply_orientation(orientation); }
    let small = if full.width().max(full.height()) > limit { full.thumbnail(limit, limit) } else { full };
    let frost = pixels(small.thumbnail(96, 96).blur(6.0));
    let image = pixels(small);
    Ok(Picture { accent: accent(&image), image, frost })
}

pub fn read_limited(path: &str, max: u64) -> AppResult<Vec<u8>> {
    if !super::local(path) { return Err("请选择本机文件".into()); }
    let row = Row::read(path);
    if row.is_dir || row.cloud || row.size > max { return Err("请选择已下载到本机且大小合适的文件".into()); }
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max { return Err("文件过大".into()); }
    Ok(bytes)
}

fn files(source: &str, wallpaper: bool) -> AppResult<Vec<String>> {
    if !super::local(source) { return Err("请选择本机目录".into()); }
    let mut paths = Vec::new();
    for item in fs::read_dir(source)?.flatten().take(20000) {
        let path = item.path();
        let ext = path.extension().and_then(|v| v.to_str()).unwrap_or_default().to_ascii_lowercase();
        let supported = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp") || !wallpaper && matches!(ext.as_str(), "gif" | "webp");
        if supported && item.file_type().is_ok_and(|t| t.is_file() && !t.is_symlink()) {
            if let Some(path) = path.to_str() { paths.push(path.to_string()); }
        }
        if paths.len() >= 4096 { break; }
    }
    paths.sort_unstable();
    if paths.is_empty() { return Err("目录中没有支持的照片".into()); }
    Ok(paths)
}

pub fn permission(p: &PanelConfig) -> String { format!("{}|{}|{}", p.id, key(&p.options.source), p.options.interval) }

pub fn set_wallpaper(path: &str, folder: &str) -> AppResult {
    if !super::local(path) || Path::new(path).parent() != Some(Path::new(folder)) || !Path::new(path).is_file() {
        return Err("壁纸已移出选定目录，请刷新后重试".into());
    }
    unsafe {
        let wallpaper: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        wallpaper.SetWallpaper(PCWSTR::null(), &HSTRING::from(path))?;
    }
    Ok(())
}

enum Loaded {
    Album(Vec<String>),
    Photo(Picture),
}

type Job = Box<dyn FnOnce() + Send>;

// 所有相册和主题图共用一个后台解码队列，避免同时展开多张原始大图。
struct Pending {
    recv: mpsc::Receiver<Result<Loaded, String>>,
    _alive: Arc<()>,
}

impl Pending {
    fn start(work: impl FnOnce() -> AppResult<Loaded> + Send + 'static) -> Self {
        static WORKER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
        let queue = WORKER.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            thread::spawn(move || { for job in rx { job(); } });
            tx
        });
        let (send, recv) = mpsc::channel();
        let alive = Arc::new(());
        let pending = Arc::downgrade(&alive);
        let _ = queue.send(Box::new(move || {
            if pending.strong_count() != 0 { let _ = send.send(work().map_err(|e| e.to_string())); }
        }));
        Self { recv, _alive: alive }
    }

    fn picture(path: String) -> Self {
        Self::start(move || decode(read_limited(&path, 32 * 1024 * 1024)?, 960).map(Loaded::Photo))
    }

    fn poll(&self) -> Option<Result<Loaded, String>> {
        match self.recv.try_recv() {
            Ok(res) => Some(res),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("照片读取中断".into())),
        }
    }
}

#[derive(Default)]
pub struct Album {
    pub paths: Vec<String>,
    pub index: usize,
    pub photo: Option<Picture>,
    pub previous: Option<Picture>,
    pub switched: Option<Instant>,
    pub error: String,
    pub paused: bool,
    pub automatic: bool,
    pub source: String,
    interval: u32,
    next: u64,
    rescan: u64,
    recv: Option<Pending>,
    change_wallpaper: bool,
    wallpaper: bool,
}

impl Album {
    pub fn current(&self) -> Option<&str> {
        self.photo.as_ref()?;
        self.paths.get(self.index).map(String::as_str)
    }

    fn scan(&mut self) {
        let source = self.source.clone();
        let wallpaper = self.wallpaper;
        self.recv = Some(Pending::start(move || files(&source, wallpaper).map(Loaded::Album)));
        self.rescan = now() + 300;
    }

    fn load(&mut self) {
        let Some(path) = self.paths.get(self.index).cloned() else { return };
        if self.photo.is_some() { self.previous = self.photo.take(); }
        self.switched = None;
        self.error.clear();
        self.recv = Some(Pending::picture(path));
    }

    pub fn advance(&mut self, delta: i32, apply: bool) {
        if self.recv.is_some() { return; }
        if self.paths.is_empty() { if !self.source.is_empty() { self.scan(); } return; }
        self.index = (self.index as i32 + delta).rem_euclid(self.paths.len() as i32) as usize;
        self.change_wallpaper = apply;
        self.load();
    }

    pub fn pause(&mut self) { self.paused = !self.paused; self.next = now() + self.interval as u64; }

    pub fn fade(&self) -> f32 { self.switched.map_or(1., |t| (t.elapsed().as_secs_f32() / 0.22).min(1.)) }

    pub fn poll(&mut self, panel: &PanelConfig, auto: bool, animate: bool, notices: &mut Vec<String>) -> bool {
        let source = &panel.options.source;
        let wallpaper = panel.widget.as_deref() == Some("wallpaper");
        let seconds = panel.options.interval;
        let interval = if seconds == 0 { 0 } else { seconds.max(if wallpaper { 60 } else { 5 }) };
        if self.source != *source || self.interval != interval || self.wallpaper != wallpaper {
            *self = Self { source: source.clone(), interval, wallpaper, ..Default::default() };
        }
        if source.is_empty() { return false; }
        if !auto { self.change_wallpaper = false; }
        let automatic = interval > 0 && (!wallpaper || auto);
        if self.automatic != automatic {
            self.automatic = automatic;
            self.paused = false;
            self.next = now() + interval as u64;
        }
        if let Some(recv) = &self.recv {
            let Some(result) = recv.poll() else { return false };
            self.recv = None;
            match result {
                Ok(Loaded::Album(paths)) => {
                    let path = self.paths.get(self.index);
                    let new = path.and_then(|s| paths.iter().position(|p| p == s));
                    self.index = new.unwrap_or_default();
                    self.paths = paths;
                    if new.is_none() || self.photo.is_none() { self.load(); }
                    else { self.error.clear(); }
                }
                Ok(Loaded::Photo(photo)) => {
                    self.photo = Some(photo);
                    if self.previous.is_some() && animate { self.switched = Some(Instant::now()); } else { self.previous = None; }
                    self.next = now() + interval as u64;
                    if self.change_wallpaper && auto && !self.paused {
                        if let Some(path) = self.current() {
                            if let Err(e) = set_wallpaper(path, source) {
                                self.paused = true;
                                notices.push(format!("壁纸轮换暂停 · {e}"));
                            }
                        }
                    }
                    self.change_wallpaper = false;
                }
                Err(e) => {
                    self.error = e;
                    self.change_wallpaper = false;
                    self.next = now() + (interval as u64).max(10);
                    self.previous = None;
                }
            }
            return true;
        }
        if self.switched.is_some() {
            if self.fade() >= 1.0 { self.previous = None; self.switched = None; }
            return true;
        }
        if now() >= self.rescan { self.scan(); }
        else if self.automatic && !self.paused && now() >= self.next && self.paths.len() > 1 {
            self.advance(1, wallpaper);
        }
        false
    }
}

#[derive(Default)]
pub struct Background {
    pub picture: Option<Picture>,
    source: String,
    recv: Option<Pending>,
}

impl Background {
    pub fn update(&mut self, path: &str) -> bool {
        if self.source != path {
            *self = Self { source: path.to_owned(), ..Default::default() };
            if !path.is_empty() && super::local(path) {
                self.recv = Some(Pending::picture(path.to_owned()));
            }
            return true;
        }
        if let Some(result) = self.recv.as_ref().and_then(Pending::poll) {
            self.recv = None;
            if let Ok(Loaded::Photo(picture)) = result { self.picture = Some(picture); }
            return true;
        }
        false
    }
}
