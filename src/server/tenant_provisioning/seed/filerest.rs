//! Offline FileREST installation protocol. No production transport is installed:
//! claim admission is not a storage fence, and a FileREST read is not an SMB mount check.
use super::*;
use reqwest::blocking::Request;
use reqwest::{Method, Url};

const FINAL: &str = "vectors.vlite";
const FILE_VERSION: &str = "2022-11-02";

fn unknown() -> ApiError {
    conflict(
        "seed_install_unconfirmed",
        "installation is not confirmed; preserve staging and reconcile the exact final file without retrying mutations",
    )
}

fn unbound() -> ApiError {
    conflict(
        "seed_share_unbound",
        "the retained writer profile does not bind the database path to one writable Azure Files share",
    )
}

/// An adapter must supply its own qualified share-scoped authorization and
/// service date, bound reads to `limit`, and never redirect or retry a mutation.
/// Only a recording adapter exists until identity and exclusion are qualified.
pub(in super::super) trait Transport {
    fn send(&self, request: Request, limit: u64) -> Result<Reply, ApiError>;
}

pub(in super::super) struct Reply {
    pub(in super::super) status: u16,
    pub(in super::super) error_code: Option<String>,
    pub(in super::super) bytes: Vec<u8>,
}

fn unambiguous(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().all(unambiguous),
        Value::Object(map) => {
            let mut keys = BTreeSet::new();
            map.iter()
                .all(|(k, v)| keys.insert(k.to_ascii_lowercase()) && unambiguous(v))
        }
        _ => true,
    }
}

/// Resolve the share root from the writer's accepted mount, never from Blob
/// archive authority or an installer URL/filename supplied by a caller.
fn share(loaded: &Loaded) -> Result<(Destination, String), ApiError> {
    let profile = aca::Profile::resolve(loaded)?;
    let dest = configured_destination(&profile)?;
    let app = &profile.bodies()[&dest.writer];
    let storage = &profile.bodies()[&dest.storage];
    let property = |s: &str| storage.pointer(s).and_then(Value::as_str);
    let account = property("/properties/azureFile/accountName").ok_or_else(unbound)?;
    let share = property("/properties/azureFile/shareName").ok_or_else(unbound)?;
    let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !unambiguous(app)
        || !unambiguous(storage)
        || !profile
            .resources()
            .iter()
            .any(|r| r.resource == dest.writer && r.ownership == aca::Ownership::Owned)
        || property("/properties/azureFile/accessMode") != Some("ReadWrite")
        || !(3..=24).contains(&account.len())
        || !account.bytes().all(valid)
        || !(3..=63).contains(&share.len())
        || !share.bytes().all(|b| valid(b) || b == b'-')
        || share.starts_with('-')
        || share.ends_with('-')
        || share.contains("--")
    {
        return Err(unbound());
    }
    let template = app.pointer("/properties/template").ok_or_else(unbound)?;
    let one = |v: Option<&Value>| v.and_then(Value::as_array).is_some_and(|a| a.len() == 1);
    if !one(template.get("containers"))
        || !one(template.get("volumes"))
        || template.as_object().is_none_or(|fields| {
            fields
                .keys()
                .any(|k| k.eq_ignore_ascii_case("initContainers"))
        })
    {
        return Err(unbound());
    }
    let container = &template["containers"][0];
    let vol = &template["volumes"][0];
    let name = vol["name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .ok_or_else(unbound)?;
    let storage_name = dest.storage.rsplit('/').next().ok_or_else(unbound)?;
    if container["command"] != serde_json::json!(["/usr/local/bin/vlite-server"])
        || container.pointer("/args/0").and_then(Value::as_str) != Some("/data/vectors.vlite")
        || container["volumeMounts"] != serde_json::json!([{"mountPath":"/data","volumeName":name}])
        || vol["storageType"] != "AzureFile"
        || !vol["storageName"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(storage_name))
        || !vol.as_object().is_some_and(|map| {
            map.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "name" | "storageType" | "storageName" | "mountOptions"
                )
            })
        })
        || vol
            .get("mountOptions")
            .is_some_and(|o| o != "uid=10001,gid=10001,file_mode=0600,dir_mode=0700")
    {
        return Err(unbound());
    }
    Ok((
        dest,
        format!("https://{account}.file.core.windows.net/{share}"),
    ))
}

fn request(method: Method, url: &str, headers: &[(&str, &str)]) -> Result<Request, ApiError> {
    let mut r = Request::new(method, Url::parse(url).map_err(|_| unbound())?);
    for (name, value) in [
        ("x-ms-version", FILE_VERSION),
        ("x-ms-file-request-intent", "backup"),
    ]
    .iter()
    .chain(headers)
    {
        r.headers_mut().insert(
            reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| unbound())?,
            value.parse().map_err(|_| unbound())?,
        );
    }
    Ok(r)
}

pub(in super::super) fn install(
    ops: &Operations,
    objects: &Objects,
    operation: &str,
    attempt: &str,
    staging: &Path,
    source: &dyn SeedKeySource,
    files: &dyn Transport,
) -> Result<SeedReceipt, ApiError> {
    let loaded = ops.load(operation)?;
    let admitted = || {
        let journal = ops.journal(operation)?;
        if journal.closed {
            return Err(ended());
        }
        if journal.attempt.as_deref() != Some(attempt) {
            return Err(not_owner());
        }
        Ok(candidate_seed(ops, objects, &loaded.intent)?.0)
    };
    let recorded = admitted()?;
    let (destination, root) = share(&loaded)?;
    let config = SeedConfig::from_loaded(&loaded)?;
    private_staging(staging)?;
    let key = resolve_key(&config, source)?;
    let (receipt, bytes) = verified(
        staging,
        operation,
        &config,
        key.as_ref(),
        Some((MAX_BYTES, unverified)),
    )?;
    if receipt.seed() != recorded {
        return Err(unverified());
    }
    let current = || {
        if admitted()? == recorded {
            Ok(())
        } else {
            Err(unverified())
        }
    };
    let dir = format!("{root}/vlite-stage-{operation}");
    let stage = format!("{dir}/seed.vlite");
    let target = format!("{root}/{FINAL}");
    let action = Action {
        resource: target.clone(),
        operation: "install_seed_filerest_v1".into(),
        request_digest: sha256_hex(
            &serde_json::to_vec(&(
                "vlite.seed-install/1",
                &loaded.intent.request_digest,
                &destination,
                &stage,
                &target,
                &receipt,
            ))
            .map_err(|_| unverified())?,
        ),
        destructive: false,
    };
    let read = |url: &str| {
        current()?;
        let reply = files
            .send(request(Method::GET, url, &[])?, MAX_BYTES)
            .map_err(|_| unknown())?;
        match reply.status {
            200 if reply.bytes == bytes => Ok(true),
            200 => Err(conflict(
                "seed_install_conflict",
                "the remote file differs from the verified seed and was not changed",
            )),
            404 if reply.error_code.as_deref() == Some("ResourceNotFound") => Ok(false),
            _ => Err(unknown()),
        }
    };
    let put = |url: &str, headers: &[(&str, &str)], body: &[u8], expected| {
        let mut r = request(Method::PUT, url, headers)?;
        *r.body_mut() = Some(body.to_vec().into());
        current()?;
        if files.send(r, MAX_BYTES).map_err(|_| unknown())?.status != expected {
            return Err(unknown());
        }
        Ok(())
    };
    current()?;
    let decision = ops.record(operation, attempt, &action)?;
    let sequence = match decision {
        Decision::Dispatch(seq) => {
            if !read(&target)? {
                // Create File alone can truncate. A fresh directory (201 only)
                // reserves the staging namespace; never reopen it on replay.
                put(&format!("{dir}?restype=directory"), &[], &[], 201)?;
                put(
                    &stage,
                    &[
                        ("x-ms-type", "file"),
                        ("x-ms-content-length", &bytes.len().to_string()),
                        ("x-ms-file-permission", "inherit"),
                        ("x-ms-file-attributes", "None"),
                        ("x-ms-file-creation-time", "now"),
                        ("x-ms-file-last-write-time", "now"),
                    ],
                    &[],
                    201,
                )?;
                // The seed receipt's MAX_BYTES bound is below FileREST's 4 MiB range limit.
                put(
                    &format!("{stage}?comp=range"),
                    &[
                        ("x-ms-write", "update"),
                        ("x-ms-range", &format!("bytes=0-{}", bytes.len() - 1)),
                    ],
                    &bytes,
                    201,
                )?;
                if !read(&stage)? {
                    return Err(unknown());
                }
                put(
                    &format!("{target}?comp=rename"),
                    &[
                        ("x-ms-file-rename-source", &stage),
                        ("x-ms-file-rename-replace-if-exists", "false"),
                    ],
                    &[],
                    200,
                )?;
            }
            seq
        }
        Decision::Reconcile(seq) | Decision::Settled(seq) => seq,
    };
    if !read(&target)? {
        return Err(unknown());
    }
    current()?;
    ops.settle(operation, attempt, sequence, &receipt.database_digest)?;
    Ok(receipt)
}
