//! DD-009 E7 lane I, CR-I8-2: the staged run's successor route, decoded
//! strictly and checked (checks 1-3 and the URL rules) before the staged
//! claim and again once claimed (`suffix_context::check_route`).

use crate::server::{ApiError, control_state};
use axum::http::StatusCode;

/// CR-I8-2 addition 1: the route's bytes are bounded at 16 KiB.
pub(super) const MAX_ROUTE_BYTES: usize = 16 * 1024;

/// Decodes `bytes` as a `control_state::Route`, strictly. `source` names
/// where the bytes came from (`--successor-route-file`, or the request's
/// `successor_route`) and is the only input text an error may contain.
pub(super) fn decode(bytes: &[u8], source: &str) -> Result<control_state::Route, ApiError> {
    if bytes.len() > MAX_ROUTE_BYTES {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invocation_file_invalid",
            format!("{source}: route exceeds the 16 KiB bound"),
        ));
    }
    serde_json::from_slice(bytes).map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invocation_file_invalid",
            format!("{source}: invalid route JSON"),
        )
    })
}

/// CR-I8-2 addition 1: reads the file `path` that the flag `flag` names,
/// once, taking at most one byte more than [`MAX_ROUTE_BYTES`], and
/// [`decode`]s it. A file that cannot be read is 400
/// `invocation_file_invalid`, naming the flag only.
pub(super) fn read(path: &std::path::Path, flag: &str) -> Result<control_state::Route, ApiError> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take(MAX_ROUTE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "invocation_file_invalid",
                format!("{flag}: the file could not be read"),
            )
        })?;
    decode(&bytes, flag)
}

/// The slot's anchored predecessor of a routed tenant.
pub(super) struct Predecessor<'a> {
    /// The control state's route record for the tenant.
    pub route: &'a control_state::Route,
    /// The slot's `expected_route`: `control_state::route_digest` of the
    /// route the transfer expects.
    pub expected_route: &'a str,
}

/// What CR-I8-2's checks compare the route with.
pub(super) struct Expected<'a> {
    /// The campaign binding's `scope.tenant_id`.
    pub tenant: &'a str,
    /// T's landed epoch, E+1.
    pub landed_epoch: u64,
    /// The authority record's `lineage`, 16 lower-case hex digits.
    pub lineage: &'a str,
    /// The transfer target's `app_resource_id`.
    pub app_resource_id: &'a str,
    /// The disposable-v1 profile's memory-binding generation. The caller
    /// feeds this one value to both this check and the admission adapter
    /// (addition 3). Do not hard-code it.
    pub binding_generation: u64,
    /// `Some` for a routed tenant (the slot's `expected_route` is `Some`);
    /// `None` for an unrouted tenant (a bootstrap).
    pub predecessor: Option<Predecessor<'a>>,
}

/// 409 `invocation_binding_mismatch`: the route fails `check`, which names
/// the check and never a value.
pub(super) fn mismatch(check: &'static str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "invocation_binding_mismatch",
        format!("DD-009 E7 (CR-I8-2): the successor route fails {check}"),
    )
}

/// CR-I8-2's checks 1-3: `Ok` only if all hold.
pub(super) fn check(route: &control_state::Route, expected: &Expected<'_>) -> Result<(), ApiError> {
    if route.tenant != expected.tenant {
        return Err(mismatch("check 1 (tenant)"));
    }
    if route.kind != control_state::Kind::Dedicated {
        return Err(mismatch("check 1 (kind)"));
    }
    if route.reader.is_some() {
        return Err(mismatch("check 1 (reader)"));
    }
    if route.read_routing != control_state::ReadRouting::WriterOnly {
        return Err(mismatch("check 1 (read_routing)"));
    }
    if route.authority_mode.is_some() {
        return Err(mismatch("check 1 (authority_mode)"));
    }
    if route.epoch != Some(expected.landed_epoch) {
        return Err(mismatch("check 1 (epoch)"));
    }
    if route.binding_generation != expected.binding_generation {
        return Err(mismatch("check 1 (binding_generation)"));
    }
    if !super::is_hex(expected.lineage, 16)
        || u64::from_str_radix(expected.lineage, 16).ok() != Some(route.lineage)
    {
        return Err(mismatch("check 1 (lineage)"));
    }
    if route.audience.is_empty()
        || route.audience.len() > 2048
        || route.audience.chars().any(char::is_control)
    {
        return Err(mismatch("check 1 (audience)"));
    }

    let host = route
        .writer
        .strip_prefix("https://")
        .ok_or_else(|| mismatch("check 2 (writer)"))?;
    if host.len() > 253 {
        return Err(mismatch("check 2 (writer)"));
    }
    let labels: Vec<_> = host.split('.').collect();
    if labels.len() < 3
        || labels.iter().any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return Err(mismatch("check 2 (writer)"));
    }
    let app = expected
        .app_resource_id
        .rsplit('/')
        .next()
        .filter(|app| !app.is_empty())
        .ok_or_else(|| mismatch("check 2 (writer/app_resource_id)"))?;
    if !labels[0].eq_ignore_ascii_case(app) {
        return Err(mismatch("check 2 (writer/app_resource_id)"));
    }

    if let Some(predecessor) = &expected.predecessor {
        if control_state::route_digest(predecessor.route) != predecessor.expected_route {
            return Err(mismatch(
                "check 3 (expected_route): the predecessor is not the slot's anchored route",
            ));
        }
        if route.audience != predecessor.route.audience {
            return Err(mismatch("check 3 (audience)"));
        }
        if route.lineage != predecessor.route.lineage {
            return Err(mismatch("check 3 (lineage)"));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "successor_route_tests.rs"]
mod tests;
