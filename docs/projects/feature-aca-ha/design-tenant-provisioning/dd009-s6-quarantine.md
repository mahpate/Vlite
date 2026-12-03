# DD-009 S6 core: quarantine-only classification

Implemented accepted design sections 3.2-3.7 as an **unwired, evidence-only unit module**.
This is not qualification of the production cleanup paths. Base:
`68a4d5fc7f5e21ea67273789f0145d7261c4a7ac`; accepted design:
`d9d5d267a023e79e24a48cfd35ef2eb04f02b682`,
`reports/52f7ff7a9af846419bee2f8dbdac9092/792e73826b40482cb7b64f51cb0f0bb1.md`.
No commit, push, branch switch, Azure call, database open or tenant-data operation was performed.

## Contract and trust boundary

`src/server/image_quarantine.rs` defines consumer-owned inventory, authority/dependency,
protection, process witness, atomic capacity reservation and durable record-store ports.
`inventory.rs` owns typed attempt/roster/metadata observations; `tests.rs` supplies in-memory
fakes. The only existing-source change is `mod image_quarantine;` in `src/server.rs`.
The module is compiled but has no production caller. Its non-test dead-code allowance
explicitly names **H-Integrator**.

An attempt includes profile/incarnation/scope/lineage/logical store-prefix, E, writer,
an opaque nonce accepting **exactly 16 bytes**, and replica/process-start/private-volume/
generated-child root identity. Prepared observations bind that exact key/root to the
observed revision/ETag, base set/digest/epoch/sequence and preparation receipt digest.
Duplicate keys/nonces/roots, inconsistent prepared bindings, unknown schema and incomplete
closed-roster coverage refuse. Metadata observations never manufacture a startup image.
Aliases, reparse points, untrusted parents and unattributed superseded files are explicit
Unknown evidence; there is no filesystem traversal in the module.

The inventory port must supply durable register-before-allocation intents, a closed operation
roster plus retained older attempts, immutable no-resume history, and exact private-volume
metadata reconciliation. These are **adapter obligations**, not claims that this module has
implemented an allocator, durable journal backend, filesystem scanner or fleet enumeration.
All digests/identifiers are logical non-secret identifiers; adapters must never supply
credentials or credential-bearing URLs. Strings are not substitutes for trusted port evidence.

Quarantine retains in place and preserves Unknown substatus. A no-resume identity cannot
become live on late claim readback, including the same E/writer with a different nonce.
Age is not used for safety. Current live claims remain protected. Unknown claims, actions,
owner observations, measurements or reference inventories remain explicitly unresolved.
Open-but-isolated owners may complete retention classification, but never eligibility;
pending upload/start/reader effects still block completion.

`would_be_eligible` requires a strictly retired epoch, quarantine, complete coherent
provenance/protections, no head **or base** reference, no reader/restore/operation/legal-hold/
baseline/manifest/segment/replacement protection, settled actions and closed local work.
Late uploads remain charged cleanup debt and invalidate eligibility without changing IDs,
tombstones, authority or reader selection. Each item reports exclusions, Unknown reasons,
allocated-byte evidence and debt. Every result and durable classification has
`destructive_effects = 0`; the ports expose no deletion, rename, chmod, database-open,
pin-release, claim, publication or cloud-data-mutation method.

The dependency vector includes authority ETag, roster/pin/upload/process/lifecycle/capacity
revisions, operation binding and evidence digests. Trusted adapters must validate coherent
coverage and current full ownership on **each** read, not return cached revision labels.
Dependencies are revalidated before persistence and after exact readback. An opaque
`QuarantineReceipt` is created only for complete classification, matching read-back content/
digest and a nonzero durable revision. A lost append response is recoverable only by exact
durable readback; mismatched/unreadable content remains `PendingClassification`.
Receipt content binds the complete lifecycle owner/fence/reservation generation, transfer,
fresh successor attempt/head, explicit S4 handoff or valid no-reader proof, roster/evidence
boundary, retained classifications, capacity profile/sample and quarantine-only mode.
The SHA-256 content encoding is internal v1 (fixed-order Rust Debug encoding with escaped
strings and no unordered maps); changing the types requires a new encoding version.
S5 must independently resolve/journal the trusted receipt and revalidate ownership at seal.

Capacity admission checks `U + R + P + H <= C`, available allocated blocks/free reserve,
and inodes using checked arithmetic. Every quantity is supplied explicitly; no default
writer size, zero-on-error usage or inferred volume disposal exists. All supplied retained,
unknown and eligible allocated bytes remain charged; classification checks the total against
the volume sample. P is additional high-water use, not a second steady-state copy.
Reservation is an exact-sample atomic port operation before allocation/download, with its
returned identity/revision/peak checked. Classification does not reserve or release capacity.
Measured profiles must already be approved/current for the platform/volume by the adapter;
unit fixtures are not measurements. Unknown reservations stay in R until separately settled.

## Failing-first tests

All names below have prefix `server::image_quarantine::tests::`.
Each first ran RED against deliberately unsafe stubs (empty coverage, nonzero destructive
counter, permissive inventory/nonce parsing and capacity admission), then GREEN.

| ID | Test | Principal unit evidence |
|---|---|---|
| T1 | `dd009_s6_inventory_distinguishes_same_epoch_attempts` | Distinct same-E nonces; duplicate nonce/root; lineage/store/base mismatch; nonce widths 0/15/17/32 refused. |
| T2 | `dd009_s6_allocation_crash_has_no_untracked_attempt` | Registered/created/manifest/prepared/claimed interruption models; missing and unexpected roots withhold completion. |
| T3 | `dd009_s6_age_is_not_abandonment` | Old live and unknown-owner attempts retained; recent positive preparation failure quarantined. |
| T4 | `dd009_s6_unknown_authority_or_inventory_fails_closed` | 18 individual failures: authority, roster, pins, process, uploads, schema, coverage, sealing, measurement, allocation, pending effects, prepared evidence, history, intent, lineage and dependency evidence. |
| T5 | `dd009_s6_head_base_and_every_pin_protect` | Head/base independently, plus all nine protection kinds independently. |
| T6 | `dd009_s6_same_epoch_loser_is_not_eligible` | Same-E loser quarantined/ineligible; same E/writer but different nonce is not the live claim. |
| T7 | `dd009_s6_unknown_claim_never_reclaims_or_reopens` | Unknown claim blocks completion; Applied/Relinquished/Lost readbacks never revive no-resume identity. |
| T8 | `dd009_s6_eligibility_is_read_only` | Positive evidence, unchanged inventory/history/bytes, persisted exact lifecycle receipt, zero effects; destructive APIs absent by construction. |
| T9 | `dd009_s6_late_upload_is_debt_not_resurrection` | Additional bytes charged; debt/ineligibility; unchanged retirement and selection observations. |
| T10 | `dd009_s6_path_alias_and_superseded_files_are_unknown` | Four supplied unsafe provenance classes explicitly refused without IO. |
| T11 | `dd009_s6_capacity_charges_retained_and_inflight` | Exact boundary, excess U/R, overflow, blocks/inodes, missing/mismatched profile/volume; two barrier-synchronized threads obtain exactly one atomic reservation. |
| T12 | `dd009_s6_receipt_waits_for_durable_coverage` | 12 write/read/content/reader/action/roster/ownership/capacity failure variants; pre- and post-write dependency changes; valid no-reader and lost-response readback cases. |
| T13 | `dd009_s6_open_owner_blocks_eligibility_not_isolation` | Isolated open owner completes safe retention but not eligibility; unresolved upload/action prevents receipt. |

### Executed RED and GREEN output

Initial command:

```text
cargo test --locked --features server --lib dd009_s6_ --no-fail-fast
running 13 tests
test result: FAILED. 0 passed; 13 failed; 0 ignored; 0 measured; 2980 filtered out; finished in 0.00s
error: test failed, to rerun pass `--lib`
error: 1 target failed:
    `--lib`
```

Real initial failure excerpts (not synthesized expected output):

```text
thread 'server::image_quarantine::tests::dd009_s6_unknown_authority_or_inventory_fails_closed' (300) panicked at src\server\image_quarantine\tests.rs:217:5:
Assessment { items: [], completion: PendingClassification([]), destructive_effects: 1 }

thread 'server::image_quarantine::tests::dd009_s6_capacity_charges_retained_and_inflight' (22104) panicked at src\server\image_quarantine\tests.rs:462:9:
assertion failed: reserve(&fake, &context().profile, "volume", peak.clone()).is_err()

thread 'server::image_quarantine::tests::dd009_s6_inventory_distinguishes_same_epoch_attempts' (30504) panicked at src\server\image_quarantine\tests.rs:243:5:
assertion `left == right` failed
  left: 0
 right: 2
```

T3/T5/T6/T8/T9/T13 initially also failed on indexing the stub's empty item list;
T2/T7/T10/T12 failed on the explicit empty-Pending/nonzero-effects assertion.
The same Cargo selector then produced:

```text
running 13 tests
test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 2980 filtered out; finished in 0.00s
```

Strengthening T1 to reject a nonempty mismatched base, and T6 to distinguish a same-writer
different-nonce live claim, produced a second real RED in the isolated unit harness:

```text
assertion failed: validate(r, &context(), "operation").is_err()
assertion `left == right` failed
  left: Live
 right: Unknown
test result: FAILED. 11 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

Both passed after binding prepared observations and current claims to their full typed keys.
The expanded unit suite (including concurrent reservation and all evidence/readback cases)
then passed **13/13**, with **0 failed, 0 ignored, 0 measured, 0 filtered**.

## Executed mutation evidence

Eight independent mutants were compiled, not merely inspected. Each changes only the
indicated source expression in an in-memory copy; no mutant replaces the final source.
Each runs all 13 real tests with selector `dd009_s6_`, exits **101**, and reports
**12 passed; 1 failed; 0 ignored; 0 measured; 0 filtered**.
This is unit mutation evidence, not proof about existing production cleanup entrypoints.

| Mutation | Exact source replacement | Design "Mutation killed" | Killing test |
|---|---|---|---|
| M1 | `attempt.key.epoch >= authority.epoch` to `attempt.key.epoch > authority.epoch` | Allow `artifact.E <= current.E`. | T6 |
| M2 | Prefix base-reference conditional with `false &&`. | Protect head only / ignore old base. | T5 |
| M3 | Prefix set-protection conditional with `false &&`. | Ignore pin/protection kind. | T5 |
| M4 | In capacity total only, `.used` to `.reserved`. | Count only non-retained bytes / subtract retained U. | T11 |
| M5 | `persisted.classification != *record` to `false`. | Success after best-effort/mismatched readback. | T12 |
| M6 | Prefix owner-not-closed conditional with `false &&`. | Infer handles closed from higher E. | T13 |
| M7 | Prefix late-upload exclusion conditional with `false &&`. | Revive an old ID's eligibility after late bytes. | T9 |
| M8 | Prefix provenance-refusal conditional with `false &&`. | Trust filename/path alone / follow alias. | T10 |

M1/M2/M3/M6/M7 failed `assertion failed: !result.items[0].would_be_eligible`;
M4 failed the capacity refusal assertion shown above. M5 and M8 failed the
`PendingClassification` assertion because an unsafe complete receipt was returned.
Final mutant hashes and validation results are recorded below.

Final-candidate mutant SHA-256 hashes (UTF-8 module source, before native path substitution):

| Mutation | SHA-256 |
|---|---|
| M1 | `5D3040237D03A1EE3B17A9EC2E361A5249DA6F0FF3CFEE479B3F5C57F9DB2AF1` |
| M2 | `5895D4C9AC0D30416B2066EF352B33F9038AAF3FB852D88EA3D28B2E5CB7279B` |
| M3 | `16488B580B714ACDB6E769591C2850D04AEFE78AF15A2AF4E7B62DA714738AAD` |
| M4 | `1C0B128268E37212C5650B0B3361A1A6B6115DCC66AC65BCB7099F704F9129CD` |
| M5 | `3B4BF4FB6A36673AFD62952B4DB2A1EDCD05EEF25BCC81FC4E23FBF6A8FE3802` |
| M6 | `5519B0B6FA044D2C722572559B2284982CA2996AF20A77361B4F16FDA5EDBD0B` |
| M7 | `C6C389F99F01D526EACD6DEE1721A7A394CD6C37F373B7ECC4231B818CF64C5E` |
| M8 | `18D273DCA122D3D0222DB4FA237FF81E355864C4F027F8E464155A40E4DA8063` |

```text
MUTATIONS: 8 compiled; 8 killed; 0 survived
test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

The final line is the unmutated baseline rerun immediately after all eight mutants.

### Reproducing the isolated harness

To avoid recompiling the entire library for each one-line mutant, the executed harness
reads the actual module source into `$body`, applies exactly one replacement above,
and computes SHA-256 over that UTF-8 module string **before** path substitution.
It substitutes only child-module resolution with absolute native paths, preserving the
actual `inventory.rs` and `tests.rs`. It then pipes this wrapper to the installed Rust
compiler (no separate copy of the tests or dependencies):

```powershell
$sha = (Get-ChildItem target\debug\deps\libsha2-*.rlib | Select-Object -First 1).FullName
$body = Get-Content src\server\image_quarantine.rs -Raw
# For a mutant, apply its table replacement to $body here; never write it to the checkout.
foreach ($m in @('inventory', 'tests')) {
    $p = (Resolve-Path "src\server\image_quarantine\$m.rs").Path
    $body = $body.Replace("mod $m;", "#[path = r`"$p`"] mod $m;")
}
"mod server { mod image_quarantine {`n$body`n} }" |
    rustc --edition 2024 --test - -L dependency=target\debug\deps --extern "sha2=$sha" -o target\dd009-s6-unit.exe
& .\target\dd009-s6-unit.exe dd009_s6_
```

An initial direct `#[path]` wrapper failed child-module resolution (no tests executed);
the explicit child paths above fixed it. Compile failures are not counted as mutation kills.

## Validation and final source evidence

Environment: Windows, `rustc 1.99.1 (58cf8f9c3 2026-10-13)`,
`cargo 1.99.1 (5f94df478 2026-08-27)`.
`cargo fetch --locked` completed successfully (transient registry TLS retries recovered).
No dependency manifests or lockfiles changed.

The first strict Clippy run found one new `large_enum_variant` error (reported for lib and
lib-test), fixed by boxing the opaque receipt's stored record rather than suppressing lint.
The repeated strict run passed with **0 warnings and 0 errors** for all requested targets/
features/workspace members.

All requested checks ran against the final source candidate, in this order:

| Command | Exit | Exact result/count |
|---|---|---|
| `cargo fmt --check` | 0 | 0 formatting differences. |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | 0 | 0 warnings; 0 errors; finished in 33.10s. |
| `cargo test --locked --features server --lib --no-fail-fast` | 0 | 2993 tests: **2983 passed, 0 failed, 10 ignored, 0 measured, 0 filtered**, finished in 85.81s. |

```text
Finished `dev` profile [unoptimized + debuginfo] target(s) in 33.10s
Finished `test` profile [unoptimized + debuginfo] target(s) in 1m 36s
running 2993 tests
test result: ok. 2983 passed; 0 failed; 10 ignored; 0 measured; 0 filtered out; finished in 85.81s
```

All 13 S6 tests are among those 2983 passes. No requested validation command was blocked
or omitted. `git diff --check` passed; only the five permitted paths changed, and the
existing server file has exactly one added line. The four named isolated-harness executable/
PDB artifacts were removed after the final runs. No unrelated worktree change was reverted.

Final source SHA-256 (native file bytes; uncommitted candidate identified by base plus hashes):

| File | SHA-256 |
|---|---|
| `src/server/image_quarantine.rs` | `5D42472023846D5D1EFE6BA76EFFE1135057160D0335A08955EB548AAA736CC0` |
| `src/server/image_quarantine/inventory.rs` | `77E4FFDA0B748CF414F7CDD3FB1D3701CD0752A9597BBA547BC907DD7D0D5547` |
| `src/server/image_quarantine/tests.rs` | `9D7A8D723E2226841FDAFB5BB051BAC5E4D4CB3C23609945C9BF0C409A175BBB` |

## Change requests / integration handoffs

| Handoff | Required owner change request |
|---|---|
| **H-S2 AttemptInventoryPort** | Adapt frozen S2 keys/prepared receipts to these typed observations; journal intents before any allocation/start, close roster barriers, enforce fresh 128-bit nonces and permanent no-resume identity, bind approved private-volume/process witnesses, and prevent retained roots entering TempDir/restore janitors. Do not reconstruct PreparedImage from this inventory. |
| **H-S3 QuarantineOnlyArchiveBoundary** | Expose complete exact set/object/upload and every protection inventory. Gate all new-profile scheduled/admin/recovery/retention/staging/destructive branches, preserving legacy behavior. Keep storage admission separate from unarchived-write admission. |
| **H-S4 ReaderReferenceClosure** | Supply exact successor reader handoff or validated explicit no-reader proof, and complete current/replacement reader, manifest and segment protections; bind them to lineage/epoch/claim. S6 never releases pins. |
| **H-S5 ClassificationBeforeSeal** | Persist Pending outcomes and hold the exact lifecycle slot until trusted S4/S6 receipt readback. Resolve full fenced operation/reservation identity, revalidate dependencies/ownership, journal receipt then seal terminal history before exact-generation release CAS. Replay only exact sealed history; never release successor ownership from a stale receipt. |
| **H-S6 CoreContractAcceptance** | Freeze the v1 typed observation/record encoding and trusted adapter obligations with S2/S5/S8 before production adoption. Add adapter-specific crash/readback evidence without adding destructive capabilities or treating unit proofs as cleanup authorization. |
| **H-Integrator ProfileAndModuleWiring** | Implement trusted ports/durable immutable record backend and explicit Unknown translation; connect production call sites, strict profile acceptance and logical non-secret bindings. Wire atomic pre-download capacity admission and current measured-profile rejection. Add shared schemas, cleanup-entrypoint gating and actual deployment/template changes. The single module declaration here is not runtime wiring. |
| **H-S7 ProcessEvidence** | Execute integrated real-process paused/open-handle, same-E, crash-point, inaccessible-volume and successor-isolation tests. Unit enum witnesses and supplied alias observations do not qualify filesystem/process isolation. |
| **H-S8 QualificationManifest** | Qualify integrated binaries, actual allocation profiles, register-before-work crash ordering, durable backend faults, receipt/ownership replay and all zero-delete entrypoints. Collect config/profile digests, exact attempt/set/tombstone inventory and byte/reservation timelines; carry this RED/GREEN/mutant evidence forward without calling it a live qualification campaign. |

The production wiring plan for these handoffs is [the S6 wiring plan](dd009-s6-wiring.md), a verbatim copy of pool report `1a63162b` on base `354a7bb4`. Coordinator decision 24 in [the design PRD](design-tenant-provisioning.prd.md) settles its section 7 questions.

## Not done

**No production wiring, cleanup-entrypoint gating, or template changes.** No production
port adapters, allocator/janitor changes, lifecycle release/seal integration, filesystem
scanning, real handle/process proof, archive mutation, dependency addition, Azure
deployment, S7 process campaign or S8 measurement/qualification campaign. Existing
cleanup behavior is unchanged; this isolated module does not make the running service
quarantine-only. Those integration checks cannot run meaningfully before their handoffs
land. The repository's ignored tests are not claimed as executed.

## Independent review follow-up

Added four focused regressions without changing production code. N1 accepts a prepared
base at the attempt's epoch and still refuses epoch + 1 with
`Invalid("prepared identity or base binding")`: the source rejects only future bases,
and S2 interface section 4 gives each epoch nonce-keyed attempts; no strictly older-base
requirement was found in the reviewed contract. N4 first proves a one-byte digest-only
readback mismatch with identical content and revision 1, then requires `seal` to return
`Unknown::Persistence`, not a receipt. N5 supplies a keyed witness (retired attempt open
but isolated, successor closed), checks `OwnerNotClosed` and ineligibility, and checks
the exact requested key. N7 separates free reserve 11 / overhead 10 (41 required free
bytes, 40 available) from the mirrored values, and refuses overflow in total bytes,
required free bytes and inodes before any reservation.

Candidate: base `24200a3bf43a8d0db56db1dec6763131ec5387c9` plus the uncommitted tests;
native test-file SHA-256:
`75E5D93BC63F3415F7A1005AAF042B2CF7CD218106BBF5F55FB9A6A6C7344B59`.
Each mutant used its own external `git clone --shared`, detached at that base with the
final tests overlaid, its own `CARGO_TARGET_DIR`, and `cargo clean -p vlite` before the
single production-expression edit and the full quarantine selector. A clone detached
at a new final commit was **NOT EXECUTED** because this task prohibits commits.

| Fault | Failing test (prefix `server::image_quarantine::tests::`) | Result |
|---|---|---|
| N1: `binding.base_epoch > attempt.key.epoch` to `>=` | `dd009_s6_prepared_base_accepts_same_epoch_but_not_future_epoch` | Exit 101; 16 passed, 1 failed. |
| N4: `persisted.digest != digest` to `false` | `dd009_s6_seal_refuses_digest_only_readback_mismatch` | Exit 101; 16 passed, 1 failed. |
| N5: witness key `attempt.key` to `lifecycle.successor` | `dd009_s6_owner_witness_uses_retired_attempt_key_not_successor` | Exit 101; 16 passed, 1 failed. |
| N7: `checked_add(sample.free_reserve)` to `checked_add(sample.overhead)` | `dd009_s6_capacity_distinguishes_free_reserve_from_overhead_and_checks_overflow` | Exit 101; 16 passed, 1 failed. |

| Requested check | Result |
|---|---|
| `cargo fmt --all -- --check` | PASS, exit 0 after correcting one wrapping difference. |
| `cargo test --locked --features server --lib -- image_quarantine` | PASS, exit 0: 17 passed, 0 failed, 3013 filtered out. This checkout has 13 existing quarantine tests, not the brief's stated 59; four were added. |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS, exit 0. |
| Four isolated mutant runs of the quarantine command | All compiled and were killed by their respective new test, as above. |
| `cargo test --locked --features server --lib --no-fail-fast` | PASS, exit 0: 3020 passed, 0 failed, 10 ignored, 0 filtered out. |

## Slice A

Base `354a7bb4`; implements coordinator decision 24 and slice A of the S6 wiring
report at `1a63162b`. This section supersedes the earlier unwired-backend/type
handoffs above, **not** their production-qualification limitations. No production
caller, image deletion/rename capability, dependency, commit or push was added.
Classification and assessment still report `destructive_effects = 0`.

### Frozen adapter contract

Historical `Attempt`/`PreparedBinding` remain the v1 observation shape, for exact
history replay. New producers use roster schema 2 and `RegisteredAttempt` schema 2.
Its `ProvisionalKey` contains context, E, the 16-byte nonce and the exact root.
`AttemptEvidence` is the versioned roster's sum type:
`PreparationFailed`, `ClaimNotStarted`, `ClaimOutcomeUnknown`, `Prepared`, `Claimed`.
Only the latter two contain `RestoreBinding`; only `Claimed` contains a confirmed
writer. The restore binding is nested under the registered key/root, not a
manufactured full writer key. Early failure/not-started retention requires
nonempty settled-no-work evidence, settled effects, permanent no-resume history,
terminal disposition and the usual coherent inventory/process/protection/capacity
evidence. Unknown claim outcome always withholds completion and cannot be live.
The v1 pending-claim/live bug is also fixed.

`ProcessWitness::provisional_owner` observes the registered provisional identity,
not the successor or an invented writer; its default is explicit Missing evidence.
`Item.provisional` retains that identity in the classification even without a
confirmed writer. `Item.key` is absent until a confirmed claim exists. A no-resume
attempt cannot be revived by later confirmed claim evidence.

`Context.incarnation` is **exactly authority installation_id**, including exact
string matching. Scope and lineage are independent fields. Recreating a tenant
with a new lineage creates a different context and a different ledger head even
when installation_id is unchanged. Adapters must project these fields from one
validated authority observation; E, process-start and lifecycle fence are not
installation identities.

`Context.writer_profile` and `CapacitySample.writer_profile` are separate from
`MeasurementProfile { measurement_profile_id, capacity_profile_digest }`.
Schema 2 requires that measurement binding, including empty rosters; classification
and `reserve(port, &Context, volume, peak)` compare it exactly with the sample
before accepting evidence/reserving capacity. Adapters still owe approval,
platform/volume/build/lifetime validation of the measured manifest. Test fixture
strings and numbers are test-only, never an approved measurement or production
fallback. There is no production capacity adapter in this slice.

Unchanged schema-1 records retain their original Rust Debug SHA-256 byte encoding.
The explicit Context/CapacitySample/Item Debug implementations preserve the old
field names/order and omit absent amended fields. The owned mode string has the
same Debug bytes as the former static string. Amended classifications use
`dd009-s6-v2:`.

Attempt evidence encodings:
- Slice E ruling D7 makes `PreparedBinding` and `RestoreBinding` carry the
  authority's exact native revision, 32 lowercase hex, compared by equality
  only.
- The item evidence digests hash the attempts' Debug text, which carries that
  field. So attempt evidence uses `attempt-v3:` (unmeasured) and `attempt-v4:`
  (measured, and every registered attempt). Before D7 these were `attempt-v1:`
  and `attempt-v2:`, with a numeric revision.
- Records persisted under the old labels still verify. The record digest
  covers each item's evidence digest as bytes, never an attempt type.
- `golden_v1` was pinned at the pre-amendment digest
  `a7e5041dccad3d36daf25a20d603340b58cb8f31c8e92ad189f7118a49d9758b`. That
  history cannot be reproduced now that the numeric revision is gone, so it
  and the v2 goldens are re-pinned under the new encodings. `golden_v1` now
  pins `dece3a950ac16aba93b1e6d01731ba3d7a8c69dd804f67b788e5fa16fe0135fa`.

The v2 golden/replay tests pin all five sum variants (including the Pending-only
unknown-claim evidence) and replay every complete variant through the backend.
Debug text is hashed, **never deserialized**.

### Durable backend and remaining boundary obligations

`records::ObjectRecordStore::new(store, authority_prefix, context, ownership)`
implements `DurableRecordStore` using the existing coordination `ObjectStore`.
The prefix must be nonempty and slash-terminated; all objects are below
`{authority_prefix}image-quarantine/v1/`. Payloads and commits are immutable,
SHA-256-addressed JSON DTOs; every structure rejects unknown fields. Incomplete
Unknown evidence is not deserializable as a complete record.

The head is scoped by installation/scope/lineage/logical-store identity. Each
immutable commit carries generation, prior_commit, record_digest, payload_digest,
operation, fence, reservation_generation and round. Payload and commit are
create-only. Head publication uses `Cond::Create`, then exact-ETag `Cond::Match`.
One head publication exposes the entire classification and all no-resume
dispositions together. Neither uncommitted payloads nor orphan commit objects
are receipts, and they are retained rather than swept.

`RecordOwnership::check(&Lifecycle)` must validate the current **full** operation,
owner, fence, reservation generation and round on each invocation. The backend
invokes it before writing and immediately before head CAS, rejects regressing
ledger ownership and cannot replace an acknowledged no-resume disposition with
Live. This is a trusted adapter obligation, not a claim that two independent
coordination objects form a multi-object transaction. The future coordinator
must preserve lifecycle ownership across publication and still perform the
core's dependency revalidation before/after persistence.

`read_back` traverses only the committed head and its complete immutable chain.
It verifies every object hash, DTO version, record digest, identity/commit
bindings, positive consecutive generation and prior linkage, including older
records when resolving a newer one. Revision is the commit generation, never an
ETag-derived counter. A lost head-CAS acknowledgement succeeds only after that
exact commit/content is found in the verified chain; conflict is Changed and an
unapplied/uncertain append stays Persistence. Existing addressed objects must
match the exact intended bytes. `no_resume(&ProvisionalKey)` resolves historical
quarantine through that same chain, even if a newer classification omits the item.

Every stored object/read is capped at **1 MiB**; a larger classification is
Persistence before publication. **Chunking is deferred**: no truncated success
or partial descriptor/chunk readback is supported. A hash-consistent unsupported
descriptor referring to a missing chunk is explicitly refused. Full-chain replay
is additionally bounded to 4096 commits and refuses rather than truncating or
pruning history; checkpointing/scaling and profile migration remain integration
work. The backend requires exact configured context throughout the chain.

### Executed failing-first evidence

Before fixing current-claim classification:

```text
cargo test --locked --features server --lib -- image_quarantine::contract_tests
unresolved_claim_never_becomes_live ... FAILED
assertion `left != right` failed
  left: Live
 right: Live
test result: FAILED. 0 passed; 1 failed; 3134 filtered out
```

The compiling initial backend scaffold acknowledged append without storing data.
The first backend regression run produced:

```text
ledger_membership_and_missing_or_corrupt_content ... FAILED
stale_owner_wrong_digest_and_size_refused ... FAILED
durable_append_restart_and_lost_ack ... FAILED
append_history_is_monotonic_and_binds_fence_round ... FAILED
test result: FAILED. 2 passed; 4 failed; 3134 filtered out
```

The stale-owner failure was `left: Ok(())`, `right: Err(Changed)`; durable replay
failed with `Err(Persistence)` instead of an acknowledged record. The later
empty amended-roster measurement regression first failed against the candidate
in the isolated actual-source harness: **33 passed, 1 failed**, with
`validate(...).is_err()` false. Moving the required measurement check to roster
validation fixed that gap. Golden constants were captured separately; a
placeholder golden mismatch is not counted as a behavioral RED.

Acceptance coverage is in `contract_tests.rs`, with the existing exact-content
and digest-only seal regressions retained in `tests.rs`:

| Slice A case | Executed test |
|---|---|
| Lost applied/unapplied append, create conflict, restart replay | `durable_append_restart_and_lost_ack` |
| Lost applied/unapplied exact-ETag append, CAS conflict, owner superseded between writes and CAS | `match_append_faults_and_stale_owner_before_commit` |
| Uncommitted blob/commit, missing payload, wrong content, zero/corrupt commit, corrupt prior link | `ledger_membership_and_missing_or_corrupt_content` |
| Existing same-address/wrong-content blob | `existing_payload_must_match_exact_content` |
| Digest-only mismatch; content mismatch | `dd009_s6_seal_refuses_digest_only_readback_mismatch`; `dd009_s6_receipt_waits_for_durable_coverage` |
| Zero readback revision | `zero_revision_is_not_a_receipt` |
| Missing chunk / unsupported descriptor | `unsupported_descriptor_with_missing_chunk_never_resolves` |
| Missing older ledger commit; omitted old no-resume remains effective | `corrupt_prior_and_omitted_no_resume_history_are_not_forgotten` |
| Stale owner, wrong supplied digest, greater-than-1-MiB record | `stale_owner_wrong_digest_and_size_refused` |
| Monotonic no-resume, positive generations, fence/round digest binding | `append_history_is_monotonic_and_binds_fence_round` |
| Truthful intent-only/restore-failed attempts and missing settled-no-work refusal | `truthful_early_failure_and_intent_only_evidence` |
| Unknown/unstarted/prepared cannot become live; confirmed claim can | `unresolved_claim_never_becomes_live`; `amended_claim_states_never_invent_confirmed_writer` |
| Exact installation, independent recreated lineage, profile ID/digest binding | `exact_installation_lineage_and_measurement_binding`; `recreated_tenant_cannot_resolve_prior_lineage`; `capacity_reservation_binds_measurement_before_allocation`; `amended_roster_requires_measurement_even_without_registered_attempts` |
| v1 golden; all amended sum shapes and durable JSON replay | `golden_v1`; `golden_v2_and_json_restart_replay`; `golden_v2_all_attempt_shapes_replay` |

### Executed slice A mutants

Each mutant used its own source copy **outside the checkout**, with unchanged
tests, actual S6 modules, the existing coordination trait/error declarations and
Cargo-built sha2/serde/serde_json libraries. The isolated `rustc --test` harness
avoids rebuilding the unrelated server for each mutation. All seven compiled,
exited 101 on behavioral assertions, and were killed; **zero survived**.

| Mutant | Exact change | Killing evidence | Final pass/fail |
|---|---|---|---|
| M1: accept any existing blob | Disable immutable-create reconciliation's exact-byte mismatch check. | `existing_payload_must_match_exact_content` | 35 / 1 |
| M2: skip ledger membership | Let read_back resolve an orphan immutable commit when the head has no committed chain. | Lost-unapplied append, head-removal and superseded-owner tests | 33 / 3 |
| M3: skip digest/content comparison | Remove both readback digest and full-classification comparisons in seal. | Digest-only and content-mismatch seal tests | 34 / 2 |
| M4: accept revision 0 | Remove seal's zero-revision refusal. | `zero_revision_is_not_a_receipt` | 35 / 1 |
| M5: overwrite no-resume | Disable the historical quarantined-item filter in no-resume transition validation. | `append_history_is_monotonic_and_binds_fence_round` | 35 / 1 |
| M6: fabricate successful restore | Replace failed-preparation evidence with a synthetic successful RestoreBinding before classification. | Settled-no-work refusal and all-shapes golden | 34 / 2 |
| M7: omit fence/round | Normalize lifecycle fence to 0 and round to empty before hashing. | Both version goldens, all-shapes replay and explicit fence/round binding | 31 / 5 |

### Final requested checks

| Command | Result |
|---|---|
| `cargo fmt --check` | PASS, exit 0. |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS, exit 0, no warnings/errors. |
| `cargo test --locked --features server --lib -- image_quarantine` | PASS, exit 0: 36 passed, 0 failed, 3117 filtered out. |
| `cargo test --locked --features server --lib --no-fail-fast` | PASS, exit 0: 3143 passed, 0 failed, 10 ignored, 0 filtered out; 88.08 seconds. |
| Final isolated unmutated actual-source harness | PASS: 36 passed, 0 failed, no ignored/filtered tests. |

No requested command was blocked or omitted. The repository's 10 ignored tests
were not executed. Only the six slice-A-owned paths are changed; no branch
switch, commit or push was performed. Mutation executables are disposable local
artifacts, not repository changes.

These are unit/backend protocol results, not Azure durability, production wiring,
Linux root/handle evidence, approved capacity measurements, S7 or S8 qualification.
