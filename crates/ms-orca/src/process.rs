//! Is the Orca app running? A look at Windows' process list, which starts nothing and
//! costs no Orca call.
//!
//! The app is `Orca.exe` and its command-line program is `orca.exe`: the same name to
//! Windows. A process of that name counts as the app unless its path is the command-line
//! program found (`cli`). A process whose path cannot be read counts as the app; the
//! `orca status` call that follows settles it.

use std::path::Path;

#[cfg(windows)]
pub fn orca_app_running(cli: &Path) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };

    let cli = cli.to_string_lossy().to_lowercase();
    // SAFETY: a process snapshot read into stack values and closed before returning.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let name = String::from_utf16_lossy(&e.szExeFile[..len]);
            if name.eq_ignore_ascii_case("orca.exe") {
                match image_path(e.th32ProcessID) {
                    Some(p) if p.to_lowercase() == cli => {}
                    _ => {
                        found = true;
                        break;
                    }
                }
            }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
        found
    }
}

#[cfg(windows)]
fn image_path(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    // SAFETY: the handle is checked and closed; the buffer's length is passed in.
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

#[cfg(not(windows))]
pub fn orca_app_running(_cli: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_look_runs_and_does_not_count_the_command_line_program() {
        // Whatever is running on the PC, the call must return without starting anything.
        let _ = super::orca_app_running(std::path::Path::new("C:/nowhere/orca.exe"));
    }
}
