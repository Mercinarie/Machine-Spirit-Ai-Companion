//! Facts about the PC (standalone plan, milestone 4), for the brain's status block: how
//! busy the processor and graphics card are, memory, free disk space, uptime, whether the
//! network reaches the internet, the monitors, and which programs use the most. Plus the
//! reminder chime and the local time offset the scheduler needs.
//!
//! Everything is read the cheap way, with no administrator rights and no background
//! polling: [`gather`] runs only when the owner asks something that needs it (never while
//! a game is running, since the companion does not take questions then), takes about a
//! quarter of a second (the processor is sampled over [`SAMPLE`]), and leaves nothing
//! running. The graphics card is read with `nvidia-smi` when it is there (NVIDIA's own
//! tool, which holds no graphics memory), else only its name and memory size from the
//! registry. The processor's temperature needs administrator rights on Windows, so it is
//! left out and the block says so.

use std::time::{Duration, Instant};

/// How long the processor is watched to say how busy it is.
pub const SAMPLE: Duration = Duration::from_millis(250);
/// Programs named in each "busiest" list.
pub const TOP: usize = 4;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cpu {
    pub name: String,
    /// Logical processors.
    pub threads: usize,
    /// Percent of the whole processor in use over the sample.
    pub busy: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Memory {
    pub used: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub busy: Option<f64>,
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    pub temp_c: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Disk {
    /// "C:".
    pub name: String,
    pub free: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    Internet,
    /// The internet is reachable but limited (a captive portal, a metered cap).
    Constrained,
    LocalOnly,
    None,
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Monitor {
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// One reading of the PC.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PcStatus {
    pub cpu: Option<Cpu>,
    /// Programs by share of the whole processor (percent), busiest first.
    pub top_cpu: Vec<(String, f64)>,
    pub memory: Option<Memory>,
    /// Programs by memory in use (bytes, all of a program's processes together).
    pub top_memory: Vec<(String, u64)>,
    pub gpus: Vec<Gpu>,
    pub disks: Vec<Disk>,
    pub uptime_ms: Option<u64>,
    pub network: Option<Network>,
    pub monitors: Vec<Monitor>,
    /// How long the reading took.
    pub took_ms: u64,
}

/// Reads the PC now. Takes about [`SAMPLE`] plus up to a few hundred ms for `nvidia-smi`.
pub fn gather() -> PcStatus {
    let t0 = Instant::now();
    let mut s = sys::gather();
    s.took_ms = t0.elapsed().as_millis() as u64;
    s
}

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

fn gb(bytes: u64) -> String {
    let g = bytes as f64 / GB;
    if g >= 100.0 {
        format!("{g:.0} GB")
    } else {
        format!("{g:.1} GB")
    }
}

fn pct(p: f64) -> String {
    format!("{:.0}%", p.clamp(0.0, 100.0))
}

/// "3 days 4 hours", "5 hours 12 minutes", "40 minutes".
pub fn uptime_words(ms: u64) -> String {
    let mins = ms / 60_000;
    let (d, h, m) = (mins / 1440, (mins / 60) % 24, mins % 60);
    let unit = |n: u64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    if d > 0 {
        format!("{} {}", unit(d, "day"), unit(h, "hour"))
    } else if h > 0 && m > 0 {
        format!("{} {}", unit(h, "hour"), unit(m, "minute"))
    } else if h > 0 {
        unit(h, "hour")
    } else {
        unit(m, "minute")
    }
}

impl PcStatus {
    /// The reading as lines of plain facts for the brain (about 150-250 tokens).
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(c) = &self.cpu {
            let mut l = format!(
                "Processor: {}",
                if c.name.is_empty() {
                    "unknown model"
                } else {
                    &c.name
                }
            );
            if c.threads > 0 {
                l.push_str(&format!(", {} threads", c.threads));
            }
            match c.busy {
                Some(b) => l.push_str(&format!(", {} busy", pct(b))),
                None => l.push_str(", load not readable"),
            }
            l.push_str(". Its temperature is not readable without administrator rights.");
            out.push(l);
        }
        let busy: Vec<String> = self
            .top_cpu
            .iter()
            .filter(|(_, p)| *p >= 1.0)
            .map(|(n, p)| format!("{n} {}", pct(*p)))
            .collect();
        if !busy.is_empty() {
            out.push(format!("Busiest programs: {}.", busy.join(", ")));
        }
        if let Some(m) = &self.memory
            && m.total > 0
        {
            out.push(format!(
                "Memory: {} of {} in use ({}).",
                gb(m.used),
                gb(m.total),
                pct(m.used as f64 * 100.0 / m.total as f64)
            ));
        }
        let mem: Vec<String> = self
            .top_memory
            .iter()
            .map(|(n, b)| format!("{n} {}", gb(*b)))
            .collect();
        if !mem.is_empty() {
            out.push(format!("Most memory: {}.", mem.join(", ")));
        }
        if self.gpus.is_empty() {
            out.push("Graphics card: not readable.".into());
        }
        for g in &self.gpus {
            let mut parts = vec![format!("Graphics card: {}", g.name)];
            if let Some(b) = g.busy {
                parts.push(format!("{} busy", pct(b)));
            }
            match (g.mem_used, g.mem_total) {
                (Some(u), Some(t)) => parts.push(format!("{} of {} memory in use", gb(u), gb(t))),
                (None, Some(t)) => parts.push(format!("{} memory", gb(t))),
                _ => {}
            }
            if let Some(t) = g.temp_c {
                parts.push(format!("{t:.0} degrees C"));
            }
            out.push(format!("{}.", parts.join(", ")));
        }
        if !self.disks.is_empty() {
            let d: Vec<String> = self
                .disks
                .iter()
                .map(|d| format!("{} {} free of {}", d.name, gb(d.free), gb(d.total)))
                .collect();
            out.push(format!("Disks: {}.", d.join("; ")));
        }
        if let Some(u) = self.uptime_ms {
            out.push(format!(
                "Up for {} since the last restart.",
                uptime_words(u)
            ));
        }
        if let Some(n) = self.network {
            out.push(
                match n {
                    Network::Internet => "Network: connected to the internet.",
                    Network::Constrained => "Network: connected, but the internet is limited.",
                    Network::LocalOnly => "Network: local network only, no internet.",
                    Network::None => "Network: not connected.",
                    Network::Unknown => "Network: state unknown.",
                }
                .into(),
            );
        }
        if !self.monitors.is_empty() {
            let m: Vec<String> = self
                .monitors
                .iter()
                .map(|m| {
                    format!(
                        "{}x{}{}",
                        m.width,
                        m.height,
                        if m.primary { " (main)" } else { "" }
                    )
                })
                .collect();
            out.push(format!("Monitors: {}.", m.join(", ")));
        }
        out
    }
}

/// The output of `nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total,
/// temperature.gpu --format=csv,noheader,nounits`: one card per line, memory in MiB.
pub fn parse_nvidia_smi(out: &str) -> Vec<Gpu> {
    let num = |s: &str| s.trim().parse::<f64>().ok();
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            if f.len() < 5 || f[0].trim().is_empty() {
                return None;
            }
            let mib = |s: &str| num(s).map(|m| (m * 1024.0 * 1024.0) as u64);
            Some(Gpu {
                name: f[0].trim().to_owned(),
                busy: num(f[1]),
                mem_used: mib(f[2]),
                mem_total: mib(f[3]),
                temp_c: num(f[4]),
            })
        })
        .collect()
}

/// Adds up a program's processes and keeps the `n` largest.
pub fn top<V: Copy + PartialOrd + std::ops::Add<Output = V>>(
    rows: impl IntoIterator<Item = (String, V)>,
    n: usize,
) -> Vec<(String, V)> {
    let mut by: Vec<(String, V)> = Vec::new();
    for (name, v) in rows {
        match by.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&name)) {
            Some((_, total)) => *total = *total + v,
            None => by.push((name, v)),
        }
    }
    by.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    by.truncate(n);
    by
}

/// A short system chime for a timer or reminder (Windows' "asterisk" sound, played
/// asynchronously by Windows itself: no window, no voice service, no graphics use).
pub fn chime() {
    sys::chime();
}

/// Local time minus UTC at the Unix ms time `wall`, in ms (daylight saving included).
pub fn local_offset_ms(wall: u64) -> i64 {
    sys::local_offset_ms(wall)
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn ft(f: &FILETIME) -> u64 {
        ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
    }

    fn system_times() -> Option<(u64, u64)> {
        use windows_sys::Win32::System::Threading::GetSystemTimes;
        let mut idle: FILETIME = unsafe { std::mem::zeroed() };
        let mut kernel = idle;
        let mut user = idle;
        // SAFETY: three out-parameters on the stack.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        // Kernel time includes idle time.
        Some((ft(&idle), ft(&kernel) + ft(&user)))
    }

    struct Proc {
        pid: u32,
        name: String,
        cpu: Option<u64>,
        mem: Option<u64>,
    }

    fn processes() -> Vec<Proc> {
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
        };
        let mut out = Vec::new();
        // SAFETY: a snapshot handle closed below; entries are plain structs.
        unsafe {
            let snap: HANDLE = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                let pid = e.th32ProcessID;
                if pid > 4 {
                    let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
                    let name = OsString::from_wide(&e.szExeFile[..len])
                        .to_string_lossy()
                        .into_owned();
                    let mut h =
                        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
                    if h.is_null() {
                        h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    }
                    let (mut cpu, mut mem) = (None, None);
                    if !h.is_null() {
                        let mut c: FILETIME = std::mem::zeroed();
                        let (mut x, mut k, mut u) = (c, c, c);
                        if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) != 0 {
                            cpu = Some(ft(&k) + ft(&u));
                        }
                        let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                        m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                        if K32GetProcessMemoryInfo(h, &mut m, m.cb) != 0 {
                            mem = Some(m.WorkingSetSize as u64);
                        }
                        CloseHandle(h);
                    }
                    out.push(Proc {
                        pid,
                        name,
                        cpu,
                        mem,
                    });
                }
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        out
    }

    fn reg_string(
        root: windows_sys::Win32::System::Registry::HKEY,
        key: &str,
        value: &str,
    ) -> Option<String> {
        use windows_sys::Win32::System::Registry::{RRF_RT_REG_SZ, RegGetValueW};
        let (k, v) = (wide(key), wide(value));
        let mut buf = [0u16; 256];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: the buffer and its size in bytes.
        let r = unsafe {
            RegGetValueW(
                root,
                k.as_ptr(),
                v.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if r != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
        Some(String::from_utf16_lossy(&buf[..len]).trim().to_owned())
    }

    fn reg_u64(
        root: windows_sys::Win32::System::Registry::HKEY,
        key: &str,
        value: &str,
    ) -> Option<u64> {
        use windows_sys::Win32::System::Registry::{RRF_RT_ANY, RegGetValueW};
        let (k, v) = (wide(key), wide(value));
        let mut buf = [0u8; 8];
        let mut size = 8u32;
        // SAFETY: the buffer and its size in bytes.
        let r = unsafe {
            RegGetValueW(
                root,
                k.as_ptr(),
                v.as_ptr(),
                RRF_RT_ANY,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (r == 0 && size >= 4).then(|| {
            if size >= 8 {
                u64::from_le_bytes(buf)
            } else {
                u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as u64
            }
        })
    }

    fn cpu_name() -> String {
        use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
        reg_string(
            HKEY_LOCAL_MACHINE,
            r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            "ProcessorNameString",
        )
        .unwrap_or_default()
    }

    fn memory() -> Option<Memory> {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: a plain struct with its size set.
        unsafe {
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut m) == 0 {
                return None;
            }
            Some(Memory {
                used: m.ullTotalPhys.saturating_sub(m.ullAvailPhys),
                total: m.ullTotalPhys,
            })
        }
    }

    fn disks() -> Vec<Disk> {
        use windows_sys::Win32::Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
        };
        const DRIVE_FIXED: u32 = 3;
        let mut out = Vec::new();
        // SAFETY: plain queries with stack out-parameters.
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26u8 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i) as char;
            let root = wide(&format!("{letter}:\\"));
            unsafe {
                if GetDriveTypeW(root.as_ptr()) != DRIVE_FIXED {
                    continue;
                }
                let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
                if GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) != 0 {
                    out.push(Disk {
                        name: format!("{letter}:"),
                        free: avail,
                        total,
                    });
                }
            }
        }
        out
    }

    fn network() -> Option<Network> {
        use windows_sys::Win32::NetworkManagement::IpHelper::GetNetworkConnectivityHint;
        use windows_sys::Win32::Networking::WinSock::NL_NETWORK_CONNECTIVITY_HINT;
        // SAFETY: one out-parameter.
        unsafe {
            let mut h: NL_NETWORK_CONNECTIVITY_HINT = std::mem::zeroed();
            if GetNetworkConnectivityHint(&mut h) != 0 {
                return None;
            }
            Some(match h.ConnectivityLevel {
                1 => Network::None,
                2 => Network::LocalOnly,
                3 => Network::Internet,
                4 => Network::Constrained,
                _ => Network::Unknown,
            })
        }
    }

    fn monitors() -> Vec<Monitor> {
        use windows_sys::Win32::Foundation::{LPARAM, RECT};
        use windows_sys::Win32::Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
        };
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
            // SAFETY: `data` is the Vec below, alive for the whole enumeration.
            unsafe {
                let out = &mut *(data as *mut Vec<Monitor>);
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(m, &mut mi) != 0 {
                    let r = mi.rcMonitor;
                    out.push(Monitor {
                        width: (r.right - r.left).max(0) as u32,
                        height: (r.bottom - r.top).max(0) as u32,
                        primary: mi.dwFlags & 1 != 0,
                    });
                }
            }
            1
        }
        let mut out: Vec<Monitor> = Vec::new();
        // SAFETY: the callback only writes into `out`.
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(each),
                &mut out as *mut Vec<Monitor> as LPARAM,
            );
        }
        out.sort_by_key(|m| !m.primary);
        out
    }

    /// `nvidia-smi`, given at most 3 s.
    fn nvidia() -> Vec<Gpu> {
        let candidates = [
            std::env::var_os("SystemRoot").map(|r| {
                std::path::PathBuf::from(r)
                    .join("System32")
                    .join("nvidia-smi.exe")
            }),
            std::env::var_os("ProgramFiles").map(|p| {
                std::path::PathBuf::from(p)
                    .join("NVIDIA Corporation")
                    .join("NVSMI")
                    .join("nvidia-smi.exe")
            }),
        ];
        let Some(exe) = candidates.into_iter().flatten().find(|p| p.is_file()) else {
            return Vec::new();
        };
        let child = std::process::Command::new(exe)
            .args([
                "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
                "--format=csv,noheader,nounits",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        let Ok(mut child) = child else {
            return Vec::new();
        };
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if start.elapsed() < Duration::from_secs(3) => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Vec::new();
                }
            }
        }
        let mut out = String::new();
        if let Some(mut so) = child.stdout.take() {
            use std::io::Read;
            let _ = so.read_to_string(&mut out);
        }
        parse_nvidia_smi(&out)
    }

    /// Names and memory sizes of the display adapters, from the registry.
    fn adapters() -> Vec<Gpu> {
        use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
        let class =
            r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
        let mut out = Vec::new();
        for i in 0..8 {
            let key = format!(r"{class}\{i:04}");
            let Some(name) = reg_string(HKEY_LOCAL_MACHINE, &key, "DriverDesc") else {
                continue;
            };
            if name.contains("Basic Display") || name.contains("Basic Render") {
                continue;
            }
            let mem = reg_u64(HKEY_LOCAL_MACHINE, &key, "HardwareInformation.qwMemorySize")
                .or_else(|| reg_u64(HKEY_LOCAL_MACHINE, &key, "HardwareInformation.MemorySize"))
                .filter(|&m| m > 0);
            out.push(Gpu {
                name,
                mem_total: mem,
                ..Gpu::default()
            });
        }
        out
    }

    pub fn gather() -> PcStatus {
        let t0 = Instant::now();
        let sys0 = system_times();
        let procs0 = processes();
        // The graphics card is read while the processor sample runs.
        let gpu_thread = std::thread::Builder::new()
            .name("ms-pc-gpu".into())
            .spawn(nvidia)
            .ok();
        let left = SAMPLE.saturating_sub(t0.elapsed());
        std::thread::sleep(left);
        let sys1 = system_times();
        let procs1 = processes();

        let total = match (sys0, sys1) {
            (Some(a), Some(b)) => Some(b.1.saturating_sub(a.1)),
            _ => None,
        };
        let busy = match (sys0, sys1, total) {
            (Some(a), Some(b), Some(t)) if t > 0 => {
                let idle = b.0.saturating_sub(a.0);
                Some(100.0 * (1.0 - idle as f64 / t as f64))
            }
            _ => None,
        };
        let top_cpu = match total {
            Some(t) if t > 0 => {
                let before: std::collections::HashMap<u32, u64> = procs0
                    .iter()
                    .filter_map(|p| p.cpu.map(|c| (p.pid, c)))
                    .collect();
                let rows = procs1.iter().filter_map(|p| {
                    let (c1, c0) = (p.cpu?, *before.get(&p.pid)?);
                    Some((
                        p.name.clone(),
                        100.0 * c1.saturating_sub(c0) as f64 / t as f64,
                    ))
                });
                top(rows, TOP)
            }
            _ => Vec::new(),
        };
        let top_memory = top(
            procs1
                .iter()
                .filter_map(|p| p.mem.map(|m| (p.name.clone(), m))),
            TOP,
        );
        let mut gpus = gpu_thread.and_then(|t| t.join().ok()).unwrap_or_default();
        if gpus.is_empty() {
            gpus = adapters();
        }
        // SAFETY: no arguments.
        let uptime = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
        PcStatus {
            cpu: Some(Cpu {
                name: cpu_name(),
                threads: std::thread::available_parallelism().map_or(0, |n| n.get()),
                busy,
            }),
            top_cpu,
            memory: memory(),
            top_memory,
            gpus,
            disks: disks(),
            uptime_ms: Some(uptime),
            network: network(),
            monitors: monitors(),
            took_ms: 0,
        }
    }

    pub fn chime() {
        use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;
        // SAFETY: no pointers; Windows plays the sound asynchronously.
        unsafe {
            MessageBeep(MB_ICONASTERISK);
        }
    }

    pub fn local_offset_ms(wall: u64) -> i64 {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::Time::{
            FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
        };
        let ticks = wall * 10_000 + 116_444_736_000_000_000;
        let f = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        // SAFETY: plain conversions on stack values.
        unsafe {
            let mut utc: SYSTEMTIME = std::mem::zeroed();
            let mut local: SYSTEMTIME = std::mem::zeroed();
            let mut lf: FILETIME = std::mem::zeroed();
            if FileTimeToSystemTime(&f, &mut utc) == 0
                || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
                || SystemTimeToFileTime(&local, &mut lf) == 0
            {
                return 0;
            }
            (ft(&lf) as i64 - ticks as i64) / 10_000
        }
    }
}

#[cfg(not(windows))]
mod sys {
    use super::*;
    pub fn gather() -> PcStatus {
        PcStatus::default()
    }
    pub fn chime() {}
    pub fn local_offset_ms(_wall: u64) -> i64 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_smi_lines_are_read() {
        let g = parse_nvidia_smi("NVIDIA GeForce RTX 5080, 8, 2066, 16303, 44.92\r\n\n");
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].name, "NVIDIA GeForce RTX 5080");
        assert_eq!(g[0].busy, Some(8.0));
        assert_eq!(g[0].mem_total, Some(16303 * 1024 * 1024));
        assert!((g[0].temp_c.unwrap() - 44.92).abs() < 1e-9);
        let g = parse_nvidia_smi("Card, [N/A], [N/A], 8192, [N/A]");
        assert_eq!((g[0].busy, g[0].mem_used, g[0].temp_c), (None, None, None));
        assert!(parse_nvidia_smi("garbage").is_empty());
    }

    #[test]
    fn programs_are_added_up_and_ranked() {
        let rows = vec![
            ("chrome.exe".to_owned(), 3u64),
            ("Code.exe".into(), 4),
            ("chrome.exe".into(), 2),
            ("x.exe".into(), 1),
        ];
        assert_eq!(
            top(rows, 2),
            vec![("chrome.exe".to_owned(), 5), ("Code.exe".to_owned(), 4)]
        );
    }

    #[test]
    fn the_block_reads_as_plain_facts() {
        let s = PcStatus {
            cpu: Some(Cpu {
                name: "Some CPU".into(),
                threads: 16,
                busy: Some(12.4),
            }),
            top_cpu: vec![("game.exe".into(), 9.0), ("idle.exe".into(), 0.2)],
            memory: Some(Memory {
                used: 16 * 1024 * 1024 * 1024,
                total: 64 * 1024 * 1024 * 1024,
            }),
            top_memory: vec![("chrome.exe".into(), 3 * 1024 * 1024 * 1024)],
            gpus: vec![Gpu {
                name: "Card".into(),
                busy: Some(8.0),
                mem_used: Some(2 * 1024 * 1024 * 1024),
                mem_total: Some(16 * 1024 * 1024 * 1024),
                temp_c: Some(44.9),
            }],
            disks: vec![Disk {
                name: "C:".into(),
                free: 120 * 1024 * 1024 * 1024,
                total: 1000 * 1024 * 1024 * 1024,
            }],
            uptime_ms: Some((3 * 24 + 4) * 3_600_000 + 60_000),
            network: Some(Network::Internet),
            monitors: vec![
                Monitor {
                    width: 2560,
                    height: 1440,
                    primary: true,
                },
                Monitor {
                    width: 1920,
                    height: 1080,
                    primary: false,
                },
            ],
            took_ms: 260,
        };
        let text = s.lines().join("\n");
        assert!(
            text.contains("Processor: Some CPU, 16 threads, 12% busy."),
            "{text}"
        );
        assert!(text.contains("not readable without administrator rights"));
        assert!(text.contains("Busiest programs: game.exe 9%."), "{text}");
        assert!(
            text.contains("Memory: 16.0 GB of 64.0 GB in use (25%)."),
            "{text}"
        );
        assert!(text.contains("Most memory: chrome.exe 3.0 GB."));
        assert!(
            text.contains(
                "Graphics card: Card, 8% busy, 2.0 GB of 16.0 GB memory in use, 45 degrees C."
            ),
            "{text}"
        );
        assert!(text.contains("Disks: C: 120 GB free of 1000 GB."), "{text}");
        assert!(text.contains("Up for 3 days 4 hours"));
        assert!(text.contains("connected to the internet"));
        assert!(text.contains("Monitors: 2560x1440 (main), 1920x1080."));
        // About 200 tokens at most.
        assert!(text.len() < 900, "{}", text.len());
    }

    #[test]
    fn uptime_reads_as_words() {
        assert_eq!(uptime_words(40 * 60_000), "40 minutes");
        assert_eq!(uptime_words(61 * 60_000), "1 hour 1 minute");
        assert_eq!(uptime_words(25 * 3_600_000), "1 day 1 hour");
    }

    #[cfg(windows)]
    #[test]
    fn a_live_reading_has_the_basics_and_is_quick() {
        let s = gather();
        assert!(s.memory.is_some_and(|m| m.total > 0 && m.used <= m.total));
        assert!(s.uptime_ms.is_some_and(|u| u > 0));
        assert!(s.cpu.as_ref().is_some_and(|c| c.threads > 0));
        assert!(!s.disks.is_empty());
        assert!(s.took_ms < 5_000, "{} ms", s.took_ms);
        let off = local_offset_ms(1_796_351_832_527);
        assert!(off.abs() <= 14 * 3_600_000 && off % 60_000 == 0, "{off}");
    }
}
