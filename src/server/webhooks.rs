use super::*;
use crate::changes::{Change, ChangeBatch, ChangeKind, DEFAULT_FEED_BATCH, FeedCursor};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::{collections::BTreeMap, path::PathBuf, sync::mpsc, thread, time::Duration};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Subscription {
    id: String,
    url: String,
    collections: Option<Vec<String>>,
    /// Selected event kinds; None delivers every kind, vector and graph.
    events: Option<Vec<String>>,
    /// Optional graph-name filter for graph events.
    graphs: Option<Vec<String>>,
    secret: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Delivery {
    attempts: u64,
    last_success_ms: Option<u128>,
    last_error: Option<String>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WebhookState {
    subscriptions: BTreeMap<String, Subscription>,
    deliveries: BTreeMap<String, Delivery>,
    // Re-evaluate against the selected database on every startup.
    #[serde(skip)]
    blocked: Option<ApiError>,
}

#[derive(Default)]
pub(super) struct Dispatcher {
    directory: Mutex<Option<PathBuf>>,
    state: Mutex<WebhookState>,
    worker: Mutex<Option<Worker>>,
}

struct Worker {
    stop: mpsc::Sender<()>,
    thread: thread::JoinHandle<()>,
}

impl Worker {
    fn stop(self) -> std::io::Result<()> {
        // Disconnecting wakes both the idle poll and any delivery backoff.
        drop(self.stop);
        self.thread
            .join()
            .map_err(|_| std::io::Error::other("webhook dispatcher panicked"))
    }
}

impl Dispatcher {
    pub(super) fn configure(
        self: &Arc<Self>,
        directory: Option<PathBuf>,
        service: Service,
    ) -> std::io::Result<()> {
        let Some(directory) = directory else {
            return Ok(());
        };
        // Routers built over one Service share a dispatcher. Retire the old
        // cursor owner before changing its directory or subscription set.
        let mut worker = self
            .worker
            .lock()
            .map_err(|_| std::io::Error::other("webhook lock poisoned"))?;
        if let Some(previous) = worker.take() {
            previous.stop()?;
        }
        *self
            .directory
            .lock()
            .map_err(|_| std::io::Error::other("webhook lock poisoned"))? = Some(directory.clone());
        let path = directory.join("webhooks.json");
        let mut loaded = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<WebhookState>(&bytes)
                .map_err(|e| std::io::Error::other(format!("invalid webhook store: {e}")))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => WebhookState::default(),
            Err(error) => return Err(error),
        };
        let progress = {
            let owner = service
                .database
                .read()
                .map_err(|_| std::io::Error::other("database lock poisoned"))?;
            let db = owner
                .as_ref()
                .ok_or_else(|| std::io::Error::other("database closed"))?;
            Progress::open(
                directory.join("webhooks.cursor"),
                db,
                !loaded.subscriptions.is_empty(),
            )
        };
        let progress = match progress {
            Ok(progress) => Some(progress),
            Err(
                error @ (Error::CursorCompacted { .. }
                | Error::CursorAhead { .. }
                | Error::CursorBeforeHistory { .. }
                | Error::ChangeFeedRequiresUpgrade),
            ) => {
                loaded.block(error);
                None
            }
            Err(error) => {
                return Err(std::io::Error::other(format!(
                    "cannot open webhook cursor: {error}"
                )));
            }
        };
        *self
            .state
            .lock()
            .map_err(|_| std::io::Error::other("webhook lock poisoned"))? = loaded;
        let Some(progress) = progress else {
            return Ok(());
        };
        let this = self.clone();
        let (stop, stopped) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("vlite-webhooks".into())
            .spawn(move || run_dispatcher(this, service, progress, stopped))?;
        *worker = Some(Worker { stop, thread });
        Ok(())
    }
    fn persist(&self) -> Result<(), ApiError> {
        let directory = self
            .directory
            .lock()
            .map_err(internal)?
            .clone()
            .ok_or_else(disabled)?;
        let state = self.state.lock().map_err(internal)?;
        let bytes = serde_json::to_vec(&*state).map_err(internal)?;
        let path = directory.join("webhooks.json");
        atomic_write(&path, &bytes).map_err(internal)
    }
    /// Whether any subscription is configured (compaction refuses them).
    pub(super) fn has_subscriptions(&self) -> bool {
        self.state
            .lock()
            .map_or(true, |state| !state.subscriptions.is_empty())
    }
    /// Subscription count for a recovery bundle; URLs and signing secrets are
    /// never captured (feature-backup-ha ITEM-003).
    pub(super) fn subscription_count(&self) -> Result<usize, ApiError> {
        Ok(self.state.lock().map_err(internal)?.subscriptions.len())
    }
    pub(super) fn shutdown(&self) {
        let mut worker = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(worker) = worker.take()
            && let Err(error) = worker.stop()
        {
            super::logs::stderr("error", "webhooks", error.to_string());
        }
    }
}

fn disabled() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "webhooks_disabled",
        "webhooks require VLITE_ADMIN_DIR",
    )
}
fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp)?;
    use std::io::Write;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)?;
    if let Some(parent) = path.parent()
        && let Ok(dir) = std::fs::File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

pub(super) fn routes() -> Router<Service> {
    Router::new()
        .route("/v1/admin/webhooks", get(list).post(create))
        .route("/v1/admin/webhooks/{id}", get(status).delete(remove))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    url: String,
    collections: Option<Vec<String>>,
    events: Option<Vec<String>>,
    graphs: Option<Vec<String>>,
    secret: String,
}
fn validate(input: &Create) -> Result<(), ApiError> {
    let u = reqwest::Url::parse(&input.url)
        .map_err(|_| unprocessable("webhook URL must be an absolute HTTP(S) URL"))?;
    if !matches!(u.scheme(), "http" | "https")
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.fragment().is_some()
    {
        return Err(unprocessable(
            "webhook URL must be HTTP(S), without credentials or fragment",
        ));
    }
    if input.secret.len() < 16 || input.secret.len() > 256 {
        return Err(unprocessable("webhook secret must be 16..256 UTF-8 bytes"));
    }
    if input.events.as_ref().is_some_and(|events| {
        events.is_empty()
            || events.len() > EVENT_KINDS.len()
            || events.iter().any(|e| !EVENT_KINDS.contains(&e.as_str()))
    }) {
        return Err(unprocessable(
            "events must be a nonempty list of supported change kinds",
        ));
    }
    if input
        .collections
        .as_ref()
        .is_some_and(|cs| cs.len() > 64 || cs.iter().any(|c| c.is_empty() || c.len() > 63))
    {
        return Err(unprocessable(
            "collection filters must contain at most 64 valid names",
        ));
    }
    if input.graphs.as_ref().is_some_and(|gs| {
        gs.len() > 64
            || gs.iter().any(|g| {
                g.is_empty()
                    || g.len() > crate::property_graph::engine::limits::MAX_GRAPH_NAME_BYTES
            })
    }) {
        return Err(unprocessable(
            "graph filters must contain at most 64 valid names",
        ));
    }
    Ok(())
}
/// Every event kind a subscription may select; a subscription without an
/// `events` list receives all of them.
const EVENT_KINDS: [&str; 10] = [
    "put",
    "delete",
    "metadata_update",
    "collection_created",
    "collection_dropped",
    "settings_updated",
    "vectors_updated",
    "graph_created",
    "graph_dropped",
    "graph_batch",
];
impl WebhookState {
    fn block(&mut self, error: Error) {
        let error = ApiError::from(error);
        if !self.subscriptions.is_empty() {
            super::logs::stderr(
                "error",
                "webhooks",
                json!({"event":"webhook_feed_read_failed","code":error.code}).to_string(),
            );
        }
        self.blocked = Some(error);
    }

    fn public_subscription(&self, s: &Subscription) -> Value {
        let default = Delivery::default();
        let d = self.deliveries.get(&s.id).unwrap_or(&default);
        let last_error = self
            .blocked
            .as_ref()
            .map(|e| &e.message)
            .or(d.last_error.as_ref());
        json!({"id":s.id,"url":s.url,"collections":s.collections,"events":s.events,"graphs":s.graphs,"attempts":d.attempts,"last_success_ms":d.last_success_ms,"last_error":last_error})
    }
}
async fn create(
    State(service): State<Service>,
    input: Result<Json<Create>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let input = body(input)?;
    validate(&input)?;
    if service
        .webhooks
        .directory
        .lock()
        .map_err(internal)?
        .is_none()
    {
        return Err(disabled());
    }
    let mut raw = [0u8; 12];
    getrandom::fill(&mut raw).map_err(internal)?;
    let id = hex(&raw);
    let s = Subscription {
        id: id.clone(),
        url: input.url,
        collections: input.collections,
        events: input.events,
        graphs: input.graphs,
        secret: input.secret,
    };
    let d = service.webhooks.clone();
    let output = tokio::task::spawn_blocking(move || {
        let worker = d.worker.lock().map_err(internal)?;
        let mut state = d.state.lock().map_err(internal)?;
        if let Some(error) = &state.blocked {
            return Err(error.clone());
        }
        if worker.is_none() {
            return Err(unavailable());
        }
        let output = state.public_subscription(&s);
        state.subscriptions.insert(id.clone(), s);
        state.deliveries.insert(id, Delivery::default());
        drop(state);
        d.persist()?;
        Ok(output)
    })
    .await
    .map_err(internal)??;
    Ok((StatusCode::CREATED, Json(output)))
}
async fn list(State(service): State<Service>) -> Result<Json<Value>, ApiError> {
    if !service.memory_bindings.is_empty() {
        return Err(super::forbidden_scope());
    }
    let d = service.webhooks.clone();
    let values = tokio::task::spawn_blocking(move || {
        let s = d.state.lock().map_err(internal)?;
        Ok::<_, ApiError>(
            s.subscriptions
                .values()
                .map(|subscription| s.public_subscription(subscription))
                .collect::<Vec<_>>(),
        )
    })
    .await
    .map_err(internal)??;
    Ok(Json(json!({"items":values})))
}
async fn status(
    State(service): State<Service>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if !service.memory_bindings.is_empty() {
        return Err(super::forbidden_scope());
    }
    let d = service.webhooks.clone();
    let value = tokio::task::spawn_blocking(move || {
        let s = d.state.lock().map_err(internal)?;
        let sub = s.subscriptions.get(&id).ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "webhook_not_found",
                "webhook subscription not found",
            )
        })?;
        Ok::<_, ApiError>(s.public_subscription(sub))
    })
    .await
    .map_err(internal)??;
    Ok(Json(value))
}
async fn remove(
    State(service): State<Service>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let d = service.webhooks.clone();
    tokio::task::spawn_blocking(move || {
        let mut s = d.state.lock().map_err(internal)?;
        if s.subscriptions.remove(&id).is_none() {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "webhook_not_found",
                "webhook subscription not found",
            ));
        }
        s.deliveries.remove(&id);
        drop(s);
        d.persist()?;
        Ok::<_, ApiError>(())
    })
    .await
    .map_err(internal)??;
    Ok(Json(json!({"deleted":true})))
}

fn kind_name(change: &Change) -> &'static str {
    match change.kind {
        ChangeKind::Put { .. } => "put",
        ChangeKind::Delete { .. } => "delete",
        ChangeKind::MetadataUpdate { .. } => "metadata_update",
        ChangeKind::CollectionCreated { .. } => "collection_created",
        ChangeKind::CollectionDropped => "collection_dropped",
        ChangeKind::SettingsUpdated { .. } => "settings_updated",
        ChangeKind::VectorsUpdated => "vectors_updated",
        ChangeKind::GraphCreated { .. } => "graph_created",
        ChangeKind::GraphDropped { .. } => "graph_dropped",
        ChangeKind::GraphBatch { .. } => "graph_batch",
    }
}
/// Vector events match the collections filter, graph events the graphs
/// filter; an absent filter matches everything of that family.
fn selects(sub: &Subscription, change: &Change) -> bool {
    sub.events
        .as_ref()
        .is_none_or(|kinds| kinds.iter().any(|kind| kind == kind_name(change)))
        && match super::graph::feed_graph(&change.kind) {
            Some(graph) => sub
                .graphs
                .as_ref()
                .is_none_or(|names| names.iter().any(|n| n == graph)),
            None => sub
                .collections
                .as_ref()
                .is_none_or(|names| names.contains(&change.collection)),
        }
}
fn event_json(change: &Change) -> Value {
    let body = match &change.kind {
        ChangeKind::Put {
            id,
            record,
            expires_at_ms,
        } => {
            json!({"type":"put","id":id.to_string(),"vector":record.vector,"payload_base64":BASE64_STANDARD.encode(&record.payload),"metadata":record.metadata,"expires_at_ms":expires_at_ms})
        }
        ChangeKind::Delete { id } => json!({"type":"delete","id":id.to_string()}),
        ChangeKind::MetadataUpdate { id, metadata } => {
            json!({"type":"metadata_update","id":id.to_string(),"metadata":metadata})
        }
        ChangeKind::CollectionCreated { dimensions, .. } => {
            json!({"type":"collection_created","dimensions":dimensions})
        }
        ChangeKind::CollectionDropped => json!({"type":"collection_dropped"}),
        ChangeKind::SettingsUpdated { .. } => json!({"type":"settings_updated"}),
        ChangeKind::VectorsUpdated => json!({"type":"vectors_updated"}),
        graph @ (ChangeKind::GraphCreated { .. }
        | ChangeKind::GraphDropped { .. }
        | ChangeKind::GraphBatch { .. }) => graph.graph_json().expect("graph feed event"),
    };
    json!({"sequence":change.sequence.to_string(),"ordinal":change.ordinal,"collection":change.collection,"committed_at_ms":change.committed_at_ms,"change":body})
}

/// Only the dispatcher thread advances this position. A failed checkpoint
/// must still be retried when the database is idle.
struct Progress {
    path: PathBuf,
    cursor: FeedCursor,
    unsaved: bool,
}

impl Progress {
    fn open(path: PathBuf, database: &Database, has_subscriptions: bool) -> crate::Result<Self> {
        let saved = FeedCursor::load(&path)?;
        let head = database.feed_cursor()?;
        let mut cursor = saved.unwrap_or(head);
        cursor.check_lineage(head.lineage)?;
        if cursor.sequence > head.sequence {
            return Err(Error::CursorAhead {
                cursor: cursor.sequence,
                head: head.sequence,
            });
        }
        if cursor.sequence < database.history_floor {
            if has_subscriptions {
                return Err(Error::CursorBeforeHistory {
                    cursor: cursor.sequence,
                    floor: database.history_floor,
                });
            }
            // Managed compaction excludes subscriptions. No receiver can
            // need the discarded prefix; keep every retained commit.
            cursor = FeedCursor {
                sequence: database.history_floor,
                ..head
            };
        }
        if saved != Some(cursor) {
            // Pin a durable baseline before registration, not at the first
            // poll, which may already follow an acknowledged write.
            database.sync()?;
            cursor.save(&path)?;
        }
        Ok(Self {
            path,
            cursor,
            unsaved: false,
        })
    }

    fn poll(&self, database: &Database) -> crate::Result<Option<ChangeBatch>> {
        let head = database.feed_cursor()?;
        if self.cursor == head {
            return Ok(None);
        }
        database
            .changes_after(&self.cursor, DEFAULT_FEED_BATCH)
            .map(Some)
    }

    fn advance(&mut self, next: FeedCursor) {
        self.cursor = next;
        let result = next.save(&self.path);
        if !self.unsaved
            && let Err(error) = &result
        {
            super::logs::stderr(
                "error",
                "webhooks",
                json!({"event":"webhook_cursor_save_failed","message":error.to_string()})
                    .to_string(),
            );
        }
        self.unsaved = result.is_err();
    }

    fn retry_save(&mut self) {
        if self.unsaved {
            self.advance(self.cursor);
        }
    }
}

fn run_dispatcher(
    dispatcher: Arc<Dispatcher>,
    service: Service,
    mut progress: Progress,
    stopped: mpsc::Receiver<()>,
) {
    // Events are delivered as the administrator would see them: a reserved
    // resource is never delivered, whoever subscribed.
    let scope = service.scope(admin::Role::Admin);
    let client = match reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(c) => c,
        Err(_) => return,
    };
    let stopping = |delay| {
        !matches!(
            stopped.recv_timeout(delay),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    };
    let mut read_failed = false;
    while !stopping(Duration::from_millis(500)) {
        progress.retry_save();
        let batch = {
            let Ok(owner) = service.database.read() else {
                continue;
            };
            let Some(database) = owner.as_ref() else {
                break;
            };
            progress.poll(database)
        };
        let mut batch = match batch {
            Ok(batch) => {
                read_failed = false;
                let Some(batch) = batch else { continue };
                batch
            }
            Err(error @ Error::CursorBeforeHistory { .. }) => {
                dispatcher
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .block(error);
                return;
            }
            Err(error) => {
                if !read_failed {
                    super::logs::stderr(
                        "error",
                        "webhooks",
                        json!({"event":"webhook_feed_read_failed","code":ApiError::from(error).code})
                            .to_string(),
                    );
                    read_failed = true;
                }
                continue;
            }
        };
        batch
            .changes
            .retain_mut(|change| scope.retain_feed_change(change));
        if batch.changes.is_empty() {
            progress.advance(batch.next);
            continue;
        }
        let subscriptions = dispatcher
            .state
            .lock()
            .map(|state| state.subscriptions.values().cloned().collect::<Vec<_>>());
        let Ok(subscriptions) = subscriptions else {
            continue;
        };
        let mut complete = true;
        for sub in subscriptions {
            let selected = batch
                .changes
                .iter()
                .filter(|change| selects(&sub, change))
                .map(event_json)
                .collect::<Vec<_>>();
            if selected.is_empty() {
                continue;
            }
            let body =
                match serde_json::to_vec(&json!({"subscription_id":sub.id,"changes":selected})) {
                    Ok(body) => body,
                    Err(_) => continue,
                };
            let signature = hmac_sha256(sub.secret.as_bytes(), &body);
            let mut delivered = false;
            let mut attempts = 0u64;
            let mut last_error = String::new();
            for delay in [0, 1, 2, 4, 8] {
                if stopping(Duration::from_secs(delay)) {
                    if attempts == 0 {
                        return;
                    }
                    break;
                }
                attempts = attempts.saturating_add(1);
                let response = client
                    .post(&sub.url)
                    .header("content-type", "application/json")
                    .header("x-vlite-signature", format!("sha256={signature}"))
                    .body(body.clone())
                    .send();
                match response {
                    Ok(response) if response.status().is_success() => {
                        delivered = true;
                        break;
                    }
                    Ok(response) => {
                        last_error =
                            format!("receiver returned HTTP {}", response.status().as_u16())
                    }
                    Err(error) => {
                        last_error = if error.is_timeout() {
                            "delivery timed out".into()
                        } else {
                            "delivery transport error".into()
                        }
                    }
                }
            }
            if let Ok(mut state) = dispatcher.state.lock()
                && let Some(delivery) = state.deliveries.get_mut(&sub.id)
            {
                delivery.attempts = delivery.attempts.saturating_add(attempts);
                if delivered {
                    delivery.last_success_ms = Some(super::admin::now_ms());
                    delivery.last_error = None;
                } else {
                    delivery.last_error = Some(last_error.clone());
                }
            }
            let _ = dispatcher.persist();
            if !delivered {
                complete = false;
                break;
            }
        }
        if complete {
            progress.advance(batch.next);
        }
    }
}

fn hmac_sha256(secret: &[u8], message: &[u8]) -> String {
    hex(&hmac_sha256_bytes(secret, message))
}

/// HMAC-SHA256 (RFC 2104); also signs Azure Storage SharedKey requests.
pub(super) fn hmac_sha256_bytes(secret: &[u8], message: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 64];
    if secret.len() > 64 {
        let digest = sha2::Sha256::digest(secret);
        key[..32].copy_from_slice(&digest);
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }
    let mut inner = Vec::with_capacity(64 + message.len());
    inner.extend(key.iter().map(|byte| byte ^ 0x36));
    inner.extend_from_slice(message);
    let inner = sha2::Sha256::digest(inner);
    let mut outer = Vec::with_capacity(96);
    outer.extend(key.iter().map(|byte| byte ^ 0x5c));
    outer.extend_from_slice(&inner);
    sha2::Sha256::digest(outer).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn checkpoint_overtaking_the_dispatcher_blocks_registration_and_preserves_progress() {
        let dir = tempfile::tempdir().unwrap();
        let admin = dir.path().join("admin");
        let path = admin.join("webhooks.cursor");
        let db =
            Database::create_directory(dir.path().join("store"), 1, Default::default()).unwrap();
        let initial = db.feed_cursor().unwrap();
        let (service, _app) = admin::configured_service(
            Service::new(db),
            ServerOptions {
                admin_directory: Some(admin),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let register = || {
            create(
                State(service.clone()),
                Ok(Json(Create {
                    url: "http://127.0.0.1:9/hook".into(),
                    secret: "webhook-test-secret".into(),
                    collections: None,
                    events: None,
                    graphs: None,
                })),
            )
        };
        let (_, Json(created)) = register().await.unwrap();
        let id = created["id"].as_str().unwrap();
        {
            // Hold the same guard across both operations so no poll can see the put.
            let mut owner = service.database.write().unwrap();
            let db = owner.as_mut().unwrap();
            db.put(1, &[1.0], b"missed").unwrap();
            assert_eq!(db.checkpoint().unwrap(), Some(1));
            db.put(2, &[2.0], b"retained").unwrap();
            assert!(matches!(
                Progress::open(path.clone(), db, true),
                Err(Error::CursorBeforeHistory { floor: 1, .. })
            ));
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let Json(subscription) = status(State(service.clone()), Path(id.into()))
                .await
                .unwrap();
            if let Some(error) = subscription["last_error"].as_str() {
                assert!(error.contains("history floor"), "{error}");
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "checkpoint gap was not reported"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(register().await.unwrap_err().code, "cursor_before_history");
        assert_eq!(FeedCursor::load(&path).unwrap(), Some(initial));
        service.close().await.unwrap();
        let db = Database::open(dir.path().join("store")).unwrap();
        let empty = Progress::open(path, &db, false).unwrap();
        assert_eq!(empty.poll(&db).unwrap().unwrap().changes[0].sequence, 2);
    }

    #[test]
    fn failed_checkpoint_retries_at_head_without_replaying_or_skipping_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("webhooks.cursor");
        let mut db = Database::create(dir.path().join("data.vlite"), 1).unwrap();
        db.put(1, &[1.0], b"history").unwrap();
        let mut progress = Progress::open(path.clone(), &db, true).unwrap();
        let initial = db.feed_cursor().unwrap();
        assert_eq!(FeedCursor::load(&path).unwrap(), Some(initial));
        assert!(progress.poll(&db).unwrap().is_none());
        assert_eq!(db.unsynced_commits(), 0);

        db.put(2, &[2.0], b"next").unwrap();
        let next = progress.poll(&db).unwrap().unwrap().next;
        let blocked = dir.path().join("webhooks.cursor.tmp");
        std::fs::create_dir(&blocked).unwrap();
        progress.advance(next);
        assert_eq!(FeedCursor::load(&path).unwrap(), Some(initial));
        assert!(progress.poll(&db).unwrap().is_none());
        std::fs::remove_dir(blocked).unwrap();
        progress.retry_save();
        assert_eq!(FeedCursor::load(&path).unwrap(), Some(next));

        db.put(3, &[3.0], b"new").unwrap();
        let batch = progress.poll(&db).unwrap().unwrap();
        assert_eq!(batch.changes.len(), 1);
        assert_eq!(batch.next, db.feed_cursor().unwrap());
        assert_eq!(FeedCursor::load(&path).unwrap(), Some(next));
    }

    #[test]
    fn only_an_exact_cursor_match_is_idle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("webhooks.cursor");
        let db = Database::create(dir.path().join("data.vlite"), 1).unwrap();
        let head = db.feed_cursor().unwrap();
        let foreign = FeedCursor {
            lineage: if head.lineage == 1 { 2 } else { 1 },
            ..head
        };
        foreign.save(&path).unwrap();
        assert!(matches!(
            Progress::open(path.clone(), &db, true),
            Err(Error::CursorCompacted { .. })
        ));
        let ahead = FeedCursor {
            sequence: 1,
            ..head
        };
        ahead.save(&path).unwrap();
        assert!(matches!(
            Progress::open(path.clone(), &db, true),
            Err(Error::CursorAhead { .. })
        ));
        assert_eq!(FeedCursor::load(path).unwrap(), Some(ahead));
    }
}
