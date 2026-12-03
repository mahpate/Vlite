//! Bounded frame readers, a bounded ring of recent frames, and strict parsers
//! for the child's protocol lines: `LISTENING` (the data port),
//! `CONTROL_READY` (S2d's control port), and on stderr the
//! `vlite.ha-control/1` journal and the decision-22(c) startup refusal line.

use super::ha_control::Site;
use super::{HarnessError, HarnessResult, Kind};
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::net::SocketAddr;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// The longest line a drain keeps; the rest of a longer line is discarded.
pub const MAX_FRAME: usize = 16 * 1024;
pub const JOURNAL_SCHEMA: &str = "vlite.ha-control/1";
const JOURNAL_MARKER: &str = "\"schema\":\"vlite.ha-control/";
const JOURNAL_KEYS: [&str; 8] = [
    "command", "detail", "event", "id", "pid", "run", "schema", "site",
];
const SITE_KEYS: [&str; 4] = ["attempt", "epoch", "request", "tenant"];
const REFUSAL_KEYS: [&str; 3] = ["code", "error", "status"];
const LISTENING: &str = "LISTENING";
const CONTROL_READY: &str = "CONTROL_READY";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

impl Stream {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        }
    }
}

/// One line of child output: sanitized text (no control characters but tab),
/// at most `MAX_FRAME` bytes of it, numbered per stream from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub stream: Stream,
    pub seq: u64,
    pub text: String,
    /// The line was longer than the bound; the rest was discarded.
    pub truncated: bool,
    /// The line ended with a newline rather than the end of the stream.
    pub terminated: bool,
}

impl Frame {
    /// Whether the line claims to be a control journal frame.
    pub fn is_journal(&self) -> bool {
        self.text.contains(JOURNAL_MARKER)
    }
}

/// A frame's structured log event: the whole line as a JSON object, unless
/// the line was truncated or is not one.
pub fn log_event(frame: &Frame) -> Option<Value> {
    if frame.truncated {
        return None;
    }
    serde_json::from_str::<Value>(&frame.text)
        .ok()
        .filter(Value::is_object)
}

/// Whether `frame` is the structured log event `event`: a whole stderr line
/// that is a JSON object whose `event` field is `event`, as the server's
/// `log_stderr` prints them. A control journal frame never is.
pub fn is_log_event(frame: &Frame, event: &str) -> bool {
    frame.stream == Stream::Stderr
        && !frame.is_journal()
        && log_event(frame).is_some_and(|value| value["event"] == event)
}

/// Splits a byte stream into bounded frames. Memory stays bounded by `max`
/// however long a line is.
pub struct FrameReader<R> {
    stream: Stream,
    reader: BufReader<R>,
    max: usize,
    seq: u64,
}

impl<R: Read> FrameReader<R> {
    pub fn new(stream: Stream, reader: R, max: usize) -> Self {
        Self {
            stream,
            reader: BufReader::new(reader),
            max: max.max(1),
            seq: 0,
        }
    }

    /// The next frame, or `None` at the end of the stream.
    pub fn next_frame(&mut self) -> std::io::Result<Option<Frame>> {
        let mut line = Vec::new();
        let mut truncated = false;
        let mut terminated = false;
        let mut read_any = false;
        loop {
            let available = match self.reader.fill_buf() {
                Ok(available) => available,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if available.is_empty() {
                break;
            }
            read_any = true;
            let newline = available.iter().position(|&byte| byte == b'\n');
            let take = newline.unwrap_or(available.len());
            let room = self.max - line.len();
            if take > room {
                truncated = true;
            }
            line.extend_from_slice(&available[..take.min(room)]);
            self.reader.consume(take + usize::from(newline.is_some()));
            if newline.is_some() {
                terminated = true;
                break;
            }
        }
        if !read_any {
            return Ok(None);
        }
        if !truncated && line.last() == Some(&b'\r') {
            line.pop();
        }
        let mut text = sanitize(&line);
        if text.len() > self.max {
            let mut cut = self.max;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            truncated = true;
        }
        self.seq += 1;
        Ok(Some(Frame {
            stream: self.stream,
            seq: self.seq,
            text,
            truncated,
            terminated,
        }))
    }
}

/// Lossy UTF-8 with every control character but tab replaced by U+FFFD.
fn sanitize(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|c| {
            if c.is_control() && c != '\t' {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect()
}

/// The newest frames within a frame and a byte bound; it counts what it
/// dropped and how many frames arrived truncated.
#[derive(Debug)]
pub struct Ring {
    max_frames: usize,
    max_bytes: usize,
    frames: VecDeque<Frame>,
    bytes: usize,
    dropped: u64,
    truncated: u64,
    total: u64,
}

impl Ring {
    pub fn new(max_frames: usize, max_bytes: usize) -> Self {
        Self {
            max_frames,
            max_bytes,
            frames: VecDeque::new(),
            bytes: 0,
            dropped: 0,
            truncated: 0,
            total: 0,
        }
    }

    pub fn push(&mut self, frame: Frame) {
        self.total += 1;
        self.truncated += u64::from(frame.truncated);
        self.bytes += frame.text.len();
        self.frames.push_back(frame);
        while self.frames.len() > self.max_frames || self.bytes > self.max_bytes {
            let Some(oldest) = self.frames.pop_front() else {
                break;
            };
            self.bytes -= oldest.text.len();
            self.dropped += 1;
        }
    }

    pub fn snapshot(&self) -> RingSnapshot {
        RingSnapshot {
            frames: self.frames.iter().cloned().collect(),
            dropped: self.dropped,
            truncated: self.truncated,
            total: self.total,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RingSnapshot {
    pub frames: Vec<Frame>,
    pub dropped: u64,
    pub truncated: u64,
    pub total: u64,
}

impl RingSnapshot {
    pub fn report(&self) -> String {
        format!(
            "{} of {} frames retained ({} dropped, {} truncated)",
            self.frames.len(),
            self.total,
            self.dropped,
            self.truncated
        )
    }

    /// The newest `count` frames, one per line, for a diagnostic.
    pub fn tail(&self, count: usize) -> String {
        let start = self.frames.len().saturating_sub(count);
        self.frames[start..]
            .iter()
            .map(|frame| {
                format!(
                    "{} {}: {}",
                    frame.stream.name(),
                    frame.seq,
                    clip(&frame.text)
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// A ring shared between a child's drains and its waiters.
pub struct SharedRing {
    ring: Mutex<Ring>,
    changed: Condvar,
}

impl SharedRing {
    pub fn new(max_frames: usize, max_bytes: usize) -> Self {
        Self {
            ring: Mutex::new(Ring::new(max_frames, max_bytes)),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Ring> {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn push(&self, frame: Frame) {
        self.lock().push(frame);
        self.changed.notify_all();
    }

    pub fn snapshot(&self) -> RingSnapshot {
        self.lock().snapshot()
    }

    /// The first retained frame matching `predicate`, waiting for new frames
    /// until `deadline`.
    pub fn wait_for(
        &self,
        deadline: Instant,
        predicate: &mut dyn FnMut(&Frame) -> bool,
    ) -> Option<Frame> {
        let mut ring = self.lock();
        loop {
            if let Some(frame) = ring.frames.iter().find(|frame| predicate(frame)) {
                return Some(frame.clone());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            ring = self
                .changed
                .wait_timeout(ring, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// At most 160 characters of `text`, for an error message.
pub fn clip(text: &str) -> String {
    const LIMIT: usize = 160;
    if text.chars().count() <= LIMIT {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(LIMIT).collect();
    clipped.push('\u{2026}');
    clipped
}

fn protocol(message: String) -> HarnessError {
    HarnessError::new(Kind::Protocol, message)
}

/// `None` unless `line` starts with `LISTENING`; then it must be exactly
/// `LISTENING http://<loopback address>:<nonzero port>`.
pub fn parse_listening(line: &str) -> HarnessResult<Option<SocketAddr>> {
    if !line.starts_with(LISTENING) {
        return Ok(None);
    }
    let refuse = |why: &str| protocol(format!("malformed LISTENING frame {:?}: {why}", clip(line)));
    let rest = line
        .strip_prefix("LISTENING http://")
        .ok_or_else(|| refuse("expected exactly `LISTENING http://<loopback>:<port>`"))?;
    let address: SocketAddr = rest.parse().map_err(|_| refuse("not a socket address"))?;
    if address.to_string() != rest {
        return Err(refuse("not a canonical socket address"));
    }
    if !address.ip().is_loopback() {
        return Err(refuse("the data port must be loopback"));
    }
    if address.port() == 0 {
        return Err(refuse("port 0 is not a listener"));
    }
    Ok(Some(address))
}

/// `None` unless `line` starts with `CONTROL_READY`; then it must be exactly
/// `CONTROL_READY <port>`, a canonical decimal in 1..=65535.
pub fn parse_control_ready(line: &str) -> HarnessResult<Option<u16>> {
    if !line.starts_with(CONTROL_READY) {
        return Ok(None);
    }
    let refuse = || {
        protocol(format!(
            "malformed CONTROL_READY frame {:?}: expected exactly `CONTROL_READY <port>` with a \
             canonical decimal port in 1..=65535",
            clip(line)
        ))
    };
    let digits = line.strip_prefix("CONTROL_READY ").ok_or_else(refuse)?;
    let canonical = (1..=5).contains(&digits.len())
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && !digits.starts_with('0');
    if !canonical {
        return Err(refuse());
    }
    let port: u32 = digits.parse().map_err(|_| refuse())?;
    u16::try_from(port).map(Some).map_err(|_| refuse())
}

/// What a stdout frame announced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StdoutEvent {
    Listening(SocketAddr),
    ControlReady(u16),
    Other,
}

/// Which order of announcements a child's stdout must follow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Announcements {
    /// Synthetic frames only: protocol lines may appear anywhere.
    #[default]
    AnyOrder,
    /// A child spawned with a control capability: S2d prints
    /// `CONTROL_READY` and holds at go before any data listener, so it comes
    /// first.
    ControlFirst,
    /// A child spawned without a capability never offers a control port.
    NoControl,
}

/// The stdout protocol of one child: one data listener and at most one
/// control port, distinct, each announced on a complete line, in the order
/// its `Announcements` require.
#[derive(Debug, Default)]
pub struct StdoutProtocol {
    order: Announcements,
    data: Option<SocketAddr>,
    control: Option<u16>,
}

impl StdoutProtocol {
    /// The protocol a real child must follow, by whether it was spawned with
    /// a control capability.
    pub fn for_child(controlled: bool) -> Self {
        Self {
            order: if controlled {
                Announcements::ControlFirst
            } else {
                Announcements::NoControl
            },
            ..Self::default()
        }
    }

    pub fn order(&self) -> Announcements {
        self.order
    }

    pub fn observe(&mut self, frame: &Frame) -> HarnessResult<StdoutEvent> {
        if frame.stream != Stream::Stdout {
            return Err(protocol(format!(
                "{} frame {} offered to the stdout protocol: only stdout announces ports",
                frame.stream.name(),
                frame.seq
            )));
        }
        let text = frame.text.as_str();
        let claims = text.starts_with(LISTENING) || text.starts_with(CONTROL_READY);
        let cut = !frame.terminated
            && !text.is_empty()
            && (LISTENING.starts_with(text) || CONTROL_READY.starts_with(text));
        if !claims && !cut {
            return Ok(StdoutEvent::Other);
        }
        if frame.truncated || !frame.terminated {
            return Err(protocol(format!(
                "stdout frame {} is a {} protocol line, which is never trusted: {:?}",
                frame.seq,
                if frame.truncated {
                    "truncated"
                } else {
                    "unterminated"
                },
                clip(text)
            )));
        }
        if let Some(address) = parse_listening(text)? {
            if let Some(previous) = self.data {
                return Err(protocol(format!(
                    "a second LISTENING frame ({address} after {previous}): one data listener \
                     per child"
                )));
            }
            if self.control == Some(address.port()) {
                return Err(protocol(format!(
                    "LISTENING {address} reuses the control port"
                )));
            }
            if self.order == Announcements::ControlFirst && self.control.is_none() {
                return Err(protocol(format!(
                    "stdout frame {} announces LISTENING {address} before CONTROL_READY: a \
                     child spawned with a control capability offers its control port and holds \
                     at go before any data listener",
                    frame.seq
                )));
            }
            self.data = Some(address);
            return Ok(StdoutEvent::Listening(address));
        }
        if let Some(port) = parse_control_ready(text)? {
            if self.order == Announcements::NoControl {
                return Err(protocol(format!(
                    "stdout frame {} announces CONTROL_READY {port} from a child spawned without \
                     a control capability",
                    frame.seq
                )));
            }
            if let Some(previous) = self.control {
                return Err(protocol(format!(
                    "a second CONTROL_READY frame ({port} after {previous}): one control port per \
                     child"
                )));
            }
            if self.data.is_some_and(|data| data.port() == port) {
                return Err(protocol(format!(
                    "CONTROL_READY {port} is the data port; the control port must differ"
                )));
            }
            self.control = Some(port);
            return Ok(StdoutEvent::ControlReady(port));
        }
        Err(protocol(format!(
            "stdout frame {} is not a protocol line it claims to be: {:?}",
            frame.seq,
            clip(text)
        )))
    }

    pub fn data_address(&self) -> Option<SocketAddr> {
        self.data
    }

    pub fn control_port(&self) -> Option<u16> {
        self.control
    }
}

/// The attempt a scenario expects the writer to announce.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptExpectation {
    pub tenant: String,
    pub epoch: u64,
}

/// A server-generated attempt nonce: 32 lowercase hex digits, not all zero.
pub fn valid_nonce(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        && text.bytes().any(|byte| byte != b'0')
}

fn exact_keys(object: &Map<String, Value>, keys: &[&str]) -> Result<(), String> {
    let mut found: Vec<&str> = object.keys().map(String::as_str).collect();
    found.sort_unstable();
    let mut wanted = keys.to_vec();
    wanted.sort_unstable();
    if found == wanted {
        Ok(())
    } else {
        Err(format!("keys {found:?} are not exactly {wanted:?}"))
    }
}

/// Parses `wait-attempt`'s announced site: exactly tenant, attempt, epoch
/// and a null request, matching the expectation.
pub fn parse_announced_site(text: &str, expected: &AttemptExpectation) -> HarnessResult<Site> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| protocol(format!("the announced site is not JSON: {error}")))?;
    site_from_value(&value, expected)
}

fn site_from_value(value: &Value, expected: &AttemptExpectation) -> HarnessResult<Site> {
    let refuse = |why: String| protocol(format!("announced site refused: {why}"));
    let object = value
        .as_object()
        .ok_or_else(|| refuse("not a JSON object".into()))?;
    exact_keys(object, &SITE_KEYS).map_err(refuse)?;
    let tenant = object["tenant"]
        .as_str()
        .ok_or_else(|| refuse("tenant is not a string".into()))?;
    if tenant != expected.tenant {
        return Err(refuse(format!(
            "tenant {:?} is not the expected {:?}",
            clip(tenant),
            expected.tenant
        )));
    }
    let attempt = object["attempt"]
        .as_str()
        .ok_or_else(|| refuse("attempt is not a string".into()))?;
    if !valid_nonce(attempt) {
        return Err(refuse(
            "attempt is not a server-generated nonce (32 lowercase hex digits, not all zero)"
                .into(),
        ));
    }
    let epoch = object["epoch"]
        .as_u64()
        .ok_or_else(|| refuse("epoch is not an unsigned integer".into()))?;
    if epoch == 0 || epoch != expected.epoch {
        return Err(refuse(format!(
            "epoch {epoch} is not the expected {}",
            expected.epoch
        )));
    }
    if !object["request"].is_null() {
        return Err(refuse(
            "an announced attempt is not request-scoped; request must be null".into(),
        ));
    }
    Ok(Site {
        tenant: tenant.to_owned(),
        attempt: attempt.to_owned(),
        epoch,
        request: None,
    })
}

/// One `vlite.ha-control/1` journal line.
#[derive(Clone, Debug, PartialEq)]
pub struct JournalEvent {
    pub event: String,
    pub id: Option<u64>,
    pub site: Value,
    pub command: Value,
    pub detail: Value,
}

/// `None` for a line that does not claim the control journal schema; a line
/// that does must be exactly one journal frame of this run and child.
pub fn parse_journal_frame(line: &str, run: &str, pid: u32) -> HarnessResult<Option<JournalEvent>> {
    if !line.contains(JOURNAL_MARKER) {
        return Ok(None);
    }
    let refuse = |why: String| protocol(format!("journal frame refused: {why}"));
    let value: Value =
        serde_json::from_str(line).map_err(|error| refuse(format!("not JSON: {error}")))?;
    let object = value
        .as_object()
        .ok_or_else(|| refuse("not a JSON object".into()))?;
    exact_keys(object, &JOURNAL_KEYS).map_err(refuse)?;
    if object["schema"] != JOURNAL_SCHEMA {
        return Err(refuse(format!(
            "schema {} is not {JOURNAL_SCHEMA}",
            object["schema"]
        )));
    }
    if object["run"] != run {
        return Err(refuse(format!("run {} is not {run}", object["run"])));
    }
    if object["pid"].as_u64() != Some(u64::from(pid)) {
        return Err(refuse(format!("pid {} is not {pid}", object["pid"])));
    }
    let event = object["event"]
        .as_str()
        .filter(|event| !event.is_empty())
        .ok_or_else(|| refuse("event is not a nonempty string".into()))?;
    let id =
        match &object["id"] {
            Value::Null => None,
            id => Some(id.as_u64().ok_or_else(|| {
                refuse(format!("id {id} is neither null nor an unsigned integer"))
            })?),
        };
    Ok(Some(JournalEvent {
        event: event.to_owned(),
        id,
        site: object["site"].clone(),
        command: object["command"].clone(),
        detail: object["detail"].clone(),
    }))
}

/// The site an `attempt_announced` journal frame carries, in both its site
/// and its detail.
pub fn announced_site(event: &JournalEvent, expected: &AttemptExpectation) -> HarnessResult<Site> {
    if event.event != "attempt_announced" {
        return Err(protocol(format!(
            "journal event {:?} is not attempt_announced",
            clip(&event.event)
        )));
    }
    if event.site != event.detail {
        return Err(protocol(
            "the attempt_announced frame's site and detail disagree".into(),
        ));
    }
    site_from_value(&event.detail, expected)
}

/// A writer's startup failure line on stderr (decision 22(c)): its error
/// text, and for a typed refusal its exact code and HTTP status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupRefusal {
    pub code: Option<String>,
    pub status: Option<u16>,
    pub error: String,
}

impl StartupRefusal {
    pub fn to_json(&self) -> Value {
        serde_json::json!({"code": self.code, "status": self.status, "error": self.error})
    }
}

/// A refusal code as the server spells it: lowercase ASCII, digits and
/// underscores.
pub fn valid_code(code: &str) -> bool {
    !code.is_empty()
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// `None` unless `line` is a JSON object with an `error` key and no key but
/// `code`, `error` and `status`. Such a line must be exactly a startup
/// refusal: a nonempty error, and either neither code nor status, or both,
/// with the error text starting `<code>: ` and a status in 100..=599.
pub fn parse_refusal_line(line: &str) -> HarnessResult<Option<StartupRefusal>> {
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(line) else {
        return Ok(None);
    };
    if !object.contains_key("error")
        || !object
            .keys()
            .all(|key| REFUSAL_KEYS.contains(&key.as_str()))
    {
        return Ok(None);
    }
    let refuse = |why: &str| {
        protocol(format!(
            "startup refusal line refused: {why}: {:?}",
            clip(line)
        ))
    };
    let error = object["error"]
        .as_str()
        .filter(|error| !error.is_empty())
        .ok_or_else(|| refuse("error is not a nonempty string"))?;
    let (code, status) = match (object.get("code"), object.get("status")) {
        (None, None) => (None, None),
        (Some(code), Some(status)) => {
            let code = code
                .as_str()
                .filter(|code| valid_code(code))
                .ok_or_else(|| refuse("code is not a lowercase refusal code"))?;
            let status = status
                .as_u64()
                .filter(|status| (100..=599).contains(status))
                .ok_or_else(|| refuse("status is not an HTTP status"))?;
            if !error
                .strip_prefix(code)
                .is_some_and(|rest| rest.starts_with(": "))
            {
                return Err(refuse("the error text does not start with its code"));
            }
            (Some(code.to_owned()), Some(status as u16))
        }
        _ => return Err(refuse("a typed refusal names both its code and its status")),
    };
    Ok(Some(StartupRefusal {
        code,
        status,
        error: error.to_owned(),
    }))
}
