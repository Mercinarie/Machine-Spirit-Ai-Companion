//! Process control: a Windows job object holds `uv` and every process it starts (the venv
//! launcher and the real Python), so one call ends them all, and closing the job (the core
//! exiting or crashing) ends them too.

#[cfg(windows)]
mod imp {
    use std::io;
    use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle};
    use std::process::Child;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, STILL_ACTIVE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        TerminateProcess, WaitForSingleObject,
    };

    /// `CREATE_NO_WINDOW`: the core is a windowless app; the service must not flash a console.
    pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// A kill-on-close job object.
    pub struct Job(HANDLE);

    // The handle is only passed to thread-safe kernel calls.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn new() -> io::Result<Self> {
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let job = Job(h);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of_val(&info) as u32,
                );
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(job)
            }
        }

        pub fn assign(&self, child: &Child) -> io::Result<()> {
            let ok = unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE) };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }

        pub fn terminate(&self) {
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }

        pub fn active_processes(&self) -> Option<u32> {
            unsafe {
                let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
                let ok = QueryInformationJobObject(
                    self.0,
                    JobObjectBasicAccountingInformation,
                    &mut info as *mut _ as *mut _,
                    std::mem::size_of_val(&info) as u32,
                    std::ptr::null_mut(),
                );
                (ok != 0).then_some(info.ActiveProcesses)
            }
        }

        /// Waits until no process is left in the job.
        pub fn wait_empty(&self, timeout: Duration) -> bool {
            let end = Instant::now() + timeout;
            loop {
                match self.active_processes() {
                    Some(0) | None => return true,
                    Some(_) if Instant::now() >= end => return false,
                    Some(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    /// Our own handle to the `uv` process, usable while another thread waits on the `Child`.
    pub struct Proc(OwnedHandle);

    impl Proc {
        pub fn of(child: &Child) -> io::Result<Self> {
            Ok(Proc(child.as_handle().try_clone_to_owned()?))
        }

        fn raw(&self) -> HANDLE {
            self.0.as_raw_handle() as HANDLE
        }

        /// True once the process has ended (waits up to `timeout`).
        pub fn wait(&self, timeout: Duration) -> bool {
            let ms = timeout.as_millis().min(u32::MAX as u128 - 1) as u32;
            unsafe { WaitForSingleObject(self.raw(), ms) == WAIT_OBJECT_0 }
        }

        pub fn terminate(&self) {
            unsafe {
                TerminateProcess(self.raw(), 1);
            }
        }
    }

    /// Whether a process with this id is running now.
    pub fn process_alive(pid: u32) -> bool {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code);
            CloseHandle(h);
            ok != 0 && code == STILL_ACTIVE as u32
        }
    }

    /// Ends a process by id (fallback when the job object could not be used).
    pub fn terminate_pid(pid: u32) {
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    //! Best effort for other systems (the companion targets Windows; untested elsewhere).
    use std::io;
    use std::process::Child;
    use std::time::{Duration, Instant};

    pub struct Job;
    impl Job {
        pub fn new() -> io::Result<Self> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "job objects are Windows only",
            ))
        }
        pub fn assign(&self, _child: &Child) -> io::Result<()> {
            Ok(())
        }
        pub fn terminate(&self) {}
        pub fn wait_empty(&self, _timeout: Duration) -> bool {
            true
        }
    }

    pub struct Proc(u32);
    impl Proc {
        pub fn of(child: &Child) -> io::Result<Self> {
            Ok(Proc(child.id()))
        }
        pub fn wait(&self, timeout: Duration) -> bool {
            let end = Instant::now() + timeout;
            while process_alive(self.0) {
                if Instant::now() >= end {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            true
        }
        pub fn terminate(&self) {
            terminate_pid(self.0);
        }
    }

    pub fn process_alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .is_ok_and(|s| s.success())
    }

    pub fn terminate_pid(pid: u32) {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
}

pub use imp::*;
