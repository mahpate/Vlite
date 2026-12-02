# DD-009 S2 interface freeze: disposable writer image

Status: frozen interface, 2026-12-02. Agent implementation decisions under the user's delegation ("take your best judement in my absens"). Nothing here is implemented yet at `6005c9df`. S2 code, the S7 harness and the new-profile template branch code against this contract. Items marked **OPEN** are not decided and must not be assumed by consumers. Amended the same day by coordinator decisions 9 (section 9, step 9), 11 (section 5, root creation), 16 (sections 7, 8, 10 and 11) and 26 (sections 7 and 9, authority-store witnesses).

Inputs: the frozen identity and ordering contract (design PRD, "DD-009 frozen identity and ordering contract"), D-S8-1, D-S8-2, the S5 gap report (G7/T9, G8), the S6 report (H-S2), the S7 report (sections 3.2-3.4 and 4), the coordinator's pre-review of this freeze and coordinator decisions 9, 11, 16 and 26 (design PRD, "Coordinator decisions 3-26, D-S8-1/2, change requests and runbook codes").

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
- Agent decision (S2b): the path-less form is selected when the first argument is `--writer-profile`, or when `VLITE_WRITER_PROFILE` is set to anything but `legacy` and the first argument is an option. Every other invocation names the database first, as before, so `legacy` and unset are unchanged; a database literally named `--writer-profile` needs a `./` prefix. `--writer-profile` and `--writer-image-root` are given once; a repeat is refused with `invalid_arguments`, and neither value is echoed.
- Both flags are added to `SERVER_FLAGS`, so `vlite-server --help` and `tests/server_cli.rs` list them.
- Help text, appended to the existing "Writer authority:" usage line: `[--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] (disposable-v1 only)`. S7 matches help text exactly, so any later change to this string is an interface change.

## 2. Creation-time profile record (CR-S5-1)

- **OPEN (shape proposed).** `{prefix}profile.json` in the tenant's authority prefix, schema `vlite.writer-profile/1`, fields `profile` (`legacy` or `disposable-v1`), `scope_id`, `lineage`, `created_at`. Written with a create-only condition before the target becomes routable, and never rewritten.
- Classifier semantics for S5: an absent record is Legacy; an unreadable, invalid or mismatched record is Unavailable (`failover_profile_unavailable`); `disposable-v1` is Managed (`failover_managed_target`).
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
        backup-state/                    this attempt's private backup and archive state
```

- Nonce: 16 bytes from `getrandom::fill`, refused and redrawn if all zero. This supersedes the frozen contract's "existing random-ID helper" wording, because `random_hex` yields 8 bytes.
- The intent is written and fsynced before the attempt directory is created, giving S6 a closed roster: an attempt directory without an intent is foreign; a crash before the intent implies no claim.
- The root is not a `TempDir`, is not under `.vlite-cloud-restore-` (so the restore-staging janitor never sees it), and survives `Drop`.
- One-shot: an attempt directory is never reopened, rediscovered, resumed or re-claimed. Every process start allocates a new nonce.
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
- External attempt presentation (decision 16): no network route. The controller or harness reads `receipt.json` / `quarantine.json` through an offline typed reader (`pub(crate)`, usable from `tests/support`).
- Authority-store claim publication (decision 26 Q2, amending decision 16b): after the confirmed claim and before `after-claim-before-first-head`, S2c publishes the exact `receipt.json` bytes create-only as `{prefix}writer-attempts/v1/e-{E:020}/claim.json`, confirmed by exact-bytes readback. A conflict or unresolved write quarantines before the first head; the attempt never serves. This is an authority-store object, not a network route. S2 owns I-1 to I-4 in the [CR-S4-1 design, section 3.2](dd009-s4-cr1-design.md#32-interface-items-s2c-and-s3-d-must-expose), including the decoder/names, marker prerequisite and handoff of the claim digest and binding generation to S3.
- First-head publication (decision 26 Q3): S3 (d) publishes `first-head.json` (`vlite.writer-first-head/1`, no timestamps), create-only in the same epoch namespace and confirmed by exact-bytes readback, before the latch opens: check, then publish, then open. A failure keeps the latch closed. S3 owns I-5 to I-7 in that design.
- Barrier event identity (D-S8-1, S7): run, tenant, attempt nonce, E, occurrence.

## 8. Free-space refusal

- Checked after the attempt directory exists and before any payload download, against `restore_space_needed(database, bundle)` from the manifest sizes. Failure: `writer_image_space_insufficient` (507), and the attempt is quarantined.
- Unmeasurable free space fails closed on `disposable-v1` (legacy keeps its skip).
- The injector is compiled only under `any(test, feature = "ha-fault-barriers")`, because S7 drives the real binary where `cfg(test)` is off.
- Real ENOSPC (decision 16): an io `StorageFull` during download or replay maps to `writer_image_space_insufficient` (507) plus `quarantine.json`.

## 9. Startup ordering

1. Validate the root (section 5).
2. One authority read: the single observation used for both restore and claim.
3. Write and fsync the intent.
4. Create the attempt directory.
5. Free-space check (section 8).
6. Restore and verify the exact base into the attempt (barrier `during-restore-replay`).
7. Barrier `after-restore-before-claim`.
8. One-shot `claim` against the same observation.
9. The fence's ownership state reaches Serving at the claim, as today (Claiming, Recovering, Serving). Data, reads and `/ready` stay closed by the S3 latch until step 14. There is no Recovering hold (decision 9): `recheck()` and the commit verify accept only Serving or AuthorityUnavailable, so a fence held in Recovering could never publish its first head. The S3 latch (`confirm_snapshot` for this exact attempt) provides G8 instead of the fence state.
10. Write `receipt.json`, then publish and confirm the exact bytes as `claim.json` in the authority store (section 7, decision 26 Q2). Failure quarantines before the first head.
11. Barrier `after-claim-before-first-head`, pre-bind after the claim receipt and `claim.json` publication in step 10 (decision 22(h)). B04, R01 and R02 arm before `go`, so their `@1` is this occurrence and no listener exists. The second occurrence with the same site identity (scope, nonce, E) is the first statement of S3 (d)'s post-bind `Runtime::initial_base` while the baseline is unconfirmed, before the run slot (`cf82a265`); A01 arms after bind, so its `@1` since arm is that worker occurrence and a POST run can publish the first head. Occurrence counting stays "since arm"; the enum and eleven frozen sites are unchanged.
12. First new-E head (S3).
13. Barrier `after-first-head-before-ready`.
14. Check the first snapshot receipt, publish and confirm `first-head.json`, then open the S3 data-admission latch (section 7, decision 26 Q3); publication failure keeps it closed, and archive capability stays separate.
15. Barrier `before-new-write-admission`.
16. `/ready` reports ready.

- A lost, unresolved or unavailable claim writes `quarantine.json`, and the process stays non-serving.
- `LISTENING` on stdout is not readiness; readiness is the `/ready` route.
- Restore and claim run before bind, so pre-bind barriers need the pool hook core's `CONTROL_READY` handshake. The test-only archive trigger and real `prepare_transfer` dispatch are gated `any(test, feature = "ha-fault-barriers")` (pool hook core).

## 10. Error codes

| Code | Meaning |
|---|---|
| `writer_image_unimplemented` | `disposable-v1` selected before its implementation lands |
| `writer_image_base_missing` | the observed authority record has no base |
| `writer_image_root_unverified` | root validation failed or is unavailable on this platform |
| `writer_image_space_insufficient` | free space below the restore requirement, unmeasurable, or io `StorageFull` during download or replay; 507 plus `quarantine.json` |
| `writer_authority_claimed` | existing code: the record already has a writer |
| `writer_authority_base_mismatch` | existing code: the restored image does not match the base |
| `reader_capacity_exceeded` | existing code from `fetch_with` |

## 11. OPEN

- Fresh-install receipt linkage (section 3), out of S2. Owner leaning, recorded and undecided: the provisioning operation publishes the verified seed as an E=1 HA set, then `prepare_transfer` moves it to E=2. No base still gives `writer_image_base_missing`.
- `profile.json` semantics beyond the proposal (section 2), out of S2. Owner leaning, recorded and undecided: `profile.json` is create-only from the DD-009 creation path, for the CR-S5-1 classifier.
- Naming of the measured-capacity input for the S7 template.

Decision 16 settles offline external attempt presentation (section 7) and real ENOSPC behaviour (section 8), but leaves fresh install and the creation-time profile record undecided and outside S2.
