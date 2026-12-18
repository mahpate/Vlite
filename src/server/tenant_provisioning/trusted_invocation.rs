//! DD-009 E7 item 0 amendment 3 (lane I): the trusted invocation inputs.
//!
//! One invocation of a D9 or transfer verb owns one [`TrustedInvocation`].
//! Only lane I's construction path makes one (item 8,
//! [`TrustedInvocation::connect`]), from the operator's target files
//! through amendment 2's resolvers. It is never deserialized and has no
//! `Clone` or `Default`, and no packet or request field selects any part
//! of it. It holds:
//! - the trusted clock;
//! - the campaign binding;
//! - the archive target file's exact bytes;
//! - the connected archive `Sets`;
//! - the connected store pairs ([`StorePair`]) for the authority, the
//!   operation records, the archive and the C4 evidence;
//! - the C4 packets the operator named, which select a packet, never a
//!   store.
//!
//! Once the transfer's suffix is claimed, [`TrustedInvocation::claimed`]
//! binds it to the held Transfer and its grant ([`ClaimedInvocation`]).
//! The lanes read views of that one context:
//! - G's `LiveBindings`: the clock, the binding, the operations pair and
//!   the evidence pair (item 8 implements the trait over them);
//! - B's [`NoReadersCampaign`], the owned view B's authorizer keeps;
//! - K's [`AbsentPlanInputs`] (S5 review AB1), which I composes from R
//!   and B;
//! - V's [`SuffixCustody`] (lane V request 2): each classification
//!   round's expected lifecycle, the live ownership check S6's ledger
//!   runs around every effect, and the ownership of epoch E's membership
//!   seal (decision 39).
//!
//! Item 8 implements `connect` (section 10 of `dd009-e7-scope.md`), and
//! K's and V's views are PB's `absent_inputs` and PC's `held_custody`
//! (section 15), which `production::run` builds its ports over (section
//! 16). See `dd009-e7-scope.md`, section 4, "Item 0 amendment 3".

use std::{path::Path, sync::Arc};

use axum::http::StatusCode;

use super::{
    ApiError, Intent, Operations, Payload, SuffixOwned, TransferLanded,
    d9_accept::{D9Connection, D9Invocation},
    d9_readers::{
        authorize,
        capacity::CallPoint,
        controls,
        policy::{AcceptorPolicy, parse_acceptor_policy},
    },
    no_reader_sources::{C4Expected, VerifiedCampaignC4},
    seed::no_readers_authorization as b1,
};
use crate::server::{
    authority::{AuthorityStore, WriterProfile},
    cloud_backup::{
        ObjectStore, Sets, Target,
        azure::{self, ManagedIdentityClaims},
        is_sha256, sha_hex,
    },
    control_state::{self, Objects},
    failover::operations::phase_two::lifecycle::suffix::{
        contract,
        driver::PortError,
        qualification::{
            ArtifactRef, AuthenticatedAcceptor, CampaignBinding, D9Candidate, LiveBindings,
            Prerequisite, PrerequisiteKind, Runtime, S7Evidence, TrustedStoreScope,
        },
    },
    image_quarantine::{self, Evidence, records::RecordOwnership},
    reader_apply::closure::{self, ClosureError},
    writer_authority::image::{capacity::CapacityFile, membership::MembershipOwnership},
};

/// The trusted clock: the server's own, never a request's.
type Clock = Arc<dyn Fn() -> Result<u64, ApiError> + Send + Sync>;

fn invalid(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "invocation_binding_mismatch",
        format!("DD-009 E7 amendment 3: {what}"),
    )
}

/// A target file that cannot be read, or is not a target: 400, as the
/// campaign-binding verb refuses it.
fn invalid_target(message: String) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_target", message)
}

/// The campaign binding file or a C4 reference file cannot be read, or is
/// not what it names: 400.
fn invalid_file(message: String) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invocation_file_invalid", message)
}

/// A refusal to connect keeps its code, as 502 (the campaign-binding
/// verb's mapping of `cloud_recovery::connect_explicit`'s refusals).
fn unconnected(error: ApiError) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, error.code, error.message)
}

/// `path`'s exact bytes, bounded as every admin file is
/// (`backup_policy::read_limited`).
fn read_file(path: &Path) -> Option<Vec<u8>> {
    crate::server::backup_policy::read_limited(path)
        .ok()
        .flatten()
}

fn parse_target(bytes: &[u8], which: &str) -> Result<Target, ApiError> {
    let target: Target = serde_json::from_slice(bytes)
        .map_err(|_| invalid_target(format!("the {which} target file is not a target")))?;
    target
        .validate()
        .map_err(|message| invalid_target(format!("the {which} target file: {message}")))?;
    Ok(target)
}

/// DD-009 decision 41 W6: the evidence pair a drv step reads its request
/// through, from one read of `--evidence-target-file` and only
/// `--evidence-shared-key-file`: the target's store, connected as
/// [`TrustedInvocation::connect`] connects it, and its scope prefix. The
/// target must resolve to one container (P4). No object is read.
pub(in crate::server) fn evidence_pair(
    target_file: &Path,
    key_file: Option<&Path>,
) -> Result<(Arc<dyn ObjectStore>, String), ApiError> {
    evidence_pair_with(target_file, key_file, &|target, key| {
        Ok(azure::connect(target, key)
            .map_err(unconnected)?
            .coordination()
            .0)
    })
}

/// [`evidence_pair`], where `connector` connects the target's store.
fn evidence_pair_with(
    target_file: &Path,
    key_file: Option<&Path>,
    connector: Connector<'_>,
) -> Result<(Arc<dyn ObjectStore>, String), ApiError> {
    let bytes = read_file(target_file)
        .ok_or_else(|| invalid_target("the evidence target file could not be read".into()))?;
    let target = parse_target(&bytes, "evidence")?;
    let scope = super::campaign_binding::evidence_scope(&target)?;
    let key = key_file
        .map(azure::read_shared_key)
        .transpose()
        .map_err(|message| ApiError::new(StatusCode::BAD_GATEWAY, "invalid_shared_key", message))?;
    Ok((connector(&target, key)?, scope.prefix))
}

/// The authority target's data container as a target of its own: its one
/// container is both its data and its coordination store, so the sets it
/// connects expose the archive store (`Sets` does not expose its data
/// store).
fn archive_target(authority: &Target) -> Target {
    Target {
        coordination_container: None,
        ..authority.clone()
    }
}

/// The exact bytes `connect` read from each file the verb was given, once,
/// before connecting. Everything the invocation holds derives from them.
struct InvocationBytes {
    control_target: Vec<u8>,
    authority_target: Vec<u8>,
    evidence_target: Vec<u8>,
    campaign_binding: Vec<u8>,
    c4_foundation: Vec<u8>,
    c4_live: Vec<u8>,
}

/// The stores `connect` connected: the authority target's coordination
/// store, its data container alone, and the evidence target's one
/// container.
#[derive(Clone)]
struct ConnectedStores {
    authority: Arc<dyn ObjectStore>,
    archive: Arc<dyn ObjectStore>,
    evidence: Arc<dyn ObjectStore>,
}

/// What connects one target's store with its explicit key.
type Connector<'a> = &'a dyn Fn(&Target, Option<Vec<u8>>) -> Result<Arc<dyn ObjectStore>, ApiError>;

/// `connect`'s steps 2 and 3, over the exact bytes of the control,
/// authority and evidence target files, each read once: each parses to a
/// target, and the evidence target resolves to one container (P4). Then,
/// from those bytes and only the explicit `keys`, in this order, it
/// connects the control target's coordination store ([`Control`], holding
/// `object` and the operation records), the authority target, its data
/// container alone (the archive), and the evidence target. A refusal to
/// connect keeps its code, as 502. Nothing is read from a store.
fn connect_stores(
    [control, authority, evidence]: [&[u8]; 3],
    [control_key, authority_key, evidence_key]: [Option<&Path>; 3],
    object: &str,
    connector: Connector<'_>,
) -> Result<(Control, ConnectedStores), ApiError> {
    let control = parse_target(control, "control")?;
    let authority = parse_target(authority, "authority")?;
    let evidence = parse_target(evidence, "evidence")?;
    super::campaign_binding::evidence_scope(&evidence)?;
    let key = |path: Option<&Path>| {
        path.map(azure::read_shared_key)
            .transpose()
            .map_err(|message| {
                ApiError::new(StatusCode::BAD_GATEWAY, "invalid_shared_key", message)
            })
    };
    let (control_key, authority_key, evidence_key) =
        (key(control_key)?, key(authority_key)?, key(evidence_key)?);
    let control = Control::new(connector(&control, control_key)?, &control.prefix, object);
    let stores = ConnectedStores {
        authority: connector(&authority, authority_key.clone())?,
        archive: connector(&archive_target(&authority), authority_key)?,
        evidence: connector(&evidence, evidence_key)?,
    };
    Ok((control, stores))
}

/// What [`TrustedInvocation::assemble_parsed`] checks the binding against:
/// the three targets `connect` read, parsed, and the authority target
/// file's exact bytes.
struct Targets<'a> {
    control: Target,
    authority: Target,
    authority_bytes: &'a [u8],
    evidence: Target,
}

/// The control target a staged run read once (the slices 3-4 review's
/// finding 4, G's root of trust): its coordination store, connected from
/// that read, and in it the control-state object and the operation
/// records, named as `Deployments::connect` names them. `work`'s control
/// state and operation records, the invocation's operations pair and the
/// held control state all come from it, so no other read of the control
/// target file is ever paired with the invocation.
#[derive(Clone)]
pub(in crate::server) struct Control {
    store: Arc<dyn ObjectStore>,
    object: String,
    operations: String,
}

impl Control {
    /// The control-state object `object` and the operation records under
    /// the control target's `prefix`, in its coordination store `store`.
    pub(in crate::server) fn new(store: Arc<dyn ObjectStore>, prefix: &str, object: &str) -> Self {
        let (object, operations) = super::admin::Deployments::names(prefix, object);
        Self {
            store,
            object,
            operations,
        }
    }

    pub(in crate::server) fn objects(&self) -> Objects {
        Objects::new(self.store.clone(), self.object.clone())
    }

    /// The control-state object `object` and the operation records under
    /// `operations`, named directly, in `store` (a fixture's names).
    #[cfg(test)]
    pub(in crate::server) fn for_test(
        store: Arc<dyn ObjectStore>,
        object: &str,
        operations: &str,
    ) -> Self {
        Self {
            store,
            object: object.into(),
            operations: operations.into(),
        }
    }

    pub(in crate::server) fn ops(&self) -> Operations {
        Operations::new(self.store.clone(), &self.operations)
    }

    /// The control state and the operation records `work` runs over.
    pub(in crate::server) fn deployments(&self) -> super::admin::Deployments {
        super::admin::Deployments::new(self.store.clone(), &self.object, &self.operations)
    }
}

/// One connected store and the scope the product resolved it to, through
/// amendment 2's resolvers. Only [`TrustedInvocation::connect`] pairs a
/// store with a scope. A clone shares the same connected store.
#[derive(Clone)]
pub(in crate::server) struct StorePair {
    store: Arc<dyn ObjectStore>,
    scope: TrustedStoreScope,
}

impl StorePair {
    pub(in crate::server) fn store(&self) -> &Arc<dyn ObjectStore> {
        &self.store
    }

    pub(in crate::server) fn scope(&self) -> &TrustedStoreScope {
        &self.scope
    }

    #[cfg(test)]
    pub(in crate::server) fn for_test(
        store: Arc<dyn ObjectStore>,
        scope: TrustedStoreScope,
    ) -> Self {
        Self { store, scope }
    }
}

/// The C4 packets the operator named for this invocation
/// (`--c4-foundation-file`, `--c4-live-file`): which packets, never which
/// store. B reads them only through the evidence pair, with `If-Match:
/// retention_revision`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct C4Refs {
    foundation: ArtifactRef,
    live: ArtifactRef,
}

impl C4Refs {
    pub(in crate::server) fn foundation(&self) -> &ArtifactRef {
        &self.foundation
    }

    pub(in crate::server) fn live(&self) -> &ArtifactRef {
        &self.live
    }

    #[cfg(test)]
    pub(in crate::server) fn for_test(foundation: ArtifactRef, live: ArtifactRef) -> Self {
        Self { foundation, live }
    }
}

/// The files one verb invocation was given (frozen CLI, amendment 3 P0,
/// P3 and P4). Item 8 reads them.
pub(in crate::server) struct InvocationFiles<'a> {
    /// `--target-file`: the control target, whose coordination store holds
    /// the control state and the operation records.
    pub control_target: &'a std::path::Path,
    /// `--shared-key-file`: the control target's key. Only an explicit key
    /// file connects it, never an ambient one.
    pub control_key: Option<&'a std::path::Path>,
    /// `--object`: the control-state object under the control target's
    /// prefix.
    pub object: &'a str,
    /// `--authority-target-file`: drv's one byte-exact archive target file.
    pub authority_target: &'a std::path::Path,
    /// `--authority-shared-key-file`.
    pub authority_key: Option<&'a std::path::Path>,
    /// `--evidence-target-file`: the protected C4 evidence store (P4).
    pub evidence_target: &'a std::path::Path,
    /// `--evidence-shared-key-file` (amendment 3, note 3).
    pub evidence_key: Option<&'a std::path::Path>,
    /// `--campaign-binding-file`: the campaign binding the harness
    /// assembled. Its product half must equal the live product half.
    pub campaign_binding: &'a std::path::Path,
    /// `--c4-foundation-file`: the foundation packet's `ArtifactRef`.
    pub c4_foundation: &'a std::path::Path,
    /// `--c4-live-file`: the live packet's `ArtifactRef`.
    pub c4_live: &'a std::path::Path,
}

/// One verb invocation's trusted inputs (P0). No serde, `Clone` or
/// `Default`.
pub(in crate::server) struct TrustedInvocation {
    clock: Clock,
    binding: CampaignBinding,
    archive_target_bytes: Vec<u8>,
    sets: Sets,
    authority: StorePair,
    operations: StorePair,
    archive: StorePair,
    evidence: StorePair,
    c4: C4Refs,
    mode: LiveMode,
}

/// G's call point for one invocation (decision 41 section 1; P5's mode
/// plumbing), with what mode (a) reads there.
#[derive(Clone, Debug, PartialEq, Eq)]
enum LiveMode {
    /// d9-accept's publication: mode (a) while S2's guard holds, over the
    /// candidate's retained capacity file, and mode (b) otherwise.
    Publication { retained_capacity: ArtifactRef },
    /// Every `work`, staged or later: mode (b) only.
    Work {
        /// R-AUDIT-F5 (decision 23(d)): a staged run's transfer
        /// `route_receipt_digest` when its slot was reserved with no
        /// predecessor ([`TrustedInvocation::staged_transfer`]), else None.
        not_activated_route_receipt: Option<String>,
    },
}

impl TrustedInvocation {
    /// Item 8 (P0): the invocation of the verb given `files`, in this order:
    /// 1. read every file once, exactly, before anything is connected: a
    ///    target file that cannot be read or is not a target is 400
    ///    `invalid_target`, and the binding or a C4 reference file 400
    ///    `invocation_file_invalid`;
    /// 2. resolve the evidence store's scope, which must be one container
    ///    (P4);
    /// 3. connect, from those bytes and only the explicit key files: the
    ///    control target's coordination store ([`Control`]), the authority
    ///    target, its data container alone (the archive), and the evidence
    ///    target. A refusal keeps its code, as 502;
    /// 4. [`Self::assemble`] the invocation from what was read and
    ///    connected, over the operation records in that control store.
    ///
    /// The control state and the operation records the run works on come
    /// from the same read as the invocation's operations pair (the slices
    /// 3-4 review's finding 4). Nothing is written.
    pub(in crate::server) fn connect(
        files: &InvocationFiles<'_>,
    ) -> Result<(Control, Self), ApiError> {
        Self::connect_with(files, &|target, key| {
            Ok(azure::connect(target, key)
                .map_err(unconnected)?
                .coordination()
                .0)
        })
    }

    /// [`Self::connect`], where `connector` connects one target's store
    /// with its explicit key: production's is `azure::connect`'s
    /// coordination store.
    fn connect_with(
        files: &InvocationFiles<'_>,
        connector: Connector<'_>,
    ) -> Result<(Control, Self), ApiError> {
        let target = |path: &Path, which: &str| {
            read_file(path)
                .ok_or_else(|| invalid_target(format!("the {which} target file could not be read")))
        };
        let file = |path: &Path, which: &str| {
            read_file(path)
                .ok_or_else(|| invalid_file(format!("the {which} file could not be read")))
        };
        let bytes = InvocationBytes {
            control_target: target(files.control_target, "control")?,
            authority_target: target(files.authority_target, "authority")?,
            evidence_target: target(files.evidence_target, "evidence")?,
            campaign_binding: file(files.campaign_binding, "campaign binding")?,
            c4_foundation: file(files.c4_foundation, "C4 foundation reference")?,
            c4_live: file(files.c4_live, "C4 live reference")?,
        };
        let (control, stores) = connect_stores(
            [
                bytes.control_target.as_slice(),
                bytes.authority_target.as_slice(),
                bytes.evidence_target.as_slice(),
            ],
            [files.control_key, files.authority_key, files.evidence_key],
            files.object,
            connector,
        )?;
        let clock: Clock = Arc::new(|| Ok(crate::server::admin::now_ms() as u64));
        let invocation = Self::assemble(&control.ops(), clock, &bytes, stores)?;
        Ok((control, invocation))
    }

    /// `connect`'s core, over what it read and connected (P0, P1):
    /// - each target file parses to a target, the binding file to a
    ///   campaign binding, and each C4 reference file to an `ArtifactRef`;
    /// - the authority record, read through the authority store, has the
    ///   disposable-v1 profile (409 `profile_unsupported`);
    /// - the live product half (amendment 2's, for the record's
    ///   installation, scope and lineage, the binding's tenant, both
    ///   targets, the authority target file's exact bytes and the
    ///   operation records' root) equals the binding file's `scope`,
    ///   `archive` and `archive_target_digest`. Otherwise
    ///   `invocation_binding_mismatch`;
    /// - the sets read the authority store and the archive store under the
    ///   authority target's prefix;
    /// - each pair is the store `connect` connected, at its live scope, and
    ///   the operations pair is `ops`'s own store under its root.
    ///
    /// [`Self::new`] then checks P1. The binding's harness half is
    /// authenticated only by G's `verify`.
    fn assemble(
        ops: &Operations,
        clock: Clock,
        bytes: &InvocationBytes,
        stores: ConnectedStores,
    ) -> Result<Self, ApiError> {
        let targets = Targets {
            control: parse_target(&bytes.control_target, "control")?,
            authority: parse_target(&bytes.authority_target, "authority")?,
            authority_bytes: &bytes.authority_target,
            evidence: parse_target(&bytes.evidence_target, "evidence")?,
        };
        let binding: CampaignBinding =
            serde_json::from_slice(&bytes.campaign_binding).map_err(|_| {
                invalid_file("the campaign binding file is not a campaign binding".into())
            })?;
        let reference = |bytes: &[u8], which: &str| {
            serde_json::from_slice::<ArtifactRef>(bytes)
                .map_err(|_| invalid_file(format!("the {which} file is not an artifact reference")))
        };
        let c4 = C4Refs {
            foundation: reference(&bytes.c4_foundation, "C4 foundation reference")?,
            live: reference(&bytes.c4_live, "C4 live reference")?,
        };
        Self::assemble_parsed(
            ops,
            clock,
            &targets,
            (binding, "campaign binding file"),
            c4,
            stores,
        )
    }

    /// [`Self::assemble`] after its parsing, over `targets`, the binding
    /// (named in a refusal as `source`) and the C4 pair: d9-accept's
    /// production connection assembles here, with the candidate's binding
    /// and the request's C4 pair (decision 41 P5).
    fn assemble_parsed(
        ops: &Operations,
        clock: Clock,
        targets: &Targets<'_>,
        (binding, source): (CampaignBinding, &str),
        c4: C4Refs,
        stores: ConnectedStores,
    ) -> Result<Self, ApiError> {
        let Targets {
            control,
            authority,
            authority_bytes,
            evidence,
        } = targets;
        let record = AuthorityStore::new(stores.authority.clone(), authority.prefix.clone())
            .read()?
            .record;
        if record.writer_profile != Some(WriterProfile::DisposableV1) {
            return Err(super::conflict(
                "profile_unsupported",
                "only a disposable-v1 authority has a DD-009 campaign binding",
            ));
        }
        let live =
            super::campaign_binding::product_binding(&super::campaign_binding::Authenticated {
                installation_id: &record.installation_id,
                scope_id: &record.scope_id,
                lineage: &record.lineage,
                // No live source names the tenant here. The held transfer
                // does: a staged run checks it before B's C4 for its stage
                // (`suffix_context::staged_transfer`), and `claimed` again.
                // d9-accept's request anchors it to the job's `--tenant`.
                tenant_id: &binding.scope.tenant_id,
                authority,
                authority_bytes,
                control,
                operations_prefix: &ops.prefix,
            })?;
        if live.scope != binding.scope
            || live.archive != binding.archive
            || live.archive_target_digest != binding.archive_target_digest
        {
            return Err(invalid(&format!(
                "the {source}'s product half is not the live one"
            )));
        }
        let sets = Sets::new(
            stores.authority.clone(),
            stores.archive.clone(),
            authority.coordination_container.is_none(),
            authority.prefix.clone(),
        );
        let evidence = super::campaign_binding::evidence_scope(evidence)?;
        Self::new(
            ops,
            clock,
            binding,
            authority_bytes.to_vec(),
            sets,
            StorePair {
                store: stores.authority,
                scope: live.scope.authority,
            },
            StorePair {
                store: ops.store.clone(),
                scope: live.scope.operations,
            },
            StorePair {
                store: stores.archive,
                scope: live.archive,
            },
            StorePair {
                store: stores.evidence,
                scope: evidence,
            },
            c4,
        )
    }

    /// The invariants every invocation holds (P1):
    /// - each pair's scope is the binding's;
    /// - the archive sets read the authority pair's store and prefix;
    /// - the operations pair is `ops`'s own store under its exact root
    ///   `{prefix}/`;
    /// - the archive and the authority are one archive target's: one
    ///   endpoint, account and prefix (amendment 2's resolvers);
    /// - the evidence store is a container of its own in the archive's
    ///   account: not the archive's, the authority's or the operation
    ///   records' container (P4, and the C4 v1 collector contract).
    ///
    /// `Sets` does not expose its data store, so `connect` must build the
    /// sets from the authority and archive pairs it connected.
    #[allow(clippy::too_many_arguments)]
    fn new(
        ops: &Operations,
        clock: Clock,
        binding: CampaignBinding,
        archive_target_bytes: Vec<u8>,
        sets: Sets,
        authority: StorePair,
        operations: StorePair,
        archive: StorePair,
        evidence: StorePair,
        c4: C4Refs,
    ) -> Result<Self, ApiError> {
        if authority.scope != binding.scope.authority {
            return Err(invalid(
                "the authority store is not the binding's authority scope",
            ));
        }
        let (coordination, prefix) = sets.coordination();
        if !Arc::ptr_eq(&coordination, &authority.store) || prefix != authority.scope.prefix {
            return Err(invalid(
                "the archive sets do not read the authority pair's store and prefix",
            ));
        }
        if operations.scope != binding.scope.operations {
            return Err(invalid(
                "the operations store is not the binding's operations scope",
            ));
        }
        if !Arc::ptr_eq(&operations.store, &ops.store)
            || operations.scope.prefix != format!("{}/", ops.prefix)
        {
            return Err(invalid(
                "the operations pair is not the operation records' own store and root",
            ));
        }
        if archive.scope != binding.archive {
            return Err(invalid(
                "the archive store is not the binding's archive scope",
            ));
        }
        if archive.scope.endpoint != authority.scope.endpoint
            || archive.scope.account != authority.scope.account
            || archive.scope.prefix != authority.scope.prefix
        {
            return Err(invalid(
                "the archive and the authority are not one archive target's",
            ));
        }
        let shared = [&archive.scope, &authority.scope, &operations.scope]
            .into_iter()
            .any(|scope| {
                scope.endpoint == evidence.scope.endpoint
                    && scope.container == evidence.scope.container
            });
        if evidence.scope.endpoint != archive.scope.endpoint
            || evidence.scope.account != archive.scope.account
            || shared
        {
            return Err(invalid(
                "the evidence store is not a container of its own in the archive's account",
            ));
        }
        Ok(Self {
            clock,
            binding,
            archive_target_bytes,
            sets,
            authority,
            operations,
            archive,
            evidence,
            c4,
            mode: LiveMode::Work {
                not_activated_route_receipt: None,
            },
        })
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::server) fn for_test(
        ops: &Operations,
        now_unix_ms: u64,
        binding: CampaignBinding,
        archive_target_bytes: Vec<u8>,
        sets: Sets,
        authority: StorePair,
        operations: StorePair,
        archive: StorePair,
        evidence: StorePair,
        c4: C4Refs,
    ) -> Result<Self, ApiError> {
        Self::new(
            ops,
            Arc::new(move || Ok(now_unix_ms)),
            binding,
            archive_target_bytes,
            sets,
            authority,
            operations,
            archive,
            evidence,
            c4,
        )
    }

    /// The trusted clock, in Unix milliseconds, read on every call.
    pub(in crate::server) fn now_unix_ms(&self) -> Result<u64, ApiError> {
        (self.clock)()
    }

    /// This invocation at d9-accept's publication call point, with the
    /// candidate's retained capacity file that mode (a) reads. Until then
    /// every invocation is at `work`'s call point (mode (b) only), so one
    /// that skips this reads less, never more.
    pub(in crate::server) fn at_publication(mut self, retained_capacity: ArtifactRef) -> Self {
        self.mode = LiveMode::Publication { retained_capacity };
        self
    }

    /// R-AUDIT-F5 (decision 23(d)): this `work` invocation as a staged
    /// suffix run's, with its transfer's `route_receipt_digest` when the
    /// transfer's slot was reserved with no predecessor (the bootstrap of a
    /// tenant never activated), else None. Only the staged run's transfer
    /// checks set it, from the authenticated slot; G's WP-B1 reader then
    /// binds it to the seed receipt it verified. At d9-accept's publication
    /// there is no transfer, so it marks nothing.
    pub(in crate::server) fn staged_transfer(mut self, not_activated: Option<String>) -> Self {
        if let LiveMode::Work {
            not_activated_route_receipt,
        } = &mut self.mode
        {
            *not_activated_route_receipt = not_activated;
        }
        self
    }

    /// The staged bootstrap transfer's `route_receipt_digest`
    /// ([`Self::staged_transfer`]), if any.
    pub(in crate::server) fn not_activated_route_receipt(&self) -> Option<&str> {
        match &self.mode {
            LiveMode::Work {
                not_activated_route_receipt,
            } => not_activated_route_receipt.as_deref(),
            LiveMode::Publication { .. } => None,
        }
    }

    /// G's call point for this invocation (P2's `CallPoint`).
    pub(in crate::server) fn call_point(&self) -> CallPoint {
        match self.mode {
            LiveMode::Publication { .. } => CallPoint::Publication,
            LiveMode::Work { .. } => CallPoint::Work,
        }
    }

    /// The candidate's retained capacity file, which mode (a) reads: only
    /// at d9-accept's publication.
    pub(in crate::server) fn retained_capacity(&self) -> Option<&ArtifactRef> {
        match &self.mode {
            LiveMode::Publication { retained_capacity } => Some(retained_capacity),
            LiveMode::Work { .. } => None,
        }
    }

    /// G's evidence reader within `max` (decision 41 W2): `artifact()`'s
    /// checks at the caller's bound. It reads only a content-addressed name
    /// (`objects/<raw SHA-256>`) of 1 to `max` bytes through the evidence
    /// pair, under its prefix, and refuses unless the read's ETag is the
    /// reference's retention revision, and its length and raw SHA-256 are
    /// the reference's. The media type is the caller's to check: P3's S7
    /// reader and P4's prerequisite reader read a raw job log, `text/plain`,
    /// at 64 MiB, and every other object at 1 MiB. `artifact()` is this at
    /// G's 1 MiB, and no read is above the log's bound.
    fn read_evidence(&self, artifact: &ArtifactRef, max: u64) -> Result<Vec<u8>, ApiError> {
        if max > MAX_EVIDENCE {
            return Err(unretained("is read above the raw job log's bound"));
        }
        if !is_sha256(&artifact.raw_sha256)
            || artifact.name != format!("objects/{}", artifact.raw_sha256)
            || !(1..=max).contains(&artifact.byte_length)
        {
            return Err(unretained("reference is not a bounded content address"));
        }
        let evidence = &self.evidence;
        let blob = evidence
            .store
            .get(&format!("{}{}", evidence.scope.prefix, artifact.name), max)
            .map_err(|error| unretained(&format!("could not be read: {error:?}")))?;
        if blob.etag != artifact.retention_revision {
            return Err(unretained("is not at its retention revision"));
        }
        if blob.bytes.len() as u64 != artifact.byte_length
            || sha_hex(&blob.bytes) != artifact.raw_sha256
        {
            return Err(unretained("is not the bytes its reference names"));
        }
        Ok(blob.bytes)
    }

    /// G's `authorize` (decision 41 section 1.5) under the compiled policies
    /// `acceptor_policy` (W1b) and `producer_policy` (W1a). P1's `authorize`
    /// checks them against the candidate's retained copies, each read
    /// through `artifact()` from its own field (`acceptor_policy`, and C4's
    /// `producer_policy_approval`), and the acceptor against W1b. Then W5's
    /// controls: the campaign-ended and revocation markers in the evidence
    /// pair, read on every call, since G calls `authorize` before and after
    /// the qualification. A refused read names the candidate's field. Only
    /// `LiveBindings::authorize` names the compiled bytes; tests name
    /// approved ones.
    fn authorize_under(
        &self,
        acceptor_policy: &[u8],
        producer_policy: &[u8],
        candidate: &D9Candidate,
        acceptor: &AuthenticatedAcceptor,
    ) -> Result<(), ApiError> {
        let retained = |field: &str, artifact: &ArtifactRef| {
            self.artifact(artifact).map_err(|error| ApiError {
                message: format!("{} (the candidate's {field})", error.message),
                ..error
            })
        };
        let retained_acceptor = retained("acceptor_policy", &candidate.acceptor_policy)?;
        let retained_producer = retained(
            "c4.producer_policy_approval",
            &candidate.c4.producer_policy_approval,
        )?;
        authorize::authorize(
            acceptor_policy,
            producer_policy,
            &retained_acceptor,
            &retained_producer,
            candidate,
            acceptor,
        )?;
        controls::check_controls(
            self.evidence.store.as_ref(),
            &self.evidence.scope.prefix,
            &self.binding,
        )
    }

    pub(in crate::server) fn binding(&self) -> &CampaignBinding {
        &self.binding
    }

    /// The exact bytes of the archive target file the verb connected with:
    /// their SHA-256 is the binding's `archive_target_digest`.
    pub(in crate::server) fn archive_target_bytes(&self) -> &[u8] {
        &self.archive_target_bytes
    }

    pub(in crate::server) fn sets(&self) -> &Sets {
        &self.sets
    }

    pub(in crate::server) fn authority(&self) -> &StorePair {
        &self.authority
    }

    /// P1: its scope is `binding().scope.operations`, its store is the
    /// operation records' own, and its prefix their root.
    pub(in crate::server) fn operations(&self) -> &StorePair {
        &self.operations
    }

    pub(in crate::server) fn archive(&self) -> &StorePair {
        &self.archive
    }

    /// P4: the protected C4 evidence store, from `--evidence-target-file`.
    pub(in crate::server) fn evidence(&self) -> &StorePair {
        &self.evidence
    }

    pub(in crate::server) fn c4(&self) -> &C4Refs {
        &self.c4
    }

    /// Binds this invocation to the transfer `intent` whose T `landed` and
    /// whose suffix grant is `owned` (P0, P1): [`Self::claimed_shared`]
    /// over values the caller owns.
    pub(in crate::server) fn claimed(
        self,
        objects: Objects,
        intent: Intent,
        landed: TransferLanded,
        owned: SuffixOwned,
    ) -> Result<ClaimedInvocation, ApiError> {
        Self::claimed_shared(
            &Arc::new(self),
            objects,
            intent,
            Arc::new(landed),
            Arc::new(owned),
        )
    }

    /// Binds `invocation` to the transfer `intent` whose T `landed` and
    /// whose suffix grant is `owned` (P0, P1). They must name this
    /// binding's tenant. The Transfer's target must name the authority
    /// pair's store and prefix, and the binding's installation, scope and
    /// lineage. T and the grant are shared, never copied: a runner binds
    /// the ones `work` claimed for it (the slices 3-4 review's finding 1).
    pub(in crate::server) fn claimed_shared(
        invocation: &Arc<Self>,
        objects: Objects,
        intent: Intent,
        landed: Arc<TransferLanded>,
        owned: Arc<SuffixOwned>,
    ) -> Result<ClaimedInvocation, ApiError> {
        let Payload::Transfer {
            target, tenant_id, ..
        } = &intent.payload
        else {
            return Err(invalid("the held operation is not a transfer"));
        };
        if owned.operation_id() != intent.operation_id
            || landed.operation_id() != intent.operation_id
        {
            return Err(invalid("the grant or T is not the held transfer's"));
        }
        if *tenant_id != intent.tenant_id || intent.tenant_id != invocation.binding.scope.tenant_id
        {
            return Err(invalid("the held transfer is not the binding's tenant"));
        }
        let authority = &invocation.authority.scope;
        if target.authority_store_id != format!("{}/{}", authority.endpoint, authority.container)
            || target.authority_prefix != authority.prefix
        {
            return Err(invalid(
                "the held transfer's target is not the authority pair's store and prefix",
            ));
        }
        let scope = &invocation.binding.scope;
        if target.installation_id != scope.installation_id
            || target.scope_id != scope.scope_id
            || target.lineage != scope.lineage
        {
            return Err(invalid(
                "the held transfer's target is not the binding's installation, scope and lineage",
            ));
        }
        Ok(ClaimedInvocation {
            invocation: invocation.clone(),
            held: Arc::new(Held {
                objects: Arc::new(objects),
                intent,
                landed,
                owned,
            }),
        })
    }
}

/// A retained artifact that is not what its reference names.
fn unretained(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 E7 lane I: the retained artifact {what}"),
    )
}

/// G's bound on one retained artifact.
const MAX_ARTIFACT: u64 = 1024 * 1024;

/// The raw job log's bound (decision 41 W2; P3's `MAX_LOG`): the most any
/// evidence read asks for.
const MAX_EVIDENCE: u64 = 64 * 1024 * 1024;

/// The acceptor policy (decision 41 W1b) this binary was built with. Its
/// `locators` name the evidence objects the live readers read, and G
/// authorizes only when it is approved and the candidate retained exactly
/// these bytes.
const ACCEPTOR_POLICY: &[u8] = include_bytes!("d9_readers/s8-acceptor-policy.json");

/// The producer policy (decision 41 W1a) this binary was built with. G
/// authorizes only when the candidate retained exactly these bytes, so D9
/// never approves its own producer (decision 35(g)).
const PRODUCER_POLICY: &[u8] = include_bytes!("d9_readers/s8-producer-policy.json");

/// The compiled acceptor policy, parsed (P1's `parse_acceptor_policy`).
fn acceptor_policy() -> Result<AcceptorPolicy, ApiError> {
    parse_acceptor_policy(ACCEPTOR_POLICY)
}

/// The files a drv step's fixed args name (the section 1.8 addendum,
/// section A): d9-accept's, and the requested staged run's (decision 41
/// W6, step `suffix`).
pub(in crate::server) struct DrvFiles {
    /// `--target-file`: the control target, whose coordination store holds
    /// the operation records.
    pub control_target: std::path::PathBuf,
    /// `--shared-key-file`: its explicit key (an emulator's only).
    pub control_key: Option<std::path::PathBuf>,
    /// `--object`: the run's control-state object, beside the operation
    /// records.
    pub object: String,
    /// `--authority-target-file`: drv's archive target file.
    pub authority_target: std::path::PathBuf,
    /// `--authority-shared-key-file`.
    pub authority_key: Option<std::path::PathBuf>,
    /// `--evidence-target-file`: the run's evidence store, which holds the
    /// request.
    pub evidence_target: std::path::PathBuf,
    /// `--evidence-shared-key-file`.
    pub evidence_key: Option<std::path::PathBuf>,
}

/// A drv step's production connection (decision 41 P5 and W6; the section
/// 1.8 addendum, section A): d9-accept's, and the requested staged run's.
/// It reads the control, authority and evidence target files once each,
/// before anything is connected, and connects their stores from those
/// reads with only the explicit key files ([`connect_stores`], as
/// [`TrustedInvocation::connect`] does). It reads no campaign binding or C4
/// reference file: the step's request names them, and the invocation it
/// assembles checks the binding against the live product half.
/// - d9-accept takes its binding and C4 foundation from the request's
///   candidate and its live packet from the request (`assemble`, at G's
///   publication call point).
/// - The requested staged run takes its binding and C4 pair from its
///   request ([`Self::staged`], at `work`'s call point).
pub(in crate::server) struct DrvConnected {
    control: Control,
    control_target: Target,
    authority_target: Target,
    authority_bytes: Vec<u8>,
    evidence_target: Target,
    evidence: TrustedStoreScope,
    stores: ConnectedStores,
    clock: Clock,
    claims: Claims,
}

/// What reads the claims of the managed-identity token this process
/// acquires for the control target, whose store holds the operation
/// records (production: `azure::managed_identity_claims`).
type Claims = Box<dyn Fn(&Target) -> Result<ManagedIdentityClaims, ApiError>>;

impl DrvConnected {
    /// A drv step's connection for `files`, over Azure, with the server's
    /// clock.
    pub(in crate::server) fn connect(files: &DrvFiles) -> Result<Self, ApiError> {
        Self::connect_with(
            files,
            &|target, key| {
                Ok(azure::connect(target, key)
                    .map_err(unconnected)?
                    .coordination()
                    .0)
            },
            Box::new(|target| {
                azure::managed_identity_claims(target, azure::IdentitySource::from_env())
            }),
            Arc::new(|| Ok(crate::server::admin::now_ms() as u64)),
        )
    }

    /// [`Self::connect`], with `connector`, `claims` and `clock`.
    fn connect_with(
        files: &DrvFiles,
        connector: Connector<'_>,
        claims: Claims,
        clock: Clock,
    ) -> Result<Self, ApiError> {
        let target = |path: &Path, which: &str| {
            read_file(path)
                .ok_or_else(|| invalid_target(format!("the {which} target file could not be read")))
        };
        let control_bytes = target(&files.control_target, "control")?;
        let authority_bytes = target(&files.authority_target, "authority")?;
        let evidence_bytes = target(&files.evidence_target, "evidence")?;
        let (control, stores) = connect_stores(
            [
                control_bytes.as_slice(),
                authority_bytes.as_slice(),
                evidence_bytes.as_slice(),
            ],
            [
                files.control_key.as_deref(),
                files.authority_key.as_deref(),
                files.evidence_key.as_deref(),
            ],
            &files.object,
            connector,
        )?;
        let evidence_target = parse_target(&evidence_bytes, "evidence")?;
        Ok(Self {
            control,
            control_target: parse_target(&control_bytes, "control")?,
            authority_target: parse_target(&authority_bytes, "authority")?,
            authority_bytes,
            evidence: super::campaign_binding::evidence_scope(&evidence_target)?,
            evidence_target,
            stores,
            clock,
            claims,
        })
    }
}

impl D9Connection for DrvConnected {
    fn evidence(&self) -> (&dyn ObjectStore, &str) {
        (self.stores.evidence.as_ref(), &self.evidence.prefix)
    }

    fn claims(&self) -> Result<ManagedIdentityClaims, ApiError> {
        (self.claims)(&self.control_target)
    }

    /// [`TrustedInvocation::assemble_parsed`] over this connection's reads
    /// and stores, the candidate's `binding` and the C4 pair, at G's
    /// publication call point over the candidate's retained `capacity`
    /// file.
    fn assemble(
        &self,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
        capacity: &ArtifactRef,
    ) -> Result<Box<dyn D9Invocation + '_>, ApiError> {
        Ok(Box::new(
            self.invocation(binding, foundation, live, capacity)?,
        ))
    }
}

impl DrvConnected {
    /// [`D9Connection::assemble`]'s invocation.
    fn invocation(
        &self,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
        capacity: &ArtifactRef,
    ) -> Result<D9Assembled, ApiError> {
        let ops = self.control.ops();
        let invocation = self
            .assembled(
                &ops,
                (binding.clone(), "candidate binding"),
                C4Refs {
                    foundation: foundation.clone(),
                    live: live.clone(),
                },
            )?
            .at_publication(capacity.clone());
        Ok(D9Assembled { ops, invocation })
    }

    /// [`TrustedInvocation::assemble_parsed`] over this connection's reads
    /// and stores and the operation records `ops`, for the binding (named
    /// in a refusal as its source) and the C4 pair.
    fn assembled(
        &self,
        ops: &Operations,
        binding: (CampaignBinding, &str),
        c4: C4Refs,
    ) -> Result<TrustedInvocation, ApiError> {
        TrustedInvocation::assemble_parsed(
            ops,
            self.clock.clone(),
            &Targets {
                control: self.control_target.clone(),
                authority: self.authority_target.clone(),
                authority_bytes: &self.authority_bytes,
                evidence: self.evidence_target.clone(),
            },
            binding,
            c4,
            self.stores.clone(),
        )
    }
}

impl super::suffix_context::SuffixConnection for DrvConnected {
    fn evidence_pair(&self) -> (&dyn ObjectStore, &str) {
        (self.stores.evidence.as_ref(), &self.evidence.prefix)
    }

    /// The invocation of the request's `binding` and C4 pair, assembled as
    /// d9-accept's is but at `work`'s call point, and the control target
    /// this connection read.
    fn staged(
        &self,
        binding: CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
    ) -> Result<(Control, TrustedInvocation), ApiError> {
        let invocation = self.assembled(
            &self.control.ops(),
            (binding, "suffix request's campaign binding"),
            C4Refs {
                foundation: foundation.clone(),
                live: live.clone(),
            },
        )?;
        Ok((self.control.clone(), invocation))
    }
}

/// One d9-accept invocation over [`DrvConnected`]: the trusted invocation,
/// at G's publication call point, and the operation records it was
/// assembled over, whose B verifies its C4 pair.
struct D9Assembled {
    ops: Operations,
    invocation: TrustedInvocation,
}

impl D9Invocation for D9Assembled {
    fn live(&self) -> &dyn LiveBindings {
        &self.invocation
    }

    /// B's `C4Expected::SeedPreflight` over the invocation's own C4 pair,
    /// read through its evidence pair, refused as a staged run's C4 is
    /// (`suffix_context::c4_refused`).
    fn verify_seed_preflight(&self) -> Result<VerifiedCampaignC4, ApiError> {
        let invocation = &self.invocation;
        self.ops
            .verify_campaign_c4(
                invocation.evidence.store.as_ref(),
                &invocation.binding,
                &invocation.c4.foundation,
                &invocation.c4.live,
                C4Expected::SeedPreflight { invocation },
            )
            .map_err(super::suffix_context::c4_refused)
    }
}

// P5 (decision 41; `dd009-e7-scope.md`, section 17): G's live readers, one
// file per owner. Each file is its owner's, and so are its tests.
#[path = "trusted_invocation_live_s2.rs"]
mod live_s2;
#[path = "trusted_invocation_live_s3.rs"]
mod live_s3;
#[path = "trusted_invocation_live_s7.rs"]
mod live_s7;

/// G's `LiveBindings` over one invocation (amendment 3, the G view). It
/// reads only through the invocation:
/// - `now_unix_ms` is its trusted clock, and `trusted_binding` its
///   binding, whose product half `connect` resolved live;
/// - `operations_store` is the operations pair's store and scope prefix;
/// - `artifact` is `read_evidence` at G's 1 MiB: it reads only a
///   content-addressed name (`objects/<raw SHA-256>`) through the evidence
///   pair, under its prefix, and refuses unless the read's ETag is the
///   reference's retention revision, and its length and raw SHA-256 are the
///   reference's;
/// - `verify_target` requires the retained archive target to be the exact
///   bytes `connect` read, whose digest is the binding's.
///
/// P5 delegates every other reader to its owner's file: `runtime`,
/// `capacity_file` and `verify_capacity` to S2's (`live_s2`);
/// `acceptance_provenance`, `verify_prerequisite` and `verify_wp_b1` to
/// S3's (`live_s3`); `verify_s7` to S7's (`live_s7`). `authorize` stays
/// here. A reader whose authentic accepted input the product does not have
/// yet refuses `qualification_missing`, naming the input, and no invocation
/// qualifies a suffix until each reads it.
impl LiveBindings for TrustedInvocation {
    fn runtime(&self) -> Result<Runtime, ApiError> {
        live_s2::runtime(self)
    }

    fn capacity_file(&self) -> Result<Vec<u8>, ApiError> {
        live_s2::capacity_file(self)
    }

    fn artifact(&self, artifact: &ArtifactRef) -> Result<Vec<u8>, ApiError> {
        self.read_evidence(artifact, MAX_ARTIFACT)
    }

    fn now_unix_ms(&self) -> Result<u64, ApiError> {
        (self.clock)()
    }

    fn trusted_binding(&self) -> Result<CampaignBinding, ApiError> {
        Ok(self.binding.clone())
    }

    /// The operations pair: the operation records' store, which `connect`
    /// connected from the same read of the control target as the binding's
    /// operations scope (the slices 3-4 review's finding 4), and its root.
    fn operations_store(&self) -> Result<(&dyn ObjectStore, &str), ApiError> {
        Ok((
            self.operations.store.as_ref(),
            self.operations.scope.prefix.as_str(),
        ))
    }

    fn acceptance_provenance(
        &self,
        binding: &CampaignBinding,
        name: &str,
        bytes: &[u8],
        revision: &str,
    ) -> Result<(), ApiError> {
        live_s3::acceptance_provenance(self, binding, name, bytes, revision)
    }

    fn authorize(
        &self,
        candidate: &D9Candidate,
        acceptor: &AuthenticatedAcceptor,
    ) -> Result<(), ApiError> {
        self.authorize_under(ACCEPTOR_POLICY, PRODUCER_POLICY, candidate, acceptor)
    }

    fn verify_target(&self, candidate: &D9Candidate) -> Result<(), ApiError> {
        if self.artifact(&candidate.archive_target)? != self.archive_target_bytes
            || candidate.archive_target_digest != self.binding.archive_target_digest
        {
            return Err(unretained(
                "archive target is not the target this invocation connected with",
            ));
        }
        Ok(())
    }

    /// S3's P4 check of the prerequisite's retained evidence, after, for
    /// `s2-c`, S2's live member fact (decision 41 section 1.6): in mode (b)
    /// the claimed successor is a disposable-v1 writer of the admitted file
    /// running the binding's executable. Mode (a) has no live fact, and
    /// neither have the other two kinds.
    fn verify_prerequisite(
        &self,
        binding: &CampaignBinding,
        prerequisite: &Prerequisite,
    ) -> Result<(), ApiError> {
        match prerequisite.kind {
            PrerequisiteKind::S2C => live_s2::s2c_live_fact(self)?,
            PrerequisiteKind::S3B2 | PrerequisiteKind::CrS41 => {}
        }
        live_s3::verify_prerequisite(self, binding, prerequisite)
    }

    fn verify_capacity(
        &self,
        candidate: &D9Candidate,
        capacity: &CapacityFile,
    ) -> Result<(), ApiError> {
        live_s2::verify_capacity(self, candidate, capacity)
    }

    fn verify_s7(&self, binding: &CampaignBinding, s7: &S7Evidence) -> Result<(), ApiError> {
        live_s7::verify_s7(self, binding, s7)
    }

    fn verify_wp_b1(&self, candidate: &D9Candidate) -> Result<(), ApiError> {
        live_s3::verify_wp_b1(self, candidate)
    }
}

/// The held Transfer and its suffix grant. T and the grant are the ones
/// `work` read and claimed, shared, and so is the control state.
pub(in crate::server) struct Held {
    objects: Arc<Objects>,
    intent: Intent,
    landed: Arc<TransferLanded>,
    owned: Arc<SuffixOwned>,
}

impl Held {
    pub(in crate::server) fn objects(&self) -> &Objects {
        &self.objects
    }

    /// The held control state, shared: R's route adapter keeps it
    /// (section 16).
    pub(in crate::server) fn shared_objects(&self) -> Arc<Objects> {
        self.objects.clone()
    }

    pub(in crate::server) fn intent(&self) -> &Intent {
        &self.intent
    }

    pub(in crate::server) fn landed(&self) -> &TransferLanded {
        &self.landed
    }

    pub(in crate::server) fn owned(&self) -> &SuffixOwned {
        &self.owned
    }
}

/// A trusted invocation bound to its held Transfer and grant. The views
/// share it; it is not `Clone`.
pub(in crate::server) struct ClaimedInvocation {
    invocation: Arc<TrustedInvocation>,
    held: Arc<Held>,
}

impl ClaimedInvocation {
    pub(in crate::server) fn invocation(&self) -> &TrustedInvocation {
        &self.invocation
    }

    pub(in crate::server) fn held(&self) -> &Held {
        &self.held
    }

    /// B's view, which B's authorizer keeps (`Send + Sync + 'static`).
    pub(in crate::server) fn no_readers_campaign(&self) -> NoReadersCampaign {
        NoReadersCampaign {
            invocation: self.invocation.clone(),
            held: self.held.clone(),
        }
    }

    /// K's ABSENT plan inputs (AB1) over this claimed invocation, with the
    /// run's frozen successor `route` (CR-I8-2): PB's
    /// [`super::absent_inputs::absent_inputs`], composed from R and B.
    pub(in crate::server) fn absent_plan_inputs(
        &self,
        route: control_state::Route,
    ) -> Arc<dyn AbsentPlanInputs> {
        super::absent_inputs::absent_inputs(self, route)
    }

    /// V's custody view (lane V request 2) over this claimed invocation, for
    /// the successor startup `observed` in this run: PC's
    /// [`super::suffix_custody::held_custody`].
    pub(in crate::server) fn suffix_custody(
        &self,
        observed: contract::StartupBinding,
    ) -> Arc<dyn SuffixCustody> {
        super::suffix_custody::held_custody(self, observed)
    }
}

/// B's owned view of one claimed invocation (replaces B round 1's
/// `NoReadersCampaign` fields): only [`ClaimedInvocation::no_readers_campaign`]
/// makes one.
#[derive(Clone)]
pub(in crate::server) struct NoReadersCampaign {
    invocation: Arc<TrustedInvocation>,
    held: Arc<Held>,
}

impl NoReadersCampaign {
    pub(in crate::server) fn invocation(&self) -> &TrustedInvocation {
        &self.invocation
    }

    pub(in crate::server) fn held(&self) -> &Held {
        &self.held
    }

    /// The seed's ABSENT authorization the held transfer names (WP-B1's
    /// retained object), which K's plan binding carries (section 16): B's
    /// loader over the held transfer's target, with this invocation's sets
    /// and archive target, as B's own roster reads it. Its refusals are
    /// K's Pending (`authorization_pending`), so custody is kept.
    pub(in crate::server) fn no_readers_authorization(
        &self,
    ) -> Result<closure::ObjectRef, PortError> {
        let intent = self.held.intent();
        let Payload::Transfer { target, .. } = &intent.payload else {
            return Err(PortError::Pending(contract::PendingReason {
                category: "Invalid".into(),
                subject: "K: the held operation is not a transfer".into(),
            }));
        };
        let origin = b1::ResolvedSeedOrigin::from_transfer(
            self.invocation.sets(),
            &intent.tenant_id,
            &target.installation_id,
            &target.scope_id,
            &target.lineage,
            self.invocation.archive_target_bytes(),
        );
        b1::load_no_readers_authorization(&origin)
            .map(|seed| seed.reference().clone())
            .map_err(authorization_pending)
    }
}

/// B's refusal of the seed's ABSENT authorization, as K's Pending (S3's
/// review L5). Custody is kept in every case, and the category tells a
/// definitive refusal from a wait:
/// - refused or unsupported is definitive: `Invalid`, which E5 logs at
///   warn;
/// - a changed authorization is `Changed`;
/// - one that cannot be read now is `Unreadable`.
fn authorization_pending(error: b1::AuthorizationError) -> PortError {
    let (category, subject) = match error {
        b1::AuthorizationError::Refused(code) => (
            "Invalid",
            format!("K: the seed's ABSENT authorization is refused ({code:?})"),
        ),
        b1::AuthorizationError::Unsupported(support) => (
            "Invalid",
            format!("K: the seed's ABSENT authorization is unsupported ({support:?})"),
        ),
        b1::AuthorizationError::Pending(b1::Pending::Changed) => (
            "Changed",
            "K: the seed's ABSENT authorization changed".to_owned(),
        ),
        b1::AuthorizationError::Pending(_) => (
            "Unreadable",
            "K: the seed's ABSENT authorization is unreadable".to_owned(),
        ),
    };
    PortError::Pending(contract::PendingReason {
        category: category.into(),
        subject,
    })
}

/// The ABSENT roster K's plan names (AB1): WP-B1's approval digest, and
/// the revision of the approved-empty roster (stable for the transfer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct AbsentRoster {
    configuration_sha256: String,
    revision: String,
}

impl AbsentRoster {
    /// Both are lower-case SHA-256 hex digests.
    pub(in crate::server) fn new(
        configuration_sha256: String,
        revision: String,
    ) -> Result<Self, ClosureError> {
        let digest = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        if !digest(&configuration_sha256) || !digest(&revision) {
            return Err(ClosureError::Invalid("ABSENT roster digests"));
        }
        Ok(Self {
            configuration_sha256,
            revision,
        })
    }

    pub(in crate::server) fn configuration_sha256(&self) -> &str {
        &self.configuration_sha256
    }

    pub(in crate::server) fn revision(&self) -> &str {
        &self.revision
    }
}

/// What K's backend needs for an ABSENT plan that `(sets, verified,
/// binding)` cannot give it (S5 review AB1). I implements it over R and B;
/// every method reads afresh, and any error keeps custody (K3 refuses).
pub(in crate::server) trait AbsentPlanInputs: Send + Sync {
    /// B: WP-B1's approval digest and the approved-empty roster's revision.
    fn roster(&self) -> Result<AbsentRoster, ClosureError>;
    /// R: the frozen E4 target route this transfer publishes for the
    /// successor `startup` that the driver observed in this run, which is
    /// what `RoutePort::target` builds. K's plan names its
    /// `control_state::route_digest`.
    fn target_route(
        &self,
        startup: &contract::StartupBinding,
    ) -> Result<control_state::Route, ClosureError>;
    /// R: the control state's generation now. A fresh planned A is one more.
    fn control_generation(&self) -> Result<u64, ClosureError>;
    /// R: the route published at this transfer's slot receipt, as K3's
    /// `Route`. `Changed` before it is published.
    fn live_route(&self) -> Result<closure::Route, ClosureError>;
}

/// V's view of the held transfer (lane V request 2): each round's exact
/// expected lifecycle, and, as its [`RecordOwnership`], the live ownership
/// check S6's ledger runs around every effect
/// (`ObjectRecordStore::fenced(.., ownership)`). I implements it over the
/// claimed invocation (item 8), reading live custody afresh on every call;
/// any error is Pending, and custody stays held.
///
/// `check` accepts exactly a lifecycle that `expected_lifecycle` returned
/// in this invocation, field for field, and only while the held grant
/// still owns the suffix (`Operations::suffix_holds`), the tenant's slot is
/// still the transfer's at L, and the reservation is still retained.
///
/// It is also the ownership under which the retiring transfer seals epoch
/// E's attempt membership (`Membership::seal`; decision 39, S2's V2-1):
/// [`MembershipOwnership::check`] accepts exactly a [`Seal`] whose
/// `operation_id`, `lifecycle_generation` (L), `fence` and
/// `transfer_digest` (T) are the held grant's, and whose `successor_epoch`
/// is T's landed epoch (E+1), under the same live custody. The seal is per
/// epoch, so no round is involved; `sealed_unix_ms` is the ledger's and is
/// not an ownership fact. A direct call names its trait:
/// `RecordOwnership::check(&*custody, ..)` or
/// `MembershipOwnership::check(&*custody, ..)`.
pub(in crate::server) trait SuffixCustody:
    RecordOwnership + MembershipOwnership + Send + Sync
{
    /// The lifecycle `round` of this transfer's suffix records:
    /// - `context`: the binding's installation (as `incarnation`), scope
    ///   and lineage, the disposable-v1 profile, the authority prefix, and
    ///   `identity`'s measurement profile;
    /// - `operation`, `generation` (L), `owner`, `fence` and
    ///   `transfer_digest` (T): the held grant's, which `identity` must
    ///   name;
    /// - `reservation` and `reservation_generation`: the retained
    ///   reservation (`resolve_suffix_reservation`), which `identity` must
    ///   name;
    /// - `successor` and `successor_head`: the successor's claim and first
    ///   head as the authority pair reads them now, which must be the
    ///   startup this run observed;
    /// - `reader`: `readers`' requirement;
    /// - `round`: `round.round`.
    fn expected_lifecycle(
        &self,
        identity: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure,
    ) -> Evidence<image_quarantine::Lifecycle>;
}

#[cfg(test)]
#[path = "trusted_invocation_connect_tests.rs"]
mod connect_tests;
#[cfg(test)]
#[path = "trusted_invocation_tests.rs"]
mod tests;
