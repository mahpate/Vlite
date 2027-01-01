//! Embedded, single-file vector storage with synchronous per-operation commits.
//!
//! See the project README for the durability and explicit tail-repair contract.

mod ann_snapshot;
pub mod changes;
mod collection;
mod compact;
mod crypto;
mod directory;
#[allow(dead_code)]
mod memory;
pub use directory::DEFAULT_CHECKPOINT_BYTES;
pub mod disk_ann;
mod durability;
mod exact_kernels;
pub use durability::{DEFAULT_FLUSH_INTERVAL, Durability, MAX_FLUSH_INTERVAL, MIN_FLUSH_INTERVAL};
#[cfg(feature = "gpu")]
pub mod gpu;
mod storage;
pub use disk_ann::{DiskAnnIndex, DiskAnnMemory, DiskAnnOptions, DiskAnnSource};
#[cfg(feature = "gpu")]
pub use gpu::GpuExactSearcher;
pub mod replica;
pub use replica::{ReplicaFollower, ReplicaStatus};
mod logops;
mod tenant_log;
pub use crypto::{EncryptionKey, KdfParams};
pub use logops::LogSegment;
pub mod embedding;
mod format;
mod hnsw;
pub mod hybrid;
pub mod import;
pub mod kv;
mod metadata;
pub mod metadata_index;
pub mod planner;
pub mod property_graph;
pub mod quality;
pub mod quantize;
pub mod query_language;
mod rebuild;
pub mod records;
pub mod rerank;
mod stats;
/// The lib test binary's only global allocator and logger.
#[cfg(test)]
mod test_globals;
pub mod text_index;
pub mod vectors;
pub use ann_snapshot::{
    AnnSnapshotLoad, AnnSnapshotRejection, AnnSnapshotReport, MAX_ANN_SNAPSHOT_BYTES,
};
pub use collection::{
    CollectionInfo, CollectionMut, CollectionRef, CollectionSettings, CollectionSpec,
    SettingsPersistence,
};
pub use hnsw::{HnswConfig, MAX_EF_SEARCH, MAX_HNSW_BUFFER_IDS, MAX_HNSW_BUFFER_VECTOR_BYTES};
pub use import::{
    ImportChunkOutcome, ImportChunkReport, ImportJobId, ImportState, ImportStatus, InvalidRow,
    InvalidRowPolicy, MAX_REPORTED_INVALID_ROWS,
};
pub use metadata::{
    Condition, MAX_FILTER_CONDITIONS, MAX_METADATA_BYTES, MAX_METADATA_FIELDS, Metadata,
    MetadataValue,
};
pub use metadata_index::{MetadataIndexKind, MetadataIndexSpec};
pub use planner::{PlannedSearch, PlannerPolicy};
pub use quantize::{AnnOptions, Quantization};
pub use rebuild::{
    HnswBufferCapacity, HnswMaintenancePolicy, HnswMaintenanceReport, HnswMaintenanceStatus,
    HnswPressure, HnswRebuildLimits, HnswRebuildProgress, HnswRebuildStatus,
    MAX_HNSW_RETAINED_RECORD_BYTES,
};
pub use records::{
    BrowseHit, BrowsePage, FacetCount, GeoSearchHit, GeoSearchQuery, GeoSort, NumericStats,
    ReadSnapshot, RecommendationQuery, SearchGroup, SnapshotRetentionStats,
};
pub use stats::{PlanStrategy, QueryPlan, SearchStats};
#[cfg(feature = "server")]
mod by_id;
pub mod maintenance;
#[cfg(feature = "server")]
pub mod server;
// Lets the REST graph routes share the tools' `vlite::` graph JSON module.
#[cfg(feature = "server")]
extern crate self as vlite;

use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use collection::Collection;

pub const MAX_DIMENSIONS: usize = 65_536;
pub const MAX_PAYLOAD_BYTES: usize = 1_048_576;
pub const MAX_BATCH_OPERATIONS: usize = 4_096;
/// Maximum encoded batch body, including per-operation metadata.
pub const MAX_BATCH_BYTES: usize = 16_777_216;
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn current_time_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

#[cfg(target_arch = "wasm32")]
static WASM_CLOCK_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// WebAssembly has no system clock; the host (for example `Date.now()`) sets
/// the current Unix-millisecond time used for TTL expiry and commit timestamps.
#[cfg(target_arch = "wasm32")]
pub fn set_wasm_clock_ms(now_ms: u64) {
    WASM_CLOCK_MS.store(now_ms, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn current_time_ms() -> u64 {
    WASM_CLOCK_MS.load(std::sync::atomic::Ordering::Relaxed)
}

fn vector_norm(vector: &[f32]) -> f64 {
    vector
        .iter()
        .map(|&value| f64::from(value).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn validate_ann_metric(metric: DistanceMetric) -> Result<()> {
    if metric == DistanceMetric::InnerProduct {
        Err(Error::UnsupportedAnnMetric)
    } else {
        Ok(())
    }
}

fn validate_metric_query(query: &[f32], metric: DistanceMetric) -> Result<f64> {
    let norm = if metric == DistanceMetric::Cosine {
        vector_norm(query)
    } else {
        0.0
    };
    if metric == DistanceMetric::Cosine && norm == 0.0 {
        Err(Error::ZeroNormQuery)
    } else {
        Ok(norm)
    }
}

fn metric_distance(
    a: &[f32],
    b: &[f32],
    metric: DistanceMetric,
    a_norm: f64,
    b_norm: f64,
) -> Option<f64> {
    if metric == DistanceMetric::SquaredL2 {
        return Some(
            a.iter()
                .zip(b)
                .map(|(&a, &b)| {
                    let difference = f64::from(a) - f64::from(b);
                    difference * difference
                })
                .sum(),
        );
    }
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| f64::from(a) * f64::from(b))
        .sum();
    if metric == DistanceMetric::InnerProduct {
        return Some(if dot == 0.0 { 0.0 } else { -dot });
    }
    if a_norm == 0.0 || b_norm == 0.0 {
        None
    } else {
        Some(1.0 - (dot / (a_norm * b_norm)).clamp(-1.0, 1.0))
    }
}

/// Independent f32 accumulators for the traversal kernels below. Each lane
/// sums a fixed residue class of dimensions and lanes are reduced in a fixed
/// tree, with no fused multiply-add, so a scalar, SSE2 or AVX2 compilation
/// produces bit-identical results.
const TRAVERSAL_LANES: usize = 16;

fn reduce_lanes(mut lanes: [f32; TRAVERSAL_LANES]) -> f32 {
    let mut width = TRAVERSAL_LANES / 2;
    while width > 0 {
        for lane in 0..width {
            lanes[lane] += lanes[lane + width];
        }
        width /= 2;
    }
    lanes[0]
}

#[inline(always)]
fn squared_l2_lanes(a: &[f32], b: &[f32]) -> f32 {
    let length = a.len().min(b.len());
    let (a_chunks, a_rest) = a[..length].as_chunks::<TRAVERSAL_LANES>();
    let (b_chunks, b_rest) = b[..length].as_chunks::<TRAVERSAL_LANES>();
    let mut lanes = [0.0f32; TRAVERSAL_LANES];
    for (a, b) in a_chunks.iter().zip(b_chunks) {
        for lane in 0..TRAVERSAL_LANES {
            let difference = a[lane] - b[lane];
            lanes[lane] += difference * difference;
        }
    }
    for (lane, (a, b)) in a_rest.iter().zip(b_rest).enumerate() {
        let difference = a - b;
        lanes[lane] += difference * difference;
    }
    reduce_lanes(lanes)
}

#[inline(always)]
fn dot_lanes(a: &[f32], b: &[f32]) -> f32 {
    let length = a.len().min(b.len());
    let (a_chunks, a_rest) = a[..length].as_chunks::<TRAVERSAL_LANES>();
    let (b_chunks, b_rest) = b[..length].as_chunks::<TRAVERSAL_LANES>();
    let mut lanes = [0.0f32; TRAVERSAL_LANES];
    for (a, b) in a_chunks.iter().zip(b_chunks) {
        for lane in 0..TRAVERSAL_LANES {
            lanes[lane] += a[lane] * b[lane];
        }
    }
    for (lane, (a, b)) in a_rest.iter().zip(b_rest).enumerate() {
        lanes[lane] += a * b;
    }
    reduce_lanes(lanes)
}

#[cfg(target_arch = "x86_64")]
mod traversal_avx2 {
    // Same source as the portable kernels; only the instruction width changes.
    #[target_feature(enable = "avx2")]
    pub(super) fn squared_l2(a: &[f32], b: &[f32]) -> f32 {
        super::squared_l2_lanes(a, b)
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
        super::dot_lanes(a, b)
    }

    pub(super) fn available() -> bool {
        static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *AVAILABLE.get_or_init(|| std::arch::is_x86_feature_detected!("avx2"))
    }
}

fn traversal_squared_l2(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if traversal_avx2::available() {
        // SAFETY: AVX2 support was detected at runtime.
        return unsafe { traversal_avx2::squared_l2(a, b) };
    }
    squared_l2_lanes(a, b)
}

fn traversal_dot(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if traversal_avx2::available() {
        // SAFETY: AVX2 support was detected at runtime.
        return unsafe { traversal_avx2::dot(a, b) };
    }
    dot_lanes(a, b)
}

/// HNSW traversal and construction distance. Uses f32 lane accumulation,
/// falling back to the exact `metric_distance` when the f32 sum leaves the
/// range where it is meaningful (overflow or underflow). Search results are
/// re-scored with `metric_distance`, so reported distances stay exact.
fn traversal_distance(
    a: &[f32],
    b: &[f32],
    metric: DistanceMetric,
    a_norm: f64,
    b_norm: f64,
) -> Option<f64> {
    let fast = match metric {
        DistanceMetric::SquaredL2 => traversal_squared_l2(a, b),
        DistanceMetric::Cosine if a_norm != 0.0 && b_norm != 0.0 => traversal_dot(a, b),
        _ => return metric_distance(a, b, metric, a_norm, b_norm),
    };
    if !fast.is_finite() || fast.abs() < 1e-30 {
        return metric_distance(a, b, metric, a_norm, b_norm);
    }
    Some(match metric {
        DistanceMetric::SquaredL2 => f64::from(fast),
        _ => 1.0 - (f64::from(fast) / (a_norm * b_norm)).clamp(-1.0, 1.0),
    })
}

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    Io(io::Error),
    Locked,
    InvalidDimensions(usize),
    DimensionMismatch {
        expected: usize,
        actual: usize,
    },
    NonFiniteVector,
    ZeroNormQuery,
    PayloadTooLarge(usize),
    BatchTooLarge,
    BatchRequiresUpgrade,
    InvalidHnswConfig,
    UnsupportedAnnMetric,
    InvalidEfSearch,
    IndexNotReady,
    InvalidHnswRebuildLimits,
    HnswRebuildTooLarge,
    HnswRebuildBusy,
    HnswRebuildFailed,
    InvalidHnswMaintenancePolicy,
    InvalidMetadata(&'static str),
    InvalidFilter(&'static str),
    MetadataRequiresUpgrade,
    ExpiryRequiresUpgrade,
    UnsupportedVersion(u32),
    Corrupt {
        offset: u64,
        reason: &'static str,
    },
    IncompleteTail {
        offset: u64,
        bytes: u64,
    },
    CommitIndeterminate(io::Error),
    RepairIndeterminate(io::Error),
    PublicationIndeterminate {
        destination: PathBuf,
        source: io::Error,
    },
    Poisoned,
    SequenceExhausted,
    /// Named collections need format v4; upgrade a closed copy offline.
    CollectionsRequireUpgrade,
    CollectionNotFound,
    CollectionExists,
    InvalidCollectionName,
    /// Live-collection limit (64 including `default`) reached, or the
    /// lineage's never-reused collection ID space (1..=65535) is exhausted.
    TooManyCollections,
    /// Drop refused: live records or open import jobs.
    CollectionNotEmpty,
    DefaultCollectionImmutable,
    InvalidCollectionSettings(&'static str),
    /// A compare-and-set precondition failed; nothing was written.
    RevisionMismatch {
        current: Option<u64>,
    },
    ImportsRequireUpgrade,
    ImportConflict(&'static str),
    ImportNotFound,
    TooManyImports,
    InvalidQuery(&'static str),
    /// The file is encrypted and no key was supplied.
    EncryptionKeyRequired,
    /// The supplied key does not match the file; `key_id` is the file's key ID.
    EncryptionKeyMismatch {
        key_id: u64,
    },
    /// A key was supplied but the file is not encrypted.
    NotEncrypted,
    InvalidEncryptionOptions(&'static str),
    /// Rejected `Durability` setting (for example an out-of-range interval).
    InvalidDurability(&'static str),
    /// The header declares optional features this build does not understand.
    UnsupportedFeature(u16),
    /// A derived sidecar cannot be written for this database (for example an
    /// encrypted one, whose sidecars would contain plaintext vectors).
    SidecarUnavailable(&'static str),
    ChangeFeedRequiresUpgrade,
    /// The cursor belongs to an earlier file lineage (the log was compacted,
    /// restored or replaced); take a fresh snapshot and restart the feed.
    CursorCompacted {
        cursor_lineage: u64,
        current_lineage: u64,
    },
    /// The cursor is past the end of the log (for example after tail repair).
    CursorAhead {
        cursor: u64,
        head: u64,
    },
    /// The cursor predates the log's history floor: a directory-store
    /// checkpoint restated everything up to `floor`. Take a snapshot and
    /// resume the feed at `floor` or later.
    CursorBeforeHistory {
        cursor: u64,
        floor: u64,
    },
    InvalidCursor(&'static str),
    /// A timestamp restore needs a file created with commit timestamps.
    TimestampsUnavailable,
    InvalidRestoreTarget(&'static str),
    /// Writes are refused by a read-only replica follower.
    ReadOnlyReplica,
    /// The handle was opened with `open_read_only`; commits are refused
    /// before any byte is written, so the handle stays healthy.
    ReadOnly,
    /// A shipped log segment does not continue this follower's log.
    ReplicaDiverged(&'static str),
    /// A disk index was built for a different committed state.
    StaleIndex,
    /// The GPU path failed; callers may fall back to the CPU search.
    GpuUnavailable(&'static str),
    /// The file is not graph-enabled: a v3/v4 file, or a v5 file created
    /// without `FLAG_GRAPH` (convert a copy with `maintenance::enable_graph`).
    GraphsNotEnabled,
    InvalidGraphName,
    GraphExists,
    GraphNotFound,
    /// Drop refused: the graph still has nodes or edges.
    GraphNotEmpty,
    /// At most 64 graphs may be live at once.
    TooManyGraphs,
    /// `create_node` on a key that already names a live node.
    GraphKeyExists,
    /// An edge key exists with a different source, relationship type,
    /// destination or properties (REQ-009).
    GraphKeyConflict,
    /// No live node has the given key.
    GraphNodeNotFound,
    /// No live edge has the given ID or key.
    GraphEdgeNotFound,
    /// Node delete refused: `incident` edges still reference the node.
    GraphNodeHasEdges {
        incident: usize,
    },
    /// The node already has an attachment in this collection, or the record
    /// is already attached to a node.
    GraphAttachmentConflict,
    /// The node has no attachment in this collection.
    GraphAttachmentNotFound,
    /// Only live records without an expiry can be attached.
    GraphRecordNotAttachable,
    /// Delete refused: the record is attached to a graph node; detach it first.
    GraphAttachedRecord,
    /// Expiry refused: attached records cannot expire.
    GraphAttachedRecordExpiry,
    /// A graph read limit is above its ceiling; limits are never clamped.
    GraphLimitExceedsCeiling {
        limit: &'static str,
        requested: u64,
        ceiling: u64,
    },
    /// The graph changed after the page cursor was issued; restart the read.
    GraphCursorStale,
    /// Invalid graph maintenance options, such as `strip_graph` without
    /// `confirm_graph_data_loss` or `enable_graph` on an unsuitable source.
    GraphInvalidOptions(&'static str),
    /// A graph write breaks the graph's declared schema (REQ-030): `rule` is
    /// `type`, `required`, `unique`, `endpoints` or `unique_triple`,
    /// `element` the label or relationship type and `property` the property
    /// concerned, if any. Nothing was written.
    GraphSchemaViolation {
        rule: &'static str,
        element: String,
        property: Option<String>,
    },
    /// A hybrid-retrieve pivot would exact-scan a collection above its
    /// live-record bound (PD-016); use a ready ANN leg or a text-only pivot.
    GraphPivotTooExpensive,
    /// Invalid key-value namespace, key or list limit.
    InvalidKvKey(&'static str),
    /// Every probe slot for the key holds a different live key; nothing was written.
    KvSlotsExhausted,
    /// The collection does not have exactly one dimension.
    NotKvCollection,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "database I/O error: {error}"),
            Self::Locked => write!(f, "database is already locked"),
            Self::InvalidDimensions(n) => {
                write!(f, "dimensions {n} must be between 1 and {MAX_DIMENSIONS}")
            }
            Self::DimensionMismatch { expected, actual } => {
                write!(
                    f,
                    "expected {expected} vector dimensions, received {actual}"
                )
            }
            Self::NonFiniteVector => write!(f, "vector components must be finite"),
            Self::ZeroNormQuery => write!(f, "cosine search requires a nonzero query vector"),
            Self::PayloadTooLarge(n) => {
                write!(f, "payload is {n} bytes; maximum is {MAX_PAYLOAD_BYTES}")
            }
            Self::BatchTooLarge => write!(
                f,
                "batch exceeds {MAX_BATCH_OPERATIONS} operations or {MAX_BATCH_BYTES} encoded body bytes"
            ),
            Self::BatchRequiresUpgrade => write!(
                f,
                "atomic batches require format v2; compact the closed v1 database to a new path to upgrade"
            ),
            Self::InvalidHnswConfig => write!(
                f,
                "HNSW m must be 2..=64 and ef_construction must be m..=4096"
            ),
            Self::UnsupportedAnnMetric => {
                write!(f, "HNSW supports squared_l2 and cosine, not inner_product")
            }
            Self::InvalidEfSearch => write!(
                f,
                "ef_search must be 1..={MAX_EF_SEARCH} and at least min(k, live records)"
            ),
            Self::IndexNotReady => write!(
                f,
                "HNSW index is not ready for this configuration; call build_hnsw explicitly"
            ),
            Self::InvalidHnswRebuildLimits => write!(
                f,
                "background rebuild limits require 1..=1000000 records and 1..=268435456 snapshot vector bytes"
            ),
            Self::HnswRebuildTooLarge => write!(
                f,
                "background HNSW snapshot exceeds configured record/vector-byte limits or the retained-record-body limit"
            ),
            Self::HnswRebuildBusy => write!(
                f,
                "a background HNSW rebuild is pending; poll it to completion before starting another"
            ),
            Self::HnswRebuildFailed => write!(
                f,
                "background HNSW worker failed; current index is unchanged"
            ),
            Self::InvalidHnswMaintenancePolicy => write!(
                f,
                "HNSW maintenance high-water thresholds must be 1..=256 IDs and 1..=8388608 vector bytes"
            ),
            Self::InvalidMetadata(reason) => write!(f, "invalid metadata: {reason}"),
            Self::InvalidFilter(reason) => write!(f, "invalid filter: {reason}"),
            Self::MetadataRequiresUpgrade => write!(
                f,
                "metadata requires format v3; compact the closed database to a new path"
            ),
            Self::ExpiryRequiresUpgrade => write!(
                f,
                "record expiry and metadata-only updates require opt-in format v5"
            ),
            Self::UnsupportedVersion(version) => write!(f, "unsupported format version {version}"),
            Self::Corrupt { offset, reason } => {
                write!(f, "database corruption at byte {offset}: {reason}")
            }
            Self::IncompleteTail { offset, bytes } => write!(
                f,
                "incomplete trailing write at byte {offset} ({bytes} bytes); \
                 explicit repair is required and may discard a truncated commit"
            ),
            Self::CommitIndeterminate(error) => write!(
                f,
                "commit outcome is indeterminate: {error}; handle poisoned, close and reopen"
            ),
            Self::RepairIndeterminate(error) => write!(
                f,
                "tail repair outcome is indeterminate: {error}; inspect the file before retrying"
            ),
            Self::PublicationIndeterminate {
                destination,
                source,
            } => write!(
                f,
                "output published at {}, but directory sync failed: {source}; \
                 inspect that path before retrying",
                destination.display()
            ),
            Self::Poisoned => write!(f, "handle poisoned by failed commit; close and reopen"),
            Self::SequenceExhausted => write!(f, "commit sequence exhausted"),
            Self::CollectionsRequireUpgrade => write!(
                f,
                "named collections require format v4; upgrade a closed copy to a new path"
            ),
            Self::CollectionNotFound => write!(f, "collection not found"),
            Self::CollectionExists => write!(f, "collection already exists"),
            Self::InvalidCollectionName => {
                write!(f, "collection names must match ^[a-z][a-z0-9_-]{{0,62}}$")
            }
            Self::TooManyCollections => write!(
                f,
                "at most 64 live collections, including default, and at most 65535 collection IDs per lineage"
            ),
            Self::CollectionNotEmpty => write!(
                f,
                "collection has live records or open import jobs; empty it first"
            ),
            Self::DefaultCollectionImmutable => {
                write!(f, "the default collection cannot be created or dropped")
            }
            Self::InvalidCollectionSettings(reason) => {
                write!(f, "invalid collection settings: {reason}")
            }
            Self::RevisionMismatch {
                current: Some(revision),
            } => write!(
                f,
                "revision precondition failed; current revision is {revision}"
            ),
            Self::RevisionMismatch { current: None } => {
                write!(f, "revision precondition failed; record does not exist")
            }
            Self::ImportsRequireUpgrade => write!(
                f,
                "import jobs require format v4; upgrade a closed copy to a new path"
            ),
            Self::ImportConflict(reason) => write!(f, "import conflict: {reason}"),
            Self::ImportNotFound => write!(f, "import job not found"),
            Self::TooManyImports => write!(f, "at most 64 import jobs may be open"),
            Self::InvalidQuery(reason) => write!(f, "invalid query: {reason}"),
            Self::EncryptionKeyRequired => {
                write!(f, "database is encrypted; an encryption key is required")
            }
            Self::EncryptionKeyMismatch { key_id } => write!(
                f,
                "encryption key does not match this database (file key ID {key_id:016x})"
            ),
            Self::NotEncrypted => write!(f, "database is not encrypted"),
            Self::InvalidEncryptionOptions(reason) => {
                write!(f, "invalid encryption options: {reason}")
            }
            Self::InvalidDurability(reason) => write!(f, "invalid durability: {reason}"),
            Self::UnsupportedFeature(flags) => write!(
                f,
                "database header declares unsupported feature flags {flags:#06x}"
            ),
            Self::SidecarUnavailable(reason) => write!(f, "sidecar unavailable: {reason}"),
            Self::ChangeFeedRequiresUpgrade => {
                write!(f, "the change feed requires format v4 or newer")
            }
            Self::CursorCompacted {
                cursor_lineage,
                current_lineage,
            } => write!(
                f,
                "cursor compacted away: cursor lineage {cursor_lineage:016x} is not the current lineage {current_lineage:016x}; take a new snapshot and restart the feed"
            ),
            Self::CursorAhead { cursor, head } => write!(
                f,
                "cursor sequence {cursor} is past the end of the log ({head}); the log was truncated or replaced"
            ),
            Self::CursorBeforeHistory { cursor, floor } => write!(
                f,
                "cursor sequence {cursor} is before the history floor {floor}: a checkpoint restated earlier changes; take a snapshot and resume at {floor} or later"
            ),
            Self::InvalidCursor(reason) => write!(f, "invalid cursor: {reason}"),
            Self::TimestampsUnavailable => write!(
                f,
                "this database was not created with commit timestamps; restore by sequence instead"
            ),
            Self::InvalidRestoreTarget(reason) => write!(f, "invalid restore target: {reason}"),
            Self::ReadOnlyReplica => write!(f, "read replica followers refuse writes"),
            Self::ReadOnly => write!(f, "database was opened read-only"),
            Self::ReplicaDiverged(reason) => write!(f, "replica log diverged: {reason}"),
            Self::StaleIndex => write!(
                f,
                "disk index was built for a different committed state; rebuild it"
            ),
            Self::GpuUnavailable(reason) => write!(f, "GPU search unavailable: {reason}"),
            Self::GraphsNotEnabled => write!(
                f,
                "this database is not graph-enabled; convert a copy with enable_graph"
            ),
            Self::InvalidGraphName => {
                write!(f, "graph names must match ^[a-z][a-z0-9_-]{{0,62}}$")
            }
            Self::GraphExists => write!(f, "graph already exists"),
            Self::GraphNotFound => write!(f, "graph not found"),
            Self::GraphNotEmpty => write!(f, "graph has nodes or edges; empty it first"),
            Self::TooManyGraphs => write!(f, "at most 64 graphs may be live at once"),
            Self::GraphKeyExists => write!(f, "graph node key already exists"),
            Self::GraphKeyConflict => write!(
                f,
                "graph edge key already exists with different endpoints, type or properties"
            ),
            Self::GraphNodeNotFound => write!(f, "graph node not found"),
            Self::GraphEdgeNotFound => write!(f, "graph edge not found"),
            Self::GraphNodeHasEdges { incident } => write!(
                f,
                "graph node has {incident} incident edges; delete them first"
            ),
            Self::GraphAttachmentConflict => write!(
                f,
                "the node already has an attachment in this collection, or the record is attached elsewhere"
            ),
            Self::GraphAttachmentNotFound => {
                write!(f, "the node has no attachment in this collection")
            }
            Self::GraphRecordNotAttachable => {
                write!(f, "only live records without an expiry can be attached")
            }
            Self::GraphAttachedRecord => write!(
                f,
                "record is attached to a graph node; detach it before deleting"
            ),
            Self::GraphAttachedRecordExpiry => {
                write!(f, "records attached to a graph node cannot expire")
            }
            Self::GraphLimitExceedsCeiling {
                limit,
                requested,
                ceiling,
            } => write!(
                f,
                "graph limit {limit} = {requested} exceeds its ceiling {ceiling}"
            ),
            Self::GraphCursorStale => write!(
                f,
                "the graph changed after the cursor was issued; restart the read"
            ),
            Self::GraphInvalidOptions(reason) => write!(f, "invalid graph options: {reason}"),
            Self::GraphSchemaViolation {
                rule,
                element,
                property: Some(property),
            } => write!(
                f,
                "graph schema rule {rule} violated by {element}.{property}"
            ),
            Self::GraphSchemaViolation {
                rule,
                element,
                property: None,
            } => write!(f, "graph schema rule {rule} violated by {element}"),
            Self::GraphPivotTooExpensive => write!(
                f,
                "pivot would exact-scan a collection above max_exact_scan_records; use a ready ANN index or a text-only pivot"
            ),
            Self::InvalidKvKey(reason) => write!(f, "invalid key-value request: {reason}"),
            Self::KvSlotsExhausted => write!(
                f,
                "every key-value probe slot holds a different key; use another collection"
            ),
            Self::NotKvCollection => {
                write!(f, "a key-value collection must have exactly one dimension")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error)
            | Self::CommitIndeterminate(error)
            | Self::RepairIndeterminate(error) => Some(error),
            Self::PublicationIndeterminate { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub vector: Vec<f32>,
    pub payload: Vec<u8>,
    pub metadata: Metadata,
}

/// One operation in an atomic batch. Operations execute in slice order.
#[derive(Clone, Debug, PartialEq)]
pub enum Mutation {
    PutWithMetadata {
        id: u64,
        vector: Vec<f32>,
        payload: Vec<u8>,
        metadata: Metadata,
    },
    Put {
        id: u64,
        vector: Vec<f32>,
        payload: Vec<u8>,
    },
    /// A missing ID is a no-op, but remains part of the batch commit.
    Delete { id: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub id: u64,
    /// Metric distance accumulated in f64. Smaller is nearer.
    pub distance: f64,
}

/// Exact search metric. Storage and HNSW retain their existing L2 contracts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(rename_all = "snake_case"))]
pub enum DistanceMetric {
    #[default]
    SquaredL2,
    Cosine,
    InnerProduct,
}

struct RankedHit(SearchHit);

impl PartialEq for RankedHit {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for RankedHit {}

impl PartialOrd for RankedHit {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RankedHit {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0
            .distance
            .total_cmp(&other.0.distance)
            .then_with(|| self.0.id.cmp(&other.0.id))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepairReport {
    pub discarded_bytes: u64,
    pub retained_commits: u64,
}

/// On-disk format selected by `Database::create_with_format`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatVersion {
    /// Readable by older VLite releases. Never graph-enabled.
    V3,
    /// Adds lineage, named collections, persisted settings and import
    /// checkpoints. Not readable by releases that predate it.
    V4,
    /// Adds record expiry, metadata-only updates, geospatial metadata and
    /// named/sparse vector histories with re-embedding checkpoints. The
    /// default: every new V5 file is graph-enabled (`FLAG_GRAPH`).
    /// Not readable by releases that predate it.
    V5,
}

/// Compare-and-set precondition on a record's current revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expected {
    /// No precondition.
    Any,
    /// The ID must not currently exist.
    Absent,
    /// The record must exist with exactly this revision.
    Revision(u64),
}

impl Expected {
    fn check(self, current: Option<u64>) -> Result<()> {
        let matches = match self {
            Self::Any => true,
            Self::Absent => current.is_none(),
            Self::Revision(revision) => current == Some(revision),
        };
        if matches {
            Ok(())
        } else {
            Err(Error::RevisionMismatch { current })
        }
    }
}

/// One exclusive database owner. All operations are serialized by the caller.
///
/// Reads use a rebuilt in-memory map. The datafile is the only source of truth:
/// in-memory HNSW indexes are derived, and the only optional persisted copy is
/// an explicitly saved, fully revalidated ANN snapshot sidecar (see
/// save_ann_snapshot). No lock sidecar exists.
pub struct Database {
    /// Background flusher for `Durability::Periodic`. Declared first so it
    /// stops and performs its final sync before `file` unlocks on drop.
    flusher: Option<durability::Flusher>,
    durability: Durability,
    file: LockedFile,
    /// Shared-reference log scans must hold this across every seek and read.
    log_scan: std::sync::Mutex<()>,
    version: u32,
    lineage: Option<u64>,
    sequence: u64,
    /// Retained history boundary for webhook admission without rescanning the log.
    #[cfg(feature = "server")]
    history_floor: u64,
    end: u64,
    poisoned: bool,
    /// Internal server-only durability scope; never exposed to embedded callers.
    group_active: bool,
    /// DD-009 S3: a disposable writer's commit meter; `None` for every other
    /// database, which then appends exactly as before.
    #[cfg(feature = "server")]
    commit_meter: Option<Box<dyn CommitMeter>>,
    // Only assigned when exchanging a verified sealed reader generation.
    #[cfg(feature = "server")]
    reader_cut: Option<std::sync::Arc<()>>,
    snapshot_readers: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    snapshot_retained_bytes: std::sync::Arc<std::sync::atomic::AtomicU64>,
    #[cfg(test)]
    fail_next_group_sync: bool,
    #[cfg(test)]
    fail_flusher_after_commit: bool,
    /// Live collections by ID; ID 0 (`default`) is always present.
    collections: BTreeMap<u16, Collection>,
    /// At most one background rebuild per database, owned by one collection.
    rebuild: Option<(u16, rebuild::Job)>,
    imports: import::Registry,
    /// Highest collection ID ever assigned in this lineage history; new
    /// collections get the next ID, so IDs are never reused.
    collection_high: u16,
    flags: u16,
    cipher: Option<crypto::Cipher>,
    /// `(sequence, ms)` per commit for files created with commit timestamps.
    commit_times: Vec<(u64, u64)>,
    clock: Option<CommitClock>,
    /// Opened with `open_read_only`: shared OS lock, read-only file handle.
    read_only: bool,
    /// Named graphs; `Some` exactly for graph-enabled (`FLAG_GRAPH`) files.
    graph: Option<property_graph::engine::GraphState>,
    /// The latest clock graph writes and checkpoints used (see
    /// `graph_now`).
    graph_clock: u64,
    /// Derived blocks of a compact image skipped at open, bounded to the
    /// report's groups (none are rebuilt).
    compact_skipped: compact::Skips,
}

enum PendingFrame<'a> {
    Bare(&'a [u8]),
    ReservedAnchor(&'a mut [u8]),
}

impl<'a, T: AsRef<[u8]> + ?Sized> From<&'a T> for PendingFrame<'a> {
    fn from(bytes: &'a T) -> Self {
        Self::Bare(bytes.as_ref())
    }
}

/// Source of commit timestamps (milliseconds since the Unix epoch).
pub type CommitClock = Box<dyn FnMut() -> u64 + Send + Sync>;

/// DD-009 S3: why a server commit meter refused a frame before any byte of
/// it was appended. Crate-private and server-only: embedded handles never
/// install a meter, and the server maps each refusal to its own 503 code.
#[cfg(feature = "server")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommitRefusal {
    /// The writer attempt's first archive baseline is not confirmed.
    ArchiveNotReady,
    /// The verified archived position is unknown or inconsistent.
    ArchivePositionUnknown,
    /// The frame would exceed the unarchived commit or byte budget.
    UnarchivedBudgetExceeded,
    /// The writer no longer serves: fenced, draining, stopped or its
    /// authority unavailable.
    WriterClosed,
}

#[cfg(feature = "server")]
impl fmt::Display for CommitRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ArchiveNotReady => "commit refused: the first archive baseline is not confirmed",
            Self::ArchivePositionUnknown => "commit refused: the archived position is unknown",
            Self::UnarchivedBudgetExceeded => "commit refused: the unarchived budget is exhausted",
            Self::WriterClosed => "commit refused: this writer no longer serves",
        })
    }
}

#[cfg(feature = "server")]
impl std::error::Error for CommitRefusal {}

/// DD-009 S3: a disposable writer's per-frame commit meter. The database
/// consults it once per frame, under its owner (write) lock, after the
/// frame's exact output (time anchor and encryption included) is built and
/// before any byte of it is appended. Crate-private and server-only.
#[cfg(feature = "server")]
pub(crate) trait CommitMeter: Send + Sync {
    /// Reserves the frame at `sequence` of exactly `bytes` output bytes. A
    /// refusal appends nothing and leaves the handle healthy.
    fn admit(&self, sequence: u64, bytes: u64) -> std::result::Result<(), CommitRefusal>;
    /// An admitted frame's append or sync failed, so it may or may not be
    /// durable. Never a refund.
    fn indeterminate(&self);
}

/// The meter refusal an engine error carries. A refusal travels as
/// `Error::Io` wrapping the `CommitRefusal`, so the public error type gains
/// no variant.
#[cfg(feature = "server")]
pub(crate) fn commit_refusal(error: &Error) -> Option<CommitRefusal> {
    match error {
        Error::Io(error) => error.get_ref()?.downcast_ref().copied(),
        _ => None,
    }
}

/// Optional features for `Database::create_with_options`.
#[derive(Debug, Default)]
pub struct CreateOptions {
    /// Defaults to V5, which is always graph-enabled. An explicit V3 or V4
    /// creates a plain vector file and rejects the features below.
    pub format: Option<FormatVersion>,
    /// Encrypt frame bodies at rest (requires, and implies, format V5).
    pub encryption: Option<EncryptionKey>,
    /// Record a wall-clock timestamp per commit so the file supports
    /// timestamp point-in-time restore (requires, and implies, format V5).
    pub commit_timestamps: bool,
}

enum Backing {
    Disk(File),
    Memory(storage::MemFile),
    /// Directory store: checkpoint image plus log segments (`directory`).
    Chain(Box<directory::Chain>),
}

/// The second field is a lock-only handle to the backing file, held when the
/// read-only backing handle could not carry an exclusive lock
/// (`lock_read_exclusive`); it is never read or written.
struct LockedFile(Backing, Option<File>);

/// Minimal stand-in for `fs::Metadata` that works for every backing.
#[allow(dead_code)]
struct BackingLen(u64);

#[allow(dead_code)]
impl BackingLen {
    fn len(&self) -> u64 {
        self.0
    }
}

#[allow(dead_code)]
impl Backing {
    fn metadata(&self) -> io::Result<BackingLen> {
        match self {
            Backing::Disk(file) => Ok(BackingLen(file.metadata()?.len())),
            Backing::Memory(memory) => Ok(BackingLen(memory.len())),
            Backing::Chain(chain) => Ok(BackingLen(chain.len())),
        }
    }
}

impl io::Read for Backing {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Backing::Disk(file) => file.read(buf),
            Backing::Memory(memory) => memory.read(buf),
            Backing::Chain(chain) => chain.read(buf),
        }
    }
}

impl Seek for Backing {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        match self {
            Backing::Disk(file) => file.seek(position),
            Backing::Memory(memory) => memory.seek(position),
            Backing::Chain(chain) => chain.seek(position),
        }
    }
}

impl LockedFile {
    fn disk(file: File) -> Self {
        Self(Backing::Disk(file), None)
    }

    fn chain(chain: directory::Chain) -> Self {
        Self(Backing::Chain(Box::new(chain)), None)
    }

    fn chain_mut(&mut self) -> Option<&mut directory::Chain> {
        match &mut self.0 {
            Backing::Chain(chain) => Some(chain),
            _ => None,
        }
    }

    fn is_chain(&self) -> bool {
        matches!(self.0, Backing::Chain(_))
    }

    fn memory(bytes: Vec<u8>) -> Self {
        Self(Backing::Memory(storage::MemFile::from_bytes(bytes)), None)
    }

    fn sync_all(&self) -> io::Result<()> {
        #[cfg(test)]
        tests::SYNCS.with(|syncs| syncs.set(syncs.get() + 1));
        match &self.0 {
            Backing::Disk(file) => file.sync_all(),
            Backing::Memory(_) => Ok(()),
            Backing::Chain(chain) => chain.sync_all(),
        }
    }

    fn set_len(&self, length: u64) -> io::Result<()> {
        match &self.0 {
            Backing::Disk(file) => file.set_len(length),
            Backing::Memory(memory) => memory.set_len(length),
            Backing::Chain(chain) => chain.set_len(length),
        }
    }

    #[cfg(test)]
    fn len(&self) -> io::Result<u64> {
        match &self.0 {
            Backing::Disk(file) => Ok(file.metadata()?.len()),
            Backing::Memory(memory) => Ok(memory.len()),
            Backing::Chain(chain) => Ok(chain.len()),
        }
    }

    fn unlock(&self) -> io::Result<()> {
        if let Some(lock) = &self.1 {
            return lock.unlock();
        }
        match &self.0 {
            Backing::Disk(file) => file.unlock(),
            Backing::Memory(_) => Ok(()),
            Backing::Chain(chain) => chain.unlock(),
        }
    }

    fn try_clone(&self) -> io::Result<File> {
        match &self.0 {
            Backing::Disk(file) => file.try_clone(),
            Backing::Memory(_) => Err(io::Error::other("in-memory storage")),
            Backing::Chain(chain) => chain.try_clone(),
        }
    }

    fn is_memory(&self) -> bool {
        matches!(self.0, Backing::Memory(_))
    }

    fn memory_bytes(&self) -> Option<Vec<u8>> {
        match &self.0 {
            Backing::Disk(_) | Backing::Chain(_) => None,
            Backing::Memory(memory) => Some(memory.to_bytes()),
        }
    }
}

impl io::Read for &LockedFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &self.0 {
            Backing::Disk(file) => (&*file).read(buf),
            Backing::Memory(memory) => memory.read(buf),
            Backing::Chain(chain) => chain.read(buf),
        }
    }
}

impl io::Read for LockedFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self).read(buf)
    }
}

impl Seek for &LockedFile {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        match &self.0 {
            Backing::Disk(file) => (&*file).seek(position),
            Backing::Memory(memory) => memory.seek(position),
            Backing::Chain(chain) => chain.seek(position),
        }
    }
}

impl Seek for LockedFile {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        (&*self).seek(position)
    }
}

impl Write for LockedFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &self.0 {
            Backing::Disk(file) => (&*file).write(buf),
            Backing::Memory(memory) => memory.write(buf),
            Backing::Chain(chain) => chain.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for LockedFile {
    fn drop(&mut self) {
        // Explicit unlock also releases Unix locks briefly inherited by a
        // concurrent fork/exec. File close alone can leave those locks alive.
        // Destructors cannot return errors; close() reports unlock failures.
        let _ = self.unlock();
    }
}

fn lock(file: File) -> Result<LockedFile> {
    match file.try_lock() {
        Ok(()) => Ok(LockedFile::disk(file)),
        Err(TryLockError::WouldBlock) => Err(Error::Locked),
        Err(TryLockError::Error(error)) => Err(Error::Io(error)),
    }
}

/// Linux `EBADF`, the NFSv4 client's refusal of a write lock on a handle
/// opened only for reading (`lock_read_exclusive`).
#[cfg(unix)]
const EBADF: i32 = 9;

/// Takes the exclusive OS lock for `file`, a read-only handle opened from
/// `path`. A Linux NFSv4 client grants an exclusive (write) lock only on
/// state opened for writing and refuses the read-only handle with `EBADF`;
/// then a second handle to the same file, opened read-write but never read
/// or written, takes the lock and is returned to be held (and dropped)
/// with `file`. A busy lock is `Locked` on either handle. Every other
/// failure fails closed, including a write-capable open being refused and
/// `path` no longer naming `file`'s inode once the lock is held.
pub(crate) fn lock_read_exclusive(file: &File, path: &Path) -> Result<Option<File>> {
    lock_read_exclusive_with(file, path, &|file: &File| file.try_lock())
}

fn lock_read_exclusive_with(
    file: &File,
    path: &Path,
    try_lock: &dyn Fn(&File) -> std::result::Result<(), TryLockError>,
) -> Result<Option<File>> {
    let error = match try_lock(file) {
        Ok(()) => return Ok(None),
        Err(TryLockError::WouldBlock) => return Err(Error::Locked),
        Err(TryLockError::Error(error)) => error,
    };
    #[cfg(unix)]
    if error.raw_os_error() == Some(EBADF) {
        use std::os::unix::fs::MetadataExt;
        let lock = OpenOptions::new().read(true).write(true).open(path)?;
        match try_lock(&lock) {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(Error::Locked),
            Err(TryLockError::Error(error)) => return Err(Error::Io(error)),
        }
        let (held, read) = (lock.metadata()?, file.metadata()?);
        if (held.dev(), held.ino()) != (read.dev(), read.ino()) {
            let _ = lock.unlock();
            return Err(Error::Io(io::Error::other(
                "the path no longer names the opened file",
            )));
        }
        return Ok(Some(lock));
    }
    #[cfg(not(unix))]
    let _ = path;
    Err(Error::Io(error))
}

/// The NFSv4 refusal (`EBADF` on the read-only handle's exclusive lock) is
/// injected; the write-capable fallback then locks on the local file system.
#[cfg(all(test, unix))]
mod read_exclusive_lock_tests {
    use super::*;
    use std::cell::Cell;

    fn nfs_refusal(calls: &Cell<u32>, file: &File) -> std::result::Result<(), TryLockError> {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            return Err(TryLockError::Error(io::Error::from_raw_os_error(EBADF)));
        }
        file.try_lock()
    }

    fn busy(path: &Path) -> bool {
        let peer = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        matches!(peer.try_lock(), Err(TryLockError::WouldBlock))
    }

    #[test]
    fn refused_read_only_lock_is_held_by_a_write_capable_handle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.vlite");
        std::fs::write(&path, b"bytes").unwrap();
        let file = File::open(&path).unwrap();
        let calls = Cell::new(0);
        let lock = lock_read_exclusive_with(&file, &path, &|f: &File| nfs_refusal(&calls, f))
            .unwrap()
            .expect("a lock-only handle");
        assert_eq!(calls.get(), 2);
        let held = LockedFile(Backing::Disk(file), Some(lock));
        assert!(busy(&path), "the exclusive lock excludes a peer");
        let mut bytes = Vec::new();
        let mut reader = &held;
        io::Read::read_to_end(&mut reader, &mut bytes).unwrap();
        assert_eq!(bytes, b"bytes", "reads use the read-only handle");
        drop(held);
        assert!(!busy(&path), "dropping the handle releases the lock");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"bytes",
            "the file is never written"
        );
    }

    #[test]
    fn a_busy_or_replaced_file_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.vlite");
        std::fs::write(&path, b"bytes").unwrap();
        let holder = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        holder.try_lock().unwrap();
        let file = File::open(&path).unwrap();
        let calls = Cell::new(0);
        let busy_result =
            lock_read_exclusive_with(&file, &path, &|f: &File| nfs_refusal(&calls, f));
        assert!(matches!(busy_result, Err(Error::Locked)), "{busy_result:?}");
        holder.unlock().unwrap();

        let replacement = dir.path().join("replacement");
        std::fs::write(&replacement, b"other").unwrap();
        let calls = Cell::new(0);
        let replaced = lock_read_exclusive_with(&file, &path, &|f: &File| {
            if calls.get() == 0 {
                std::fs::rename(&replacement, &path).unwrap();
            }
            nfs_refusal(&calls, f)
        });
        assert!(matches!(replaced, Err(Error::Io(_))), "{replaced:?}");
        assert!(!busy(&path), "the mismatched handle's lock is released");
    }

    #[test]
    fn other_lock_errors_do_not_fall_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.vlite");
        std::fs::write(&path, b"bytes").unwrap();
        let file = File::open(&path).unwrap();
        let calls = Cell::new(0);
        let result = lock_read_exclusive_with(&file, &path, &|_: &File| {
            calls.set(calls.get() + 1);
            Err(TryLockError::Error(io::Error::from_raw_os_error(5)))
        });
        assert!(matches!(result, Err(Error::Io(_))), "{result:?}");
        assert_eq!(calls.get(), 1, "no write-capable handle is opened");
    }
}

fn open_locked(path: &Path) -> Result<LockedFile> {
    if path.is_dir() {
        return Ok(LockedFile::chain(directory::open(
            path,
            directory::Access::Write,
        )?));
    }
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    lock(file)
}

/// Read-only handle under a shared OS lock: any number of shared holders
/// coexist (across processes too), but never alongside an exclusive writer.
fn open_shared(path: &Path) -> Result<LockedFile> {
    if path.is_dir() {
        return Ok(LockedFile::chain(directory::open(
            path,
            directory::Access::ReadShared,
        )?));
    }
    let file = OpenOptions::new().read(true).open(path)?;
    match file.try_lock_shared() {
        Ok(()) => Ok(LockedFile::disk(file)),
        Err(TryLockError::WouldBlock) => Err(Error::Locked),
        Err(TryLockError::Error(error)) => Err(Error::Io(error)),
    }
}

/// In-memory handles are `None` for life; file handles start `Full` until the
/// public constructors apply `Durability::default()`.
fn initial_durability(file: &LockedFile) -> Durability {
    if file.is_memory() {
        Durability::None
    } else {
        Durability::Full
    }
}

fn validate_dimensions(dimensions: usize) -> Result<()> {
    if !(1..=MAX_DIMENSIONS).contains(&dimensions) {
        return Err(Error::InvalidDimensions(dimensions));
    }
    Ok(())
}

fn validate_vector(dimensions: usize, vector: &[f32]) -> Result<()> {
    if vector.len() != dimensions {
        return Err(Error::DimensionMismatch {
            expected: dimensions,
            actual: vector.len(),
        });
    }
    if vector.iter().any(|value| !value.is_finite()) {
        return Err(Error::NonFiniteVector);
    }
    Ok(())
}

/// Validates the dense `vector` written to a collection of `precision`,
/// allocating nothing: in a float16 collection (P3a commit-time
/// canonicalization) a component that rounds to float16 infinity is
/// `NonFiniteVector`, exactly as a non-finite one is. Writers check every
/// value first and round only the copy that commits (`round_stored`).
fn validate_stored(
    dimensions: usize,
    precision: Option<compact::catalog::Precision>,
    vector: &[f32],
) -> Result<()> {
    validate_vector(dimensions, vector)?;
    if let Some(half @ compact::catalog::Precision::Float16) = precision
        && vector.iter().any(|&value| half.canonical(value).is_err())
    {
        return Err(Error::NonFiniteVector);
    }
    Ok(())
}

/// Rounds a validated dense `vector`, in place, to the value a collection
/// of `precision` stores: in a float16 collection each component by the
/// one binary16 conversion, so the log, installed state and every reader
/// hold the same bits; otherwise it is unchanged.
fn round_stored(precision: Option<compact::catalog::Precision>, vector: &mut [f32]) -> Result<()> {
    if let Some(half @ compact::catalog::Precision::Float16) = precision {
        for value in vector {
            *value = half.canonical(*value).map_err(|_| Error::NonFiniteVector)?;
        }
    }
    Ok(())
}

fn validate_settings(settings: &CollectionSettings) -> Result<()> {
    settings
        .validate()
        .map_err(Error::InvalidCollectionSettings)
}

impl Database {
    /// Creates a new graph-enabled format-v5 database without overwriting any
    /// existing path.
    ///
    /// The file contents are synced before returning. The caller is responsible
    /// for platform-specific parent-directory durability after creation.
    pub fn create(path: impl AsRef<Path>, dimensions: usize) -> Result<Self> {
        Self::create_with_options(path, dimensions, CreateOptions::default())
    }

    /// Creates a new database in an explicit format. `dimensions` applies to
    /// the `default` collection. V4/V5 draw a random nonzero lineage from the OS.
    /// V5 is graph-enabled; an explicit V3 or V4 creates a plain vector file.
    pub fn create_with_format(
        path: impl AsRef<Path>,
        dimensions: usize,
        format: FormatVersion,
    ) -> Result<Self> {
        Self::create_with_options(
            path,
            dimensions,
            CreateOptions {
                format: Some(format),
                ..CreateOptions::default()
            },
        )
    }

    /// Creates a new database with optional encryption and commit timestamps.
    /// The default format is V5 with `FLAG_GRAPH`, so every new file holds
    /// both vectors and property graphs. Either feature needs V5 (an explicit
    /// older format is rejected).
    pub fn create_with_options(
        path: impl AsRef<Path>,
        dimensions: usize,
        options: CreateOptions,
    ) -> Result<Self> {
        let path = path.as_ref();
        Self::create_backed(dimensions, options, |header| {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(path)?;
            let mut file = lock(file)?;
            file.write_all(header)?;
            file.sync_all()?;
            Ok(file)
        })?
        .with_durability(Durability::default())
    }

    /// Creates a new directory store at `path` (which must not exist): a
    /// `LOCK` file, a `MANIFEST` and write-ahead log segments, plus a
    /// checkpoint image once `checkpoint` (or the automatic threshold, see
    /// `set_checkpoint_threshold`) has run. `open`, `open_read_only` and the
    /// maintenance tools accept the directory wherever they accept a file.
    ///
    /// Directory stores are format V5 and may be encrypted; commit
    /// timestamps (`UnsupportedFeature`) and older formats
    /// (`UnsupportedVersion`) are rejected. A failure before the manifest
    /// is in place removes the directory again; once it is, the store is
    /// kept, and a failed directory sync (Unix) is
    /// `PublicationIndeterminate`.
    pub fn create_directory(
        path: impl AsRef<Path>,
        dimensions: usize,
        options: CreateOptions,
    ) -> Result<Self> {
        if options.commit_timestamps {
            return Err(Error::UnsupportedFeature(format::FLAG_TIMESTAMPS));
        }
        match options.format {
            None | Some(FormatVersion::V5) => {}
            Some(FormatVersion::V4) => return Err(Error::UnsupportedVersion(format::V4)),
            Some(FormatVersion::V3) => {
                return Err(Error::UnsupportedVersion(format::CURRENT_VERSION));
            }
        }
        let path = path.as_ref();
        Self::create_backed(dimensions, options, |header| {
            Ok(LockedFile::chain(directory::create(path, header)?))
        })?
        .with_durability(Durability::default())
    }

    /// Creates a database held entirely in memory (no file, no lock): the
    /// WebAssembly backend and `vlite-server --durability none`. Formats
    /// follow `create_with_options` (graph-enabled V5 by default). Its
    /// durability is `Durability::None`: commits are durable only as far as
    /// the caller persists `to_bytes()`.
    pub fn create_in_memory(dimensions: usize, options: CreateOptions) -> Result<Self> {
        Self::create_backed(dimensions, options, |header| {
            Ok(LockedFile::memory(header.to_vec()))
        })
    }

    /// Opens a database from a complete byte image (as produced by `to_bytes`,
    /// `backup` or a closed file). Corrupt or incomplete images are rejected.
    /// The handle is in memory (`Durability::None`); nothing is written back.
    pub fn open_from_bytes(bytes: Vec<u8>, key: Option<&EncryptionKey>) -> Result<Self> {
        Self::open_backed(LockedFile::memory(bytes), key)
    }

    /// The full committed byte image of an in-memory database, or `None` for a
    /// file-backed one. Opening it with `open_from_bytes` reproduces the state.
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        self.file.memory_bytes()
    }

    fn create_backed(
        dimensions: usize,
        options: CreateOptions,
        make: impl FnOnce(&[u8]) -> Result<LockedFile>,
    ) -> Result<Self> {
        validate_dimensions(dimensions)?;
        let featured = options.encryption.is_some() || options.commit_timestamps;
        let format = match (options.format, featured) {
            (None | Some(FormatVersion::V5), _) => FormatVersion::V5,
            (Some(_), true) => {
                return Err(Error::InvalidEncryptionOptions(
                    "encryption and commit timestamps require format V5",
                ));
            }
            (Some(format), false) => format,
        };
        let mut flags = 0u16;
        let mut cipher = None;
        if let Some(key) = &options.encryption {
            flags |= format::FLAG_ENCRYPTED;
            cipher = Some(crypto::Cipher::create(key)?);
        }
        if options.commit_timestamps {
            flags |= format::FLAG_TIMESTAMPS;
        }
        let (version, lineage, header) = match format {
            FormatVersion::V3 => (format::CURRENT_VERSION, None, format::header(dimensions)),
            FormatVersion::V4 => {
                let lineage = format::new_lineage()?;
                (
                    format::V4,
                    Some(lineage),
                    format::header_v4(dimensions, lineage, 0),
                )
            }
            FormatVersion::V5 => {
                flags |= format::FLAG_GRAPH;
                let lineage = format::new_lineage()?;
                (
                    format::V5,
                    Some(lineage),
                    format::header_v5_flags(dimensions, lineage, 0, flags, cipher.as_ref()),
                )
            }
        };
        let file = make(&header)?;
        Ok(Self {
            flusher: None,
            durability: initial_durability(&file),
            file,
            log_scan: Default::default(),
            version,
            lineage,
            sequence: 0,
            #[cfg(feature = "server")]
            history_floor: 0,
            end: header.len() as u64,
            poisoned: false,
            group_active: false,
            #[cfg(feature = "server")]
            commit_meter: None,
            #[cfg(feature = "server")]
            reader_cut: None,
            snapshot_readers: Default::default(),
            snapshot_retained_bytes: Default::default(),
            #[cfg(test)]
            fail_next_group_sync: false,
            #[cfg(test)]
            fail_flusher_after_commit: false,
            collections: BTreeMap::from([(
                0,
                Collection::empty(
                    "default".into(),
                    dimensions,
                    CollectionSettings::default(),
                    None,
                ),
            )]),
            rebuild: None,
            imports: import::Registry::default(),
            collection_high: 0,
            flags,
            cipher,
            commit_times: Vec::new(),
            clock: None,
            read_only: false,
            graph: (flags & format::FLAG_GRAPH != 0).then(property_graph::engine::GraphState::new),
            graph_clock: 0,
            compact_skipped: Default::default(),
        })
    }

    /// Opens an existing database, validating every record without modifying it.
    ///
    /// Corrupt files and incomplete trailing writes are rejected, not truncated.
    /// Encrypted files need `open_encrypted`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_inner(path.as_ref(), None)?.with_open_durability()
    }

    /// Opens an encrypted database. A wrong key is `EncryptionKeyMismatch`
    /// (never garbage data); an unencrypted file is `NotEncrypted`.
    pub fn open_encrypted(path: impl AsRef<Path>, key: &EncryptionKey) -> Result<Self> {
        Self::open_inner(path.as_ref(), Some(key))?.with_open_durability()
    }

    fn open_inner(path: &Path, key: Option<&EncryptionKey>) -> Result<Self> {
        Self::open_backed(open_locked(path)?, key)
    }

    /// Opens an existing database for reading only, under a shared OS lock.
    ///
    /// Any number of read-only handles may be open at once, in this process
    /// or in others, and each serves concurrent `&self` reads from multiple
    /// threads. While at least one is open, `open` (the exclusive writer)
    /// returns `Locked`; while a writer is open, this returns `Locked`. Each
    /// handle sees the committed state at open time; reopen to observe later
    /// commits. Validation matches `open`: an incomplete tail is rejected and
    /// never repaired. Commits return `ReadOnly` without touching the file.
    /// In-memory ANN indexes may still be built; the datafile is never written.
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_read_only_inner(path.as_ref(), None)
    }

    /// Encrypted variant of `open_read_only`.
    pub fn open_read_only_encrypted(path: impl AsRef<Path>, key: &EncryptionKey) -> Result<Self> {
        Self::open_read_only_inner(path.as_ref(), Some(key))
    }

    fn open_read_only_inner(path: &Path, key: Option<&EncryptionKey>) -> Result<Self> {
        let mut database = Self::open_backed(open_shared(path)?, key)?;
        database.read_only = true;
        database.with_open_durability()
    }

    fn with_open_durability(mut self) -> Result<Self> {
        self.set_durability_inner(Durability::default())?;
        Ok(self)
    }

    /// Whether this handle came from `open_read_only`.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Derived blocks of a compact image that open skipped (and reported
    /// through `log`); the server also keeps the report in its admin log.
    #[cfg_attr(not(feature = "server"), allow(dead_code))]
    pub(crate) fn compact_skipped(&self) -> &compact::Skips {
        &self.compact_skipped
    }

    #[cfg(test)]
    fn compact_base_matches(loaded: &format::Loaded) -> bool {
        let Some(generation) = &loaded.compact_generation else {
            return true;
        };
        let Some(compact_base) = &loaded.compact_base else {
            return false;
        };
        for &id in loaded.collections.keys() {
            if generation.has_collection(id) {
                let view = generation.view(id);
                let Some(base_rows) = compact_base.get(&id) else {
                    return false;
                };
                if view.len() != base_rows.len()
                    || base_rows
                        .iter()
                        .enumerate()
                        .any(|(row, (&id, &(revision, expiry)))| {
                            view.id(row) != Some(id)
                                || view.revision(row) != Some(revision)
                                || view.expiry(row) != Some(expiry)
                        })
                {
                    return false;
                }
            }
        }
        true
    }

    fn open_backed(mut file: LockedFile, key: Option<&EncryptionKey>) -> Result<Self> {
        let loaded = format::load_with(&mut file, key)?;
        if loaded.incomplete_bytes != 0 {
            return Err(Error::IncompleteTail {
                offset: loaded.end,
                bytes: loaded.incomplete_bytes,
            });
        }
        #[cfg(test)]
        let compact_records = loaded
            .compact_generation
            .as_ref()
            .is_some_and(|generation| {
                loaded
                    .collections
                    .keys()
                    .any(|&id| generation.has_collection(id))
            });
        #[cfg(test)]
        if !Self::compact_base_matches(&loaded) {
            return Err(Error::UnsupportedFeature(format::FLAG_COMPACT));
        }
        let imports = import::Registry::from_markers(&loaded.imports);
        Ok(Self {
            flusher: None,
            durability: initial_durability(&file),
            file,
            log_scan: Default::default(),
            version: loaded.version,
            lineage: loaded.lineage,
            sequence: loaded.sequence,
            #[cfg(feature = "server")]
            history_floor: loaded.history_floor,
            end: loaded.end,
            poisoned: false,
            group_active: false,
            #[cfg(feature = "server")]
            commit_meter: None,
            #[cfg(feature = "server")]
            reader_cut: None,
            snapshot_readers: Default::default(),
            snapshot_retained_bytes: Default::default(),
            #[cfg(test)]
            fail_next_group_sync: false,
            #[cfg(test)]
            fail_flusher_after_commit: false,
            collections: loaded
                .collections
                .into_iter()
                .map(|(id, collection)| -> Result<_> {
                    let collection = Collection::from_loaded(collection);
                    #[cfg(test)]
                    let collection = {
                        let mut collection = collection;
                        if let Some(generation) = &loaded.compact_generation
                            && (generation.has_collection(id)
                                || (compact_records
                                    && loaded
                                        .compact_base
                                        .as_ref()
                                        .and_then(|rows| rows.get(&id))
                                        .is_some_and(BTreeMap::is_empty)))
                        {
                            let records = collection.records.resident()?.clone();
                            collection.records = records::CollectionRecords::compact_from_replay(
                                generation.view(id),
                                &records,
                                &collection.revisions,
                                &collection.expiries,
                                loaded.sequence,
                            )?;
                        }
                        collection
                    };
                    Ok((id, collection))
                })
                .collect::<Result<_>>()?,
            rebuild: None,
            imports,
            collection_high: loaded.collection_high,
            flags: loaded.flags,
            cipher: loaded.cipher,
            commit_times: loaded.commit_times,
            clock: None,
            read_only: false,
            graph: loaded.graph,
            graph_clock: 0,
            compact_skipped: loaded.compact_skipped,
        })
    }

    /// Destructively discards only a structurally incomplete trailing frame.
    ///
    /// Back up the closed file first. Truncation of an acknowledged last commit
    /// cannot be distinguished from an interrupted write. Calling this method
    /// explicitly accepts that potential data loss. Complete corrupt frames
    /// are never repaired. A failed repair sync has an indeterminate outcome.
    /// Encrypted files need `discard_incomplete_tail_encrypted`.
    pub fn discard_incomplete_tail(path: impl AsRef<Path>) -> Result<RepairReport> {
        Self::discard_tail_inner(path.as_ref(), None)
    }

    pub fn discard_incomplete_tail_encrypted(
        path: impl AsRef<Path>,
        key: &EncryptionKey,
    ) -> Result<RepairReport> {
        Self::discard_tail_inner(path.as_ref(), Some(key))
    }

    fn discard_tail_inner(path: &Path, key: Option<&EncryptionKey>) -> Result<RepairReport> {
        let mut file = open_locked(path)?;
        let loaded = format::load_with(&mut file, key)?;
        #[cfg(test)]
        if compact::source::enabled() && loaded.flags & format::FLAG_COMPACT != 0 {
            return Err(Error::UnsupportedFeature(format::FLAG_COMPACT));
        }
        let report = RepairReport {
            discarded_bytes: loaded.incomplete_bytes,
            retained_commits: loaded.sequence,
        };
        if loaded.incomplete_bytes != 0 {
            file.set_len(loaded.end)
                .and_then(|()| file.sync_all())
                .map_err(Error::RepairIndeterminate)?;
        }
        Ok(report)
    }

    /// Dimensions of the `default` collection.
    pub fn dimensions(&self) -> usize {
        self.default_state().dimensions
    }

    pub fn format_version(&self) -> u32 {
        self.version
    }

    /// Random nonzero file-family identity of a v4 database; None for v1–v3.
    /// Compaction, upgrade and restore assign a new lineage.
    pub fn lineage(&self) -> Option<u64> {
        self.lineage
    }

    /// Live records in the `default` collection.
    pub fn len(&self) -> usize {
        self.default_state().records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.default_state().records.is_empty()
    }

    pub(crate) fn default_state(&self) -> &Collection {
        self.state(0)
    }

    /// Collection handles guarantee that their ID is live.
    fn state(&self, collection: u16) -> &Collection {
        &self.collections[&collection]
    }

    fn state_mut(&mut self, collection: u16) -> &mut Collection {
        self.collections
            .get_mut(&collection)
            .expect("collection handles reference live collections")
    }

    fn ensure_healthy(&self) -> Result<()> {
        if self.poisoned
            || self
                .flusher
                .as_ref()
                .is_some_and(durability::Flusher::failed)
        {
            return Err(Error::Poisoned);
        }
        Ok(())
    }

    fn ensure_resident_in(&self, collection: u16) -> Result<()> {
        self.ensure_healthy()?;
        self.state(collection).records.resident()?;
        Ok(())
    }

    fn ensure_mutable_in(&self, collection: u16) -> Result<()> {
        self.ensure_healthy()?;
        if self.state(collection).records.is_compact() {
            return Ok(());
        }
        self.state(collection).records.resident()?;
        Ok(())
    }

    fn ensure_all_resident(&self) -> Result<()> {
        self.ensure_healthy()?;
        for state in self.collections.values() {
            state.records.resident()?;
        }
        Ok(())
    }

    /// Whether this handle refuses all further operations (a failed commit
    /// or a failed periodic sync). Close and reopen.
    pub fn is_poisoned(&self) -> bool {
        self.ensure_healthy().is_err()
    }

    /// The handle's current durability mode: `Durability::default()`
    /// (`Periodic`, 60 s) for file-backed handles unless changed, and always
    /// `Durability::None` for in-memory handles.
    pub fn durability(&self) -> Durability {
        self.durability
    }

    /// Selects when commits reach stable storage for this open handle; the
    /// setting is not persisted and every file open starts in
    /// `Durability::default()` (`Periodic` every 60 s since v0.5.1).
    ///
    /// `Periodic` acknowledges a commit once its frame is written to the file
    /// (the OS page cache, which survives a process crash) and syncs from a
    /// background thread at most once per interval, so an OS crash or power
    /// loss may lose a suffix of acknowledged commits. `Full` syncs every
    /// commit before acknowledging it. Switching away from `Periodic` (or
    /// `close`) first syncs everything written. A failed periodic sync
    /// poisons the handle. Read-only handles accept `Full` and `Periodic`
    /// but never write, so neither has an effect on them.
    ///
    /// `None` (in memory only) is the fixed mode of in-memory handles:
    /// file-backed handles reject it, and in-memory handles reject `Full`
    /// and `Periodic`, both with `InvalidDurability`, so a handle never
    /// claims a durability it cannot provide.
    pub fn set_durability(&mut self, durability: Durability) -> Result<()> {
        for state in self.collections.values() {
            state.records.resident()?;
        }
        self.set_durability_inner(durability)
    }

    fn set_durability_inner(&mut self, durability: Durability) -> Result<()> {
        durability.validate()?;
        match (self.file.is_memory(), durability) {
            (true, Durability::None) | (false, Durability::Full | Durability::Periodic { .. }) => {}
            (true, _) => {
                return Err(Error::InvalidDurability(
                    "in-memory databases are never persisted; only Durability::None applies",
                ));
            }
            (false, _) => {
                return Err(Error::InvalidDurability(
                    "Durability::None is only valid for in-memory databases",
                ));
            }
        }
        self.ensure_healthy()?;
        if let Some(flusher) = self.flusher.take()
            && let Err(error) = flusher.shutdown()
        {
            self.poisoned = true;
            return Err(Error::CommitIndeterminate(error));
        }
        if let Durability::Periodic { interval } = durability
            && !self.read_only
        {
            self.flusher = Some(durability::Flusher::start(
                self.file.try_clone()?,
                interval,
            )?);
        }
        self.durability = durability;
        Ok(())
    }

    /// Consuming builder form of `set_durability`, for example
    /// `Database::open(path)?.with_durability(Durability::periodic(interval)?)?`.
    pub fn with_durability(mut self, durability: Durability) -> Result<Self> {
        self.set_durability(durability)?;
        Ok(self)
    }

    /// Forces every acknowledged commit to stable storage now. A no-op under
    /// `Durability::Full` (each commit is already synced), for read-only
    /// handles, and under `Durability::None` (there is no storage). A sync failure returns `CommitIndeterminate`
    /// and poisons the handle.
    pub fn sync(&self) -> Result<()> {
        self.ensure_all_resident()?;
        match &self.flusher {
            Some(flusher) => flusher.sync_now().map_err(Error::CommitIndeterminate),
            None => Ok(()),
        }
    }

    /// Acknowledged commits not yet covered by a completed sync (always 0
    /// under `Durability::Full`).
    pub fn unsynced_commits(&self) -> u64 {
        self.flusher
            .as_ref()
            .map_or(0, durability::Flusher::pending)
    }

    // ---------------------------------------------------------- directory store

    /// Whether this handle is a directory store (`create_directory`).
    pub fn is_directory(&self) -> bool {
        self.file.is_chain()
    }

    /// Sets the active-log size (bytes of commit frames) at which a directory
    /// store starts a background checkpoint; `None` disables automatic
    /// checkpoints. Defaults to `DEFAULT_CHECKPOINT_BYTES`. A no-op for
    /// single-file and in-memory databases.
    pub fn set_checkpoint_threshold(&mut self, bytes: Option<u64>) {
        if let Some(chain) = self.file.chain_mut() {
            chain.threshold = bytes;
        }
    }

    /// Checkpoints a directory store now and waits for it: the active log is
    /// sealed behind a fresh one, the sealed history is folded into a new
    /// image (revisions, lineage and compare-and-set state are kept), and
    /// the replaced files are removed. Commits continue while an automatic
    /// checkpoint builds; this call blocks until the image is installed.
    ///
    /// Returns the image's history floor (the last commit it holds), or
    /// `None` when there was nothing to checkpoint or the handle is not a
    /// directory store. Change-feed cursors older than the floor then get
    /// `CursorBeforeHistory`.
    pub fn checkpoint(&mut self) -> Result<Option<u64>> {
        self.ensure_all_resident()?;
        if !self.file.is_chain() {
            return Ok(None);
        }
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        self.finish_checkpoint(true)?;
        if !self.start_checkpoint()? {
            return Ok(None);
        }
        self.finish_checkpoint(true)
    }

    /// Seals the active log and starts the background image build. Returns
    /// whether a build started.
    fn start_checkpoint(&mut self) -> Result<bool> {
        if self.sequence == 0 {
            return Ok(false);
        }
        let floor = self.sequence;
        let cipher = self.cipher.clone();
        let graph_now = self.graph_now();
        let Some(chain) = self.file.chain_mut() else {
            return Ok(false);
        };
        let sealed = match chain.rotate() {
            Ok(Some(sealed)) => sealed,
            Ok(None) => return Ok(false),
            Err(error) => {
                if matches!(error, Error::CommitIndeterminate(_)) {
                    self.poisoned = true;
                }
                return Err(error);
            }
        };
        // New commits land in the fresh segment; the flusher must sync it.
        if let Some(flusher) = self.flusher.take() {
            if let Err(error) = flusher.shutdown() {
                self.poisoned = true;
                return Err(Error::CommitIndeterminate(error));
            }
            if let Durability::Periodic { interval } = self.durability {
                match self.file.try_clone().map_err(Error::from).and_then(|file| {
                    durability::Flusher::start(file, interval).map_err(Error::from)
                }) {
                    Ok(flusher) => self.flusher = Some(flusher),
                    Err(error) => {
                        self.poisoned = true;
                        return Err(error);
                    }
                }
            }
        }
        if let Some(chain) = self.file.chain_mut() {
            chain.spawn(sealed, floor, cipher, graph_now)?;
        }
        Ok(true)
    }

    /// The clock for a graph write or checkpoint: the current time,
    /// but never earlier than one used before. A checkpoint image drops the
    /// graph entities due at its clock while the open state keeps them until
    /// the next graph write reclaims them, so that write must not use an
    /// earlier clock.
    pub(crate) fn graph_now(&mut self) -> u64 {
        self.graph_clock = self.graph_clock.max(current_time_ms());
        self.graph_clock
    }

    /// Installs a finished background build (waiting for it with `wait`).
    /// Returns the installed image's floor.
    fn finish_checkpoint(&mut self, wait: bool) -> Result<Option<u64>> {
        let Some(chain) = self.file.chain_mut() else {
            return Ok(None);
        };
        let Some((built, sealed)) = chain.take_build(wait) else {
            return Ok(None);
        };
        let built = built?;
        let floor = built.floor;
        let (end, flags) = chain.install(built, sealed)?;
        self.end = end;
        self.flags = flags;
        #[cfg(feature = "server")]
        {
            self.history_floor = floor;
        }
        Ok(Some(floor))
    }

    /// Automatic checkpoint step after a successful commit. Never fails the
    /// commit: a failed build is retried at the next threshold crossing.
    fn checkpoint_after_commit(&mut self) {
        if self.group_active || self.read_only || self.poisoned {
            return;
        }
        let Some(chain) = self.file.chain_mut() else {
            return;
        };
        if chain.worker_finished() {
            let _ = self.finish_checkpoint(false);
        }
        if self
            .file
            .chain_mut()
            .is_some_and(directory::Chain::wants_checkpoint)
        {
            let _ = self.start_checkpoint();
        }
    }

    fn next_sequence(&self) -> Result<u64> {
        self.sequence.checked_add(1).ok_or(Error::SequenceExhausted)
    }

    /// Returns a record, or None when its ID does not exist.
    pub fn get(&self, id: u64) -> Result<Option<&Record>> {
        self.get_in(0, id)
    }

    fn get_in(&self, collection: u16, id: u64) -> Result<Option<&Record>> {
        self.get_at_in(collection, id, current_time_ms())
    }

    fn get_at_in(&self, collection: u16, id: u64, now_ms: u64) -> Result<Option<&Record>> {
        self.ensure_healthy()?;
        let state = self.state(collection);
        state.records.get_at(id, now_ms, &state.expiries)
    }

    pub fn get_at(&self, id: u64, now_ms: u64) -> Result<Option<&Record>> {
        self.get_at_in(0, id, now_ms)
    }

    /// Current revision of a live record, or None when it does not exist.
    ///
    /// A revision is the commit sequence that last put the record. It is
    /// derived from the log on open, so it survives reopen on every format,
    /// is strictly increasing per ID, and is never reused by a later put.
    /// It changes when a file is compacted, upgraded or restored.
    pub fn revision(&self, id: u64) -> Result<Option<u64>> {
        self.revision_in(0, id)
    }

    fn revision_in(&self, collection: u16, id: u64) -> Result<Option<u64>> {
        self.ensure_healthy()?;
        let state = self.state(collection);
        #[cfg(test)]
        if let Some((revision, deleted)) = state.records.compact_overlay_revision(id) {
            return Ok((!deleted).then_some(revision));
        }
        Ok(state.revisions.get(&id).copied())
    }

    /// Durably replaces one record's vector and opaque payload, clearing any metadata.
    pub fn put(&mut self, id: u64, vector: &[f32], payload: &[u8]) -> Result<()> {
        self.put_with_metadata(id, vector, payload, &Metadata::new())
    }

    /// Replaces the entire vector, payload and metadata map. Nonempty metadata requires v3.
    pub fn put_with_metadata(
        &mut self,
        id: u64,
        vector: &[f32],
        payload: &[u8],
        metadata: &Metadata,
    ) -> Result<()> {
        self.put_in(0, id, vector, payload, metadata, Expected::Any)
            .map(|_| ())
    }

    /// Durably puts a record with an optional absolute Unix-millisecond expiry. Requires v5.
    pub fn put_with_expiry(
        &mut self,
        id: u64,
        vector: &[f32],
        payload: &[u8],
        metadata: &Metadata,
        expires_at_ms: Option<u64>,
    ) -> Result<u64> {
        self.put_with_expiry_in(
            0,
            id,
            vector,
            payload,
            metadata,
            expires_at_ms,
            Expected::Any,
        )
    }

    /// Expiry of an existing record, or None for missing/non-expiring records.
    pub fn expires_at(&self, id: u64) -> Result<Option<u64>> {
        self.ensure_healthy()?;
        Ok(self.default_state().expiries.get(&id).copied())
    }

    /// Updates only metadata; vector and payload bytes are not rewritten. Requires v5.
    pub fn update_metadata(&mut self, id: u64, metadata: &Metadata) -> Result<u64> {
        self.update_metadata_in(0, id, metadata, Expected::Any)
    }

    /// Exact search using a caller-supplied Unix-millisecond clock.
    pub fn search_filtered_with_metric_at(
        &self,
        query: &[f32],
        k: usize,
        conditions: &[Condition],
        metric: DistanceMetric,
        now_ms: u64,
    ) -> Result<Vec<SearchHit>> {
        self.search_in_at(
            0,
            query,
            k,
            conditions,
            metric,
            now_ms,
            &mut SearchStats::default(),
        )
    }

    /// Conditional put. Input validation happens first; a failed precondition
    /// then returns `RevisionMismatch { current }` without writing. On success
    /// returns the record's new revision, acknowledged only after sync.
    pub fn put_with_metadata_if(
        &mut self,
        id: u64,
        vector: &[f32],
        payload: &[u8],
        metadata: &Metadata,
        expected: Expected,
    ) -> Result<u64> {
        self.put_in(0, id, vector, payload, metadata, expected)
    }

    #[allow(clippy::too_many_arguments)]
    fn put_with_expiry_in(
        &mut self,
        collection: u16,
        id: u64,
        vector: &[f32],
        payload: &[u8],
        metadata: &Metadata,
        expiry: Option<u64>,
        expected: Expected,
    ) -> Result<u64> {
        self.ensure_mutable_in(collection)?;
        if self.version < format::V5 {
            return Err(Error::ExpiryRequiresUpgrade);
        }
        let state = self.state(collection);
        validate_stored(state.dimensions, state.precision, vector)?;
        if payload.len() > MAX_PAYLOAD_BYTES {
            return Err(Error::PayloadTooLarge(payload.len()));
        }
        metadata::validate(metadata)?;
        if metadata::contains_geo(metadata) && self.version < format::V5 {
            return Err(Error::ExpiryRequiresUpgrade);
        }
        expected.check(state.revisions.get(&id).copied())?;
        if expiry.is_some() && self.is_attached(collection, id) {
            return Err(Error::GraphAttachedRecordExpiry);
        }
        let mut vector = vector.to_vec();
        round_stored(state.precision, &mut vector)?;
        let writer = self.next_frame_writer()?;
        let mut frame = writer.put_with_expiry(collection, id, &vector, payload, metadata, expiry);
        let record = Record {
            vector,
            payload: payload.to_vec(),
            metadata: metadata.clone(),
        };
        let sequence = self.commit_encoded(writer, &mut frame)?;
        self.apply(collection, id, Some(record), sequence, expiry)?;
        Ok(sequence)
    }

    fn update_metadata_in(
        &mut self,
        collection: u16,
        id: u64,
        metadata: &Metadata,
        expected: Expected,
    ) -> Result<u64> {
        self.ensure_mutable_in(collection)?;
        if self.version < format::V5 {
            return Err(Error::ExpiryRequiresUpgrade);
        }
        metadata::validate(metadata)?;
        if metadata::contains_geo(metadata) && self.version < format::V5 {
            return Err(Error::ExpiryRequiresUpgrade);
        }
        let current = self.state(collection).revisions.get(&id).copied();
        expected.check(current)?;
        if current.is_none() {
            return Err(Error::RevisionMismatch { current: None });
        }
        let writer = self.next_frame_writer()?;
        let mut frame = writer.metadata(collection, id, metadata);
        let sequence = self.commit_encoded(writer, &mut frame)?;
        let applied =
            self.state_mut(collection)
                .apply_metadata_committed(id, metadata.clone(), sequence);
        if let Err(error) = applied {
            self.poisoned = true;
            return Err(error);
        }
        self.touch_graph_record(collection, id, sequence);
        Ok(sequence)
    }

    fn put_in(
        &mut self,
        collection: u16,
        id: u64,
        vector: &[f32],
        payload: &[u8],
        metadata: &Metadata,
        expected: Expected,
    ) -> Result<u64> {
        self.ensure_mutable_in(collection)?;
        let state = self.state(collection);
        validate_stored(state.dimensions, state.precision, vector)?;
        if payload.len() > MAX_PAYLOAD_BYTES {
            return Err(Error::PayloadTooLarge(payload.len()));
        }
        metadata::validate(metadata)?;
        if metadata::contains_geo(metadata) && self.version < format::V5 {
            return Err(Error::ExpiryRequiresUpgrade);
        }
        if !metadata.is_empty() && self.version < 3 {
            return Err(Error::MetadataRequiresUpgrade);
        }
        expected.check(state.revisions.get(&id).copied())?;
        let mut vector = vector.to_vec();
        round_stored(state.precision, &mut vector)?;
        let writer = self.next_frame_writer()?;
        // Allocate the short-lived frame before the resident payload so
        // repeated puts can reuse the frame's storage.
        let mut frame = writer.put(collection, id, &vector, payload, metadata);
        let record = Record {
            vector,
            payload: payload.to_vec(),
            metadata: metadata.clone(),
        };
        let sequence = self.commit_encoded(writer, &mut frame)?;
        self.apply(collection, id, Some(record), sequence, None)?;
        Ok(sequence)
    }

    /// Durably deletes one record. Missing IDs return false without a commit.
    pub fn delete(&mut self, id: u64) -> Result<bool> {
        self.delete_in(0, id, Expected::Any)
    }

    /// Conditional delete. A failed precondition returns `RevisionMismatch`
    /// without writing; `Expected::Absent` on a missing ID returns false.
    pub fn delete_if(&mut self, id: u64, expected: Expected) -> Result<bool> {
        self.delete_in(0, id, expected)
    }

    fn delete_in(&mut self, collection: u16, id: u64, expected: Expected) -> Result<bool> {
        self.ensure_mutable_in(collection)?;
        let current = self.state(collection).revisions.get(&id).copied();
        expected.check(current)?;
        if current.is_none() {
            return Ok(false);
        }
        if self.is_attached(collection, id) {
            return Err(Error::GraphAttachedRecord);
        }
        let sequence = self.next_sequence()?;
        let frame = format::record_frame(sequence, collection, id, None);
        self.commit_frame(sequence, &frame)?;
        self.apply(collection, id, None, sequence, None)?;
        Ok(true)
    }

    /// Validates all operations, appends one atomic frame, then syncs once.
    ///
    /// No operation becomes visible until the entire frame is durably committed.
    /// Duplicate IDs execute in order; an empty batch is a no-op on either format.
    /// Any write/sync failure is indeterminate for the entire batch and poisons
    /// this handle. A complete batch may reappear after an unacknowledged failure.
    pub fn write_batch(&mut self, operations: &[Mutation]) -> Result<()> {
        self.write_batch_in(0, operations)
    }

    fn write_batch_in(&mut self, collection: u16, operations: &[Mutation]) -> Result<()> {
        self.ensure_mutable_in(collection)?;
        if operations.is_empty() {
            return Ok(());
        }
        if self.version < 2 {
            return Err(Error::BatchRequiresUpgrade);
        }
        let body_bytes = self.validate_batch(collection, operations)?;
        self.ensure_no_attached_delete(collection, operations)?;
        let writer = self.next_frame_writer()?;
        let operations = self.stored_batch(collection, operations)?;
        let mut frame = writer.batch(collection, &operations, body_bytes, None);
        let sequence = self.commit_encoded(writer, &mut frame)?;
        self.apply_batch(collection, &operations, sequence)?;
        Ok(())
    }

    /// Check one submitted row before rounding, and return its encoded size.
    /// Imports must count only accepted rows against the batch byte limit.
    fn validate_batch_entry(&self, state: &Collection, operation: &Mutation) -> Result<usize> {
        let (vector, payload, metadata) = match operation {
            Mutation::Put {
                vector, payload, ..
            } => (vector, payload, None),
            Mutation::PutWithMetadata {
                vector,
                payload,
                metadata,
                ..
            } => (vector, payload, Some(metadata)),
            Mutation::Delete { .. } => return Ok(16),
        };
        validate_stored(state.dimensions, state.precision, vector)?;
        if payload.len() > MAX_PAYLOAD_BYTES {
            return Err(Error::PayloadTooLarge(payload.len()));
        }
        let mut bytes = 16 + vector.len() * 4 + payload.len();
        if let Some(metadata) = metadata {
            bytes += 4 + metadata::validate(metadata)?;
            if metadata::contains_geo(metadata) && self.version < format::V5 {
                return Err(Error::ExpiryRequiresUpgrade);
            }
            if self.version < 3 {
                return Err(Error::MetadataRequiresUpgrade);
            }
        }
        Ok(bytes)
    }

    /// Returns the encoded batch body length, allocating nothing: every
    /// operation and the batch limits are checked, in order, before a
    /// float16 collection's rounded copy exists (`stored_batch`).
    fn validate_batch(&self, collection: u16, operations: &[Mutation]) -> Result<usize> {
        if operations.len() > MAX_BATCH_OPERATIONS {
            return Err(Error::BatchTooLarge);
        }
        let state = self.state(collection);
        let mut body_bytes = 0usize;
        for operation in operations {
            let bytes = self.validate_batch_entry(state, operation)?;
            body_bytes = body_bytes.checked_add(bytes).ok_or(Error::BatchTooLarge)?;
            if body_bytes > MAX_BATCH_BYTES {
                return Err(Error::BatchTooLarge);
            }
        }
        Ok(body_bytes)
    }

    /// A batch `validate_batch` accepted, as the collection stores it:
    /// borrowed unchanged, or in a float16 collection one copy with each
    /// dense vector rounded (`round_stored`).
    fn stored_batch<'a>(
        &self,
        collection: u16,
        operations: &'a [Mutation],
    ) -> Result<std::borrow::Cow<'a, [Mutation]>> {
        let precision = self.state(collection).precision;
        if precision != Some(compact::catalog::Precision::Float16) {
            return Ok(std::borrow::Cow::Borrowed(operations));
        }
        let mut stored = operations.to_vec();
        for operation in &mut stored {
            if let Mutation::Put { vector, .. } | Mutation::PutWithMetadata { vector, .. } =
                operation
            {
                round_stored(precision, vector)?;
            }
        }
        Ok(std::borrow::Cow::Owned(stored))
    }

    fn apply_batch(
        &mut self,
        collection: u16,
        operations: &[Mutation],
        sequence: u64,
    ) -> Result<()> {
        for operation in operations {
            let (id, record) = match operation {
                Mutation::Put {
                    id,
                    vector,
                    payload,
                } => (
                    *id,
                    Some(Record {
                        vector: vector.clone(),
                        payload: payload.clone(),
                        metadata: Metadata::new(),
                    }),
                ),
                Mutation::PutWithMetadata {
                    id,
                    vector,
                    payload,
                    metadata,
                } => (
                    *id,
                    Some(Record {
                        vector: vector.clone(),
                        payload: payload.clone(),
                        metadata: metadata.clone(),
                    }),
                ),
                Mutation::Delete { id } => (*id, None),
            };
            self.apply(collection, id, record, sequence, None)?;
        }
        Ok(())
    }

    /// Atomically commits a chunk of rows plus its import checkpoint marker in
    /// one v4 batch frame, syncs once, then applies both. Callers (EPIC-008)
    /// validate rows, job state and contiguity first; the loader re-validates.
    pub(crate) fn commit_import_frame(
        &mut self,
        collection: u16,
        operations: &[Mutation],
        marker: &format::ImportMarker,
    ) -> Result<u64> {
        self.ensure_resident_in(collection)?;
        if self.version < format::V4 {
            return Err(Error::ImportsRequireUpgrade);
        }
        let body_bytes = self.validate_batch(collection, operations)?;
        let writer = self.next_frame_writer()?;
        let operations = self.stored_batch(collection, operations)?;
        let mut frame = writer.batch(collection, &operations, body_bytes, Some(marker));
        let sequence = self.commit_encoded(writer, &mut frame)?;
        self.apply_batch(collection, &operations, sequence)?;
        let name = &self.collections[&collection].name;
        self.imports.apply(collection, name, marker);
        Ok(sequence)
    }

    fn next_frame_writer(&self) -> Result<format::FrameWriter> {
        Ok(format::FrameWriter {
            sequence: self.next_sequence()?,
            reserve_anchor: self.has_commit_timestamps() && self.cipher.is_none(),
        })
    }

    fn commit_encoded(&mut self, writer: format::FrameWriter, bytes: &mut [u8]) -> Result<u64> {
        let frame = if writer.reserve_anchor {
            PendingFrame::ReservedAnchor(bytes)
        } else {
            PendingFrame::Bare(bytes)
        };
        self.commit_frame(writer.sequence, frame)?;
        Ok(writer.sequence)
    }

    fn commit_frame<'a>(
        &mut self,
        sequence: u64,
        frame: impl Into<PendingFrame<'a>>,
    ) -> Result<()> {
        if self.group_active || self.flusher.is_some() {
            self.commit_frame_with_sync(sequence, frame, |_| Ok(()))?;
            if let Some(flusher) = &self.flusher {
                #[cfg(test)]
                if self.fail_flusher_after_commit {
                    flusher.inject_sync_failure();
                }
                flusher.mark_written();
            }
        } else {
            self.commit_frame_with_sync(sequence, frame, LockedFile::sync_all)?;
        }
        self.checkpoint_after_commit();
        #[cfg(test)]
        if std::mem::take(&mut self.fail_flusher_after_commit) {
            let flusher = self.flusher.as_ref().expect("failpoint needs a flusher");
            assert!(flusher.sync_now().is_err());
            assert!(flusher.failed());
        }
        Ok(())
    }

    /// Installs a disposable writer's commit meter, once, before the handle
    /// serves (DD-009 S3). Every later frame is reserved against it.
    #[cfg(feature = "server")]
    pub(crate) fn install_commit_meter(&mut self, meter: Box<dyn CommitMeter>) -> Result<()> {
        if self.commit_meter.is_some() {
            return Err(Error::InvalidQuery("a commit meter is already installed"));
        }
        self.commit_meter = Some(meter);
        Ok(())
    }

    /// Internal owner-locked group of record mutations. Only put, delete,
    /// metadata update and batch operations may run inside this scope. The
    /// server must not release the owner lock or acknowledge any result until
    /// this returns successfully. Individual frames retain their recovery
    /// boundaries; a group is not one atomic transaction.
    #[cfg(any(feature = "server", test))]
    pub(crate) fn durable_group<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Result<T> {
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next_group_sync) {
            return self.durable_group_with_sync(f, |_| {
                Err(io::Error::other("injected group sync failure"))
            });
        }
        self.durable_group_with_sync(f, LockedFile::sync_all)
    }

    #[cfg(any(feature = "server", test))]
    fn durable_group_with_sync<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> T,
        sync: impl FnOnce(&LockedFile) -> io::Result<()>,
    ) -> Result<T> {
        self.ensure_all_resident()?;
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        if self.group_active {
            return Err(Error::InvalidQuery(
                "nested durability groups are not supported",
            ));
        }
        let sequence = self.sequence;
        self.group_active = true;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        self.group_active = false;
        let value = match result {
            Ok(value) => value,
            Err(panic) => {
                self.poisoned = true;
                std::panic::resume_unwind(panic);
            }
        };
        self.ensure_healthy()?;
        // Periodic durability: the flusher (or `sync`) covers group frames.
        if self.sequence != sequence
            && self.flusher.is_none()
            && let Err(error) = sync(&self.file)
        {
            self.poisoned = true;
            #[cfg(feature = "server")]
            if let Some(meter) = &self.commit_meter {
                meter.indeterminate();
            }
            return Err(Error::CommitIndeterminate(error));
        }
        self.checkpoint_after_commit();
        Ok(value)
    }

    fn commit_frame_with_sync<'a>(
        &mut self,
        sequence: u64,
        frame: impl Into<PendingFrame<'a>>,
        sync: impl FnOnce(&LockedFile) -> io::Result<()>,
    ) -> Result<()> {
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        let stamp = self.has_commit_timestamps().then(|| match &mut self.clock {
            Some(clock) => clock(),
            None => current_time_ms(),
        });
        let mut bytes;
        let output: &[u8] = match (frame.into(), stamp, &self.cipher) {
            (PendingFrame::ReservedAnchor(output), Some(now), None) => {
                let anchor = format::time_anchor_frame(sequence, now);
                output[..anchor.len()].copy_from_slice(&anchor);
                output
            }
            (PendingFrame::ReservedAnchor(_), _, _) => {
                unreachable!("only plaintext timestamped writes reserve an anchor")
            }
            (PendingFrame::Bare(frame), Some(now), cipher) => {
                // The anchor and commit share one append, but are sealed separately.
                bytes = format::time_anchor_frame(sequence, now);
                if let Some(cipher) = cipher {
                    bytes = cipher.seal_frame(&bytes)?;
                    bytes.extend_from_slice(&cipher.seal_frame(frame)?);
                } else {
                    bytes.extend_from_slice(frame);
                }
                &bytes
            }
            (PendingFrame::Bare(frame), None, Some(cipher)) => {
                bytes = cipher.seal_frame(frame)?;
                &bytes
            }
            (PendingFrame::Bare(frame), None, None) => frame,
        };
        // DD-009 S3, D-S8-2: the exact output is known and nothing is
        // appended yet; a refusal leaves the handle healthy.
        #[cfg(feature = "server")]
        if let Some(meter) = &self.commit_meter {
            meter
                .admit(sequence, output.len() as u64)
                .map_err(|refusal| Error::Io(io::Error::other(refusal)))?;
        }
        let result = append_and_sync(&mut self.file, self.end, output, sync);
        if let Err(error) = result {
            self.poisoned = true;
            #[cfg(feature = "server")]
            if let Some(meter) = &self.commit_meter {
                meter.indeterminate();
            }
            return Err(Error::CommitIndeterminate(error));
        }
        self.sequence = sequence;
        self.end += output.len() as u64;
        if let Some(now) = stamp {
            self.commit_times.push((sequence, now));
        }
        Ok(())
    }

    /// Key ID (non-secret fingerprint) of the encryption key, if encrypted.
    pub fn encryption_key_id(&self) -> Option<u64> {
        self.cipher.as_ref().map(|cipher| cipher.descriptor.key_id)
    }

    pub fn is_encrypted(&self) -> bool {
        self.cipher.is_some()
    }

    /// Hashes the complete encrypted image from this handle's open file.
    #[cfg(feature = "server")]
    pub(crate) fn maintenance_image(&self) -> crate::Result<(String, u64)> {
        use sha2::{Digest, Sha256};

        self.ensure_healthy()?;
        let Backing::Disk(file) = &self.file.0 else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "maintenance image requires a single disk file",
            )
            .into());
        };
        if !self.is_encrypted() {
            return Err(Error::NotEncrypted);
        }
        if !self.read_only {
            match &self.flusher {
                Some(flusher) => flusher.sync_now().map_err(Error::CommitIndeterminate)?,
                None => self.file.sync_all()?,
            }
        }

        let _scan = self.lock_log_scan()?;
        if file.metadata()?.len() != self.end {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "maintenance image length differs from the loaded end",
            )
            .into());
        }
        let mut reader = file;
        let position = reader.stream_position()?;
        let mut hash = Sha256::new();
        let copied = reader
            .seek(SeekFrom::Start(0))
            .and_then(|_| io::copy(&mut reader, &mut hash));
        reader.seek(SeekFrom::Start(position))?;
        let length = copied?;
        if length != self.end || file.metadata()?.len() != self.end {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "maintenance image length changed during the scan",
            )
            .into());
        }
        Ok((format!("{:x}", hash.finalize()), length))
    }

    /// Whether commits carry wall-clock timestamps (timestamp restore).
    pub fn has_commit_timestamps(&self) -> bool {
        self.flags & format::FLAG_TIMESTAMPS != 0
    }

    /// Replaces the commit timestamp source (deterministic tests, simulated time).
    pub fn set_commit_clock(&mut self, clock: CommitClock) {
        self.clock = Some(clock);
    }

    /// Cursor positioned at the current head: `changes_after` returns only
    /// commits made after this call. Needs format v4 or newer.
    pub fn feed_cursor(&self) -> Result<changes::FeedCursor> {
        for state in self.collections.values() {
            state.records.resident()?;
        }
        Ok(changes::FeedCursor {
            lineage: self.lineage.ok_or(Error::ChangeFeedRequiresUpgrade)?,
            sequence: self.sequence,
        })
    }

    /// Reads up to about `max_events` committed changes after `cursor`, cut on
    /// commit boundaries (a batch commit is never split). Reads the durable log,
    /// serializing scans so concurrent readers cannot move its shared cursor.
    /// It observes exactly what a crash would keep.
    /// Cost is one sequential scan of the log per call.
    pub fn changes_after(
        &self,
        cursor: &changes::FeedCursor,
        max_events: usize,
    ) -> Result<changes::ChangeBatch> {
        for state in self.collections.values() {
            state.records.resident()?;
        }
        self.lineage.ok_or(Error::ChangeFeedRequiresUpgrade)?;
        // Periodic durability: never publish commits a crash could lose.
        self.sync()?;
        let _scan = self.lock_log_scan()?;
        let mut file = &self.file;
        // This handle's open reported any skipped compact blocks.
        changes::read_changes(&mut file, None, self.cipher.as_ref(), cursor, max_events)
            .map(|(batch, _)| batch)
    }

    /// Cuts a log segment of commits after `after_sequence` for replication
    /// (see `ReplicaFollower`). `max_bytes` bounds the segment softly: whole
    /// commits are included until it is reached. Serialized with feed scans.
    pub fn export_log(&self, after_sequence: u64, max_bytes: usize) -> Result<LogSegment> {
        // Periodic durability: a replica must never get ahead of the primary.
        self.sync()?;
        let _scan = self.lock_log_scan()?;
        let mut file = &self.file;
        logops::read_segment(
            &mut file,
            None,
            self.cipher.as_ref(),
            after_sequence,
            max_bytes,
        )
        .map(|(segment, _)| segment)
    }

    fn lock_log_scan(&self) -> Result<std::sync::MutexGuard<'_, ()>> {
        self.log_scan
            .lock()
            .map_err(|error| io::Error::other(error.to_string()).into())
    }

    /// Replica apply step: appends whole, already-authenticated commits to this
    /// follower's own log, then replays the entire file to rebuild state.
    /// On any failure the file is truncated back and the old in-memory state
    /// is kept.
    pub(crate) fn replica_extend(
        &mut self,
        bytes: &[u8],
        expected_last: u64,
        key: Option<&EncryptionKey>,
    ) -> Result<()> {
        self.replica_admit()?;
        let previous = self.end;
        let outcome = self
            .replica_append(previous, bytes)
            .and_then(|()| self.replica_reload(expected_last, key));
        match outcome {
            Ok(loaded) => {
                self.replica_install(loaded);
                Ok(())
            }
            Err(error) => {
                self.replica_truncate(previous);
                Err(error)
            }
        }
    }

    /// [`Database::replica_extend`] for a handle its caller gives up: once
    /// the commits are appended and synced, the old in-memory state is
    /// dropped before the reload, so the old and rebuilt states are never
    /// held together. On any failure the file is truncated back, exactly as
    /// `replica_extend` does, and the handle, its state partly dropped, is
    /// dropped with the error: the file reopens at its previous state.
    #[cfg_attr(not(feature = "server"), allow(dead_code))]
    pub(crate) fn replica_extend_owned(
        mut self,
        bytes: &[u8],
        expected_last: u64,
        key: Option<&EncryptionKey>,
    ) -> Result<Self> {
        self.replica_admit()?;
        let previous = self.end;
        let outcome = self.replica_append(previous, bytes).and_then(|()| {
            self.collections.clear();
            self.rebuild = None;
            self.graph = None;
            self.commit_times = Vec::new();
            self.replica_reload(expected_last, key)
        });
        match outcome {
            Ok(loaded) => {
                self.replica_install(loaded);
                Ok(self)
            }
            Err(error) => {
                self.replica_truncate(previous);
                Err(error)
            }
        }
    }

    /// Whether this handle may take a replica apply at all.
    fn replica_admit(&self) -> Result<()> {
        // DD-009 S3: a metered writer's log grows only through the meter.
        #[cfg(feature = "server")]
        if self.commit_meter.is_some() {
            return Err(Error::InvalidQuery(
                "replica apply cannot extend a metered writer log",
            ));
        }
        for state in self.collections.values() {
            state.records.resident()?;
        }
        if self.read_only {
            return Err(Error::ReadOnly);
        }
        Ok(())
    }

    fn replica_append(&mut self, previous: u64, bytes: &[u8]) -> Result<()> {
        append_and_sync(&mut self.file, previous, bytes, |file| {
            #[cfg(test)]
            let _timer = replica::apply_phases::start(replica::apply_phases::Phase::Sync);
            file.sync_all()
        })?;
        Ok(())
    }

    /// Replays the whole appended file, which must end exactly at
    /// `expected_last` with this handle's lineage and flags.
    fn replica_reload(
        &mut self,
        expected_last: u64,
        key: Option<&EncryptionKey>,
    ) -> Result<format::Loaded> {
        self.file.seek(SeekFrom::Start(0))?;
        // Open reported the image; the appended commits skip nothing.
        let loaded = {
            #[cfg(test)]
            let _timer = replica::apply_phases::start(replica::apply_phases::Phase::Reload);
            format::reload_with(&mut self.file, key)?
        };
        if loaded.incomplete_bytes != 0
            || loaded.sequence != expected_last
            || loaded.lineage != self.lineage
            || loaded.flags != self.flags
        {
            return Err(Error::ReplicaDiverged(
                "segment does not extend the follower log",
            ));
        }
        Ok(loaded)
    }

    fn replica_install(&mut self, loaded: format::Loaded) {
        self.sequence = loaded.sequence;
        #[cfg(feature = "server")]
        {
            self.history_floor = loaded.history_floor;
        }
        self.end = loaded.end;
        self.collections = loaded
            .collections
            .into_iter()
            .map(|(id, collection)| (id, Collection::from_loaded(collection)))
            .collect();
        self.rebuild = None;
        self.imports = import::Registry::from_markers(&loaded.imports);
        self.collection_high = loaded.collection_high;
        self.commit_times = loaded.commit_times;
        // Graph followers replay graph frames too (REQ-054); the
        // flags check above keeps graph and vector files apart.
        {
            self.graph = loaded.graph;
        }
    }

    /// Byte rollback of a failed replica apply.
    fn replica_truncate(&mut self, previous: u64) {
        if self.file.set_len(previous).is_err() || self.file.sync_all().is_err() {
            self.poisoned = true;
        }
    }

    /// Single post-commit hook: rebuild catch-up, ANN buffer, derived indexes,
    /// revisions and records, in that order (PAT-002).
    fn apply(
        &mut self,
        collection: u16,
        id: u64,
        record: Option<Record>,
        sequence: u64,
        expires_at_ms: Option<u64>,
    ) -> Result<()> {
        if !self.state(collection).records.is_compact() {
            self.apply_resident(collection, id, record, sequence, expires_at_ms);
            return Ok(());
        }
        let applied = (|| {
            let vector_bytes = record.as_ref().map_or(0, |record| record.vector.len() * 4);
            self.ensure_mutable_in(collection)?;
            self.touch_graph_record(collection, id, sequence);
            let state = self
                .collections
                .get_mut(&collection)
                .expect("committed collection is live");
            if let Some((owner, job)) = &mut self.rebuild
                && *owner == collection
            {
                job.track(id, state.records.resident()?.get(&id), vector_bytes);
                job.set_vector_sequence(sequence);
            }
            state.apply_committed(id, record, sequence, vector_bytes, expires_at_ms)?;
            Ok(())
        })();
        if let Err(error) = applied {
            self.poisoned = true;
            return Err(error);
        }
        Ok(())
    }

    fn apply_resident(
        &mut self,
        collection: u16,
        id: u64,
        record: Option<Record>,
        sequence: u64,
        expires_at_ms: Option<u64>,
    ) {
        let vector_bytes = record.as_ref().map_or(0, |record| record.vector.len() * 4);
        self.touch_graph_record(collection, id, sequence);
        let state = self
            .collections
            .get_mut(&collection)
            .expect("committed collection is live");
        if let Some((owner, job)) = &mut self.rebuild
            && *owner == collection
        {
            job.track(
                id,
                state.records.resident().expect("resident apply").get(&id),
                vector_bytes,
            );
            job.set_vector_sequence(sequence);
        }
        state
            .apply_committed(id, record, sequence, vector_bytes, expires_at_ms)
            .expect("resident apply cannot fail");
    }

    // ---------------------------------------------------------------- collections

    fn resolve(&self, name: &str) -> Result<u16> {
        self.ensure_healthy()?;
        if name != "default" && !format::valid_collection_name(name) {
            return Err(Error::InvalidCollectionName);
        }
        self.collections
            .iter()
            .find(|(_, collection)| collection.name == name)
            .map(|(&id, _)| id)
            .ok_or(Error::CollectionNotFound)
    }

    /// `resolve` for a name a request supplies: a name `visible` hides
    /// answers `CollectionNotFound` before any lookup, like a name that does
    /// not exist. The server layer's guard supplies the predicate.
    pub(crate) fn resolve_visible(
        &self,
        name: &str,
        visible: &dyn Fn(&str) -> bool,
    ) -> Result<u16> {
        if !visible(name) {
            return Err(Error::CollectionNotFound);
        }
        self.resolve(name)
    }

    fn info(&self, id: u16) -> CollectionInfo {
        let state = self.state(id);
        CollectionInfo {
            id,
            name: state.name.clone(),
            dimensions: state.dimensions,
            live_records: state.records.len(),
            settings: state.settings.clone(),
            settings_persisted: state.settings_persisted,
        }
    }

    /// Read-only handle to a collection. `default` is always available.
    pub fn collection(&self, name: &str) -> Result<CollectionRef<'_>> {
        let id = self.resolve(name)?;
        Ok(CollectionRef { db: self, id })
    }

    /// Mutable handle to a collection. `default` is always available.
    pub fn collection_mut(&mut self, name: &str) -> Result<CollectionMut<'_>> {
        let id = self.resolve(name)?;
        self.ensure_mutable_in(id)?;
        self.collection_mut_in(id)
    }

    fn collection_mut_in(&mut self, id: u16) -> Result<CollectionMut<'_>> {
        self.ensure_mutable_in(id)?;
        Ok(CollectionMut { db: self, id })
    }

    /// Live collections in ID order, including `default`.
    pub fn collections(&self) -> Result<Vec<CollectionInfo>> {
        self.ensure_healthy()?;
        Ok(self.collections.keys().map(|&id| self.info(id)).collect())
    }

    /// Durably creates a named collection (v4 only). Names match
    /// `^[a-z][a-z0-9_-]{0,62}$`; `default` is reserved. At most 64 live
    /// collections including `default`. IDs are assigned monotonically and are
    /// never reused within a lineage history, including across `compact`,
    /// `upgrade` and `restore`. Once ID 65,535 has been assigned, every later
    /// create returns `TooManyCollections` without writing.
    pub fn create_collection(
        &mut self,
        name: &str,
        spec: CollectionSpec,
    ) -> Result<CollectionInfo> {
        self.create_collection_as(name, spec, compact::catalog::Precision::Float32)
    }

    /// `create_collection` with a stored precision (P3a). A precision store
    /// records it with the create (op 17); every other store only holds
    /// float32 collections (`UnsupportedFeature`).
    pub(crate) fn create_collection_as(
        &mut self,
        name: &str,
        spec: CollectionSpec,
        precision: compact::catalog::Precision,
    ) -> Result<CollectionInfo> {
        self.create_collection_as_occupied(name, spec, precision, false)
    }

    #[cfg(feature = "server")]
    pub(crate) fn create_collection_occupied(
        &mut self,
        name: &str,
        spec: CollectionSpec,
        occupied: bool,
    ) -> Result<CollectionInfo> {
        self.create_collection_as_occupied(
            name,
            spec,
            compact::catalog::Precision::Float32,
            occupied,
        )
    }

    fn create_collection_as_occupied(
        &mut self,
        name: &str,
        spec: CollectionSpec,
        precision: compact::catalog::Precision,
        occupied: bool,
    ) -> Result<CollectionInfo> {
        self.ensure_all_resident()?;
        if self.version < format::V4 {
            return Err(Error::CollectionsRequireUpgrade);
        }
        let precise = self.flags & format::FLAG_PRECISION != 0;
        if !precise && precision != compact::catalog::Precision::Float32 {
            return Err(Error::UnsupportedFeature(format::FLAG_PRECISION));
        }
        if !format::valid_collection_name(name) {
            return Err(Error::InvalidCollectionName);
        }
        if name == "default" {
            return Err(Error::DefaultCollectionImmutable);
        }
        validate_dimensions(spec.dimensions)?;
        validate_settings(&spec.settings)?;
        if occupied || self.collections.values().any(|c| c.name == name) {
            return Err(Error::CollectionExists);
        }
        if self.collections.len() >= format::MAX_COLLECTIONS {
            return Err(Error::TooManyCollections);
        }
        // IDs are never reused within a lineage history (they back ETags,
        // scoped credentials and import identity), so exhausting the u16 ID
        // space is permanent for this lineage.
        let id = self
            .collection_high
            .checked_add(1)
            .ok_or(Error::TooManyCollections)?;
        let sequence = self.next_sequence()?;
        let frame = if precise {
            format::precise_create_frame(
                sequence,
                id,
                name,
                spec.dimensions,
                &spec.settings,
                precision,
            )
        } else {
            format::collection_create_frame(sequence, id, name, spec.dimensions, &spec.settings)
        };
        self.commit_frame(sequence, &frame)?;
        self.collection_high = id;
        let mut collection = Collection::empty(
            name.into(),
            spec.dimensions,
            spec.settings,
            precise.then_some(precision),
        );
        collection.settings_persisted = true;
        self.collections.insert(id, collection);
        Ok(self.info(id))
    }

    /// Durably drops an empty named collection (v4 only). A collection with
    /// live records or open import jobs returns `CollectionNotEmpty`.
    pub fn drop_collection(&mut self, name: &str) -> Result<()> {
        self.ensure_collections_droppable()?;
        if name == "default" {
            return Err(Error::DefaultCollectionImmutable);
        }
        let id = self.resolve(name)?;
        self.drop_live_collection(id)
    }

    /// What every collection drop checks first, by name or by ID: the
    /// database's state, then its format. One function, so the two entry
    /// points refuse in the same order.
    fn ensure_collections_droppable(&self) -> Result<()> {
        self.ensure_all_resident()?;
        if self.version < format::V4 {
            return Err(Error::CollectionsRequireUpgrade);
        }
        Ok(())
    }

    /// The commit half of `drop_collection`, for a live non-default `id`.
    fn drop_live_collection(&mut self, id: u16) -> Result<()> {
        if !self.state(id).records.is_empty() || self.imports.has_open_in(id) {
            return Err(Error::CollectionNotEmpty);
        }
        let sequence = self.next_sequence()?;
        self.commit_frame(sequence, &format::collection_drop_frame(sequence, id))?;
        if self.rebuild.as_ref().is_some_and(|(owner, _)| *owner == id) {
            let (_, mut job) = self.rebuild.take().expect("owned job");
            job.stop(HnswRebuildStatus::Cancelled);
            // The collection is gone; a worker panic has nothing left to report to.
            let _ = job.finish();
        }
        self.collections.remove(&id);
        self.imports.collection_dropped(id);
        Ok(())
    }

    /// Validates and replaces a collection's settings, then rebuilds its
    /// derived indexes. v4 commits a synced settings frame (`Persisted`);
    /// on v1–v3 only `default` exists and the change is `MemoryOnly`.
    pub fn set_collection_settings(
        &mut self,
        name: &str,
        settings: CollectionSettings,
    ) -> Result<SettingsPersistence> {
        let id = self.resolve(name)?;
        self.set_live_collection_settings(id, settings)
    }

    /// The commit half of `set_collection_settings`, for a live `id`.
    fn set_live_collection_settings(
        &mut self,
        id: u16,
        settings: CollectionSettings,
    ) -> Result<SettingsPersistence> {
        #[cfg(test)]
        if self.state(id).records.is_compact() {
            self.ensure_healthy()?;
            validate_settings(&settings)?;
            let state = self.state(id);
            let records = state.records.pin_effective();
            let mut workspace = compact::source::ReadWorkspace::new(4 << 20)?;
            let metadata = state.metadata_indexes.rebuilt_effective(
                &settings.metadata_indexes,
                &records,
                &mut workspace,
            )?;
            let text = state.text_index.rebuilt_effective(
                &settings.text_fields,
                &records,
                &mut workspace,
            )?;
            let sequence = self.next_sequence()?;
            self.commit_frame(sequence, &format::settings_frame(sequence, id, &settings))?;
            let state = self.state_mut(id);
            state.settings = settings;
            state.settings_persisted = true;
            state.metadata_indexes = metadata;
            state.text_index = text;
            return Ok(SettingsPersistence::Persisted);
        }
        self.ensure_resident_in(id)?;
        validate_settings(&settings)?;
        let persistence = if self.version >= format::V4 {
            let sequence = self.next_sequence()?;
            self.commit_frame(sequence, &format::settings_frame(sequence, id, &settings))?;
            SettingsPersistence::Persisted
        } else {
            SettingsPersistence::MemoryOnly
        };
        let state = self.state_mut(id);
        state.settings = settings;
        state.settings_persisted = persistence == SettingsPersistence::Persisted;
        state.rebuild_derived()?;
        Ok(persistence)
    }

    /// Durable status of one import job (v4 only).
    pub fn import_status(&self, job: u64) -> Result<ImportStatus> {
        self.ensure_all_resident()?;
        if self.version < format::V4 {
            return Err(Error::ImportsRequireUpgrade);
        }
        let state = self.imports.get(job).ok_or(Error::ImportNotFound)?;
        // The name is the one recorded when the job started; a recreated
        // collection may carry the same name under a new ID.
        Ok(ImportStatus {
            job,
            collection: self.imports.collection_name(job).to_owned(),
            collection_dropped: state.collection_dropped,
            state: state.state,
            last_chunk: state.last_chunk,
            rows_committed: state.rows_committed,
            rows_skipped: state.rows_skipped,
            last_digest: state.last_digest,
        })
    }

    // ---------------------------------------------------------------- HNSW

    /// Opts the default collection into nonblocking lazy HNSW rebuilds.
    ///
    /// `Some(limits)` makes ordinary approximate queries poll/start background
    /// construction and search the last matching index plus an exact scan of
    /// all mutations since its build. Until a matching index exists, they use
    /// exact search. Deletes, expiry and current filters are always respected.
    /// Explicit ready-only queries still return `IndexNotReady` if no matching
    /// index exists; explicit builds remain synchronous.
    ///
    /// The delta can grow beyond the normal 256-ID / 8-MiB buffer while a
    /// worker runs, trading memory and exact-scan latency for no rebuild wait.
    /// Snapshot capture obeys `limits`; failures are returned, never replaced
    /// by an inline build. Oversized deltas cannot be saved in ANN snapshot v1;
    /// publish a rebuild first. Queries drive polling, not a timer.
    ///
    /// Defaults to `None` (legacy inline rebuilding). This is an in-memory,
    /// per-collection option, not persisted; set it again after reopening.
    /// `None` restores legacy buffer limits and discards an oversized index.
    pub fn set_background_hnsw_rebuild(&mut self, limits: Option<HnswRebuildLimits>) -> Result<()> {
        self.set_background_hnsw_in(0, limits)
    }

    fn set_background_hnsw_in(
        &mut self,
        collection: u16,
        limits: Option<HnswRebuildLimits>,
    ) -> Result<()> {
        self.ensure_resident_in(collection)?;
        if let Some(limits) = limits {
            limits.validate(0, self.state(collection).dimensions)?;
        }
        let state = self.state_mut(collection);
        if state.background_hnsw == limits {
            return Ok(());
        }
        state.background_hnsw = limits;
        if let Some(index) = &mut state.index {
            index.set_background(limits.is_some());
            let (ids, bytes) = index.buffer_usage();
            if limits.is_none()
                && (ids > MAX_HNSW_BUFFER_IDS || bytes > MAX_HNSW_BUFFER_VECTOR_BYTES)
            {
                state.index = None;
            }
        }
        if let Some((owner, job)) = &mut self.rebuild
            && *owner == collection
        {
            // A job started under another buffering contract must not publish
            // an index that silently switches the collection's contract back.
            if limits.is_some() {
                job.set_background(true);
            }
            job.stop(HnswRebuildStatus::Superseded);
        }
        Ok(())
    }

    fn background_hnsw_needs_maintenance(
        &self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
        options: AnnOptions,
    ) -> bool {
        if self.state(collection).background_hnsw.is_none() {
            return false;
        }
        match &self.rebuild {
            Some((owner, job)) => job.finished() && (*owner == collection || job.is_background()),
            None => self.state(collection).index.as_ref().is_none_or(|index| {
                !index.ready_for(config, metric, options.quantization) || index.buffer_usage().0 > 0
            }),
        }
    }

    fn maintain_background_hnsw_in(
        &mut self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
        options: AnnOptions,
    ) -> Result<()> {
        let owner = self
            .rebuild
            .as_ref()
            .filter(|(owner, job)| *owner == collection || (job.is_background() && job.finished()))
            .map_or(collection, |(owner, _)| *owner);
        self.poll_rebuild_in(owner)?;
        if self.rebuild.is_none()
            && self.background_hnsw_needs_maintenance(collection, config, metric, options)
        {
            let limits = self.state(collection).background_hnsw.expect("opted in");
            self.start_rebuild_with_options_in(collection, config, metric, options, limits)?;
        }
        Ok(())
    }

    /// Builds/replaces the optional in-memory HNSW index from committed live records.
    ///
    /// Clears the mutation buffer. Nothing is written to the database file.
    pub fn build_hnsw(&mut self, config: HnswConfig) -> Result<()> {
        self.build_hnsw_with_metric(config, DistanceMetric::SquaredL2)
    }

    /// Replaces the one in-memory index with a squared-L2 or cosine index.
    /// Cosine excludes zero-norm records. Inner product is not supported.
    pub fn build_hnsw_with_metric(
        &mut self,
        config: HnswConfig,
        metric: DistanceMetric,
    ) -> Result<()> {
        self.build_hnsw_in(0, config, metric)
    }

    fn build_hnsw_in(
        &mut self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
    ) -> Result<()> {
        self.build_hnsw_with_options_in(collection, config, metric, AnnOptions::default())
    }

    fn build_hnsw_with_options_in(
        &mut self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
        options: AnnOptions,
    ) -> Result<()> {
        self.ensure_resident_in(collection)?;
        config.validate()?;
        validate_ann_metric(metric)?;
        options.validate()?;
        if let Some((owner, job)) = &mut self.rebuild
            && *owner == collection
        {
            job.stop(HnswRebuildStatus::Superseded);
        }
        let state = self.state_mut(collection);
        state.index = Some(hnsw::Index::build(
            state.records.resident()?,
            config,
            metric,
            options,
        ));
        if state.background_hnsw.is_some() {
            state
                .index
                .as_mut()
                .expect("built index")
                .set_background(true);
        }
        Ok(())
    }

    /// Captures a bounded committed-vector generation, then builds on one owned thread.
    ///
    /// Unquantized capture shares immutable record bodies in O(1); the first
    /// subsequent write copies the ID tree only. ScalarU8 training/encoding
    /// remains synchronous. Shared record bodies are capped at 256 MiB,
    /// in addition to the supplied vector and record limits. The current
    /// graph is retained until normal mutation-buffer overflow. By default no
    /// automatic fallback, retry, polling or publication occurs in searches.
    /// With `set_background_hnsw_rebuild`, capture always shares full records,
    /// quantization runs on the worker, deltas grow beyond the normal limits,
    /// and ordinary approximate queries drive polling and publication.
    /// Otherwise use ready-only queries and poll explicitly to avoid inline builds.
    /// One job exists per database across all collections.
    pub fn start_hnsw_rebuild(
        &mut self,
        config: HnswConfig,
        metric: DistanceMetric,
        limits: HnswRebuildLimits,
    ) -> Result<()> {
        self.start_rebuild_in(0, config, metric, limits)
    }

    fn start_rebuild_in(
        &mut self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
        limits: HnswRebuildLimits,
    ) -> Result<()> {
        self.start_rebuild_with_options_in(
            collection,
            config,
            metric,
            AnnOptions::default(),
            limits,
        )
    }

    fn start_rebuild_with_options_in(
        &mut self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
        options: AnnOptions,
        limits: HnswRebuildLimits,
    ) -> Result<()> {
        self.ensure_resident_in(collection)?;
        config.validate()?;
        validate_ann_metric(metric)?;
        options.validate()?;
        let state = self.state(collection);
        if state.background_hnsw.is_some() {
            limits.validate(state.records.len(), state.dimensions)?;
        } else {
            limits.validate_for(state.records.len(), state.dimensions, options)?;
        }
        if (options.quantization == Quantization::None || state.background_hnsw.is_some())
            && state.live_body_bytes > rebuild::MAX_HNSW_RETAINED_RECORD_BYTES
        {
            return Err(Error::HnswRebuildTooLarge);
        }
        if self.rebuild.is_some() {
            return Err(Error::HnswRebuildBusy);
        }
        let mut job = if state.background_hnsw.is_some() {
            rebuild::Job::start_background(state.records.resident()?, config, metric, options)?
        } else {
            rebuild::Job::start(state.records.resident()?, config, metric, options)?
        };
        job.set_vector_sequence(state.vector_sequence);
        self.rebuild = Some((collection, job));
        Ok(())
    }

    /// Nonblocking poll. A completed worker is joined and atomically published
    /// with committed-mutation catch-up, or explicitly discarded.
    /// By default catch-up has the active graph's 256-ID / 8-MiB vector limits.
    /// The background-query option allows both buffers to grow past these limits.
    /// Overflow never rejects durable writes or publishes stale snapshot data.
    pub fn poll_hnsw_rebuild(&mut self) -> Result<HnswRebuildStatus> {
        self.poll_rebuild_in(0)
    }

    fn poll_rebuild_in(&mut self, collection: u16) -> Result<HnswRebuildStatus> {
        self.ensure_resident_in(collection)?;
        match &self.rebuild {
            Some((owner, job)) if *owner == collection => {
                if !job.finished() {
                    return Ok(job.status());
                }
            }
            _ => return Ok(HnswRebuildStatus::Idle),
        }
        let (_, mut job) = self.rebuild.take().expect("pending job");
        if !job.covers_vector_sequence(self.state(collection).vector_sequence) {
            job.stop(HnswRebuildStatus::Superseded);
        }
        let (status, index) = job.finish()?;
        if let Some(index) = index {
            let state = self.state_mut(collection);
            let previous = state.index.replace(index);
            if state.background_hnsw.is_some()
                && let Some(previous) = previous
            {
                // Large graph destruction is maintenance work too.
                previous.retire()?;
            }
        }
        Ok(status)
    }

    /// Requests cooperative cancellation. Poll until Cancelled (or another
    /// already-selected terminal reason). Returns false if no job is pending.
    /// Cancellation never waits or replaces the active graph.
    pub fn cancel_hnsw_rebuild(&mut self) -> bool {
        self.cancel_rebuild_in(0)
    }

    fn cancel_rebuild_in(&mut self, collection: u16) -> bool {
        if let Some((owner, job)) = &mut self.rebuild
            && *owner == collection
        {
            job.stop(HnswRebuildStatus::Cancelled);
            true
        } else {
            false
        }
    }

    /// Observe matching-index capacity and worker progress without polling,
    /// publishing, starting, cancelling, or changing any state.
    pub fn hnsw_maintenance_status(
        &self,
        config: HnswConfig,
        metric: DistanceMetric,
        policy: HnswMaintenancePolicy,
    ) -> Result<HnswMaintenanceStatus> {
        self.maintenance_status_in(0, config, metric, policy)
    }

    fn maintenance_status_in(
        &self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
        policy: HnswMaintenancePolicy,
    ) -> Result<HnswMaintenanceStatus> {
        self.maintenance_status_with_options_in(
            collection,
            config,
            metric,
            AnnOptions::default(),
            policy,
        )
    }

    fn maintenance_status_with_options_in(
        &self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
        options: AnnOptions,
        policy: HnswMaintenancePolicy,
    ) -> Result<HnswMaintenanceStatus> {
        self.ensure_resident_in(collection)?;
        config.validate()?;
        validate_ann_metric(metric)?;
        options.validate()?;
        policy.validate()?;
        let active_buffer = self
            .state(collection)
            .index
            .as_ref()
            .filter(|index| index.ready_for(config, metric, options.quantization))
            .map(HnswBufferCapacity::of);
        let rebuild = self
            .rebuild
            .as_ref()
            .filter(|(owner, _)| *owner == collection)
            .map(|(_, job)| job.progress());
        let pressure = if rebuild
            .is_some_and(|job| job.terminal_reason == Some(HnswRebuildStatus::CatchUpOverflow))
        {
            HnswPressure::CatchUpOverflow
        } else if active_buffer.is_none() {
            HnswPressure::Unavailable
        } else if active_buffer.is_some_and(HnswBufferCapacity::exhausted)
            || rebuild
                .and_then(|job| job.catchup_buffer)
                .is_some_and(HnswBufferCapacity::exhausted)
        {
            HnswPressure::CapacityExhausted
        } else if active_buffer.is_some_and(|buffer| buffer.high(policy)) {
            HnswPressure::RebuildRecommended
        } else {
            HnswPressure::Healthy
        };
        Ok(HnswMaintenanceStatus {
            ready: active_buffer.is_some(),
            pressure,
            active_buffer,
            rebuild,
        })
    }

    /// Explicit maintenance tick: reap/publish one matching job, then start a
    /// replacement if the matching index is missing or either high-water mark
    /// is reached. Never waits for construction or silently falls back.
    ///
    /// Catch-up overflow is reported in `outcome` even if a fresh retry starts.
    /// Cancellation/supersession suppress restarting for that tick. Call before
    /// mutation/query batches and inspect status; arbitrary write rates cannot
    /// be guaranteed to maintain readiness.
    pub fn maintain_hnsw(
        &mut self,
        config: HnswConfig,
        metric: DistanceMetric,
        policy: HnswMaintenancePolicy,
    ) -> Result<HnswMaintenanceReport> {
        self.maintain_in(0, config, metric, policy)
    }

    fn maintain_in(
        &mut self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
        policy: HnswMaintenancePolicy,
    ) -> Result<HnswMaintenanceReport> {
        self.maintain_with_options_in(collection, config, metric, AnnOptions::default(), policy)
    }

    fn maintain_with_options_in(
        &mut self,
        collection: u16,
        config: HnswConfig,
        metric: DistanceMetric,
        options: AnnOptions,
        policy: HnswMaintenancePolicy,
    ) -> Result<HnswMaintenanceReport> {
        let status_of = |db: &Self| {
            db.maintenance_status_with_options_in(collection, config, metric, options, policy)
        };
        let before = status_of(self)?;
        if self.rebuild.as_ref().is_some_and(|(owner, job)| {
            *owner != collection || job.options().quantization != options.quantization
        }) || before
            .rebuild
            .is_some_and(|job| job.config != config || job.metric != metric)
        {
            return Err(Error::HnswRebuildBusy);
        }
        let outcome = self.poll_rebuild_in(collection)?;
        let status = status_of(self)?;
        let start = status.rebuild.is_none()
            && !matches!(
                outcome,
                HnswRebuildStatus::Cancelled | HnswRebuildStatus::Superseded
            )
            && (!status.ready
                || status
                    .active_buffer
                    .is_some_and(|buffer| buffer.high(policy)));
        if start {
            self.start_rebuild_with_options_in(collection, config, metric, options, policy.limits)?;
        }
        Ok(HnswMaintenanceReport {
            outcome,
            started: start,
            status: status_of(self)?,
        })
    }

    /// Approximate squared-L2 search; exact search remains the default.
    ///
    /// By default lazily rebuilds after buffer overflow, reopen, or parameter change.
    /// The first query includes the full rebuild cost unless
    /// `set_background_hnsw_rebuild` is enabled. Returned distances are exact
    /// for the visited candidates; nearest-neighbor recall is not guaranteed.
    pub fn search_approximate(
        &mut self,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
    ) -> Result<Vec<SearchHit>> {
        self.search_approximate_with_metric(query, k, ef_search, config, DistanceMetric::SquaredL2)
    }

    /// Approximate search that lazily rebuilds on metric or configuration mismatch.
    pub fn search_approximate_with_metric(
        &mut self,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
        metric: DistanceMetric,
    ) -> Result<Vec<SearchHit>> {
        self.search_approximate_filtered_with_metric(query, k, ef_search, config, &[], metric)
    }

    /// Filter-aware approximate search that lazily rebuilds like
    /// `search_approximate_with_metric`. Conditions are the same typed AND
    /// predicates as `search_filtered_with_metric`, validated before any
    /// zero-k/empty return or index build.
    ///
    /// Filtering participates in base-layer traversal: nonmatching and
    /// buffered graph nodes remain navigation bridges, while only current
    /// records whose current metadata matches enter the result heap. Buffered
    /// updates are scored from current records, never from stale graph
    /// vectors or metadata. `ef_search` bounds eligible candidates retained,
    /// not nodes visited; selective or empty-match filters may visit every
    /// reachable node. Returns up to k eligible hits with exact distances,
    /// ordered by distance then ID. Recall and filling k are not guaranteed,
    /// and by default there is no exact fallback. The background-query option
    /// exact-scans until a matching index is published. Empty conditions are unfiltered search.
    pub fn search_approximate_filtered_with_metric(
        &mut self,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
        conditions: &[Condition],
        metric: DistanceMetric,
    ) -> Result<Vec<SearchHit>> {
        self.search_approximate_in(0, query, k, ef_search, config, conditions, metric)
    }

    #[allow(clippy::too_many_arguments)]
    fn search_approximate_in(
        &mut self,
        collection: u16,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
        conditions: &[Condition],
        metric: DistanceMetric,
    ) -> Result<Vec<SearchHit>> {
        self.validate_hnsw_query(collection, query, k, ef_search, config, conditions, metric)?;
        let state = self.state(collection);
        if k == 0 || state.records.is_empty() {
            return Ok(Vec::new());
        }
        if state.background_hnsw.is_some() {
            self.maintain_background_hnsw_in(collection, config, metric, AnnOptions::default())?;
            if self
                .state(collection)
                .index
                .as_ref()
                .is_none_or(|index| !index.ready_for(config, metric, Quantization::None))
            {
                return self.search_in(
                    collection,
                    query,
                    k,
                    conditions,
                    metric,
                    &mut SearchStats::default(),
                );
            }
            return self.search_ready_in(
                collection,
                query,
                k,
                ef_search,
                config,
                conditions,
                metric,
                &mut SearchStats::default(),
            );
        }
        if state
            .index
            .as_ref()
            .is_none_or(|index| !index.ready_for(config, metric, Quantization::None))
        {
            self.build_hnsw_in(collection, config, metric)?;
        }
        let state = self.state(collection);
        Ok(state
            .index
            .as_ref()
            .expect("built index")
            .search_filtered_with_expiry(
                query,
                k,
                ef_search,
                AnnOptions::default(),
                state.records.resident()?,
                &state.expiries,
                current_time_ms(),
                conditions,
                &mut SearchStats::default(),
            ))
    }

    /// Searches an existing matching HNSW index without building one.
    ///
    /// Returns `IndexNotReady` after reopen, buffer overflow, or a configuration
    /// mismatch. Call `build_hnsw` separately during a maintenance window.
    /// Buffered updates remain visible. Empty/k=0 queries validate inputs but
    /// need no index. This avoids rebuild work, not traversal or queue latency.
    pub fn search_approximate_ready(
        &self,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
    ) -> Result<Vec<SearchHit>> {
        self.search_approximate_ready_with_metric(
            query,
            k,
            ef_search,
            config,
            DistanceMetric::SquaredL2,
        )
    }

    /// Ready-only search; a metric mismatch returns `IndexNotReady`, never rebuilds.
    pub fn search_approximate_ready_with_metric(
        &self,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
        metric: DistanceMetric,
    ) -> Result<Vec<SearchHit>> {
        self.search_approximate_ready_filtered_with_metric(query, k, ef_search, config, &[], metric)
    }

    /// Ready-only filter-aware search; never builds. Malformed filters are
    /// rejected before readiness and zero-k checks. Traversal, buffering and
    /// result semantics match `search_approximate_filtered_with_metric`.
    pub fn search_approximate_ready_filtered_with_metric(
        &self,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
        conditions: &[Condition],
        metric: DistanceMetric,
    ) -> Result<Vec<SearchHit>> {
        self.search_ready_in(
            0,
            query,
            k,
            ef_search,
            config,
            conditions,
            metric,
            &mut SearchStats::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn search_ready_in(
        &self,
        collection: u16,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
        conditions: &[Condition],
        metric: DistanceMetric,
        stats: &mut SearchStats,
    ) -> Result<Vec<SearchHit>> {
        self.search_ready_with_options_in(
            collection,
            query,
            k,
            ef_search,
            config,
            AnnOptions::default(),
            conditions,
            metric,
            stats,
        )
    }

    /// Ready-only search of the index identified by `(config, metric,
    /// options.quantization)`; the index's own rerank multiplier is replaced
    /// by `options.rerank_multiplier` for this query only.
    #[allow(clippy::too_many_arguments)]
    fn search_ready_with_options_in(
        &self,
        collection: u16,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
        options: AnnOptions,
        conditions: &[Condition],
        metric: DistanceMetric,
        stats: &mut SearchStats,
    ) -> Result<Vec<SearchHit>> {
        self.validate_hnsw_query(collection, query, k, ef_search, config, conditions, metric)?;
        options.validate()?;
        let state = self.state(collection);
        if k == 0 || state.records.is_empty() {
            return Ok(Vec::new());
        }

        #[cfg(test)]
        if let Some(limits) = hnsw::p5_approximation_limits()
            && !conditions.is_empty()
        {
            let now_ms = current_time_ms();
            let query_norm = if metric == DistanceMetric::Cosine {
                vector_norm(query)
            } else {
                0.0
            };
            let posting_candidates = state
                .metadata_indexes
                .lookup(conditions, state.records.len())
                .and_then(|lookup| lookup.ids);
            let (candidates, used_postings, used_summaries) = if let Some(ids) = posting_candidates
            {
                stats.index_candidates = stats.index_candidates.saturating_add(ids.len() as u64);
                (Some(ids), true, false)
            } else {
                let summaries = state.metadata_indexes.summary_candidates(
                    conditions,
                    state.records.resident()?,
                    state.records.len(),
                );
                let used_summaries = summaries.is_some();
                (summaries, false, used_summaries)
            };
            let index = state
                .index
                .as_ref()
                .filter(|index| index.ready_for(config, metric, options.quantization));
            let exact = |stats: &mut SearchStats| {
                state.exact_search_candidates(
                    query, query_norm, k, conditions, metric, None, now_ms, stats,
                )
            };
            let Some(index) = index else {
                let hits = exact(stats)?;
                hnsw::p5_exact_fallback_report();
                return Ok(hits);
            };
            let Some(candidates) = candidates else {
                let hits = exact(stats)?;
                hnsw::p5_exact_fallback_report();
                return Ok(hits);
            };
            if let Some((hits, mut report)) = index.search_filtered_p5_with_expiry(
                query,
                k,
                ef_search,
                limits,
                options,
                state.records.resident()?,
                &state.expiries,
                now_ms,
                conditions,
                &candidates,
                stats,
            ) {
                report.used_postings = used_postings;
                report.used_summaries = used_summaries;
                hnsw::set_p5_approximation_report(report);
                return Ok(hits);
            }
            let hits = exact(stats)?;
            hnsw::p5_exact_fallback_report();
            return Ok(hits);
        }

        let index = state
            .index
            .as_ref()
            .filter(|index| index.ready_for(config, metric, options.quantization))
            .ok_or(Error::IndexNotReady)?;
        Ok(index.search_filtered_with_expiry(
            query,
            k,
            ef_search,
            options,
            state.records.resident()?,
            &state.expiries,
            current_time_ms(),
            conditions,
            stats,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_hnsw_query(
        &self,
        collection: u16,
        query: &[f32],
        k: usize,
        ef_search: usize,
        config: HnswConfig,
        conditions: &[Condition],
        metric: DistanceMetric,
    ) -> Result<()> {
        self.ensure_resident_in(collection)?;
        let state = self.state(collection);
        validate_vector(state.dimensions, query)?;
        metadata::validate_filter(conditions)?;
        config.validate()?;
        validate_ann_metric(metric)?;
        validate_metric_query(query, metric)?;
        if !(1..=MAX_EF_SEARCH).contains(&ef_search) || ef_search < k.min(state.records.len()) {
            return Err(Error::InvalidEfSearch);
        }
        Ok(())
    }

    // ---------------------------------------------------------------- exact search

    /// Exact squared-L2 nearest neighbors, ordered by distance then ascending ID.
    ///
    /// k=0 returns an empty result; k above the live count returns all records.
    /// Query vectors are validated even when k=0 or the database is empty.
    pub fn search(&self, query: &[f32], k: usize) -> Result<Vec<SearchHit>> {
        self.search_filtered(query, k, &[])
    }

    /// Exact search at a caller-supplied Unix-millisecond time.
    pub fn search_at(&self, query: &[f32], k: usize, now_ms: u64) -> Result<Vec<SearchHit>> {
        self.search_in_at(
            0,
            query,
            k,
            &[],
            DistanceMetric::SquaredL2,
            now_ms,
            &mut SearchStats::default(),
        )
    }

    /// Exact top-k over records satisfying every condition; no HNSW post-filtering.
    /// Retains at most min(k, live count) candidates, not one hit per matching record.
    pub fn search_filtered(
        &self,
        query: &[f32],
        k: usize,
        conditions: &[Condition],
    ) -> Result<Vec<SearchHit>> {
        self.search_filtered_with_metric(query, k, conditions, DistanceMetric::SquaredL2)
    }

    /// Exact search with explicit metric; lower distance is better for every metric.
    pub fn search_with_metric(
        &self,
        query: &[f32],
        k: usize,
        metric: DistanceMetric,
    ) -> Result<Vec<SearchHit>> {
        self.search_filtered_with_metric(query, k, &[], metric)
    }

    /// Cosine rejects zero queries even for k=0, and excludes zero-norm records.
    /// Inner product returns negative dot product; cosine returns 1 - similarity.
    pub fn search_filtered_with_metric(
        &self,
        query: &[f32],
        k: usize,
        conditions: &[Condition],
        metric: DistanceMetric,
    ) -> Result<Vec<SearchHit>> {
        self.search_in(0, query, k, conditions, metric, &mut SearchStats::default())
    }

    fn search_in(
        &self,
        collection: u16,
        query: &[f32],
        k: usize,
        conditions: &[Condition],
        metric: DistanceMetric,
        stats: &mut SearchStats,
    ) -> Result<Vec<SearchHit>> {
        self.search_in_at(
            collection,
            query,
            k,
            conditions,
            metric,
            current_time_ms(),
            stats,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn search_in_at(
        &self,
        collection: u16,
        query: &[f32],
        k: usize,
        conditions: &[Condition],
        metric: DistanceMetric,
        now_ms: u64,
        stats: &mut SearchStats,
    ) -> Result<Vec<SearchHit>> {
        let state = self.state(collection);
        #[cfg(test)]
        if state.records.is_compact() {
            self.ensure_healthy()?;
            validate_vector(state.dimensions, query)?;
            metadata::validate_filter(conditions)?;
            let query_norm = validate_metric_query(query, metric)?;
            return state.exact_search_candidates(
                query, query_norm, k, conditions, metric, None, now_ms, stats,
            );
        }
        self.ensure_resident_in(collection)?;
        let records = state.records.resident()?;
        validate_vector(state.dimensions, query)?;
        metadata::validate_filter(conditions)?;
        let query_norm = validate_metric_query(query, metric)?;
        // Declared metadata indexes narrow the scan to a re-verified superset;
        // exact ordering makes the result identical to a full scan. Without
        // postings, block summaries of the declared fields may still skip
        // blocks that cannot match (P5).
        let cap = state.records.len() / 2;
        let lookup = state.metadata_indexes.lookup(conditions, cap);
        let candidates = lookup.and_then(|lookup| lookup.ids);
        if let Some(ids) = &candidates {
            stats.index_candidates = stats.index_candidates.saturating_add(ids.len() as u64);
        }
        let candidates = candidates.or_else(|| {
            state
                .metadata_indexes
                .summary_candidates(conditions, records, cap)
        });
        state.exact_search_candidates(
            query,
            query_norm,
            k,
            conditions,
            metric,
            candidates.as_ref(),
            now_ms,
            stats,
        )
    }

    /// Consumes the handle and releases its OS lock. Under
    /// `Durability::Full` commits are already synced; under `Periodic` this
    /// stops the flusher and syncs every acknowledged commit first, returning
    /// `CommitIndeterminate` if that final sync fails.
    ///
    /// Dropping the handle is also safe: there is no buffered uncommitted
    /// state, and a periodic handle performs the same final sync on drop
    /// (but cannot report its failure).
    pub fn close(mut self) -> Result<()> {
        self.ensure_all_resident()?;
        if let Some((_, mut job)) = self.rebuild.take() {
            job.stop(HnswRebuildStatus::Cancelled);
            job.finish()?;
        }
        // Install a running checkpoint so its work is kept; a failed build
        // leaves the sealed logs in place, which is equally valid.
        let _ = self.finish_checkpoint(true);
        if let Some(flusher) = self.flusher.take()
            && let Err(error) = flusher.shutdown()
        {
            self.poisoned = true;
            return Err(Error::CommitIndeterminate(error));
        }
        self.file.unlock()?;
        Ok(())
    }

    // ---------------------------------------------------------------- ANN snapshot

    /// Conventional sidecar path for a datafile: `<datafile>.ann`.
    pub fn ann_snapshot_path(datafile: impl AsRef<Path>) -> PathBuf {
        ann_snapshot::sidecar_path(datafile.as_ref())
    }

    /// Atomically writes every in-memory HNSW index (graph, entry, norms,
    /// mutation buffer, quantizer and codes) with this database's identity and
    /// per-collection content digests. The datafile is never written.
    ///
    /// The snapshot is the active indexes at the current committed state; a
    /// pending background rebuild is not included. The bytes are staged under
    /// a random `create_new` name in the destination directory, re-validated
    /// with the loader, synced and renamed over `path`. An existing `path` is
    /// replaced only if it is a regular file starting with the sidecar magic,
    /// so a datafile, symlink or unrelated file is refused with `Io`
    /// (`InvalidInput`). Any error before the rename leaves `path` untouched;
    /// `PublicationIndeterminate` (Unix directory sync) means `path` already
    /// holds the complete new snapshot but its durability is uncertain.
    /// The sidecar contains vector data; protect it like the datafile.
    pub fn save_ann_snapshot(&self, path: impl AsRef<Path>) -> Result<AnnSnapshotReport> {
        self.ensure_all_resident()?;
        if self.cipher.is_some() {
            return Err(Error::SidecarUnavailable(
                "ANN snapshots hold plaintext vectors and are not written for encrypted databases; rebuild indexes after open",
            ));
        }
        self.sync()?;
        ann_snapshot::save(self, path.as_ref())
    }

    /// Validates a sidecar against the current committed state and, only if
    /// every section passes, installs its indexes (replacing those
    /// collections' indexes). Every sidecar problem is an explicit
    /// `Missing`/`Rejected` outcome that leaves all state unchanged; the file
    /// is only read. Returns `Err` only for `Poisoned` or `HnswRebuildBusy`
    /// (a background rebuild is pending).
    pub fn load_ann_snapshot(&mut self, path: impl AsRef<Path>) -> Result<AnnSnapshotLoad> {
        self.ensure_all_resident()?;
        if self.rebuild.is_some() {
            return Err(Error::HnswRebuildBusy);
        }
        Ok(ann_snapshot::load(self, path.as_ref()))
    }
}

/// Exact bounded top-k scan; ordering is distance then ascending ID.
///
/// With `candidates`, only those IDs (if live) are scored; results are
/// identical to a full scan restricted to that set. Inputs are prevalidated.
#[allow(clippy::too_many_arguments)]
fn exact_search(
    records: &records::RecordMap,
    expiries: &BTreeMap<u64, u64>,
    query: &[f32],
    query_norm: f64,
    k: usize,
    conditions: &[Condition],
    metric: DistanceMetric,
    candidates: Option<&BTreeSet<u64>>,
    now_ms: u64,
    stats: &mut SearchStats,
) -> Vec<SearchHit> {
    let limit = k.min(
        candidates
            .map_or(records.len(), BTreeSet::len)
            .min(records.len()),
    );
    if limit == 0 {
        return Vec::new();
    }
    match candidates {
        None => exact_search_rows(
            records.iter(),
            records.len(),
            expiries,
            query,
            query_norm,
            limit,
            conditions,
            metric,
            now_ms,
            stats,
        ),
        Some(ids) => exact_search_rows(
            ids.iter().filter_map(|id| records.get_key_value(id)),
            ids.len(),
            expiries,
            query,
            query_norm,
            limit,
            conditions,
            metric,
            now_ms,
            stats,
        ),
    }
}

/// Exact compact top-k scan. The merge iterator is deliberately consumed
/// serially so at most one base vector is decoded by this operation at a time.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn exact_search_compact<'a>(
    scan: impl Iterator<Item = Result<(u64, &'a Record)>>,
    rows: usize,
    expiries: &BTreeMap<u64, u64>,
    query: &[f32],
    query_norm: f64,
    k: usize,
    conditions: &[Condition],
    metric: DistanceMetric,
    candidates: Option<&BTreeSet<u64>>,
    now_ms: u64,
    stats: &mut SearchStats,
) -> Result<Vec<SearchHit>> {
    let limit = k.min(rows.min(candidates.map_or(rows, BTreeSet::len)));
    if limit == 0 {
        return Ok(Vec::new());
    }
    let scan = scan.filter_map(|row| match row {
        Ok((id, record)) if candidates.is_none_or(|ids| ids.contains(&id)) => {
            Some(Ok((id, record)))
        }
        Ok(_) => None,
        Err(error) => Some(Err(error)),
    });
    Ok(exact_scan_rows(
        scan, expiries, query, query_norm, limit, conditions, metric, now_ms, stats,
    )?
    .into_sorted_vec()
    .into_iter()
    .map(|hit| hit.0)
    .collect())
}

// Keep the concrete iterator through collection and the serial scan so record
// dereferencing can inline instead of calling an adapter through a vtable.
#[allow(clippy::too_many_arguments)]
fn exact_search_rows<'a>(
    scan: impl Iterator<Item = (&'a u64, &'a Record)>,
    rows: usize,
    expiries: &BTreeMap<u64, u64>,
    query: &[f32],
    query_norm: f64,
    limit: usize,
    conditions: &[Condition],
    metric: DistanceMetric,
    now_ms: u64,
    stats: &mut SearchStats,
) -> Vec<SearchHit> {
    #[cfg(target_arch = "wasm32")]
    let _ = rows;
    #[cfg(not(target_arch = "wasm32"))]
    {
        if rows >= PARALLEL_MIN_ROWS
            && rows.saturating_mul(query.len()) >= PARALLEL_MIN_WORK
            && rayon::current_num_threads() > 1
        {
            return parallel_exact_search(
                scan.collect(),
                expiries,
                query,
                query_norm,
                limit,
                conditions,
                metric,
                now_ms,
                stats,
            );
        }
    }
    exact_scan(
        scan, expiries, query, query_norm, limit, conditions, metric, now_ms, stats,
    )
    .into_sorted_vec()
    .into_iter()
    .map(|hit| hit.0)
    .collect()
}

/// Minimum rows and rows×dimensions before an exact scan is split across the
/// shared rayon pool; below this, task overhead outweighs the parallel win.
#[cfg(not(target_arch = "wasm32"))]
const PARALLEL_MIN_ROWS: usize = 4096;
#[cfg(not(target_arch = "wasm32"))]
const PARALLEL_MIN_WORK: usize = 1 << 19;

/// Splits the scan into chunks, keeps a bounded top-k per chunk and merges.
/// `RankedHit` is a total order (distance, then ID), so the merged result is
/// identical to the serial scan; scan statistics are summed per chunk.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn parallel_exact_search(
    rows: Vec<(&u64, &Record)>,
    expiries: &BTreeMap<u64, u64>,
    query: &[f32],
    query_norm: f64,
    limit: usize,
    conditions: &[Condition],
    metric: DistanceMetric,
    now_ms: u64,
    stats: &mut SearchStats,
) -> Vec<SearchHit> {
    use rayon::prelude::*;
    let chunk = rows
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1024);
    let partials: Vec<(BinaryHeap<RankedHit>, SearchStats)> = rows
        .par_chunks(chunk)
        .map(|part| {
            let mut local = SearchStats::default();
            let heap = exact_scan(
                part.iter().copied(),
                expiries,
                query,
                query_norm,
                limit,
                conditions,
                metric,
                now_ms,
                &mut local,
            );
            (heap, local)
        })
        .collect();
    let mut merged: BinaryHeap<RankedHit> = BinaryHeap::with_capacity(limit + 1);
    for (heap, local) in partials {
        stats.records_scanned += local.records_scanned;
        stats.distance_evaluations += local.distance_evaluations;
        for hit in heap {
            if merged.len() < limit {
                merged.push(hit);
            } else if let Some(mut worst) = merged.peek_mut()
                && hit < *worst
            {
                *worst = hit;
            }
        }
    }
    merged
        .into_sorted_vec()
        .into_iter()
        .map(|hit| hit.0)
        .collect()
}

/// Serial bounded top-k over `scan`; returns the unsorted heap.
#[allow(clippy::too_many_arguments)]
fn exact_scan<'a>(
    scan: impl Iterator<Item = (&'a u64, &'a Record)>,
    expiries: &BTreeMap<u64, u64>,
    query: &[f32],
    query_norm: f64,
    limit: usize,
    conditions: &[Condition],
    metric: DistanceMetric,
    now_ms: u64,
    stats: &mut SearchStats,
) -> BinaryHeap<RankedHit> {
    exact_scan_rows(
        scan.map(|(id, record)| Ok((*id, record))),
        expiries,
        query,
        query_norm,
        limit,
        conditions,
        metric,
        now_ms,
        stats,
    )
    .expect("resident record iteration is infallible")
}

#[allow(clippy::too_many_arguments)]
fn exact_scan_rows<'a>(
    scan: impl Iterator<Item = Result<(u64, &'a Record)>>,
    expiries: &BTreeMap<u64, u64>,
    query: &[f32],
    query_norm: f64,
    limit: usize,
    conditions: &[Condition],
    metric: DistanceMetric,
    now_ms: u64,
    stats: &mut SearchStats,
) -> Result<BinaryHeap<RankedHit>> {
    let scorer = exact_kernels::Scorer::new(query, metric, query_norm);
    let mut hits: BinaryHeap<RankedHit> = BinaryHeap::with_capacity(limit);
    let mut ids = [0; exact_kernels::LANES];
    let mut rows: [&[f32]; exact_kernels::LANES] = [&[]; exact_kernels::LANES];
    let mut pending = 0;
    for row in scan {
        let (id, record) = row?;
        stats.records_scanned += 1;
        if expiries.get(&id).is_some_and(|expires| *expires <= now_ms)
            || !metadata::matches(&record.metadata, conditions)
        {
            continue;
        }
        stats.distance_evaluations += 1;
        ids[pending] = id;
        rows[pending] = &record.vector;
        pending += 1;
        if pending == exact_kernels::LANES {
            offer_scored(&scorer, &ids, &rows, limit, &mut hits);
            pending = 0;
        }
    }
    if pending > 0 {
        offer_scored(&scorer, &ids[..pending], &rows[..pending], limit, &mut hits);
    }
    Ok(hits)
}

/// Scores one batch of scanned rows and offers the hits to the bounded heap in
/// scan order. `RankedHit` is a total order, so batching cannot change the
/// kept set. A squared-L2 batch whose rows all exceed the current worst hit
/// is dropped early; nonnegative terms cannot bring them back below it.
fn offer_scored(
    scorer: &exact_kernels::Scorer<'_>,
    ids: &[u64],
    rows: &[&[f32]],
    limit: usize,
    hits: &mut BinaryHeap<RankedHit>,
) {
    let cutoff = match hits.peek() {
        Some(worst) if hits.len() == limit => worst.0.distance,
        _ => f64::INFINITY,
    };
    let mut distances = [None; exact_kernels::LANES];
    if !scorer.score_batch(rows, None, cutoff, &mut distances) {
        return;
    }
    for (&id, distance) in ids.iter().zip(distances) {
        let Some(distance) = distance else {
            continue;
        };
        let hit = RankedHit(SearchHit { id, distance });
        if hits.len() < limit {
            hits.push(hit);
        } else if let Some(mut worst) = hits.peek_mut()
            && hit < *worst
        {
            *worst = hit;
        }
    }
}

fn append_and_sync<W: Write + Seek>(
    file: &mut W,
    end: u64,
    frame: &[u8],
    sync: impl FnOnce(&W) -> io::Result<()>,
) -> io::Result<()> {
    file.seek(SeekFrom::Start(end))?;
    file.write_all(frame)?;
    sync(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// `LockedFile::sync_all` calls made on this thread.
        pub(super) static SYNCS: Cell<u64> = const { Cell::new(0) };
    }

    fn syncs() -> u64 {
        SYNCS.with(Cell::get)
    }

    fn periodic(ms: u64) -> Durability {
        Durability::periodic_ms(ms).unwrap()
    }

    fn wait_until(mut done: impl FnMut() -> bool) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if done() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        done()
    }

    #[cfg(feature = "server")]
    fn maintenance_image_options() -> CreateOptions {
        CreateOptions {
            encryption: Some(EncryptionKey::from_bytes([0x61; 32])),
            ..Default::default()
        }
    }

    #[cfg(feature = "server")]
    #[test]
    fn maintenance_image_hashes_writer_and_read_only_bytes() {
        use sha2::{Digest, Sha256};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("image.vlite");
        let options = maintenance_image_options();
        let key = options.encryption.clone().unwrap();
        let mut writer = Database::create_with_options(&path, 1, options).unwrap();
        writer.put(1, &[1.0], &vec![0x42; 128 * 1024]).unwrap();
        assert_eq!(writer.unsynced_commits(), 1);
        let writer_image = writer.maintenance_image().unwrap();
        assert_eq!(writer.unsynced_commits(), 0);
        writer.put(2, &[2.0], b"next").unwrap();
        let writer_image_after_put = writer.maintenance_image().unwrap();
        assert!(writer_image_after_put.1 > writer_image.1);
        writer.close().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        let expected = (format!("{:x}", Sha256::digest(&bytes)), bytes.len() as u64);
        assert_eq!(writer_image_after_put, expected);
        let reader = Database::open_read_only_encrypted(&path, &key).unwrap();
        assert_eq!(reader.maintenance_image().unwrap(), expected);
        reader.close().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[cfg(feature = "server")]
    #[test]
    fn maintenance_image_refuses_unloaded_tail_and_truncation() {
        let directory = tempfile::tempdir().unwrap();
        for read_only in [false, true] {
            let path = directory.path().join(format!("tail-{read_only}.vlite"));
            let options = maintenance_image_options();
            let key = options.encryption.clone().unwrap();
            let mut writer = Database::create_with_options(&path, 1, options).unwrap();
            writer.put(1, &[1.0], b"commit").unwrap();
            writer.close().unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let db = if read_only {
                Database::open_read_only_encrypted(&path, &key).unwrap()
            } else {
                Database::open_encrypted(&path, &key).unwrap()
            };
            // Simulate out-of-band writes on platforms that enforce file locks.
            db.file.unlock().unwrap();
            let mut external = OpenOptions::new().append(true).open(&path).unwrap();
            external.write_all(b"V").unwrap();
            drop(external);
            assert!(matches!(
                db.maintenance_image(),
                Err(Error::Io(error)) if error.kind() == io::ErrorKind::InvalidData
            ));
            assert_eq!(std::fs::read(&path).unwrap(), [&bytes[..], b"V"].concat());
            assert!(matches!(
                Database::open_read_only_encrypted(&path, &key),
                Err(Error::IncompleteTail { offset, bytes: 1 }) if offset == bytes.len() as u64
            ));

            let external = OpenOptions::new().write(true).open(&path).unwrap();
            external.set_len(bytes.len() as u64 - 1).unwrap();
            assert!(matches!(
                db.maintenance_image(),
                Err(Error::Io(error)) if error.kind() == io::ErrorKind::InvalidData
            ));
            assert_eq!(external.metadata().unwrap().len(), bytes.len() as u64 - 1);
        }
    }

    #[cfg(feature = "server")]
    #[test]
    fn maintenance_image_refuses_unsupported_and_unhealthy_handles() {
        let directory = tempfile::tempdir().unwrap();
        let plain = Database::create(directory.path().join("plain.vlite"), 1).unwrap();
        assert!(matches!(
            plain.maintenance_image(),
            Err(Error::NotEncrypted)
        ));
        let memory = Database::create_in_memory(1, maintenance_image_options()).unwrap();
        let chain = Database::create_directory(
            directory.path().join("chain"),
            1,
            maintenance_image_options(),
        )
        .unwrap();
        for db in [&memory, &chain] {
            assert!(matches!(
                db.maintenance_image(),
                Err(Error::Io(error)) if error.kind() == io::ErrorKind::InvalidInput
            ));
        }
        let mut writer = Database::create_with_options(
            directory.path().join("sync-failure.vlite"),
            1,
            maintenance_image_options(),
        )
        .unwrap();
        writer.put(1, &[1.0], b"commit").unwrap();
        writer.flusher.as_ref().unwrap().inject_sync_failure();
        assert!(matches!(
            writer.maintenance_image(),
            Err(Error::CommitIndeterminate(error))
                if error.to_string() == "injected periodic sync failure"
        ));
        assert!(matches!(writer.maintenance_image(), Err(Error::Poisoned)));
    }

    #[cfg(feature = "server")]
    #[test]
    fn maintenance_image_follows_open_descriptor_not_path() {
        use sha2::{Digest, Sha256};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("image.vlite");
        let options = maintenance_image_options();
        let key = options.encryption.clone().unwrap();
        Database::create_with_options(&path, 1, options)
            .unwrap()
            .close()
            .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let expected = (format!("{:x}", Sha256::digest(&bytes)), bytes.len() as u64);
        let db = Database::open_read_only_encrypted(&path, &key).unwrap();
        std::fs::rename(&path, directory.path().join("original.vlite")).unwrap();
        Database::create_with_options(&path, 1, maintenance_image_options())
            .unwrap()
            .close()
            .unwrap();
        let replacement = std::fs::read(&path).unwrap();
        assert_eq!(replacement.len(), bytes.len());
        assert_ne!(replacement, bytes);
        assert_eq!(db.maintenance_image().unwrap(), expected);
    }

    #[test]
    fn periodic_is_the_default_and_full_syncs_every_commit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("full.vlite");
        let db = Database::create(&path, 1).unwrap();
        assert_eq!(Durability::default(), periodic(60_000));
        assert_eq!(DEFAULT_FLUSH_INTERVAL, MAX_FLUSH_INTERVAL);
        assert_eq!(db.durability(), Durability::default());
        assert!(db.flusher.is_some());
        db.close().unwrap();
        let db = Database::open(&path).unwrap();
        assert_eq!(db.durability(), Durability::default());
        drop(db);
        let mut db = Database::open(&path)
            .unwrap()
            .with_durability(Durability::Full)
            .unwrap();
        assert_eq!(db.durability(), Durability::Full);
        assert!(db.flusher.is_none());
        let before = syncs();
        for id in 0..5 {
            db.put(id, &[id as f32], b"").unwrap();
        }
        db.write_batch(&[Mutation::Delete { id: 0 }]).unwrap();
        assert_eq!(syncs() - before, 6);
        assert_eq!(db.unsynced_commits(), 0);
        db.sync().unwrap();
        db.close().unwrap();
    }

    #[test]
    fn periodic_durability_skips_commit_syncs_and_flushes_within_the_interval() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("periodic.vlite");
        let mut db = Database::create(&path, 1)
            .unwrap()
            .with_durability(periodic(20))
            .unwrap();
        assert_eq!(db.durability(), periodic(20));
        let before = syncs();
        for id in 0..50 {
            db.put(id, &[id as f32], b"").unwrap();
        }
        db.write_batch(&[Mutation::Delete { id: 0 }]).unwrap();
        assert_eq!(syncs(), before, "periodic commits must not sync inline");
        assert!(wait_until(|| db.unsynced_commits() == 0));
        assert!(db.flusher.as_ref().unwrap().flusher_syncs() >= 1);
        // An idle flusher does not sync again.
        let flushed = db.flusher.as_ref().unwrap().flusher_syncs();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(db.flusher.as_ref().unwrap().flusher_syncs(), flushed);
        db.close().unwrap();
        assert_eq!(Database::open(&path).unwrap().len(), 49);
    }

    #[test]
    fn explicit_sync_close_drop_and_switching_back_flush_periodic_commits() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.set_durability(periodic(60_000)).unwrap();
        db.put(1, &[1.0], b"").unwrap();
        db.put(2, &[2.0], b"").unwrap();
        assert_eq!(db.unsynced_commits(), 2);
        db.sync().unwrap();
        assert_eq!(db.unsynced_commits(), 0);
        db.sync().unwrap();
        assert_eq!(db.flusher.as_ref().unwrap().flusher_syncs(), 0);

        db.put(3, &[3.0], b"").unwrap();
        assert_eq!(db.unsynced_commits(), 1);
        db.set_durability(Durability::Full).unwrap();
        assert!(db.flusher.is_none());
        assert_eq!(db.unsynced_commits(), 0);
        let before = syncs();
        db.put(4, &[4.0], b"").unwrap();
        assert_eq!(syncs() - before, 1);

        db.set_durability(periodic(60_000)).unwrap();
        db.put(5, &[5.0], b"").unwrap();
        db.close().unwrap();
        let mut db = Database::open(&path).unwrap();
        assert_eq!(db.len(), 5);
        assert_eq!(
            db.durability(),
            Durability::default(),
            "the mode is per handle"
        );
        db.set_durability(periodic(60_000)).unwrap();
        db.put(6, &[6.0], b"").unwrap();
        drop(db);
        assert_eq!(Database::open(&path).unwrap().len(), 6);
    }

    #[test]
    fn failed_periodic_sync_poisons_the_handle() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("poison.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.set_durability(periodic(5)).unwrap();
        db.put(1, &[1.0], b"").unwrap();
        db.sync().unwrap();
        db.fail_flusher_after_commit = true;
        db.put(2, &[2.0], b"").unwrap();
        assert!(wait_until(|| db.is_poisoned()), "the flusher must poison");
        assert!(matches!(db.put(3, &[3.0], b""), Err(Error::Poisoned)));
        assert!(matches!(db.sync(), Err(Error::Poisoned)));
        assert!(matches!(db.get(1), Err(Error::Poisoned) | Ok(_)));
        assert!(matches!(db.close(), Err(Error::Poisoned)));

        // Explicit sync reports the failure itself and poisons too.
        let mut db = Database::open(&path).unwrap();
        db.set_durability(periodic(60_000)).unwrap();
        db.put(4, &[4.0], b"").unwrap();
        db.flusher.as_ref().unwrap().inject_sync_failure();
        assert!(matches!(db.sync(), Err(Error::CommitIndeterminate(_))));
        assert!(db.is_poisoned());
        assert!(matches!(
            db.set_durability(Durability::Full),
            Err(Error::Poisoned)
        ));
    }

    fn post_append_contract(kind: &str) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("post-append.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.put(1, &[1.0], b"old").unwrap();
        if kind == "graph" {
            db.create_graph("g").unwrap();
        }
        let before = db.sequence;
        let rows = [
            Mutation::Put {
                id: 2,
                vector: vec![2.0],
                payload: b"two".to_vec(),
            },
            Mutation::Put {
                id: 3,
                vector: vec![3.0],
                payload: b"three".to_vec(),
            },
            Mutation::Delete { id: 1 },
        ];
        let marker = format::ImportMarker {
            job: 1,
            chunk: 1,
            rows_committed: rows.len() as u64,
            rows_skipped: 0,
            flags: 0,
            digest: import::chunk_digest(&rows, InvalidRowPolicy::RejectChunk),
        };
        db.fail_flusher_after_commit = true;
        let result = match kind {
            "put" => db.put(2, &[2.0], b"two"),
            "expiry" => db
                .put_with_expiry(2, &[2.0], b"two", &Metadata::new(), Some(u64::MAX))
                .map(drop),
            "delete" => db.delete(1).map(drop),
            "batch" => db.write_batch(&rows),
            "import" => db.commit_import_frame(0, &rows, &marker).map(drop),
            "graph" => {
                let mut operations = vec![property_graph::GraphOp::CreateNode {
                    key: "node".into(),
                    labels: Vec::new(),
                    properties: Metadata::new(),
                }];
                operations.extend(rows.iter().cloned().map(|mutation| {
                    property_graph::GraphOp::Vector {
                        collection: "default".into(),
                        mutation,
                    }
                }));
                db.graph_mut("g")
                    .unwrap()
                    .write_batch(&operations)
                    .map(drop)
            }
            _ => unreachable!(),
        };
        assert_eq!(db.sequence, before + 1, "frame must have been appended");
        let records = db.default_state().records.resident().unwrap().clone();
        let revisions = db.default_state().revisions.clone();
        let expiries = db.default_state().expiries.clone();
        let live_body_bytes = db.default_state().live_body_bytes;
        let vector_sequence = db.default_state().vector_sequence;
        let import_state = db.imports.clone();
        let graph_nodes = db
            .graph
            .as_ref()
            .and_then(|state| state.graph_by_name("g"))
            .map(|graph| graph.node_count());
        assert!(db.flusher.as_ref().unwrap().failed());
        assert!(matches!(db.put(99, &[99.0], b""), Err(Error::Poisoned)));
        assert_eq!(db.sequence, before + 1, "next write must not append");
        drop(db);
        let reopened = Database::open(&path).unwrap();
        assert_eq!(reopened.sequence, before + 1);
        assert_eq!(
            records,
            *reopened.default_state().records.resident().unwrap(),
            "appended {kind} returned {result:?}"
        );
        assert_eq!(revisions, reopened.default_state().revisions);
        assert_eq!(expiries, reopened.default_state().expiries);
        assert_eq!(live_body_bytes, reopened.default_state().live_body_bytes);
        assert_eq!(vector_sequence, before + 1);
        assert_eq!(import_state, reopened.imports);
        if let Some(nodes) = graph_nodes {
            assert_eq!(nodes, 1);
            assert_eq!(reopened.graph("g").unwrap().info().node_count, 1);
        }
        match kind {
            "delete" => assert!(reopened.get(1).unwrap().is_none()),
            "batch" | "import" | "graph" => {
                assert!(reopened.get(1).unwrap().is_none());
                assert_eq!(reopened.get(2).unwrap().unwrap().payload, b"two");
                assert_eq!(reopened.get(3).unwrap().unwrap().payload, b"three");
            }
            _ => assert_eq!(reopened.get(2).unwrap().unwrap().payload, b"two"),
        }
        assert!(result.is_ok(), "appended {kind} returned {result:?}");
    }

    #[test]
    fn post_append_put() {
        post_append_contract("put");
    }

    #[test]
    fn post_append_put_with_expiry() {
        post_append_contract("expiry");
    }

    #[test]
    fn post_append_delete() {
        post_append_contract("delete");
    }

    #[test]
    fn post_append_write_batch() {
        post_append_contract("batch");
    }

    #[test]
    fn post_append_import() {
        post_append_contract("import");
    }

    #[test]
    fn post_append_graph_vectors() {
        post_append_contract("graph");
    }

    #[test]
    fn resident_writes_refuse_read_only_before_append() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("apply-read-only.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.put(1, &[1.0], b"old").unwrap();
        db.create_graph("g").unwrap();
        drop(db);
        let mut db = Database::open_read_only(&path).unwrap();
        let sequence = db.sequence;
        let length = std::fs::metadata(&path).unwrap().len();
        let rows = [Mutation::Delete { id: 1 }];
        let marker = format::ImportMarker {
            job: 1,
            chunk: 1,
            rows_committed: 1,
            rows_skipped: 0,
            flags: 0,
            digest: import::chunk_digest(&rows, InvalidRowPolicy::RejectChunk),
        };
        assert!(matches!(db.put(2, &[2.0], b""), Err(Error::ReadOnly)));
        assert!(matches!(
            db.put_with_expiry(2, &[2.0], b"", &Metadata::new(), Some(u64::MAX)),
            Err(Error::ReadOnly)
        ));
        assert!(matches!(db.delete(1), Err(Error::ReadOnly)));
        assert!(matches!(db.write_batch(&rows), Err(Error::ReadOnly)));
        assert!(matches!(
            db.commit_import_frame(0, &rows, &marker),
            Err(Error::ReadOnly)
        ));
        assert!(matches!(db.graph_mut("g"), Err(Error::ReadOnly)));
        assert_eq!(db.sequence, sequence);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), length);
        assert_eq!(db.get(1).unwrap().unwrap().payload, b"old");
        assert!(db.get(2).unwrap().is_none());
    }

    #[test]
    fn resident_apply_preserves_graph_rebuild_and_accounting_after_append() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("apply-derived.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.put(1, &[1.0], b"old").unwrap();
        db.create_graph("g").unwrap();
        db.graph_mut("g")
            .unwrap()
            .write_batch(&[
                property_graph::GraphOp::CreateNode {
                    key: "node".into(),
                    labels: Vec::new(),
                    properties: Metadata::new(),
                },
                property_graph::GraphOp::Attach {
                    node: "node".into(),
                    collection: "default".into(),
                    record: 1,
                },
            ])
            .unwrap();
        db.start_hnsw_rebuild(
            HnswConfig::default(),
            DistanceMetric::SquaredL2,
            HnswRebuildLimits::default(),
        )
        .unwrap();
        db.fail_flusher_after_commit = true;
        db.put(1, &[2.0], b"replacement").unwrap();
        let sequence = db.sequence;
        assert_eq!(
            db.graph
                .as_ref()
                .unwrap()
                .graph_by_name("g")
                .unwrap()
                .graph_sequence(),
            sequence
        );
        let (_, job) = db.rebuild.as_ref().unwrap();
        assert!(job.covers_vector_sequence(sequence));
        let buffer = job.progress().catchup_buffer.unwrap();
        assert_eq!(buffer.buffered_ids, 1);
        assert_eq!(buffer.buffer_vector_bytes, 8);
        let state = db.default_state();
        assert_eq!(state.vector_sequence, sequence);
        assert_eq!(state.revisions.get(&1), Some(&sequence));
        let bodies = state
            .records
            .resident()
            .unwrap()
            .values()
            .map(format::record_body_len)
            .sum::<u64>();
        assert_eq!(state.live_body_bytes, bodies);
    }

    #[test]
    fn periodic_durability_covers_durable_groups_and_validates_intervals() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("group.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        for invalid in [
            std::time::Duration::ZERO,
            std::time::Duration::from_micros(999),
            MAX_FLUSH_INTERVAL + std::time::Duration::from_millis(1),
        ] {
            assert!(matches!(
                Durability::periodic(invalid),
                Err(Error::InvalidDurability(_))
            ));
            assert!(matches!(
                db.set_durability(Durability::Periodic { interval: invalid }),
                Err(Error::InvalidDurability(_))
            ));
        }
        assert!(Durability::periodic(MIN_FLUSH_INTERVAL).is_ok());
        assert!(Durability::periodic(MAX_FLUSH_INTERVAL).is_ok());
        assert_eq!(db.durability(), Durability::default());

        db.set_durability(periodic(60_000)).unwrap();
        let before = syncs();
        db.durable_group(|db| {
            db.put(1, &[1.0], b"")?;
            db.put(2, &[2.0], b"")
        })
        .unwrap()
        .unwrap();
        assert_eq!(syncs(), before);
        assert_eq!(db.unsynced_commits(), 2);
        db.close().unwrap();
        assert_eq!(Database::open(&path).unwrap().len(), 2);
    }

    #[test]
    fn periodic_is_inert_for_read_only_and_none_is_fixed_for_memory_handles() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("ro.vlite");
        Database::create(&path, 1)
            .unwrap()
            .put(1, &[1.0], b"")
            .unwrap();
        let mut db = Database::open_read_only(&path).unwrap();
        assert!(db.flusher.is_none());
        assert_eq!(db.durability(), Durability::default());
        db.set_durability(periodic(10)).unwrap();
        assert!(db.flusher.is_none());
        assert_eq!(db.durability(), periodic(10));
        assert!(matches!(
            db.set_durability(Durability::None),
            Err(Error::InvalidDurability(_))
        ));
        db.sync().unwrap();
        db.close().unwrap();

        let mut db = Database::open(&path).unwrap();
        assert!(matches!(
            db.set_durability(Durability::None),
            Err(Error::InvalidDurability(_))
        ));
        assert_eq!(db.durability(), Durability::default());
        assert!(db.flusher.is_some(), "a rejected mode keeps the flusher");
        db.close().unwrap();

        let mut db = Database::create_in_memory(1, CreateOptions::default()).unwrap();
        assert_eq!(db.durability(), Durability::None);
        for durable in [Durability::Full, periodic(10)] {
            assert!(matches!(
                db.set_durability(durable),
                Err(Error::InvalidDurability(_))
            ));
        }
        db.set_durability(Durability::None).unwrap();
        assert!(db.flusher.is_none());
        db.put(1, &[1.0], b"").unwrap();
        db.sync().unwrap();
        assert_eq!(db.unsynced_commits(), 0);
        let reopened = Database::open_from_bytes(db.to_bytes().unwrap(), None).unwrap();
        assert_eq!(reopened.durability(), Durability::None);
        assert_eq!(reopened.len(), 1);
    }

    #[test]
    fn traversal_kernel_tracks_exact_metric_and_falls_back_outside_f32_range() {
        let mut state = 7u64;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        };
        for length in (0..70).chain([767, 768, 1536]) {
            let a: Vec<f32> = (0..length).map(|_| next()).collect();
            let b: Vec<f32> = (0..length).map(|_| next()).collect();
            let (a_norm, b_norm) = (vector_norm(&a), vector_norm(&b));
            #[cfg(target_arch = "x86_64")]
            if traversal_avx2::available() {
                // SAFETY: AVX2 support was detected at runtime.
                let (l2, dot) = unsafe {
                    (
                        traversal_avx2::squared_l2(&a, &b),
                        traversal_avx2::dot(&a, &b),
                    )
                };
                assert_eq!(l2.to_bits(), squared_l2_lanes(&a, &b).to_bits());
                assert_eq!(dot.to_bits(), dot_lanes(&a, &b).to_bits());
            }
            for metric in [
                DistanceMetric::SquaredL2,
                DistanceMetric::Cosine,
                DistanceMetric::InnerProduct,
            ] {
                let exact = metric_distance(&a, &b, metric, a_norm, b_norm);
                let fast = traversal_distance(&a, &b, metric, a_norm, b_norm);
                match (exact, fast) {
                    (Some(exact), Some(fast)) => assert!(
                        (exact - fast).abs() <= 1e-5 * exact.abs().max(1.0),
                        "{metric:?} length={length}: {exact} vs {fast}"
                    ),
                    (exact, fast) => assert_eq!(exact, fast, "{metric:?} length={length}"),
                }
            }
        }
        for (a, b) in [
            (vec![1e30f32, -1e30], vec![-1e30f32, 1e30]),
            (vec![1e-20f32, 3e-20], vec![-2e-20f32, 1e-20]),
            (vec![0.5f32; 33], vec![0.5f32; 33]),
        ] {
            let (a_norm, b_norm) = (vector_norm(&a), vector_norm(&b));
            for metric in [DistanceMetric::SquaredL2, DistanceMetric::Cosine] {
                assert_eq!(
                    traversal_distance(&a, &b, metric, a_norm, b_norm),
                    metric_distance(&a, &b, metric, a_norm, b_norm),
                    "{metric:?} {a:?}"
                );
            }
        }
        assert_eq!(
            traversal_distance(&[0.0], &[1.0], DistanceMetric::Cosine, 0.0, 1.0),
            None
        );
    }
    #[test]
    fn committed_mutations_keep_graph_until_buffer_overflow_and_failed_inputs_do_not_change_it() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = Database::create(directory.path().join("buffer.vlite"), 1).unwrap();
        db.put(0, &[0.0], b"").unwrap();
        db.build_hnsw(HnswConfig::default()).unwrap();
        for id in 0..MAX_HNSW_BUFFER_IDS as u64 {
            db.put(id, &[id as f32], b"").unwrap();
            assert_eq!(
                db.default_state().index.as_ref().unwrap().buffer_usage().0,
                id as usize + 1
            );
        }
        let before = db.default_state().index.as_ref().unwrap().buffer_usage();
        assert!(db.put(999, &[], b"").is_err());
        db.write_batch(&[]).unwrap();
        assert!(!db.delete(999).unwrap());
        assert_eq!(
            db.default_state().index.as_ref().unwrap().buffer_usage(),
            before
        );
        db.put(0, &[-1.0], b"").unwrap();
        assert_eq!(
            db.default_state().index.as_ref().unwrap().buffer_usage(),
            before
        );
        db.put(1000, &[-2.0], b"").unwrap();
        assert!(db.default_state().index.is_none());
        assert_eq!(
            db.search_approximate(&[-2.0], 1, 100, HnswConfig::default())
                .unwrap()[0]
                .id,
            1000
        );
        assert_eq!(
            db.default_state().index.as_ref().unwrap().buffer_usage(),
            (0, 0)
        );
        db.delete(1000).unwrap();
        db.build_hnsw(HnswConfig::default()).unwrap();
        assert_eq!(
            db.default_state().index.as_ref().unwrap().buffer_usage(),
            (0, 0)
        );
        db.file = LockedFile::disk(File::open(directory.path().join("buffer.vlite")).unwrap());
        assert!(matches!(
            db.put(999, &[0.0], b""),
            Err(Error::CommitIndeterminate(_))
        ));
        assert_eq!(
            db.default_state().index.as_ref().unwrap().buffer_usage(),
            (0, 0)
        );
        assert!(matches!(
            db.search_approximate(&[0.0], 1, 100, HnswConfig::default()),
            Err(Error::Poisoned)
        ));
        assert!(matches!(
            db.search_approximate_ready(&[0.0], 1, 100, HnswConfig::default()),
            Err(Error::Poisoned)
        ));
    }
    use std::io::Cursor;

    struct FailingWriter {
        bytes: Cursor<Vec<u8>>,
        remaining: usize,
    }

    impl Write for FailingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.remaining == 0 {
                return Err(io::Error::other("injected disk full"));
            }
            let written = self
                .bytes
                .write(&bytes[..bytes.len().min(self.remaining)])?;
            self.remaining -= written;
            Ok(written)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Seek for FailingWriter {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.bytes.seek(position)
        }
    }

    #[test]
    fn short_writes_and_sync_errors_are_not_successful_commits() {
        let record = Record {
            vector: vec![1.0],
            payload: b"data".to_vec(),
            metadata: Metadata::new(),
        };
        let frame = format::frame(1, 42, Some(&record));
        for cut in 0..frame.len() {
            let mut writer = FailingWriter {
                bytes: Cursor::new(Vec::new()),
                remaining: cut,
            };
            let synced = Cell::new(false);
            let result = append_and_sync(&mut writer, 0, &frame, |_| {
                synced.set(true);
                Ok(())
            });
            assert!(result.is_err());
            assert!(!synced.get());
            assert_eq!(writer.bytes.into_inner(), frame[..cut]);
        }
        let mut cursor = Cursor::new(Vec::new());
        let result = append_and_sync(&mut cursor, 0, &frame, |writer| {
            assert_eq!(writer.get_ref(), &frame);
            Err(io::Error::other("injected sync failure"))
        });
        assert!(result.is_err());
        assert_eq!(cursor.into_inner(), frame);
    }

    #[test]
    fn failed_commit_poisoning_prevents_stale_reads_and_further_writes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("poison.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.put(1, &[1.0], b"original").unwrap();
        db.build_hnsw(HnswConfig::default()).unwrap();
        // A read-only descriptor deterministically fails the next disk write.
        db.file = LockedFile::disk(File::open(&path).unwrap());
        assert!(matches!(
            db.put(1, &[2.0], b"replacement"),
            Err(Error::CommitIndeterminate(_))
        ));
        assert_eq!(db.sequence, 1);
        assert_eq!(
            db.default_state()
                .records
                .resident()
                .unwrap()
                .get(&1)
                .unwrap()
                .payload,
            b"original"
        );
        assert!(matches!(db.get(1), Err(Error::Poisoned)));
        assert!(matches!(db.search(&[1.0], 1), Err(Error::Poisoned)));
        assert!(matches!(
            db.search_approximate(&[1.0], 1, 10, HnswConfig::default()),
            Err(Error::Poisoned)
        ));
        assert!(matches!(
            db.build_hnsw(HnswConfig::default()),
            Err(Error::Poisoned)
        ));
        assert!(matches!(db.put(2, &[1.0], b""), Err(Error::Poisoned)));
        assert!(matches!(db.delete(1), Err(Error::Poisoned)));
        assert!(matches!(db.close(), Err(Error::Poisoned)));
        assert_eq!(
            Database::open(path)
                .unwrap()
                .get(1)
                .unwrap()
                .unwrap()
                .payload,
            b"original"
        );
    }

    #[test]
    fn exhausted_sequence_rejects_mutation_without_poisoning_or_writing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sequence.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.sequence = u64::MAX;
        assert!(matches!(
            db.put(1, &[1.0], b""),
            Err(Error::SequenceExhausted)
        ));
        assert!(matches!(
            db.write_batch(&[Mutation::Delete { id: 1 }]),
            Err(Error::SequenceExhausted)
        ));
        db.write_batch(&[]).unwrap();
        assert!(!db.poisoned);
        assert!(db.get(1).unwrap().is_none());
        assert_eq!(db.file.len().unwrap(), format::HEADER_SIZE);
    }

    #[test]
    fn close_and_drop_unlock_even_when_a_descriptor_is_duplicated() {
        let directory = tempfile::tempdir().unwrap();
        for explicitly_close in [true, false] {
            let path = directory.path().join(format!("{explicitly_close}.vlite"));
            let db = Database::create(&path, 1).unwrap();
            // A Unix fork inherits the same open file description, just as
            // try_clone does; its lifetime must not extend database ownership.
            let duplicate = db.file.try_clone().unwrap();
            if explicitly_close {
                db.close().unwrap();
            } else {
                drop(db);
            }
            Database::open(&path).unwrap().close().unwrap();
            drop(duplicate);
        }
    }

    #[test]
    fn failed_batch_write_poisoning_preserves_all_in_memory_records() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("batch-poison.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.put(1, &[1.0], b"old").unwrap();
        db.file = LockedFile::disk(File::open(&path).unwrap());
        assert!(matches!(
            db.write_batch(&[
                Mutation::Delete { id: 1 },
                Mutation::Put {
                    id: 2,
                    vector: vec![2.0],
                    payload: Vec::new()
                },
            ]),
            Err(Error::CommitIndeterminate(_))
        ));
        assert_eq!(db.default_state().records.len(), 1);
        assert_eq!(
            db.default_state()
                .records
                .resident()
                .unwrap()
                .get(&1)
                .unwrap()
                .payload,
            b"old"
        );
        assert!(matches!(db.write_batch(&[]), Err(Error::Poisoned)));
        drop(db);
        let db = Database::open(&path).unwrap();
        assert_eq!(db.len(), 1);
        assert!(db.get(2).unwrap().is_none());
    }

    #[test]
    fn batch_sync_is_once_and_failure_may_leave_a_complete_atomic_commit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("batch-sync.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.put(1, &[1.0], b"old").unwrap();
        let operations = [
            Mutation::Delete { id: 1 },
            Mutation::Put {
                id: 2,
                vector: vec![2.0],
                payload: Vec::new(),
            },
        ];
        let frame = format::FrameWriter::bare(2).batch(0, &operations, 36, None);
        let sync_count = Cell::new(0);
        let result = db.commit_frame_with_sync(2, &frame, |file| {
            sync_count.set(sync_count.get() + 1);
            file.sync_all()?;
            Err(io::Error::other("injected failure after flush"))
        });
        assert!(matches!(result, Err(Error::CommitIndeterminate(_))));
        assert_eq!(sync_count.get(), 1);
        assert_eq!(db.sequence, 1);
        assert!(matches!(db.get(1), Err(Error::Poisoned)));
        drop(db);
        let db = Database::open(&path).unwrap();
        assert_eq!(db.len(), 1);
        assert!(db.get(1).unwrap().is_none());
        assert_eq!(db.get(2).unwrap().unwrap().vector, [2.0]);
    }

    #[test]
    fn commit_keeps_only_the_required_output_buffer_at_sync() {
        use crate::test_globals::{counted, live};

        let dir = tempfile::tempdir().unwrap();
        let record = Record {
            vector: vec![1.0, 2.0],
            payload: vec![0x5a; MAX_PAYLOAD_BYTES],
            metadata: Metadata::new(),
        };
        let frame = format::frame(1, 42, Some(&record));
        let samples = [
            ("plain", false, false),
            ("timestamps", true, false),
            ("encrypted", false, true),
            ("both", true, true),
        ]
        .map(|(name, timestamps, encrypted)| {
            let path = dir.path().join(name);
            let key = encrypted.then(|| EncryptionKey::from_bytes([7; 32]));
            let options = CreateOptions {
                encryption: key.clone(),
                commit_timestamps: timestamps,
                ..CreateOptions::default()
            };
            let mut db = Database::create_with_options(&path, 2, options)
                .unwrap()
                .with_durability(Durability::Full)
                .unwrap();
            db.set_commit_clock(Box::new(|| 1234));
            let start = db.end;
            let mut held = None;
            let (result, _) = counted(|| {
                db.commit_frame_with_sync(1, &frame, |file| {
                    held = Some(live());
                    file.sync_all()
                })
            });
            result.unwrap();
            let written = (db.end - start) as usize;
            assert_eq!(db.file.len().unwrap(), db.end);
            db.close().unwrap();

            let reopened = match &key {
                Some(key) => Database::open_read_only_encrypted(&path, key),
                None => Database::open_read_only(&path),
            }
            .unwrap();
            assert!(reopened.get(42).unwrap() == Some(&record), "{name}");
            assert_eq!(
                reopened.commit_times,
                timestamps.then_some((1, 1234)).as_slice()
            );
            let required = if encrypted || timestamps { written } else { 0 };
            (name, held.expect("commit must sync"), required)
        });
        // The input is already encoded. Only a timestamp or encryption
        // needs a separate output, never a second copy of that output.
        eprintln!("commit buffers (mode, held at sync, required): {samples:?}");
        for (name, held, required) in samples {
            assert!(held <= required + 4096, "{name}: {samples:?}");
        }
    }

    #[test]
    fn poisoned_database_refuses_ann_snapshot_save_and_load() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("poisoned-ann.vlite");
        let sidecar = Database::ann_snapshot_path(&path);
        let mut db = Database::create(&path, 1).unwrap();
        db.put(1, &[1.0], b"").unwrap();
        db.build_hnsw(HnswConfig::default()).unwrap();
        db.save_ann_snapshot(&sidecar).unwrap();
        let saved = std::fs::read(&sidecar).unwrap();
        let record = Record {
            vector: vec![2.0],
            payload: Vec::new(),
            metadata: Metadata::new(),
        };
        let frame = format::frame(2, 2, Some(&record));
        let result = db.commit_frame_with_sync(2, &frame, |_| {
            Err(io::Error::other("injected failure after flush"))
        });
        assert!(matches!(result, Err(Error::CommitIndeterminate(_))));
        assert!(matches!(
            db.save_ann_snapshot(&sidecar),
            Err(Error::Poisoned)
        ));
        assert!(matches!(
            db.load_ann_snapshot(&sidecar),
            Err(Error::Poisoned)
        ));
        assert_eq!(std::fs::read(&sidecar).unwrap(), saved);
    }

    #[test]
    fn short_batch_writes_never_sync_and_success_syncs_once() {
        let operations = [Mutation::Delete { id: 1 }, Mutation::Delete { id: 2 }];
        let frame = format::FrameWriter::bare(1).batch(0, &operations, 32, None);
        for cut in 0..frame.len() {
            let mut writer = FailingWriter {
                bytes: Cursor::new(Vec::new()),
                remaining: cut,
            };
            let sync_count = Cell::new(0);
            assert!(
                append_and_sync(&mut writer, 0, &frame, |_| {
                    sync_count.set(sync_count.get() + 1);
                    Ok(())
                })
                .is_err()
            );
            assert_eq!(sync_count.get(), 0);
        }
        let sync_count = Cell::new(0);
        let mut writer = Cursor::new(Vec::new());
        append_and_sync(&mut writer, 0, &frame, |_| {
            sync_count.set(sync_count.get() + 1);
            Ok(())
        })
        .unwrap();
        assert_eq!(sync_count.get(), 1);
        assert_eq!(writer.into_inner(), frame);
    }

    // -------------------------------------------- DD-009 S3 (c) commit meter

    /// Records each frame the database reserves and refuses the one a test
    /// names.
    #[cfg(feature = "server")]
    #[derive(Default)]
    struct TestMeter {
        reserved: std::sync::Mutex<Vec<(u64, u64)>>,
        refuse: std::sync::Mutex<Option<(u64, CommitRefusal)>>,
        indeterminate_calls: std::sync::atomic::AtomicU64,
    }

    #[cfg(feature = "server")]
    impl CommitMeter for std::sync::Arc<TestMeter> {
        fn admit(&self, sequence: u64, bytes: u64) -> std::result::Result<(), CommitRefusal> {
            match *self.refuse.lock().unwrap() {
                Some((at, refusal)) if at == sequence => Err(refusal),
                _ => {
                    self.reserved.lock().unwrap().push((sequence, bytes));
                    Ok(())
                }
            }
        }

        fn indeterminate(&self) {
            self.indeterminate_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[cfg(feature = "server")]
    fn metered(db: &mut Database) -> std::sync::Arc<TestMeter> {
        let meter = std::sync::Arc::new(TestMeter::default());
        db.install_commit_meter(Box::new(meter.clone())).unwrap();
        assert!(db.install_commit_meter(Box::new(meter.clone())).is_err());
        meter
    }

    #[cfg(feature = "server")]
    fn indeterminate(meter: &TestMeter) -> u64 {
        meter
            .indeterminate_calls
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The sequence and exact appended length of the frame `write` commits.
    #[cfg(feature = "server")]
    fn appended(db: &mut Database, write: impl FnOnce(&mut Database)) -> (u64, u64) {
        let end = db.end;
        write(db);
        (db.sequence, db.end - end)
    }

    /// DD-009 S3 (c), design 4.2 rows 304 and 310: the meter sees every frame
    /// once, before its append, with its exact output length (time anchor
    /// and encryption included). A validation failure reserves nothing, and
    /// grouped frames reserve one by one.
    #[cfg(feature = "server")]
    #[test]
    fn commit_meter_reserves_each_frames_exact_output_before_append() {
        let directory = tempfile::tempdir().unwrap();
        for (name, timestamps, encrypted) in [
            ("plain", false, false),
            ("timestamps", true, false),
            ("encrypted", false, true),
        ] {
            let options = CreateOptions {
                commit_timestamps: timestamps,
                encryption: encrypted.then(|| EncryptionKey::from_bytes([0x61; 32])),
                ..CreateOptions::default()
            };
            let path = directory.path().join(format!("{name}.vlite"));
            let mut db = Database::create_with_options(&path, 2, options).unwrap();
            if timestamps {
                db.set_commit_clock(Box::new(|| 1_700_000_000_000));
            }
            let meter = metered(&mut db);
            let mut expected = vec![
                appended(&mut db, |db| db.put(1, &[1.0, 2.0], b"one").unwrap()),
                appended(&mut db, |db| db.put(2, &[3.0, 4.0], &[9; 300]).unwrap()),
                appended(&mut db, |db| {
                    db.write_batch(&[
                        Mutation::Put {
                            id: 3,
                            vector: vec![5.0, 6.0],
                            payload: Vec::new(),
                        },
                        Mutation::Delete { id: 1 },
                    ])
                    .unwrap()
                }),
                appended(&mut db, |db| assert!(db.delete(2).unwrap())),
                appended(&mut db, |db| {
                    db.create_collection(
                        "metered",
                        CollectionSpec {
                            dimensions: 2,
                            settings: Default::default(),
                        },
                    )
                    .unwrap();
                }),
                appended(&mut db, |db| {
                    db.create_graph("metered").unwrap();
                }),
            ];
            let before = (db.sequence, db.end);
            assert!(db.put(9, &[1.0], b"").is_err(), "{name}");
            assert_eq!((db.sequence, db.end), before, "{name}");
            db.durable_group(|db| {
                expected.push(appended(db, |db| db.put(10, &[1.0, 1.0], b"").unwrap()));
                expected.push(appended(db, |db| db.put(11, &[1.0, 1.0], b"").unwrap()));
            })
            .unwrap();
            assert_eq!(*meter.reserved.lock().unwrap(), expected, "{name}");
            assert!(
                expected.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1),
                "{name}"
            );
            assert_eq!(indeterminate(&meter), 0, "{name}");
        }
    }

    /// DD-009 S3 (c), design 4.2 row 309: a refused frame appends nothing,
    /// keeps the handle healthy and is not indeterminate; the next admitted
    /// frame takes the same sequence. In a group, a refusal is that job's
    /// own result.
    #[cfg(feature = "server")]
    #[test]
    fn commit_meter_refusal_appends_nothing_and_keeps_the_handle_healthy() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("refused.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.put(1, &[1.0], b"kept").unwrap();
        let meter = metered(&mut db);
        let length = |path: &std::path::Path| std::fs::metadata(path).unwrap().len();
        let before = (db.sequence, db.end, length(&path));
        *meter.refuse.lock().unwrap() =
            Some((before.0 + 1, CommitRefusal::UnarchivedBudgetExceeded));
        let error = db.put(2, &[2.0], b"refused").unwrap_err();
        assert_eq!(
            commit_refusal(&error),
            Some(CommitRefusal::UnarchivedBudgetExceeded)
        );
        assert_eq!((db.sequence, db.end, length(&path)), before);
        assert!(db.get(2).unwrap().is_none());
        *meter.refuse.lock().unwrap() = Some((before.0 + 2, CommitRefusal::ArchivePositionUnknown));
        let (first, second) = db
            .durable_group(|db| (db.put(3, &[3.0], b"grouped"), db.put(4, &[4.0], b"refused")))
            .unwrap();
        first.unwrap();
        assert_eq!(
            commit_refusal(&second.unwrap_err()),
            Some(CommitRefusal::ArchivePositionUnknown)
        );
        assert_eq!(db.sequence, before.0 + 1);
        *meter.refuse.lock().unwrap() = None;
        db.put(5, &[5.0], b"next").unwrap();
        assert_eq!(db.sequence, before.0 + 2);
        assert_eq!(indeterminate(&meter), 0);
        drop(db);
        let db = Database::open(&path).unwrap();
        assert!(db.get(2).unwrap().is_none());
        assert!(db.get(4).unwrap().is_none());
        for (id, payload) in [(1, b"kept".as_slice()), (3, b"grouped"), (5, b"next")] {
            assert_eq!(db.get(id).unwrap().unwrap().payload, payload);
        }
    }

    /// DD-009 S3 (c), design 4.2 row 309: an append, or a shared group sync,
    /// that fails after admission reports exactly one indeterminate outcome
    /// (never a refund) and poisons the handle as before.
    #[cfg(feature = "server")]
    #[test]
    fn commit_meter_reports_an_indeterminate_append_or_group_sync_once() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = Database::create(directory.path().join("append.vlite"), 1).unwrap();
        let meter = metered(&mut db);
        let record = Record {
            vector: vec![1.0],
            payload: Vec::new(),
            metadata: Metadata::new(),
        };
        let frame = format::frame(1, 1, Some(&record));
        let result = db.commit_frame_with_sync(1, &frame, |_| {
            Err(io::Error::other("injected failure after flush"))
        });
        assert!(matches!(result, Err(Error::CommitIndeterminate(_))));
        assert_eq!(*meter.reserved.lock().unwrap(), [(1, frame.len() as u64)]);
        assert_eq!(indeterminate(&meter), 1);
        assert!(matches!(db.put(2, &[2.0], b""), Err(Error::Poisoned)));
        assert_eq!(indeterminate(&meter), 1);

        let mut db = Database::create(directory.path().join("group.vlite"), 1)
            .unwrap()
            .with_durability(Durability::Full)
            .unwrap();
        let meter = metered(&mut db);
        db.fail_next_group_sync = true;
        let result = db.durable_group(|db| {
            db.put(1, &[1.0], b"").unwrap();
            db.put(2, &[2.0], b"").unwrap();
        });
        assert!(matches!(result, Err(Error::CommitIndeterminate(_))));
        assert_eq!(meter.reserved.lock().unwrap().len(), 2);
        assert_eq!(indeterminate(&meter), 1);
    }

    /// DD-009 S3 (c), design 3.4: a metered writer never takes the replica
    /// append path, which would extend its log outside the meter. The same
    /// segment still applies to an unmetered follower.
    #[cfg(feature = "server")]
    #[test]
    fn metered_database_refuses_replica_apply() {
        let directory = tempfile::tempdir().unwrap();
        let primary_path = directory.path().join("primary.vlite");
        let mut primary = Database::create(&primary_path, 1).unwrap();
        primary.put(1, &[1.0], b"one").unwrap();
        drop(primary);
        let copy = |name: &str| {
            let path = directory.path().join(name);
            std::fs::copy(&primary_path, &path).unwrap();
            path
        };
        let (metered_path, plain_path) = (copy("metered.vlite"), copy("plain.vlite"));
        let mut primary = Database::open(&primary_path).unwrap();
        primary.put(2, &[2.0], b"two").unwrap();
        let segment = primary.export_log(1, 1 << 20).unwrap();
        let mut follower = Database::open(&metered_path).unwrap();
        let meter = metered(&mut follower);
        let error = follower
            .replica_extend(&segment.frames, segment.last_sequence, None)
            .unwrap_err();
        assert!(matches!(error, Error::InvalidQuery(_)), "{error:?}");
        assert_eq!(follower.sequence, 1);
        assert!(follower.get(2).unwrap().is_none());
        assert!(meter.reserved.lock().unwrap().is_empty());
        let mut plain = Database::open(&plain_path).unwrap();
        plain
            .replica_extend(&segment.frames, segment.last_sequence, None)
            .unwrap();
        assert_eq!(plain.get(2).unwrap().unwrap().payload, b"two");
    }
}

#[cfg(test)]
mod v4_tests {
    use super::*;
    use crate::format::{ImportMarker, MARKER_ABORTED, MARKER_FINISHED};
    use std::fs;

    fn decode_hex(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        digits
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    fn chunk(job: u64, chunk: u64, rows: &[Mutation], skipped: u32) -> ImportMarker {
        ImportMarker {
            job,
            chunk,
            rows_committed: rows.len() as u64,
            rows_skipped: u64::from(skipped),
            flags: 0,
            digest: import::chunk_digest(rows, InvalidRowPolicy::RejectChunk),
        }
    }

    fn close_marker(job: u64, chunk: u64, flags: u32) -> ImportMarker {
        ImportMarker {
            job,
            chunk,
            rows_committed: 0,
            rows_skipped: 0,
            flags,
            digest: [0; 32],
        }
    }

    fn put(id: u64, vector: &[f32], payload: &[u8]) -> Mutation {
        Mutation::Put {
            id,
            vector: vector.to_vec(),
            payload: payload.to_vec(),
        }
    }

    #[test]
    fn v4_writer_matches_independently_encoded_golden_bytes() {
        let expected = decode_hex(include_str!("../tests/fixtures/v4.hex"));
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("v4.vlite");
        fs::write(&path, &expected[..32]).unwrap();
        let mut db = Database::open(&path).unwrap();
        assert_eq!(db.lineage(), Some(0x0123_4567_89ab_cdef));
        let info = db
            .create_collection(
                "docs",
                CollectionSpec {
                    dimensions: 3,
                    settings: CollectionSettings::default(),
                },
            )
            .unwrap();
        assert_eq!(info.id, 1);
        let settings = CollectionSettings {
            text_fields: vec!["title".into()],
            ..CollectionSettings::default()
        };
        assert_eq!(
            db.set_collection_settings("default", settings).unwrap(),
            SettingsPersistence::Persisted
        );
        db.put(9, &[0.0, 2.0], b"b").unwrap();
        assert_eq!(
            db.collection_mut("docs")
                .unwrap()
                .put(5, &[1.0, 2.0, 3.0], b"x")
                .unwrap(),
            4
        );
        let rows = [put(6, &[4.0, 5.0, 6.0], b"y")];
        assert_eq!(db.imports.next_job_id(), Some(1));
        db.commit_import_frame(1, &rows, &chunk(1, 1, &rows, 0))
            .unwrap();
        db.close().unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);

        let db = Database::open(&path).unwrap();
        let status = db.import_status(1).unwrap();
        assert_eq!(status.collection, "docs");
        assert_eq!(status.state, ImportState::Open);
        assert_eq!((status.last_chunk, status.rows_committed), (1, 1));
        assert_eq!(status.last_digest, chunk(1, 1, &rows, 0).digest);
        assert_eq!(db.collection("docs").unwrap().revision(6).unwrap(), Some(5));
        assert_eq!(db.imports.next_job_id(), Some(2));
    }

    #[test]
    fn chunk_digest_is_full_sha256_of_canonical_entries_and_policy() {
        let rows = [put(6, &[4.0, 5.0, 6.0], b"y")];
        let digest = import::chunk_digest(&rows, InvalidRowPolicy::RejectChunk);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "59bb806719e92c3ca406492e13ea608f12455d914fb71a23f3298b293875b1c8"
        );
        assert_ne!(
            import::chunk_digest(&rows, InvalidRowPolicy::SkipInvalid),
            digest
        );
    }

    fn v4_with_docs(path: &Path) -> Database {
        let mut db = Database::create_with_format(path, 2, FormatVersion::V4).unwrap();
        db.create_collection(
            "docs",
            CollectionSpec {
                dimensions: 2,
                settings: CollectionSettings::default(),
            },
        )
        .unwrap();
        db
    }

    #[test]
    fn import_hook_requires_v4_and_open_jobs_block_drop_until_closed() {
        let directory = tempfile::tempdir().unwrap();
        let mut v3 =
            Database::create_with_format(directory.path().join("v3.vlite"), 2, FormatVersion::V3)
                .unwrap();
        let rows = [put(1, &[1.0, 1.0], b"")];
        assert!(matches!(
            v3.commit_import_frame(0, &rows, &chunk(1, 1, &rows, 0)),
            Err(Error::ImportsRequireUpgrade)
        ));
        assert!(matches!(
            v3.import_status(1),
            Err(Error::ImportsRequireUpgrade)
        ));

        let path = directory.path().join("v4.vlite");
        let mut db = v4_with_docs(&path);
        db.commit_import_frame(1, &rows, &chunk(7, 1, &rows, 2))
            .unwrap();
        db.collection_mut("docs").unwrap().delete(1).unwrap();
        assert!(matches!(
            db.drop_collection("docs"),
            Err(Error::CollectionNotEmpty)
        ));
        db.commit_import_frame(1, &[], &close_marker(7, 1, MARKER_FINISHED))
            .unwrap();
        let status = db.import_status(7).unwrap();
        assert_eq!(status.state, ImportState::Finished);
        assert_eq!((status.rows_committed, status.rows_skipped), (1, 2));
        db.drop_collection("docs").unwrap();
        assert!(matches!(db.import_status(8), Err(Error::ImportNotFound)));
        db.close().unwrap();
        let db = Database::open(&path).unwrap();
        assert_eq!(db.import_status(7).unwrap().state, ImportState::Finished);
        assert_eq!(db.collections().unwrap().len(), 1);
    }

    #[test]
    fn invalid_marker_sequences_written_by_a_buggy_caller_fail_closed_on_open() {
        let directory = tempfile::tempdir().unwrap();
        let rows = [put(1, &[1.0, 1.0], b"")];
        let cases: Vec<(&str, Vec<ImportMarker>)> = vec![
            ("gap", vec![chunk(1, 2, &rows, 0)]),
            (
                "rows",
                vec![ImportMarker {
                    rows_committed: 2,
                    ..chunk(1, 1, &rows, 0)
                }],
            ),
            (
                "after-close",
                vec![
                    chunk(1, 1, &rows, 0),
                    close_marker(1, 1, MARKER_ABORTED),
                    chunk(1, 2, &rows, 0),
                ],
            ),
            (
                "both-flags",
                vec![close_marker(1, 0, MARKER_ABORTED | MARKER_FINISHED)],
            ),
            ("close-chunk", vec![close_marker(1, 3, MARKER_FINISHED)]),
        ];
        for (name, markers) in cases {
            let path = directory.path().join(format!("{name}.vlite"));
            let mut db = v4_with_docs(&path);
            for marker in &markers {
                let data: &[Mutation] = if marker.flags == 0 { &rows } else { &[] };
                db.commit_import_frame(1, data, marker).unwrap();
            }
            drop(db);
            assert!(
                matches!(Database::open(&path), Err(Error::Corrupt { .. })),
                "{name} accepted"
            );
        }
    }

    #[test]
    fn v4_compaction_carries_open_jobs_as_snapshots_and_drops_closed_jobs() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.vlite");
        let mut db = v4_with_docs(&source);
        let first = [put(1, &[1.0, 1.0], b"a")];
        let second = [put(2, &[2.0, 2.0], b"b"), put(3, &[3.0, 3.0], b"c")];
        db.commit_import_frame(1, &first, &chunk(3, 1, &first, 1))
            .unwrap();
        db.commit_import_frame(1, &second, &chunk(3, 2, &second, 0))
            .unwrap();
        db.commit_import_frame(1, &first, &chunk(4, 1, &first, 0))
            .unwrap();
        db.commit_import_frame(1, &[], &close_marker(4, 1, MARKER_ABORTED))
            .unwrap();
        let lineage = db.lineage();
        db.close().unwrap();
        let output = directory.path().join("output.vlite");
        let report = maintenance::compact(&source, &output).unwrap();
        assert_eq!(report.output.format_version, 4);
        let detail = maintenance::inspect_detail(&output).unwrap();
        assert_eq!((detail.collections, detail.open_imports), (2, 1));
        assert_ne!(detail.lineage, lineage);
        let mut db = Database::open(&output).unwrap();
        let status = db.import_status(3).unwrap();
        assert_eq!(
            (
                status.state,
                status.last_chunk,
                status.rows_committed,
                status.rows_skipped
            ),
            (ImportState::Open, 2, 3, 1)
        );
        assert_eq!(status.last_digest, chunk(3, 2, &second, 0).digest);
        assert!(matches!(db.import_status(4), Err(Error::ImportNotFound)));
        let third = [put(4, &[4.0, 4.0], b"d")];
        db.commit_import_frame(1, &third, &chunk(3, 3, &third, 0))
            .unwrap();
        db.close().unwrap();
        let db = Database::open(&output).unwrap();
        assert_eq!(db.import_status(3).unwrap().rows_committed, 4);
        assert_eq!(db.collection("docs").unwrap().len(), 4);
    }

    #[test]
    fn candidate_restricted_exact_search_matches_full_scan_on_the_subset() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = Database::create(directory.path().join("c.vlite"), 1).unwrap();
        for id in 0..20u64 {
            db.put(id, &[id as f32], b"").unwrap();
        }
        let subset: BTreeSet<u64> = [3, 7, 11, 99].into();
        let mut stats = SearchStats::default();
        let hits = db
            .default_state()
            .exact_search_candidates(
                &[10.0],
                0.0,
                2,
                &[],
                DistanceMetric::SquaredL2,
                Some(&subset),
                current_time_ms(),
                &mut stats,
            )
            .unwrap();
        assert_eq!(hits.iter().map(|hit| hit.id).collect::<Vec<_>>(), [11, 7]);
        assert_eq!((stats.records_scanned, stats.distance_evaluations), (3, 3));
    }

    #[test]
    fn record_iterator_preserves_order_size_and_snapshot_sharing() {
        let mut records: records::RecordMap = (0..5)
            .map(|id| {
                (
                    id,
                    Record {
                        vector: vec![id as f32],
                        payload: Vec::new(),
                        metadata: Metadata::new(),
                    },
                )
            })
            .collect();
        let snapshot = records.clone();
        let mut iter = records.iter();
        assert_eq!(iter.len(), 5);
        assert_eq!(*iter.next().unwrap().0, 0);
        assert_eq!(*iter.next_back().unwrap().0, 4);
        assert_eq!(iter.size_hint(), (3, Some(3)));
        assert_eq!(iter.map(|(&id, _)| id).collect::<Vec<_>>(), [1, 2, 3]);
        records.get_mut(&2).unwrap().vector[0] = 100.0;
        assert_eq!(snapshot[&2].vector, [2.0]);
        assert_eq!(records[&2].vector, [100.0]);
        assert!(std::ptr::eq(
            snapshot.get(&1).unwrap(),
            records.get(&1).unwrap()
        ));
    }

    #[test]
    fn concrete_exact_iterators_match_full_sort_distance_bits_and_stats() {
        let records: records::RecordMap = (0..4096u64)
            .map(|id| {
                (
                    id,
                    Record {
                        vector: (0..384)
                            .map(|dim| {
                                if id == 0 {
                                    0.0
                                } else {
                                    ((id / 2 * 17 + dim * 31) % 257) as f32 / 128.0 - 1.0
                                }
                            })
                            .collect(),
                        payload: Vec::new(),
                        metadata: Metadata::from([(
                            "group".into(),
                            MetadataValue::Integer((id % 3) as i64),
                        )]),
                    },
                )
            })
            .collect();
        let query: Vec<f32> = (0..384).map(|dim| (dim % 13) as f32 / 16.0).collect();
        let subset: BTreeSet<u64> = (0..9000).step_by(2).collect();
        let filter = [Condition::Eq {
            field: "group".into(),
            value: MetadataValue::Integer(1),
        }];
        let expiries: BTreeMap<u64, u64> = (0..4096)
            .step_by(5)
            .map(|id| (id, if id % 2 == 0 { 100 } else { 101 }))
            .collect();
        let empty_expiries = BTreeMap::new();
        let check = || {
            for metric in [
                DistanceMetric::SquaredL2,
                DistanceMetric::Cosine,
                DistanceMetric::InnerProduct,
            ] {
                let query_norm = validate_metric_query(&query, metric).unwrap();
                for candidates in [None, Some(&subset)] {
                    let visibility = [(&[][..], &empty_expiries), (&filter[..], &expiries)];
                    for (conditions, expiries) in visibility {
                        let scan: Vec<_> = records
                            .iter()
                            .filter(|(id, _)| candidates.is_none_or(|ids| ids.contains(*id)))
                            .collect();
                        let eligible: Vec<_> = scan
                            .iter()
                            .copied()
                            .filter(|(id, record)| {
                                !expiries.get(*id).is_some_and(|&expiry| expiry <= 100)
                                    && metadata::matches(&record.metadata, conditions)
                            })
                            .collect();
                        let mut expected: Vec<_> = eligible
                            .iter()
                            .filter_map(|(id, record)| {
                                metric_distance(
                                    &record.vector,
                                    &query,
                                    metric,
                                    vector_norm(&record.vector),
                                    query_norm,
                                )
                                .map(|distance| SearchHit { id: **id, distance })
                            })
                            .collect();
                        expected.sort_by(|a, b| {
                            a.distance.total_cmp(&b.distance).then(a.id.cmp(&b.id))
                        });
                        for k in [0, 10, records.len() + 1] {
                            let mut stats = SearchStats::default();
                            let actual = exact_search(
                                &records, expiries, &query, query_norm, k, conditions, metric,
                                candidates, 100, &mut stats,
                            );
                            let bits = |hits: &[SearchHit]| {
                                hits.iter()
                                    .map(|hit| (hit.id, hit.distance.to_bits()))
                                    .collect::<Vec<_>>()
                            };
                            assert_eq!(bits(&actual), bits(&expected[..k.min(expected.len())]));
                            assert_eq!(
                                stats.records_scanned,
                                if k == 0 { 0 } else { scan.len() as u64 }
                            );
                            assert_eq!(
                                stats.distance_evaluations,
                                if k == 0 { 0 } else { eligible.len() as u64 }
                            );
                        }
                    }
                }
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        for threads in [1, 4] {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(check);
        }
        #[cfg(target_arch = "wasm32")]
        check();
    }
}

#[cfg(test)]
mod p5_filter_approximation_tests {
    use super::*;

    fn eq_tag(value: &str) -> Vec<Condition> {
        vec![Condition::Eq {
            field: "tag".into(),
            value: MetadataValue::String(value.into()),
        }]
    }

    fn tag(value: &str) -> Metadata {
        Metadata::from([("tag".into(), MetadataValue::String(value.into()))])
    }

    fn settings(kind: MetadataIndexKind) -> CollectionSettings {
        CollectionSettings {
            metadata_indexes: vec![MetadataIndexSpec {
                field: "tag".into(),
                kind,
            }],
            ..CollectionSettings::default()
        }
    }

    fn rows(count: u64, rare_from: u64) -> Vec<Mutation> {
        (0..count)
            .map(|id| Mutation::PutWithMetadata {
                id,
                vector: vec![id as f32 + 1.0, (id % 17) as f32 + 1.0],
                payload: Vec::new(),
                metadata: tag(if id >= rare_from { "rare" } else { "common" }),
            })
            .collect()
    }

    fn assert_exact_subset(
        db: &Database,
        hits: &[SearchHit],
        query: &[f32],
        filter: &[Condition],
        metric: DistanceMetric,
        now_ms: u64,
    ) {
        let state = db.state(0);
        let query_norm = validate_metric_query(query, metric).unwrap();
        let mut eligible: Vec<SearchHit> = state
            .records
            .resident()
            .unwrap()
            .iter()
            .filter(|(id, record)| {
                !state
                    .expiries
                    .get(*id)
                    .is_some_and(|expiry| *expiry <= now_ms)
                    && metadata::matches(&record.metadata, filter)
            })
            .filter_map(|(&id, record)| {
                metric_distance(
                    &record.vector,
                    query,
                    metric,
                    vector_norm(&record.vector),
                    query_norm,
                )
                .map(|distance| SearchHit { id, distance })
            })
            .collect();
        eligible.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.id.cmp(&b.id)));
        let expected: BTreeMap<u64, u64> = eligible
            .into_iter()
            .map(|hit| (hit.id, hit.distance.to_bits()))
            .collect();
        for hit in hits {
            assert_eq!(expected.get(&hit.id), Some(&hit.distance.to_bits()));
            let record = &state.records.resident().unwrap()[&hit.id];
            assert!(metadata::matches(&record.metadata, filter));
            assert!(
                !state
                    .expiries
                    .get(&hit.id)
                    .is_some_and(|expiry| *expiry <= now_ms)
            );
        }
        assert!(hits.windows(2).all(|pair| {
            pair[0].distance.total_cmp(&pair[1].distance).is_lt()
                || (pair[0].distance.to_bits() == pair[1].distance.to_bits()
                    && pair[0].id < pair[1].id)
        }));
    }

    fn assert_matches_oracle(
        db: &Database,
        hits: &[SearchHit],
        query: &[f32],
        filter: &[Condition],
        metric: DistanceMetric,
        now_ms: u64,
        k: usize,
    ) {
        let state = db.state(0);
        let query_norm = validate_metric_query(query, metric).unwrap();
        let mut expected: Vec<SearchHit> = state
            .records
            .resident()
            .unwrap()
            .iter()
            .filter(|(id, record)| {
                !state
                    .expiries
                    .get(*id)
                    .is_some_and(|expiry| *expiry <= now_ms)
                    && metadata::matches(&record.metadata, filter)
            })
            .filter_map(|(&id, record)| {
                metric_distance(
                    &record.vector,
                    query,
                    metric,
                    vector_norm(&record.vector),
                    query_norm,
                )
                .map(|distance| SearchHit { id, distance })
            })
            .collect();
        expected.sort_by(|a, b| a.distance.total_cmp(&b.distance).then(a.id.cmp(&b.id)));
        expected.truncate(k);
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.id, hit.distance.to_bits()))
                .collect::<Vec<_>>(),
            expected
                .iter()
                .map(|hit| (hit.id, hit.distance.to_bits()))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn gated_postings_path_is_deterministic_and_currently_visible() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = Database::create(directory.path().join("p5.vlite"), 2).unwrap();
        db.set_collection_settings("default", settings(MetadataIndexKind::Eq))
            .unwrap();
        db.write_batch(&rows(1200, 1160)).unwrap();
        let config = HnswConfig::default();
        let now = current_time_ms();
        db.build_hnsw_with_metric(config, DistanceMetric::SquaredL2)
            .unwrap();
        db.delete(5).unwrap();
        db.put_with_metadata(5, &[2.0, 3.0], b"", &tag("rare"))
            .unwrap();
        db.update_metadata(6, &tag("rare")).unwrap();
        db.put_with_expiry(7, &[8.0, 3.0], b"", &tag("rare"), Some(now + 60_000))
            .unwrap();
        db.put_with_expiry(8, &[9.0, 3.0], b"", &tag("rare"), Some(now - 1))
            .unwrap();
        db.put_with_expiry(9, &[4.0, 2.0], b"", &tag("rare"), Some(now + 60_000))
            .unwrap();
        db.put_with_metadata(1200, &[1.5, 2.0], b"", &tag("rare"))
            .unwrap();
        let filter = eq_tag("rare");
        let query = [1.0, 2.0];
        let _gate = hnsw::activate_p5_approximation();
        let first = db
            .search_approximate_ready_filtered_with_metric(
                &query,
                20,
                20,
                config,
                &filter,
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        let first_report = hnsw::take_p5_approximation_report().unwrap();
        let second = db
            .search_approximate_ready_filtered_with_metric(
                &query,
                20,
                20,
                config,
                &filter,
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        let second_report = hnsw::take_p5_approximation_report().unwrap();
        assert_eq!(first, second);
        assert_eq!(first_report, second_report);
        assert_eq!(first_report.eligible_count, 45);
        assert!(first_report.used_postings);
        assert!(!first_report.used_summaries);
        assert!(first_report.ef <= first_report.ef_cap);
        assert!(first_report.graph_nodes_visited <= first_report.work_budget as u64);
        assert!(first_report.exact_completion_available);
        assert!(first_report.ef > 20);
        assert!(!first.iter().any(|hit| hit.id == 8));
        assert!(first.iter().any(|hit| {
            hit.id == 5 || hit.id == 6 || hit.id == 7 || hit.id == 9 || hit.id == 1200
        }));
        assert_exact_subset(
            &db,
            &first,
            &query,
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
        );
        let broad = db
            .search_approximate_ready_filtered_with_metric(
                &query,
                20,
                20,
                config,
                &eq_tag("common"),
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        let broad_report = hnsw::take_p5_approximation_report().unwrap();
        assert_eq!(broad_report.eligible_count, 1155);
        assert!(broad_report.ef < first_report.ef);
        assert!(broad_report.work_budget < first_report.work_budget);
        assert_exact_subset(
            &db,
            &broad,
            &query,
            &eq_tag("common"),
            DistanceMetric::SquaredL2,
            current_time_ms(),
        );
        let strict = db
            .search_filtered_with_metric_at(
                &query,
                20,
                &filter,
                DistanceMetric::SquaredL2,
                current_time_ms(),
            )
            .unwrap();
        assert_matches_oracle(
            &db,
            &strict,
            &query,
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
            20,
        );
        assert_exact_subset(
            &db,
            &strict,
            &query,
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
        );
        assert!(
            db.search_approximate_ready_filtered_with_metric(
                &query,
                0,
                20,
                config,
                &filter,
                DistanceMetric::SquaredL2,
            )
            .unwrap()
            .is_empty()
        );
        assert!(hnsw::take_p5_approximation_report().is_none());
        let empty = db
            .search_approximate_ready_filtered_with_metric(
                &query,
                10,
                10,
                config,
                &eq_tag("absent"),
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        assert!(empty.is_empty());
        assert_eq!(
            hnsw::take_p5_approximation_report().unwrap().status,
            hnsw::P5ApproxStatus::Empty
        );
        let over_k = db
            .search_approximate_ready_filtered_with_metric(
                &query,
                100,
                100,
                config,
                &filter,
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        let over_k_report = hnsw::take_p5_approximation_report().unwrap();
        assert_eq!(over_k_report.eligible_count, 45);
        if over_k.len() < 45 {
            assert!(over_k_report.exact_completion_available);
        }
        let strict_over_k = db
            .search_filtered_with_metric_at(
                &query,
                100,
                &filter,
                DistanceMetric::SquaredL2,
                current_time_ms(),
            )
            .unwrap();
        assert_eq!(strict_over_k.len(), 45);
        assert_matches_oracle(
            &db,
            &strict_over_k,
            &query,
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
            100,
        );
    }

    #[test]
    fn summary_candidates_and_exact_fallback_preserve_strict_results() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = Database::create(directory.path().join("summary.vlite"), 2).unwrap();
        db.set_collection_settings("default", settings(MetadataIndexKind::Range))
            .unwrap();
        db.write_batch(&rows(1200, 1100)).unwrap();
        let config = HnswConfig::default();
        db.build_hnsw_with_metric(config, DistanceMetric::Cosine)
            .unwrap();
        let filter = eq_tag("rare");
        let query = [1.0, 2.0];
        let _gate = hnsw::activate_p5_approximation();
        let summary_hits = db
            .search_approximate_ready_filtered_with_metric(
                &query,
                20,
                20,
                config,
                &filter,
                DistanceMetric::Cosine,
            )
            .unwrap();
        let summary_report = hnsw::take_p5_approximation_report().unwrap();
        let summary_again = db
            .search_approximate_ready_filtered_with_metric(
                &query,
                20,
                20,
                config,
                &filter,
                DistanceMetric::Cosine,
            )
            .unwrap();
        let summary_again_report = hnsw::take_p5_approximation_report().unwrap();
        assert_eq!(summary_hits, summary_again);
        assert_eq!(summary_report, summary_again_report);
        assert_eq!(summary_report.eligible_count, 100);
        assert!(!summary_report.used_postings);
        assert!(summary_report.used_summaries);
        assert_exact_subset(
            &db,
            &summary_hits,
            &query,
            &filter,
            DistanceMetric::Cosine,
            current_time_ms(),
        );

        let mut missing = Database::create(directory.path().join("missing.vlite"), 2).unwrap();
        missing.write_batch(&rows(20, 10)).unwrap();
        let strict = missing
            .search_filtered_with_metric_at(
                &query,
                20,
                &filter,
                DistanceMetric::SquaredL2,
                current_time_ms(),
            )
            .unwrap();
        let fallback = missing
            .search_approximate_ready_filtered_with_metric(
                &query,
                20,
                20,
                config,
                &filter,
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        assert_eq!(fallback, strict);
        assert_eq!(
            hnsw::take_p5_approximation_report().unwrap().status,
            hnsw::P5ApproxStatus::ExactFallback
        );
        assert_matches_oracle(
            &missing,
            &strict,
            &query,
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
            20,
        );
        missing
            .build_hnsw_with_metric(config, DistanceMetric::SquaredL2)
            .unwrap();
        let stale_config = HnswConfig {
            seed: config.seed + 1,
            ..config
        };
        let stale_fallback = missing
            .search_approximate_ready_filtered_with_metric(
                &query,
                20,
                20,
                stale_config,
                &filter,
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        assert_eq!(stale_fallback, strict);
        assert_eq!(
            hnsw::take_p5_approximation_report().unwrap().status,
            hnsw::P5ApproxStatus::ExactFallback
        );
    }

    #[test]
    fn ef_cap_budget_exhaustion_and_disconnected_graph_are_reported() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = Database::create(directory.path().join("bounded.vlite"), 2).unwrap();
        db.set_collection_settings("default", settings(MetadataIndexKind::Eq))
            .unwrap();
        db.write_batch(&rows(256, 0)).unwrap();
        let config = HnswConfig::default();
        db.build_hnsw_with_metric(config, DistanceMetric::SquaredL2)
            .unwrap();
        let filter = eq_tag("rare");
        let _gate = hnsw::activate_p5_approximation_with_limits(4, 1);
        let hits = db
            .search_approximate_ready_filtered_with_metric(
                &[1.0, 2.0],
                10,
                32,
                config,
                &filter,
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        let report = hnsw::take_p5_approximation_report().unwrap();
        assert!(report.ef <= 4);
        assert!(report.graph_nodes_visited <= 1);
        assert_eq!(report.status, hnsw::P5ApproxStatus::BudgetExhausted);
        assert!(report.exact_completion_available);
        let strict = db
            .search_filtered_with_metric_at(
                &[1.0, 2.0],
                10,
                &filter,
                DistanceMetric::SquaredL2,
                current_time_ms(),
            )
            .unwrap();
        assert_eq!(strict.len(), 10);
        assert_matches_oracle(
            &db,
            &strict,
            &[1.0, 2.0],
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
            10,
        );
        assert_exact_subset(
            &db,
            &hits,
            &[1.0, 2.0],
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
        );
    }

    #[test]
    fn descent_exhaustion_never_returns_ineligible_or_unscored_rows() {
        let records: records::RecordMap = (0..2000u64)
            .map(|id| {
                (
                    id,
                    Record {
                        vector: vec![id as f32 + 1.0, (id % 17) as f32 + 1.0],
                        payload: Vec::new(),
                        metadata: tag(if id % 5 == 0 { "rare" } else { "common" }),
                    },
                )
            })
            .collect();
        let index = hnsw::Index::build(
            &records,
            HnswConfig::default(),
            DistanceMetric::SquaredL2,
            AnnOptions::default(),
        );
        let expiries = BTreeMap::new();
        let mut violations = Vec::new();
        let mut unscored_hits = 0;
        for value in ["rare", "common"] {
            let filter = eq_tag(value);
            let candidate_ids: BTreeSet<u64> = records
                .iter()
                .filter(|(_, record)| metadata::matches(&record.metadata, &filter))
                .map(|(&id, _)| id)
                .collect();
            for budget in 0..=96usize {
                for q in 0..16u32 {
                    let query = [q as f32 * 125.0 + 3.0, (q % 17) as f32 + 1.0];
                    let mut stats = SearchStats::default();
                    let (hits, report) = index
                        .search_filtered_p5_with_expiry(
                            &query,
                            10,
                            32,
                            (4096, budget),
                            AnnOptions::default(),
                            &records,
                            &expiries,
                            0,
                            &filter,
                            &candidate_ids,
                            &mut stats,
                        )
                        .unwrap();
                    assert!(report.graph_nodes_visited <= budget as u64);
                    if budget == 0 {
                        unscored_hits += hits.len();
                        assert_eq!(report.status, hnsw::P5ApproxStatus::BudgetExhausted);
                        assert!(report.exact_completion_available);
                    }
                    for hit in hits {
                        assert!(hit.distance.is_finite());
                        if !metadata::matches(&records[&hit.id].metadata, &filter) {
                            violations.push((value, budget, q, hit.id));
                        }
                    }
                }
            }
        }
        assert!(
            violations.is_empty(),
            "ineligible rows returned: {} e.g. {:?}",
            violations.len(),
            &violations[..violations.len().min(5)]
        );
        assert_eq!(
            unscored_hits, 0,
            "zero-budget traversal returned graph hits"
        );
    }

    #[test]
    fn encrypted_reopen_replays_visibility_and_rebuilds_derived_candidates() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sealed.vlite");
        let key = EncryptionKey::from_bytes([0x61; 32]);
        let mut db = Database::create_with_options(
            &path,
            2,
            CreateOptions {
                encryption: Some(key.clone()),
                ..CreateOptions::default()
            },
        )
        .unwrap();
        db.set_collection_settings("default", settings(MetadataIndexKind::Eq))
            .unwrap();
        db.write_batch(&rows(128, 120)).unwrap();
        db.update_metadata(0, &tag("rare")).unwrap();
        db.delete(1).unwrap();
        db.put_with_expiry(2, &[3.0, 4.0], b"", &tag("rare"), Some(u64::MAX))
            .unwrap();
        db.close().unwrap();
        let before = std::fs::read(&path).unwrap();

        let mut db = Database::open_encrypted(&path, &key).unwrap();
        let config = HnswConfig::default();
        db.build_hnsw_with_metric(config, DistanceMetric::SquaredL2)
            .unwrap();
        let filter = eq_tag("rare");
        let query = [2.0, 3.0];
        let _gate = hnsw::activate_p5_approximation();
        let hits = db
            .search_approximate_ready_filtered_with_metric(
                &query,
                20,
                20,
                config,
                &filter,
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        assert!(hnsw::take_p5_approximation_report().unwrap().used_postings);
        assert_matches_oracle(
            &db,
            &db.search_filtered_with_metric_at(
                &query,
                20,
                &filter,
                DistanceMetric::SquaredL2,
                current_time_ms(),
            )
            .unwrap(),
            &query,
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
            20,
        );
        assert_exact_subset(
            &db,
            &hits,
            &query,
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
        );
        db.close().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn disconnected_graph_reports_shortfall_without_claiming_completion() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = Database::create(directory.path().join("disconnected.vlite"), 2).unwrap();
        db.set_collection_settings("default", settings(MetadataIndexKind::Eq))
            .unwrap();
        db.write_batch(&rows(64, 0)).unwrap();
        let config = HnswConfig::default();
        db.build_hnsw_with_metric(config, DistanceMetric::SquaredL2)
            .unwrap();
        db.state_mut(0)
            .index
            .as_mut()
            .unwrap()
            .disconnect_base_for_test();
        let filter = eq_tag("rare");
        let _gate = hnsw::activate_p5_approximation();
        let hits = db
            .search_approximate_ready_filtered_with_metric(
                &[1.0, 2.0],
                10,
                10,
                config,
                &filter,
                DistanceMetric::SquaredL2,
            )
            .unwrap();
        let report = hnsw::take_p5_approximation_report().unwrap();
        assert!(hits.len() < 10);
        assert_eq!(report.status, hnsw::P5ApproxStatus::Shortfall);
        assert!(report.exact_completion_available);
        let strict = db
            .search_filtered_with_metric_at(
                &[1.0, 2.0],
                10,
                &filter,
                DistanceMetric::SquaredL2,
                current_time_ms(),
            )
            .unwrap();
        assert_eq!(strict.len(), 10);
        assert_matches_oracle(
            &db,
            &strict,
            &[1.0, 2.0],
            &filter,
            DistanceMetric::SquaredL2,
            current_time_ms(),
            10,
        );
    }

    #[test]
    fn quantized_explicit_clock_and_ties_keep_the_strict_order() {
        let records: records::RecordMap = (0..32u64)
            .map(|id| {
                (
                    id,
                    Record {
                        vector: if id < 8 {
                            vec![1.0, 1.0]
                        } else {
                            vec![id as f32 + 1.0, 2.0]
                        },
                        payload: Vec::new(),
                        metadata: tag(if id < 16 { "rare" } else { "common" }),
                    },
                )
            })
            .collect();
        let index = hnsw::Index::build(
            &records,
            HnswConfig::default(),
            DistanceMetric::SquaredL2,
            AnnOptions {
                quantization: Quantization::ScalarU8,
                ..AnnOptions::default()
            },
        );
        let filter = eq_tag("rare");
        let candidate_ids: BTreeSet<u64> = (0..16).collect();
        let expiries = BTreeMap::from([(1, 100), (2, 101)]);
        let mut stats = SearchStats::default();
        let (hits, report) = index
            .search_filtered_p5_with_expiry(
                &[1.0, 1.0],
                16,
                16,
                (4096, 16_384),
                AnnOptions {
                    quantization: Quantization::ScalarU8,
                    ..AnnOptions::default()
                },
                &records,
                &expiries,
                100,
                &filter,
                &candidate_ids,
                &mut stats,
            )
            .unwrap();
        assert_eq!(report.eligible_count, 15);
        assert!(!hits.iter().any(|hit| hit.id == 1));
        assert_eq!(
            hits.iter()
                .map(|hit| (hit.distance.to_bits(), hit.id))
                .collect::<Vec<_>>(),
            {
                let mut expected = Vec::new();
                for (&id, record) in &records {
                    if id != 1 && metadata::matches(&record.metadata, &filter) {
                        expected.push((
                            metric_distance(
                                &record.vector,
                                &[1.0, 1.0],
                                DistanceMetric::SquaredL2,
                                0.0,
                                0.0,
                            )
                            .unwrap()
                            .to_bits(),
                            id,
                        ));
                    }
                }
                expected.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
                expected.truncate(16);
                expected
            }
        );
        assert_eq!(report.status, hnsw::P5ApproxStatus::Approximate);
    }
}
