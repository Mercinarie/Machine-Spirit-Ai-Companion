//! The Windows side: every call here only reads public window, process and registry
//! information. Nothing is injected, hooked or read from another process's memory. The one
//! handle opened to another process is `PROCESS_QUERY_LIMITED_INFORMATION`, once per process
//! for its path, closed at once (what Task Manager does). Only processes that own a visible
//! top-level window are looked at, found by walking the window list (no process snapshot).

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, SetThreadInformation,
    SetThreadPriority, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_LOWEST,
    ThreadPowerThrottling,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetDesktopWindow, GetForegroundWindow,
    GetShellWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, IsZoomed, MONITORINFOF_PRIMARY, WS_CAPTION, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};
use windows_sys::core::BOOL;

use crate::folders::{self, Discovered};
use crate::rules::{
    BUILT_IN_IGNORED_STEAM_APPS, FullScreenWindow, Ignore, Observation, Rect, WindowsState, covers,
    file_name, game_folder_of, norm_path,
};
use crate::{GamingSettings, Probe, Signals};

/// How often the game-folder list is rebuilt from disk.
const FOLDER_REFRESH: Duration = Duration::from_secs(300);

/// Windows classes of the desktop and taskbar, which are never "a full-screen program".
const SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

/// `GetDriveTypeW` for a fixed disk (in `System::WindowsProgramming`, a feature not otherwise needed).
const DRIVE_FIXED: u32 = 3;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

// ---- small helpers also used by folders.rs ----

fn reg_dword(root: HKEY, key: &str, value: &str) -> Option<u32> {
    let (k, v) = (wide(key), wide(value));
    let mut data: u32 = 0;
    let mut len = size_of::<u32>() as u32;
    // SAFETY: valid strings, a 4-byte buffer and its length.
    let rc = unsafe {
        RegGetValueW(
            root,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut len,
        )
    };
    (rc == 0).then_some(data)
}

fn reg_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: valid strings, a buffer and its length in bytes.
    let rc = unsafe {
        RegGetValueW(
            root,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut len,
        )
    };
    (rc == 0).then(|| from_wide(&buf)).filter(|s| !s.is_empty())
}

/// Steam's install folder (`HKCU\Software\Valve\Steam\SteamPath`).
pub fn steam_path() -> Option<String> {
    reg_string(HKEY_CURRENT_USER, "Software\\Valve\\Steam", "SteamPath")
        .map(|s| s.replace('/', "\\"))
}

/// Letters of the fixed (not removable, not network) drives.
pub fn fixed_drives() -> Vec<char> {
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| (b'A' + i) as char)
        .filter(|c| {
            let root = wide(&format!("{c}:\\"));
            // SAFETY: a valid string.
            unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
        })
        .collect()
}

/// Makes the calling thread as unobtrusive as Windows allows: lowest priority and EcoQoS
/// (efficiency cores, low clocks). The detector thread calls this once.
pub fn quiet_thread() {
    // SAFETY: the current-thread pseudo handle and a correctly sized struct.
    unsafe {
        let t = GetCurrentThread();
        SetThreadPriority(t, THREAD_PRIORITY_LOWEST);
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        SetThreadInformation(
            t,
            ThreadPowerThrottling,
            &state as *const _ as *const c_void,
            size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

/// CPU time used by this process so far (user + kernel).
pub fn process_cpu_time() -> Duration {
    fn ft(f: FILETIME) -> u64 {
        (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
    }
    // SAFETY: four out-structs for the current process.
    unsafe {
        let (mut c, mut e, mut k, mut u) = (zeroed(), zeroed(), zeroed(), zeroed());
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) == 0 {
            return Duration::ZERO;
        }
        Duration::from_nanos((ft(k) + ft(u)) * 100)
    }
}

// ---- reading the signals ----

/// `SHQueryUserNotificationState`. "Busy" and "Direct3D" are for a full-screen program on
/// any monitor, so they never decide alone (see [`crate::rules::signals`]).
fn windows_state() -> WindowsState {
    let mut s = 0;
    // SAFETY: one out-int.
    if unsafe { SHQueryUserNotificationState(&mut s) } < 0 {
        return WindowsState::Quiet;
    }
    match s {
        QUNS_BUSY => WindowsState::Busy,
        QUNS_RUNNING_D3D_FULL_SCREEN => WindowsState::Direct3d,
        QUNS_PRESENTATION_MODE => WindowsState::Presentation,
        _ => WindowsState::Quiet,
    }
}

struct Foreground {
    /// The window handle as an integer (kept in the probe, which must be `Send`).
    hwnd: isize,
    pid: u32,
    /// `Some(on the main monitor)` when it covers its monitor.
    full_screen: Option<bool>,
}

/// # Safety
/// `hwnd` is a top-level window handle (it may be stale; the calls then fail).
unsafe fn is_shell(hwnd: HWND) -> bool {
    unsafe {
        if hwnd == GetShellWindow() || hwnd == GetDesktopWindow() {
            return true;
        }
        let mut class = [0u16; 128];
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        n > 0 && SHELL_CLASSES.contains(&from_wide(&class[..n as usize]).as_str())
    }
}

/// The foreground window's process and whether it covers its monitor. `None` for no window,
/// the desktop or the taskbar.
fn foreground() -> Option<Foreground> {
    // SAFETY: plain user32/dwmapi queries on a window handle that may go stale at any moment;
    // each call then just fails.
    unsafe {
        let hwnd: HWND = GetForegroundWindow();
        if hwnd.is_null() || is_shell(hwnd) {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        Some(Foreground {
            hwnd: hwnd as isize,
            pid,
            full_screen: window_full_screen(hwnd),
        })
    }
}

/// `Some(on the main monitor)` if the window covers the whole monitor it is on, else `None`.
///
/// # Safety
/// `hwnd` is a top-level window handle (it may be stale; the calls then fail).
unsafe fn window_full_screen(hwnd: HWND) -> Option<bool> {
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return None;
        }
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut u32 as *mut c_void,
            4,
        ) == 0
            && cloaked != 0
        {
            return None;
        }
        // An ordinary maximised window with a title bar is not full screen, even when an
        // auto-hiding taskbar lets it reach the monitor's edges.
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if IsZoomed(hwnd) != 0 && style & WS_CAPTION == WS_CAPTION {
            return None;
        }
        // Per-monitor DPI awareness for this thread, so the window and monitor rectangles are
        // both in physical pixels (125% scaling would otherwise mix the two). Restored after.
        let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut r: RECT = zeroed();
        let got_rect = GetWindowRect(hwnd, &mut r) != 0;
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        let got_mon = !mon.is_null() && GetMonitorInfoW(mon, &mut mi) != 0;
        if !old.is_null() {
            SetThreadDpiAwarenessContext(old);
        }
        (got_rect && got_mon && covers(rect(r), rect(mi.rcMonitor)))
            .then_some(mi.dwFlags & MONITORINFOF_PRIMARY != 0)
    }
}

/// # Safety
/// `hwnd` is a top-level window handle (it may be stale; the calls then fail).
unsafe fn overlay_style(hwnd: HWND) -> bool {
    // Click-through overlays (GPU and recording overlays draw a see-through window over a whole
    // monitor) and tool windows are never "a full-screen program".
    let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    ex & (WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW) != 0
}

fn rect(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// The visible top-level windows, top to bottom, with their processes. A game always has one;
/// walking the window list costs a fraction of a millisecond, where a full process snapshot
/// costs several.
fn visible_windows(out: &mut Vec<(isize, u32)>) {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the `&mut Vec<(isize, u32)>` passed below, alive for the walk.
        unsafe {
            if IsWindowVisible(hwnd) != 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                let out = &mut *(lparam as *mut Vec<(isize, u32)>);
                if pid > 4 {
                    out.push((hwnd as isize, pid));
                }
            }
        }
        1
    }
    out.clear();
    // SAFETY: the callback only touches `out` through `lparam`, during this call.
    unsafe {
        EnumWindows(Some(each), out as *mut Vec<(isize, u32)> as LPARAM);
    }
}

/// A process's full path, or `None` if Windows will not say (protected or gone).
fn image_path(pid: u32) -> Option<String> {
    // SAFETY: a limited-information handle, one query into a sized buffer, then closed.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

struct Proc {
    /// Program name for reasons and the ignore list (`pid 123` when the path is unknown).
    name: String,
    /// Normalised full path, if known.
    path: Option<String>,
}

impl Proc {
    fn of(pid: u32) -> Self {
        match image_path(pid) {
            Some(p) => Proc {
                name: file_name(&p).to_string(),
                path: Some(norm_path(&p)),
            },
            None => Proc {
                name: format!("pid {pid}"),
                path: None,
            },
        }
    }
}

/// The real probe: reads the four signals from Windows.
pub struct WindowsProbe {
    settings: GamingSettings,
    ignore: Ignore,
    found: Discovered,
    found_at: Option<Instant>,
    /// Window-owning processes seen last tick, by pid; a pid's path is read once.
    procs: HashMap<u32, Proc>,
    /// This tick's visible top-level windows, top to bottom.
    windows: Vec<(isize, u32)>,
    steam_apps: HashMap<u32, Option<PathBuf>>,
    self_pid: u32,
}

impl WindowsProbe {
    pub fn new(settings: GamingSettings) -> Self {
        Self {
            ignore: Ignore::new(&settings),
            settings,
            found: Discovered::default(),
            found_at: None,
            procs: HashMap::new(),
            windows: Vec::new(),
            steam_apps: HashMap::new(),
            self_pid: std::process::id(),
        }
    }

    /// The current game-folder list (rebuilt if stale).
    pub fn folders(&mut self) -> &Discovered {
        if self.found_at.is_none_or(|t| t.elapsed() >= FOLDER_REFRESH) {
            self.found = folders::discover(&self.settings);
            self.steam_apps.clear();
            self.found_at = Some(Instant::now());
        }
        &self.found
    }

    fn refresh_processes(&mut self) {
        visible_windows(&mut self.windows);
        let mut next = HashMap::with_capacity(self.procs.len());
        for &(_, pid) in &self.windows {
            if next.contains_key(&pid) {
                continue;
            }
            let p = self.procs.remove(&pid).unwrap_or_else(|| Proc::of(pid));
            next.insert(pid, p);
        }
        self.procs = next;
    }

    fn ignored(&self, p: &Proc) -> bool {
        self.ignore.program(&p.name, p.path.as_deref())
    }

    /// A process's program name, unless it is this process or ignored.
    fn counted_program(&mut self, pid: u32) -> Option<String> {
        if pid == self.self_pid {
            return None;
        }
        let p = self.procs.entry(pid).or_insert_with(|| Proc::of(pid));
        let name = p.name.clone();
        let ignored = self.ignore.program(&p.name, p.path.as_deref());
        (!ignored).then_some(name)
    }

    /// The full-screen windows of programs that count: the foreground one first, then (only
    /// while Windows says a full-screen program runs) every other one, top to bottom.
    fn full_screen_windows(
        &mut self,
        windows: WindowsState,
        fg: Option<&Foreground>,
    ) -> Vec<FullScreenWindow> {
        let mut out = Vec::new();
        if let Some(f) = fg
            && let Some(on_primary) = f.full_screen
            && let Some(program) = self.counted_program(f.pid)
        {
            out.push(FullScreenWindow {
                program,
                on_primary,
                foreground: true,
            });
        }
        if !matches!(windows, WindowsState::Busy | WindowsState::Direct3d) {
            return out;
        }
        let fg_hwnd = fg.map(|f| f.hwnd);
        let list = std::mem::take(&mut self.windows);
        for &(h, pid) in &list {
            if Some(h) == fg_hwnd || pid == self.self_pid {
                continue;
            }
            let hwnd = h as HWND;
            // SAFETY: a top-level window handle from this tick's walk (it may have gone; the
            // calls then fail).
            let on_primary = unsafe {
                if is_shell(hwnd) || overlay_style(hwnd) {
                    continue;
                }
                window_full_screen(hwnd)
            };
            let Some(on_primary) = on_primary else {
                continue;
            };
            if let Some(program) = self.counted_program(pid) {
                out.push(FullScreenWindow {
                    program,
                    on_primary,
                    foreground: false,
                });
            }
        }
        self.windows = list;
        out
    }

    fn steam_signal(&mut self) -> Option<String> {
        let app = reg_dword(HKEY_CURRENT_USER, "Software\\Valve\\Steam", "RunningAppID")
            .filter(|&id| id != 0)?;
        // Only while Steam itself runs: a crashed Steam can leave RunningAppID behind. Steam
        // keeps its own pid in ActiveProcess; this is read only when an app id is set.
        let steam_pid = reg_dword(
            HKEY_CURRENT_USER,
            "Software\\Valve\\Steam\\ActiveProcess",
            "pid",
        )
        .filter(|&p| p != 0)?;
        if !image_path(steam_pid).is_some_and(|p| file_name(&p).eq_ignore_ascii_case("steam.exe")) {
            return None;
        }
        if BUILT_IN_IGNORED_STEAM_APPS.contains(&app) {
            return None;
        }
        let libs = self.folders().steam_libraries.clone();
        let dir = self
            .steam_apps
            .entry(app)
            .or_insert_with(|| folders::steam_app_folder(&libs, app))
            .clone();
        let Some(dir) = dir else {
            return Some(app.to_string());
        };
        let s = norm_path(&dir.to_string_lossy());
        // In an ignored subfolder of a game folder (e.g. wallpaper_engine), or an ignored folder.
        let under_folder = self
            .found
            .folders
            .iter()
            .any(|f| s.starts_with(f.path.as_str()));
        if (under_folder && game_folder_of(&self.found.folders, &format!("{s}\\x.exe")).is_none())
            || self.ignore.folder(&format!("{s}\\"))
        {
            return None;
        }
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Some(format!("{app} ({name})"))
    }
}

impl Probe for WindowsProbe {
    fn read(&mut self) -> Signals {
        self.folders();
        self.refresh_processes();

        let game_process = self
            .procs
            .iter()
            .filter(|(pid, p)| **pid != self.self_pid && !self.ignored(p))
            .find(|(_, p)| {
                p.path
                    .as_deref()
                    .is_some_and(|path| game_folder_of(&self.found.folders, path).is_some())
            })
            .map(|(_, p)| p.name.clone());

        let steam_app = self.steam_signal();

        // Windows' state says a full-screen program runs somewhere; which monitor it is on
        // comes from the windows themselves (the foreground one, and the rest when busy).
        let windows = windows_state();
        let fg = foreground();
        let full_screen = self.full_screen_windows(windows, fg.as_ref());

        crate::rules::signals(&Observation {
            windows,
            full_screen,
            steam_app,
            game_process,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Times each part of a reading on this PC: `cargo test --release -p ms-gaming
    /// cost_of_a_reading -- --ignored --nocapture`.
    #[test]
    #[ignore = "measurement, not a check"]
    fn cost_of_a_reading() {
        let n = 100;
        let mut v = Vec::new();
        let t = Instant::now();
        for _ in 0..n {
            visible_windows(&mut v);
        }
        println!("windows:       {:?} ({} windows)", t.elapsed() / n, v.len());
        let t = Instant::now();
        for _ in 0..n {
            let _ = foreground();
        }
        println!("foreground:    {:?}", t.elapsed() / n);
        let t = Instant::now();
        for _ in 0..n {
            let _ = windows_state();
        }
        println!("notification:  {:?}", t.elapsed() / n);
        let mut p = WindowsProbe::new(GamingSettings::default());
        let t = Instant::now();
        p.read();
        println!(
            "first reading: {:?} (folder list and every path)",
            t.elapsed()
        );
        let c0 = process_cpu_time();
        let t = Instant::now();
        for _ in 0..n {
            p.read();
        }
        println!(
            "reading:       {:?} wall, {:?} cpu",
            t.elapsed() / n,
            (process_cpu_time() - c0) / n
        );
    }
}
