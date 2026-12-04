//! Coming back by itself if the core is killed (Lane B task 8).
//!
//! The core starts a second copy of itself as a small guard (`machine-spirit.exe --guard
//! <core pid>`, no window, no Tauri). The guard waits on the core's process; if the core
//! ends with any exit code but 0 (killed in Task Manager, crashed), the guard starts it
//! again with `--guarded-by <guard pid>`. The core in turn watches its guard and starts a
//! new one if the guard is killed. Quitting from the menu exits with 0, so the guard ends
//! too. Each side gives up after [`MAX_RESTARTS`] restarts in [`RESTART_WINDOW`], so a
//! core that crashes at start cannot loop for ever.

use std::collections::VecDeque;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const MAX_RESTARTS: usize = 5;
pub const RESTART_WINDOW: Duration = Duration::from_secs(600);

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// Restarts allowed in a sliding window of real time.
#[derive(Debug, Default)]
pub struct Budget {
    times: VecDeque<Instant>,
}

impl Budget {
    pub fn allow(&mut self, now: Instant) -> bool {
        while self
            .times
            .front()
            .is_some_and(|&t| now.duration_since(t) >= RESTART_WINDOW)
        {
            self.times.pop_front();
        }
        if self.times.len() >= MAX_RESTARTS {
            return false;
        }
        self.times.push_back(now);
        true
    }
}

/// Waits for process `pid` to end and returns its exit code, or None if it could not be
/// opened (already gone, or not ours to see).
pub fn wait_pid(pid: u32) -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: plain Win32 calls on a handle we open and close here.
    unsafe {
        let h = OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        );
        if h.is_null() {
            return None;
        }
        let waited = WaitForSingleObject(h, INFINITE);
        let mut code: u32 = 0;
        let ok = waited == WAIT_OBJECT_0 && GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok.then_some(code)
    }
}

/// Starts this program again, detached and with no window, with `args`.
pub fn spawn_self(args: &[String]) -> std::io::Result<u32> {
    let exe = std::env::current_exe()?;
    let mk = |flags: u32| {
        let mut c = Command::new(&exe);
        c.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags);
        c
    };
    // Break away from any job (a terminal's or a dev tool's) so killing that does not kill
    // the copy too; not every job allows it, so fall back to a plain start.
    let child = mk(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB)
        .spawn()
        .or_else(|_| mk(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP).spawn())?;
    Ok(child.id())
}

/// The guard process: runs instead of the app when started with `--guard <pid>`.
/// `core_args` are the arguments the core is restarted with.
pub fn run_guard(core_pid: u32, core_args: Vec<String>) -> ! {
    let me = std::process::id();
    let mut pid = core_pid;
    let mut budget = Budget::default();
    log::info!("guard {me}: watching core {pid}");
    loop {
        match wait_pid(pid) {
            Some(0) => {
                log::info!("guard {me}: core {pid} quit normally; guard ends");
                std::process::exit(0);
            }
            None => {
                log::warn!("guard {me}: cannot see core {pid}; guard ends");
                std::process::exit(0);
            }
            Some(code) => log::warn!("guard {me}: core {pid} ended with code {code}"),
        }
        if !budget.allow(Instant::now()) {
            log::error!("guard {me}: core restarted {MAX_RESTARTS} times in 10 minutes; giving up");
            std::process::exit(1);
        }
        std::thread::sleep(Duration::from_secs(2));
        let mut args = core_args.clone();
        args.extend(["--guarded-by".to_owned(), me.to_string()]);
        match spawn_self(&args) {
            Ok(p) => {
                log::info!("guard {me}: started core {p}");
                pid = p;
            }
            Err(e) => {
                log::error!("guard {me}: could not start the core: {e}");
                std::process::exit(1);
            }
        }
    }
}

/// Runs in the core: starts a guard (or adopts the one that started this core) and starts
/// a new one whenever it dies, until `quitting` is set.
pub fn keep_alive(guarded_by: Option<u32>, core_args: Vec<String>, quitting: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("guard-watch".into())
        .spawn(move || {
            let me = std::process::id().to_string();
            let start_guard = || -> Option<u32> {
                let mut args = vec!["--guard".to_owned(), me.clone()];
                args.extend(core_args.iter().cloned());
                match spawn_self(&args) {
                    Ok(p) => {
                        log::info!("started guard {p}");
                        Some(p)
                    }
                    Err(e) => {
                        log::error!("could not start the guard: {e}");
                        None
                    }
                }
            };
            let mut budget = Budget::default();
            let mut guard = guarded_by.or_else(start_guard);
            while let Some(g) = guard {
                wait_pid(g);
                if quitting.load(Ordering::SeqCst) {
                    return;
                }
                log::warn!("guard {g} ended");
                if !budget.allow(Instant::now()) {
                    log::error!(
                        "guard restarted {MAX_RESTARTS} times in 10 minutes; running without one"
                    );
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
                guard = start_guard();
            }
        })
        .expect("guard-watch thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_allows_five_in_ten_minutes() {
        let mut b = Budget::default();
        let t = Instant::now();
        for _ in 0..MAX_RESTARTS {
            assert!(b.allow(t));
        }
        assert!(!b.allow(t + Duration::from_secs(1)));
        assert!(b.allow(t + RESTART_WINDOW));
    }

    #[test]
    fn waits_for_a_process_and_reads_its_exit_code() {
        let mut child = Command::new("cmd").args(["/c", "exit 7"]).spawn().unwrap();
        assert_eq!(wait_pid(child.id()), Some(7));
        child.wait().unwrap();
        // A pid that does not exist.
        assert_eq!(wait_pid(0xFFFF_FFF0), None);
    }
}
