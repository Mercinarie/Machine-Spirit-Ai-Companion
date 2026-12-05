//! Start with Windows (milestone 6): the companion's entry in
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, named after the product
//! ("Machine Spirit"), holding the quoted path of the program, as Tauri's autostart plug-in
//! wrote it before.
//!
//! What this adds over the plug-in: the entry is pointed at *this* program when it points
//! somewhere else (the plug-in only checked that an entry existed, so moving from the dev
//! copy to the installed copy would have kept starting the dev copy at login), other
//! entries that start a program of the same file name are removed (never two companions
//! at login), and a copy that is not installed never takes the entry from an installed one.

use std::path::{Path, PathBuf};

pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Task Manager's on/off switch for each Run entry.
pub const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// "Enabled" in [`APPROVED_KEY`], as Task Manager writes it.
const APPROVED_ON: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// The Run command for a program: its path in quotes.
pub fn command_for(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// The program a Run command starts: the quoted first token, or the text up to `.exe`.
pub fn program_of(cmd: &str) -> Option<PathBuf> {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        return rest.split('"').next().filter(|p| !p.is_empty()).map(PathBuf::from);
    }
    let lower = c.to_ascii_lowercase();
    match lower.find(".exe") {
        Some(i) => Some(PathBuf::from(&c[..i + 4])),
        None => c.split_whitespace().next().map(PathBuf::from),
    }
}

fn same_file_name(a: &Path, b: &Path) -> bool {
    match (a.file_name(), b.file_name()) {
        (Some(x), Some(y)) => x.to_string_lossy().eq_ignore_ascii_case(&y.to_string_lossy()),
        _ => false,
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .replace('/', "\\")
        .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\"))
}

/// What to change in the Run key.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Write our entry with this command.
    pub set: Option<String>,
    /// Whether our entry is new (Task Manager's switch is then turned on too).
    pub fresh: bool,
    /// Entries to delete, by name.
    pub remove: Vec<String>,
    /// Why nothing was written although asked to (for the log).
    pub kept: Option<String>,
}

/// What to do, given the Run key's entries (name, command): `on` is the setting, `name`
/// our entry's name, `exe` this program, `installed` whether this program is the installed
/// app, and `is_installed` whether some other program path is an installed app.
pub fn plan(
    entries: &[(String, String)],
    name: &str,
    exe: &Path,
    on: bool,
    installed: bool,
    is_installed: impl Fn(&Path) -> bool,
) -> Plan {
    let mut p = Plan::default();
    let ours = entries.iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
    // Another entry that starts a program of our file name is a second companion at login.
    for (n, c) in entries {
        if n.eq_ignore_ascii_case(name) {
            continue;
        }
        if program_of(c).is_some_and(|prog| same_file_name(&prog, exe)) {
            p.remove.push(n.clone());
        }
    }
    let want = command_for(exe);
    match (on, ours) {
        (true, None) => {
            p.set = Some(want);
            p.fresh = true;
        }
        (true, Some((_, cmd))) => {
            let prog = program_of(cmd);
            let points_here = prog.as_deref().is_some_and(|q| same_path(q, exe));
            if points_here {
                // Already right.
            } else if !installed
                && let Some(other) = prog.filter(|q| q.is_file() && is_installed(q))
            {
                p.kept = Some(format!(
                    "the installed copy at {} starts with Windows; this copy is not installed and leaves it",
                    other.display()
                ));
            } else {
                p.set = Some(want);
            }
        }
        (false, Some((n, _))) => p.remove.push(n.clone()),
        (false, None) => {}
    }
    p
}

/// Brings the Run key in line with the setting for this program. Returns a line for the
/// log, or an error.
pub fn apply(name: &str, exe: &Path, on: bool, installed: bool) -> Result<String, String> {
    let entries = reg::values(RUN_KEY).map_err(|e| format!("could not read the Run key: {e}"))?;
    let is_installed = |prog: &Path| {
        prog.parent()
            .is_some_and(ms_voice_client::VoiceConfig::is_install)
    };
    let p = plan(&entries, name, exe, on, installed, is_installed);
    let mut said = Vec::new();
    for n in &p.remove {
        reg::delete(RUN_KEY, n).map_err(|e| format!("could not remove Run entry '{n}': {e}"))?;
        let _ = reg::delete(APPROVED_KEY, n);
        said.push(format!("removed the entry '{n}'"));
    }
    if let Some(cmd) = &p.set {
        reg::set_string(RUN_KEY, name, cmd)
            .map_err(|e| format!("could not write Run entry '{name}': {e}"))?;
        if p.fresh && reg::exists(APPROVED_KEY) {
            let _ = reg::set_binary(APPROVED_KEY, name, &APPROVED_ON);
        }
        said.push(format!("'{name}' starts {cmd}"));
    }
    if let Some(k) = p.kept {
        said.push(k);
    }
    if said.is_empty() {
        said.push(if on { "already set" } else { "off" }.to_owned());
    }
    Ok(format!(
        "start with Windows {}: {}",
        if on { "on" } else { "off" },
        said.join("; ")
    ))
}

/// Removes our entry if it starts this program (the uninstaller). An entry that starts
/// another copy is left alone.
pub fn remove_if_ours(name: &str, exe: &Path) -> Result<bool, String> {
    let entries = reg::values(RUN_KEY).map_err(|e| format!("could not read the Run key: {e}"))?;
    let ours = entries.iter().find(|(n, c)| {
        n.eq_ignore_ascii_case(name) && program_of(c).is_some_and(|q| same_path(&q, exe))
    });
    match ours {
        Some((n, _)) => {
            reg::delete(RUN_KEY, n).map_err(|e| e.to_string())?;
            let _ = reg::delete(APPROVED_KEY, n);
            Ok(true)
        }
        None => Ok(false),
    }
}

/// The few registry calls needed, on `HKEY_CURRENT_USER`.
pub mod reg {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY, REG_EXPAND_SZ,
        REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegEnumValueW,
        RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: a key we opened.
            unsafe { RegCloseKey(self.0) };
        }
    }

    fn open(path: &str, access: u32) -> Result<Option<Key>, String> {
        let p = wide(path);
        let mut h: HKEY = std::ptr::null_mut();
        // SAFETY: NUL-terminated path; h receives the key.
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, p.as_ptr(), 0, access, &mut h) };
        match r {
            ERROR_SUCCESS => Ok(Some(Key(h))),
            ERROR_FILE_NOT_FOUND => Ok(None),
            e => Err(format!("error {e}")),
        }
    }

    fn create(path: &str) -> Result<Key, String> {
        let p = wide(path);
        let mut h: HKEY = std::ptr::null_mut();
        // SAFETY: NUL-terminated path; h receives the key.
        let r = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                p.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE | KEY_QUERY_VALUE,
                std::ptr::null(),
                &mut h,
                std::ptr::null_mut(),
            )
        };
        if r == ERROR_SUCCESS {
            Ok(Key(h))
        } else {
            Err(format!("error {r}"))
        }
    }

    pub fn exists(path: &str) -> bool {
        matches!(open(path, KEY_QUERY_VALUE), Ok(Some(_)))
    }

    fn from_wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    /// The string values of a key (name, data); other types are skipped. A missing key has
    /// none.
    pub fn values(path: &str) -> Result<Vec<(String, String)>, String> {
        let Some(k) = open(path, KEY_QUERY_VALUE)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let mut i = 0u32;
        loop {
            let mut name = vec![0u16; 16_384];
            let mut name_len = name.len() as u32;
            let mut ty: REG_VALUE_TYPE = 0;
            let mut data = vec![0u8; 65_536];
            let mut data_len = data.len() as u32;
            // SAFETY: buffers and their lengths are passed together.
            let r = unsafe {
                RegEnumValueW(
                    k.0,
                    i,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null(),
                    &mut ty,
                    data.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if r == ERROR_NO_MORE_ITEMS {
                break;
            }
            i += 1;
            if r != ERROR_SUCCESS {
                continue;
            }
            if ty == REG_SZ || ty == REG_EXPAND_SZ {
                let w: Vec<u16> = data[..data_len as usize]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                out.push((from_wide(&name[..name_len as usize]), from_wide(&w)));
            }
        }
        Ok(out)
    }

    /// One string value and its type (`REG_SZ` or `REG_EXPAND_SZ`); `None` when missing.
    pub fn get_string(path: &str, name: &str) -> Result<Option<(String, REG_VALUE_TYPE)>, String> {
        let Some(k) = open(path, KEY_QUERY_VALUE)? else {
            return Ok(None);
        };
        let n = wide(name);
        let mut ty: REG_VALUE_TYPE = 0;
        let mut len = 0u32;
        // SAFETY: a size query (null data).
        let r = unsafe {
            RegQueryValueExW(k.0, n.as_ptr(), std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut len)
        };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if r != ERROR_SUCCESS {
            return Err(format!("error {r}"));
        }
        let mut data = vec![0u8; len as usize + 2];
        let mut len2 = data.len() as u32;
        // SAFETY: the buffer is at least as large as said.
        let r = unsafe {
            RegQueryValueExW(k.0, n.as_ptr(), std::ptr::null(), &mut ty, data.as_mut_ptr(), &mut len2)
        };
        if r != ERROR_SUCCESS {
            return Err(format!("error {r}"));
        }
        let w: Vec<u16> = data[..len2 as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Ok(Some((from_wide(&w), ty)))
    }

    fn set(path: &str, name: &str, ty: REG_VALUE_TYPE, bytes: &[u8]) -> Result<(), String> {
        let k = create(path)?;
        let n = wide(name);
        // SAFETY: the data pointer and length go together.
        let r = unsafe { RegSetValueExW(k.0, n.as_ptr(), 0, ty, bytes.as_ptr(), bytes.len() as u32) };
        if r == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("error {r}"))
        }
    }

    fn string_bytes(value: &str) -> Vec<u8> {
        wide(value).iter().flat_map(|c| c.to_le_bytes()).collect()
    }

    pub fn set_string(path: &str, name: &str, value: &str) -> Result<(), String> {
        set(path, name, REG_SZ, &string_bytes(value))
    }

    pub fn set_typed_string(
        path: &str,
        name: &str,
        value: &str,
        ty: REG_VALUE_TYPE,
    ) -> Result<(), String> {
        set(path, name, ty, &string_bytes(value))
    }

    pub fn set_binary(path: &str, name: &str, value: &[u8]) -> Result<(), String> {
        set(path, name, REG_BINARY, value)
    }

    /// Deletes a value; a missing key or value is not an error.
    pub fn delete(path: &str, name: &str) -> Result<(), String> {
        let Some(k) = open(path, KEY_SET_VALUE)? else {
            return Ok(());
        };
        let n = wide(name);
        // SAFETY: NUL-terminated name on a key we opened for writing.
        let r = unsafe { RegDeleteValueW(k.0, n.as_ptr()) };
        match r {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
            e => Err(format!("error {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(n: &str, c: &str) -> (String, String) {
        (n.into(), c.into())
    }

    const DEV: &str = r"D:\Work\Machine Spirit\target\release\machine-spirit.exe";
    const INST: &str = r"C:\Users\o\AppData\Local\Machine Spirit\machine-spirit.exe";

    #[test]
    fn program_of_reads_quoted_and_bare_commands() {
        assert_eq!(program_of(&format!("\"{DEV}\"")), Some(PathBuf::from(DEV)));
        assert_eq!(
            program_of(r#""C:\a b\x.exe" --tray"#),
            Some(PathBuf::from(r"C:\a b\x.exe"))
        );
        assert_eq!(
            program_of(r"C:\Program Files\Example App\Example App.exe --startup"),
            Some(PathBuf::from(r"C:\Program Files\Example App\Example App.exe"))
        );
        assert_eq!(program_of("  "), None);
    }

    #[test]
    fn the_installed_copy_takes_the_entry_from_the_dev_copy() {
        let entries = [
            e("Steam", r#""C:\Steam\steam.exe" -silent"#),
            e("Machine Spirit", &format!("\"{DEV}\"")),
        ];
        let p = plan(&entries, "Machine Spirit", Path::new(INST), true, true, |_| false);
        assert_eq!(p.set.as_deref(), Some(format!("\"{INST}\"").as_str()));
        assert!(!p.fresh, "moved, so Task Manager's switch is left as it is");
        assert!(p.remove.is_empty(), "the same entry is rewritten, not a second one added");
    }

    #[test]
    fn nothing_changes_when_it_already_points_here() {
        let entries = [e("machine spirit", &format!("\"{INST}\""))];
        let p = plan(&entries, "Machine Spirit", Path::new(INST), true, true, |_| false);
        assert_eq!(p, Plan::default());
    }

    #[test]
    fn a_fresh_entry_turns_task_managers_switch_on() {
        let p = plan(&[], "Machine Spirit", Path::new(INST), true, true, |_| false);
        assert!(p.fresh);
        assert!(p.set.is_some());
    }

    #[test]
    fn another_entry_for_the_same_program_name_is_removed() {
        let entries = [
            e("Machine Spirit (dev)", &format!("\"{DEV}\"")),
            e("Machine Spirit", &format!("\"{INST}\"")),
            e("Other", r#""C:\x\machine-spirit-say.exe""#),
        ];
        let p = plan(&entries, "Machine Spirit", Path::new(INST), true, true, |_| false);
        assert_eq!(p.remove, ["Machine Spirit (dev)"]);
        assert_eq!(p.set, None);
    }

    #[test]
    fn a_dev_copy_never_takes_the_entry_from_an_installed_copy() {
        let dir = std::env::temp_dir().join(format!("ms-startup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let inst = dir.join("machine-spirit.exe");
        std::fs::write(&inst, b"").unwrap();
        let entries = [e("Machine Spirit", &command_for(&inst))];
        let p = plan(&entries, "Machine Spirit", Path::new(DEV), true, false, |q| {
            q == inst.as_path()
        });
        assert_eq!(p.set, None);
        assert!(p.kept.is_some());
        // The installed copy itself does take it back.
        let p = plan(&entries, "Machine Spirit", Path::new(DEV), true, true, |_| true);
        assert!(p.set.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn off_removes_our_entry_only() {
        let entries = [
            e("Machine Spirit", &format!("\"{DEV}\"")),
            e("Steam", r#""C:\Steam\steam.exe""#),
        ];
        let p = plan(&entries, "Machine Spirit", Path::new(INST), false, true, |_| false);
        assert_eq!(p.remove, ["Machine Spirit"]);
        assert_eq!(p.set, None);
    }

    #[test]
    fn a_test_identity_never_touches_the_owners_entry() {
        let entries = [e("Machine Spirit", &format!("\"{DEV}\""))];
        let test_exe = r"C:\Users\o\AppData\Local\Machine Spirit Install Test\machine-spirit-install-test.exe";
        for on in [true, false] {
            let p = plan(
                &entries,
                "Machine Spirit Install Test",
                Path::new(test_exe),
                on,
                true,
                |_| true,
            );
            assert!(!p.remove.iter().any(|n| n == "Machine Spirit"), "{p:?}");
        }
    }
}
