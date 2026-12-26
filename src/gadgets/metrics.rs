use std::{collections::HashMap, env, mem::size_of, path::Path, ptr, sync::mpsc, thread, time::{Duration, Instant}};
use windows::{
    core::{w, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, FILETIME},
        NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_ROW2},
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::{
            Performance::*,
            SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{GetSystemTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        UI::{Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO}, WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId}},
    },
};

// 用户授权后只取进程文件名，不记录窗口标题、键盘内容、完整路径或文档名。
pub fn foreground() -> Option<String> {
    unsafe {
        let mut idle = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
        if !GetLastInputInfo(&mut idle).as_bool() || (GetTickCount64() as u32).wrapping_sub(idle.dwTime) > 60_000 { return None; }
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == 0 { return None; }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut name = [0u16; 2048];
        let mut len = name.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_FORMAT(0), PWSTR(name.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        result.ok()?;
        let path = String::from_utf16_lossy(&name[..len as usize]);
        let app = Path::new(&path).file_name()?.to_string_lossy().into_owned();
        (!app.eq_ignore_ascii_case("LockApp.exe")).then_some(app)
    }
}

struct Gpu { query: PDH_HQUERY, counter: PDH_HCOUNTER }

impl Gpu {
    fn new() -> Option<Self> {
        let mut gpu = Self { query: PDH_HQUERY::default(), counter: PDH_HCOUNTER::default() };
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut gpu.query) != 0 { return None; }
            if PdhAddEnglishCounterW(gpu.query, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut gpu.counter) != 0 { return None; }
        }
        Some(gpu)
    }

    fn sample(&self) -> Option<u32> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 { return None; }
            let (mut bytes, mut count) = (0, 0);
            PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None);
            if bytes == 0 || bytes > 16 * 1024 * 1024 { return None; }
            let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
            let data = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, Some(data)) != 0
                || count as usize > buf.len() * 8 / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() { return None; }
            let mut engines = HashMap::<String, f64>::new();
            for item in std::slice::from_raw_parts(data, count as usize) {
                if item.FmtValue.CStatus > 1 || item.szName.is_null() { continue; }
                let name = item.szName.to_string().ok()?;
                let engine = name.split_once("_luid_").map_or(name.as_str(), |(_, rest)| rest);
                *engines.entry(engine.to_owned()).or_default() += item.FmtValue.Anonymous.doubleValue;
            }
            engines.into_values().reduce(f64::max).map(|v| v.round().clamp(0., 100.) as u32)
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if !self.query.is_invalid() { unsafe { PdhCloseQuery(self.query); } }
    }
}

type Network = HashMap<u32, (u64, u64)>;

fn network() -> Option<Network> {
    unsafe {
        let mut table = ptr::null_mut();
        if GetIfTable2(&mut table) != ERROR_SUCCESS || table.is_null() { return None; }
        let list = std::slice::from_raw_parts(ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(), (*table).NumEntries as usize);
        let data = list.iter().filter(|r| r.OperStatus.0 == 1 && !matches!(r.Type, 24 | 131))
            .map(|r| (r.InterfaceIndex, (r.InOctets, r.OutOctets))).collect();
        FreeMibTable(table.cast());
        Some(data)
    }
}

fn cpu() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()?; }
    let ticks = |v: FILETIME| (v.dwHighDateTime as u64) << 32 | v.dwLowDateTime as u64;
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

fn disk() -> Option<u32> {
    let root = format!("{}\\", env::var("SystemDrive").ok()?);
    let (mut total, mut free) = (0, 0);
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(root), None, Some(&mut total), Some(&mut free)).ok()?; }
    Some((total.saturating_sub(free) as f64 * 100. / total.max(1) as f64).round() as u32)
}

fn speed(bytes: f64) -> String {
    if bytes >= 1048576. { format!("{:.1} MB/s", bytes / 1048576.) } else { format!("{:.0} KB/s", bytes / 1024.) }
}

#[derive(Default)]
pub struct Snapshot {
    pub cpu: Option<u32>, pub memory: Option<u32>, pub gpu: Option<u32>, pub disk: Option<u32>, pub speed: String,
}

#[derive(Default)]
pub struct Monitor {
    pub data: Snapshot,
    pub recent: std::collections::VecDeque<[Option<u32>; 4]>,
    recv: Option<mpsc::Receiver<Snapshot>>,
}

impl Monitor {
    pub fn update(&mut self, visible: bool) -> bool {
        if !visible {
            self.recv = None;
            self.recent.clear();
            self.data = Snapshot::default();
            return false;
        }
        let recv = self.recv.get_or_insert_with(|| {
            let (tx, rx) = mpsc::sync_channel(1);
            thread::spawn(move || {
                let gpu = Gpu::new();
                let mut prev_cpu: Option<(u64, u64)> = None;
                let mut prev_net: Option<(Instant, Network)> = None;
                loop {
                    let mut stats = Snapshot { gpu: gpu.as_ref().and_then(Gpu::sample), disk: disk(), ..Default::default() };
                    let mut mem = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
                    stats.memory = unsafe { GlobalMemoryStatusEx(&mut mem) }.ok().map(|_| mem.dwMemoryLoad);
                    if let Some((idle, total)) = cpu() {
                        stats.cpu = prev_cpu.replace((idle, total)).and_then(|(i, t)| {
                            let all = total.checked_sub(t)?;
                            Some((all.saturating_sub(idle.checked_sub(i)?).saturating_mul(100) / all.max(1)) as u32)
                        });
                    }
                    if let Some(current) = network() {
                        let time = Instant::now();
                        if let Some((last, old)) = &prev_net {
                            let seconds = time.duration_since(*last).as_secs_f64().max(0.01);
                            let (mut rx, mut tx) = (0., 0.);
                            for (idx, (down, up)) in &current {
                                if let Some((a, b)) = old.get(idx) {
                                    rx += down.saturating_sub(*a) as f64;
                                    tx += up.saturating_sub(*b) as f64;
                                }
                            }
                            stats.speed = format!("↓  {}      ↑  {}", speed(rx / seconds), speed(tx / seconds));
                        }
                        prev_net = Some((time, current));
                    }
                    if tx.send(stats).is_err() { break; }
                    thread::sleep(Duration::from_secs(1));
                }
            });
            rx
        });
        match recv.try_recv() {
            Ok(data) => {
                if self.recent.len() == 36 { self.recent.pop_front(); }
                self.recent.push_back([data.cpu, data.gpu, data.memory, data.disk]);
                self.data = data;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => { *self = Self::default(); true }
        }
    }
}
