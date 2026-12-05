# DD-009 S2 interface freeze: disposable writer image

Status: frozen interface, 2026-12-02. Agent implementation decisions under the user's delegation ("take your best judement in my absens"). S2a and S2b (`eaabcdec`), S2c (`947659b9`), S2c2 and S2d implement sections 1 and 4 to 10; `dd009-s2-image.md` records the evidence. S2 code, the S7 harness and the new-profile template branch code against this contract. Items marked **OPEN** are not decided and must not be assumed by consumers. Amended the same day by coordinator decisions 9 (section 9, step 9), 11 (section 5, root creation) and 16 (sections 7, 8, 10 and 11), then by CR-S3-3 (section 1), CR-S5-1 (section 2), decisions 20c and 25c (section 7), decisions 22 and 24 (sections 4, 8, 9, 10 and 11), decision 26 (sections 7, 9 and 10, authority-store witnesses; S2c2 implements I-1 to I-4), decision 27 (sections 1, 9, 10 and 11: no memory bindings on `disposable-v1`), and the S2d rulings: decision 3's full-volume conditions and the `inject-storage-full` seam (section 8), the per-checkpoint replay frame, the request sites, decisions 22(e) and 22(h) and S3's `Runtime::open_attempt` CR (section 9), and then by the rulings on the independent S2d review: F1 (section 9: configured before the bind), G6 (sections 4, 8, 9 and 10: announced before the allocation, `writer_image_attempt_exists`), F4 (section 8: one-shot phases) and F5 (section 8: a typed, local full volume). Then by decision 38 (sections 9 and 10: the attempt membership ledger, `writer_image_membership_sealed`).

Inputs: the frozen identity and ordering contract (design PRD, "DD-009 frozen identity and ordering contract"), D-S8-1, D-S8-2, the S5 gap report (G7/T9, G8), the S6 report (H-S2), the S7 report (sections 3.2-3.4 and 4), the coordinator's pre-review of this freeze and coordinator decisions 9, 11, 16, 26 and 27 (design PRD, "Coordinator decisions 3-28, D-S8-1/2, change requests and runbook codes").

## 1. Profile discriminator

- Flag `--writer-profile legacy|disposable-v1`, or environment variable `VLITE_WRITER_PROFILE`. The flag wins when both are set.
- Default `legacy`: behaviour is byte-for-byte unchanged, including the existing `.superseded-epochN` handling.
- Any other value is refused with `invalid_arguments` before any side effect.
- `disposable-v1` requires all of:
  - `--serve-mode writer`;
  - `--authority-target-file <json>`;
  - persistent durability (`--durability none` refused);
  - REST only (`--grpc-bind` refused);
  - `--writer-image-root <dir>` (flag only; there is no environment variable).
- `disposable-v1` refuses the positional database path and `--create-if-missing`. The database path is derived from the attempt (section 4). `--writer-image-root` without `disposable-v1` is refused.
- CR-S3-3 (coordinator, 2026-12-02): `disposable-v1` also requires `--archive-policy-file` (the policy carries its `disposable_writer` budget) and refuses `VLITE_ADMIN_DIR`, both with `invalid_arguments` before anything is created or contacted. Webhooks, compaction, local backups, admin restores and tenant deployments rely on a disposable writer having no admin directory. `tests/server_cli.rs` pins both refusals.
- Decision 27 (coordinator, 2026-12-02): DD-009 v1 tenants are not memory tenants. `disposable-v1` refuses a configured memory-bindings file, from `--memory-bindings-file` or `VLITE_MEMORY_BINDINGS_FILE`, with `writer_memory_bindings_unsupported` (409, section 10). The refusal is made at the precheck before section 9's step 1: no root, authority read, nonce or attempt, and nothing is written or registered. The binary installs a bindings file only after the claim and the bind, so a claim could not bind its generation (decision 26 I-4). The claim linkage hands the claim-time Service generation, which is therefore 0 (orphan reservations keep 0). Legacy writers are unchanged. `tests/server_writer_authority_cli.rs` pins the flag and the variable; section 11 records the follow-up that would lift this.
- Agent decision (S2b): the path-less form is selected when the first argument is `--writer-profile`, or when `VLITE_WRITER_PROFILE` is set to anything but `legacy` and the first argument is an option. Every other invocation names the database first, as before, so `legacy` and unset are unchanged; a database literally named `--writer-profile` needs a `./` prefix. `--writer-profile` and `--writer-image-root` are given once; a repeat is refused with `invalid_arguments`, and neither value is echoed.
- Both flags are added to `SERVER_FLAGS`, so `vlite-server --help` and `tests/server_cli.rs` list them.
- Help text, appended to the existing "Writer authority:" usage line: `[--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] (disposable-v1 only)`. S7 matches help text exactly, so any later change to this string is an interface change.
  - Slice C2d made that change when it added the capacity file flag, as the measured-capacity decision in section 11 foresaw ([`dd009-s2-image.md`](dd009-s2-image.md), "C2d, part 1"). The frozen line is now `[--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] [--writer-image-capacity-file <json>] (disposable-v1 only; it requires both: the capacity file is its measured capacity profile, vlite.writer-image-capacity/1, with no environment variable)`. `vlite-server.rs` prints it, and S8's qualify suite pins it against that usage text.

## 2. Creation-time writer profile (CR-S5-1)

- Settled by CR-S5-1, replacing the `profile.json` proposal: the profile is the authority record's `writer_profile` field (`"disposable-v1"`). It is set only at creation (`AuthorityStore::create_profiled`, and `vlite-server authority init --writer-profile legacy|disposable-v1`, default `legacy`) and kept by every transition, `prepare_transfer` included. A legacy record has exactly one encoding, the field absent; `null` or an unknown value makes the record invalid. There is no `profile.json`.
- CR-S5-S2a: before anything is allocated, a `disposable-v1` writer refuses a record whose `writer_profile` is not `disposable-v1`, and a legacy writer refuses a record that has one, both with `writer_profile_mismatch` (409).
- Classifier semantics for S5: an absent field is Legacy; an unreadable or invalid record is Unavailable (`failover_profile_unavailable`); `disposable-v1` is Managed (`failover_managed_target`).
- `NoManagedTargets` leaves production in the same commit that makes DD-009 creation reachable (CR-S5-1 acceptance 4).
- Any new code in `tenant_provisioning*.rs` or `control_state.rs` needs DEPLOY_HINTS entries and a tour recapture (decision 8 lesson).

## 3. Fresh install and seed receipt

- A writer never creates a database on restart. `authority create()` writes E=1, `Recovering`, base `None`; a disposable writer that observes no base refuses with `writer_image_base_missing` and creates nothing. There is no generic create-if-missing path.
- Existing facts: the offline seed engine writes `{dir}/{operation_id}.vlite` and the create-only receipt `{dir}/{operation_id}.seed-receipt.json`, schema `vlite.tenant-seed-receipt/1`, fields `schema`, `operation_id`, `configuration_digest`, `lineage`, `database_digest` (`tenant_provisioning/seed.rs`).
- **OPEN.** How a verified seed becomes the first base (E=1 to E=2, or a published E=1 baseline before the first claim), and the explicit fresh-install receipt path S7's template passes. Until decided, a disposable writer on a tenant with no base refuses.

## 4. Attempt root layout

```text
<writer-image-root>/
  <fp>/                                  fp = sha256hex(installation_id \0 scope_id \0 lineage)
    e-<E:020>/                           E zero-padded to 20 digits
      intents/
        a-<nonce:32hex>.json             allocation intent, create_new + fsync (file and directory)
      a-<nonce:32hex>/                   attempt directory, mode 0700, create_new
        download/                        restore staging for this attempt only
        database.vlite                   restored database (plus its ANN cache beside it)
        image.json                       restore-progress and opened-image witness
        receipt.json                     claim receipt, create_new, after the claim
        quarantine.json                  present only when the attempt is quarantined
        backup-state/                    this attempt's private backup and archive state (decision 22a)
```

- Nonce: 16 bytes from `getrandom::fill`, refused and redrawn if all zero. This supersedes the frozen contract's "existing random-ID helper" wording, because `random_hex` yields 8 bytes.
- The intent is written and fsynced before the attempt directory is created, giving S6 a closed roster: an attempt directory without an intent is foreign; a crash before the intent implies no claim.
- The root is not a `TempDir`, is not under `.vlite-cloud-restore-` (so the restore-staging janitor never sees it), and survives `Drop`. The same holds for every attempt, `download/` and retained directory: no `TempDir`, no `cloud_recovery` staging and no owner that deletes on `Drop` (decision 24).
- `backup-state/` is the archive runtime directory of the attempt's `--archive-policy-file` (decision 22a): the archive runtime is installed without `VLITE_ADMIN_DIR` and creates it owner-only when the writer binds. It is never a retained predecessor's directory, and S2 never runs a drill or a memory check over attempt data (decision 24).
- One-shot: an attempt directory is never reopened, rediscovered, resumed or re-claimed. Every process start allocates a new nonce.
- Collision (review G6): an intent or attempt directory that already exists when the attempt is allocated (both are create-new) refuses with `writer_image_attempt_exists` (409). It is never opened, adopted or written, and its bytes are kept. If only the directory existed, this start's own intent stays beside it, recording an attempt that never existed; it never claims.
- On ACA the root is `/data/writer-images` on the `vlite-data` EmptyDir (S7 template work). The template mounts `vlite-data` at `/data` and passes that subdirectory as `--writer-image-root`, never the mount point itself (decision 11).

## 5. Root validation

- Linux (production): the root is opened with `O_NOFOLLOW|O_DIRECTORY|O_CLOEXEC`, must be owned by `geteuid()`, must satisfy `mode & 0o077 == 0`, and must not be on SMB/CIFS/NFS (`statfs` magic). Failure: `writer_image_root_unverified`, before any intent.
- Root creation (decision 11). ACA EmptyDir mount points are typically world-writable or root-owned, so a root that is the mount point itself would always fail the check above.
  - If the root is absent, S2 creates it: `mkdir` of the final component with mode 0700, without following symlinks, then opens it with `O_NOFOLLOW|O_DIRECTORY` and runs the same validation.
  - An existing root with the wrong owner or mode is refused with `writer_image_root_unverified`. It is never repaired with `chmod` or `chown`.
  - The parent (`/data`) is checked only to be a real directory. The root's own owner-only mode is the boundary.
  - Required tests: an absent root is created with mode 0700 and accepted; an existing 0755 root is refused; a root with a foreign owner is refused; a symlinked root is refused.
- Other platforms, default and release builds: always `writer_image_root_unverified`.
- Other platforms, only with the test-only feature `ha-fault-barriers` (listed in `TEST_ONLY_FEATURES`, never in release or published images): a degraded checkable subset, logged at warn level on every start: the root is a real directory per `symlink_metadata`, not a symlink or reparse point, not a UNC or network path, and created fresh by the test. A test proves the default build still refuses.

## 6. Typed identity

- `PreparedImage` maps onto the S3 child's `writer_fence::attempt::AttemptIdentity` (`src/server/writer_attempt.rs`, commit `3a03dfcb`). There is no second identity shape.

  | AttemptIdentity field | Source |
  |---|---|
  | `installation_id`, `scope_id`, `lineage` | the one validated authority observation |
  | `target` | the authority `cloud_backup::Target` (store and prefix) |
  | `epoch` | E from that same observation |
  | `writer_id` | the returned `Claim` |
  | `attempt` | `AttemptNonce::new(nonce)` |

- `AttemptIdentity::check(&Claim)` refuses a zero nonce, epoch 0, malformed identifiers or target, and an epoch or writer mismatch.
- `PreparedImage` additionally carries the observed revision and ETag, the exact base tuple (`set_id`, `epoch`, `sequence`, `manifest_sha256`), the root locator and a one-shot claim slot. Restore and claim use the same single E+1 observation (G7/T9). After an unknown claim there is no ETag refresh and no re-claim.

## 7. Witnesses (readable by tests, no public data route)

- `image.json`, schema `vlite.writer-image/1`, rewritten atomically (temp file, fsync, rename, directory fsync) as `stage` advances `intent` to `restored` to `claimed` or `quarantined`. Fields: scope and lineage, store and prefix, E, nonce hex, observed revision and ETag, base tuple, restored commits and bytes, database SHA-256, stage, created time. No credentials or keys.
- `receipt.json` (create_new after a confirmed claim): the `image.json` identity plus `writer_id`, claim epoch and claim revision.
- `quarantine.json` (create_new): identity, reason code and stage reached. A quarantined attempt never serves.
- External attempt presentation (decision 16): no network route. The controller or harness reads `receipt.json` / `quarantine.json` through an offline typed reader (`pub(crate)`, usable from `tests/support`): `read_attempt` and `read_attempts` in `writer_authority/image/reader.rs`.
- Live presentation (decisions 20c and 25c), because ACA has no file read path: writing `receipt.json` emits the info event `writer_image_receipt`, and writing `quarantine.json` emits the warn event `writer_image_quarantined`, each one compact JSON line on stderr (target `writer_image`, also in the server log buffer). Both carry exactly `event` and the attempt record without its storage target: `installation_id`, `scope_id`, `lineage`, `epoch`, `nonce`, `revision`, `etag` (the single observation's) and `base` (`set_id`, `epoch`, `sequence`, `manifest_sha256`). `writer_image_receipt` adds exactly `writer_id_prefix` (the writer ID's first 8 characters), `claim_epoch`, `claim_revision` and `claimed_unix_ms`; `writer_image_quarantined` adds exactly `reason`, `stage` (the stage reached) and `quarantined_unix_ms`, and is emitted even when the witness could not be written. S8's collector refuses any other field. Neither event carries a key or the full writer ID.
- Authority-store claim publication (decision 26 Q2, amending decision 16b): after the confirmed claim and before `after-claim-before-first-head`, S2c2 publishes the exact `receipt.json` bytes create-only as `{prefix}writer-attempts/v1/e-{E:020}/claim.json`, confirmed by exact-bytes readback. A conflict or unresolved write quarantines before the first head; the attempt never serves. This is an authority-store object, not a network route. S2 owns I-1 to I-4 in the [CR-S4-1 design, section 3.2](dd009-s4-cr1-design.md#32-interface-items-s2c-and-s3-d-must-expose), including the decoder/names, marker prerequisite and handoff of the claim digest and binding generation to S3.
  - The receipt is encoded once, after the claim, so `receipt.json`, `claim.json` and the linkage digest are the same bytes.
  - Whatever the create returns, the readback decides: it reads at most the receipt's length. Exactly those bytes publish. Another object is `writer_authority_conflict` (409). A refused write is `writer_authority_unavailable` (503). A write or readback that cannot be confirmed is `writer_authority_unresolved` (503). Each quarantines the attempt at stage `claimed`. There is no retry: a new start is a new attempt.
  - Server-visible (I-2): `image::coordination_name(prefix, E, leaf)` names the epoch's attempt objects, and `image::decode_claim_receipt` decodes a published receipt strictly (the `receipt.json` witness checks).
  - The claim linkage (I-4) is `WriterFence::disposable(.., ClaimLinkage { claim_receipt_sha256, memory_binding_generation }, ..)`: the SHA-256 of those exact bytes and the Service's memory-binding generation at the claim, 0 under decision 27. Neither is read again after the bind, and S3 writes both into `first-head.json` unchanged.
- First-head publication (decision 26 Q3): S3 (d) publishes `first-head.json` (`vlite.writer-first-head/1`, no timestamps), create-only in the same epoch namespace and confirmed by exact-bytes readback, before the latch opens: check, then publish, then open. A failure keeps the latch closed. S3 owns I-5 to I-7 in that design.
- Barrier event identity (D-S8-1, S7): run, tenant, attempt nonce, E, occurrence.

## 8. Free-space refusal

- Capacity admission precedes the attempt (decision 24). After the one authority observation, a metadata-only restore plan reads the exact base's set record, manifest and HA index (no pin and no payload): the database, bundle and archived segment sizes. The free space measured at the validated root must cover `restore_space_needed(database + segments, bundle)`, the peak of the download and of the replay's growth. Failure: `writer_image_space_insufficient` (507) before the intent, so nothing is registered and nothing is quarantined. S6 slice C replaces this check with its reservation ledger at the same point.
- Unmeasurable free space fails closed on `disposable-v1` (legacy keeps its skip).
- The injector is compiled only under `any(test, feature = "ha-fault-barriers")`, because S7 drives the real binary where `cfg(test)` is off.
- Real ENOSPC (decisions 16 and 22): an io `StorageFull` (or the platform's full-volume error) during the download or the replay maps to `writer_image_space_insufficient` (507) plus `quarantine.json` at the last durable stage, `intent`, since the attempt was never restored. `cloud_backup::inject` (same gating) fails the Nth download or replay write under one attempt directory with a real `StorageFull` through the normal mapping; it is the seam for S2d's `inject-storage-full` control command.
- Decision 3's conditions (S2d): a full volume is recognized from the io error while it exists, by its kind `StorageFull` or its raw code: `ENOSPC`, `EDQUOT` (122 on Linux, 69 on macOS), or Windows 112 and 39. Each code is pinned in a test, and any other error still refuses, as `writer_authority_unavailable`.
- Review F5 (a typed, local full volume): error text is never matched. The disposable restore watches its own thread (`image::LocalFull`), where the download and the replay run. Each local write reports its failure while the io error is still typed: the download's writer (outermost, so the injection seam's writes pass through it), the download's flush and sync, the replay's open, apply and seal, and the base's final sync. Only a reported full volume makes the restore `writer_image_space_insufficient`. A store message or quoted text that only mentions a full volume keeps its own code: a store error saying `local write failed: No space left on device` with no failed local write refuses as `cloud_store_failed` and quarantines under that reason.
- The `inject-storage-full` seam (decision 22(b), S2d): the restore registers its attempt nonce and staging path before its announcement, and so before the attempt is allocated (review G6). The announcement's continue gate is where a harness arms a download-write or replay-write injection. The registration closes when the restore ends or the start stops first, which removes an unspent injection. `inject::arm_attempt` arms by nonce: once per phase, even after that phase's injection was spent (`storage_full_conflict`, review F4), with a positive occurrence (`storage_full_invalid`), only for a registered attempt (`storage_full_mismatch`) whose restore has not ended (`storage_full_late`). An attempt registers once. The consumption is reported through a callback outside the seam's locks. The authenticated, one-shot, journaled control command that calls it belongs to the pool's control module (D7, `12e367e5`).

## 9. Startup ordering

Before step 1, the precheck (decision 24's first step) touches nothing. It refuses a second start (one shot), a missing archive policy or disposable budget (CR-S3-1), and a memory-bindings file (decision 27).

1. Validate the root (section 5).
2. One authority read: the single observation used for both restore and claim. A record this writer cannot claim (profile mismatch, a writer already present, no base, a base not earlier than E) is refused here, before anything is allocated (decision 22f).
3. Restore plan and capacity admission (section 8), from that observation; it is never refreshed. Then (review G6) the nonce and the attempt's paths are derived with no filesystem effect, the restore's injection is registered (its staging path only, test and fault-barrier builds), and the attempt is announced; the start waits at the continue gate, where a harness can arm an injection or occupy the attempt. Then (decision 38) the attempt registers its member in epoch E's membership ledger in the authority store (`writer-attempts/v1/e-<E:020>/members/`, `dd009-s2-membership.md`), before its reservation: a sealed epoch is `writer_image_membership_sealed` and a registration that cannot be settled is `writer_authority_unavailable`, both before any effect on the volume.
4. Write and fsync the intent (create-new; an existing one is `writer_image_attempt_exists`).
5. Create the attempt directory (create-new; an existing one is `writer_image_attempt_exists`, its bytes kept and the registration closed).
6. Restore and verify the exact base into the attempt (barrier `during-restore-replay`, once per archived checkpoint replayed).
7. Barrier `after-restore-before-claim`.
8. The claim request is published in the attempt's history (C2c) and then, with the same bytes, in the membership ledger (decision 38); a refusal quarantines the attempt at `restored` and sends no claim. Then the one-shot `claim` against the same observation.
9. The fence's ownership state reaches Serving at the claim, as today (Claiming, Recovering, Serving). Data, reads and `/ready` stay closed by the S3 latch until step 14. There is no Recovering hold (decision 9): `recheck()` and the commit verify accept only Serving or AuthorityUnavailable, so a fence held in Recovering could never publish its first head. The S3 latch (`confirm_snapshot` for this exact attempt) provides G8 instead of the fence state. The fence is built with the claim linkage (decision 26 I-4, section 7). Its digest is of the receipt bytes step 10 writes and publishes, encoded once just after the claim.
10. Write `receipt.json`, then publish and confirm the exact bytes as `claim.json` in the authority store (section 7, decision 26 Q2). Failure quarantines before the first head.
11. Barrier `after-claim-before-first-head`, pre-bind after the claim receipt and `claim.json` publication in step 10 (decision 22(h)). B04, R01 and R02 arm after `wait-attempt` and before `continue` (the go gate refuses every other op before `go`, and the site exists only after `go`), so their `@1` is this occurrence and no listener exists. The second occurrence with the same site identity (scope, nonce, E) is the first statement of S3 (d)'s post-bind `Runtime::initial_base` while the baseline is unconfirmed, before the run slot (`cf82a265`). A01 arms `@2` before `continue` (decision 22 addendum (i): coordinator ruling (a) on the S2d finding): the pre-bind occurrence passes as `@1`, the worker's parks as `@2`, and a POST run can then publish the first head. There is no worker gate. Occurrence counting stays "since arm"; the enum and eleven frozen sites are unchanged.
12. First new-E head (S3).
13. Barrier `after-first-head-before-ready`.
14. Check the first snapshot receipt, publish and confirm `first-head.json`, then open the S3 data-admission latch (section 7, decision 26 Q3); publication failure keeps it closed, and archive capability stays separate.
15. Barrier `before-new-write-admission`.
16. `/ready` reports ready.

- A lost, unresolved or unavailable claim writes `quarantine.json`, and the process stays non-serving.
- `LISTENING` on stdout is not readiness; readiness is the `/ready` route.
- Restore and claim run before bind, so pre-bind barriers need the pool hook core's `CONTROL_READY` handshake. The test-only archive trigger and real `prepare_transfer` dispatch are gated `any(test, feature = "ha-fault-barriers")` (pool hook core).
- A startup refusal never binds a listener (decision 22c).
- S2c implements steps 1 to 11. S2c2 completes steps 9 and 10 with decision 26 I-1 to I-4: the claim linkage and the `claim.json` publication. Step 11's pre-bind placement, decision 22(h)'s first, runs inside `with_writer_authority`. It comes after the `claim.json` publication and the engine meter, and before any listener binds. S2d adds the decision 22(h) test: armed before `go`, the site parks with no listener bound, and once released, the worker's occurrence passes unarmed.
- `during-restore-replay` (S2d ruling): a replay frame is one archived checkpoint. The disposable restore enters its attempt site on its thread around the restore, and each checkpoint reaches the barrier once, after its segment is downloaded and verified and before the batch holding it is applied. A snapshot-only base reaches it 0 times and N checkpoints N times. Legacy, reader-apply and cloud-recovery restores enter no site and reach nothing. S2c's single pre-replay reach is gone.
- Decision 22(e) (S2d): a disposable writer's first baseline publication runs on a detached post-bind worker (`spawn_initial_archive_base`), spawned once the data listener is bound, so the router serves while the latch is closed. A legacy writer still awaits it before serving.
- S3's `Runtime::open_attempt` CR (S2d): the claim hands the identity its fence was built with to the service, and the archive policy opens the disposable writer's runtime through `open_attempt` on the attempt's own `backup-state`. Retained state there refuses the start with `writer_archive_state_not_fresh` (409) and is kept, after the claim and before any listener binds. Review F1: the binary configures a disposable writer's router, which opens that runtime once, before it binds its data listener (`server::configure_then_bind`, with an injected bind step the tests record); a failed bind closes the configured service. Every other writer keeps its order.
- Request sites (decision 22(d), S2d): in test and fault-barrier builds, a disposable writer's REST request is the attempt site plus its generated request ID (`<pid>-<counter>`, the `x-request-id` it answers with); a harness arms the next counter. `before-new-write-admission` is reached by a mutation once authorized, before the writer's admission. `after-commit-check-before-local-mutation` comes after the pre-commit verification, holding the owner lock, before the engine operation, on both the direct and the group-commit leg (the group job carries the request's site to the committing thread). `before-local-flush` comes in the engine's commit meter after a successful reservation, with its gate released, once per reserved frame of that request (the approved single exception in `writer_fence.rs`). `after-final-authority-check-before-ack` comes after the response's last authority verification and local guard. Work outside a request, refused frames and legacy writers reach none of them.
- Control hooks (S7 hook items 1, 2 and 4, S2d): with `VLITE_HA_CONTROL`, the binary starts the control channel right after reading its configuration, before any authority, listener or file, and holds at its `go` gate. The authority monitor parks at the monitor park point before each recheck; a failed monitor park fences the writer through the detected-loss path, journals `ha_control_failed`, and only then ends the monitor (decision 5 ruling). The shutdown parks before the drain begins; a failed shutdown park (its deadline is the control's, 30 s) still stops the listeners, and the process exits nonzero. The order announce (after the capacity plan, before the allocation; review G6), continue gate, `authority_attached`, then the allocation and the restore is the accepted bootstrap order (S7 harness): a harness waits for `authority_attached` before any transfer.

## 10. Error codes

Every typed startup refusal ends the process with one JSON line on stderr, `{"error": "<code>: <message>", "code": "<code>", "status": <HTTP status>}` (decision 22c), whether the profile came from the flag or from `VLITE_WRITER_PROFILE`; any other startup error prints `{"error": ...}` alone. `refusal_status` in `writer_authority.rs` is the status table, and a unit test checks each entry against the status its own constructor assigns.

| Code | Status | Meaning |
|---|---|---|
| `writer_image_base_missing` | 409 | the observed authority record has no base |
| `writer_image_root_unverified` | 409 | root validation failed or is unavailable on this platform |
| `writer_image_attempt_exists` | 409 | review G6: the attempt's intent or directory already existed at its create-new allocation (after the announcement); it is kept and never used, and the restore's registration is closed |
| `writer_image_membership_sealed` | 409 | decision 38: the membership of the epoch the start would claim is sealed (the epoch was retired); refused before any effect on the volume |
| `writer_image_space_insufficient` | 507 | free space below the restore plan's peak, or unmeasurable (before the intent); or io `StorageFull` during download or replay (`quarantine.json` at stage `intent`) |
| `writer_profile_mismatch` | 409 | CR-S5-S2a: the record's `writer_profile` is not this writer's profile |
| `writer_memory_bindings_unsupported` | 409 | decision 27: a `disposable-v1` start configures a memory-bindings file (flag or variable); refused at the precheck, before the root or the authority read |
| `writer_archive_state_not_fresh` | 409 | S3's `open_attempt` CR: the attempt's `backup-state` holds retained backup state; refused after the claim and before any listener binds, and the files are kept |
| `writer_authority_claimed` | 409 | existing code: the record already has a writer; refused before anything is allocated |
| `writer_authority_conflict` | 409 | existing code: the claim was lost, a startup was already prepared (one shot), or `claim.json` holds another receipt (decision 26) |
| `writer_authority_unavailable`, `writer_authority_unresolved` | 503 | existing codes: the store refused the claim or the `claim.json` write, or their outcome could not be read back (decision 26) |
| `writer_authority_base_mismatch` | 409 | existing code: the base or the restored image does not match the authority |
| `lifecycle_write_disabled` | 409 | existing code: a managed lifecycle operation holds the target (checked just before the claim) |
| `reader_capacity_exceeded` | 409 | existing code from `fetch_with` |

S2c retires the interim `writer_image_unimplemented` refusal of S2b.

## 11. OPEN

- Fresh-install receipt linkage (section 3), out of S2. Owner leaning, recorded and undecided: the provisioning operation publishes the verified seed as an E=1 HA set, then `prepare_transfer` moves it to E=2. No base still gives `writer_image_base_missing`. Status (2026-12-02): decided by decision 23 (seed-publish) in the design PRD; the text above is kept as history.
- Decided (decision 24, closing G12): the measured-capacity input is the flag `--writer-image-capacity-file <json>` (no environment variable), schema `vlite.writer-image-capacity/1`, with the fields of the S6 wiring report's section 4.3. It is required for `disposable-v1` and refused for legacy; parsing is strict (unknown or duplicate fields refused), bounded and non-secret. Its parsing and the reservation ledger land in S6 slice C, which replaces section 8's free-space admission at the same startup point. Slice C is split (coordinator, 2026-12-02): the pool's C1 builds the parser and the volume ledger (`image::capacity`), and S2's C2 wires them into this startup. The boundary, the approved decisions (including `writer_image_capacity_invalid`, 409) and C2's order are in `dd009-s2-image.md`, "Slice C split". Agent decision: S2c does not reserve the flag in the parser, because a reserved flag would need its own help line, which slice C would immediately rewrite; slice C adds the flag, its help text and its `SERVER_FLAGS` entry together.
- Decided (decision 27): `disposable-v1` serves no memory bindings in DD-009 v1 (section 1).
  - Lifting this is a recorded follow-up outside HA delivery, with its own red-first tests. It needs option (A): read the bindings before the claim, install those exact bindings at the claim, and give `disposable-v1` no reload source, so the claim-time generation is the one served.
  - Readers need no new refusal: K1b's check of the reader Service's generation covers them.
- Decided (coordinator ruling (a), 2026-12-02, on the S2d finding): A01 arms `after-claim-before-first-head` `@2` before `continue`. The pre-bind occurrence passes as `@1`, and the post-bind worker's occurrence parks as `@2`. There is no worker gate. The finding was that nothing holds that worker: it is spawned once the listener is bound and reaches its placement at once, so an arm after `LISTENING` could miss it and the first head would be published unpaused. S7's A01 row must carry the test that kills S2d's surviving E2 mutant, and F01 the one that kills J6.

Decision 16 settles offline external attempt presentation (section 7) and real ENOSPC behaviour (section 8), but leaves fresh install undecided and outside S2. CR-S5-1 settles the creation-time profile record (section 2).
