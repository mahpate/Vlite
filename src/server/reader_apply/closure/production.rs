//! Retained K3 resource ledger with per-call B-to-K ABSENT authorization.
//! Unsupported inventory producers and archive protection consumers still refuse.
#![allow(dead_code)]

use super::*;
use crate::server::tenant_provisioning::no_readers_seam::NoReadersAuthorizer;
use crate::server::{
    control_state, failover::operations::phase_two::lifecycle::suffix::contract::StartupBinding,
    tenant_provisioning::trusted_invocation::AbsentPlanInputs,
};
use cloud::{Cond, ObjectStore, StoreError};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

const LEDGER_SCHEMA: &str = "vlite.reader-closure-resource/1";
const INDEX_SCHEMA: &str = "vlite.reader-closure-index/1";
const SOURCES: &str = "authenticated closed selection/work/root inventory unavailable";
const AUTHORIZATION: &str = "B-to-K verified seed ABSENT and live C4 seam unavailable";
// Empty continuation pages consume budget too; at most 1024 store requests.
const MAX_PIN_PAGES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hold {
    plan: Plan,
    reference: HeldReference,
    released: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema: String,
    binding: Binding,
    owner: Owner,
    entries: Vec<Entry>,
    journals: BTreeSet<String>,
    holds: BTreeMap<String, Hold>,
}

pub(in crate::server) struct Backend<'a> {
    sets: cloud::Sets,
    verified: &'a VerifiedEnrollment,
    binding: Binding,
    store: Arc<dyn ObjectStore>,
    root: String,
    installed: Mutex<Option<Owner>>,
    no_readers: Option<Arc<dyn NoReadersAuthorizer>>,
    absent: Option<Arc<dyn AbsentPlanInputs>>,
    startup: Option<StartupBinding>,
    replan: bool,
}

impl<'a> Backend<'a> {
    pub(in crate::server) fn with_absent(mut self, inputs: Arc<dyn AbsentPlanInputs>) -> Self {
        self.absent = Some(inputs);
        self
    }

    pub(in crate::server) fn with_startup(mut self, startup: StartupBinding) -> Self {
        self.startup = Some(startup);
        self
    }

    pub(in crate::server) fn superseding(mut self) -> Self {
        self.replan = true;
        self
    }

    pub(in crate::server) fn with_no_readers(
        mut self,
        authorizer: Arc<dyn NoReadersAuthorizer>,
    ) -> Self {
        self.no_readers = Some(authorizer);
        self
    }

    pub(in crate::server) fn verified(
        sets: &cloud::Sets,
        verified: &'a VerifiedEnrollment,
        binding: &Binding,
    ) -> Result<Self> {
        verified
            .reverify(sets)
            .map_err(|_| ClosureError::Changed("verified enrollment"))?;
        let target = verified.target();
        let object = match &binding.authority {
            Authority::ReaderEnrollment(object) | Authority::NoReadersAuthorization(object) => {
                object
            }
        };
        if binding.operation.is_empty()
            || binding.lifecycle_generation == 0
            || binding.epoch != target.epoch
            || binding.writer != target.writer_id
            || binding.nonce != target.startup_attempt_nonce
            || binding.binding_generation != target.memory_binding_generation
            || !valid_object(object)
        {
            return Err(ClosureError::Changed("backend binding"));
        }
        let (store, prefix) = sets.coordination();
        let root = format!(
            "{prefix}reader-closures/{}/",
            cloud::sha_hex(&encode(binding)?)
        );
        Ok(Self {
            sets: sets.clone(),
            verified,
            binding: binding.clone(),
            store,
            root,
            installed: Mutex::new(None),
            no_readers: None,
            absent: None,
            startup: None,
            replan: false,
        })
    }

    fn fresh(&self) -> Result<()> {
        self.verified
            .reverify(&self.sets)
            .map_err(|_| ClosureError::Changed("verified enrollment"))
    }

    fn head_key(&self) -> String {
        format!("{}head.json", self.root)
    }

    fn payload_key(&self, digest: &str) -> Result<String> {
        if !sha(digest) {
            return Err(ClosureError::Invalid("payload digest"));
        }
        Ok(format!("{}checkpoints/{digest}.json", self.root))
    }

    fn read(&self) -> Result<Option<(Ledger, String)>> {
        self.fresh()?;
        let blob = match self.store.get(&self.head_key(), MAX_BYTES as u64) {
            Ok(blob) => blob,
            Err(StoreError::NotFound) => return Ok(None),
            Err(_) => return Err(ClosureError::Unavailable("closure ledger")),
        };
        let ledger: Ledger = decode(&blob.bytes)?;
        if ledger.schema != LEDGER_SCHEMA
            || ledger.binding != self.binding
            || !valid_owner(&ledger.owner)
            || blob.etag.is_empty()
        {
            return Err(ClosureError::Invalid("closure ledger"));
        }
        let mut previous = None;
        let mut prior_owner: Option<&Owner> = None;
        for entry in &ledger.entries {
            if entry.schema != INDEX_SCHEMA
                || entry.binding != self.binding
                || entry.previous != previous
                || !valid_owner(&entry.owner)
                || entry.owner.fence > ledger.owner.fence
                || (entry.owner.fence == ledger.owner.fence && entry.owner != ledger.owner)
                || prior_owner.is_some_and(|prior| {
                    entry.owner.fence < prior.fence
                        || (entry.owner.fence == prior.fence && entry.owner != *prior)
                })
            {
                return Err(ClosureError::Invalid("closure ledger chain"));
            }
            if let Event::Checkpoint { digest } = &entry.event
                && !ledger.journals.contains(digest)
            {
                return Err(ClosureError::Invalid("unadmitted checkpoint"));
            }
            previous = Some(cloud::sha_hex(&encode(entry)?));
            prior_owner = Some(&entry.owner);
        }
        if ledger.journals.iter().any(|digest| !sha(digest)) {
            return Err(ClosureError::Invalid("closure ledger payload"));
        }
        for (id, hold) in &ledger.holds {
            validate_plan(&hold.plan)?;
            let reason = format!("lifecycle:{}", self.binding.operation);
            let old = hold
                .plan
                .inventory
                .current
                .contains(&hold.reference.closure)
                && hold_id(&self.binding, "old", &hold.reference.closure, &reason)? == *id;
            let replacement = hold
                .plan
                .inventory
                .replacement
                .contains(&hold.reference.closure)
                && hold_id(
                    &self.binding,
                    "replacement",
                    &hold.reference.closure,
                    &reason,
                )? == *id;
            if hold.plan.binding != self.binding
                || hold.reference.id != *id
                || hold.reference.reason != reason
                || !(old || replacement)
                || (replacement && hold.released)
            {
                return Err(ClosureError::Invalid("closure ledger hold"));
            }
        }
        Ok(Some((ledger, blob.etag)))
    }

    fn admitted(&self) -> Result<(Ledger, String)> {
        let (ledger, etag) = self
            .read()?
            .ok_or(ClosureError::Unavailable("closure ledger owner"))?;
        let installed = self
            .installed
            .lock()
            .map_err(|_| ClosureError::Unavailable("installed closure owner"))?;
        if installed.as_ref() != Some(&ledger.owner) {
            return Err(ClosureError::Changed("closure owner or fence"));
        }
        Ok((ledger, etag))
    }

    fn commit(&self, ledger: &Ledger, etag: Option<&str>) -> Result<()> {
        let bytes = encode(ledger)?;
        let outcome = self.store.put(
            &self.head_key(),
            &bytes,
            etag.map_or(Cond::Create, Cond::Match),
        );
        // Never retry with a newly read ETag: takeover retires this exact CAS.
        let blob = self
            .store
            .get(&self.head_key(), MAX_BYTES as u64)
            .map_err(|_| ClosureError::Unavailable("closure ledger readback"))?;
        if blob.bytes != bytes || blob.etag.is_empty() {
            return Err(match outcome {
                Err(StoreError::Conflict) => ClosureError::Changed("closure resource CAS"),
                _ => ClosureError::Unavailable("closure ledger commit"),
            });
        }
        self.fresh()
    }

    fn update(&self, change: impl FnOnce(&mut Ledger) -> Result<()>) -> Result<()> {
        // The resource version is captured BEFORE the final owner check.
        let (mut ledger, etag) = self.admitted()?;
        change(&mut ledger)?;
        self.fresh()?;
        let installed = self
            .installed
            .lock()
            .map_err(|_| ClosureError::Unavailable("installed closure owner"))?;
        if installed.as_ref() != Some(&ledger.owner) {
            return Err(ClosureError::Changed("closure owner or fence"));
        }
        drop(installed);
        self.commit(&ledger, Some(&etag))
    }

    pub(in crate::server) fn take_over(&self, owner: &Owner) -> Result<()> {
        if !valid_owner(owner) {
            return Err(ClosureError::Invalid("closure owner"));
        }
        let prior = self.read()?;
        let (mut ledger, etag) = match prior {
            Some((ledger, etag)) => {
                if owner != &ledger.owner && owner.fence <= ledger.owner.fence {
                    return Err(ClosureError::Changed("closure takeover fence"));
                }
                (ledger, Some(etag))
            }
            None => (
                Ledger {
                    schema: LEDGER_SCHEMA.into(),
                    binding: self.binding.clone(),
                    owner: owner.clone(),
                    entries: vec![],
                    journals: BTreeSet::new(),
                    holds: BTreeMap::new(),
                },
                None,
            ),
        };
        ledger.owner = owner.clone();
        self.fresh()?;
        self.commit(&ledger, etag.as_deref())?;
        *self
            .installed
            .lock()
            .map_err(|_| ClosureError::Unavailable("installed closure owner"))? =
            Some(owner.clone());
        Ok(())
    }

    fn exact_object(&self, name: &str, expected: &ObjectRef) -> Result<(Vec<u8>, String)> {
        self.fresh()?;
        if name != expected.name {
            return Err(ClosureError::Changed("authority object locator"));
        }
        let blob = self
            .store
            .get(name, MAX_BYTES as u64)
            .map_err(|_| ClosureError::Unavailable("authority object"))?;
        if cloud::sha_hex(&blob.bytes) != expected.sha256 || blob.etag != expected.etag {
            return Err(ClosureError::Changed("authority object content"));
        }
        Ok((blob.bytes, blob.etag))
    }

    fn checkpoint_plan(&self) -> Result<Option<Plan>> {
        let Some((ledger, _)) = self.read()? else {
            return Ok(None);
        };
        let Some(digest) = ledger
            .entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.event {
                Event::Checkpoint { digest } => Some(digest),
                _ => None,
            })
        else {
            return Ok(None);
        };
        let blob = self
            .store
            .get(&self.payload_key(digest)?, MAX_BYTES as u64)
            .map_err(|_| ClosureError::Unavailable("checkpoint object"))?;
        if cloud::sha_hex(&blob.bytes) != *digest {
            return Err(ClosureError::Changed("checkpoint digest"));
        }
        let receipt: ReaderReferenceClosureReceipt = decode(&blob.bytes)?;
        receipt.validate()?;
        if receipt.plan.binding != self.binding {
            return Err(ClosureError::Changed("checkpoint binding"));
        }
        Ok(Some(receipt.plan))
    }
}

fn valid_owner(owner: &Owner) -> bool {
    sha(&owner.owner_digest) && owner.fence > 0
}

impl ClosurePort for Backend<'_> {
    fn plan(&self) -> Result<Plan> {
        self.fresh()?;
        if !matches!(self.binding.authority, Authority::NoReadersAuthorization(_)) {
            return Err(ClosureError::Unavailable(SOURCES));
        }
        let startup = self
            .startup
            .as_ref()
            .ok_or(ClosureError::Changed("suffix startup not supplied"))?;
        let inputs = self
            .absent
            .as_ref()
            .ok_or(ClosureError::Unavailable(SOURCES))?;
        let checkpoint = self.checkpoint_plan()?;
        let generation = match (&checkpoint, self.replan) {
            (Some(plan), false) => plan.route.generation,
            _ => {
                let generation = inputs
                    .control_generation()?
                    .checked_add(1)
                    .ok_or(ClosureError::Invalid("planned route generation overflow"))?;
                if checkpoint
                    .as_ref()
                    .is_some_and(|plan| generation <= plan.route.generation)
                {
                    return Err(ClosureError::Changed("superseding route generation"));
                }
                generation
            }
        };
        let roster = inputs.roster()?;
        let target = inputs.target_route(startup)?;
        let observed = self
            .sets
            .read_authority()
            .map_err(|_| ClosureError::Unavailable("authority"))?
            .ok_or(ClosureError::Unavailable("authority"))?;
        let base = observed
            .record
            .base
            .as_ref()
            .ok_or(ClosureError::Changed("current base"))?;
        let head = observed
            .record
            .head
            .as_ref()
            .ok_or(ClosureError::Changed("current head"))?;
        let plan = Plan {
            binding: self.binding.clone(),
            inventory: Inventory {
                revision: roster.revision().into(),
                configuration_sha256: roster.configuration_sha256().into(),
                desired: 0,
                old: vec![],
                successors: vec![],
                current: vec![self.closure(base)?],
                replacement: vec![self.closure(head)?],
                inflight: vec![],
                restores: vec![],
                writer_roots: vec![],
            },
            route: Route {
                generation,
                sha256: control_state::route_digest(&target),
                readers: vec![],
                binding_generation: self.binding.binding_generation,
            },
        };
        validate_plan(&plan)?;
        kind(&self.binding, &plan.inventory, &[])?;
        Ok(plan)
    }

    fn enrollment(&self, name: &str) -> Result<(Vec<u8>, String)> {
        match &self.binding.authority {
            Authority::ReaderEnrollment(object) => self.exact_object(name, object),
            Authority::NoReadersAuthorization(_) => Err(ClosureError::Invalid("K2b on ABSENT")),
        }
    }

    fn no_readers_authorization(&self, name: &str) -> Result<(Vec<u8>, String)> {
        match &self.binding.authority {
            Authority::NoReadersAuthorization(object) => self.exact_object(name, object),
            Authority::ReaderEnrollment(_) => Err(ClosureError::Invalid("ABSENT authority")),
        }
    }

    fn verify_no_readers_authorization(
        &self,
        bytes: &[u8],
        verified: &VerifiedEnrollment,
        plan: &Plan,
    ) -> Result<AuthorizedAbsent> {
        let authorizer = self
            .no_readers
            .as_ref()
            .ok_or(ClosureError::Unavailable(AUTHORIZATION))?;
        let Authority::NoReadersAuthorization(expected) = &plan.binding.authority else {
            return Err(ClosureError::Invalid("ABSENT authority"));
        };
        self.fresh()?;
        let proof = authorizer.authorize(bytes, verified, plan)?;
        if proof.authorization() != expected {
            return Err(ClosureError::Changed("no-readers authorization proof"));
        }
        Ok(AuthorizedAbsent {
            target_sha256: verified.binding().target_sha256.clone(),
            configuration_sha256: proof.configuration_sha256().into(),
        })
    }

    fn pin_names(&self) -> Result<Vec<String>> {
        self.fresh()?;
        let (_, prefix) = self.sets.coordination();
        let root = format!("{prefix}reader-pins/");
        let mut names = vec![];
        let mut marker = None;
        let mut seen = BTreeSet::new();
        for _ in 0..MAX_PIN_PAGES {
            let page = self
                .store
                .list_page(&root, marker.as_deref(), 256)
                .map_err(|_| ClosureError::Unavailable("raw pin inventory"))?;
            if page.names.iter().any(|name| !name.starts_with(&root))
                || page.names.len() > 256
                || page.names.windows(2).any(|pair| pair[0] >= pair[1])
                || names
                    .last()
                    .zip(page.names.first())
                    .is_some_and(|(a, b)| a >= b)
                || names.len().saturating_add(page.names.len()) > 16_384
            {
                return Err(ClosureError::Invalid("raw pin inventory"));
            }
            names.extend(page.names);
            let Some(next) = page.next_marker else {
                return Ok(names);
            };
            if next.is_empty() || !seen.insert(next.clone()) {
                return Err(ClosureError::Invalid("raw pin continuation"));
            }
            marker = Some(next);
        }
        Err(ClosureError::Unavailable("raw pin page budget"))
    }

    fn pin_object(&self, name: &str) -> Result<(Vec<u8>, String)> {
        self.fresh()?;
        let (_, prefix) = self.sets.coordination();
        if !name.starts_with(&format!("{prefix}reader-pins/")) {
            return Err(ClosureError::Invalid("raw pin locator"));
        }
        let blob = self
            .store
            .get(name, MAX_BYTES as u64)
            .map_err(|_| ClosureError::Unavailable("raw pin object"))?;
        if blob.etag.is_empty() {
            return Err(ClosureError::Invalid("raw pin ETag"));
        }
        Ok((blob.bytes, blob.etag))
    }

    fn closure(&self, head: &HeadRef) -> Result<ReferenceClosure> {
        self.fresh()?;
        if !matches!(self.binding.authority, Authority::NoReadersAuthorization(_)) {
            return Err(ClosureError::Unavailable(
                "complete archive object references",
            ));
        }
        let (_, prefix) = self.sets.coordination();
        let root = format!("{prefix}sets/{}/", head.set_id);
        let mut objects = self
            .sets
            .ha_head_objects(head)
            .map_err(|_| ClosureError::Unavailable("complete archive object references"))?
            .into_iter()
            .map(|object| {
                (
                    object.name.clone(),
                    ObjectRef {
                        name: object.name,
                        sha256: object.sha256,
                        etag: object.etag,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        let manifest = objects
            .remove(&format!("{root}manifest.json"))
            .ok_or(ClosureError::Unavailable("archive manifest reference"))?;
        let index = head
            .index_sha256
            .as_ref()
            .map(|digest| {
                objects
                    .remove(&format!("{root}objects/{digest}"))
                    .ok_or(ClosureError::Unavailable("archive index reference"))
            })
            .transpose()?;
        let closure = ReferenceClosure {
            head: head.clone(),
            manifest,
            segments: objects.into_values().collect(),
            index,
        };
        validate_closure(&closure)?;
        Ok(closure)
    }

    fn hold(&self, id: &str, closure: &ReferenceClosure, reason: &str) -> Result<HeldReference> {
        if !matches!(self.binding.authority, Authority::NoReadersAuthorization(_)) {
            return Err(ClosureError::Unavailable(SOURCES));
        }
        let plan = self.plan()?;
        // Amendment 3 AB2 admits ledger-only holds for ABSENT, never Handoff.
        if self.closure(&closure.head)? != *closure {
            return Err(ClosureError::Changed("hold archive closure"));
        }
        let old = plan.inventory.current.contains(closure)
            && hold_id(&self.binding, "old", closure, reason)? == id;
        let replacement = plan.inventory.replacement.contains(closure)
            && hold_id(&self.binding, "replacement", closure, reason)? == id;
        if reason != format!("lifecycle:{}", self.binding.operation) || !(old || replacement) {
            return Err(ClosureError::Invalid("hold identity or content"));
        }
        let reference = HeldReference {
            id: id.into(),
            reason: reason.into(),
            closure: closure.clone(),
        };
        let hold = Hold {
            plan,
            reference: reference.clone(),
            released: false,
        };
        self.update(|ledger| match ledger.holds.get(id) {
            Some(prior) if prior == &hold => Ok(()),
            Some(_) => Err(ClosureError::Changed("create-only hold content")),
            None => {
                ledger.holds.insert(id.into(), hold);
                Ok(())
            }
        })?;
        Ok(reference)
    }

    fn held(&self, id: &str) -> Result<Option<HeldReference>> {
        if !matches!(self.binding.authority, Authority::NoReadersAuthorization(_)) {
            return Err(ClosureError::Unavailable(SOURCES));
        }
        let (ledger, _) = self.admitted()?;
        Ok(ledger
            .holds
            .get(id)
            .filter(|hold| !hold.released)
            .map(|hold| hold.reference.clone()))
    }

    fn release(&self, reference: &HeldReference, binding: &Binding, owner: &Owner) -> Result<()> {
        if !matches!(self.binding.authority, Authority::NoReadersAuthorization(_)) {
            return Err(ClosureError::Unavailable(SOURCES));
        }
        if binding != &self.binding {
            return Err(ClosureError::Changed("release binding"));
        }
        let plan = self.plan()?;
        self.update(|ledger| {
            if &ledger.owner != owner {
                return Err(ClosureError::Changed("release owner"));
            }
            let history = journal::load(self, self, binding, owner)?;
            let receipt = history
                .receipt
                .ok_or(ClosureError::Changed("release without Drained"))?;
            if receipt.phase != Phase::Drained
                || receipt.plan != plan
                || !receipt.old_holds.contains(reference)
                || receipt
                    .replacement_holds
                    .iter()
                    .any(|held| held.id == reference.id)
                || !history.intents.contains(&reference.id)
            {
                return Err(ClosureError::Changed("release intent or role"));
            }
            let hold = ledger
                .holds
                .get_mut(&reference.id)
                .ok_or(ClosureError::Changed("unexplained old hold"))?;
            if hold.reference != *reference
                || hold.plan.binding != *binding
                || hold.plan.inventory != plan.inventory
            {
                return Err(ClosureError::Changed("release content"));
            }
            hold.released = true;
            Ok(())
        })
    }

    fn serving(&self, _: &str) -> Result<Serving> {
        self.fresh()?;
        Err(ClosureError::Unavailable(
            "authenticated reader serving identity",
        ))
    }

    fn route(&self) -> Result<Route> {
        self.fresh()?;
        if matches!(self.binding.authority, Authority::NoReadersAuthorization(_)) {
            return self
                .absent
                .as_ref()
                .ok_or(ClosureError::Unavailable(SOURCES))?
                .live_route();
        }
        Err(ClosureError::Unavailable(
            "live exact E4 route and slot receipt",
        ))
    }

    fn drain(&self) -> Result<DrainProof> {
        let plan = self.plan()?;
        if !matches!(plan.binding.authority, Authority::NoReadersAuthorization(_)) {
            return Err(ClosureError::Unavailable(SOURCES));
        }
        authenticate(self, &self.sets, self.verified, &plan)?;
        check_route(self, &plan)?;
        if self.plan()? != plan {
            return Err(ClosureError::Changed("empty roster readback"));
        }
        Ok(DrainProof {
            inventory_revision: plan.inventory.revision,
            settled: vec![],
            outstanding: vec![],
        })
    }

    fn read_drain(&self) -> Result<DrainProof> {
        self.drain()
    }

    fn journal(&self, digest: &str, bytes: &[u8]) -> Result<()> {
        let key = self.payload_key(digest)?;
        if cloud::sha_hex(bytes) != digest || bytes.len() > MAX_BYTES {
            return Err(ClosureError::Invalid("checkpoint bytes"));
        }
        let receipt: ReaderReferenceClosureReceipt = decode(bytes)?;
        receipt.validate()?;
        if receipt.plan.binding != self.binding {
            return Err(ClosureError::Changed("checkpoint binding"));
        }
        self.admitted()?;
        let outcome = self.store.put(&key, bytes, Cond::Create);
        let blob = self
            .store
            .get(&key, MAX_BYTES as u64)
            .map_err(|_| ClosureError::Unavailable("checkpoint readback"))?;
        if blob.bytes != bytes {
            return Err(match outcome {
                Err(StoreError::Conflict) => ClosureError::Changed("checkpoint content"),
                _ => ClosureError::Unavailable("checkpoint write"),
            });
        }
        self.update(|ledger| {
            ledger.journals.insert(digest.into());
            Ok(())
        })
    }

    fn read_journal(&self, digest: &str) -> Result<Vec<u8>> {
        let key = self.payload_key(digest)?;
        let (ledger, _) = self.admitted()?;
        if !ledger.journals.contains(digest) {
            return Err(ClosureError::Changed("unadmitted checkpoint"));
        }
        let blob = self
            .store
            .get(&key, MAX_BYTES as u64)
            .map_err(|_| ClosureError::Unavailable("checkpoint object"))?;
        if cloud::sha_hex(&blob.bytes) != digest {
            return Err(ClosureError::Changed("checkpoint digest"));
        }
        Ok(blob.bytes)
    }
}

impl ClosureIndex for Backend<'_> {
    fn owner(&self, binding: &Binding) -> Result<Owner> {
        if binding != &self.binding {
            return Err(ClosureError::Changed("index binding"));
        }
        Ok(self
            .read()?
            .ok_or(ClosureError::Unavailable("closure ledger owner"))?
            .0
            .owner)
    }

    fn entries(&self, binding: &Binding) -> Result<Vec<Entry>> {
        if binding != &self.binding {
            return Err(ClosureError::Changed("index binding"));
        }
        Ok(self.admitted()?.0.entries)
    }

    fn append(&self, entry: &Entry) -> Result<()> {
        self.update(|ledger| {
            let previous = ledger
                .entries
                .last()
                .map(encode)
                .transpose()?
                .map(|bytes| cloud::sha_hex(&bytes));
            if entry.schema != INDEX_SCHEMA
                || entry.binding != self.binding
                || entry.owner != ledger.owner
                || entry.previous != previous
            {
                return Err(ClosureError::Changed("index append binding or predecessor"));
            }
            if let Event::Checkpoint { digest } = &entry.event
                && !ledger.journals.contains(digest)
            {
                return Err(ClosureError::Changed("unadmitted checkpoint"));
            }
            ledger.entries.push(entry.clone());
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "production_tests.rs"]
pub(in crate::server) mod tests;
