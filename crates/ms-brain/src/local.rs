//! The local lane (standalone plan, milestone 5): llama.cpp's `llama-server` with a small
//! model, run as a child of the core.
//!
//! The rules that keep it out of games (plan section 1, "The local model"):
//!
//! 1. It loads only when a turn actually falls to it, never "just in case".
//! 2. It never starts while it is not allowed: the core allows it on the desktop and
//!    forbids it when going away (a game, or the user's pause). [`LocalModel::allow`]`(false)`
//!    kills a running server and waits until the process is gone; Windows frees its
//!    graphics memory when the process ends.
//! 3. It is killed after a few idle minutes (3 by default), so a game started later finds
//!    nothing loaded.
//! 4. It lives in a kill-on-close job object, so it dies with the core even on a crash.
//! 5. It listens on 127.0.0.1 only, on a random port, with a one-time key (handed over in
//!    a file that is deleted once the server is up, so it is not on its command line), at
//!    below-normal priority.

use std::io::{BufRead, BufReader};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{BrainEvent, Failure, Provider, Sink, TurnDone, TurnHandle, Usage, http};

/// The local lane's settings.
#[derive(Debug, Clone)]
pub struct LocalConfig {
    /// `llama-server.exe`.
    pub server_exe: PathBuf,
    /// The model file (GGUF).
    pub model: PathBuf,
    /// The persona, sent as the system message.
    pub persona_file: PathBuf,
    /// Where the one-time key file and the server's log go (the brain folder).
    pub work_dir: PathBuf,
    /// Layers on the graphics card: "all", "auto" or a number.
    pub gpu_layers: String,
    /// The context window in tokens.
    pub context: u32,
    /// The longest answer in tokens.
    pub max_tokens: u32,
    /// Unloaded after this long with no turn.
    pub idle: Duration,
    /// The model must be loaded within this.
    pub load_timeout: Duration,
    /// No first word in this time after loading: the turn is given up.
    pub first_word_timeout: Duration,
    /// The whole turn is stopped after this.
    pub turn_timeout: Duration,
    /// Run at below-normal priority (the plan's rule). While the processor is saturated
    /// (a build) a below-normal server can wait seconds for its turn; `false` runs it at
    /// normal priority.
    pub below_normal: bool,
}

impl LocalConfig {
    /// The model's name for the tray and the ledger: the file's stem.
    pub fn model_name(&self) -> String {
        self.model
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "model".into())
    }

    /// The server's command line (the port and key file vary per start).
    pub fn args(&self, port: u16, key_file: &std::path::Path) -> Vec<std::ffi::OsString> {
        let mut a: Vec<std::ffi::OsString> = vec!["-m".into(), self.model.clone().into()];
        for s in [
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "-ngl",
            &self.gpu_layers,
            "-c",
            &self.context.to_string(),
            "-np",
            "1",
            // Thinking models answer at once; a spoken reply has no time for a monologue.
            "--reasoning-budget",
            "0",
            "--alias",
            "local",
            "--api-key-file",
        ] {
            a.push(s.into());
        }
        a.push(key_file.as_os_str().to_owned());
        if self.below_normal {
            // Below-normal priority for its CPU threads too.
            a.push("--prio".into());
            a.push("-1".into());
        }
        a
    }
}

struct Server {
    child: Child,
    job: Option<crate::sys::Job>,
    port: u16,
    key: String,
    /// Which start this is; a turn that waited on an older one gives up.
    generation: u64,
    ready: bool,
    started: Instant,
}

struct Inner {
    allowed: bool,
    server: Option<Server>,
    generation: u64,
    busy: u32,
    last_used: Instant,
}

/// The local lane. Shared: the router holds it as a [`Provider`], the app holds it to
/// allow, forbid and unload it. Dropping it unloads the model.
pub struct LocalModel {
    core: Arc<Core>,
}

/// What a turn's thread shares with the lane.
struct Core {
    cfg: LocalConfig,
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for LocalModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label())
    }
}

impl LocalModel {
    /// Not allowed until the core says so (it does at start when on the desktop).
    pub fn new(cfg: LocalConfig) -> Self {
        Self {
            core: Arc::new(Core {
                cfg,
                inner: Arc::new(Mutex::new(Inner {
                    allowed: false,
                    server: None,
                    generation: 0,
                    busy: 0,
                    last_used: Instant::now(),
                })),
            }),
        }
    }

    pub fn config(&self) -> &LocalConfig {
        &self.core.cfg
    }

    /// Allow loading (on the desktop), or forbid it: forbidding kills a loaded model at
    /// once and returns when its process is gone.
    pub fn allow(&self, on: bool) {
        let server = {
            let mut i = self.core.inner.lock().expect("local lock");
            i.allowed = on;
            if on { None } else { i.server.take() }
        };
        if let Some(s) = server {
            let ms = kill_wait(s);
            log::info!("local model: unloaded for going away, gone in {ms} ms");
        }
    }

    /// Unloads the model now (idle, or the tray). True when one was loaded.
    pub fn unload(&self) -> bool {
        let server = self.core.inner.lock().expect("local lock").server.take();
        match server {
            Some(s) => {
                let ms = kill_wait(s);
                log::info!("local model: unloaded, gone in {ms} ms");
                true
            }
            None => false,
        }
    }

    /// A model is in memory (or loading).
    pub fn loaded(&self) -> bool {
        self.core.inner.lock().expect("local lock").server.is_some()
    }

    /// The server's process id, while loaded.
    pub fn server_pid(&self) -> Option<u32> {
        self.core
            .inner
            .lock()
            .expect("local lock")
            .server
            .as_ref()
            .map(|s| s.child.id())
    }

    pub fn allowed(&self) -> bool {
        self.core.inner.lock().expect("local lock").allowed
    }

    /// The runtime and the model are on disk.
    pub fn files_ready(&self) -> Result<(), String> {
        if !self.core.cfg.server_exe.is_file() {
            return Err(format!(
                "llama-server not found at {}",
                self.core.cfg.server_exe.display()
            ));
        }
        if !self.core.cfg.model.is_file() {
            return Err(format!(
                "no local model at {}",
                self.core.cfg.model.display()
            ));
        }
        Ok(())
    }
}

impl Core {
    fn label(&self) -> String {
        format!("Local ({})", self.cfg.model_name())
    }

    /// Starts the server if it is not running, and waits until it answers. Called on the
    /// turn's own thread.
    fn ensure_server(&self, cancelled: &AtomicBool) -> Result<(u16, String), Failure> {
        match self.ensure_once(cancelled) {
            // Its port was taken between choosing it and binding it (or another quick
            // failure): one more try on a new port.
            Err(Load::Early(why)) => {
                log::warn!("local model: {why}; trying once more");
                self.ensure_once(cancelled).map_err(Load::into_failure)
            }
            r => r.map_err(Load::into_failure),
        }
    }

    fn ensure_once(&self, cancelled: &AtomicBool) -> Result<(u16, String), Load> {
        let generation = {
            let mut i = self.inner.lock().expect("local lock");
            if !i.allowed {
                return Err(Load::Failed(Failure::Crashed(
                    "the local model may not load now (gaming or paused)".into(),
                )));
            }
            match &i.server {
                Some(s) if s.ready => return Ok((s.port, s.key.clone())),
                Some(s) => s.generation,
                None => {
                    i.generation += 1;
                    let generation = i.generation;
                    let s = self.spawn(generation).map_err(Load::Failed)?;
                    log::info!(
                        "local model: loading {} (pid {}, port {})",
                        self.cfg.model_name(),
                        s.child.id(),
                        s.port
                    );
                    i.server = Some(s);
                    i.last_used = Instant::now();
                    self.start_reaper(generation);
                    generation
                }
            }
        };
        let deadline = Instant::now() + self.cfg.load_timeout;
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err(Load::Failed(Failure::Cancelled {
                    partial: String::new(),
                }));
            }
            let port = {
                let mut i = self.inner.lock().expect("local lock");
                let Some(s) = i.server.as_mut().filter(|s| s.generation == generation) else {
                    return Err(Load::Failed(Failure::Crashed(
                        "the local model was unloaded".into(),
                    )));
                };
                if let Ok(Some(code)) = s.child.try_wait() {
                    let s = i.server.take().expect("server");
                    drop(i);
                    let early = s.started.elapsed() < Duration::from_secs(3);
                    kill_wait(s);
                    let why =
                        format!("llama-server ended while loading ({code}); see local-server.log");
                    return Err(if early {
                        Load::Early(why)
                    } else {
                        Load::Failed(Failure::Crashed(why))
                    });
                }
                if s.ready {
                    return Ok((s.port, s.key.clone()));
                }
                s.port
            };
            if http::healthy(port, Duration::from_millis(500)) {
                let mut i = self.inner.lock().expect("local lock");
                if let Some(s) = i.server.as_mut().filter(|s| s.generation == generation) {
                    s.ready = true;
                    log::info!(
                        "local model: ready in {} ms",
                        s.started.elapsed().as_millis()
                    );
                    let _ = std::fs::remove_file(self.key_file());
                    return Ok((s.port, s.key.clone()));
                }
                continue;
            }
            if Instant::now() > deadline {
                let s = self.inner.lock().expect("local lock").server.take();
                if let Some(s) = s {
                    kill_wait(s);
                }
                return Err(Load::Failed(Failure::Crashed(
                    "the local model did not load in time".into(),
                )));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn key_file(&self) -> PathBuf {
        self.cfg.work_dir.join("local-server.key")
    }

    fn spawn(&self, generation: u64) -> Result<Server, Failure> {
        let port = free_port().map_err(|e| Failure::Crashed(format!("no free port: {e}")))?;
        let key = one_time_key();
        let _ = std::fs::create_dir_all(&self.cfg.work_dir);
        std::fs::write(self.key_file(), &key)
            .map_err(|e| Failure::Crashed(format!("could not write the key file: {e}")))?;
        let log = std::fs::File::create(self.cfg.work_dir.join("local-server.log"))
            .map(Stdio::from)
            .unwrap_or_else(|_| Stdio::null());
        let mut cmd = Command::new(&self.cfg.server_exe);
        cmd.args(self.cfg.args(port, &self.key_file()))
            .current_dir(&self.cfg.work_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let priority = if self.cfg.below_normal {
                crate::sys::BELOW_NORMAL_PRIORITY_CLASS
            } else {
                0
            };
            cmd.creation_flags(crate::sys::CREATE_NO_WINDOW | priority);
        }
        let child = cmd.spawn().map_err(|e| {
            let _ = std::fs::remove_file(self.key_file());
            Failure::NotInstalled(format!(
                "could not start {}: {e}",
                self.cfg.server_exe.display()
            ))
        })?;
        let job = match crate::sys::Job::new().and_then(|j| j.assign(&child).map(|()| j)) {
            Ok(j) => Some(j),
            Err(e) => {
                log::warn!("local model: no job object ({e}); unloading kills only the server");
                None
            }
        };
        Ok(Server {
            child,
            job,
            port,
            key,
            generation,
            ready: false,
            started: Instant::now(),
        })
    }

    /// Unloads the server of this generation once it has been idle long enough.
    fn start_reaper(&self, generation: u64) {
        let inner = self.inner.clone();
        let idle = self.cfg.idle;
        let step = (idle / 4).clamp(Duration::from_millis(50), Duration::from_secs(15));
        std::thread::Builder::new()
            .name("local-idle".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(step);
                    let server = {
                        let mut i = inner.lock().expect("local lock");
                        match &i.server {
                            Some(s) if s.generation == generation => {}
                            _ => return,
                        }
                        if i.busy > 0 || i.last_used.elapsed() < idle {
                            continue;
                        }
                        i.server.take()
                    };
                    if let Some(s) = server {
                        let ms = kill_wait(s);
                        log::info!(
                            "local model: unloaded after {} s idle, gone in {ms} ms",
                            idle.as_secs()
                        );
                    }
                    return;
                }
            })
            .expect("local-idle thread");
    }

    fn persona(&self) -> String {
        std::fs::read_to_string(&self.cfg.persona_file)
            .unwrap_or_else(|_| crate::DEFAULT_PERSONA.to_owned())
    }

    /// The turn itself, on its own thread.
    fn run_turn(&self, prompt: &str, ctl: &TurnCtl, sink: &mut Sink) -> Result<TurnDone, Failure> {
        let started = Instant::now();
        let (port, key) = self.ensure_server(&ctl.cancelled)?;
        let label = self.label();
        sink(BrainEvent::Started {
            model: label.clone(),
        });
        let body = serde_json::json!({
            "model": "local",
            "messages": [
                { "role": "system", "content": self.persona() },
                { "role": "user", "content": prompt },
            ],
            "stream": true,
            "stream_options": { "include_usage": true },
            "max_tokens": self.cfg.max_tokens,
            "temperature": 0.7,
            "cache_prompt": true,
            "chat_template_kwargs": { "enable_thinking": false },
        })
        .to_string();
        let stream = TcpStream::connect_timeout(&http::loopback(port), Duration::from_secs(2))
            .map_err(|e| Failure::Crashed(format!("could not reach llama-server: {e}")))?;
        let _ = stream.set_read_timeout(Some(self.cfg.first_word_timeout));
        if let Ok(s) = stream.try_clone() {
            *ctl.stream.lock().expect("stream lock") = Some(s);
        }
        if ctl.cancelled.load(Ordering::SeqCst) {
            return Err(Failure::Cancelled {
                partial: String::new(),
            });
        }
        let mut text = String::new();
        let lost = |text: &String, e: std::io::Error| -> Failure {
            if ctl.cancelled.load(Ordering::SeqCst) {
                Failure::Cancelled {
                    partial: text.clone(),
                }
            } else if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) {
                if text.is_empty() {
                    Failure::NoAnswer
                } else {
                    Failure::Crashed("the local answer stalled".into())
                }
            } else {
                Failure::Crashed(format!("the local model broke off: {e}"))
            }
        };
        let resp = http::request(
            stream.try_clone().map_err(|e| lost(&text, e))?,
            "POST",
            "/v1/chat/completions",
            &key,
            Some(&body),
        )
        .map_err(|e| lost(&text, e))?;
        if resp.status != 200 {
            let mut err = String::new();
            let _ =
                std::io::Read::read_to_string(&mut std::io::Read::take(resp.body, 400), &mut err);
            return Err(Failure::Api(format!(
                "llama-server answered {}: {}",
                resp.status,
                err.trim()
            )));
        }
        let mut first_word_ms: Option<u64> = None;
        let mut usage = Usage::default();
        for line in BufReader::new(resp.body).lines() {
            let line = line.map_err(|e| lost(&text, e))?;
            if started.elapsed() > self.cfg.turn_timeout {
                return Err(Failure::Crashed("the local answer took too long".into()));
            }
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(data) else {
                continue;
            };
            if let Some(e) = v.get("error") {
                return Err(Failure::Api(format!("llama-server: {e}")));
            }
            if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
                usage.input = u["prompt_tokens"].as_u64().unwrap_or(0);
                usage.output = u["completion_tokens"].as_u64().unwrap_or(0);
            }
            if let Some(t) = v["choices"][0]["delta"]["content"].as_str()
                && !t.is_empty()
            {
                if first_word_ms.is_none() {
                    first_word_ms = Some(started.elapsed().as_millis() as u64);
                }
                text.push_str(t);
                sink(BrainEvent::Delta(t.to_owned()));
            }
        }
        if ctl.cancelled.load(Ordering::SeqCst) {
            return Err(Failure::Cancelled { partial: text });
        }
        if text.trim().is_empty() {
            return Err(Failure::Crashed("the local model gave no answer".into()));
        }
        let total_ms = started.elapsed().as_millis() as u64;
        Ok(TurnDone {
            text,
            model: label,
            usage,
            cost_usd: 0.0,
            first_word_ms: first_word_ms.unwrap_or(total_ms),
            total_ms,
            limits: None,
        })
    }
}

impl Drop for LocalModel {
    fn drop(&mut self) {
        if let Ok(mut i) = self.core.inner.lock()
            && let Some(s) = i.server.take()
        {
            kill_wait(s);
        }
    }
}

/// Why loading failed.
enum Load {
    /// The server ended within seconds of starting.
    Early(String),
    Failed(Failure),
}

impl Load {
    fn into_failure(self) -> Failure {
        match self {
            Load::Early(why) => Failure::Crashed(why),
            Load::Failed(f) => f,
        }
    }
}

#[derive(Default)]
struct TurnCtl {
    cancelled: AtomicBool,
    stream: Mutex<Option<TcpStream>>,
}

impl Provider for LocalModel {
    fn label(&self) -> String {
        self.core.label()
    }

    fn available(&self) -> Result<(), String> {
        if !self.allowed() {
            return Err("not allowed now (gaming or paused)".into());
        }
        self.files_ready()
    }

    fn start(&self, prompt: String, mut sink: Sink) -> Result<TurnHandle, Failure> {
        self.files_ready().map_err(Failure::NotInstalled)?;
        if !self.allowed() {
            return Err(Failure::Crashed(
                "the local model may not load now (gaming or paused)".into(),
            ));
        }
        let ctl = Arc::new(TurnCtl::default());
        self.core.inner.lock().expect("local lock").busy += 1;
        let me = self.core.clone();
        let c2 = ctl.clone();
        std::thread::Builder::new()
            .name("brain-local".into())
            .spawn(move || {
                let r = me.run_turn(&prompt, &c2, &mut sink);
                {
                    let mut i = me.inner.lock().expect("local lock");
                    i.busy = i.busy.saturating_sub(1);
                    i.last_used = Instant::now();
                }
                match r {
                    Ok(d) => {
                        log::info!(
                            "local model: answered in {} ms (first word {} ms), tokens in {}, out {}",
                            d.total_ms,
                            d.first_word_ms,
                            d.usage.input,
                            d.usage.output
                        );
                        sink(BrainEvent::Done(d))
                    }
                    Err(f) => sink(BrainEvent::Failed(f)),
                }
            })
            .expect("brain-local thread");
        Ok(TurnHandle::new(Box::new(move || {
            ctl.cancelled.store(true, Ordering::SeqCst);
            if let Some(s) = ctl.stream.lock().expect("stream lock").as_ref() {
                let _ = s.shutdown(Shutdown::Both);
            }
        })))
    }
}

/// Kills the server and waits (up to 3 s) until its process is gone. Returns the ms taken.
fn kill_wait(mut s: Server) -> u64 {
    let t = Instant::now();
    if let Some(j) = &s.job {
        j.terminate();
    }
    let _ = s.child.kill();
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        match s.child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                log::error!("local model: the server did not end within 3 s");
                break;
            }
            Err(_) => break,
        }
    }
    drop(s.job.take());
    t.elapsed().as_millis() as u64
}

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind(http::loopback(0))?.local_addr()?.port())
}

/// 128 random bits as hex, from the standard library's randomly seeded hasher.
fn one_time_key() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        h.write_u32(std::process::id());
        h.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> LocalConfig {
        LocalConfig {
            server_exe: "llama-server.exe".into(),
            model: r"C:\m\Qwen3-8B-Q4_K_M.gguf".into(),
            persona_file: "persona.md".into(),
            work_dir: "w".into(),
            gpu_layers: "all".into(),
            context: 8192,
            max_tokens: 400,
            idle: Duration::from_secs(180),
            load_timeout: Duration::from_secs(90),
            first_word_timeout: Duration::from_secs(20),
            turn_timeout: Duration::from_secs(120),
            below_normal: true,
        }
    }

    #[test]
    fn the_server_listens_only_here_with_a_key_file() {
        let a: Vec<String> = cfg()
            .args(5555, std::path::Path::new("k.key"))
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        let j = a.join(" ");
        assert!(j.contains("--host 127.0.0.1 --port 5555"), "{j}");
        assert!(j.contains("--api-key-file k.key"), "{j}");
        assert!(
            !j.contains("--api-key "),
            "the key is never on the command line"
        );
        assert!(j.contains("-ngl all -c 8192 -np 1"), "{j}");
        assert!(j.contains("--reasoning-budget 0"), "{j}");
        assert!(j.contains("--prio -1"), "{j}");
        let normal = LocalConfig {
            below_normal: false,
            ..cfg()
        };
        let j: Vec<String> = normal
            .args(5555, std::path::Path::new("k.key"))
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(!j.join(" ").contains("--prio"));
        assert_eq!(cfg().model_name(), "Qwen3-8B-Q4_K_M");
    }

    #[test]
    fn keys_differ() {
        let (a, b) = (one_time_key(), one_time_key());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }

    #[test]
    fn not_allowed_until_the_core_says_so() {
        let m = LocalModel::new(cfg());
        assert!(!m.allowed());
        assert!(m.available().is_err());
        m.allow(true);
        assert!(m.allowed());
        // Allowed, but nothing on disk.
        assert!(
            m.available()
                .unwrap_err()
                .contains("llama-server not found")
        );
        assert!(!m.loaded());
    }
}
