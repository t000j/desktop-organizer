use crate::{config, model::{now, AppConfig}, AppResult};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::{HashMap, HashSet}, ffi::c_void, fs, ptr, sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex, mpsc}, thread};
use windows::{core::{w, Error, HSTRING, PCWSTR}, Win32::Networking::WinHttp::*};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct City {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl City {
    pub fn validate(&self) -> Result<(), String> {
        if !(-90.0..=90.0).contains(&self.latitude) || !(-180.0..=180.0).contains(&self.longitude)
            || self.name.trim().is_empty() || self.name.len() > 300 || self.name.chars().any(char::is_control) {
            return Err("请重新选择城市或填写正确的经纬度".into());
        }
        Ok(())
    }
    fn key(&self) -> String { format!("{:.4}_{:.4}", self.latitude, self.longitude) }
}

#[derive(Serialize, Deserialize)]
pub struct Day {
    pub date: String, pub code: u32, pub low: i32, pub high: i32,
}

impl Day {
    pub fn weekday(&self) -> &'static str {
        NaiveDate::parse_from_str(&self.date, "%Y-%m-%d").ok().map_or("—", |d| {
            ["周一", "周二", "周三", "周四", "周五", "周六", "周日"][d.weekday().num_days_from_monday() as usize]
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct Forecast {
    pub updated: u64, pub code: u32, pub day: bool, pub degrees: i32, pub air: Option<u32>,
    pub wind: i32, pub humidity: i32, pub days: Vec<Day>,
}

pub fn condition(code: u32) -> &'static str {
    match code {
        0 => "晴", 1 => "晴间多云", 2 => "多云", 3 => "阴", 45 | 48 => "雾",
        51..=55 => "毛毛雨", 56 | 57 | 66 | 67 => "冻雨", 61 => "小雨", 63 => "中雨", 65 => "大雨",
        71..=77 => "降雪", 80..=82 => "阵雨", 85 | 86 => "阵雪", 95..=99 => "雷暴", _ => "未知",
    }
}

// 仅请求固定的 Open-Meteo 服务，使用系统证书和代理，禁用重定向并限制响应大小。
struct Handle(*mut c_void);
impl Handle {
    fn take(handle: *mut c_void) -> AppResult<Self> {
        if handle.is_null() { Err(Error::from_thread().into()) } else { Ok(Self(handle)) }
    }
}
impl Drop for Handle {
    fn drop(&mut self) { unsafe { let _ = WinHttpCloseHandle(self.0); } }
}

fn get(host: &str, path: &str) -> AppResult<Value> {
    unsafe {
        let session = Handle::take(WinHttpOpen(w!("DesktopOrganizer/1"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 5000, 6000, 6000, 9000)?;
        let connection = Handle::take(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let req = Handle::take(WinHttpOpenRequest(connection.0, w!("GET"), &HSTRING::from(path),
            PCWSTR::null(), PCWSTR::null(), ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSetOption(Some(req.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()))?;
        WinHttpSetOption(Some(req.0), WINHTTP_OPTION_DECOMPRESSION, Some(&WINHTTP_DECOMPRESSION_FLAG_GZIP.to_ne_bytes()))?;
        WinHttpSendRequest(req.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(req.0, ptr::null_mut())?;
        let (mut status, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
            Some((&mut status as *mut u32).cast()), &mut len, ptr::null_mut())?;
        if status != 200 { return Err(format!("天气服务返回 HTTP {status}").into()); }
        let mut buffer = [0u8; 8192];
        let mut bytes = Vec::new();
        loop {
            let mut size = 0;
            WinHttpReadData(req.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut size)?;
            if size == 0 { break; }
            if bytes.len() + size as usize > 1024 * 1024 { return Err("天气响应过大".into()); }
            bytes.extend_from_slice(&buffer[..size as usize]);
        }
        Ok(serde_json::from_slice(&bytes)?)
    }
}

fn search(query: &str) -> AppResult<Vec<City>> {
    let mut escaped = String::new();
    for b in query.as_bytes() { escaped.push_str(&format!("%{b:02X}")); }
    let root = get("geocoding-api.open-meteo.com", &format!("/v1/search?name={escaped}&count=10&language=zh&format=json"))?;
    let mut cities = vec![];
    for item in root["results"].as_array().into_iter().flatten() {
        let (Some(lat), Some(lon)) = (item["latitude"].as_f64(), item["longitude"].as_f64()) else { continue };
        let mut names: Vec<&str> = ["name", "admin1", "country"].iter().filter_map(|&k| item[k].as_str()).collect();
        names.dedup();
        let city = City { name: names.join(" · "), latitude: lat, longitude: lon };
        if city.validate().is_ok() { cities.push(city); }
    }
    Ok(cities)
}

static CACHE_WRITE: Mutex<()> = Mutex::new(());

// 权限关闭后再清除，和后台写入互斥。只处理本程序按经纬度生成的预报文件。
pub fn clear_cache() -> AppResult<usize> {
    let _guard = CACHE_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = config::local_dir().join("weather");
    if !dir.try_exists()? { return Ok(0); }
    if !dir.symlink_metadata()?.file_type().is_dir() { return Err("天气缓存目录异常，已停止清理".into()); }
    let mut count = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() { continue; }
        let path = entry.path();
        if path.extension().is_none_or(|v| v != "json") { continue; }
        let Some(key) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        let Some((lat, lon)) = key.split_once('_') else { continue };
        let (Ok(lat), Ok(lon)) = (lat.parse::<f64>(), lon.parse::<f64>()) else { continue };
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) || format!("{lat:.4}_{lon:.4}") != key { continue; }
        fs::remove_file(path)?;
        count += 1;
    }
    Ok(count)
}

fn forecast(city: &City, cancelled: &AtomicBool) -> AppResult<Forecast> {
    if cancelled.load(Ordering::Acquire) { return Err("天气更新已取消".into()); }
    let coords = format!("latitude={:.4}&longitude={:.4}", city.latitude, city.longitude);
    let current = "temperature_2m,weather_code,is_day,wind_speed_10m,relative_humidity_2m";
    let daily = "weather_code,temperature_2m_min,temperature_2m_max";
    let main = get("api.open-meteo.com", &format!("/v1/forecast?{coords}&current={current}&daily={daily}&timezone=auto&forecast_days=7"))?;
    let today = &main["current"];
    let daily = &main["daily"];
    let number = |v: &Value| -> AppResult<i32> { Ok(v.as_f64().ok_or("天气数据不完整")?.round() as i32) };
    let mut days = vec![];
    for n in 0usize..7 {
        days.push(Day {
            date: daily["time"][n].as_str().ok_or("预报日期不完整")?.to_owned(), code: number(&daily["weather_code"][n])? as u32,
            low: number(&daily["temperature_2m_min"][n])?, high: number(&daily["temperature_2m_max"][n])?,
        });
    }
    let mut result = Forecast {
        updated: now(), code: number(&today["weather_code"])? as u32, degrees: number(&today["temperature_2m"])?,
        day: today["is_day"] == 1, wind: number(&today["wind_speed_10m"])?, humidity: number(&today["relative_humidity_2m"])?,
        days, air: None,
    };
    if cancelled.load(Ordering::Acquire) { return Err("天气更新已取消".into()); }
    let air = get("air-quality-api.open-meteo.com", &format!("/v1/air-quality?{coords}&current=us_aqi&timezone=auto"));
    result.air = air.ok().and_then(|v| v["current"]["us_aqi"].as_f64()).map(|n| n.round() as u32);
    Ok(result)
}

#[derive(Default)]
pub struct Slot {
    pub data: Option<Forecast>,
    pub error: String,
    next: u64,
    loading: Option<mpsc::Receiver<Result<Forecast, String>>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Slot {
    fn drop(&mut self) { self.cancelled.store(true, Ordering::Release); }
}

type CityResults = Result<Vec<City>, String>;

#[derive(Default)]
pub struct Weather {
    slots: HashMap<String, Slot>,
    lookup: Option<(String, String, mpsc::Receiver<CityResults>)>,
}

impl Weather {
    pub fn get(&self, city: &City) -> Option<&Slot> { self.slots.get(&city.key()) }

    pub fn lookup(&mut self, id: &str, query: &str) -> AppResult {
        if self.lookup.is_some() { return Err("城市查询正在进行，请稍候".into()); }
        if !(2..=64).contains(&query.chars().count()) { return Err("请输入 2 到 64 个字符的城市名或拼音".into()); }
        let query = query.to_owned();
        let (send, recv) = mpsc::channel();
        self.lookup = Some((id.to_owned(), query.clone(), recv));
        thread::spawn(move || { let _ = send.send(search(&query).map_err(|e| e.to_string())); });
        Ok(())
    }

    pub fn cities(&mut self) -> Option<(String, String, CityResults)> {
        let result = match self.lookup.as_ref()?.2.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err("城市查询已中断".into()),
        };
        let (id, q, _) = self.lookup.take()?;
        Some((id, q, result))
    }

    pub fn refresh(&mut self, city: &City) {
        if let Some(slot) = self.slots.get_mut(&city.key()) { slot.next = 0; }
    }

    pub fn update(&mut self, cfg: &AppConfig) -> bool {
        if !cfg.preferences.weather { *self = Self::default(); return false; }
        let mut keys = HashSet::new();
        let mut changed = false;
        let mut jobs = self.slots.values().filter(|s| s.loading.is_some()).count();
        let t = now();
        for panel in cfg.space.panels.iter().filter(|p| !cfg.hidden && p.visible() && !p.collapsed && p.widget.as_deref() == Some("weather")) {
            let Some(city) = panel.options.city.as_ref() else { continue };
            let key = city.key();
            if !keys.insert(key.clone()) { continue; }
            let file = config::local_dir().join("weather").join(format!("{key}.json"));
            let slot = self.slots.entry(key).or_insert_with(|| {
                let data: Option<Forecast> = config::read::<Forecast>(&file).ok().filter(|d| d.updated <= t);
                let next = data.as_ref().map_or(0, |d| d.updated.saturating_add(1800));
                let mut slot = Slot::default();
                slot.data = data;
                slot.next = next;
                slot
            });
            if let Some(rx) = &slot.loading {
                let response = match rx.try_recv() {
                    Ok(v) => v,
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(_) => Err("天气更新中断".into()),
                };
                slot.loading = None;
                jobs = jobs.saturating_sub(1);
                changed = true;
                match response {
                    Ok(data) => {
                        slot.data = Some(data);
                        slot.next = t + 1800;
                        slot.error.clear();
                    }
                    Err(e) => { slot.error = e; slot.next = t + 300; }
                }
            }
            if t >= slot.next && jobs < 2 {
                let (send, recv) = mpsc::channel();
                slot.loading = Some(recv);
                jobs += 1;
                let city = city.clone();
                let cancelled = slot.cancelled.clone();
                thread::spawn(move || {
                    let result = forecast(&city, &cancelled).map_err(|e| e.to_string());
                    if cancelled.load(Ordering::Acquire) { return; }
                    if let Ok(data) = &result {
                        let _guard = CACHE_WRITE.lock().unwrap_or_else(|e| e.into_inner());
                        if !cancelled.load(Ordering::Acquire) { let _ = config::write(&file, data); }
                    }
                    let _ = send.send(result);
                });
            }
        }
        self.slots.retain(|key, _| keys.contains(key));
        changed
    }
}
