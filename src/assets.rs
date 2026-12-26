use crate::{file_ops::Row, model::{Monitor, PanelConfig}};
use std::{
    collections::{HashMap, HashSet, VecDeque}, mem::size_of, sync::{atomic::{AtomicU64, Ordering}, mpsc}, thread,
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{RECT, SIZE},
        Graphics::Gdi::*,
        System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, IBindCtx, CLSCTX_ALL, COINIT_APARTMENTTHREADED},
        UI::{
            Shell::{DesktopWallpaper, IDesktopWallpaper, IShellItemImageFactory, SHCreateItemFromParsingName,
                SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY, SIIGBF_INCACHEONLY},
            WindowsAndMessaging::{SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS},
        },
    },
};

pub fn dib_info(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: width, biHeight: -height,
            biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
        },
        ..Default::default()
    }
}

pub struct Pixels {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

impl Pixels {
    pub fn new(width: u32, height: u32, bytes: Vec<u8>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed), width, height, bytes }
    }
}

#[derive(Clone, Eq, PartialEq, Hash)]
struct Key {
    path: String,
    size: i32,
    image: bool,
    cached_only: bool,
    revision: u64,
    frost: bool,
}

unsafe fn copy_bitmap(bitmap: HBITMAP) -> Option<Pixels> {
    let mut b = BITMAP::default();
    if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&mut b as *mut BITMAP).cast())) == 0 { return None; }
    let (w, h) = (b.bmWidth, b.bmHeight.checked_abs()?);
    if !(1..=2048).contains(&w) || !(1..=2048).contains(&h) { return None; }
    let mut bytes = vec![0u8; (w * h * 4) as usize];
    let dc = CreateCompatibleDC(None);
    if dc.is_invalid() { return None; }
    let mut info = dib_info(w, h);
    let read = GetDIBits(dc, bitmap, 0, h as u32, Some(bytes.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
    let _ = DeleteDC(dc);
    if read != h { return None; }
    let opaque = bytes.chunks_exact(4).all(|p| p[3] == 0);
    let straight = !opaque && bytes.chunks_exact(4).any(|p| p[..3].iter().any(|v| *v > p[3]));
    for p in bytes.chunks_exact_mut(4) {
        if opaque { p[3] = 255; }
        if straight {
            let alpha = p[3] as u16;
            for c in &mut p[..3] { *c = ((*c as u16 * alpha + 127) / 255) as u8; }
        }
    }
    Some(Pixels::new(w as u32, h as u32, bytes))
}

fn extract(key: &Key) -> Option<Pixels> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(&key.path), None::<&IBindCtx>).ok()?;
        let size = SIZE { cx: key.size, cy: key.size };
        let icon = if key.cached_only { SIIGBF_INCACHEONLY | SIIGBF_ICONONLY } else { SIIGBF_ICONONLY };
        let bitmap = if key.frost { factory.GetImage(size, SIIGBF_THUMBNAILONLY) }
            else if key.image { factory.GetImage(size, SIIGBF_THUMBNAILONLY).or_else(|_| factory.GetImage(size, icon)) }
            else { factory.GetImage(size, icon) }.ok()?;
        let data = copy_bitmap(bitmap);
        let _ = DeleteObject(bitmap.into());
        let data = data?;
        let max = data.width.max(data.height);
        if !key.frost && max <= key.size as u32 { return Some(data); }
        let buffer = image::RgbaImage::from_raw(data.width, data.height, data.bytes)?;
        let image = if max > key.size as u32 {
            let scale = |v: u32| (v * key.size as u32 / max).max(1);
            image::imageops::thumbnail(&buffer, scale(data.width), scale(data.height))
        } else { buffer };
        let image = if key.frost { image::imageops::blur(&image, 4.) } else { image };
        Some(Pixels::new(image.width(), image.height(), image.into_raw()))
    }
}

pub struct Assets {
    send: mpsc::SyncSender<Key>,
    recv: mpsc::Receiver<(Key, Option<Pixels>)>,
    loading: HashSet<Key>,
    items: HashMap<Key, Option<Pixels>>,
    order: VecDeque<Key>,
    bytes: usize,
    wallpapers: Vec<(Option<RECT>, Key)>,
    pub sampled: bool,
}

impl Assets {
    pub fn new() -> Self {
        let (send, jobs) = mpsc::sync_channel::<Key>(384);
        let (ready, recv) = mpsc::sync_channel(16);
        thread::spawn(move || unsafe {
            let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            while let Ok(key) = jobs.recv() {
                let image = extract(&key);
                if ready.send((key, image)).is_err() { break; }
            }
            if initialized { CoUninitialize(); }
        });
        Self { send, recv, loading: HashSet::new(), items: HashMap::new(), order: VecDeque::new(),
            bytes: 0, wallpapers: vec![], sampled: false }
    }

    fn add_wallpaper(&mut self, bounds: Option<RECT>, path: &str) {
        if path.is_empty() || !crate::model::valid_path(path) { return; }
        let row = Row::read(path);
        if row.cloud || row.missing || row.inaccessible || row.is_dir { return; }
        let key = Key { path: row.path, size: 192, image: true, cached_only: false, revision: row.modified, frost: true };
        self.request(&key);
        self.wallpapers.push((bounds, key));
    }

    pub fn refresh_wallpaper(&mut self) {
        self.sampled = true;
        self.wallpapers.clear();
        unsafe {
            let service: windows::core::Result<IDesktopWallpaper> = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL);
            if let Ok(wallpaper) = service {
                for n in 0..wallpaper.GetMonitorDevicePathCount().unwrap_or(0).min(64) {
                    let Ok(raw) = wallpaper.GetMonitorDevicePathAt(n) else { continue };
                    let id = HSTRING::from(crate::shell::take(raw));
                    let Ok(rect) = wallpaper.GetMonitorRECT(&id) else { continue };
                    if let Ok(path) = wallpaper.GetWallpaper(&id) { self.add_wallpaper(Some(rect), &crate::shell::take(path)); }
                }
            }
        }
        if !self.wallpapers.is_empty() { return; }
        let mut path = vec![0u16; 32768];
        let result = unsafe {
            SystemParametersInfoW(SPI_GETDESKWALLPAPER, path.len() as u32, Some(path.as_mut_ptr().cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
        };
        if result.is_err() { return; }
        let len = path.iter().position(|v| *v == 0).unwrap_or(0);
        self.add_wallpaper(None, &String::from_utf16_lossy(&path[..len]));
    }

    fn request(&mut self, key: &Key) {
        if !self.loading.contains(key) && !self.items.contains_key(key) && self.send.try_send(key.clone()).is_ok() {
            self.loading.insert(key.clone());
        }
    }

    pub fn get(&mut self, row: &Row, size: i32, thumb: bool) -> Option<&Pixels> {
        if row.missing || row.inaccessible { return None; }
        let key = Key {
            path: row.path.clone(), size: size.clamp(16, 256), image: thumb && row.image(),
            cached_only: row.cloud, revision: row.modified ^ row.size.rotate_left(32), frost: false,
        };
        self.request(&key);
        self.items.get(&key)?.as_ref()
    }

    pub fn release_icons(&mut self) {
        self.items.retain(|k, _| self.wallpapers.iter().any(|(_, wall)| wall == k));
        self.order.retain(|k| self.items.contains_key(k));
        self.bytes = self.items.values().flatten().map(|image| image.bytes.len()).sum();
    }

    pub fn drain(&mut self, hidden: bool) -> HashSet<String> {
        let mut changed = HashSet::new();
        for (key, data) in self.recv.try_iter().take(96) {
            self.loading.remove(&key);
            if hidden && !key.frost { continue; }
            changed.insert(key.path.clone());
            self.bytes += data.as_ref().map_or(0, |i| i.bytes.len());
            self.order.push_back(key.clone());
            self.items.insert(key, data);
        }
        let mut remaining = self.order.len();
        while remaining > 0 && (self.order.len() > 4096 || self.bytes > 40 * 1024 * 1024) {
            remaining -= 1;
            let Some(old) = self.order.pop_front() else { break };
            if self.wallpapers.iter().any(|(_, k)| *k == old) { self.order.push_back(old); continue; }
            if let Some(Some(data)) = self.items.remove(&old) { self.bytes -= data.bytes.len(); }
        }
        if self.wallpapers.iter().any(|(_, k)| changed.contains(&k.path)) { changed.insert(String::new()); }
        changed
    }

    pub fn wallpaper(&self, m: &Monitor) -> Option<&Pixels> {
        let (cx, cy) = (m.x + m.w / 2, m.y + m.h / 2);
        let (_, key) = self.wallpapers.iter().find(|(bounds, _)| bounds.is_none_or(|r| {
            cx >= r.left && cx < r.right && cy >= r.top && cy < r.bottom
        }))?;
        self.items.get(key)?.as_ref()
    }

    // 取面板覆盖范围的 5×5 个样本，避免单点恰好位于壁纸中的文字或高光。
    pub fn light(&self, m: &Monitor, p: &PanelConfig) -> Option<f32> {
        let image = self.wallpaper(m)?;
        let mut total = 0.;
        for row in 0..5 {
            for col in 0..5 {
                let x = (p.x - m.x + (col * 2 + 1) * p.width / 10).clamp(0, m.w - 1) as usize;
                let y = (p.y - m.y + (row * 2 + 1) * p.height / 10).clamp(0, m.h - 1) as usize;
                let i = (y * image.height as usize / m.h as usize * image.width as usize + x * image.width as usize / m.w as usize) * 4;
                let b = &image.bytes[i..i + 3];
                total += 0.072 * b[0] as f32 + 0.715 * b[1] as f32 + 0.213 * b[2] as f32;
            }
        }
        Some(total / (25. * 255.))
    }
}
