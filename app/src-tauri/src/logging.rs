//! Logs (plan 2.7): `logs\core.log` plus `core.1.log` .. `core.4.log`, 1 MB each, the
//! oldest dropped. Debug builds also print to stderr. Every line goes through
//! [`crate::redact`] first, so keys, tokens and passwords are never written.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MAX_BYTES: u64 = 1024 * 1024;
pub const FILES: usize = 5;

/// A file that rotates when it passes [`MAX_BYTES`].
pub struct Rotating {
    dir: PathBuf,
    stem: String,
    file: Option<File>,
    size: u64,
}

impl Rotating {
    pub fn new(dir: &Path, stem: &str) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let mut r = Self {
            dir: dir.to_path_buf(),
            stem: stem.to_owned(),
            file: None,
            size: 0,
        };
        r.open();
        r
    }

    fn name(&self, n: usize) -> PathBuf {
        if n == 0 {
            self.dir.join(format!("{}.log", self.stem))
        } else {
            self.dir.join(format!("{}.{n}.log", self.stem))
        }
    }

    fn open(&mut self) {
        let p = self.name(0);
        self.file = OpenOptions::new().create(true).append(true).open(&p).ok();
        self.size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    }

    fn rotate(&mut self) {
        self.file = None;
        let _ = std::fs::remove_file(self.name(FILES - 1));
        for n in (0..FILES - 1).rev() {
            let _ = std::fs::rename(self.name(n), self.name(n + 1));
        }
        self.open();
    }

    pub fn write_line(&mut self, line: &str) {
        if self.size + line.len() as u64 + 1 > MAX_BYTES {
            self.rotate();
        }
        if let Some(f) = self.file.as_mut()
            && writeln!(f, "{line}").is_ok()
        {
            self.size += line.len() as u64 + 1;
        }
    }
}

struct Logger {
    out: Mutex<Rotating>,
    stderr: bool,
    tag: &'static str,
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        // Debug lines from the core itself, plus ms-orca's one line per orca call.
        m.level() <= log::Level::Info
            || m.target().starts_with("machine_spirit")
            || m.target() == "orca"
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        // Secret-looking words (keys, tokens, passwords) never reach the file.
        let msg = r.args().to_string();
        let line = format!(
            "{ms} {} {:5} {}",
            self.tag,
            r.level(),
            crate::redact::redact(&msg)
        );
        if self.stderr {
            eprintln!("{line}");
        }
        if let Ok(mut o) = self.out.lock() {
            o.write_line(&line);
        }
    }

    fn flush(&self) {}
}

/// Installs the logger writing to `<home>\logs\<stem>.log`.
pub fn init(home: &Path, stem: &str, tag: &'static str) {
    let logger = Logger {
        out: Mutex::new(Rotating::new(&home.join("logs"), stem)),
        stderr: cfg!(debug_assertions),
        tag,
    };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(log::LevelFilter::Debug);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_into_five_files_of_a_megabyte() {
        let dir = std::env::temp_dir().join(format!("ms-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut r = Rotating::new(&dir, "core");
        let line = "x".repeat(1023);
        for _ in 0..(1024 * 7) {
            r.write_line(&line);
        }
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "core.1.log",
                "core.2.log",
                "core.3.log",
                "core.4.log",
                "core.log"
            ]
        );
        for n in &names {
            assert!(std::fs::metadata(dir.join(n)).unwrap().len() <= MAX_BYTES);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
