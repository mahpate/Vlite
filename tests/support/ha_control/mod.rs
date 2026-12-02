//! Std-only client for the private DD-009 test transport.
//! Each command has its own connection so a pending wait never blocks release.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const MAX_REPLY: usize = 128 * 1024;
const MAX_REQUEST: usize = 16 * 1024;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Timeout,
    InvalidInput(&'static str),
    Protocol(String),
    Remote { code: String, message_json: String },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "control I/O: {error}"),
            Self::Timeout => f.write_str("control deadline expired"),
            Self::InvalidInput(message) => write!(f, "control input: {message}"),
            Self::Protocol(message) => write!(f, "control protocol: {message}"),
            Self::Remote { code, message_json } => write!(f, "{code}: {message_json}"),
        }
    }
}

impl std::error::Error for Error {}

fn io(error: std::io::Error) -> Error {
    match error.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => Error::Timeout,
        _ => Error::Io(error),
    }
}

fn quote(value: &str) -> String {
    let mut result = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c if c < '\u{20}' => result.push_str(&format!("\\u{:04x}", c as u32)),
            c => result.push(c),
        }
    }
    result.push('"');
    result
}

/// Obtain this identity from wait_attempt's JSON, never invent its nonce.
#[derive(Clone, Debug)]
pub struct Site {
    pub tenant: String,
    pub attempt: String,
    pub epoch: u64,
    pub request: Option<String>,
}

impl Site {
    fn json(&self) -> String {
        format!(
            "{{\"tenant\":{},\"attempt\":{},\"epoch\":{},\"request\":{}}}",
            quote(&self.tenant),
            quote(&self.attempt),
            self.epoch,
            self.request
                .as_deref()
                .map(quote)
                .unwrap_or_else(|| "null".into())
        )
    }
}

pub struct Client {
    address: SocketAddr,
    run: String,
    token: String,
    timeout: Duration,
    next_id: AtomicU64,
}

impl Client {
    /// `port` comes from CONTROL_READY, not LISTENING. timeout includes frame
    /// send/receive, and should exceed the server-side wait by a small margin.
    pub fn new(port: u16, run: String, token: String, timeout: Duration) -> Result<Self, Error> {
        if port == 0 || timeout.is_zero() || timeout > Duration::from_secs(60) {
            return Err(Error::InvalidInput("port or timeout out of bounds"));
        }
        if !(1..=64).contains(&run.len())
            || !run.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || token.len() != 64
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(Error::InvalidInput("invalid run or token"));
        }
        Ok(Self {
            address: (Ipv4Addr::LOCALHOST, port).into(),
            run,
            token,
            timeout,
            next_id: AtomicU64::new(1),
        })
    }

    /// Reply payload is JSON; the harness may parse it with its own JSON
    /// dependency. This transport helper itself has no non-std dependencies.
    pub fn command(&self, fields: &str) -> Result<String, Error> {
        let frame = format!(
            "{{\"run\":{},\"token\":{},\"id\":{},{fields}}}\n",
            quote(&self.run),
            quote(&self.token),
            self.next_id.fetch_add(1, Ordering::Relaxed)
        );
        if frame.len() > MAX_REQUEST || fields.contains('\n') || fields.contains('\r') {
            return Err(Error::InvalidInput("request too large or contains newline"));
        }
        let deadline = Instant::now() + self.timeout;
        let left = || {
            let duration = deadline.saturating_duration_since(Instant::now());
            if duration.is_zero() {
                Err(Error::Timeout)
            } else {
                Ok(duration)
            }
        };
        let mut stream = TcpStream::connect_timeout(&self.address, left()?).map_err(io)?;
        stream.set_write_timeout(Some(left()?)).map_err(io)?;
        stream.write_all(frame.as_bytes()).map_err(io)?;
        let mut reader = BufReader::new(stream);
        let mut response = Vec::new();
        loop {
            reader
                .get_ref()
                .set_read_timeout(Some(left()?))
                .map_err(io)?;
            let bytes = reader.fill_buf().map_err(io)?;
            if bytes.is_empty() {
                return Err(Error::Protocol("EOF before reply terminator".into()));
            }
            let end = bytes.iter().position(|b| *b == b'\n').map(|i| i + 1);
            let count = end.unwrap_or(bytes.len());
            if response.len() + count > MAX_REPLY {
                return Err(Error::Protocol("reply too large".into()));
            }
            response.extend_from_slice(&bytes[..count]);
            reader.consume(count);
            if end.is_some() {
                break;
            }
        }
        let text = String::from_utf8(response).map_err(|e| Error::Protocol(e.to_string()))?;
        let text = text.trim_end_matches('\n');
        if let Some(json) = text.strip_prefix("OK ") {
            return Ok(json.to_string());
        }
        if let Some(error) = text.strip_prefix("ERR ") {
            let (code, message_json) = error
                .split_once(' ')
                .ok_or_else(|| Error::Protocol(text.into()))?;
            return Err(Error::Remote {
                code: code.into(),
                message_json: message_json.into(),
            });
        }
        Err(Error::Protocol(text.into()))
    }

    pub fn go(&self) -> Result<(), Error> {
        self.command("\"op\":\"go\"").map(|_| ())
    }

    pub fn wait_attempt(&self, timeout_ms: u64) -> Result<String, Error> {
        self.command(&format!(
            "\"op\":\"wait-attempt\",\"timeout_ms\":{timeout_ms}"
        ))
    }

    pub fn continue_attempt(&self, site: &Site) -> Result<(), Error> {
        self.command(&format!("\"op\":\"continue\",\"site\":{}", site.json()))
            .map(|_| ())
    }

    pub fn arm(&self, site: &Site, barrier: &str, occurrence: u32) -> Result<(), Error> {
        self.command(&format!(
            "\"op\":\"arm\",\"site\":{},\"barrier\":{},\"occurrence\":{occurrence}",
            site.json(),
            quote(barrier)
        ))
        .map(|_| ())
    }

    fn barrier_command(
        &self,
        op: &str,
        site: &Site,
        barrier: &str,
        timeout: Option<u64>,
    ) -> Result<(), Error> {
        let timeout = timeout
            .map(|ms| format!(",\"timeout_ms\":{ms}"))
            .unwrap_or_default();
        self.command(&format!(
            "\"op\":{},\"site\":{},\"barrier\":{}{timeout}",
            quote(op),
            site.json(),
            quote(barrier)
        ))
        .map(|_| ())
    }

    pub fn wait_arrival(&self, site: &Site, barrier: &str, timeout_ms: u64) -> Result<(), Error> {
        self.barrier_command("wait-arrival", site, barrier, Some(timeout_ms))
    }

    pub fn release(&self, site: &Site, barrier: &str, timeout_ms: u64) -> Result<(), Error> {
        self.barrier_command("release", site, barrier, Some(timeout_ms))
    }

    pub fn disarm(&self, site: &Site, barrier: &str) -> Result<(), Error> {
        self.barrier_command("disarm", site, barrier, None)
    }

    pub fn archive_trigger(&self, site: &Site) -> Result<(), Error> {
        self.command(&format!(
            "\"op\":\"archive-trigger\",\"site\":{}",
            site.json()
        ))
        .map(|_| ())
    }

    pub fn prepare_transfer(
        &self,
        site: &Site,
        expected_epoch: u64,
        revision: &str,
        etag: &str,
    ) -> Result<String, Error> {
        self.command(&format!(
            "\"op\":\"prepare-transfer\",\"site\":{},\"expected_epoch\":{expected_epoch},\"expected_revision\":{},\"expected_etag\":{}",
            site.json(), quote(revision), quote(etag)))
    }

    pub fn park(&self, task: &str) -> Result<(), Error> {
        self.task("park", task)
    }
    pub fn unpark(&self, task: &str) -> Result<(), Error> {
        self.task("unpark", task)
    }

    fn task(&self, op: &str, task: &str) -> Result<(), Error> {
        if !matches!(task, "monitor" | "shutdown") {
            return Err(Error::InvalidInput("unknown task"));
        }
        self.command(&format!("\"op\":{},\"task\":{}", quote(op), quote(task)))
            .map(|_| ())
    }
}
