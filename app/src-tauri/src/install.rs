//! The installed app (standalone plan, milestone 6).
//!
//! The installer (Tauri's NSIS bundle, `tools/release.ps1`) puts the program in
//! `%LOCALAPPDATA%\Machine Spirit\` with its voice service beside it (`voice-runtime\`,
//! `voice\`, `voice-models\`) and `machine-spirit-say.exe` in `bin\`. The user's data stays
//! in `%LOCALAPPDATA%\MachineSpirit\` and is never touched by an install or an upgrade.
//!
//! The installer's hooks (`nsis/hooks.nsh`) run this program with `--installer <step>`:
//!
//! - `quit`: asks a running companion of this product to quit (as the tray's Quit does, so
//!   its guard ends too) and waits until it has, so its files can be replaced.
//! - `after-install`: puts `bin\` on the user's PATH and the Run key entry on this program
//!   (when Start with Windows is on, the default), replacing the dev copy's entry.
//! - `before-uninstall`: takes `bin\` off the PATH and removes the Run entry if it is ours.
//! - `delete-data`: deletes `%LOCALAPPDATA%\MachineSpirit\` (only when the owner ticked
//!   "delete my personal data" in the uninstaller).
//!
//! These steps start no window and no Tauri, and create no data folder.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A step the installer asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Quit,
    AfterInstall,
    BeforeUninstall,
    DeleteData,
}

impl Step {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "quit" => Step::Quit,
            "after-install" => Step::AfterInstall,
            "before-uninstall" => Step::BeforeUninstall,
            "delete-data" => Step::DeleteData,
            _ => return None,
        })
    }
}

/// Who this build is (from the Tauri config, so the installer test's identity differs).
#[derive(Debug, Clone)]
pub struct Identity {
    /// The product name: the Run key entry's name ("Machine Spirit").
    pub product: String,
    /// The bundle identifier: the single-instance window's name.
    pub identifier: String,
}

/// This program's folder when it is the installed app (its voice service is beside it).
pub fn installed_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    ms_voice_client::VoiceConfig::is_install(&dir).then_some(dir)
}

/// Whether this program is the installed app.
pub fn is_installed() -> bool {
    installed_dir().is_some()
}

/// The folder put on the PATH: it holds only `machine-spirit-say.exe`.
pub fn bin_dir(install: &Path) -> PathBuf {
    install.join("bin")
}

fn path_entries(path: &str) -> impl Iterator<Item = &str> {
    path.split(';').filter(|p| !p.trim().is_empty())
}

fn same_dir(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().trim_end_matches(['\\', '/']).replace('/', "\\");
    norm(a).eq_ignore_ascii_case(&norm(b))
}

/// The user's PATH with `dir` added at the end; `None` when it is already there.
pub fn path_with(path: &str, dir: &str) -> Option<String> {
    if path_entries(path).any(|p| same_dir(p, dir)) {
        return None;
    }
    let mut v: Vec<&str> = path_entries(path).collect();
    v.push(dir);
    Some(v.join(";"))
}

/// The user's PATH without `dir`; `None` when it was not there.
pub fn path_without(path: &str, dir: &str) -> Option<String> {
    if !path_entries(path).any(|p| same_dir(p, dir)) {
        return None;
    }
    Some(
        path_entries(path)
            .filter(|p| !same_dir(p, dir))
            .collect::<Vec<_>>()
            .join(";"),
    )
}

const ENV_KEY: &str = "Environment";

/// Changes the user's PATH (`HKCU\Environment`), keeping its type (`REG_EXPAND_SZ` keeps
/// `%VARS%` working), and tells running programs (Explorer) that it changed.
fn edit_user_path(edit: impl Fn(&str) -> Option<String>) -> Result<bool, String> {
    use crate::startup::reg;
    use windows_sys::Win32::System::Registry::REG_EXPAND_SZ;
    let (path, ty) = reg::get_string(ENV_KEY, "Path")?.unwrap_or((String::new(), REG_EXPAND_SZ));
    let Some(new) = edit(&path) else {
        return Ok(false);
    };
    reg::set_typed_string(ENV_KEY, "Path", &new, ty)?;
    broadcast_environment();
    Ok(true)
}

fn broadcast_environment() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    let what = crate::startup::reg::wide("Environment");
    // SAFETY: a broadcast with a NUL-terminated string that outlives the call.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            what.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            2000,
            std::ptr::null_mut(),
        );
    }
}

/// Whether the data folder may be deleted: it must be `%LOCALAPPDATA%\<DATA_NAME>` exactly.
pub fn safe_to_delete(dir: &Path, local_app_data: &Path) -> bool {
    dir.parent().is_some_and(|p| p == local_app_data)
        && dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(crate::settings::DATA_NAME))
        && !crate::settings::DATA_NAME.is_empty()
}

/// Runs an installer step; returns the exit code. Output goes to stdout, which the
/// installer shows in its details.
pub fn run(step: Step, who: &Identity) -> i32 {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            println!("machine-spirit: no program path: {e}");
            return 1;
        }
    };
    let result = match step {
        Step::Quit => quit_running(who, Duration::from_secs(30)),
        Step::AfterInstall => after_install(who, &exe),
        Step::BeforeUninstall => before_uninstall(who, &exe),
        Step::DeleteData => delete_data(),
    };
    match result {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            0
        }
        Err(e) => {
            println!("machine-spirit --installer: {e}");
            1
        }
    }
}

fn after_install(who: &Identity, exe: &Path) -> Result<Vec<String>, String> {
    let mut said = Vec::new();
    let install = exe.parent().ok_or("no install folder")?;
    let bin = bin_dir(install);
    let bin_s = bin.display().to_string();
    match edit_user_path(|p| path_with(p, &bin_s)) {
        Ok(true) => said.push(format!("{bin_s} is on your PATH (machine-spirit-say)")),
        Ok(false) => said.push(format!("{bin_s} was already on your PATH")),
        Err(e) => said.push(format!("could not put {bin_s} on the PATH: {e}")),
    }
    // Start with Windows, as the settings say; a first install has none yet: on.
    let on = read_start_with_windows(&crate::settings::home_dir());
    said.push(crate::startup::apply(&who.product, exe, on, true)?);
    Ok(said)
}

/// `start_with_windows` from an existing `config.toml`, without creating one (true when
/// there is none or it does not say).
pub fn read_start_with_windows(home: &Path) -> bool {
    std::fs::read_to_string(crate::settings::Settings::path(home))
        .ok()
        .and_then(|s| s.parse::<toml::Table>().ok())
        .and_then(|t| t.get("start_with_windows").and_then(|v| v.as_bool()))
        .unwrap_or(true)
}

fn before_uninstall(who: &Identity, exe: &Path) -> Result<Vec<String>, String> {
    let mut said = Vec::new();
    let install = exe.parent().ok_or("no install folder")?;
    let bin_s = bin_dir(install).display().to_string();
    match edit_user_path(|p| path_without(p, &bin_s)) {
        Ok(true) => said.push(format!("{bin_s} is off your PATH")),
        Ok(false) => {}
        Err(e) => said.push(format!("could not take {bin_s} off the PATH: {e}")),
    }
    if crate::startup::remove_if_ours(&who.product, exe)? {
        said.push(format!("the Run entry '{}' is removed", who.product));
    }
    Ok(said)
}

fn delete_data() -> Result<Vec<String>, String> {
    let lad = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("LOCALAPPDATA is not set")?;
    // Always the default folder: MACHINE_SPIRIT_HOME is for tests and second copies.
    let dir = crate::settings::default_home_dir();
    if !safe_to_delete(&dir, &lad) {
        return Err(format!("refusing to delete {}", dir.display()));
    }
    if !dir.exists() {
        return Ok(vec![format!("{} was not there", dir.display())]);
    }
    std::fs::remove_dir_all(&dir).map_err(|e| format!("could not delete {}: {e}", dir.display()))?;
    Ok(vec![format!("deleted {}", dir.display())])
}

/// The single-instance plug-in's window for this identifier (`<id>-sic`, `<id>-siw`).
fn instance_window(identifier: &str) -> Option<isize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let class = crate::startup::reg::wide(&format!("{identifier}-sic"));
    let name = crate::startup::reg::wide(&format!("{identifier}-siw"));
    // SAFETY: NUL-terminated strings.
    let h = unsafe { FindWindowW(class.as_ptr(), name.as_ptr()) };
    (!h.is_null()).then_some(h as isize)
}

/// What a second start sends to the first (the plug-in's format: the working folder, then
/// each argument, separated by NULs).
pub fn second_start_payload(cwd: &str, exe: &str, args: &[&str]) -> String {
    let mut s = cwd.to_owned();
    for a in std::iter::once(exe).chain(args.iter().copied()) {
        s.push('\0');
        s.push_str(a);
    }
    s
}

/// Asks the running companion of this identifier to quit, as `machine-spirit.exe --quit`
/// would (a clean quit: exit code 0, so its guard ends too), without starting a second
/// copy, then waits until its window and every process of this program are gone.
fn quit_running(who: &Identity, wait: Duration) -> Result<Vec<String>, String> {
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SMTO_NORMAL, SendMessageTimeoutW, WM_COPYDATA};
    const SINGLE_INSTANCE_DATA_NUL: usize = 1543;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut said = Vec::new();
    let t0 = Instant::now();
    if let Some(h) = instance_window(&who.identifier) {
        let cwd = std::env::current_dir().unwrap_or_default();
        let data = second_start_payload(
            &cwd.to_string_lossy(),
            &exe.to_string_lossy(),
            &["--quit"],
        );
        let bytes = data.as_bytes();
        let cds = COPYDATASTRUCT {
            dwData: SINGLE_INSTANCE_DATA_NUL,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        // SAFETY: the window belongs to the plug-in; cds and bytes outlive the call.
        unsafe {
            SendMessageTimeoutW(
                h as _,
                WM_COPYDATA,
                0,
                &cds as *const _ as isize,
                SMTO_NORMAL,
                5000,
                std::ptr::null_mut(),
            );
        }
        while instance_window(&who.identifier).is_some() && t0.elapsed() < wait {
            std::thread::sleep(Duration::from_millis(200));
        }
        if instance_window(&who.identifier).is_some() {
            return Err(format!("{} did not quit within {:?}", who.product, wait));
        }
        said.push(format!(
            "{} quit in {:.1} s",
            who.product,
            t0.elapsed().as_secs_f32()
        ));
    }
    // Its guard and anything else still running from this very file.
    while !processes_of(&exe).is_empty() && t0.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(200));
    }
    let left = processes_of(&exe);
    if !left.is_empty() {
        return Err(format!("still running from {}: pids {left:?}", exe.display()));
    }
    if said.is_empty() {
        said.push(format!("{} was not running", who.product));
    }
    Ok(said)
}

/// Process ids (other than this one) whose program is `exe`.
fn processes_of(exe: &Path) -> Vec<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    let me = std::process::id();
    let want = exe.to_string_lossy().to_string();
    let name = exe
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut out = Vec::new();
    // SAFETY: a process snapshot walked with a correctly sized entry, handles closed.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            let file = String::from_utf16_lossy(&e.szExeFile[..len]);
            if e.th32ProcessID != me && file.eq_ignore_ascii_case(&name) {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
                if !h.is_null() {
                    let mut buf = [0u16; 1024];
                    let mut n = buf.len() as u32;
                    if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut n)
                        != 0
                    {
                        let path = String::from_utf16_lossy(&buf[..n as usize]);
                        if path.eq_ignore_ascii_case(&want) {
                            out.push(e.th32ProcessID);
                        }
                    }
                    CloseHandle(h);
                }
            }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_parse() {
        assert_eq!(Step::parse("quit"), Some(Step::Quit));
        assert_eq!(Step::parse("after-install"), Some(Step::AfterInstall));
        assert_eq!(Step::parse("before-uninstall"), Some(Step::BeforeUninstall));
        assert_eq!(Step::parse("delete-data"), Some(Step::DeleteData));
        assert_eq!(Step::parse("format-c"), None);
    }

    #[test]
    fn path_gets_the_folder_once() {
        let bin = r"C:\Users\o\AppData\Local\Machine Spirit\bin";
        assert_eq!(
            path_with(r"C:\a;C:\b", bin).unwrap(),
            format!(r"C:\a;C:\b;{bin}")
        );
        assert_eq!(path_with(&format!(r"C:\a;{bin}\"), bin), None);
        assert_eq!(
            path_with(&format!(r"C:\a;{}", bin.to_uppercase()), bin),
            None
        );
        assert_eq!(path_with("", bin).unwrap(), bin);
        assert_eq!(path_with("C:\\a;;", bin).unwrap(), format!("C:\\a;{bin}"));
    }

    #[test]
    fn path_loses_only_the_folder() {
        let bin = r"C:\Users\o\AppData\Local\Machine Spirit\bin";
        assert_eq!(
            path_without(&format!(r"C:\a;{bin};%USERPROFILE%\x"), bin).unwrap(),
            r"C:\a;%USERPROFILE%\x"
        );
        assert_eq!(path_without(r"C:\a;C:\b", bin), None);
        // A longer folder that only starts the same stays.
        assert_eq!(path_without(&format!(r"{bin}2;C:\a"), bin), None);
    }

    #[test]
    fn only_the_data_folder_itself_may_be_deleted() {
        let lad = Path::new(r"C:\Users\o\AppData\Local");
        let name = crate::settings::DATA_NAME;
        assert!(safe_to_delete(&lad.join(name), lad));
        assert!(!safe_to_delete(lad, lad));
        assert!(!safe_to_delete(&lad.join("Other"), lad));
        assert!(!safe_to_delete(&lad.join("x").join(name), lad));
        assert!(!safe_to_delete(Path::new(r"C:\"), lad));
    }

    #[test]
    fn second_start_payload_is_nul_separated() {
        assert_eq!(
            second_start_payload(r"C:\x", r"C:\a.exe", &["--quit"]),
            "C:\\x\0C:\\a.exe\0--quit"
        );
    }

    #[test]
    fn start_with_windows_defaults_to_on_without_creating_a_config() {
        let home = std::env::temp_dir().join(format!("ms-install-sww-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert!(read_start_with_windows(&home));
        assert!(!home.exists(), "nothing created");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("config.toml"), "start_with_windows = false\n").unwrap();
        assert!(!read_start_with_windows(&home));
        std::fs::write(home.join("config.toml"), "hotkey = \"F9\"\n").unwrap();
        assert!(read_start_with_windows(&home));
        let _ = std::fs::remove_dir_all(&home);
    }
}
