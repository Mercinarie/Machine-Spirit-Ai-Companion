//! Just enough HTTP/1.1 to talk to `llama-server` on the PC's own loopback address: one
//! request per connection, a plain or chunked body read as it arrives. It is not an
//! internet client and is never pointed anywhere but 127.0.0.1.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// The loopback address and a port.
pub fn loopback(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, port))
}

/// A response whose body is still to be read.
pub struct Response {
    pub status: u16,
    pub body: Body,
}

/// Sends one request. `bearer` is the server's one-time key.
pub fn request(
    stream: TcpStream,
    method: &str,
    path: &str,
    bearer: &str,
    body: Option<&str>,
) -> io::Result<Response> {
    let mut w = stream.try_clone()?;
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nAccept: */*\r\n"
    );
    if !bearer.is_empty() {
        head.push_str(&format!("Authorization: Bearer {bearer}\r\n"));
    }
    if let Some(b) = body {
        head.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    head.push_str("\r\n");
    w.write_all(head.as_bytes())?;
    if let Some(b) = body {
        w.write_all(b.as_bytes())?;
    }
    w.flush()?;
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not an HTTP response"))?;
    let mut chunked = false;
    let mut length: Option<u64> = None;
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            break;
        }
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            } else if k == "content-length" {
                length = v.parse().ok();
            }
        }
    }
    Ok(Response {
        status,
        body: Body {
            r,
            chunked,
            left: if chunked {
                0
            } else {
                length.unwrap_or(u64::MAX)
            },
            done: false,
        },
    })
}

/// `GET /health` answered 200 within `timeout`.
pub fn healthy(port: u16, timeout: Duration) -> bool {
    let Ok(s) = TcpStream::connect_timeout(&loopback(port), timeout) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    matches!(request(s, "GET", "/health", "", None), Ok(r) if r.status == 200)
}

/// A response body, de-chunked.
pub struct Body {
    r: BufReader<TcpStream>,
    chunked: bool,
    /// Bytes left in this chunk (or in the whole body when not chunked).
    left: u64,
    done: bool,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.chunked && self.left == 0 {
            let mut line = String::new();
            if self.r.read_line(&mut line)? == 0 {
                self.done = true;
                return Ok(0);
            }
            let size = line.trim().split(';').next().unwrap_or("").trim();
            let n = u64::from_str_radix(size, 16)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad chunk size"))?;
            if n == 0 {
                self.done = true;
                return Ok(0);
            }
            self.left = n;
        }
        let want = buf.len().min(self.left.min(usize::MAX as u64) as usize);
        let got = self.r.read(&mut buf[..want])?;
        if got == 0 {
            self.done = true;
            return Ok(0);
        }
        self.left -= got as u64;
        if self.chunked && self.left == 0 {
            let mut crlf = String::new();
            self.r.read_line(&mut crlf)?;
        }
        Ok(got)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn serve_once(reply: &'static [u8]) -> u16 {
        let l = TcpListener::bind(loopback(0)).unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            // The whole request (head and body), so closing does not reset the connection.
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            while !got.ends_with(b"{}") {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                }
            }
            s.write_all(reply).unwrap();
        });
        port
    }

    fn get(port: u16) -> (u16, String) {
        let s = TcpStream::connect(loopback(port)).unwrap();
        let mut r = request(s, "POST", "/x", "k", Some("{}")).unwrap();
        let mut out = String::new();
        r.body.read_to_string(&mut out).unwrap();
        (r.status, out)
    }

    #[test]
    fn chunked_bodies_are_joined() {
        let port = serve_once(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n6\r\ndata: \r\nB;x=1\r\nhello world\r\n0\r\n\r\n",
        );
        assert_eq!(get(port), (200, "data: hello world".into()));
    }

    #[test]
    fn plain_bodies_stop_at_their_length() {
        let port = serve_once(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 5\r\n\r\nnope!extra");
        assert_eq!(get(port), (401, "nope!".into()));
    }
}
