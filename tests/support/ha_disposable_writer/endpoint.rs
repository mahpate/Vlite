//! The emulator gate: the selected tests refuse, never skip, unless the
//! environment names a loopback Azurite Blob endpoint for the development
//! account and, if any key is given, the published development key.

use super::{HarnessError, HarnessResult, Kind};
use base64::Engine as _;
use std::ffi::OsString;
use std::fmt;
use std::net::{IpAddr, SocketAddr};

pub const ACCOUNT: &str = "devstoreaccount1";
pub const ENDPOINT_VAR: &str = "VLITE_AZURITE_BLOB_ENDPOINT";
pub const KEY_VAR: &str = "VLITE_AZURITE_ACCOUNT_KEY";
/// Azurite's published development key, not a credential.
pub const DEVELOPMENT_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";

/// A gate-approved emulator: a loopback path-style endpoint and its key.
#[derive(Clone)]
pub struct Emulator {
    endpoint: String,
    address: SocketAddr,
    key: Vec<u8>,
}

impl Emulator {
    /// `http://<loopback>:<port>/devstoreaccount1`.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn key(&self) -> &[u8] {
        &self.key
    }

    pub fn key_text(&self) -> &'static str {
        DEVELOPMENT_KEY
    }
}

impl fmt::Debug for Emulator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Emulator")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

fn refuse(message: impl fmt::Display) -> HarnessError {
    HarnessError::new(Kind::Gate, format!("S7 emulator gate: {message}"))
}

/// Reads exactly `VLITE_AZURITE_BLOB_ENDPOINT` and `VLITE_AZURITE_ACCOUNT_KEY`
/// through `lookup`, and nothing else: no cloud credential is ever loaded.
pub fn gate(lookup: &mut dyn FnMut(&'static str) -> Option<OsString>) -> HarnessResult<Emulator> {
    let Some(endpoint) = lookup(ENDPOINT_VAR) else {
        return Err(refuse(format!(
            "{ENDPOINT_VAR} is required: these ignored tests need a loopback Azurite Blob \
             endpoint such as http://127.0.0.1:10000/{ACCOUNT}; refusing instead of skipping a \
             selected test"
        )));
    };
    let endpoint = endpoint
        .into_string()
        .map_err(|_| refuse(format!("{ENDPOINT_VAR} is not valid UTF-8")))?;
    let (endpoint, address) = parse_endpoint(endpoint.trim())?;
    if let Some(key) = lookup(KEY_VAR)
        && key.to_str().map(str::trim) != Some(DEVELOPMENT_KEY)
    {
        return Err(refuse(format!(
            "{KEY_VAR} must be unset or Azurite's published development key; the S7 harness \
             never signs with another key (the value is not echoed)"
        )));
    }
    let key = base64::engine::general_purpose::STANDARD
        .decode(DEVELOPMENT_KEY)
        .map_err(|error| refuse(format!("the development key does not decode: {error}")))?;
    Ok(Emulator {
        endpoint,
        address,
        key,
    })
}

pub fn gate_from_env() -> HarnessResult<Emulator> {
    gate(&mut |name| std::env::var_os(name))
}

/// Accepts only `http://<loopback IP literal>[:<port>]/devstoreaccount1[/]`.
fn parse_endpoint(text: &str) -> HarnessResult<(String, SocketAddr)> {
    if text.is_empty() {
        return Err(refuse(format!("{ENDPOINT_VAR} is empty")));
    }
    let Some(rest) = text.strip_prefix("http://") else {
        return Err(refuse(format!(
            "{ENDPOINT_VAR} must be a plain http:// loopback Azurite endpoint"
        )));
    };
    if text.contains(['?', '#']) {
        return Err(refuse(format!(
            "{ENDPOINT_VAR} must not carry a query or a fragment"
        )));
    }
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let Some((authority, account)) = rest.split_once('/') else {
        return Err(refuse(format!(
            "{ENDPOINT_VAR} must name the {ACCOUNT} account path \
             (http://127.0.0.1:<port>/{ACCOUNT})"
        )));
    };
    if authority.contains('@') {
        return Err(refuse(format!(
            "{ENDPOINT_VAR} must not carry user information"
        )));
    }
    if account != ACCOUNT {
        return Err(refuse(format!(
            "{ENDPOINT_VAR} must use the emulator development account {ACCOUNT}"
        )));
    }
    let address = parse_authority(authority).ok_or_else(|| {
        refuse(format!(
            "{ENDPOINT_VAR} must use a loopback IP literal host with an optional port"
        ))
    })?;
    if !address.ip().is_loopback() {
        return Err(refuse(format!(
            "{ENDPOINT_VAR} must be loopback (127.0.0.0/8 or [::1]); refusing a non-loopback \
             endpoint"
        )));
    }
    if address.port() == 0 {
        return Err(refuse(format!("{ENDPOINT_VAR} names port 0")));
    }
    Ok((format!("http://{address}/{ACCOUNT}"), address))
}

fn parse_authority(authority: &str) -> Option<SocketAddr> {
    if let Ok(address) = authority.parse::<SocketAddr>() {
        return Some(address);
    }
    let host = authority
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(authority);
    host.parse::<IpAddr>()
        .ok()
        .map(|ip| SocketAddr::new(ip, 80))
}
