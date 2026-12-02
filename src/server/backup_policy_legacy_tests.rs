//! DD-009 S3 (f), design 4.2 row 312 and coordinator condition 2: a legacy
//! writer stays byte-compatible with the code before S3, without a writer
//! authority and with the legacy (authority-only) one.
//!
//! Each profile runs one script through the real router and the runtime.
//! Every step records its HTTP status, its `x-vlite-epoch` header and its
//! body bytes, and every object-store call it issued with its write
//! condition. The run ends with the persisted runtime state and every
//! stored object. Wall-clock and random values become placeholders: 13-digit
//! Unix milliseconds and `*_ms` values `<ms>`, set ids `<setN>`, and 16-, 32-,
//! 40- and 64-hex values `<h16-N>` and so on, numbered by first appearance.
//!
//! The golden transcript (`backup_policy_legacy_tests.golden`) was captured
//! at the pre-S3 base 68a4d5fc, where this file compiles unchanged and
//! passes. To capture it again, set `VLITE_LEGACY_GOLDEN` to an output path:
//! the test then writes the transcript there instead of comparing.
use super::*;
use crate::server::authority::AuthorityStore;
use crate::server::cloud_backup::fake::{Fault, Memory, Op};
use crate::server::cloud_backup::{Blob, Cond, ObjectStore, StoreError};
use crate::server::writer_fence::{State as FenceState, WriterFence};
use axum::{body::Body, http::Request};
use std::collections::BTreeMap;
use tower::ServiceExt;

const PREFIX: &str = "vlite/prod/";
const AUTHORITY: &str = "vlite/prod/authority.json";
const INSTALLATION: &str = "0123456789abcdef";
const CLAIMED: u64 = 1_700_000_000_000;
const GOLDEN: &str = include_str!("backup_policy_legacy_tests.golden");
const POLICY: &str = r#"{"target":{"account":"vlitebackup","container":"vlite-data","coordination_container":"vlite-meta","prefix":"vlite/prod/"},"enabled":true,"drill_every":0,"archive":{"enabled":true,"interval_secs":60}}"#;

/// The object-store calls of the current step, in issue order.
#[derive(Clone, Default)]
struct Calls(Arc<Mutex<Vec<String>>>);

impl Calls {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// A fake store that records each call, with its write condition, and then
/// forwards it.
struct Recorded {
    store: &'static str,
    inner: Arc<Memory>,
    calls: Calls,
}

impl Recorded {
    fn note(&self, op: &str, cond: Option<&Cond<'_>>, name: &str) {
        let cond = match cond {
            None => String::new(),
            Some(Cond::Create) => "(create)".into(),
            Some(Cond::Match(etag)) => format!("(match {etag})"),
        };
        let line = format!("{} {op}{cond} {name}", self.store);
        self.calls.0.lock().unwrap().push(line);
    }
}

impl ObjectStore for Recorded {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        self.note("get", None, name);
        self.inner.get(name, max)
    }

    fn download(
        &self,
        name: &str,
        out: &mut dyn std::io::Write,
        max: u64,
    ) -> Result<u64, StoreError> {
        self.note("download", None, name);
        self.inner.download(name, out, max)
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        self.note("put", Some(&cond), name);
        self.inner.put(name, bytes, cond)
    }

    fn put_file(&self, name: &str, path: &FilePath, cond: Cond<'_>) -> Result<String, StoreError> {
        self.note("put_file", Some(&cond), name);
        self.inner.put_file(name, path, cond)
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.note("delete", None, name);
        self.inner.delete(name)
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.note("list", None, prefix);
        self.inner.list(prefix)
    }
}

/// A file-backed legacy writer as `configured_service` builds one: the
/// database, its backup runtime with an admin directory, and the router.
struct Legacy {
    dir: tempfile::TempDir,
    meta: Arc<Memory>,
    data: Arc<Memory>,
    calls: Calls,
    service: Service,
    runtime: Arc<Runtime>,
    router: Router,
    names: BTreeMap<String, String>,
    counts: BTreeMap<&'static str, usize>,
    out: Vec<String>,
}

impl Legacy {
    /// Without `ha` the writer has no authority and commits through group
    /// commit, and the target holds an invalid authority object that any
    /// consultation would read. With `ha` it is a serving legacy writer
    /// authority on the same target that commits directly.
    fn new(ha: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live.vlite");
        let mut database = Database::create(&path, 3).unwrap();
        for id in 1..=4u64 {
            database
                .put(id, &[id as f32, 0.5, -1.0], format!("p{id}").as_bytes())
                .unwrap();
        }
        let (meta, data) = (Arc::new(Memory::default()), Arc::new(Memory::default()));
        let calls = Calls::default();
        let recorded = |store, inner: &Arc<Memory>| -> Arc<dyn ObjectStore> {
            Arc::new(Recorded {
                store,
                inner: inner.clone(),
                calls: calls.clone(),
            })
        };
        let (stores_meta, stores_data) = (recorded("meta", &meta), recorded("data", &data));
        let connector: Connector = {
            let (meta, data) = (stores_meta.clone(), stores_data.clone());
            Box::new(move |target: &Target| {
                Ok(Sets::new(
                    meta.clone(),
                    data.clone(),
                    false,
                    target.prefix.clone(),
                ))
            })
        };
        let runtime =
            Arc::new(Runtime::open_with(dir.path().join("cloud-backup"), connector).unwrap());
        runtime.seed_installation(INSTALLATION).unwrap();
        let mut service = Service::new(database);
        service
            .ops
            .configure(None, Some(path), None, &ops::Schedule::default())
            .unwrap();
        if ha {
            let store = AuthorityStore::new(stores_meta.clone(), PREFIX.into());
            let lineage = lineage_hex(service.lineage).unwrap();
            let prepared = store.create(INSTALLATION, "runtime", &lineage).unwrap();
            let (claim, _) = store.claim(&prepared, CLAIMED).unwrap();
            let target: Value = serde_json::from_str(POLICY).unwrap();
            let fence = WriterFence::new(store, claim)
                .with_target(serde_json::from_value(target["target"].clone()).unwrap());
            fence.transition(FenceState::Recovering).unwrap();
            fence.transition(FenceState::Serving).unwrap();
            service = service
                .with_serve_mode(crate::server::ServeMode::Writer)
                .unwrap()
                .with_writer_fence(fence)
                .unwrap();
        } else {
            meta.set_raw(AUTHORITY, b"not an authority record");
            service = service
                .with_group_commit(crate::server::GroupCommitConfig::default())
                .unwrap();
        }
        let mut state = admin::AdminState::default();
        std::fs::create_dir(dir.path().join("admin")).unwrap();
        state.directory = Some(dir.path().join("admin"));
        let _ = state.cloud.set(runtime.clone());
        service.admin = Arc::new(state);
        let router = crate::server::configured_routes(service.clone());
        calls.take();
        Self {
            dir,
            meta,
            data,
            calls,
            service,
            runtime,
            router,
            names: BTreeMap::new(),
            counts: BTreeMap::new(),
            out: vec![format!("== legacy writer, authority {ha}")],
        }
    }

    fn handle(&self) -> Handle {
        Handle::new(&self.service)
    }

    async fn http(&mut self, method: &str, path: &str, body: &str) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let epoch = response
            .headers()
            .get("x-vlite-epoch")
            .map_or("-".into(), |epoch| epoch.to_str().unwrap().to_owned());
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        self.record(format!("{method} {path} -> {status} epoch {epoch}"), &text);
    }

    fn call(&mut self, step: &str, result: Result<Value, ApiError>) {
        let text = match result {
            Ok(value) => value.to_string(),
            Err(error) => format!(
                "error {} {} {}",
                error.status.as_u16(),
                error.code,
                error.message
            ),
        };
        self.record(step.into(), &text);
    }

    fn record(&mut self, step: String, text: &str) {
        let text = match self.normalize(text) {
            text if text.is_empty() => "(empty)".to_owned(),
            text => text,
        };
        self.out.push(step);
        self.out.push(format!("  body {text}"));
        for call in self.calls.take() {
            let call = self.normalize(&call);
            self.out.push(format!("  io {call}"));
        }
    }

    /// The persisted runtime state, the runtime directory's files and every
    /// stored object, ordered by their normalized names.
    fn finish(&mut self) -> String {
        let runtime = self.dir.path().join("cloud-backup");
        let state = std::fs::read_to_string(runtime.join("state.json")).unwrap();
        let state = self.normalize(&state);
        self.out.push("runtime state.json".into());
        self.out
            .extend(state.lines().map(|line| format!("  {line}")));
        let mut files = Vec::new();
        let mut dirs = vec![runtime.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.strip_prefix(&runtime).unwrap().display().to_string();
                if path.is_dir() {
                    files.push(format!("{}/", name.replace('\\', "/")));
                    dirs.push(path);
                } else {
                    files.push(name.replace('\\', "/"));
                }
            }
        }
        files.sort();
        for file in files {
            let file = self.normalize(&file);
            self.out.push(format!("runtime file {file}"));
        }
        let mut objects = Vec::new();
        for (store, memory) in [("meta", self.meta.clone()), ("data", self.data.clone())] {
            for name in memory.names() {
                let label = format!("{store} {}", self.normalize(&name));
                objects.push((label, memory.raw(&name).unwrap()));
            }
        }
        objects.sort();
        for (label, bytes) in objects {
            let content = match std::str::from_utf8(&bytes) {
                Ok(text) if text.starts_with('{') => self.normalize(text),
                _ => format!("{} bytes", bytes.len()),
            };
            self.out.push(format!("object {label}"));
            self.out
                .extend(content.lines().map(|line| format!("  {line}")));
        }
        assert!(self.calls.take().is_empty());
        self.out.join("\n") + "\n"
    }

    fn normalize(&mut self, text: &str) -> String {
        let root = self.dir.path().display().to_string();
        let text = text
            .replace(&root.replace('\\', "\\\\"), "<root>")
            .replace(&root, "<root>");
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(c) = rest.chars().next() {
            if !c.is_ascii_alphanumeric() {
                out.push(c);
                rest = &rest[c.len_utf8()..];
                continue;
            }
            if rest.len() >= 33
                && rest.is_char_boundary(33)
                && cloud::valid_set_id(&rest[..33])
                && !rest[33..].starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                out.push_str(&self.name("set", &rest[..33]));
                rest = &rest[33..];
                continue;
            }
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(rest.len());
            let token = &rest[..end];
            let digits = token.bytes().all(|b| b.is_ascii_digit());
            let hex = token
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            let normalized = if digits
                && (token.len() == 13 || out.ends_with("_ms\":") || out.ends_with("_ms\": "))
            {
                "<ms>".to_owned()
            } else {
                match (hex, token.len()) {
                    (true, 16) => self.name("h16-", token),
                    (true, 32) => self.name("h32-", token),
                    (true, 40) => self.name("h40-", token),
                    (true, 64) => self.name("h64-", token),
                    _ => token.to_owned(),
                }
            };
            out.push_str(&normalized);
            rest = &rest[end..];
        }
        out
    }

    fn name(&mut self, kind: &'static str, value: &str) -> String {
        if let Some(name) = self.names.get(value) {
            return name.clone();
        }
        let count = self.counts.entry(kind).or_default();
        *count += 1;
        let name = format!("<{kind}{count}>");
        self.names.insert(value.to_owned(), name.clone());
        name
    }
}

/// Waits for the next wall-clock second, so that the next set id sorts after
/// every earlier one (set ids carry seconds and a random suffix).
fn next_second() {
    let now = crate::current_time_ms();
    std::thread::sleep(std::time::Duration::from_millis(1_010 - now % 1_000));
}

/// The script both profiles run: readiness, the archive policy, the first
/// base and its skip, data, checkpoints, a second set and the views.
async fn script(env: &mut Legacy) {
    let h = env.handle();
    env.http("GET", "/ready", "").await;
    env.http("GET", "/v1/admin/cloud-backup", "").await;
    env.http("PUT", "/v1/admin/cloud-backup", POLICY).await;
    env.call("archive_now", env.runtime.archive_now(&h));
    env.runtime.initial_base(&h);
    env.call("initial_base", Ok(Value::Null));
    env.runtime.initial_base(&h);
    env.call("initial_base again", Ok(Value::Null));
    env.http("PUT", "/v1/vectors/5", r#"{"vector":[5.0,0.5,-1.0]}"#)
        .await;
    env.http("GET", "/v1/vectors/5", "").await;
    env.http("POST", "/v1/search", r#"{"vector":[5.0,0.5,-1.0],"k":2}"#)
        .await;
    env.call("archive_now", env.runtime.archive_now(&h));
    next_second();
    env.http("POST", "/v1/admin/cloud-backup/run", "").await;
    env.http("PUT", "/v1/vectors/6", r#"{"vector":[6.0,0.5,-1.0]}"#)
        .await;
    env.call("archive_now", env.runtime.archive_now(&h));
    env.http("GET", "/v1/admin/cloud-backup", "").await;
    env.http("GET", "/v1/admin/cloud-backup/sets", "").await;
    env.http("GET", "/v1/admin/serve-status", "").await;
    env.http("GET", "/ready", "").await;
}

/// DD-009 S3 (f): neither legacy profile reaches any S3 path. With no
/// authority the target's invalid authority object is never read; with the
/// legacy authority every step issues exactly the authority reads and
/// writes it did before S3, and an unresolved head CAS leaves data admission
/// as it was. Responses, store calls, the persisted runtime state, the
/// published manifests and the legacy `archive.json` are byte-identical.
#[tokio::test]
async fn legacy_archive_and_admission_are_byte_compatible() {
    let mut transcript = String::new();
    for ha in [false, true] {
        let mut env = Legacy::new(ha);
        script(&mut env).await;
        if ha {
            let meta = env.meta.clone();
            env.meta.hook(Op::Put, AUTHORITY, move || {
                meta.fault(Op::Get, AUTHORITY, Fault::Before, 0, 1);
            });
            env.meta.fault(Op::Put, AUTHORITY, Fault::After, 0, 1);
            next_second();
            env.http("POST", "/v1/admin/cloud-backup/run", "").await;
            env.http("PUT", "/v1/vectors/7", r#"{"vector":[7.0,0.5,-1.0]}"#)
                .await;
            env.http("GET", "/ready", "").await;
            let h = env.handle();
            env.call("archive_now", env.runtime.archive_now(&h));
            env.http("GET", "/v1/admin/cloud-backup", "").await;
        }
        transcript.push_str(&env.finish());
    }
    if let Some(path) = std::env::var_os("VLITE_LEGACY_GOLDEN") {
        std::fs::write(path, &transcript).unwrap();
        return;
    }
    let golden = GOLDEN.replace("\r\n", "\n");
    for (line, (actual, expected)) in transcript.lines().zip(golden.lines()).enumerate() {
        assert_eq!(actual, expected, "transcript line {}", line + 1);
    }
    assert_eq!(transcript.lines().count(), golden.lines().count());
}
