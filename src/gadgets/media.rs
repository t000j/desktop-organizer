use super::gallery::{decode, read_limited, Picture};
use crate::AppResult;
use std::{path::Path, sync::{mpsc, Arc}, thread, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Storage::Streams::DataReader,
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport { Previous, Toggle, Next, Seek(u16) }

fn seek_range(session: &Session) -> Option<(i64, i64)> {
    let t = session.GetTimelineProperties().ok()?;
    let start = t.StartTime().ok()?.Duration;
    let end = t.EndTime().ok()?.Duration;
    (end > start && end.checked_sub(start)? <= 7 * 86400 * 10_000_000).then_some((start, end))
}

fn transport(session: &Session, action: Transport) -> AppResult {
    let changed = match action {
        Transport::Previous => session.TrySkipPreviousAsync()?.join()?,
        Transport::Next => session.TrySkipNextAsync()?.join()?,
        Transport::Toggle => {
            let status = session.GetPlaybackInfo()?;
            if status.Controls()?.IsPlayPauseToggleEnabled()? { session.TryTogglePlayPauseAsync()?.join()? }
            else if status.PlaybackStatus()? == Status::Playing { session.TryPauseAsync()?.join()? }
            else { session.TryPlayAsync()?.join()? }
        }
        Transport::Seek(per_mille) => {
            let (start, end) = seek_range(session).ok_or("播放器没有提供可用的时长")?;
            let target = start + (end - start) * per_mille.min(1000) as i64 / 1000;
            session.TryChangePlaybackPositionAsync(target)?.join()?
        }
    };
    if changed { Ok(()) } else { Err("当前播放器不支持此项控制".into()) }
}

fn cover(props: &Properties) -> Option<Picture> {
    let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if !(1..=8 * 1024 * 1024).contains(&size) { return None; }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    if reader.LoadAsync(size as u32).ok()?.join().ok()? != size as u32 { return None; }
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    decode(bytes, 480).ok()
}

#[derive(Default, Clone)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub app: String,
    pub status: String,
    pub playing: bool,
    pub seekable: bool,
    pub length: u64,
    pub cover: Option<Arc<Picture>>,
    position: u64,
    sampled: Option<Instant>,
    rate: f64,
}

impl Song {
    pub fn position(&self) -> u64 {
        let elapsed = if self.playing { self.sampled.map_or(0, |t| (t.elapsed().as_secs_f64() * 1000. * self.rate) as u64) } else { 0 };
        let pos = self.position.saturating_add(elapsed);
        if self.length == 0 { pos } else { pos.min(self.length) }
    }

    fn snapshot(session: &Session, old: &Self, retry_cover: bool) -> AppResult<Self> {
        let info = session.GetPlaybackInfo()?;
        let playing = info.PlaybackStatus()? == Status::Playing;
        let rate = info.PlaybackRate().and_then(|v| v.Value()).unwrap_or(1.0).clamp(0., 8.);
        let props = session.TryGetMediaPropertiesAsync()?.join()?;
        let app = session.SourceAppUserModelId().unwrap_or_default().to_string();
        let title = props.Title().unwrap_or_default().to_string();
        let artist = props.Artist().unwrap_or_default().to_string();
        let same = (old.app.as_str(), old.title.as_str(), old.artist.as_str()) == (app.as_str(), title.as_str(), artist.as_str());
        let image = if same && (old.cover.is_some() || !retry_cover) { old.cover.clone() } else { cover(&props).map(Arc::new) };
        let mut song = Self { app, title, artist, playing, rate, cover: image, sampled: Some(Instant::now()), ..Default::default() };
        if let Ok(timeline) = session.GetTimelineProperties() {
            let start = timeline.StartTime().map_or(0, |s| s.Duration);
            let end = timeline.EndTime().map_or(0, |s| s.Duration);
            song.length = end.saturating_sub(start).max(0) as u64 / 10000;
            song.position = timeline.Position().map_or(0, |v| v.Duration.saturating_sub(start).max(0) as u64 / 10000);
            song.seekable = song.length > 0 && info.Controls().and_then(|v| v.IsPlaybackPositionEnabled()).unwrap_or(false);
            if playing && song.length > 0 {
                if let Ok(updated) = timeline.LastUpdatedTime() {
                    let stamp = (updated.UniversalTime / 10000).saturating_sub(11_644_473_600_000);
                    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
                    let elapsed = now.saturating_sub(stamp);
                    if (0..=86_400_000).contains(&elapsed) {
                        song.position = song.position.saturating_add((elapsed as f64 * rate) as u64).min(song.length);
                    }
                }
            }
        }
        Ok(song)
    }
}

struct Worker {
    tx: mpsc::SyncSender<Transport>,
    rx: mpsc::Receiver<(Song, Option<String>)>,
}

impl Worker {
    fn new() -> Self {
        let (tx, commands) = mpsc::sync_channel(8);
        let (send, rx) = mpsc::sync_channel(2);
        thread::spawn(move || {
            let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            let mut manager = None;
            let mut song = Song::default();
            let mut action = None;
            let mut samples = 0u32;
            loop {
                if manager.is_none() { manager = Manager::RequestAsync().and_then(|job| job.join()).ok(); }
                let session = manager.as_ref().and_then(|m| m.GetCurrentSession().ok());
                let mut error = None;
                if let Some(session) = session {
                    if let Some(control) = action.take() {
                        if let Err(e) = transport(&session, control) { error = Some(e.to_string()); }
                    }
                    song = Song::snapshot(&session, &song, samples % 10 == 0).unwrap_or_else(|_| {
                        Song { status: "暂时无法读取媒体信息".into(), ..Default::default() }
                    });
                } else {
                    let msg = if manager.is_some() { "等待播放器开始播放" } else { "系统媒体服务不可用" };
                    song = Song { status: msg.into(), ..Default::default() };
                    if action.take().is_some() { error = Some(msg.into()); }
                    if samples % 6 == 5 { manager = None; }
                }
                samples = samples.wrapping_add(1);
                let wait = if song.playing { 1100 } else { 2100 };
                if send.send((song.clone(), error)).is_err() { break; }
                match commands.recv_timeout(Duration::from_millis(wait)) {
                    Ok(cmd) => action = Some(cmd),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            drop(manager);
            if initialized { unsafe { RoUninitialize(); } }
        });
        Self { tx, rx }
    }
}

#[derive(Default)]
pub struct Player {
    worker: Option<Worker>,
    pub song: Song,
    pub angle: f32,
    rotation: Option<Instant>,
}

impl Player {
    pub fn send(&self, action: Transport) -> AppResult {
        self.worker.as_ref().ok_or("音乐组件已停用")?.tx.try_send(action)?;
        Ok(())
    }

    pub fn update(&mut self, visible: bool, rotate: bool, notices: &mut Vec<String>) -> bool {
        if !visible { *self = Self::default(); return false; }
        let worker = self.worker.get_or_insert_with(Worker::new);
        let mut changed = false;
        while let Ok((song, error)) = worker.rx.try_recv() {
            if let Some(e) = error { notices.push(e); }
            let new_track = song.title != self.song.title || song.artist != self.song.artist || song.app != self.song.app;
            if new_track { self.angle = 0.; }
            changed |= new_track || self.song.status != song.status || self.song.playing != song.playing || self.song.seekable != song.seekable ||
                self.song.position() / 1000 != song.position() / 1000 || self.song.length != song.length ||
                self.song.cover.is_some() != song.cover.is_some();
            self.song = song;
        }
        if rotate && self.song.playing && self.song.cover.is_some() {
            let time = Instant::now();
            if let Some(start) = self.rotation.replace(time) {
                self.angle = (self.angle + time.duration_since(start).as_secs_f32() * 12.) % 360.;
            }
        } else { self.rotation = None; }
        changed
    }
}

// 只使用用户提供的本地 LRC，支持重复时间标记、全局毫秒偏移和 UTF-16 BOM。
fn lrc(path: &str) -> AppResult<Vec<(u64, String)>> {
    let bytes = read_limited(path, 512 * 1024)?;
    let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let words: Vec<_> = bytes[2..].chunks_exact(2).map(|v| if bytes[0] == 0xff {
            u16::from_le_bytes([v[0], v[1]])
        } else { u16::from_be_bytes([v[0], v[1]]) }).collect();
        String::from_utf16(&words)?
    } else { String::from_utf8(bytes)? };
    let mut rows = Vec::new();
    let mut offset: i64 = 0;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let mut tail = line.trim();
        let mut stamps = vec![];
        while let Some((stamp, rest)) = tail.strip_prefix('[').and_then(|v| v.split_once(']')) {
            tail = rest;
            let Some((min, sec)) = stamp.split_once(':') else { continue };
            if min == "offset" { offset = sec.trim().parse().unwrap_or_default(); continue; }
            if let (Ok(m), Ok(s)) = (min.parse::<u32>(), sec.parse::<f64>()) {
                if m < 1440 && (0.0..60.0).contains(&s) { stamps.push(m as i64 * 60_000 + (s * 1000.).round() as i64); }
            }
        }
        for stamp in stamps {
            if rows.len() >= 10000 { return Err("LRC 时间标记过多".into()); }
            rows.push((stamp, tail.trim().chars().take(320).collect::<String>()));
        }
    }
    rows.sort_by_key(|v| v.0);
    if rows.is_empty() { return Err("没有读到 LRC 时间标记".into()); }
    Ok(rows.into_iter().map(|(v, s)| (v.saturating_add(offset).max(0) as u64, s)).collect())
}

#[derive(Default)]
pub struct Lyrics {
    source: String,
    title: String,
    rows: Vec<(u64, String)>,
    cursor: usize,
    pub transition: Option<Instant>,
    error: String,
    recv: Option<mpsc::Receiver<Result<Vec<(u64, String)>, String>>>,
}

impl Lyrics {
    pub fn update(&mut self, source: &str, song: &Song, animate: bool) -> bool {
        if source.is_empty() || song.title.is_empty() {
            if self.source.is_empty() { return false; }
            *self = Self::default();
            return true;
        }
        if self.source != source || self.title != song.title {
            let path = if source.to_ascii_lowercase().ends_with(".lrc") { source.to_owned() } else {
                let title = song.title.replace(['/', '\\', '?', '<', '>', ':', '"', '*', '|'], "_");
                Path::new(source).join(format!("{title}.lrc")).to_string_lossy().into_owned()
            };
            let (send, recv) = mpsc::channel();
            *self = Self { source: source.into(), title: song.title.clone(), recv: Some(recv), ..Default::default() };
            thread::spawn(move || { let _ = send.send(lrc(&path).map_err(|e| e.to_string())); });
            return true;
        }
        let mut changed = self.transition.is_some();
        if !animate || self.transition.is_some_and(|t| t.elapsed().as_millis() >= 180) { self.transition = None; }
        if let Some(rx) = &self.recv {
            match rx.try_recv() {
                Ok(Ok(rows)) => self.rows = rows,
                Err(mpsc::TryRecvError::Empty) => return false,
                _ => self.error = "未找到可用的本地歌词".into(),
            }
            self.recv = None;
            changed = true;
        }
        let ms = song.position();
        let cursor = self.rows.partition_point(|(t, _)| *t <= ms);
        if self.cursor != cursor {
            self.transition = (animate && cursor == self.cursor + 1 && self.cursor > 0).then(Instant::now);
            self.cursor = cursor;
            changed = true;
        }
        changed
    }

    pub fn line(&self, offset: isize) -> &str {
        if self.cursor == 0 && offset == 0 { return &self.error; }
        self.cursor.checked_add_signed(offset - 1).and_then(|idx| self.rows.get(idx)).map_or("", |(_, text)| text.as_str())
    }
}
