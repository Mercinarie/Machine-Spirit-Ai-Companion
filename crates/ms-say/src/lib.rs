//! The "say" command (plan section 2.5): the named-pipe server the core hosts and the
//! client `machine-spirit-say` uses.
//!
//! One request line in, one answer line out, then the connection closes. The pipe is
//! local only (`PIPE_REJECT_REMOTE_CLIENTS`), and the server refuses to start if another
//! process already owns the name (`FILE_FLAG_FIRST_PIPE_INSTANCE`), so nothing can sit
//! in front of the core.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use ms_protocol::{SAY_PIPE_NAME, SayAnswer, SayRequest, SayState, say_exit};
use thiserror::Error;

/// Longest request line read, in bytes. A 300-character text fits many times over.
pub const MAX_REQUEST_BYTES: u64 = 8 * 1024;

/// How long the client waits for a free pipe instance, and then for the answer.
pub const CLIENT_CONNECT_WAIT: Duration = Duration::from_secs(2);
pub const CLIENT_ANSWER_WAIT: Duration = Duration::from_secs(5);

/// What the core does with a say line. Called on a connection's own thread, only for
/// requests that passed [`SayRequest::validate`]; should decide, queue and answer quickly.
pub trait SayHandler: Send + Sync + 'static {
    fn handle(&self, request: SayRequest) -> SayAnswer;
}

impl<F> SayHandler for F
where
    F: Fn(SayRequest) -> SayAnswer + Send + Sync + 'static,
{
    fn handle(&self, request: SayRequest) -> SayAnswer {
        self(request)
    }
}

/// Reads one request line from a connection and writes the one-line answer. Bad lines get
/// `{"ok":false,"error":…}` without reaching the handler.
pub fn serve_connection<S: Read + Write>(stream: S, handler: &dyn SayHandler) -> io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    (&mut reader).take(MAX_REQUEST_BYTES).read_line(&mut line)?;
    let answer = answer_line(&line, handler);
    let mut out = serde_json::to_string(&answer).expect("SayAnswer serialises");
    out.push('\n');
    let stream = reader.get_mut();
    stream.write_all(out.as_bytes())?;
    stream.flush()
}

/// The answer to one raw request line.
pub fn answer_line(line: &str, handler: &dyn SayHandler) -> SayAnswer {
    if !line.ends_with('\n') && line.len() as u64 >= MAX_REQUEST_BYTES {
        return SayAnswer::rejected("request is too long");
    }
    let request: SayRequest = match serde_json::from_str(line.trim()) {
        Ok(r) => r,
        Err(e) => return SayAnswer::rejected(format!("bad request: {e}")),
    };
    if let Err(e) = request.validate() {
        return SayAnswer::rejected(e);
    }
    handler.handle(request)
}

/// The running pipe server. Local clients only; remote clients are rejected.
pub struct PipeServer {
    name: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PipeServer {
    /// Serves [`SAY_PIPE_NAME`] on a background thread.
    pub fn start(handler: Arc<dyn SayHandler>) -> io::Result<Self> {
        Self::start_named(SAY_PIPE_NAME, handler)
    }

    /// Serves another pipe name (tests use a unique one). Fails if the name is already
    /// served, by this or any other process.
    pub fn start_named(pipe_name: &str, handler: Arc<dyn SayHandler>) -> io::Result<Self> {
        let first = pipe::create(pipe_name, true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let name = pipe_name.to_owned();
        let thread = {
            let stop = stop.clone();
            let name = name.clone();
            std::thread::Builder::new()
                .name("ms-say-pipe".into())
                .spawn(move || pipe::accept_loop(&name, first, &stop, handler))?
        };
        Ok(Self { name, stop, thread: Some(thread) })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Stops serving and joins the thread. Connections already accepted finish on their
    /// own threads.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(t) = self.thread.take() {
            self.stop.store(true, Ordering::SeqCst);
            // Wake the thread blocked waiting for a client.
            let _ = std::fs::OpenOptions::new().read(true).write(true).open(&self.name);
            let _ = t.join();
        }
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Debug, Error)]
pub enum ClientError {
    #[error("the companion is not running")]
    NotRunning,
    #[error("the companion did not answer in time")]
    NoAnswer,
    #[error("pipe error: {0}")]
    Io(#[from] io::Error),
    #[error("the companion's answer could not be read: {0}")]
    BadAnswer(String),
}

impl ClientError {
    /// The `machine-spirit-say` exit code for this error.
    pub fn exit_code(&self) -> i32 {
        match self {
            ClientError::NotRunning => say_exit::NOT_RUNNING,
            _ => say_exit::REJECTED,
        }
    }
}

/// Writes one request line to [`SAY_PIPE_NAME`] and reads the one-line answer.
pub fn send(request: &SayRequest) -> Result<SayAnswer, ClientError> {
    send_to(SAY_PIPE_NAME, request)
}

pub fn send_to(pipe_name: &str, request: &SayRequest) -> Result<SayAnswer, ClientError> {
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_PIPE_BUSY: i32 = 231;
    let deadline = Instant::now() + CLIENT_CONNECT_WAIT;
    let file = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(pipe_name) {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND) || e.kind() == io::ErrorKind::NotFound => {
                return Err(ClientError::NotRunning);
            }
            Err(e) => return Err(ClientError::Io(e)),
        }
    };
    let mut line = serde_json::to_string(request).expect("SayRequest serialises");
    line.push('\n');
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let r = (|| -> io::Result<String> {
            let mut f = file;
            f.write_all(line.as_bytes())?;
            let mut answer = String::new();
            BufReader::new(f).take(MAX_REQUEST_BYTES).read_line(&mut answer)?;
            Ok(answer)
        })();
        let _ = tx.send(r);
    });
    let answer = match rx.recv_timeout(CLIENT_ANSWER_WAIT) {
        Ok(r) => r?,
        Err(_) => return Err(ClientError::NoAnswer),
    };
    if answer.trim().is_empty() {
        return Err(ClientError::BadAnswer("empty answer".into()));
    }
    serde_json::from_str(answer.trim()).map_err(|e| ClientError::BadAnswer(e.to_string()))
}

#[cfg(windows)]
mod pipe {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows_sys::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    use super::{SayHandler, serve_connection};

    /// One new instance of the pipe, not yet connected.
    pub fn create(name: &str, first: bool) -> io::Result<OwnedHandle> {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let open_mode = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call; a null
        // security-attributes pointer means the default security for the current user.
        let h = unsafe {
            CreateNamedPipeW(wide.as_ptr(), open_mode, pipe_mode, PIPE_UNLIMITED_INSTANCES, 4096, 4096, 0, std::ptr::null())
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `h` is a valid handle we own from here on.
        Ok(unsafe { OwnedHandle::from_raw_handle(h as RawHandle) })
    }

    pub fn accept_loop(name: &str, first: OwnedHandle, stop: &AtomicBool, handler: Arc<dyn SayHandler>) {
        let mut next = Some(first);
        loop {
            let h = match next.take() {
                Some(h) => h,
                None => match create(name, false) {
                    Ok(h) => h,
                    Err(_) => {
                        // Out of resources for a moment; try again shortly.
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(200));
                        continue;
                    }
                },
            };
            // SAFETY: `h` is a valid pipe handle; no OVERLAPPED, so the call blocks.
            let ok = unsafe { ConnectNamedPipe(h.as_raw_handle() as _, std::ptr::null_mut()) } != 0
                || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
            if stop.load(Ordering::SeqCst) {
                return;
            }
            if !ok {
                continue;
            }
            let handler = handler.clone();
            let _ = std::thread::Builder::new().name("ms-say-conn".into()).spawn(move || {
                let file = File::from(h);
                let _ = serve_connection(&file, &*handler);
                // SAFETY: the handle is valid until `file` drops below. Flushing waits
                // until the client has read the answer, so closing does not cut it off.
                unsafe {
                    FlushFileBuffers(file.as_raw_handle() as _);
                    DisconnectNamedPipe(file.as_raw_handle() as _);
                }
            });
        }
    }
}

#[cfg(not(windows))]
mod pipe {
    use std::io;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::SayHandler;

    pub struct OwnedHandle;

    pub fn create(_name: &str, _first: bool) -> io::Result<OwnedHandle> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "named pipes are Windows only"))
    }

    pub fn accept_loop(_: &str, _: OwnedHandle, _: &AtomicBool, _: Arc<dyn SayHandler>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use ms_protocol::Mood;

    fn shown(_r: SayRequest) -> SayAnswer {
        SayAnswer::accepted(SayState::Shown)
    }

    #[test]
    fn bad_lines_never_reach_the_handler() {
        let h = |_r: SayRequest| -> SayAnswer { panic!("handler must not be called") };
        assert!(!answer_line("not json\n", &h).ok);
        assert!(!answer_line(r#"{"v":2,"text":"Hi."}"#, &h).ok);
        let a = answer_line(r#"{"v":1,"text":"   "}"#, &h);
        assert_eq!(a, SayAnswer::rejected("text is empty"));
        let a = answer_line(r#"{"v":1,"mood":"sad","text":"Hi."}"#, &h);
        assert!(!a.ok);
        let long = format!(r#"{{"v":1,"text":"{}"}}"#, "x".repeat(301));
        assert!(!answer_line(&long, &h).ok);
    }

    #[test]
    fn good_lines_reach_the_handler() {
        let h = |r: SayRequest| {
            assert_eq!(r.mood, Mood::Done);
            assert_eq!(r.item, Some(12));
            SayAnswer::accepted(SayState::QueuedGaming)
        };
        let a = answer_line(r#"{"v":1,"mood":"done","text":"Done.","item":12}"#, &h);
        assert_eq!(a, SayAnswer::accepted(SayState::QueuedGaming));
        assert!(answer_line(r#"{"v":1,"text":"Hi."}"#, &shown).ok);
    }

    #[test]
    fn serve_connection_writes_one_answer_line() {
        let mut io = std::io::Cursor::new(Vec::new());
        io.get_mut().extend_from_slice(b"{\"v\":1,\"text\":\"Hi.\"}\n");
        struct Duplex(std::io::Cursor<Vec<u8>>, Vec<u8>);
        impl Read for Duplex {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                self.0.read(b)
            }
        }
        impl Write for Duplex {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                self.1.write(b)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut d = Duplex(io, Vec::new());
        serve_connection(&mut d, &shown).unwrap();
        assert_eq!(String::from_utf8(d.1).unwrap(), "{\"ok\":true,\"state\":\"shown\"}\n");
    }
}
