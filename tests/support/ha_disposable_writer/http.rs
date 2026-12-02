//! A minimal std HTTP/1.1 client (one request per connection, `Connection:
//! close`, absolute deadlines, bounded responses, never a retry) and the
//! serialized data port of one writer, which tracks the writer's generated
//! `x-request-id` counter (`<pid>-<counter>`, `src/server.rs`).

use super::{HarnessError, HarnessResult, Kind};
use serde_json::Value;
use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const MAX_HEADERS: usize = 128;

#[derive(Debug)]
pub struct RawResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RawResponse {
    pub fn header_values(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
            .collect()
    }
}

/// A failed exchange. `sent` is false only when no connection opened, so the
/// peer cannot have seen any of the request.
#[derive(Debug)]
pub struct ExchangeError {
    pub sent: bool,
    pub error: HarnessError,
}

fn remaining(deadline: Instant, sent: bool, what: &str) -> Result<Duration, ExchangeError> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(ExchangeError {
            sent,
            error: HarnessError::new(Kind::DataPort, format!("{what}: deadline expired")),
        });
    }
    Ok(left)
}

/// Sends `request` and reads the whole response before `deadline`.
pub fn exchange(
    address: SocketAddr,
    request: &[u8],
    deadline: Instant,
    max_response: usize,
) -> Result<RawResponse, ExchangeError> {
    let failed = |sent: bool, what: &str, error: std::io::Error| ExchangeError {
        sent,
        error: HarnessError::io(Kind::DataPort, &format!("{what} {address}"), &error),
    };
    let mut stream = TcpStream::connect_timeout(&address, remaining(deadline, false, "connect")?)
        .map_err(|error| failed(false, "connect", error))?;
    // From here the peer may have seen the request.
    stream
        .set_write_timeout(Some(remaining(deadline, true, "send")?))
        .and_then(|()| stream.write_all(request))
        .map_err(|error| failed(true, "send", error))?;
    let mut response = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        stream
            .set_read_timeout(Some(remaining(deadline, true, "receive")?))
            .map_err(|error| failed(true, "receive", error))?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => {
                if response.len() + count > max_response {
                    return Err(ExchangeError {
                        sent: true,
                        error: HarnessError::new(
                            Kind::DataPort,
                            format!("the response from {address} exceeds {max_response} bytes"),
                        ),
                    });
                }
                response.extend_from_slice(&chunk[..count]);
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(failed(true, "receive", error)),
        }
    }
    parse_response(&response).map_err(|error| ExchangeError { sent: true, error })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_response(bytes: &[u8]) -> HarnessResult<RawResponse> {
    let malformed =
        |what: &str| HarnessError::new(Kind::DataPort, format!("malformed HTTP response: {what}"));
    if bytes.is_empty() {
        return Err(HarnessError::new(
            Kind::DataPort,
            "the connection closed without an HTTP response",
        ));
    }
    let split = find(bytes, b"\r\n\r\n").ok_or_else(|| malformed("no end of headers"))?;
    let head = std::str::from_utf8(&bytes[..split]).map_err(|_| malformed("a non-UTF-8 head"))?;
    let mut lines = head.split("\r\n");
    let mut status_line = lines.next().unwrap_or_default().splitn(3, ' ');
    let version = status_line.next().unwrap_or_default();
    let code = status_line.next().unwrap_or_default();
    if !version.starts_with("HTTP/1.")
        || code.len() != 3
        || !code.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(malformed("the status line"));
    }
    let status = code.parse().map_err(|_| malformed("the status code"))?;
    let mut headers = Vec::new();
    for line in lines {
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| malformed("a header line"))?;
        if headers.len() == MAX_HEADERS {
            return Err(malformed("too many headers"));
        }
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    let mut response = RawResponse {
        status,
        headers,
        body: Vec::new(),
    };
    let payload = &bytes[split + 4..];
    let chunked = response
        .header_values("transfer-encoding")
        .iter()
        .any(|value| value.eq_ignore_ascii_case("chunked"));
    response.body = if chunked {
        dechunk(payload)?
    } else if let Some(length) = response.header_values("content-length").first() {
        let length: usize = length.parse().map_err(|_| malformed("content-length"))?;
        if payload.len() < length {
            return Err(malformed("a body shorter than its content-length"));
        }
        payload[..length].to_vec()
    } else {
        payload.to_vec()
    };
    Ok(response)
}

fn dechunk(mut body: &[u8]) -> HarnessResult<Vec<u8>> {
    let malformed = || HarnessError::new(Kind::DataPort, "malformed HTTP response: a chunked body");
    let mut out = Vec::new();
    loop {
        let end = find(body, b"\r\n").ok_or_else(malformed)?;
        let size = std::str::from_utf8(&body[..end]).map_err(|_| malformed())?;
        let size = size.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size, 16).map_err(|_| malformed())?;
        body = &body[end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if body.len() < size + 2 {
            return Err(malformed());
        }
        out.extend_from_slice(&body[..size]);
        body = &body[size + 2..];
    }
}

/// One data-port request.
#[derive(Clone, Debug)]
pub struct RequestSpec {
    method: &'static str,
    path: String,
    content_type: Option<&'static str>,
    body: Vec<u8>,
}

impl RequestSpec {
    pub fn get(path: &str) -> Self {
        Self {
            method: "GET",
            path: path.to_owned(),
            content_type: None,
            body: Vec::new(),
        }
    }

    pub fn put_json(path: &str, body: &Value) -> Self {
        Self {
            method: "PUT",
            path: path.to_owned(),
            content_type: Some("application/json"),
            body: body.to_string().into_bytes(),
        }
    }

    fn encode(&self, address: SocketAddr) -> HarnessResult<Vec<u8>> {
        if !self.path.starts_with('/')
            || self
                .path
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return Err(HarnessError::new(
                Kind::DataPort,
                format!("invalid request path {:?}", self.path),
            ));
        }
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Length: {}\r\n",
            self.method,
            self.path,
            self.body.len()
        );
        if let Some(content_type) = self.content_type {
            head.push_str("Content-Type: ");
            head.push_str(content_type);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(&self.body);
        Ok(bytes)
    }
}

/// A data-port response whose `x-request-id` was the expected next counter.
pub struct HttpObservation {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub request_id: String,
    pub counter: u64,
}

impl HttpObservation {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> HarnessResult<Value> {
        serde_json::from_slice(&self.body).map_err(|error| {
            HarnessError::new(
                Kind::DataPort,
                format!(
                    "response {} ({}) is not JSON: {error}",
                    self.request_id, self.status
                ),
            )
        })
    }
}

impl fmt::Debug for HttpObservation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let body = String::from_utf8_lossy(&self.body);
        let body: String = body.chars().take(512).collect();
        f.debug_struct("HttpObservation")
            .field("status", &self.status)
            .field("request_id", &self.request_id)
            .field("headers", &self.headers)
            .field("body", &body)
            .finish_non_exhaustive()
    }
}

/// Validates a writer's `x-request-id` values: `<pid>-<counter>`, with the
/// counter exactly one past the previous response's.
#[derive(Clone, Debug)]
pub struct RequestCounter {
    pid: u32,
    last: u64,
}

impl RequestCounter {
    pub fn new(pid: u32) -> Self {
        Self { pid, last: 0 }
    }

    pub fn next(&self) -> u64 {
        self.last + 1
    }

    /// The ID the writer will give the next request, for request-scoped selectors.
    pub fn next_id(&self) -> String {
        format!("{}-{}", self.pid, self.next())
    }

    pub fn accept(&mut self, header: Option<&str>) -> HarnessResult<u64> {
        let refuse = |why: String| HarnessError::new(Kind::DataPort, why);
        let header = header.ok_or_else(|| {
            refuse(format!(
                "the response carried no x-request-id; expected {}",
                self.next_id()
            ))
        })?;
        let parsed = header
            .split_once('-')
            .and_then(|(pid, counter)| Some((decimal(pid)?, decimal(counter)?)));
        let Some((pid, counter)) = parsed else {
            return Err(refuse(format!(
                "x-request-id {header:?} is not <pid>-<counter>"
            )));
        };
        if pid != u64::from(self.pid) {
            return Err(refuse(format!(
                "x-request-id {header} names another process; the writer is pid {}",
                self.pid
            )));
        }
        if counter != self.next() {
            return Err(refuse(format!(
                "x-request-id {header} is not the next counter {}: a request bypassed the \
                 serialized data port, or a response was lost",
                self.next_id()
            )));
        }
        self.last = counter;
        Ok(counter)
    }
}

/// A canonical unsigned decimal: digits only, no sign, no leading zero.
fn decimal(text: &str) -> Option<u64> {
    let canonical = !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    if canonical { text.parse().ok() } else { None }
}

struct PortState {
    counter: RequestCounter,
    busy: bool,
    poisoned: Option<String>,
}

/// The serialized data port of one writer. A call is refused, never queued,
/// while another is pending. Once an exchange's outcome is uncertain or a
/// counter mismatches, every later call is refused: the counter is never
/// silently resynchronized.
#[derive(Clone)]
pub struct DataPort {
    address: SocketAddr,
    pid: u32,
    state: Arc<Mutex<PortState>>,
}

impl fmt::Debug for DataPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataPort")
            .field("address", &self.address)
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

impl DataPort {
    pub fn new(address: SocketAddr, pid: u32) -> HarnessResult<Self> {
        if !address.ip().is_loopback() || address.port() == 0 {
            return Err(HarnessError::new(
                Kind::DataPort,
                format!("the data port {address} is not a loopback listener"),
            ));
        }
        Ok(Self {
            address,
            pid,
            state: Arc::new(Mutex::new(PortState {
                counter: RequestCounter::new(pid),
                busy: false,
                poisoned: None,
            })),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    fn state(&self) -> MutexGuard<'_, PortState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn refused(&self, why: &str) -> HarnessError {
        HarnessError::new(
            Kind::DataPort,
            format!(
                "the data port {} refuses calls after {why}; its request counter is never \
                 resynchronized",
                self.address
            ),
        )
        .with_pid(self.pid)
    }

    /// `<pid>-<counter>` of the next serialized call.
    pub fn next_request_id(&self) -> HarnessResult<String> {
        let state = self.state();
        if let Some(why) = &state.poisoned {
            return Err(self.refused(why));
        }
        Ok(state.counter.next_id())
    }

    pub fn call(&self, request: &RequestSpec, deadline: Instant) -> HarnessResult<HttpObservation> {
        let bytes = self.admit(request)?;
        let result = exchange(self.address, &bytes, deadline, MAX_RESPONSE);
        self.settle(result)
    }

    /// Starts a call on a worker thread; the port stays busy until `finish`.
    pub fn begin_call(
        &self,
        request: &RequestSpec,
        deadline: Instant,
    ) -> HarnessResult<PendingHttp> {
        let bytes = self.admit(request)?;
        let (sender, receiver) = mpsc::sync_channel(1);
        let address = self.address;
        let spawned = thread::Builder::new()
            .name("s7-pending-http".into())
            .spawn(move || {
                let _ = sender.send(exchange(address, &bytes, deadline, MAX_RESPONSE));
            });
        match spawned {
            Ok(handle) => Ok(PendingHttp {
                port: self.clone(),
                receiver,
                handle: Some(handle),
                settled: false,
            }),
            Err(error) => {
                self.state().busy = false;
                Err(HarnessError::io(
                    Kind::DataPort,
                    "start a pending call",
                    &error,
                ))
            }
        }
    }

    fn admit(&self, request: &RequestSpec) -> HarnessResult<Vec<u8>> {
        let bytes = request.encode(self.address)?;
        let mut state = self.state();
        if let Some(why) = &state.poisoned {
            return Err(self.refused(why));
        }
        if state.busy {
            return Err(HarnessError::new(
                Kind::DataPort,
                format!(
                    "the data port {} is busy: calls are serialized, so a pending call must \
                     finish first",
                    self.address
                ),
            ));
        }
        state.busy = true;
        Ok(bytes)
    }

    fn settle(&self, result: Result<RawResponse, ExchangeError>) -> HarnessResult<HttpObservation> {
        let mut state = self.state();
        state.busy = false;
        let response = match result {
            Ok(response) => response,
            Err(failure) => {
                if failure.sent {
                    state.poisoned = Some(format!(
                        "an exchange with an unknown outcome ({})",
                        failure.error.message()
                    ));
                }
                return Err(failure.error);
            }
        };
        let request_id = match response.header_values("x-request-id").as_slice() {
            [] => None,
            [one] => Some((*one).to_owned()),
            _ => {
                state.poisoned = Some("a response with several x-request-id headers".into());
                return Err(HarnessError::new(
                    Kind::DataPort,
                    "a response carried several x-request-id headers",
                ));
            }
        };
        match state.counter.accept(request_id.as_deref()) {
            Ok(counter) => Ok(HttpObservation {
                status: response.status,
                headers: response.headers,
                body: response.body,
                request_id: request_id.unwrap_or_default(),
                counter,
            }),
            Err(error) => {
                state.poisoned = Some(error.message().to_owned());
                Err(error)
            }
        }
    }

    fn abandon(&self, why: &str) {
        let mut state = self.state();
        state.busy = false;
        state.poisoned.get_or_insert_with(|| why.to_owned());
    }
}

/// A call in flight on its own thread. Dropping it unfinished, or a missed
/// deadline, leaves its outcome unknown and so refuses the port.
pub struct PendingHttp {
    port: DataPort,
    receiver: Receiver<Result<RawResponse, ExchangeError>>,
    handle: Option<JoinHandle<()>>,
    settled: bool,
}

impl PendingHttp {
    pub fn finish(mut self, deadline: Instant) -> HarnessResult<HttpObservation> {
        self.settled = true;
        match self
            .receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(result) => {
                if let Some(handle) = self.handle.take() {
                    let _ = handle.join();
                }
                self.port.settle(result)
            }
            Err(_) => {
                self.port
                    .abandon("a pending call that missed its deadline (outcome unknown)");
                Err(HarnessError::new(
                    Kind::DataPort,
                    format!(
                        "a pending call to {} did not finish before its deadline",
                        self.port.address
                    ),
                ))
            }
        }
    }
}

impl Drop for PendingHttp {
    fn drop(&mut self) {
        if !self.settled {
            self.port
                .abandon("a pending call dropped without finish (outcome unknown)");
        }
    }
}
