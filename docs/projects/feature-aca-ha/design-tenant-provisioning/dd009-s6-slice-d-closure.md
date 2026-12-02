# DD-009 S6 slice D / CR-S4-1 K3: reader reference closure

## Boundary and protocol

This is the pure H-S4 protocol against fake ports, not production reader or
suffix wiring. It implements decision 24(k-l), decision 26, S4 CR1 section 4
steps 4, 5 and 9-11, and S6 wiring section 5.1 steps 4-6. No collector,
destructive helper, reader follower, route publisher or lifecycle caller changes.

`reader_apply::closure` is server-visible. `begin(port, sets, verified, expected)`
captures a versioned closed `Plan`: exact operation/lifecycle generation,
E/W/32-hex nonce, binding generation, K2b enrollment object name/digest/ETag,
desired configuration digest/count, old and replacement reader rosters, selected
heads, in-flight work identities and their reader/head references, restore
inventory, current/replacement closures, writer-root identities and intended route.
Every old reader/work head must have a current closure; every successor head
must have a replacement closure. Replacement protection includes both the
verified first-head anchor and the live authority head. The authority's frozen
base must also be present in the protected current closure.

Each closure names the full head (not just sequence), manifest, baseline/bundle
and segment objects, and optional immutable index. Structural checks require
manifest/index digest agreement and nonempty segment membership. The trusted
archive port must reconstruct the complete membership from authenticated
manifests/indexes and verify each immutable object, not echo the requested DTO.
Exact fresh equality catches omitted objects, including nonempty partial lists.

Raw reader-pin names are enumerated and individually bounded-decoded as the
existing strict `cloud_backup::Pin` DTO, with name/ID/ETag/content bindings.
Malformed, missing, unreadable, mismatched and duplicate objects refuse closure;
there is no use of the lossy `reader_pins()` helper. Names are listed again, and
the enclosing closed revision is checked around reads. Every inventoried pin
requires a protected current set closure. Production inventory must additionally
include operation/restore/record pins and all selected/in-flight references.

Before returning permission to replace routing, `begin` creates and reads back
parent-held protections for both closures, reason `lifecycle:<operation>`, then
persists/reads back a Prepared checkpoint. It does not publish routing.
`ParentHeld::finish` reads back every successor's E/W/nonce/binding generation
and exact head, then route generation/digest/membership, then positively drains
the closed old selection/response roster. It persists Drained before releasing
old parent-held references. Every release is preceded by fresh source,
successor/route/drain and replacement-protection checks and followed by release
readback. Replacement holds remain. Errors and Drop never unpin anything.
Original reader-owned pins are never released by this protocol.

The no-reader branch is a typed `NoReaderProof` tied to desired configuration
digest and closed inventory revision. It additionally requires no old readers,
successors, in-flight work, pending restores or raw pins; desired zero alone
cannot produce it. It follows the same authenticated claim and route protocol.

Slot separation uses volume-lifetime and handle-resolved ancestor directory
identities, not lexical path strings. Equality, descendant, ancestor and aliases
to a writer image root all refuse. The production resolver must supply authentic
identities across symlinks/junctions/reparse points; callers cannot use path
spellings as these identities.

## Receipt, journal and re-resolution

`ReaderReferenceClosureReceipt` is bounded to 1 MiB and strict-decodes all nested
DTOs (including unknown/missing/duplicate-field rejection). It binds the entire
plan, both rosters/closures, raw pin object content/ETags, held references, serving
readback, route generation/digest and drain proof. Prepared/Drained checkpoints
cannot decode as Closed receipts. No-reader and handoff records share the
envelope but carry distinct typed proof kinds.

Slice A's `image_quarantine/records.rs::ObjectRecordStore` is intentionally not
reused as a fake generic journal: its payload/validation/CAS ledger accepts
`Classification` only, couples no-resume dispositions to that classification,
and requires its own lifecycle/context. Encoding a reader closure as a
classification would misrepresent those invariants. `ClosurePort::journal` /
`read_journal` is the narrow integration seam: create-only, exact fenced binding,
immutable bytes keyed by SHA-256, exact readback, retained unknown outcomes.
An adapter must provide a durable discoverable operation/phase index and settle
lost acknowledgements by exact historical readback, not last-writer-wins.

`reresolve(port, sets, verified, expected_binding, digest)` is the only constructor
of the opaque `ResolvedClosure`; fields are private and accessors are `digest()`
and `kind()`. The JSON digest is necessary but never sufficient. Resolution
strict-decodes a Closed receipt, compares the complete expected lifecycle binding,
re-reads the closed plan and all pin objects/closures, calls
`VerifiedEnrollment::reverify`, reads the exact K2b `enrollment.json` bytes/ETag
and authenticates its fields against the retained `EnrollmentBinding`, and
rechecks serving readers, route, drain, released old and retained replacement
holds. It repeats source checks before returning. Any drift refuses.

K2b's materialization operation may be a child of the parent lifecycle operation;
the record's nonempty child operation is bound by the expected enrollment object
digest, not incorrectly equated to the parent operation. The production parent
must resolve the exact approved child materialization to choose that object.

## S5 / S6 E handoff

1. Retain the exact lifecycle owner, generation, fence and reservation. Build a
   trusted closed `Plan` and expected `Binding` from that owner and K2b record;
   never copy identity from an unverified closure receipt.
2. Obtain K1 `VerifiedEnrollment`; call `begin` before any reader route change.
   Publish/read back successor routing only after it succeeds. Then call
   `finish`; any error stays Pending with ownership and all remaining protections.
3. Before classification and again immediately before terminal seal, independently
   call `reresolve` with the current exact expected lifecycle binding and enrollment.
   Map `resolved.kind()` to `Lifecycle.reader = Handoff(resolved.digest())` or
   `NoReadersRequired(resolved.digest())` only after successful resolution. Resolve
   the quarantine receipt separately; do not treat a string or transfer receipt
   as reader completion.
4. Preserve replacement and all other current protections through classification,
   classification readback, terminal seal/readback and exact-generation release.
   S6 classification does not acquire a pin-release capability.

## Executed evidence

- Disk precheck: 82.52 GiB free; no dependency downloads, external network or
  Azure operations. Cargo was kept offline throughout.
- Compiling refusal scaffold: **RED 0 passed / 8 failed**, each requested named
  case failed behaviorally on `Invalid("RED scaffold")`, not a compile failure.
- Implemented protocol: **GREEN 8 passed / 0 failed**. Cases include malformed
  and unreadable pins, reference omissions, same-sequence content drift, alias
  ancestry, serving claim/binding drift, no-reader outstanding inventories,
  strict nested decoding, prepared-record refusal and fresh-resolution drift.
- Initial full server library: **3233 passed / 0 failed / 10 ignored**.
  Initial strict clippy found one fake-map type-complexity warning; replaced it
  with a named alias rather than suppressing the lint.
- Strict workspace/all-target/all-feature clippy subsequently passed with
  `-D warnings`; API reference validation passed for all **952** public items.

Each mutant was installed in the actual protocol source, compiled and exercised
by all eight closure tests, then removed before installing the next mutant.
Every failure below is a behavioral test failure (cargo exit 101), not a
compilation failure. Mutation log names refer to ignored local build artifacts
under `target`; the durable evidence is this table.

| Mutant | Change exercised | Result (passed / failed) | Killing evidence |
|---|---|---|---|
| K3-M1 | Return after closure digest/DTO/expected-binding checks, skipping fresh sources/readbacks | **Killed: 6 / 2** | Enrollment bytes drift and removed authentic claim still incorrectly resolved |
| K3-M2 | Skip raw pin GET/decode failures, like a decoded-only listing | **Killed: 7 / 1** | Malformed raw object incorrectly allowed `begin` |
| K3-M3 | Remove nonempty-segment guard and compare reread heads without object membership | **Killed: 6 / 2** | Missing replacement segment and changed archive closure incorrectly accepted |
| K3-M4 | Release old parent holds before successor/route readback and drain | **Killed: 0 / 8** | Release spy observed no route readback; predecessor protection test failed |
| K3-M5 | Bypass outstanding-inventory check when desired count is zero | **Killed: 7 / 1** | Zero desired with old readers incorrectly allowed `begin` |
| K3-M6 | Bypass handle-identity overlap check | **Killed: 7 / 1** | Exact writer-root alias incorrectly allowed as a reader slot |
| K3-M7 | Omit comparison of exact `enrollment.json` bytes to its bound digest | **Killed: 7 / 1** | Same decoded JSON plus trailing whitespace incorrectly resolved |
| K3-M8 | Normalize away expected lifecycle-generation mismatch | **Killed: 7 / 1** | Receipt from generation 7 incorrectly resolved for generation 8 |

After mutation runs, coverage was strengthened with a nonempty partial segment
list, authentic frozen-base reference inventory and an explicit base-closure
check; these do not remove or bypass any mutation guard.

Final restored-code gates, including the strengthened cases:

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | Passed |
| `cargo test --locked --features server --lib --no-fail-fast` | **3233 passed, 0 failed, 10 ignored**, including **8/8 K3** |
| `python tests/api_reference.py` | Passed, **952** public API items |
| `cargo test --locked --features server --test server_reader_apply_cli --no-fail-fast` | **17 passed, 0 failed** |

All requested gates ran. The ten library tests marked ignored by the repository
were not forced on; real Azure/Azurite, S7 process qualification and production
suffix interleavings were not run and are not claimed. Final disk observation
was 74.31 GiB free. Only the four assigned repository paths changed.

## Production gaps (not completed by this slice)

No production `ClosurePort`, journal/phase-index adapter, durable checkpoint resume
driver, parent lifecycle composition, serving/route readback adapter, cross-process
closed-work/reference registry or handle-relative slot/root resolver is installed.
The port contract requires fencing every effect and coherent versioned inventories;
numeric revisions and fixture objects alone do not prove that contract.
Interrupted release/journal outcomes retain protection and block completion;
production replay must settle the exact checkpoint and never allocate fresh
untracked protections or reissue transfer/restore/claim as a retry shortcut.

Resolution is intentionally conservative: pin/head/route/work/config drift
requires a fresh round, even if a runtime believes the change benign. Inventoried
reader-owned pins remain protected until the owning reader retires them under a
new coherent inventory boundary. Real S7 process/alias qualification, authentic
production replacement and S5 seal/release interleavings remain required.
Decision 24(k)'s production suffix gate is not lifted by these fake-port tests.
