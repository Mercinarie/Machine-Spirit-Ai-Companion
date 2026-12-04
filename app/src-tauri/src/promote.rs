//! Keeps the tray icon on the taskbar instead of the hidden overflow.
//!
//! Windows 11 puts a new tray icon in the overflow and records it under
//! `HKCU\Control Panel\NotifyIconSettings\<id>` (with `ExecutablePath`). `IsPromoted = 1`
//! is what Settings > Taskbar > "Other system tray icons" writes to show it. The tray is the
//! companion's main control (owner decision), so the core sets it once, and only while the
//! value is absent: if the owner hides the icon later, Windows writes 0 and that stays.

use std::path::Path;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, RegCloseKey, RegEnumKeyExW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};

const ROOT: &str = r"Control Panel\NotifyIconSettings";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from RegOpenKeyExW.
        unsafe { RegCloseKey(self.0) };
    }
}

fn open(parent: HKEY, path: &str, access: u32) -> Option<Key> {
    let mut h: HKEY = std::ptr::null_mut();
    // SAFETY: valid parent, NUL-terminated path, out pointer on the stack.
    let r = unsafe { RegOpenKeyExW(parent, wide(path).as_ptr(), 0, access, &mut h) };
    (r == ERROR_SUCCESS).then_some(Key(h))
}

fn read_string(k: &Key, name: &str) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let mut ty = 0u32;
    // SAFETY: buffer and length describe the same memory.
    let r = unsafe {
        RegQueryValueExW(
            k.0,
            wide(name).as_ptr(),
            std::ptr::null(),
            &mut ty,
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let n = (len as usize / 2).min(buf.len());
    Some(
        String::from_utf16_lossy(&buf[..n])
            .trim_end_matches('\0')
            .to_owned(),
    )
}

fn has_value(k: &Key, name: &str) -> bool {
    let mut len = 0u32;
    // SAFETY: size query only.
    unsafe {
        RegQueryValueExW(
            k.0,
            wide(name).as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut len,
        ) == ERROR_SUCCESS
    }
}

/// Finds this program's tray entry and promotes it if nobody has decided yet. Returns
/// what it did, for the log.
pub fn promote(exe: &Path) -> &'static str {
    let Some(root) = open(HKEY_CURRENT_USER, ROOT, KEY_READ) else {
        return "no NotifyIconSettings key";
    };
    let want = exe.to_string_lossy().to_lowercase();
    let mut i = 0u32;
    loop {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        // SAFETY: name buffer and length match.
        let r = unsafe {
            RegEnumKeyExW(
                root.0,
                i,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if r != ERROR_SUCCESS {
            return "entry not found yet";
        }
        i += 1;
        let sub = String::from_utf16_lossy(&name[..len as usize]);
        let Some(k) = open(root.0, &sub, KEY_READ | KEY_SET_VALUE) else {
            continue;
        };
        if read_string(&k, "ExecutablePath").map(|p| p.to_lowercase()) != Some(want.clone()) {
            continue;
        }
        if has_value(&k, "IsPromoted") {
            return "already decided";
        }
        let one: u32 = 1;
        // SAFETY: 4-byte DWORD value.
        let r = unsafe {
            RegSetValueExW(
                k.0,
                wide("IsPromoted").as_ptr(),
                0,
                REG_DWORD,
                (&one as *const u32).cast(),
                4,
            )
        };
        return if r == ERROR_SUCCESS {
            "promoted"
        } else {
            "could not set IsPromoted"
        };
    }
}

/// Tries a few times over the first minute (Explorer writes the entry shortly after the
/// icon first appears).
pub fn promote_soon() {
    std::thread::Builder::new()
        .name("tray-promote".into())
        .spawn(|| {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            for wait in [2, 5, 15, 40] {
                std::thread::sleep(std::time::Duration::from_secs(wait));
                let r = promote(&exe);
                log::info!("tray icon on the taskbar: {r}");
                if r != "entry not found yet" {
                    return;
                }
            }
        })
        .expect("tray-promote thread");
}
