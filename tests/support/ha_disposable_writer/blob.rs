//! The Azurite Blob calls the harness needs, and nothing more: create,
//! delete and an existence probe of exactly named containers, and a
//! read-only view ([`BlobReader`]) that lists and reads the blobs of exactly
//! a fixture's own two containers, all SharedKey-signed and journaled. There
//! is deliberately no container list: cleanup acts only on names the
//! fixture's roster owns. A call that produced no status says whether any
//! byte of its request may have reached the emulator.

use super::endpoint::{ACCOUNT, Emulator};
use super::frames;
use super::http::{self, Framing, RawResponse};
use super::{HarnessError, HarnessResult, Kind, fresh_bytes, hex};
use base64::Engine as _;
use std::collections::HashSet;
use std::fmt::{self, Write as _};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const VERSION: &str = "2021-08-06";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE: usize = 64 * 1024;
/// The most a [`BlobReader::get`] reads: a larger blob is an error, never
/// truncated.
pub const MAX_BLOB: usize = 16 * 1024 * 1024;
/// Room for a get's status line and headers beyond its body.
const MAX_HEAD: usize = 64 * 1024;
/// The most one listing page may hold.
const MAX_LISTING: usize = 8 * 1024 * 1024;
/// The most pages one listing follows.
const MAX_PAGES: usize = 10_000;
/// The deepest element nesting a listing may have.
const MAX_DEPTH: usize = 16;
const MAX_ETAG: usize = 256;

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
        let query = [("restype", "container")];
        let framing = Framing::Message;
        self.send(verb, &path, &query, deadline, MAX_RESPONSE, framing)
            .map(|response| response.status)
            .map_err(|failure| CallFailure {
                sent: failure.sent,
                error: HarnessError::new(
                    Kind::Containers,
                    format!("{verb} container {name}: {}", failure.error.message()),
                ),
            })
    }

    /// Sends one SharedKey-signed request with an empty body, journaled
    /// first: `verb` on the encoded URI path `path` (`/{ACCOUNT}/...`) with
    /// `query`'s parameters in order, each value percent-encoded in the URI
    /// and signed unencoded.
    fn send(
        &self,
        verb: &str,
        path: &str,
        query: &[(&str, &str)],
        deadline: Instant,
        max_response: usize,
        framing: Framing,
    ) -> Result<RawResponse, http::ExchangeError> {
        let mut target = path.to_owned();
        for (index, (name, value)) in query.iter().enumerate() {
            target.push(if index == 0 { '?' } else { '&' });
            target.push_str(name);
            target.push('=');
            target.push_str(&percent_encode(value, false));
        }
        self.journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("{verb} {target}"));
        let date = http_date(SystemTime::now());
        let to_sign = format!(
            "{verb}\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:{date}\nx-ms-version:{VERSION}\n{}",
            canonicalized_resource(path, query)
        );
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &self.key);
        let signature = base64::engine::general_purpose::STANDARD
            .encode(ring::hmac::sign(&key, to_sign.as_bytes()).as_ref());
        let address = self.emulator.address();
        let request = format!(
            "{verb} {target} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\
             x-ms-date: {date}\r\nx-ms-version: {VERSION}\r\n\
             Authorization: SharedKey {ACCOUNT}:{signature}\r\nContent-Length: 0\r\n\r\n"
        );
        let deadline = deadline.min(Instant::now() + REQUEST_TIMEOUT);
        http::exchange_framed(address, request.as_bytes(), deadline, max_response, framing)
    }
}

/// SharedKey's canonicalized resource (version 2009-09-19 and later) of a
/// request on the path-style emulator: `/{ACCOUNT}` and the encoded URI
/// `path`, then each query parameter on its own line as `name:value`, names
/// lowercased and sorted, values unencoded. Each name appears once.
pub fn canonicalized_resource(path: &str, query: &[(&str, &str)]) -> String {
    let mut parameters: Vec<(String, &str)> = query
        .iter()
        .map(|&(name, value)| (name.to_ascii_lowercase(), value))
        .collect();
    parameters.sort_unstable();
    let mut resource = format!("/{ACCOUNT}{path}");
    for (name, value) in parameters {
        resource.push('\n');
        resource.push_str(&name);
        resource.push(':');
        resource.push_str(value);
    }
    resource
}

/// `text` percent-encoded for a URI: every byte but the unreserved
/// `A-Z a-z 0-9 - . _ ~`, and `/` when `keep_slash` (a blob name's path).
pub fn percent_encode(text: &str, keep_slash: bool) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~')
            || (keep_slash && byte == b'/')
        {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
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

/// One blob of a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlobItem {
    pub name: String,
    /// The blob's strong ETag, quoted as its `ETag` header carries it (the
    /// listing's unquoted `Etag`, quoted).
    pub etag: String,
    /// Its `Content-Length` in bytes.
    pub length: u64,
}

/// One blob read whole.
#[derive(Clone, PartialEq, Eq)]
pub struct BlobObject {
    pub bytes: Vec<u8>,
    /// Its `ETag` header, quoted.
    pub etag: String,
}

impl fmt::Debug for BlobObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let start: String = String::from_utf8_lossy(&self.bytes)
            .chars()
            .take(64)
            .collect();
        f.debug_struct("BlobObject")
            .field("length", &self.bytes.len())
            .field("start", &start)
            .field("etag", &self.etag)
            .finish()
    }
}

/// What one List Blobs request asked for: its answer must echo it.
#[derive(Clone, Copy, Debug)]
pub struct ListQuery<'a> {
    pub container: &'a str,
    /// Every listed name starts with it; empty lists the whole container.
    pub prefix: &'a str,
    /// The marker sent: the previous page's `NextMarker`.
    pub marker: Option<&'a str>,
    /// The page size sent (`maxresults`), if any.
    pub max_results: Option<u32>,
}

/// One page of a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListPage {
    pub blobs: Vec<BlobItem>,
    /// The next page's marker; `None` on the last page.
    pub next_marker: Option<String>,
}

/// A read-only view of exactly a fixture's two containers. It lists and
/// reads blobs with SharedKey-signed GETs through the fixture's client,
/// whose request journal it shares, and never writes, deletes or lists
/// containers. A call for any other container is refused (`Kind::Fixture`)
/// before anything is sent or journaled.
#[derive(Clone, Debug)]
pub struct BlobReader {
    client: BlobClient,
    pair: ContainerPair,
    deadline: Instant,
    page_size: Option<NonZeroU32>,
    max_blob: usize,
}

impl BlobReader {
    /// Reads `pair`'s two containers through `client`, every request before
    /// `deadline`.
    pub fn new(client: &BlobClient, pair: &ContainerPair, deadline: Instant) -> Self {
        Self {
            client: client.clone(),
            pair: pair.clone(),
            deadline,
            page_size: None,
            max_blob: MAX_BLOB,
        }
    }

    /// Self-test only: pages of at most `size` blobs (`maxresults`), so a
    /// test can prove the paging. Otherwise the service sizes the pages.
    #[must_use]
    pub fn with_page_size(mut self, size: NonZeroU32) -> Self {
        self.page_size = Some(size);
        self
    }

    /// Self-test only: a cap for [`Self::get`] other than [`MAX_BLOB`].
    #[must_use]
    pub fn with_max_blob(mut self, cap: usize) -> Self {
        self.max_blob = cap;
        self
    }

    fn admit(&self, container: &str) -> HarnessResult<()> {
        if self.pair.names().contains(&container) {
            return Ok(());
        }
        Err(HarnessError::new(
            Kind::Fixture,
            format!(
                "refusing to read container {:?}: a fixture reads only its own two containers, \
                 {} and {}",
                frames::clip(container),
                self.pair.data(),
                self.pair.coord()
            ),
        ))
    }

    /// Every blob in `container` whose name starts with `prefix` (empty: all
    /// of them), with its name, ETag and length, in the service's order. It
    /// follows `NextMarker` to the last page. A failed or malformed page, a
    /// repeated name or a marker that does not advance fails the whole
    /// listing: it never returns a partial list.
    pub fn list(&self, container: &str, prefix: &str) -> HarnessResult<Vec<BlobItem>> {
        self.admit(container)?;
        let path = format!("/{ACCOUNT}/{container}");
        let size = self.page_size.map(|size| size.get().to_string());
        let failed = |kind: Kind, why: String| {
            HarnessError::new(kind, format!("listing {container} under {prefix:?} {why}"))
        };
        let mut items: Vec<BlobItem> = Vec::new();
        let mut names = HashSet::new();
        let mut marker: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut query = vec![("restype", "container"), ("comp", "list")];
            if !prefix.is_empty() {
                query.push(("prefix", prefix));
            }
            if let Some(size) = &size {
                query.push(("maxresults", size.as_str()));
            }
            if let Some(marker) = &marker {
                query.push(("marker", marker.as_str()));
            }
            let response = self
                .client
                .send(
                    "GET",
                    &path,
                    &query,
                    self.deadline,
                    MAX_LISTING,
                    Framing::Message,
                )
                .map_err(|failure| failed(Kind::Containers, failure.error.message().to_owned()))?;
            if response.status != 200 {
                return Err(failed(
                    Kind::Containers,
                    format!("answered {}, not 200", response.status),
                ));
            }
            let sent = ListQuery {
                container,
                prefix,
                marker: marker.as_deref(),
                max_results: self.page_size.map(NonZeroU32::get),
            };
            let page = parse_list_page(&response.body, &sent)?;
            for item in page.blobs {
                if !names.insert(item.name.clone()) {
                    return Err(failed(
                        Kind::Protocol,
                        format!("repeats {}", frames::clip(&item.name)),
                    ));
                }
                items.push(item);
            }
            match page.next_marker {
                None => return Ok(items),
                Some(next) if marker.as_ref() == Some(&next) => {
                    return Err(failed(
                        Kind::Protocol,
                        format!(
                            "got a NextMarker that did not advance: {}",
                            frames::clip(&next)
                        ),
                    ));
                }
                Some(next) => marker = Some(next),
            }
        }
        Err(failed(
            Kind::Protocol,
            format!("did not end within {MAX_PAGES} pages"),
        ))
    }

    /// The exact bytes and ETag of blob `name` in `container`: a 200 whose
    /// body is exactly its one `Content-Length`, at most the cap
    /// ([`MAX_BLOB`]; a larger blob is an error, never truncated), with one
    /// strong `ETag`. The name is percent-encoded in the URI, `/` kept.
    pub fn get(&self, container: &str, name: &str) -> HarnessResult<BlobObject> {
        self.admit(container)?;
        let what = format!("get {container}/{}", frames::clip(name));
        let failed = |why: String| HarnessError::new(Kind::Containers, format!("{what} {why}"));
        if name.is_empty() || name.chars().count() > 1024 {
            return Err(failed("refused: a blob name is 1-1024 characters".into()));
        }
        let path = format!("/{ACCOUNT}/{container}/{}", percent_encode(name, true));
        let cap = self.max_blob;
        let response = self
            .client
            .send(
                "GET",
                &path,
                &[],
                self.deadline,
                cap.saturating_add(MAX_HEAD),
                Framing::Raw,
            )
            .map_err(|failure| failed(failure.error.message().to_owned()))?;
        if response.status != 200 {
            let code = response
                .header_values("x-ms-error-code")
                .first()
                .map(|code| format!(" ({})", frames::clip(code)))
                .unwrap_or_default();
            return Err(failed(format!(
                "answered {}{code}, not 200",
                response.status
            )));
        }
        let length = match (
            response.header_values("content-length").as_slice(),
            response.header_values("transfer-encoding").is_empty(),
        ) {
            ([length], true) => decimal(length),
            _ => None,
        }
        .ok_or_else(|| {
            failed(
                "answered a 200 without exactly one Content-Length and no Transfer-Encoding".into(),
            )
        })?;
        if length > cap as u64 {
            return Err(failed(format!(
                "announces {length} bytes, which exceeds the {cap}-byte cap; a get never truncates"
            )));
        }
        if response.body.len() as u64 != length {
            return Err(failed(format!(
                "received {} bytes, not its Content-Length {length}",
                response.body.len()
            )));
        }
        let etag = match response.header_values("etag").as_slice() {
            [etag] if strong_tag(etag) => (*etag).to_owned(),
            _ => {
                return Err(failed(
                    "answered a 200 without exactly one strong ETag".into(),
                ));
            }
        };
        Ok(BlobObject {
            bytes: response.body,
            etag,
        })
    }
}

/// Parses one List Blobs page (API version 2021-08-06) strictly. The root
/// `EnumerationResults` names `query.container`; its `Prefix`, `Marker` and
/// `MaxResults`, when present, echo what was sent; `Blobs` holds only
/// `Blob`s, each with one `Name` under the prefix and one `Properties`
/// holding one `Etag` and one `Content-Length`; an empty or missing
/// `NextMarker` ends the listing. Anything else refuses the whole page.
pub fn parse_list_page(xml: &[u8], query: &ListQuery<'_>) -> HarnessResult<ListPage> {
    let refuse = |why: String| {
        HarnessError::new(
            Kind::Protocol,
            format!(
                "the listing of {} under {:?} is malformed or unexpected: {why}",
                query.container, query.prefix
            ),
        )
    };
    let text = std::str::from_utf8(xml).map_err(|_| refuse("it is not UTF-8".into()))?;
    let root = Xml::document(text).map_err(refuse)?;
    list_page(&root, query).map_err(refuse)
}

fn list_page(root: &Element, query: &ListQuery<'_>) -> Result<ListPage, String> {
    if root.name != "EnumerationResults" {
        return Err(format!("the root element is <{}>", root.name));
    }
    let mut named = false;
    for (name, value) in &root.attributes {
        match name.as_str() {
            "ServiceEndpoint" => {}
            "ContainerName" if value == query.container => named = true,
            "ContainerName" => return Err(format!("it lists container {value:?}")),
            other => return Err(format!("an unexpected attribute {other}")),
        }
    }
    if !named {
        return Err("it names no container".into());
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut blobs = None;
    let mut next_marker = None;
    for child in &root.children {
        if seen.contains(&child.name.as_str()) {
            return Err(format!("a second <{}>", child.name));
        }
        seen.push(child.name.as_str());
        match child.name.as_str() {
            "Prefix" => echo(child, query.prefix)?,
            "Marker" => echo(child, query.marker.unwrap_or_default())?,
            "MaxResults" => {
                let value = leaf(child)?;
                let echoed = match query.max_results {
                    Some(sent) => value == sent.to_string(),
                    None => decimal(value).is_some(),
                };
                if !echoed {
                    return Err(format!("<MaxResults> is {value:?}"));
                }
            }
            "Blobs" => blobs = Some(child),
            "NextMarker" => {
                let marker = leaf(child)?;
                next_marker = (!marker.is_empty()).then(|| marker.to_owned());
            }
            other => return Err(format!("an unexpected <{other}>")),
        }
    }
    let blobs = blobs.ok_or("it has no <Blobs>")?;
    parent(blobs)?;
    let blobs = blobs
        .children
        .iter()
        .map(|blob| blob_item(blob, query.prefix))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(sent) = query.max_results
        && blobs.len() > sent as usize
    {
        return Err(format!("{} blobs on a page of at most {sent}", blobs.len()));
    }
    Ok(ListPage { blobs, next_marker })
}

fn blob_item(blob: &Element, prefix: &str) -> Result<BlobItem, String> {
    if blob.name != "Blob" {
        return Err(format!("<Blobs> holds a <{}>", blob.name));
    }
    parent(blob)?;
    let (mut name, mut properties) = (None, None);
    for child in &blob.children {
        match child.name.as_str() {
            "Name" if name.is_none() => name = Some(leaf(child)?),
            "Properties" if properties.is_none() => properties = Some(child),
            other => {
                return Err(format!(
                    "a <Blob> holds an unexpected or repeated <{other}>"
                ));
            }
        }
    }
    let name = name.ok_or("a <Blob> has no <Name>")?;
    let shown = frames::clip(name);
    if name.is_empty() || !name.starts_with(prefix) {
        return Err(format!("blob {shown:?} is not under the prefix"));
    }
    let properties = properties.ok_or_else(|| format!("blob {shown:?} has no <Properties>"))?;
    parent(properties)?;
    let (mut etag, mut length) = (None, None);
    for property in &properties.children {
        let value = leaf(property)?;
        let slot = match property.name.as_str() {
            "Etag" => &mut etag,
            "Content-Length" => &mut length,
            _ => continue,
        };
        if slot.replace(value).is_some() {
            return Err(format!("blob {shown:?} repeats <{}>", property.name));
        }
    }
    let etag = etag
        .filter(|etag| opaque_tag(etag))
        .ok_or_else(|| format!("blob {shown:?} has no valid <Etag>"))?;
    let length = length
        .and_then(decimal)
        .ok_or_else(|| format!("blob {shown:?} has no valid <Content-Length>"))?;
    Ok(BlobItem {
        name: name.to_owned(),
        etag: format!("\"{etag}\""),
        length,
    })
}

/// A text-only element's text: no attributes, no child elements.
fn leaf(element: &Element) -> Result<&str, String> {
    if !element.attributes.is_empty() || !element.children.is_empty() {
        return Err(format!("<{}> is not plain text", element.name));
    }
    Ok(&element.text)
}

/// An element of elements only: no attributes, no text.
fn parent(element: &Element) -> Result<(), String> {
    if !element.attributes.is_empty() || !element.text.trim_matches(WHITESPACE).is_empty() {
        return Err(format!("<{}> holds attributes or text", element.name));
    }
    Ok(())
}

fn echo(element: &Element, sent: &str) -> Result<(), String> {
    let value = leaf(element)?;
    if value != sent {
        return Err(format!(
            "<{}> echoes {:?}, not {:?}",
            element.name,
            frames::clip(value),
            frames::clip(sent)
        ));
    }
    Ok(())
}

/// A listing's `Etag`: 1-256 visible ASCII characters, unquoted.
fn opaque_tag(tag: &str) -> bool {
    (1..=MAX_ETAG).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_graphic() && b != b'"')
}

/// A strong `ETag` header: an opaque tag in double quotes (never `W/`).
fn strong_tag(header: &str) -> bool {
    header
        .strip_prefix('"')
        .and_then(|tag| tag.strip_suffix('"'))
        .is_some_and(opaque_tag)
}

/// A canonical unsigned decimal: digits only, no sign, no leading zero.
fn decimal(text: &str) -> Option<u64> {
    let canonical = !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    if canonical { text.parse().ok() } else { None }
}

const WHITESPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// One XML element: its name, attributes, child elements and text.
#[derive(Debug, Default)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Element>,
    text: String,
}

/// A strict reader of the XML subset List Blobs answers with: an optional
/// byte-order mark and declaration, then one tree of elements, attributes,
/// text and the five predefined entities. Comments, CDATA, doctypes,
/// processing instructions, character references, mixed content and
/// anything after the root are refused.
struct Xml<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Xml<'a> {
    fn document(text: &'a str) -> Result<Element, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut xml = Self { text, at: 0 };
        if let Some(declaration) = xml.rest().strip_prefix("<?xml")
            && declaration.starts_with(WHITESPACE)
        {
            let end = xml
                .rest()
                .find("?>")
                .ok_or("an unterminated XML declaration")?;
            xml.at += end + 2;
        }
        xml.skip_whitespace();
        let root = xml.element(0)?;
        xml.skip_whitespace();
        if xml.at != xml.text.len() {
            return Err(format!("content after the root element at byte {}", xml.at));
        }
        Ok(root)
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    /// Skips whitespace; whether there was any.
    fn skip_whitespace(&mut self) -> bool {
        let rest = self.rest();
        let skipped = rest.len() - rest.trim_start_matches(WHITESPACE).len();
        self.at += skipped;
        skipped > 0
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    fn expect(&mut self, token: &str) -> Result<(), String> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(format!("expected {token:?} at byte {}", self.at))
        }
    }

    /// An element or attribute name: a letter or `_`, then letters, digits,
    /// `-`, `_` or `.`.
    fn name(&mut self) -> Result<&'a str, String> {
        let rest = self.rest();
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            return Err(format!("no valid name at byte {}", self.at));
        }
        self.at += end;
        Ok(name)
    }

    /// The element whose start tag is at the cursor, `depth` levels down.
    fn element(&mut self, depth: usize) -> Result<Element, String> {
        if depth == MAX_DEPTH {
            return Err(format!("elements nested deeper than {MAX_DEPTH}"));
        }
        self.expect("<")?;
        let mut element = Element {
            name: self.name()?.to_owned(),
            ..Element::default()
        };
        loop {
            let spaced = self.skip_whitespace();
            if self.eat("/>") {
                return Ok(element);
            }
            if self.eat(">") {
                break;
            }
            if !spaced {
                return Err(format!("a malformed <{}> tag", element.name));
            }
            let name = self.name()?.to_owned();
            self.skip_whitespace();
            self.expect("=")?;
            self.skip_whitespace();
            let quote = match self.rest().chars().next() {
                Some(quote @ ('"' | '\'')) => quote,
                _ => return Err(format!("attribute {name} is not quoted")),
            };
            self.at += 1;
            let end = self
                .rest()
                .find(quote)
                .ok_or_else(|| format!("attribute {name} is not terminated"))?;
            let raw = &self.rest()[..end];
            if raw.contains('<') {
                return Err(format!("attribute {name} holds a '<'"));
            }
            let value = unescape(raw)?;
            self.at += end + 1;
            if element.attributes.iter().any(|(seen, _)| *seen == name) {
                return Err(format!("a repeated attribute {name}"));
            }
            element.attributes.push((name, value));
        }
        loop {
            let next = self
                .rest()
                .find('<')
                .ok_or_else(|| format!("<{}> is not closed", element.name))?;
            element.text.push_str(&unescape(&self.rest()[..next])?);
            self.at += next;
            if self.eat("</") {
                let name = self.name()?;
                if name != element.name {
                    return Err(format!("</{name}> closes <{}>", element.name));
                }
                self.skip_whitespace();
                self.expect(">")?;
                break;
            }
            if self.rest().starts_with("<!") || self.rest().starts_with("<?") {
                return Err("a comment, CDATA section, doctype or processing instruction".into());
            }
            element.children.push(self.element(depth + 1)?);
        }
        if !element.children.is_empty() {
            if !element.text.trim_matches(WHITESPACE).is_empty() {
                return Err(format!("<{}> mixes text and elements", element.name));
            }
            element.text.clear();
        }
        Ok(element)
    }
}

/// `text` with the five predefined XML entities replaced. Any other `&`, a
/// character reference included, is refused.
fn unescape(text: &str) -> Result<String, String> {
    const ENTITIES: [(&str, char); 5] = [
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&apos;", '\''),
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(&(entity, replacement)) =
            ENTITIES.iter().find(|(entity, _)| rest.starts_with(entity))
        else {
            let shown: String = rest.chars().take(12).collect();
            return Err(format!("an unsupported entity or a bare '&' at {shown:?}"));
        };
        out.push(replacement);
        rest = &rest[entity.len()..];
    }
    out.push_str(rest);
    Ok(out)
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
