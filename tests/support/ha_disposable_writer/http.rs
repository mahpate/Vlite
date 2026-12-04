//! A minimal std HTTP/1.1 client (one request per connection, `Connection:
//! close`, absolute deadlines, bounded responses, never a retry; a HEAD
//! answer ends at its headers) and the serialized data port of one writer,
//! which sends any of six methods with a JSON body or none and tracks the
//! writer's generated `x-request-id` counter (`<pid>-<counter>`,
//! `src/server.rs`) across all of them. A pending call shown by a barrier's
//! arrival to have reached the server lets calls be made beside it (S3's
//! request 7), each with its own expected ID.

use super::control::Arrival;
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

/// How a response's body ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// A chunked body, else `Content-Length` bytes, else everything to the
    /// end of the connection.
    Message,
    /// The answer to HEAD: it ends at its headers and has no body, whatever
    /// length they announce. Any byte after them is a protocol error.
    Head,
    /// Everything after the headers to the end of the connection, unframed:
    /// the caller checks it against the headers itself.
    Raw,
}

/// Sends `request` and reads the whole response before `deadline`.
pub fn exchange(
    address: SocketAddr,
    request: &[u8],
    deadline: Instant,
    max_response: usize,
) -> Result<RawResponse, ExchangeError> {
    exchange_framed(address, request, deadline, max_response, Framing::Message)
}

/// [`exchange`] for a response framed as `framing` says. A HEAD answer is
/// complete at the end of its headers: the read stops there, never waiting
/// for the body they announce.
pub fn exchange_framed(
    address: SocketAddr,
    request: &[u8],
    deadline: Instant,
    max_response: usize,
    framing: Framing,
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
                // The end of the headers may straddle two reads.
                let scan = response.len().saturating_sub(3);
                response.extend_from_slice(&chunk[..count]);
                if framing == Framing::Head && find(&response[scan..], b"\r\n\r\n").is_some() {
                    break;
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(failed(true, "receive", error)),
        }
    }
    parse_response(&response, framing).map_err(|error| ExchangeError { sent: true, error })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_response(bytes: &[u8], framing: Framing) -> HarnessResult<RawResponse> {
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
    match framing {
        Framing::Head => {
            if !payload.is_empty() {
                return Err(malformed(&format!(
                    "{} bytes after the headers of a HEAD response, which has no body",
                    payload.len()
                )));
            }
        }
        Framing::Raw => response.body = payload.to_vec(),
        Framing::Message => {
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
        }
    }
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

/// A data-port request method: exactly these six, so no other can be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Delete,
    Patch,
}

impl Method {
    /// Every method, once.
    pub const ALL: [Self; 6] = [
        Self::Get,
        Self::Head,
        Self::Post,
        Self::Put,
        Self::Delete,
        Self::Patch,
    ];

    /// The request line's method token.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
            Self::Patch => "PATCH",
        }
    }
}

/// One data-port request: a method, an origin-form path, and a JSON body or
/// none.
#[derive(Clone, Debug)]
pub struct RequestSpec {
    method: Method,
    path: String,
    /// The serialized JSON body, sent as `application/json`. Without one the
    /// request sends `Content-Length: 0` and no type.
    json: Option<Vec<u8>>,
}

impl RequestSpec {
    /// `method` on `path`, with no body.
    pub fn new(method: Method, path: &str) -> Self {
        Self {
            method,
            path: path.to_owned(),
            json: None,
        }
    }

    /// The same request with `body` as its JSON body.
    #[must_use]
    pub fn json(mut self, body: &Value) -> Self {
        self.json = Some(body.to_string().into_bytes());
        self
    }

    /// `GET path`.
    pub fn get(path: &str) -> Self {
        Self::new(Method::Get, path)
    }

    /// `HEAD path`: its observation ends at the response's headers, with an
    /// empty body.
    pub fn head(path: &str) -> Self {
        Self::new(Method::Head, path)
    }

    /// `DELETE path`, with no body.
    pub fn delete(path: &str) -> Self {
        Self::new(Method::Delete, path)
    }

    /// `POST path`, with no body.
    pub fn post_empty(path: &str) -> Self {
        Self::new(Method::Post, path)
    }

    /// `POST path` with `body` as JSON.
    pub fn post_json(path: &str, body: &Value) -> Self {
        Self::new(Method::Post, path).json(body)
    }

    /// `PUT path` with `body` as JSON.
    pub fn put_json(path: &str, body: &Value) -> Self {
        Self::new(Method::Put, path).json(body)
    }

    pub fn method(&self) -> Method {
        self.method
    }

    /// How the answer ends: a HEAD answer at its headers.
    fn framing(&self) -> Framing {
        match self.method {
            Method::Head => Framing::Head,
            _ => Framing::Message,
        }
    }

    /// The request's bytes for the data port at `address`. A path that is
    /// not origin-form, or holds whitespace or a control byte, is refused.
    pub fn encode(&self, address: SocketAddr) -> HarnessResult<Vec<u8>> {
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
        let body = self.json.as_deref().unwrap_or_default();
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Length: {}\r\n",
            self.method.as_str(),
            self.path,
            body.len()
        );
        if self.json.is_some() {
            head.push_str("Content-Type: application/json\r\n");
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(body);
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
        let counter = self.check(header, self.next())?;
        self.last = counter;
        Ok(counter)
    }

    /// Request 7: the answer of a pending call shown to have reached the
    /// server must carry exactly its own `predicted` counter, which calls
    /// beside it have already moved past.
    pub fn accept_predicted(&self, header: Option<&str>, predicted: u64) -> HarnessResult<u64> {
        self.check(header, predicted)
    }

    fn check(&self, header: Option<&str>, expected: u64) -> HarnessResult<u64> {
        let refuse = |why: String| HarnessError::new(Kind::DataPort, why);
        let expected_id = format!("{}-{expected}", self.pid);
        let header = header.ok_or_else(|| {
            refuse(format!(
                "the response carried no x-request-id; expected {expected_id}"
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
        if counter != expected {
            return Err(refuse(format!(
                "x-request-id {header} is not the expected counter {expected_id}: a request \
                 bypassed the serialized data port, a response was lost, or a call was made \
                 beside a pending one that had not reached the server"
            )));
        }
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
/// while another is pending, until that one is shown to have reached the
/// server (`PendingHttp::arrived`): calls beside it then take the IDs after
/// its own, and it must still answer with its own. Once an exchange's
/// outcome is uncertain or a counter mismatches, every later call is
/// refused: the counter is never silently resynchronized.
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
        let (bytes, _) = self.admit(request)?;
        let result = exchange_framed(
            self.address,
            &bytes,
            deadline,
            MAX_RESPONSE,
            request.framing(),
        );
        self.settle(result, None)
    }

    /// Starts a call on a worker thread; the port stays busy until `finish`,
    /// or until the call is shown to have reached the server
    /// (`PendingHttp::arrived`).
    pub fn begin_call(
        &self,
        request: &RequestSpec,
        deadline: Instant,
    ) -> HarnessResult<PendingHttp> {
        let (bytes, predicted) = self.admit(request)?;
        let framing = request.framing();
        let (sender, receiver) = mpsc::sync_channel(1);
        let address = self.address;
        let spawned = thread::Builder::new()
            .name("s7-pending-http".into())
            .spawn(move || {
                let _ = sender.send(exchange_framed(
                    address,
                    &bytes,
                    deadline,
                    MAX_RESPONSE,
                    framing,
                ));
            });
        match spawned {
            Ok(handle) => Ok(PendingHttp {
                port: self.clone(),
                receiver,
                handle: Some(handle),
                settled: false,
                predicted,
                proven: false,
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

    /// Admits one call: its request bytes, and the counter the writer will
    /// give it.
    fn admit(&self, request: &RequestSpec) -> HarnessResult<(Vec<u8>, u64)> {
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
                     finish first, or be shown to have reached the server",
                    self.address
                ),
            ));
        }
        state.busy = true;
        Ok((bytes, state.counter.next()))
    }

    /// Settles one exchange. A call that holds the port clears its busy
    /// flag and takes the next counter. A pending call shown to have reached
    /// the server (`proven`, its predicted counter) no longer holds the port,
    /// so it leaves the flag to whichever call does, and must carry exactly
    /// its predicted ID.
    fn settle(
        &self,
        result: Result<RawResponse, ExchangeError>,
        proven: Option<u64>,
    ) -> HarnessResult<HttpObservation> {
        let mut state = self.state();
        if proven.is_none() {
            state.busy = false;
        }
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
        let accepted = match proven {
            Some(predicted) => state
                .counter
                .accept_predicted(request_id.as_deref(), predicted),
            None => state.counter.accept(request_id.as_deref()),
        };
        match accepted {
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

    /// Refuses the port after a call whose outcome is unknown. A call shown
    /// to have reached the server (`proven`) no longer holds the port, so it
    /// leaves the busy flag to whichever call does.
    fn abandon(&self, why: &str, proven: bool) {
        let mut state = self.state();
        if !proven {
            state.busy = false;
        }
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
    /// The counter the writer gives this call: the port's next when it began.
    predicted: u64,
    /// Shown by a barrier's arrival to have reached the server.
    proven: bool,
}

impl PendingHttp {
    /// `<pid>-<counter>`: the ID the writer gives this call, for a
    /// request-scoped barrier on it. Arm the barrier before the call begins.
    pub fn request_id(&self) -> String {
        format!("{}-{}", self.port.pid, self.predicted)
    }

    /// Request 7: `arrival` shows that this call reached the server, because
    /// a request-scoped barrier on this call's own ID paused it. The port no
    /// longer waits for it: calls beside it take the IDs after this one's,
    /// and this call, once finished, must still carry its own. An arrival of
    /// another request or child, or at the attempt's own site, is refused,
    /// and the port stays busy.
    pub fn arrived(&mut self, arrival: &Arrival) -> HarnessResult<()> {
        match arrival.request() {
            Some(request) if request == self.request_id() => self.reserve(arrival),
            Some(request) => Err(self.refuse(format!(
                "the arrival names request {request}, not this call's {}",
                self.request_id()
            ))),
            None => Err(self.refuse(
                "the arrival is at the attempt's own site, which names no request; a row that \
                 knows no other request can reach that site says so with \
                 arrived_at_exclusive_site"
                    .into(),
            )),
        }
    }

    /// Request 7: as [`Self::arrived`], for an arrival at the attempt's own
    /// site that, by the row's design, only this call can reach (A01's
    /// `after-first-head-before-ready`, reached only through its pending
    /// `POST /v1/admin/cloud-backup/run`). The harness cannot check that
    /// claim. A wrong one shows up when a call beside this one answers with
    /// this call's ID, which refuses the port. A request-scoped arrival is
    /// refused: [`Self::arrived`] checks it.
    pub fn arrived_at_exclusive_site(&mut self, arrival: &Arrival) -> HarnessResult<()> {
        if let Some(request) = arrival.request() {
            return Err(self.refuse(format!(
                "the arrival names request {request}; arrived checks a request-scoped arrival"
            )));
        }
        self.reserve(arrival)
    }

    fn reserve(&mut self, arrival: &Arrival) -> HarnessResult<()> {
        if arrival.pid() != self.port.pid {
            return Err(self.refuse(format!(
                "the arrival is pid {}'s, not this writer's",
                arrival.pid()
            )));
        }
        if self.proven {
            return Err(self.refuse("its arrival was already shown".into()));
        }
        let mut state = self.port.state();
        if let Some(why) = &state.poisoned {
            return Err(self.port.refused(why));
        }
        state.busy = false;
        state.counter.last = self.predicted;
        drop(state);
        self.proven = true;
        Ok(())
    }

    fn refuse(&self, why: String) -> HarnessError {
        HarnessError::new(
            Kind::DataPort,
            format!("pending call {}: {why}", self.request_id()),
        )
        .with_pid(self.port.pid)
    }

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
                self.port
                    .settle(result, self.proven.then_some(self.predicted))
            }
            Err(_) => {
                self.port.abandon(
                    "a pending call that missed its deadline (outcome unknown)",
                    self.proven,
                );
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
            self.port.abandon(
                "a pending call dropped without finish (outcome unknown)",
                self.proven,
            );
        }
    }
}
