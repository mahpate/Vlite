//! Azure Blob Storage REST client for cloud backup sets.
//!
//! Microsoft Entra bearer tokens come from the platform managed identity
//! endpoint (Container Apps / App Service `IDENTITY_ENDPOINT`, otherwise the
//! VM instance metadata service). The account shared key is accepted only for
//! a loopback emulator and is read from a file per process, never persisted.
//! Every call blocks: use it from `spawn_blocking` or a plain thread.
//!
//! Conditional writes (`If-None-Match: *`, `If-Match`) are never retried here;
//! an unconfirmed result is returned as `StoreError::Unknown` for the set
//! protocol to resolve. Reads, listings, block staging and deletes are retried.
use super::*;
use reqwest::blocking::{Client, Response};
use reqwest::{Method as Verb, Url};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const API_VERSION: &str = "2021-08-06";
const RESOURCE: &str = "https://storage.azure.com/";
/// The Azure Resource Manager token audience ([`ManagementCredential`]).
const MANAGEMENT: &str = "https://management.azure.com/";
const IMDS: &str = "http://169.254.169.254/metadata/identity/oauth2/token";
const SINGLE_PUT_MAX: u64 = 4 * 1024 * 1024;
const BLOCK: u64 = 8 * 1024 * 1024;
const MAX_BLOCKS: u64 = 50_000;
const RANGE: u64 = 8 * 1024 * 1024;
const LIST_BODY_MAX: u64 = 32 * 1024 * 1024;
const TOKEN_BODY_MAX: u64 = 64 * 1024;
const MAX_LISTED: usize = 1_000_000;
/// Listing pages per call; empty pages with a marker are legal, so the bound
/// is well above `MAX_LISTED / 5000`.
const MAX_PAGES: usize = 4096;
const ATTEMPTS: u32 = 3;
const SHARED_KEY_FILE_MAX: u64 = 1024;

/// Where managed identity tokens come from.
pub(in crate::server) enum IdentitySource {
    /// Container Apps / App Service: `IDENTITY_ENDPOINT` + `IDENTITY_HEADER`.
    Platform { endpoint: String, header: String },
    /// Azure VM instance metadata service.
    Imds,
}

impl IdentitySource {
    pub(in crate::server) fn from_env() -> Self {
        match (
            std::env::var("IDENTITY_ENDPOINT"),
            std::env::var("IDENTITY_HEADER"),
        ) {
            (Ok(endpoint), Ok(header)) if !endpoint.is_empty() && !header.is_empty() => {
                Self::Platform { endpoint, header }
            }
            _ => Self::Imds,
        }
    }
}

struct Token {
    value: String,
    expires_at: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::server) struct ManagedIdentityClaims {
    pub directory_id: String,
    pub object_id: String,
    pub client_id: String,
}

pub(in crate::server) fn managed_identity_claims(
    target: &Target,
    identity: IdentitySource,
) -> Result<ManagedIdentityClaims, ApiError> {
    if target.auth != AuthMode::ManagedIdentity {
        return Err(claims_missing("managed identity authentication required"));
    }
    let http = client(true).map_err(|_| claims_missing("identity HTTP client unavailable"))?;
    let authorization = bearer(
        &identity,
        target.client_id.as_deref(),
        &http,
        &Mutex::new(None),
        RESOURCE,
    )
    .map_err(|_| claims_missing("storage token acquisition failed"))?;
    claims_from_bearer(&authorization, target.client_id.as_deref())
}

fn claims_from_bearer(
    authorization: &str,
    expected_client_id: Option<&str>,
) -> Result<ManagedIdentityClaims, ApiError> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;

    let token = authorization
        .strip_prefix("Bearer ")
        .ok_or_else(|| claims_missing("token shape"))?;
    let mut segments = token.split('.');
    segments.next();
    let payload = segments
        .next()
        .ok_or_else(|| claims_missing("token shape"))?;
    if segments.next().is_none() || segments.next().is_some() {
        return Err(claims_missing("token shape"));
    }
    if payload.len() > 16 * 1024 {
        return Err(claims_missing("token claims size"));
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| claims_missing("token base64"))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| claims_missing("token claims object"))?;
    let object = value
        .as_object()
        .ok_or_else(|| claims_missing("token claims object"))?;
    let uuid = |value: Option<&Value>, check| -> Result<String, ApiError> {
        let text = value
            .and_then(Value::as_str)
            .ok_or_else(|| claims_missing(check))?;
        if text.len() != 36
            || !text.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
        {
            return Err(claims_missing(check));
        }
        Ok(text.to_ascii_lowercase())
    };
    let directory_id = uuid(object.get("tid"), "tid claim must be a UUID")?;
    let object_id = uuid(object.get("oid"), "oid claim must be a UUID")?;
    let client_id = uuid(
        object.get("appid").or_else(|| object.get("azp")),
        "client ID claim must be a UUID",
    )?;
    if expected_client_id.is_some_and(|expected| !expected.eq_ignore_ascii_case(&client_id)) {
        return Err(claims_missing("client ID mismatch"));
    }
    Ok(ManagedIdentityClaims {
        directory_id,
        object_id,
        client_id,
    })
}

fn claims_missing(check: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 D9 v1 managed_identity_claims: {check}"),
    )
}

enum Credential {
    SharedKey {
        account: String,
        key: Vec<u8>,
    },
    Managed {
        source: IdentitySource,
        client_id: Option<String>,
        http: Client,
        cache: Mutex<Option<Token>>,
    },
}

/// Reads a base64 account key file (emulator only).
pub(in crate::server) fn read_shared_key(path: &FilePath) -> Result<Vec<u8>, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("cannot read the shared key file: {e}"))?;
    if meta.len() > SHARED_KEY_FILE_MAX {
        return Err("the shared key file is too large".into());
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read the shared key file: {e}"))?;
    match BASE64_STANDARD.decode(text.trim()) {
        Ok(key) if !key.is_empty() => Ok(key),
        _ => Err("the shared key file must hold a base64 account key".into()),
    }
}

/// Connects to the target with the platform managed identity, or with the
/// emulator shared key when the target asks for it.
pub(in crate::server) fn connect(
    target: &Target,
    shared_key: Option<Vec<u8>>,
) -> Result<Sets, ApiError> {
    connect_with(target, shared_key, IdentitySource::from_env())
}

pub(in crate::server) fn connect_with(
    target: &Target,
    shared_key: Option<Vec<u8>>,
    identity: IdentitySource,
) -> Result<Sets, ApiError> {
    target.validate().map_err(unprocessable)?;
    let base = target.endpoint_url().map_err(unprocessable)?;
    let loopback = Url::parse(&base).is_ok_and(|url| is_loopback(&url));
    let credential = match (target.auth, shared_key) {
        (AuthMode::EmulatorSharedKey, Some(key)) => Credential::SharedKey {
            account: target.account.clone(),
            key,
        },
        (AuthMode::EmulatorSharedKey, None) => {
            return Err(unprocessable(
                "emulator_shared_key needs a shared key file (VLITE_CLOUD_BACKUP_SHARED_KEY_FILE or --shared-key-file)",
            ));
        }
        (AuthMode::ManagedIdentity, Some(_)) => {
            return Err(unprocessable(
                "a shared key is accepted only with auth emulator_shared_key",
            ));
        }
        (AuthMode::ManagedIdentity, None) => Credential::Managed {
            source: identity,
            client_id: target.client_id.clone(),
            http: client(true)?,
            cache: Mutex::new(None),
        },
    };
    let credential = Arc::new(credential);
    let http = client(loopback)?;
    let container = |name: &str| -> Arc<dyn ObjectStore> {
        Arc::new(Container {
            http: http.clone(),
            base: format!("{base}/{name}"),
            credential: credential.clone(),
        })
    };
    let data = container(&target.container);
    let (meta, shared) = match &target.coordination_container {
        Some(name) => (container(name), false),
        None => (data.clone(), true),
    };
    Ok(Sets::new(meta, data, shared, target.prefix.clone()))
}

pub(in crate::server) fn client(no_proxy: bool) -> Result<Client, ApiError> {
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none());
    if no_proxy {
        builder = builder.no_proxy();
    }
    builder.build().map_err(internal)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `x-ms-date` value, for example `Tue, 14 Nov 2023 22:13:20 GMT`.
fn rfc1123(secs: u64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = secs / 86_400;
    let (year, month, day) = compaction::civil(days as i64);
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

/// SharedKey string-to-sign (Blob service, version 2009-09-19 and later).
fn string_to_sign(
    verb: &str,
    url: &Url,
    headers: &[(&str, String)],
    length: usize,
    account: &str,
) -> String {
    let h = |name: &str| {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map_or("", |(_, v)| v.as_str())
    };
    let length = if length == 0 {
        String::new()
    } else {
        length.to_string()
    };
    let mut text = format!(
        "{verb}\n{}\n{}\n{length}\n{}\n{}\n\n{}\n{}\n{}\n{}\n{}\n",
        h("content-encoding"),
        h("content-language"),
        h("content-md5"),
        h("content-type"),
        h("if-modified-since"),
        h("if-match"),
        h("if-none-match"),
        h("if-unmodified-since"),
        h("range"),
    );
    let mut canonical: Vec<(String, &str)> = headers
        .iter()
        .filter(|(k, _)| k.to_ascii_lowercase().starts_with("x-ms-"))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim()))
        .collect();
    canonical.sort();
    for (name, value) in canonical {
        text.push_str(&name);
        text.push(':');
        text.push_str(value);
        text.push('\n');
    }
    text.push('/');
    text.push_str(account);
    text.push_str(url.path());
    let mut query: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in url.query_pairs() {
        query
            .entry(name.to_lowercase())
            .or_default()
            .push(value.into_owned());
    }
    for (name, mut values) in query {
        values.sort();
        text.push('\n');
        text.push_str(&name);
        text.push(':');
        text.push_str(&values.join(","));
    }
    text
}

fn parse_token(body: &[u8], now: u64) -> Result<Token, StoreError> {
    let invalid = || StoreError::Failed("invalid managed identity token response".into());
    let value: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    let token = value["access_token"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or_else(invalid)?
        .to_owned();
    let number = |v: &Value| v.as_u64().or_else(|| v.as_str()?.trim().parse().ok());
    // A token without a usable expiry is refused rather than cached with a
    // guessed lifetime.
    let expires_at = number(&value["expires_on"])
        .or_else(|| number(&value["expires_in"]).map(|n| now.saturating_add(n)))
        .filter(|&at| at > now)
        .ok_or_else(invalid)?;
    Ok(Token {
        value: token,
        expires_at,
    })
}

impl Credential {
    fn authorization(
        &self,
        verb: &str,
        url: &Url,
        headers: &[(&str, String)],
        length: usize,
    ) -> Result<String, StoreError> {
        match self {
            Credential::SharedKey { account, key } => {
                let text = string_to_sign(verb, url, headers, length, account);
                let signature = webhooks::hmac_sha256_bytes(key, text.as_bytes());
                Ok(format!(
                    "SharedKey {account}:{}",
                    BASE64_STANDARD.encode(signature)
                ))
            }
            Credential::Managed {
                source,
                client_id,
                http,
                cache,
            } => bearer(source, client_id.as_deref(), http, cache, RESOURCE),
        }
    }
}

/// Managed identity bearer tokens for Azure Resource Manager. Its token is
/// cached apart from any storage credential's: a token is only ever sent
/// to the audience it was issued for.
pub(in crate::server) struct ManagementCredential {
    source: IdentitySource,
    client_id: Option<String>,
    http: Client,
    cache: Mutex<Option<Token>>,
}

impl ManagementCredential {
    pub(in crate::server) fn new(
        source: IdentitySource,
        client_id: Option<String>,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            source,
            client_id,
            http: client(true)?,
            cache: Mutex::new(None),
        })
    }

    /// `Bearer <token>` for the management audience.
    pub(in crate::server) fn authorization(&self) -> Result<String, StoreError> {
        bearer(
            &self.source,
            self.client_id.as_deref(),
            &self.http,
            &self.cache,
            MANAGEMENT,
        )
    }
}

/// `Bearer <token>` for `resource` from the managed identity endpoint,
/// reusing the cached token while more than five minutes remain.
fn bearer(
    source: &IdentitySource,
    client_id: Option<&str>,
    http: &Client,
    cache: &Mutex<Option<Token>>,
    resource: &str,
) -> Result<String, StoreError> {
    let now = now_secs();
    let mut cache = cache
        .lock()
        .map_err(|_| StoreError::Failed("token cache unavailable".into()))?;
    if let Some(token) = cache.as_ref()
        && token.expires_at > now + 300
    {
        return Ok(format!("Bearer {}", token.value));
    }
    let (endpoint, version) = match source {
        IdentitySource::Platform { endpoint, .. } => (endpoint.as_str(), "2019-08-01"),
        IdentitySource::Imds => (IMDS, "2018-02-01"),
    };
    let mut url = Url::parse(endpoint)
        .map_err(|_| StoreError::Failed("the managed identity endpoint is invalid".into()))?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("api-version", version);
        query.append_pair("resource", resource);
        if let Some(id) = client_id {
            query.append_pair("client_id", id);
        }
    }
    let request = match source {
        IdentitySource::Platform { header, .. } => {
            http.get(url).header("X-IDENTITY-HEADER", header)
        }
        IdentitySource::Imds => http.get(url).header("Metadata", "true"),
    };
    let response = request.send().map_err(transport)?;
    let status = response.status().as_u16();
    let body = read_limited(response, TOKEN_BODY_MAX)?;
    if !(200..300).contains(&status) {
        let detail = format!("managed identity token request returned HTTP {status}");
        return Err(if status == 429 || status >= 500 {
            StoreError::Unknown(detail)
        } else {
            StoreError::Failed(detail)
        });
    }
    let token = parse_token(&body, now)?;
    let header = format!("Bearer {}", token.value);
    *cache = Some(token);
    Ok(header)
}

fn transport(error: reqwest::Error) -> StoreError {
    StoreError::Unknown(
        if error.is_timeout() {
            "transport error (timeout)"
        } else if error.is_connect() {
            "transport error (connect)"
        } else {
            "transport error"
        }
        .into(),
    )
}

fn classify(status: u16, code: &str) -> StoreError {
    let code: String = code
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(64)
        .collect();
    match status {
        404 if code == "ContainerNotFound" => {
            StoreError::Failed("HTTP 404 ContainerNotFound: the container does not exist".into())
        }
        404 => StoreError::NotFound,
        412 => StoreError::Conflict,
        409 if code == "BlobAlreadyExists" => StoreError::Conflict,
        408 | 429 | 500..=599 => StoreError::Unknown(format!("HTTP {status} {code}")),
        _ => StoreError::Failed(format!("HTTP {status} {code}")),
    }
}

fn failure(response: &Response) -> StoreError {
    let code = response
        .headers()
        .get("x-ms-error-code")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    classify(response.status().as_u16(), code)
}

fn etag(response: &Response) -> Result<String, StoreError> {
    response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .ok_or_else(|| StoreError::Failed("the response has no ETag".into()))
}

pub(in crate::server) fn read_limited(response: Response, max: u64) -> Result<Vec<u8>, StoreError> {
    if response.content_length().is_some_and(|n| n > max) {
        return Err(StoreError::TooLarge);
    }
    let mut bytes = Vec::new();
    response
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| StoreError::Unknown("transport error (body)".into()))?;
    if bytes.len() as u64 > max {
        return Err(StoreError::TooLarge);
    }
    Ok(bytes)
}

fn retry<T>(mut f: impl FnMut() -> Result<T, StoreError>) -> Result<T, StoreError> {
    let mut attempt = 0;
    loop {
        match f() {
            Err(StoreError::Unknown(_)) if attempt + 1 < ATTEMPTS => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(200 << attempt));
            }
            other => return other,
        }
    }
}

/// Decodes the predefined XML entities and numeric character references of
/// one text node; a raw `<` or any other entity is a malformed response.
fn unescape(text: &str) -> Option<String> {
    if text.contains('<') {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let end = tail.find(';')?;
        out.push(match &tail[..end] {
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "amp" => '&',
            entity => {
                let code = match entity.strip_prefix("#x") {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => entity.strip_prefix('#')?.parse().ok()?,
                };
                char::from_u32(code)?
            }
        });
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Blob names and the continuation marker of one List Blobs page. The page
/// must be one `EnumerationResults` document whose `Blobs` element holds only
/// `Blob` entries with exactly one `Name` each, plus a `NextMarker` element;
/// anything else is refused so a truncated or foreign body never reads as a
/// shorter listing.
fn parse_listing(xml: &str) -> Result<(Vec<String>, Option<String>), StoreError> {
    let malformed = || StoreError::Failed("malformed listing response".into());
    let text = xml.trim();
    let start = text.find("<EnumerationResults").ok_or_else(malformed)?;
    let body = text[start..]
        .strip_suffix("</EnumerationResults>")
        .ok_or_else(malformed)?;
    if body.matches("<EnumerationResults").count() != 1 {
        return Err(malformed());
    }
    let blobs = if let Some(at) = body.find("<Blobs>") {
        let after = &body[at + 7..];
        let end = after.find("</Blobs>").ok_or_else(malformed)?;
        if after[end..].contains("<Blobs") {
            return Err(malformed());
        }
        &after[..end]
    } else if body.contains("<Blobs/>") || body.contains("<Blobs />") {
        ""
    } else {
        return Err(malformed());
    };
    let mut names = Vec::new();
    let mut rest = blobs.trim();
    while !rest.is_empty() {
        let inner = rest.strip_prefix("<Blob>").ok_or_else(malformed)?;
        let end = inner.find("</Blob>").ok_or_else(malformed)?;
        let blob = &inner[..end];
        let open = blob.find("<Name>").ok_or_else(malformed)?;
        let after = &blob[open + 6..];
        let close = after.find("</Name>").ok_or_else(malformed)?;
        if after[close..].contains("<Name>") {
            return Err(malformed());
        }
        names.push(unescape(&after[..close]).ok_or_else(malformed)?);
        rest = inner[end + 7..].trim_start();
    }
    let next = if let Some(at) = body.find("<NextMarker>") {
        let after = &body[at + 12..];
        let end = after.find("</NextMarker>").ok_or_else(malformed)?;
        Some(unescape(&after[..end]).ok_or_else(malformed)?)
    } else if body.contains("<NextMarker/>") || body.contains("<NextMarker />") {
        None
    } else {
        return Err(malformed());
    };
    Ok((names, next.filter(|marker| !marker.is_empty())))
}

struct Container {
    http: Client,
    /// `{endpoint}/{container}`.
    base: String,
    credential: Arc<Credential>,
}

impl Container {
    /// The URL of blob `name` (the container itself when empty). Each name
    /// segment is percent-encoded as data, so a literal `%`, `?` or `#` in a
    /// name never addresses another blob.
    fn url(&self, name: &str, query: &[(&str, &str)]) -> Result<Url, StoreError> {
        let invalid = || StoreError::Failed("invalid object name".into());
        let mut url = Url::parse(&self.base).map_err(|_| invalid())?;
        if !name.is_empty() {
            url.path_segments_mut()
                .map_err(|_| invalid())?
                .pop_if_empty()
                .extend(name.split('/'));
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    fn send(
        &self,
        verb: Verb,
        url: Url,
        mut headers: Vec<(&'static str, String)>,
        body: Option<Vec<u8>>,
    ) -> Result<Response, StoreError> {
        headers.push(("x-ms-version", API_VERSION.into()));
        headers.push(("x-ms-date", rfc1123(now_secs())));
        let length = body.as_ref().map_or(0, Vec::len);
        let authorization = self
            .credential
            .authorization(verb.as_str(), &url, &headers, length)?;
        let mut request = self
            .http
            .request(verb, url)
            .header("Authorization", authorization);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        if let Some(body) = body {
            request = request.body(body);
        }
        request.send().map_err(transport)
    }

    fn put_once(
        &self,
        url: Url,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
    ) -> Result<String, StoreError> {
        let response = self.send(Verb::PUT, url, headers, Some(body))?;
        if response.status().is_success() {
            etag(&response)
        } else {
            Err(failure(&response))
        }
    }

    fn delete_with(&self, name: &str, etag: Option<&str>) -> Result<(), StoreError> {
        retry(|| {
            let mut headers = Vec::new();
            if let Some(etag) = etag {
                headers.push(("if-match", etag.to_owned()));
            }
            let response = self.send(Verb::DELETE, self.url(name, &[])?, headers, None)?;
            if response.status().is_success() {
                return Ok(());
            }
            match failure(&response) {
                StoreError::NotFound => Ok(()),
                error => Err(error),
            }
        })
    }
}

fn condition(headers: &mut Vec<(&'static str, String)>, cond: &Cond<'_>) {
    match cond {
        Cond::Create => headers.push(("if-none-match", "*".into())),
        Cond::Match(etag) => headers.push(("if-match", (*etag).to_owned())),
    }
}

impl ObjectStore for Container {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        retry(|| {
            let response = self.send(Verb::GET, self.url(name, &[])?, Vec::new(), None)?;
            if !response.status().is_success() {
                return Err(failure(&response));
            }
            let etag = etag(&response)?;
            Ok(Blob {
                bytes: read_limited(response, max)?,
                etag,
            })
        })
    }

    fn download(&self, name: &str, out: &mut dyn Write, max: u64) -> Result<u64, StoreError> {
        let (length, tag) = retry(|| {
            let response = self.send(Verb::HEAD, self.url(name, &[])?, Vec::new(), None)?;
            if !response.status().is_success() {
                return Err(failure(&response));
            }
            let length = response
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .ok_or_else(|| StoreError::Failed("the response has no length".into()))?;
            Ok((length, etag(&response)?))
        })?;
        if length > max {
            return Err(StoreError::TooLarge);
        }
        let mut offset = 0;
        while offset < length {
            let end = (offset + RANGE).min(length) - 1;
            let want = end - offset + 1;
            let chunk = retry(|| {
                let headers = vec![
                    ("x-ms-range", format!("bytes={offset}-{end}")),
                    ("if-match", tag.clone()),
                ];
                let response = self.send(Verb::GET, self.url(name, &[])?, headers, None)?;
                if !response.status().is_success() {
                    return Err(failure(&response));
                }
                let bytes = read_limited(response, want)?;
                if bytes.len() as u64 != want {
                    return Err(StoreError::Unknown("short range response".into()));
                }
                Ok(bytes)
            })?;
            out.write_all(&chunk)
                .map_err(|e| StoreError::Failed(format!("local write failed: {e}")))?;
            offset = end + 1;
        }
        Ok(length)
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        let mut headers = vec![("x-ms-blob-type", "BlockBlob".to_owned())];
        condition(&mut headers, &cond);
        self.put_once(self.url(name, &[])?, headers, bytes.to_vec())
    }

    fn put_file(&self, name: &str, path: &FilePath, cond: Cond<'_>) -> Result<String, StoreError> {
        let local = |e: std::io::Error| StoreError::Failed(format!("local read failed: {e}"));
        let mut file = std::fs::File::open(path).map_err(local)?;
        let length = file.metadata().map_err(local)?.len();
        if length <= SINGLE_PUT_MAX {
            let mut bytes = Vec::with_capacity(length as usize);
            file.read_to_end(&mut bytes).map_err(local)?;
            return self.put(name, &bytes, cond);
        }
        let blocks = length.div_ceil(BLOCK);
        if blocks > MAX_BLOCKS {
            return Err(StoreError::Failed("the object is too large".into()));
        }
        let mut ids = Vec::with_capacity(blocks as usize);
        for index in 0..blocks {
            let size = BLOCK.min(length - index * BLOCK) as usize;
            let mut chunk = vec![0; size];
            file.read_exact(&mut chunk).map_err(local)?;
            let id = BASE64_STANDARD.encode(format!("{index:08}"));
            // Put Block answers 201 without an ETag; only the final Put Block
            // List commit carries (and must return) one.
            retry(|| {
                let url = self.url(name, &[("comp", "block"), ("blockid", &id)])?;
                let response = self.send(Verb::PUT, url, Vec::new(), Some(chunk.clone()))?;
                if response.status().is_success() {
                    Ok(())
                } else {
                    Err(failure(&response))
                }
            })?;
            ids.push(id);
        }
        let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><BlockList>");
        for id in &ids {
            xml.push_str("<Latest>");
            xml.push_str(id);
            xml.push_str("</Latest>");
        }
        xml.push_str("</BlockList>");
        let mut headers = Vec::new();
        condition(&mut headers, &cond);
        self.put_once(
            self.url(name, &[("comp", "blocklist")])?,
            headers,
            xml.into_bytes(),
        )
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.delete_with(name, None)
    }

    fn delete_if_match(&self, name: &str, etag: &str) -> Result<(), StoreError> {
        validate_delete_etag(etag)?;
        self.delete_with(name, Some(etag))
    }

    fn list_page(
        &self,
        prefix: &str,
        marker: Option<&str>,
        count: usize,
    ) -> Result<ObjectPage, StoreError> {
        if !(1..=OBJECT_PAGE_MAX).contains(&count) {
            return Err(StoreError::Failed("invalid listing page size".into()));
        }
        let count_text = count.to_string();
        let body = retry(|| {
            let mut query = vec![
                ("restype", "container"),
                ("comp", "list"),
                ("prefix", prefix),
                ("maxresults", count_text.as_str()),
            ];
            if let Some(marker) = marker {
                query.push(("marker", marker));
            }
            let response = self.send(Verb::GET, self.url("", &query)?, Vec::new(), None)?;
            if !response.status().is_success() {
                return Err(failure(&response));
            }
            read_limited(response, LIST_BODY_MAX)
        })?;
        let text = String::from_utf8(body)
            .map_err(|_| StoreError::Failed("invalid listing response".into()))?;
        let (names, next_marker) = parse_listing(&text)?;
        if names.len() > count {
            return Err(StoreError::Failed(
                "listing page exceeded its requested size".into(),
            ));
        }
        let mut seen = std::collections::HashSet::new();
        if names.iter().any(|name| !seen.insert(name)) {
            return Err(StoreError::Failed("the listing repeated an object".into()));
        }
        if next_marker
            .as_deref()
            .is_some_and(|next| Some(next) == marker)
        {
            return Err(StoreError::Failed(
                "the listing repeated a continuation marker".into(),
            ));
        }
        Ok(ObjectPage { names, next_marker })
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        let mut names = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut markers = std::collections::HashSet::new();
        let mut marker: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let body = retry(|| {
                let mut query = vec![
                    ("restype", "container"),
                    ("comp", "list"),
                    ("prefix", prefix),
                    ("maxresults", "5000"),
                ];
                if let Some(marker) = &marker {
                    query.push(("marker", marker.as_str()));
                }
                let response = self.send(Verb::GET, self.url("", &query)?, Vec::new(), None)?;
                if !response.status().is_success() {
                    return Err(failure(&response));
                }
                read_limited(response, LIST_BODY_MAX)
            })?;
            let text = String::from_utf8(body)
                .map_err(|_| StoreError::Failed("invalid listing response".into()))?;
            let (page, next) = parse_listing(&text)?;
            for name in page {
                // A name listed twice means the pages overlap: refuse rather
                // than let a destructive caller act on a confused listing.
                if !seen.insert(name.clone()) {
                    return Err(StoreError::Failed("the listing repeated an object".into()));
                }
                names.push(name);
            }
            if names.len() > MAX_LISTED {
                return Err(StoreError::Failed(
                    "too many objects under the prefix".into(),
                ));
            }
            match next {
                Some(next) if !markers.insert(next.clone()) => {
                    return Err(StoreError::Failed(
                        "the listing repeated a continuation marker".into(),
                    ));
                }
                Some(next) => marker = Some(next),
                None => return Ok(names),
            }
        }
        Err(StoreError::Failed("the listing has too many pages".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn dates_use_rfc1123() {
        assert_eq!(rfc1123(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(rfc1123(1_700_000_000), "Tue, 14 Nov 2023 22:13:20 GMT");
        assert_eq!(rfc1123(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
    }

    #[test]
    fn string_to_sign_follows_the_documented_layout() {
        let url = Url::parse(
            "http://127.0.0.1:10000/devstoreaccount1/data?restype=container&comp=list&prefix=p%2Fsets%2F",
        )
        .unwrap();
        let headers = vec![
            ("if-match", "\"0x1\"".to_owned()),
            ("x-ms-version", API_VERSION.to_owned()),
            ("x-ms-date", "Tue, 14 Nov 2023 22:13:20 GMT".to_owned()),
            ("x-ms-blob-type", "BlockBlob".to_owned()),
        ];
        let text = string_to_sign("PUT", &url, &headers, 12, "devstoreaccount1");
        assert_eq!(
            text,
            "PUT\n\n\n12\n\n\n\n\n\"0x1\"\n\n\n\n\
             x-ms-blob-type:BlockBlob\nx-ms-date:Tue, 14 Nov 2023 22:13:20 GMT\nx-ms-version:2021-08-06\n\
             /devstoreaccount1/devstoreaccount1/data\ncomp:list\nprefix:p/sets/\nrestype:container"
        );
        // A zero length is signed as an empty field.
        let empty = string_to_sign("GET", &url, &[], 0, "a");
        assert!(empty.starts_with("GET\n\n\n\n"));
    }

    #[test]
    fn listing_pages_are_parsed_and_unescaped() {
        let xml = "<?xml version=\"1.0\"?><EnumerationResults ContainerName=\"c\"><Prefix>p/</Prefix>\
            <Blobs><Blob><Name>p/a&amp;b&#x25;&#37;</Name><Properties><BlobType>BlockBlob</BlobType></Properties></Blob>\
            <Blob><Name>p/c</Name></Blob></Blobs>\
            <NextMarker>2!8!abc&lt;</NextMarker></EnumerationResults>";
        let (names, next) = parse_listing(xml).unwrap();
        assert_eq!(names, vec!["p/a&b%%", "p/c"]);
        assert_eq!(next.as_deref(), Some("2!8!abc<"));
        let last = "<EnumerationResults><Blobs /><NextMarker /></EnumerationResults>";
        assert_eq!(parse_listing(last).unwrap(), (Vec::new(), None));
        let empty =
            "<EnumerationResults><Blobs></Blobs><NextMarker></NextMarker></EnumerationResults>";
        assert_eq!(parse_listing(empty).unwrap(), (Vec::new(), None));
    }

    #[test]
    fn malformed_listings_are_refused_not_shortened() {
        for xml in [
            // Truncated body.
            "<EnumerationResults><Blobs><Blob><Name>p/a</Name></Blob>",
            // Missing NextMarker: completion cannot be proven.
            "<EnumerationResults><Blobs></Blobs></EnumerationResults>",
            // Not a listing.
            "<Error><Code>x</Code></Error>",
            "",
            // Unbalanced or duplicate Name elements.
            "<EnumerationResults><Blobs><Blob><Name>p/a</Blob></Blobs><NextMarker/></EnumerationResults>",
            "<EnumerationResults><Blobs><Blob><Name>a</Name><Name>b</Name></Blob></Blobs><NextMarker/></EnumerationResults>",
            // Unexpected elements inside Blobs (delimiter prefixes).
            "<EnumerationResults><Blobs><BlobPrefix><Name>p/</Name></BlobPrefix></Blobs><NextMarker/></EnumerationResults>",
            // Unknown entity.
            "<EnumerationResults><Blobs><Blob><Name>a&bogus;</Name></Blob></Blobs><NextMarker/></EnumerationResults>",
            // Two documents.
            "<EnumerationResults><Blobs/><NextMarker/></EnumerationResults><EnumerationResults><Blobs/><NextMarker/></EnumerationResults>",
        ] {
            assert!(parse_listing(xml).is_err(), "{xml}");
        }
    }

    #[test]
    fn statuses_map_to_protocol_outcomes() {
        assert_eq!(classify(404, "BlobNotFound"), StoreError::NotFound);
        assert!(matches!(
            classify(404, "ContainerNotFound"),
            StoreError::Failed(_)
        ));
        assert_eq!(classify(412, "ConditionNotMet"), StoreError::Conflict);
        assert_eq!(classify(409, "BlobAlreadyExists"), StoreError::Conflict);
        assert!(matches!(
            classify(409, "BlobImmutableDueToPolicy"),
            StoreError::Failed(_)
        ));
        assert!(matches!(
            classify(403, "AuthorizationPermissionMismatch"),
            StoreError::Failed(d) if d.contains("AuthorizationPermissionMismatch")
        ));
        for status in [408, 429, 500, 503] {
            assert!(matches!(classify(status, ""), StoreError::Unknown(_)));
        }
        assert!(matches!(
            classify(400, "<script>\nx"),
            StoreError::Failed(d) if d == "HTTP 400 scriptx"
        ));
    }

    #[test]
    fn token_responses_accept_string_or_numeric_expiry() {
        let token = parse_token(br#"{"access_token":"t","expires_on":"1700000600"}"#, 1).unwrap();
        assert_eq!(
            (token.value.as_str(), token.expires_at),
            ("t", 1_700_000_600)
        );
        let token = parse_token(br#"{"access_token":"t","expires_in":3599}"#, 100).unwrap();
        assert_eq!(token.expires_at, 3699);
        assert!(parse_token(br#"{"access_token":""}"#, 1).is_err());
        assert!(parse_token(b"not json", 1).is_err());
    }

    #[test]
    fn token_responses_without_a_usable_expiry_fail_closed() {
        for body in [
            r#"{"access_token":"t"}"#,
            r#"{"access_token":"t","expires_on":"soon"}"#,
            r#"{"access_token":"t","expires_in":-5}"#,
            r#"{"access_token":"t","expires_on":50}"#,
        ] {
            assert!(parse_token(body.as_bytes(), 100).is_err(), "{body}");
        }
    }

    fn container(base: &str) -> Container {
        Container {
            http: client(true).unwrap(),
            base: base.into(),
            credential: Arc::new(Credential::SharedKey {
                account: "devstoreaccount1".into(),
                key: vec![7; 32],
            }),
        }
    }

    #[test]
    fn blob_names_are_encoded_as_data_segments() {
        let c = container("http://127.0.0.1:9/devstoreaccount1/data");
        let url = c.url("p/percent%25name", &[]).unwrap();
        assert_eq!(url.path(), "/devstoreaccount1/data/p/percent%2525name");
        let url = c.url("p/a b?c#d%", &[("comp", "block")]).unwrap();
        assert_eq!(url.path(), "/devstoreaccount1/data/p/a%20b%3Fc%23d%25");
        assert_eq!(url.query(), Some("comp=block"));
        assert_eq!(url.fragment(), None);
        let url = c.url("", &[("restype", "container")]).unwrap();
        assert_eq!(url.path(), "/devstoreaccount1/data");
    }

    /// Answers `responses.len()` HTTP requests, one per connection, reading
    /// each request body; returns the request heads it received.
    fn serve(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut heads = Vec::new();
            for response in responses {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    head.push_str(&line);
                }
                let length = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<u64>().unwrap())
                    })
                    .unwrap_or(0);
                std::io::copy(&mut (&mut reader).take(length), &mut std::io::sink()).unwrap();
                let mut stream = stream;
                stream.write_all(response.as_bytes()).unwrap();
                heads.push(head);
            }
            heads
        });
        (address, handle)
    }

    #[test]
    fn list_page_passes_opaque_marker_and_requested_size() {
        let body = "<EnumerationResults><Blobs><Blob><Name>p/a</Name></Blob></Blobs>\
            <NextMarker>next!marker&amp;</NextMarker></EnumerationResults>";
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let (address, handle) = serve(vec![response]);
        let c = container(&format!("{address}/devstoreaccount1/data"));
        let page = c.list_page("p/", Some("opaque!marker&"), 1).unwrap();
        assert_eq!(page.names, ["p/a"]);
        assert_eq!(page.next_marker.as_deref(), Some("next!marker&"));

        let head = handle.join().unwrap().remove(0);
        let path = head
            .lines()
            .next()
            .unwrap()
            .strip_prefix("GET ")
            .unwrap()
            .split_once(' ')
            .unwrap()
            .0;
        let url = Url::parse(&format!("http://example{path}")).unwrap();
        let query: std::collections::HashMap<String, String> =
            url.query_pairs().into_owned().collect();
        assert_eq!(
            query.get("marker").map(String::as_str),
            Some("opaque!marker&")
        );
        assert_eq!(query.get("maxresults").map(String::as_str), Some("1"));
    }

    fn created(etag: Option<&str>) -> String {
        let etag = etag.map_or(String::new(), |e| format!("etag: {e}\r\n"));
        format!("HTTP/1.1 201 Created\r\n{etag}content-length: 0\r\nconnection: close\r\n\r\n")
    }

    fn delete_response(status: &str, code: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nx-ms-error-code: {code}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        )
    }

    #[test]
    fn unsupported_conditional_delete_never_calls_other_store_operations() {
        struct Unsupported;
        impl ObjectStore for Unsupported {
            fn get(&self, _: &str, _: u64) -> Result<Blob, StoreError> {
                panic!("unexpected get")
            }
            fn download(&self, _: &str, _: &mut dyn Write, _: u64) -> Result<u64, StoreError> {
                panic!("unexpected download")
            }
            fn put(&self, _: &str, _: &[u8], _: Cond<'_>) -> Result<String, StoreError> {
                panic!("unexpected put")
            }
            fn put_file(&self, _: &str, _: &FilePath, _: Cond<'_>) -> Result<String, StoreError> {
                panic!("unexpected put_file")
            }
            fn delete(&self, _: &str) -> Result<(), StoreError> {
                panic!("unexpected unconditional delete")
            }
            fn list(&self, _: &str) -> Result<Vec<String>, StoreError> {
                panic!("unexpected list")
            }
        }
        for etag in ["\"0x1\"", "*", ""] {
            assert_eq!(
                Unsupported.delete_if_match("pin", etag),
                Err(StoreError::Failed(
                    "conditional deletion is not supported by this store".into()
                ))
            );
        }
    }

    #[test]
    fn conditional_delete_sends_one_verbatim_signed_match() {
        for etag in ["\"0x8D123ABC\"", "0x8D123ABC", "\"uuid-revision\""] {
            let (address, handle) = serve(vec![delete_response("202 Accepted", "")]);
            let c = container(&format!("{address}/devstoreaccount1/data"));
            c.delete_if_match("p/reader-pins/a b%?.json", etag).unwrap();
            let head = handle.join().unwrap().remove(0);
            assert!(head.starts_with(
                "DELETE /devstoreaccount1/data/p/reader-pins/a%20b%25%3F.json HTTP/1.1\r\n"
            ));
            let headers: Vec<(&str, String)> = head
                .lines()
                .skip(1)
                .map(|line| {
                    let (name, value) = line.split_once(':').unwrap();
                    (name, value.trim().to_owned())
                })
                .collect();
            let matches: Vec<_> = headers
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case("if-match"))
                .collect();
            assert_eq!(matches.len(), 1);
            assert_eq!(matches[0].1, etag);
            assert!(!headers.iter().any(|(name, _)| {
                name.eq_ignore_ascii_case("if-none-match")
                    || name.eq_ignore_ascii_case("content-length")
            }));
            let url = c.url("p/reader-pins/a b%?.json", &[]).unwrap();
            let expected = c
                .credential
                .authorization("DELETE", &url, &headers, 0)
                .unwrap();
            assert_eq!(
                headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
                    .unwrap()
                    .1,
                expected
            );
        }
    }

    #[test]
    fn conditional_delete_refuses_invalid_etags_before_transport() {
        let c = container("http://127.0.0.1:9/devstoreaccount1/data");
        let memory = fake::Memory::default();
        memory.set_raw("pin", b"original");
        for etag in [
            "",
            " ",
            "*",
            "\"*\"",
            "\"\"",
            "W/\"0x1\"",
            "W/0x1",
            "\"0x1\", \"0x2\"",
            "0x1,0x2",
            "\"0x1",
            "0x1\"",
            " 0x1",
            "0x1 ",
            "\"has space\"",
            "0x1\r\nif-match: *",
            "\"back\\slash\"",
            "\"non-ascii-\u{e9}\"",
        ] {
            assert!(
                matches!(c.delete_if_match("pin", etag), Err(StoreError::Failed(_))),
                "{etag:?}"
            );
            assert!(
                matches!(
                    memory.delete_if_match("pin", etag),
                    Err(StoreError::Failed(_))
                ),
                "{etag:?}"
            );
            assert_eq!(memory.raw("pin").as_deref(), Some(b"original".as_slice()));
        }
    }

    #[test]
    fn conditional_delete_maps_stale_missing_and_container_failures() {
        for (status, code, expected) in [
            (
                "412 Precondition Failed",
                "ConditionNotMet",
                Err(StoreError::Conflict),
            ),
            ("404 Not Found", "BlobNotFound", Ok(())),
            (
                "404 Not Found",
                "ContainerNotFound",
                Err(StoreError::Failed(
                    "HTTP 404 ContainerNotFound: the container does not exist".into(),
                )),
            ),
        ] {
            let (address, handle) = serve(vec![delete_response(status, code)]);
            let c = container(&format!("{address}/devstoreaccount1/data"));
            assert_eq!(c.delete_if_match("pin", "\"old\""), expected);
            assert_eq!(handle.join().unwrap().len(), 1);
        }
    }

    #[test]
    fn conditional_delete_retries_only_with_the_original_match() {
        let (address, handle) = serve(vec![
            delete_response("503 Service Unavailable", "ServerBusy"),
            delete_response("412 Precondition Failed", "ConditionNotMet"),
        ]);
        let c = container(&format!("{address}/devstoreaccount1/data"));
        assert_eq!(
            c.delete_if_match("pin", "\"old\""),
            Err(StoreError::Conflict)
        );
        let heads = handle.join().unwrap();
        assert_eq!(heads.len(), 2);
        for head in heads {
            assert_eq!(
                head.lines()
                    .filter(|line| *line == "if-match: \"old\"")
                    .count(),
                1
            );
        }
    }

    #[test]
    fn conditional_delete_keeps_unconfirmed_outcomes_explicit() {
        let (address, handle) = serve(vec![
            delete_response("503 Service Unavailable", "ServerBusy");
            ATTEMPTS as usize
        ]);
        let c = container(&format!("{address}/devstoreaccount1/data"));
        assert_eq!(
            c.delete_if_match("pin", "\"old\""),
            Err(StoreError::Unknown("HTTP 503 ServerBusy".into()))
        );
        assert_eq!(handle.join().unwrap().len(), ATTEMPTS as usize);
        let c = container("http://127.0.0.1:9/devstoreaccount1/data");
        assert!(matches!(
            c.delete_if_match("pin", "\"old\""),
            Err(StoreError::Unknown(_))
        ));
    }

    #[test]
    fn unconditional_delete_still_sends_no_match_and_accepts_missing() {
        let (address, handle) = serve(vec![
            delete_response("202 Accepted", ""),
            delete_response("404 Not Found", "BlobNotFound"),
        ]);
        let c = container(&format!("{address}/devstoreaccount1/data"));
        c.delete("pin").unwrap();
        c.delete("pin").unwrap();
        for head in handle.join().unwrap() {
            assert!(head.starts_with("DELETE "));
            assert!(!head.to_ascii_lowercase().contains("if-match"));
        }
    }

    #[test]
    fn memory_conditional_delete_retains_a_replacement_from_the_delete_hook() {
        let memory = Arc::new(fake::Memory::default());
        let old = memory.put("pin", b"original", Cond::Create).unwrap();
        let replacement = memory.clone();
        memory.hook(fake::Op::Delete, "pin", move || {
            replacement.set_raw("pin", b"replacement");
        });
        assert_eq!(
            memory.delete_if_match("pin", &old),
            Err(StoreError::Conflict)
        );
        let current = memory.get("pin", 100).unwrap();
        assert_eq!(current.bytes, b"replacement");
        assert_ne!(current.etag, old);
        memory.delete_if_match("pin", &current.etag).unwrap();
        assert!(memory.raw("pin").is_none());
        memory.delete_if_match("pin", &current.etag).unwrap();
    }

    #[test]
    fn memory_conditional_delete_honors_delete_faults() {
        for fault in [fake::Fault::Before, fake::Fault::Refuse, fake::Fault::After] {
            let memory = fake::Memory::default();
            let etag = memory.put("pin", b"original", Cond::Create).unwrap();
            memory.fault(fake::Op::Delete, "pin", fault, 0, 1);
            let result = memory.delete_if_match("pin", &etag);
            if fault == fake::Fault::Refuse {
                assert!(matches!(result, Err(StoreError::Failed(_))));
            } else {
                assert!(matches!(result, Err(StoreError::Unknown(_))));
            }
            assert_eq!(memory.raw("pin").is_none(), fault == fake::Fault::After);
        }
    }

    #[test]
    fn scoped_conditional_delete_checks_write_permission_before_forwarding() {
        let memory = Arc::new(fake::Memory::default());
        let etag = memory.put("pin", b"original", Cond::Create).unwrap();
        let mut scoped = fake::Scoped {
            inner: memory.clone(),
            writable: None,
        };
        memory.fault(fake::Op::Delete, "pin", fake::Fault::Refuse, 0, 1);
        assert!(matches!(
            scoped.delete_if_match("pin", &etag),
            Err(StoreError::Failed(detail)) if detail == "write denied: pin"
        ));
        scoped.writable = Some("pin".into());
        assert!(matches!(
            scoped.delete_if_match("pin", &etag),
            Err(StoreError::Failed(detail)) if detail == "injected refusal"
        ));
        assert!(memory.raw("pin").is_some());
        scoped.delete_if_match("pin", &etag).unwrap();
        assert!(memory.raw("pin").is_none());
    }

    #[test]
    fn staged_blocks_need_no_etag_but_the_block_list_commit_does() {
        // Put Block answers 201 without an ETag (as Azure does); the upload
        // still commits, returning the Put Block List ETag.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large");
        std::fs::write(&path, vec![5u8; SINGLE_PUT_MAX as usize + 1]).unwrap();
        let (address, handle) = serve(vec![created(None), created(Some("\"0xC0MMIT\""))]);
        let c = container(&format!("{address}/devstoreaccount1/data"));
        let etag = c.put_file("p/objects/db", &path, Cond::Create).unwrap();
        assert_eq!(etag, "\"0xC0MMIT\"");
        let heads = handle.join().unwrap();
        assert!(
            heads[0].starts_with("PUT /devstoreaccount1/data/p/objects/db?comp=block&blockid=")
        );
        assert!(!heads[0].to_ascii_lowercase().contains("if-none-match"));
        assert!(heads[1].starts_with("PUT /devstoreaccount1/data/p/objects/db?comp=blocklist"));
        assert!(heads[1].to_ascii_lowercase().contains("if-none-match: *"));
        // A commit without an ETag stays a failure.
        let (address, handle) = serve(vec![created(None), created(None)]);
        let c = container(&format!("{address}/devstoreaccount1/data"));
        assert!(c.put_file("p/objects/db", &path, Cond::Create).is_err());
        handle.join().unwrap();
    }

    fn target(auth: AuthMode) -> Target {
        Target {
            account: "devstoreaccount1".into(),
            container: "vlite-data".into(),
            coordination_container: Some("vlite-coord".into()),
            prefix: "p/".into(),
            endpoint: Some("http://127.0.0.1:9/devstoreaccount1".into()),
            auth,
            client_id: None,
        }
    }

    #[test]
    fn credentials_must_match_the_auth_mode() {
        let err = connect_with(
            &target(AuthMode::EmulatorSharedKey),
            None,
            IdentitySource::Imds,
        )
        .err()
        .unwrap();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        let err = connect_with(
            &target(AuthMode::ManagedIdentity),
            Some(vec![1]),
            IdentitySource::Imds,
        )
        .err()
        .unwrap();
        assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        std::fs::write(&path, "  AQID\n").unwrap();
        assert_eq!(read_shared_key(&path).unwrap(), vec![1, 2, 3]);
        std::fs::write(&path, "not base64!").unwrap();
        assert!(read_shared_key(&path).is_err());
    }

    /// One-shot HTTP responder; returns the request head it received.
    fn serve_once(response: String) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            let mut stream = stream;
            stream.write_all(response.as_bytes()).unwrap();
            head
        });
        (address, handle)
    }

    #[test]
    fn platform_managed_identity_tokens_are_requested_and_cached() {
        let body = r#"{"access_token":"tok123","expires_on":"99999999999"}"#;
        let (address, handle) = serve_once(format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        ));
        let credential = Credential::Managed {
            source: IdentitySource::Platform {
                endpoint: format!("{address}/msi/token"),
                header: "hdr-secret".into(),
            },
            client_id: Some("01234567-89ab-cdef-0123-456789abcdef".into()),
            http: client(true).unwrap(),
            cache: Mutex::new(None),
        };
        let url = Url::parse("https://a.blob.core.windows.net/c/b").unwrap();
        let auth = credential.authorization("GET", &url, &[], 0).unwrap();
        assert_eq!(auth, "Bearer tok123");
        let head = handle.join().unwrap().to_ascii_lowercase();
        assert!(
            head.starts_with("get /msi/token?api-version=2019-08-01"),
            "{head}"
        );
        assert!(
            head.contains("resource=https%3a%2f%2fstorage.azure.com%2f"),
            "{head}"
        );
        assert!(head.contains("client_id=01234567-89ab-cdef-0123-456789abcdef"));
        assert!(head.contains("x-identity-header: hdr-secret"));
        // Cached: no second request (the responder has exited).
        assert_eq!(
            credential.authorization("GET", &url, &[], 0).unwrap(),
            "Bearer tok123"
        );
    }

    const CLAIM_ID: &str = "abcdef00-0000-0000-0000-000000000001";

    fn claims_token(payload: &[u8]) -> String {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        format!(
            "Bearer header.{}.signature",
            URL_SAFE_NO_PAD.encode(payload)
        )
    }

    fn valid_claims() -> Value {
        serde_json::json!({"tid": CLAIM_ID, "oid": CLAIM_ID, "appid": CLAIM_ID})
    }

    fn claims_refused(header: &str, client_id: Option<&str>, check: &str) {
        let error = claims_from_bearer(header, client_id).unwrap_err();
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "qualification_missing");
        assert!(
            error
                .message
                .starts_with("DD-009 D9 v1 managed_identity_claims: ")
        );
        assert!(error.message.contains(check), "{}", error.message);
        assert!(!error.message.contains(CLAIM_ID));
        assert!(!error.message.contains("sensitive"));
    }

    #[test]
    fn d9_claims_refuse_malformed_jwt_and_payload() {
        for header in [
            "",
            "Basic sensitive",
            "Bearer one",
            "Bearer one.two",
            "Bearer one.two.three.four",
        ] {
            claims_refused(header, None, "token shape");
        }
        claims_refused("Bearer h.!.s", None, "token base64");
        claims_refused("Bearer h.e30=.s", None, "token base64");
        claims_refused(
            &format!("Bearer h.{}.s", "a".repeat(16 * 1024 + 1)),
            None,
            "token claims size",
        );
        claims_refused(
            &claims_token(b"sensitive-not-json"),
            None,
            "token claims object",
        );
        for payload in [b"[]".as_slice(), b"null", b"true", b"\"text\""] {
            claims_refused(&claims_token(payload), None, "token claims object");
        }
    }

    #[test]
    fn d9_claims_require_uuid_tid_oid_and_selected_client_claim() {
        for field in ["tid", "oid", "appid"] {
            for invalid in [
                None,
                Some(serde_json::json!("sensitive-not-a-uuid")),
                Some(serde_json::json!(42)),
                Some(serde_json::json!(null)),
                Some(serde_json::json!("abcdef00_0000-0000-0000-000000000001")),
            ] {
                let mut payload = valid_claims();
                if let Some(invalid) = invalid {
                    payload[field] = invalid;
                } else {
                    payload.as_object_mut().unwrap().remove(field);
                }
                claims_refused(
                    &claims_token(&serde_json::to_vec(&payload).unwrap()),
                    None,
                    if field == "appid" {
                        "client ID claim"
                    } else {
                        field
                    },
                );
            }
        }
        let mut payload = valid_claims();
        payload.as_object_mut().unwrap().remove("appid");
        for invalid in [
            serde_json::json!("invalid"),
            serde_json::json!(null),
            serde_json::json!(1),
        ] {
            payload["azp"] = invalid;
            claims_refused(
                &claims_token(&serde_json::to_vec(&payload).unwrap()),
                None,
                "client ID claim",
            );
        }
    }

    #[test]
    fn d9_claims_appid_presence_never_falls_back_to_azp() {
        for invalid in [
            serde_json::json!("invalid"),
            serde_json::json!(null),
            serde_json::json!(7),
        ] {
            let mut payload = valid_claims();
            payload["appid"] = invalid;
            payload["azp"] = serde_json::json!(CLAIM_ID);
            claims_refused(
                &claims_token(&serde_json::to_vec(&payload).unwrap()),
                None,
                "client ID claim",
            );
        }
    }

    #[test]
    fn d9_claims_normalize_v1_and_v2_and_enforce_selected_client_id() {
        for v2 in [false, true] {
            let mut payload = serde_json::json!({
                "tid": CLAIM_ID.to_ascii_uppercase(), "oid": CLAIM_ID.to_ascii_uppercase(),
                "azp": "00000000-0000-0000-0000-000000000002",
                "appid": CLAIM_ID.to_ascii_uppercase(),
            });
            if v2 {
                payload.as_object_mut().unwrap().remove("appid");
                payload["azp"] = serde_json::json!(CLAIM_ID.to_ascii_uppercase());
            }
            let token = claims_token(&serde_json::to_vec(&payload).unwrap());
            let expected = ManagedIdentityClaims {
                directory_id: CLAIM_ID.into(),
                object_id: CLAIM_ID.into(),
                client_id: CLAIM_ID.into(),
            };
            assert_eq!(claims_from_bearer(&token, None).unwrap(), expected);
            assert_eq!(
                claims_from_bearer(&token, Some(&CLAIM_ID.to_ascii_uppercase())).unwrap(),
                expected
            );
            claims_refused(
                &token,
                Some("00000000-0000-0000-0000-000000000002"),
                "client ID mismatch",
            );
        }
    }

    #[test]
    fn d9_claims_shared_key_never_authenticates_acceptor() {
        let error =
            managed_identity_claims(&target(AuthMode::EmulatorSharedKey), IdentitySource::Imds)
                .unwrap_err();
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "qualification_missing");
        assert!(
            error
                .message
                .contains("managed identity authentication required")
        );
    }

    #[test]
    fn d9_claims_use_storage_audience_and_target_identity_endpoint() {
        let token = claims_token(&serde_json::to_vec(&valid_claims()).unwrap());
        let body = serde_json::json!({
            "access_token": token.strip_prefix("Bearer ").unwrap(), "expires_on": "99999999999"
        })
        .to_string();
        let (address, handle) = serve_once(format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        ));
        let mut target = target(AuthMode::ManagedIdentity);
        target.client_id = Some(CLAIM_ID.into());
        let observed = managed_identity_claims(
            &target,
            IdentitySource::Platform {
                endpoint: format!("{address}/msi/token"),
                header: "hdr-secret".into(),
            },
        )
        .unwrap();
        assert_eq!(
            observed,
            ManagedIdentityClaims {
                directory_id: CLAIM_ID.into(),
                object_id: CLAIM_ID.into(),
                client_id: CLAIM_ID.into(),
            }
        );
        let head = handle.join().unwrap().to_ascii_lowercase();
        assert!(head.starts_with("get /msi/token?api-version=2019-08-01"));
        assert!(head.contains("resource=https%3a%2f%2fstorage.azure.com%2f"));
        assert!(head.contains(&format!("client_id={CLAIM_ID}")));
        assert!(head.contains("x-identity-header: hdr-secret"));
    }

    #[test]
    fn management_tokens_have_their_own_audience_and_cache() {
        let token = |value: &str| {
            let body = format!(r#"{{"access_token":"{value}","expires_on":"99999999999"}}"#);
            format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
        };
        let (address, handle) = serve(vec![token("tok-storage"), token("tok-arm")]);
        let source = || IdentitySource::Platform {
            endpoint: format!("{address}/msi/token"),
            header: "hdr-secret".into(),
        };
        let storage = Credential::Managed {
            source: source(),
            client_id: None,
            http: client(true).unwrap(),
            cache: Mutex::new(None),
        };
        let url = Url::parse("https://a.blob.core.windows.net/c/b").unwrap();
        assert_eq!(
            storage.authorization("GET", &url, &[], 0).unwrap(),
            "Bearer tok-storage"
        );
        // A cached storage token is never offered to Resource Manager.
        let management = ManagementCredential::new(
            source(),
            Some("01234567-89ab-cdef-0123-456789abcdef".into()),
        )
        .unwrap();
        assert_eq!(management.authorization().unwrap(), "Bearer tok-arm");
        let heads: Vec<String> = handle
            .join()
            .unwrap()
            .iter()
            .map(|head| head.to_ascii_lowercase())
            .collect();
        assert!(
            heads[0].contains("resource=https%3a%2f%2fstorage.azure.com%2f"),
            "{}",
            heads[0]
        );
        assert!(
            heads[1].starts_with("get /msi/token?api-version=2019-08-01"),
            "{}",
            heads[1]
        );
        assert!(
            heads[1].contains("resource=https%3a%2f%2fmanagement.azure.com%2f"),
            "{}",
            heads[1]
        );
        assert!(heads[1].contains("client_id=01234567-89ab-cdef-0123-456789abcdef"));
        assert!(heads[1].contains("x-identity-header: hdr-secret"));
        // Each token is cached for its own audience (the responder exited).
        assert_eq!(management.authorization().unwrap(), "Bearer tok-arm");
        assert_eq!(
            storage.authorization("GET", &url, &[], 0).unwrap(),
            "Bearer tok-storage"
        );
    }

    #[test]
    fn unreachable_endpoints_are_unknown_not_failed() {
        let sets = connect_with(
            &target(AuthMode::EmulatorSharedKey),
            Some(vec![7; 32]),
            IdentitySource::Imds,
        )
        .unwrap();
        let err = sets.owner().err().unwrap();
        assert_eq!(err.code, "cloud_store_unavailable");
    }

    /// Object-level boundaries against a local Azurite emulator: single-put
    /// and staged-block uploads around 4 MiB, multi-block read-back, a
    /// create-only commit conflict, and literal `%` names. Emulator evidence
    /// only; the end-to-end set flow is `tests/cloud_backup_azurite.rs`.
    #[test]
    #[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
    fn azurite_object_boundaries_and_literal_names() {
        const KEY: &str = "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";
        let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").unwrap();
        let endpoint = endpoint.trim_end_matches('/');
        assert!(endpoint.starts_with("http://127.0.0.1:"), "loopback only");
        let name = format!("vlite-objects-{:x}", now_secs());
        let c = Container {
            http: client(true).unwrap(),
            base: format!("{endpoint}/{name}"),
            credential: Arc::new(Credential::SharedKey {
                account: "devstoreaccount1".into(),
                key: BASE64_STANDARD.decode(KEY).unwrap(),
            }),
        };
        let created = c
            .send(
                Verb::PUT,
                c.url("", &[("restype", "container")]).unwrap(),
                Vec::new(),
                None,
            )
            .unwrap();
        assert_eq!(created.status().as_u16(), 201);
        let dir = tempfile::tempdir().unwrap();
        for (i, size) in [SINGLE_PUT_MAX, SINGLE_PUT_MAX + 1, 2 * BLOCK + 3]
            .into_iter()
            .enumerate()
        {
            let bytes: Vec<u8> = (0..size).map(|n| (n * 31 + i as u64) as u8).collect();
            let path = dir.path().join(format!("f{i}"));
            std::fs::write(&path, &bytes).unwrap();
            let key = format!("p/objects/{size}");
            assert!(!c.put_file(&key, &path, Cond::Create).unwrap().is_empty());
            let mut back = Vec::new();
            assert_eq!(c.download(&key, &mut back, size).unwrap(), size);
            assert_eq!(Sha256::digest(&back), Sha256::digest(&bytes), "{size}");
            assert_eq!(
                c.put_file(&key, &path, Cond::Create).err(),
                Some(StoreError::Conflict),
                "{size}"
            );
        }
        c.put("p/percent%25name", b"escaped", Cond::Create).unwrap();
        c.put("p/literal%name", b"literal", Cond::Create).unwrap();
        assert_eq!(c.get("p/percent%25name", 64).unwrap().bytes, b"escaped");
        assert_eq!(c.get("p/literal%name", 64).unwrap().bytes, b"literal");
        let mut names = c.list("p/").unwrap();
        names.sort();
        assert!(names.contains(&"p/percent%25name".to_owned()), "{names:?}");
        assert!(names.contains(&"p/literal%name".to_owned()), "{names:?}");
        assert_eq!(names.len(), 5, "{names:?}");
        let deleted = c
            .send(
                Verb::DELETE,
                c.url("", &[("restype", "container")]).unwrap(),
                Vec::new(),
                None,
            )
            .unwrap();
        assert!(deleted.status().is_success());
    }
}
