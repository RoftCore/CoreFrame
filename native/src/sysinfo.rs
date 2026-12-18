//! Live system data for the System Monitor / Process Manager cards.
//!
//! Two sources, host first (see main.rs): the real `system_monitor` /
//! `process_manager` extension actions when installed, and this module's
//! local sampling otherwise. Local sampling used to read /proc only, so on
//! Windows both cards were dead (zeros, plus a hardcoded disk %). Now:
//!   Linux   /proc/stat + /proc/meminfo + statvfs("/") + /proc/<pid>
//!   Windows GetSystemTimes + GlobalMemoryStatusEx +
//!           GetDiskFreeSpaceExW("C:\\") + Toolhelp32 process snapshot
//!           (plain kernel32 FFI, no new crates)
//! Anything unavailable stays None and the card paints "N/A" - never an
//! invented zero.

use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct ProcInfo {
    pub name: String,
    pub cpu: f32,
    pub mem: f32,
}

#[derive(Clone, Debug, Default)]
pub struct SysSample {
    pub cpu_pct: Option<f32>,
    pub ram_used_gb: Option<f32>,
    pub ram_total_gb: Option<f32>,
    pub disk_pct: Option<f32>,
    pub gpu_pct: Option<f32>,
    pub procs: Vec<ProcInfo>,
    pub proc_count: usize,
}

impl SysSample {
    pub fn ram_pct(&self) -> Option<f32> {
        match (self.ram_used_gb, self.ram_total_gb) {
            (Some(used), Some(total)) if total > 0.0 =>
                Some(100.0 * used / total),
            _ => None,
        }
    }

    /// Overlay host-extension values on the local sample: a field the
    /// host reported wins, a field it did not keeps the local reading.
    pub fn overlay(&mut self, host: &SysSample) {
        if host.cpu_pct.is_some() { self.cpu_pct = host.cpu_pct; }
        if host.ram_used_gb.is_some() { self.ram_used_gb = host.ram_used_gb; }
        if host.ram_total_gb.is_some() {
            self.ram_total_gb = host.ram_total_gb;
        }
        if host.disk_pct.is_some() { self.disk_pct = host.disk_pct; }
        if host.gpu_pct.is_some() { self.gpu_pct = host.gpu_pct; }
        if !host.procs.is_empty() {
            // A host extension that cannot keep state between calls
            // (fresh runner per action) reports cpu 0.0 for every row;
            // that is "unknown", not "idle". Fill those from the local
            // sampler by name instead of painting invented zeros.
            let local = std::mem::take(&mut self.procs);
            self.procs = host.procs.iter().map(|row| {
                let mut row = row.clone();
                if row.cpu == 0.0 {
                    if let Some(l) = local.iter()
                        .find(|l| l.name == row.name) {
                        row.cpu = l.cpu;
                    }
                }
                row
            }).collect();
            self.proc_count = host.proc_count.max(host.procs.len());
        }
    }
}

/// Stateful sampler: CPU % is a delta between two polls.
#[derive(Default)]
pub struct SysPoller {
    prev_cpu: (u64, u64),
    prev_proc_ticks: HashMap<u32, u64>,
    #[cfg(windows)]
    prev_wall: Option<std::time::Instant>,
}

impl SysPoller {
    pub fn poll(&mut self) -> SysSample {
        #[cfg(target_os = "linux")]
        { self.poll_linux() }
        #[cfg(windows)]
        { self.poll_windows() }
        #[cfg(not(any(target_os = "linux", windows)))]
        { SysSample::default() }
    }
}

// ---- Linux: /proc, the same source the web cards' backend reads ----
#[cfg(target_os = "linux")]
impl SysPoller {
    fn poll_linux(&mut self) -> SysSample {
        let mut out = SysSample::default();
        if let Ok(stat) = std::fs::read_to_string("/proc/stat") {
            if let Some(line) = stat.lines().next() {
                let v: Vec<u64> = line.split_whitespace().skip(1)
                    .filter_map(|s| s.parse().ok()).collect();
                if v.len() >= 5 {
                    let idle = v[3] + v[4];
                    let total: u64 = v.iter().sum();
                    let (pi, pt) = self.prev_cpu;
                    if pt > 0 && total > pt {
                        let dt = (total - pt) as f32;
                        out.cpu_pct = Some(
                            (100.0 * (1.0 - (idle - pi) as f32 / dt))
                                .clamp(0.0, 100.0));
                    }
                    self.prev_cpu = (idle, total);
                }
            }
        }
        if let Ok(mem) = std::fs::read_to_string("/proc/meminfo") {
            let get = |k: &str| mem.lines().find(|l| l.starts_with(k))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse::<f32>().ok());
            if let (Some(total), Some(avail)) =
                (get("MemTotal:"), get("MemAvailable:")) {
                out.ram_total_gb = Some(total / 1_048_576.0);
                out.ram_used_gb = Some((total - avail) / 1_048_576.0);
            }
        }
        out.disk_pct = disk_pct_statvfs("/");

        // Processes grouped by name, like the web Process Manager.
        let ram_total = out.ram_total_gb.unwrap_or(0.0);
        let mut by_name: HashMap<String, (f32, u64, usize)> = HashMap::new();
        let mut ticks_now: HashMap<u32, u64> = HashMap::new();
        let mut count = 0usize;
        if let Ok(rd) = std::fs::read_dir("/proc") {
            for e in rd.flatten() {
                let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>()
                    else { continue };
                let base = e.path();
                let comm = std::fs::read_to_string(base.join("comm"))
                    .map(|s| s.trim().to_string()).unwrap_or_default();
                if comm.is_empty() { continue; }
                count += 1;
                let rss_kb = std::fs::read_to_string(base.join("status")).ok()
                    .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS:"))
                        .and_then(|l| l.split_whitespace().nth(1))
                        .and_then(|v| v.parse::<f32>().ok())).unwrap_or(0.0);
                let mem = if ram_total > 0.0 {
                    100.0 * (rss_kb / 1_048_576.0) / ram_total
                } else { 0.0 };
                // utime+stime (fields 14+15 of /proc/<pid>/stat)
                let ticks = std::fs::read_to_string(base.join("stat")).ok()
                    .and_then(|s| {
                        let rest = s.rsplit(") ").next()?.to_string();
                        let f: Vec<&str> = rest.split_whitespace().collect();
                        let u: u64 = f.get(11)?.parse().ok()?;
                        let st: u64 = f.get(12)?.parse().ok()?;
                        Some(u + st)
                    }).unwrap_or(0);
                ticks_now.insert(pid, ticks);
                let delta = ticks.saturating_sub(
                    *self.prev_proc_ticks.get(&pid).unwrap_or(&ticks));
                let entry = by_name.entry(comm).or_insert((0.0, 0, 0));
                entry.0 += mem;
                entry.1 += delta;
                entry.2 += 1;
            }
        }
        self.prev_proc_ticks = ticks_now;
        out.proc_count = count;
        let ncpu = std::thread::available_parallelism()
            .map(|n| n.get()).unwrap_or(1) as f32;
        let dt = 200.0f32; // ~2 s at USER_HZ=100, per-core basis
        out.procs = finish_procs(by_name, dt, ncpu);
        out
    }
}

/// Real disk usage via statvfs(2) - replaces the old hardcoded 3.2%.
#[cfg(target_os = "linux")]
fn disk_pct_statvfs(path: &str) -> Option<f32> {
    #[repr(C)]
    struct Statvfs {
        f_bsize: u64,
        f_frsize: u64,
        f_blocks: u64,
        f_bfree: u64,
        f_bavail: u64,
        f_files: u64,
        f_ffree: u64,
        f_favail: u64,
        f_fsid: u64,
        f_flag: u64,
        f_namemax: u64,
        f_spare: [i32; 6],
    }
    extern "C" {
        fn statvfs(path: *const std::ffi::c_char, buf: *mut Statvfs) -> i32;
    }
    let cpath = std::ffi::CString::new(path).ok()?;
    let mut buf = Statvfs {
        f_bsize: 0, f_frsize: 0, f_blocks: 0, f_bfree: 0, f_bavail: 0,
        f_files: 0, f_ffree: 0, f_favail: 0, f_fsid: 0, f_flag: 0,
        f_namemax: 0, f_spare: [0; 6],
    };
    if unsafe { statvfs(cpath.as_ptr(), &mut buf) } != 0 || buf.f_blocks == 0 {
        return None;
    }
    // df-style: used / (used + available), so reserved blocks do not
    // inflate the percentage.
    let used = buf.f_blocks.saturating_sub(buf.f_bfree) as f64;
    let denom = used + buf.f_bavail as f64;
    if denom <= 0.0 { return None; }
    Some((100.0 * used / denom) as f32)
}

fn finish_procs(by_name: HashMap<String, (f32, u64, usize)>,
                dt_ticks: f32, ncpu: f32) -> Vec<ProcInfo> {
    let mut procs: Vec<ProcInfo> = by_name.into_iter()
        .map(|(name, (mem, delta, n))| {
            let label = if n > 1 { format!("{name} ({n})") } else { name };
            ProcInfo {
                name: label,
                cpu: (delta as f32 / dt_ticks * 100.0 / ncpu).min(100.0),
                mem,
            }
        }).collect();
    procs.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap()
        .then(b.mem.partial_cmp(&a.mem).unwrap()));
    procs.truncate(14);
    procs
}

// ---- Windows: kernel32, no /proc anywhere near it ----
#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    pub type Handle = *mut c_void;
    pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    pub const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct FileTime {
        pub low: u32,
        pub high: u32,
    }
    impl FileTime {
        pub fn ticks(&self) -> u64 {
            ((self.high as u64) << 32) | self.low as u64
        }
    }

    #[repr(C)]
    pub struct MemoryStatusEx {
        pub length: u32,
        pub memory_load: u32,
        pub total_phys: u64,
        pub avail_phys: u64,
        pub total_page_file: u64,
        pub avail_page_file: u64,
        pub total_virtual: u64,
        pub avail_virtual: u64,
        pub avail_extended_virtual: u64,
    }

    #[repr(C)]
    pub struct ProcessEntry32W {
        pub size: u32,
        pub cnt_usage: u32,
        pub process_id: u32,
        pub default_heap_id: usize,
        pub module_id: u32,
        pub cnt_threads: u32,
        pub parent_process_id: u32,
        pub pri_class_base: i32,
        pub flags: u32,
        pub exe_file: [u16; 260],
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct ProcessMemoryCounters {
        pub cb: u32,
        pub page_fault_count: u32,
        pub peak_working_set_size: usize,
        pub working_set_size: usize,
        pub quota_peak_paged_pool_usage: usize,
        pub quota_paged_pool_usage: usize,
        pub quota_peak_non_paged_pool_usage: usize,
        pub quota_non_paged_pool_usage: usize,
        pub pagefile_usage: usize,
        pub peak_pagefile_usage: usize,
    }

    extern "system" {
        pub fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime,
                              user: *mut FileTime) -> i32;
        pub fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
        pub fn GetDiskFreeSpaceExW(
            path: *const u16, free_to_caller: *mut u64,
            total: *mut u64, total_free: *mut u64) -> i32;
        pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        pub fn Process32FirstW(snapshot: Handle,
                               entry: *mut ProcessEntry32W) -> i32;
        pub fn Process32NextW(snapshot: Handle,
                              entry: *mut ProcessEntry32W) -> i32;
        pub fn CloseHandle(handle: Handle) -> i32;
        pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        pub fn GetProcessTimes(process: Handle, creation: *mut FileTime,
                               exit: *mut FileTime, kernel: *mut FileTime,
                               user: *mut FileTime) -> i32;
        pub fn K32GetProcessMemoryInfo(
            process: Handle, counters: *mut ProcessMemoryCounters,
            cb: u32) -> i32;
    }
}

#[cfg(windows)]
impl SysPoller {
    fn poll_windows(&mut self) -> SysSample {
        use win::*;
        let mut out = SysSample::default();
        // CPU: kernel time includes idle, so busy = kernel + user - idle.
        let (mut idle, mut kernel, mut user) =
            (FileTime::default(), FileTime::default(), FileTime::default());
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0 {
            let total = kernel.ticks() + user.ticks();
            let (pi, pt) = self.prev_cpu;
            if pt > 0 && total > pt {
                let dt = (total - pt) as f32;
                out.cpu_pct = Some(
                    (100.0 * (1.0 - (idle.ticks() - pi) as f32 / dt))
                        .clamp(0.0, 100.0));
            }
            self.prev_cpu = (idle.ticks(), total);
        }
        // RAM
        let mut mem = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            memory_load: 0, total_phys: 0, avail_phys: 0,
            total_page_file: 0, avail_page_file: 0, total_virtual: 0,
            avail_virtual: 0, avail_extended_virtual: 0,
        };
        if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0
            && mem.total_phys > 0 {
            const GB: f32 = 1_073_741_824.0;
            out.ram_total_gb = Some(mem.total_phys as f32 / GB);
            out.ram_used_gb = Some(
                (mem.total_phys - mem.avail_phys) as f32 / GB);
        }
        // Disk C:\ (the drive CoreFrame and its data live on in practice)
        let root: Vec<u16> = "C:\\\0".encode_utf16().collect();
        let (mut free_caller, mut total, mut total_free) = (0u64, 0u64, 0u64);
        if unsafe {
            GetDiskFreeSpaceExW(root.as_ptr(), &mut free_caller,
                                &mut total, &mut total_free)
        } != 0 && total > 0 {
            out.disk_pct = Some(
                100.0 * (1.0 - total_free as f32 / total as f32));
        }
        // Processes via Toolhelp32 snapshot, grouped by exe name.
        let now = std::time::Instant::now();
        let wall_100ns = self.prev_wall
            .map(|t| (now - t).as_nanos() as f32 / 100.0)
            .unwrap_or(0.0);
        self.prev_wall = Some(now);
        let ram_total = out.ram_total_gb.unwrap_or(0.0);
        let mut by_name: HashMap<String, (f32, u64, usize)> = HashMap::new();
        let mut ticks_now: HashMap<u32, u64> = HashMap::new();
        let mut count = 0usize;
        let snapshot = unsafe {
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
        };
        if snapshot != INVALID_HANDLE_VALUE && !snapshot.is_null() {
            let mut entry = ProcessEntry32W {
                size: std::mem::size_of::<ProcessEntry32W>() as u32,
                cnt_usage: 0, process_id: 0, default_heap_id: 0,
                module_id: 0, cnt_threads: 0, parent_process_id: 0,
                pri_class_base: 0, flags: 0, exe_file: [0; 260],
            };
            let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) };
            while ok != 0 {
                count += 1;
                let pid = entry.process_id;
                let end = entry.exe_file.iter().position(|&c| c == 0)
                    .unwrap_or(entry.exe_file.len());
                let name = String::from_utf16_lossy(&entry.exe_file[..end]);
                if pid > 0 && !name.is_empty() {
                    let proc_handle = unsafe {
                        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,
                                    0, pid)
                    };
                    if !proc_handle.is_null() {
                        let (mut creation, mut exit, mut k, mut u) = (
                            FileTime::default(), FileTime::default(),
                            FileTime::default(), FileTime::default());
                        let ticks = if unsafe {
                            GetProcessTimes(proc_handle, &mut creation,
                                            &mut exit, &mut k, &mut u)
                        } != 0 {
                            k.ticks() + u.ticks()
                        } else { 0 };
                        let mut counters = ProcessMemoryCounters {
                            cb: std::mem::size_of::<ProcessMemoryCounters>()
                                as u32,
                            ..Default::default()
                        };
                        let ws = if unsafe {
                            K32GetProcessMemoryInfo(
                                proc_handle, &mut counters, counters.cb)
                        } != 0 {
                            counters.working_set_size as f32
                        } else { 0.0 };
                        unsafe { CloseHandle(proc_handle) };
                        ticks_now.insert(pid, ticks);
                        let delta = ticks.saturating_sub(
                            *self.prev_proc_ticks.get(&pid).unwrap_or(&ticks));
                        let mem_pct = if ram_total > 0.0 {
                            100.0 * (ws / 1_073_741_824.0) / ram_total
                        } else { 0.0 };
                        let e = by_name.entry(name).or_insert((0.0, 0, 0));
                        e.0 += mem_pct;
                        e.1 += delta;
                        e.2 += 1;
                    }
                }
                entry.size = std::mem::size_of::<ProcessEntry32W>() as u32;
                ok = unsafe { Process32NextW(snapshot, &mut entry) };
            }
            unsafe { CloseHandle(snapshot) };
        }
        self.prev_proc_ticks = ticks_now;
        out.proc_count = count;
        let ncpu = std::thread::available_parallelism()
            .map(|n| n.get()).unwrap_or(1) as f32;
        // delta is in 100 ns units; dt is the wall interval in the same.
        out.procs = if wall_100ns > 0.0 {
            finish_procs(by_name, wall_100ns, ncpu)
        } else {
            finish_procs(by_name, f32::MAX, ncpu)
        };
        out
    }
}

// ---- tolerant parsing of host extension action values ----
// system_monitor / process_manager are marketplace extensions, not in this
// repo, so their payload shapes are read defensively: number, "45%",
// {percent}, {value}, {cpu: ...}, {used_gb,total_gb}, list rows, ...

use serde_json::Value;

fn as_f32(v: &Value) -> Option<f32> {
    match v {
        Value::Number(n) => n.as_f64().map(|x| x as f32),
        Value::String(s) => s.trim().trim_end_matches('%').trim()
            .parse::<f32>().ok(),
        _ => None,
    }
}

/// A percentage out of whatever the action returned.
pub fn parse_percent(v: &Value) -> Option<f32> {
    if let Some(n) = as_f32(v) {
        return Some(n.clamp(0.0, 100.0));
    }
    let obj = v.as_object()?;
    for key in ["percent", "percentage", "pct", "value", "usage",
                "cpu", "ram", "disk", "gpu", "load"] {
        if let Some(n) = obj.get(key).and_then(as_f32) {
            return Some(n.clamp(0.0, 100.0));
        }
    }
    // {used,total} in any unit: the ratio is the percentage.
    let used = obj.get("used").and_then(as_f32)
        .or_else(|| obj.get("used_gb").and_then(as_f32));
    let total = obj.get("total").and_then(as_f32)
        .or_else(|| obj.get("total_gb").and_then(as_f32));
    match (used, total) {
        (Some(u), Some(t)) if t > 0.0 =>
            Some((100.0 * u / t).clamp(0.0, 100.0)),
        _ => None,
    }
}

/// (used_gb, total_gb) when the action reports absolute RAM figures.
/// Bare used/total above 512 are read as MB, above 1e6 as bytes.
pub fn parse_ram_gb(v: &Value) -> (Option<f32>, Option<f32>) {
    let Some(obj) = v.as_object() else { return (None, None) };
    let gb = |keys: &[&str]| keys.iter()
        .find_map(|k| obj.get(*k).and_then(as_f32));
    if let (Some(u), Some(t)) =
        (gb(&["used_gb"]), gb(&["total_gb"])) {
        return (Some(u), Some(t));
    }
    let scale = |x: f32| {
        if x > 1_000_000.0 { x / 1_073_741_824.0 }
        else if x > 512.0 { x / 1024.0 }
        else { x }
    };
    (gb(&["used", "used_mb", "used_bytes"]).map(scale),
     gb(&["total", "total_mb", "total_bytes"]).map(scale))
}

/// Process rows out of a list action value: [{name|label, cpu, mem|memory}]
/// or {processes: [...]} or [{label, value: "12.3%"}].
pub fn parse_procs(v: &Value) -> Vec<ProcInfo> {
    let list = v.as_array()
        .or_else(|| v.get("processes").and_then(|p| p.as_array()))
        .or_else(|| v.get("items").and_then(|p| p.as_array()));
    let Some(list) = list else { return Vec::new() };
    let mut procs: Vec<ProcInfo> = list.iter().filter_map(|row| {
        let name = row.get("name").and_then(|n| n.as_str())
            .or_else(|| row.get("label").and_then(|n| n.as_str()))?
            .to_string();
        let cpu = row.get("cpu").and_then(as_f32)
            .or_else(|| row.get("cpu_percent").and_then(as_f32))
            .or_else(|| row.get("value").and_then(as_f32))
            .unwrap_or(0.0);
        let mem = row.get("mem").and_then(as_f32)
            .or_else(|| row.get("memory").and_then(as_f32))
            .or_else(|| row.get("mem_percent").and_then(as_f32))
            .or_else(|| row.get("memory_percent").and_then(as_f32))
            .unwrap_or(0.0);
        Some(ProcInfo { name, cpu, mem })
    }).collect();
    procs.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap()
        .then(b.mem.partial_cmp(&a.mem).unwrap()));
    procs.truncate(14);
    procs
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn percent_shapes() {
        assert_eq!(parse_percent(&json!(45.2)), Some(45.2));
        assert_eq!(parse_percent(&json!("45%")), Some(45.0));
        assert_eq!(parse_percent(&json!({"percent": 12.5})), Some(12.5));
        assert_eq!(parse_percent(&json!({"used": 3, "total": 4})),
                   Some(75.0));
        assert_eq!(parse_percent(&json!({"status": "ok"})), None);
        assert_eq!(parse_percent(&json!(null)), None);
    }

    #[test]
    fn ram_shapes() {
        assert_eq!(parse_ram_gb(&json!({"used_gb": 8.0, "total_gb": 16.0})),
                   (Some(8.0), Some(16.0)));
        let (u, t) = parse_ram_gb(&json!({"used": 8192, "total": 16384}));
        assert_eq!((u, t), (Some(8.0), Some(16.0)));
        assert_eq!(parse_ram_gb(&json!(42)), (None, None));
    }

    #[test]
    fn proc_rows() {
        let procs = parse_procs(&json!([
            {"name": "python", "cpu": 12.0, "mem": 3.0},
            {"label": "chrome (4)", "value": "30%"},
            {"no_name": true},
        ]));
        assert_eq!(procs.len(), 2);
        assert_eq!(procs[0].name, "chrome (4)");
        assert_eq!(procs[1].cpu, 12.0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_poll_reads_real_proc() {
        let mut poller = SysPoller::default();
        let _ = poller.poll();
        std::thread::sleep(std::time::Duration::from_millis(120));
        let sample = poller.poll();
        assert!(sample.cpu_pct.is_some(), "cpu from /proc/stat");
        assert!(sample.ram_total_gb.unwrap_or(0.0) > 0.0);
        assert!(sample.disk_pct.is_some(), "disk from statvfs");
        assert!(sample.proc_count > 0);
        assert!(!sample.procs.is_empty());
    }
}
