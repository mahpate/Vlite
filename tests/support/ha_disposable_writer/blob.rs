//! The Azurite Blob container calls the harness needs, and nothing more:
//! create, delete and an existence probe of exactly named containers,
//! SharedKey-signed. There is deliberately no list operation: cleanup acts
//! only on names the fixture's roster owns. A call that produced no status
//! says whether any byte of its request may have reached the emulator.

use super::endpoint::{ACCOUNT, Emulator};
use super::http;
use super::{HarnessError, HarnessResult, Kind, fresh_bytes, hex};
use base64::Engine as _;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const VERSION: &str = "2021-08-06";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE: usize = 64 * 1024;

/// A container call that produced no status.
#[derive(Debug)]
pub struct CallFailure {
    /// Whether any byte of the request may have reached the emulator. When
    /// false the call cannot have had an effect.
    pub sent: bool,
    pub error: HarnessError,
}

impl fmt::Display for CallFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({})",
            self.error.message(),
            if self.sent {
                "the request may have reached the emulator"
            } else {
                "nothing was sent"
            }
        )
    }
}

impl From<CallFailure> for HarnessError {
    fn from(failure: CallFailure) -> Self {
        failure.error
    }
}

/// A container call's status, or why there is none.
pub type CallResult = Result<u16, CallFailure>;

/// Container creation and deletion, by exact name.
pub trait ContainerApi {
    /// The status of `PUT ?restype=container`: 201 when created.
    fn create(&self, name: &str, deadline: Instant) -> CallResult;
    /// The status of `DELETE ?restype=container`: 202 when deleted.
    fn delete(&self, name: &str, deadline: Instant) -> CallResult;
}

/// A SharedKey client of the gate-approved emulator. Clones share one
/// request journal, so a self-test can see every call the fixture made.
#[derive(Clone)]
pub struct BlobClient {
    emulator: Emulator,
    key: Vec<u8>,
    journal: Arc<Mutex<Vec<String>>>,
}

impl fmt::Debug for BlobClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlobClient")
            .field("endpoint", &self.emulator.endpoint())
            .finish_non_exhaustive()
    }
}

impl BlobClient {
    pub fn new(emulator: &Emulator) -> Self {
        Self::with_signing_key(emulator, emulator.key())
    }

    /// Signs with `key` rather than the development key; self-tests use it to
    /// provoke a 403.
    pub fn with_signing_key(emulator: &Emulator, key: &[u8]) -> Self {
        Self {
            emulator: emulator.clone(),
            key: key.to_vec(),
            journal: Arc::default(),
        }
    }

    /// `<METHOD> <path>` of every request sent, in order.
    pub fn journal(&self) -> Vec<String> {
        self.journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn exists(&self, name: &str, deadline: Instant) -> HarnessResult<bool> {
        match self.request("GET", name, deadline)? {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(HarnessError::new(
                Kind::Containers,
                format!("probing container {name} answered {status}, not 200 or 404"),
            )),
        }
    }

    fn request(&self, verb: &str, name: &str, deadline: Instant) -> CallResult {
        if !dns_valid(name) {
            return Err(CallFailure {
                sent: false,
                error: HarnessError::new(
                    Kind::Containers,
                    format!("refusing a request for {name:?}: not a DNS-valid container name"),
                ),
            });
        }
        let path = format!("/{ACCOUNT}/{name}");
        self.journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("{verb} {path}?restype=container"));
        let date = http_date(SystemTime::now());
        let to_sign = format!(
            "{verb}\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:{date}\nx-ms-version:{VERSION}\n/{ACCOUNT}{path}\nrestype:container"
        );
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &self.key);
        let signature = base64::engine::general_purpose::STANDARD
            .encode(ring::hmac::sign(&key, to_sign.as_bytes()).as_ref());
        let address = self.emulator.address();
        let request = format!(
            "{verb} {path}?restype=container HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\
             x-ms-date: {date}\r\nx-ms-version: {VERSION}\r\n\
             Authorization: SharedKey {ACCOUNT}:{signature}\r\nContent-Length: 0\r\n\r\n"
        );
        let deadline = deadline.min(Instant::now() + REQUEST_TIMEOUT);
        http::exchange(address, request.as_bytes(), deadline, MAX_RESPONSE)
            .map(|response| response.status)
            .map_err(|failure| CallFailure {
                sent: failure.sent,
                error: HarnessError::new(
                    Kind::Containers,
                    format!("{verb} container {name}: {}", failure.error.message()),
                ),
            })
    }
}

impl ContainerApi for BlobClient {
    fn create(&self, name: &str, deadline: Instant) -> CallResult {
        self.request("PUT", name, deadline)
    }

    fn delete(&self, name: &str, deadline: Instant) -> CallResult {
        self.request("DELETE", name, deadline)
    }
}

/// A Blob container name: 3-63 of `[a-z0-9-]`, starting and ending with a
/// letter or digit, with no consecutive hyphens.
pub fn dns_valid(name: &str) -> bool {
    (3..=63).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

/// 202 (deleted) and 404 (already gone) both end ownership.
pub fn cleanup_status_ok(status: u16) -> bool {
    matches!(status, 202 | 404)
}

/// One fixture's containers: `dd009-<id>-data` and `dd009-<id>-coord`, where
/// `<id>` is this process's ID in hex and 8 random hex digits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerPair {
    id: String,
    data: String,
    coord: String,
}

impl ContainerPair {
    pub fn fresh() -> HarnessResult<Self> {
        let random = fresh_bytes::<4>(Kind::Containers)?;
        let id = format!("{:x}-{}", std::process::id(), hex(&random));
        let pair = Self {
            data: format!("dd009-{id}-data"),
            coord: format!("dd009-{id}-coord"),
            id,
        };
        if pair.names().iter().all(|name| dns_valid(name)) {
            Ok(pair)
        } else {
            Err(HarnessError::new(
                Kind::Containers,
                format!("container names for {} are not DNS-valid", pair.id),
            ))
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn data(&self) -> &str {
        &self.data
    }

    pub fn coord(&self) -> &str {
        &self.coord
    }

    /// The data container, then the coordination container.
    pub fn names(&self) -> [&str; 2] {
        [&self.data, &self.coord]
    }
}

/// An RFC 1123 date, as `x-ms-date` expects.
fn http_date(now: SystemTime) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let secs = now
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let t = secs % 86_400;
    format!(
        "{}, {day:02} {} {year:04} {:02}:{:02}:{:02} GMT",
        DAYS[(days % 7) as usize],
        MONTHS[(month - 1) as usize],
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}
