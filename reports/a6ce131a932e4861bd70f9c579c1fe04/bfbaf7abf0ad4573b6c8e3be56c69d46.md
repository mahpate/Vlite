# Correctness review at 819003ff

| Finding | Severity | Status |
|---|---|---|
| F1: successor reservation versus an already-checked authority CAS | High | **Closed**, at the documented authority-barrier linearization point |
| F2: terminal and nonterminal reconcile bypassing the claim check | Medium | **Closed** |
| F3.1: retained FileREST installer admitted after A/1 -> B/2 -> A/3 | High | **Closed** for journal-generation admission, not resource-side fencing |
| N1: fleet provider manufactures a freshness lease without source freshness evidence | Medium | **Open**; stale-response refusal is not established |
| N2: contradictory replica cardinality is accepted as complete inventory | Medium | **Open**; incomplete/inconsistent inventory can pass collection |
| N3: missing child identifiers and malformed fallback versions are accepted | Low | **Open** against the requested universal missing/malformed-response refusal |
| G1: observation-to-fence conversion and production construction | Low | **Satisfied** in the inspected tree |
| G2: double sealing, barrier content changes, refusal ordering | Low | No introduced regression found; qualifications below |

**Result: changes requested for the fleet evidence guarantees.** F1, F2 and the FileREST portion of F3 close the earlier report's concrete failures. Passing existing tests does not establish the stronger fleet guarantee: N1-N3 are uncovered acceptance paths found by static inspection. These findings do not establish a production exposure; the providers remain offline and have no production composition.

## Scope, evidence and method

- Reviewed HEAD: `819003fff2d2105a1a36e88532f6061ff5947aa7`; reviewed source matched that commit. The initial worktree was clean.
- Read the earlier review by the requested `git fetch origin copilot/peer/devboxpool/correctness-review-of-ha-fence-and-reser-48cfebb6f0eb4a2fb4161878b88fc979-a1`, then `git show FETCH_HEAD:reports/5867756f08034419b0279945386dd33a/48cfebb6f0eb4a2fb4161878b88fc979.md` to stdout. It was not explicitly copied into a file.
- Inspected changes in `9491ed32`, `9ca90cd6`, `30349114` and `819003ff`, their call paths, existing tests and the design PRD.
- All source citations below are repository-relative **file:line at 819003ff**. Paths use Windows separators. `providers` below means `src\server\tenant_provisioning\aca\evidence\providers.rs`; `evidence` means `src\server\tenant_provisioning\aca\evidence.rs`.
- **Verified facts** below mean source facts or results of the executed existing tests. **Static inference** identifies predicted behavior for new inputs; proposed sketches were not added or executed. No source, fixture or other report was modified.

## Checks actually executed

| Command | Passed | Failed | Ignored | Filtered out | Outcome |
|---|---:|---:|---:|---:|---|
| `cargo test --locked --features server --lib -- server::failover_phase_two server::tenant_provisioning` | 658 | 0 | 0 | 2298 | Exit 0; tests took 2.79 s after compilation |
| `cargo test --locked --features server --lib -- server::failover::operations::phase_two` | 34 | 0 | 0 | 2922 | Exit 0; tests took 0.25 s |

**Important filter correction:** the exact requested command ran the provisioning tests but **no phase-two tests**. The source filename is not its Rust module path: `src\server\failover.rs:782` declares `operations`, and `src\server\failover_operations.rs:282-283` declares `phase_two`. The second command was necessary to actually exercise F1/F2. The two runs therefore executed 692 distinct tests successfully, including all 34 phase-two tests, all 15 provider tests, and both new FileREST fence tests.

Build output, Cargo cache and runtime temporary files were directed to a task-specific directory outside the checkout. The tests used local/offline recordings; they were not ARM/FileREST service validation. No Azure operations were performed.

**Not run:** new failing sketches below (report-only restriction prohibits adding them), the full unfiltered library suite, formatting and Clippy. None is substituted for the checks above. Live ARM pagination, freshness and Blob/FileREST semantics remain unqualified; this review does not claim they passed. No required command was blocked.

## F1 - Closed: reservation retires an already-checked authority version

**Locations:** `src\server\failover_phase_two.rs:506-539,568-571,803-840`; `src\server\failover_phase_two_tests.rs:196-202,1250-1331`; `src\server\authority.rs:224-245,384-405`.

**Earlier failing interleaving, traced through the fix:**

1. A, reservation generation 8, has prepared candidate C against authority ETag E0 and passed its final claim/safety check.
2. Before A's authority PUT, B runs the real `reserve` protocol for generation 9.
3. B publishes the create-only claim, then `retire_authority` calls `AuthorityStore::barrier`: read the exact authority bytes and E0, then PUT those same bytes under `If-Match: E0`. Successful retirement yields E1. Only after that does B persist `Reserved`.
4. A's already-checked CAS still names E0; it loses. A cannot silently adopt E1 because dispatch compares the entire current snapshot with its retained expected snapshot.
5. Reconcile refuses the superseded claim before any seal. In the actual regression fixture the authority content remains the initial record and no terminal result is recorded.

**Opposite ordering:** if A wins E0 -> candidate/E1 before the barrier, B either reads E1 and retires it, or its E0 barrier PUT conflicts and a changed-ETag readback proves E0 retired. A's mutation is ordered *before* the effective B reservation. This is the explicitly documented linearization rule, not atomic claim publication plus authority CAS.

**Verified:** `phase_two_a_newer_reservation_retires_an_already_checked_authority_cas` and `phase_two_reservation_refuses_until_authority_versions_are_retired` passed in the additional phase-two run. Missing/refused/unproven barriers leave the operation `Accepted`; an applied PUT with a lost acknowledgement can settle by readback.

**Minimal regression sketch:** arrange `World::pending()`, then hook A's authority PUT to execute a genuine B/9 `reserve`. Assert A refuses, initial authority content is preserved, B is `Reserved`, and A has no terminal. This is the existing first test above; it would fail without the F1 change and passes now.

**Boundary:** inserting raw generation-9 claim bytes without executing its barrier is no longer an effective successor reservation. Such an insertion can still make an older call refuse, but does not disprove the stated linearization contract. Correctness assumes conditional-write/ETag semantics; this review did not qualify a live Blob service.

## F2 - Closed: every valid-owner reconcile checks its claim first

**Locations:** `src\server\failover_phase_two.rs:607-635,850-890`; `src\server\failover_phase_two_tests.rs:1337-1435`.

**Earlier failing input and new result:**

1. Dispatch A to a sealed `TransferPrepared`.
2. Remove A's claim, publish a newer claim, corrupt its bytes, or make its List/Get unreadable.
3. Call `reconcile(id, A)`.
4. The new check at line 856 runs before the terminal early return at line 857 and before the authority read. It refuses respectively `MissingProof`, `Stale`, `Invalid`, `Indeterminate`, or `Journal(Unavailable)`; it does not rewrite the sealed journal.

The same initial check now precedes unchanged, foreign, missing and matching-candidate authority cases on a `Reconciling` journal. The later full `check_safety` remains before sealing a new terminal record.

**Verified:** the six terminal tamper/fault cases and eight nonterminal claim/authority combinations in `phase_two_terminal_reconcile_rechecks_the_reservation_claim` and `phase_two_reconciling_checks_the_claim_before_reading_authority` passed.

**Minimal regression sketch:** seal A, save journal bytes, remove its exact claim, call `reconcile`, assert `MissingProof` and unchanged journal bytes. Repeat with a generation-9 claim and `Stale`. These were the earlier failing cases and are now existing passing tests.

**Boundary:** this is a fresh point-in-time claim check, not an atomic transaction spanning claim enumeration, authority reads and terminal persistence. The earlier F2 finding required the missing re-read; it did not promise instantaneous revocation of a read already admitted.

## F3.1 - Closed: FileREST presents its original fence generation

**Locations:** `src\server\tenant_provisioning\seed\filerest.rs:144-160,221-239,263-340`; `src\server\tenant_provisioning.rs:558-565,1054-1061,1074-1086,1188-1203`; `src\server\tenant_provisioning\seed_tests\create\publication\filerest.rs:352-428`.

**Earlier failing interleaving, traced through the fix:**

1. Retain installer's original `Fence { attempt: A, epoch: 1 }`.
2. Transfer A/1 -> B/2 -> A/3 while the operation stays open.
3. Resume the old installer, either at its entry or at its next request admission.
4. `install` now receives `&Fence`, not just the attempt. Its admission calls `owned(journal, A, Some(1))`; `owned` compares the generation before the owner string and refuses `actuator_fence_stale`.
5. Every GET uses the admission closure before `send`; every PUT constructs its request, then checks admission before `send`. All installer journal recording and settlement calls now use `record_fenced`/`settle_fenced`. A journal CAS conflict retries the closure against the current generation rather than bypassing it.

**Verified:** `a_superseded_installer_fence_sends_nothing_even_after_its_owner_returns` passed: zero requests and no journal change. `an_installer_superseded_mid_flight_admits_no_further_request` passed: one already-admitted directory PUT, no subsequent request, and the uncertain stage is not replayed by the returning owner.

**Minimal regression sketch:** capture A/1, reclaim twice to A/3, retain journal bytes and a recording transport counter, invoke `install` with A/1, assert stale refusal, zero requests and identical journal. This is now a passing existing test.

**Not a resource fence:** a pause after admission and before/during `send` can still let that already-admitted request affect storage. The new file header explicitly preserves this limitation. The earlier report separately called for resource-side fencing/exclusion; this commit does not claim to supply it.

## N1 - Medium, open: no source-attested freshness lease

**Locations:** `providers:36-40,255-274,440-447`; `evidence:1-13,193-230,474-481,534-536`; design PRD `docs\projects\feature-aca-ha\design-tenant-provisioning\design-tenant-provisioning.prd.md:2353-2360`.

**Verified source facts:** `ArmGet::get` returns only status and body. It supplies no source read time, maximum response age, nonce acknowledgement or source-attested remaining lease. `read_fleet` measures local execution time, subtracts it from two declared configuration bounds, copies the new request into the receipt, and labels the result `Complete`. `app_version` only requires a nonblank version. The collector checks that copied request and locally aged lease; it does not establish the source age of the bodies.

This conflicts with the existing evidence-port contract: a lease must come from the read authority, not a locally invented timestamp, and the nonce must bind the actual read rather than relabel a cache (`evidence:1-7`). The slice-1b PRD does explicitly describe the local bound-minus-elapsed calculation; that explains the implementation but does not establish the stronger guarantee requested here.

**Exact stale-response interleaving / static inference:**

1. At T0, retain a coherent valid set of 200 ARM bodies: sole observer grant, bound app/identity, revision and replica inventory.
2. After more than the binding's staleness bound, the platform inventory changes, while the declared app configuration remains unchanged.
3. A subsequent `ArmGet` supplies the old 200 bodies quickly. All IDs, digests and nonblank versions still satisfy the parser.
4. `read_fleet` has no input distinguishing these old bodies from fresh bodies. It returns a new positive lease and `Complete` rather than `reader_evidence_unproven`.
5. If the other collector inputs agree with the returned snapshot, `collect_fleet` has no additional ARM-freshness check to reject it. A genuinely current independent serving mismatch can refuse it, but is not a source-age proof.

The acceptance path is a direct consequence of the interface and checks, not an observation that Azure actually served such a response. An old `lastModifiedAt` alone would **not** prove a stale read of an unchanged resource, and comparing modification age to the lease is not a valid fix.

**Minimal failing-test sketch, proposed only:**

```rust
// Extend the recorded transport to expose that its snapshot predates the
// allowed observation bound; replay Inventory::new() bodies unchanged.
let stale = recorded_snapshot_from_before_the_bound();
assert_eq!(read(&stale).err().unwrap().code, "reader_evidence_unproven");
// Current ArmGet has no freshness input: the valid replay instead succeeds.
```

**Recommendation/trade-off:** do not mint a usable evidence lease until an independently qualified read-freshness contract supplies its remaining lifetime for all constituent reads. Extend the transport/receipt boundary accordingly, or keep these reads explicitly unproven and refuse collection. A fresh request nonce or ETag alone cannot prove freshness of every returned list.

## N2 - Medium, open: observed cardinality is discarded

**Locations:** `providers:304-325,396-417,487-507`; `evidence:485-530`; fixture helpers `providers:997-1036`.

**Verified source facts:** each revision must contain a numeric replica count, but `revision` reduces that count to `active = flagged || replicas > 0`. The count is not retained in `Revision`, compared with the replica list, or checked by `collect_fleet`. Collection compares the returned replica names with the independent serving list, not with the count just read from ARM.

**Exact inconsistent input / static inference:**

1. Start with the accepted `Inventory::new()` fixture: one active revision, one listed replica and the matching one-replica serving fixture.
2. Change only `revisions[0].properties.replicas` from `1` to `2`.
3. Return a 200 replica page containing only `replica-0`, without a continuation.
4. The provider emits `Complete` with one replica; the collector's existing one-replica serving fixture matches it. No current condition rejects the count/list contradiction.

This proves acceptance of inconsistent completeness evidence. Because the PRD identifies ARM counts as eventually consistent observations, it does **not** prove that a second replica actually exists. Under the requested fail-closed policy, uncertainty from inconsistent reads should refuse, not become complete evidence.

**Minimal failing-test sketch, proposed only:**

```rust
let mut i = Inventory::new();
i.revisions[0]["properties"]["replicas"] = json!(2);
assert_eq!(
    collect(&i.arm()).err().unwrap().code,
    "reader_evidence_unproven"
); // Current control flow accepts the one-replica inventory.
```

**Recommendation/trade-off:** retain the observed count and refuse incompatible list cardinality. Temporary scaling/eventual-consistency mismatches would reduce availability, appropriately, rather than become proof. Count equality alone still does not establish snapshot completeness or freshness; do not treat it as qualification of paging.

## N3 - Low, open: schema omissions and malformed versions survive

**Locations:** `providers:407-415,440-447,476-495`; `evidence:208-216`; PRD `docs\projects\feature-aca-ha\design-tenant-provisioning\design-tenant-provisioning.prd.md:2361-2366`.

**Verified source facts:** revision `id` and `type` are optional in the parser; replica `id` is optional. `app_version` accepts any nonblank `systemData.lastModifiedAt` string and falls back even if a present `etag` has the wrong type or is blank. The generic read check requires only a nonblank version.

**Exact accepted inputs / static inference, each applied independently to the valid fixture:**

- Remove revision `id` and `type`, and remove replica `id`; retain their valid names. Both the provider and matching collector still accept the inventory.
- Remove app `etag`; set `app.systemData.lastModifiedAt = "not-a-timestamp"`. It becomes the accepted read version.
- Set app `etag = 17` and `systemData.lastModifiedAt = "not-a-timestamp"`. The malformed present ETag is silently bypassed.
- Set the active revision's `properties.replicas = 1e100`. The floating-point fallback accepts the nonnegative integral float and the cast saturates to `u64::MAX`; only its nonzero status survives. There is no representability check.

These are narrow validation/contract gaps, not evidence that omitted optional ARM metadata necessarily denotes a foreign resource. In particular, the local revision grammar explicitly says "`id` (when listed)" and "`type` (when listed)" (`providers:456-460`). That permissive grammar is weaker than the requested universal missing/malformed-field refusal and the PRD's accompanying wording.

**Minimal failing-test sketches, proposed only:**

```rust
refuses("missing child identifiers", |i| {
    let revision = i.revisions[0].as_object_mut().unwrap();
    revision.remove("id");
    revision.remove("type");
    i.replicas[0].as_object_mut().unwrap().remove("id");
});
refuses("malformed fallback version", |i| {
    i.app.as_object_mut().unwrap().remove("etag");
    i.app["systemData"] = json!({"lastModifiedAt": "not-a-timestamp"});
});
refuses("unrepresentable count", |i| {
    i.revisions[0]["properties"]["replicas"] = json!(1e100);
});
// Existing refuses() expects reader_evidence_unproven; these paths succeed.
```

**Recommendation/trade-off:** specify which response fields are mandatory and enforce that contract consistently. If omitted child metadata is intentionally supported, explicitly qualify the universal refusal claim rather than imply those echoes were verified. Validate the timestamp fallback's format, distinguish malformed from absent ETags, and reject replica counts outside the exact supported integer range. Timestamp format validation does not resolve N1.

## G1 - Fence separation and production construction remain closed

**Locations:** `providers:34-40,95-118,244-254,512-535,879-896,1010-1017`; `src\server\tenant_provisioning.rs:370-416`; `evidence:278-303`.

**Verified:** `ArmGet` exposes only identity resolution and GET. Its only current implementation is `Recorded` inside the test module. The only `ArmFleet` construction site is also inside that module; no production constructor/call site was found. The struct/trait definitions themselves are not test-only, so this is a statement about current composition, not a type-level prohibition on future wiring.

`FleetReadSource` is sealed. `ActuatorObservation::non_fence` yields only `NonFenceEvidence`; `ActuatorStopped::from_evidence` always refuses `actuator_fence_unproven`. The stopped-proof constructor remains `#[cfg(test)]`. Neither a `PlatformFleet` nor a collected fleet provides an alternate stopped-proof constructor in the reviewed paths.

**Executed regression:** `no_observation_is_accepted_as_a_fence` passed for each observation and their combination. A minimal failure oracle is to pass stopped/deleted/elapsed observations to `ActuatorStopped::from_evidence` and require that refusal; the existing test supplies it.

## Paging and other refusal behavior

**Verified static checks:** `providers:168-226,420-437` require 200 responses, cap bodies at 4 MiB, use recursive duplicate-key rejection, require the list array, follow advertised continuations, pin host/scheme/port/path/API version/filter, reject malformed or foreign continuations, and refuse if a continuation remains after 20 pages. Duplicate revision/replica names are rejected case-insensitively (`providers:307-315,382-387,407-413`). App/identity echoed IDs, identity mapping, bound digests and drift checks have explicit refusals (`providers:282-300,332-367,420-437`). `src\server\unique_json.rs:47-70` rejects nested duplicate object keys.

**Executed evidence:** the provider tests for successful continuation, missing/malformed reads, unbound continuations, page-limit exhaustion, duplicate inventory and foreign identities/IDs all passed. A fleet with a stale active template, foreign subject tenant, empty active inventory or differing serving replicas is rejected by collection in the existing tests, even where the low-level provider intentionally returns a parsed observation.

**Uncertainty:** these facts do not prove a silently truncated response complete if the service omits both items and `nextLink`; that cannot generally be distinguished from a complete response by this interface. The live pagination shape and API versions remain explicitly unqualified in the PRD. N2 gives a concrete contradiction the current code could detect but does not.

## G2 - Regression checks and qualifications

| Concern | Evidence and result |
|---|---|
| Reconcile seals twice | `failover_phase_two.rs:857-858` returns an existing terminal without advancing/persisting; new seals use the loaded journal ETag through `persist` (`459-486,878-890`). Concurrent reconcilers against one ETag cannot both commit a new transition. Exact-byte conflict/unknown readback can return the already-persisted result, not a second write. Existing round-trip and unknown-terminal-write recovery tests (`failover_phase_two_tests.rs:356-385,736-756`) passed. No introduced double-seal path found; a dedicated concurrent-reconcile test was not added. |
| Barrier changes authority content | `authority.rs:224-245,384-405` preserves the original raw bytes, including formatting, rather than reserializing the record. Its conditional PUT cannot overwrite an intervening write. On conflict/unknown, a changed current ETag may settle retirement; any different content then came from the competing writer, not this barrier. F1 barrier fault tests passed, including content equality. |
| Refusal changes journal | The added F2 check precedes terminal return and persistence; its fault tests compare unchanged journal bytes. FileREST entry-stale refusal precedes its journal mutations and requests. A failed reservation barrier occurs before persisting `Reserved`, so the operation stays `Accepted`. **However**, claim publication already occurred and its claim object remains; this is intentional retry state, not a claim that refusal is globally side-effect-free. |
| Refusal after an admitted action | Dispatch intentionally persists `Reconciling` before its final safety check (`failover_phase_two.rs:803-820`), and FileREST intentionally records `Uncertain` before a request (`seed\filerest.rs:263-266`). A later refusal can leave that prior state. These pre-existing uncertainty protocols must not be rolled back merely to make a refusal appear mutation-free. The mid-flight FileREST test explicitly verifies retained uncertainty. |
| Fence check after side effect | FileREST now checks the captured generation before each network send and in every installer journal mutation. Post-response checks/settlements are additional checks, not the first admission check. The unavoidable check-to-send/in-flight window remains documented, and no resource-side fence is inferred. |

**Additional regression oracles, proposed only:** hook two reconciles before the same terminal journal PUT and require at most one journal-generation advance; run a reservation barrier against valid noncanonical authority JSON and compare exact bytes; fault the reservation barrier and compare operation-journal bytes while separately checking that the claim remains. These strengthen coverage but were not represented as executed tests.

## Out-of-scope paths and conclusion

R1 (stored-journal rollback) and the remaining F3 paths (`seed::record_seed`, evidence `Binding`, and readers' materialization) were not re-reviewed. The commit-range diff does not modify their implementations: the changes are the provider addition, the phase-two changes/tests, the FileREST changes/tests and design notes. No source-level worsening of those deferred paths was identified from that diff; this is not a finding that they are fixed.

Accept F1, F2 and F3.1 within their documented offline boundaries. Before describing the fleet provider as rejecting every unproven response, address N1-N3 and add the focused negative tests. Preserve the lack of production wiring and the observation/fence distinction while qualifying the source freshness, pagination and service contracts.
