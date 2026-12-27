# Opt-in HA operations on Azure Container Apps

These are experimental operator procedures, not production qualification.
**HA is opt-in.** With none of the HA flags or files, VLite runs exactly as
the single-writer deployment does today: no new headers, fields, reads,
errors or startup requirements.

Gateway and reader scale-out add read capacity and isolation, **not writer
HA**. There is one writer. The writer serving fence is **explicitly opt-in**,
and there is no qualified automatic failover. Failover is an
operator-run, reported and acknowledged procedure; the command prepares
authority transfer, not a running replacement. An unqualified
[automatic failover supervisor](#automatic-failover-unqualified-off-by-default)
exists for isolated drills only; it is off by default.

**Azure Files remains experimental and is not power-loss qualified.**
The [singleton deployment](../deploy/azure-container-apps/README.md) is
unchanged. The separate [HA scaffolding](../deploy/azure-container-apps/ha/README.md)
stops at its qualification gate before rollout; these instructions do not
bypass it. Reader verification, fencing/manual drills, migration rollback,
and measured SLO/chaos/runbook review gates remain separate requirements
(GATE-004 through GATE-007 in the
[project plan](projects/feature-aca-ha/feature-aca-ha.prd.md)).
Older [gateway boundary tables](projects/feature-aca-ha/gateway.md) and
[local test evidence](projects/feature-aca-ha/gateway-test-plan.md) are not
proof of current writer HA or ACA qualification.

The [final delivery record at HA c3314d01](projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md#delivery-record-final-at-ha-c3314d01)
indexes the checked CI results, remaining gates, recorded residuals and the
S8 campaign's results, runs A to F.
It is not a gate acceptance, production qualification, release or
activation. The
[old-volume closure limitation](#aca-old-volume-closure-limitation-decision-33)
still holds: seeded bootstrap custody remains Pending and blocks another
transfer; second-transfer S8 rows are BLOCKED / NOT EXECUTED.

## What has been measured

- **Reader lag (MEAS-002):** A writer and reader in the same temporary ACA job
  used a 60-second archive interval. All 7,200 acknowledged commits became
  visible to the reader; the median delay was 30.7 seconds and the longest
  observed was 60.9 seconds. This was not a target deployment tier or a
  bound on reader lag. In a separate local encrypted run the last write
  took about 51 seconds to reach the reader, even though the first
  matching read reported a confirmation age of only 123 ms. That age
  measures freshness against the published head, not time since the
  write. Use the writer for read-your-writes.
- **Archive faults (MEAS-003):** In local tests with an in-memory object
  store, the loss report agreed with the records missing after restore.
  In a separate Linux/Azurite drill, killing the encrypted legacy writer
  left one acknowledged write outside its archive. Loss was unknown
  without an observation and exactly one commit relative to the stopped
  file's measured sequence. Neither test measures loss during an ACA outage.
- **Encrypted writer recovery (MEAS-003/007):** A local Linux replacement
  restoring a 1,056,702,560-byte legacy baseline ran out of memory at
  1 GiB. It recovered at 1.5 and 2 GiB, but the container reached its
  memory limit in each run, including file cache. The successful runs
  also used about 2.11 GB of local disk. Size for restore, open and
  publication together, not just the stored database. These runs do not
  establish a supported ACA tier.
- **Gateway load (MEAS-004):** Isolated ACA runs collected proposal evidence
  only. The latest full-profile run started 2,017,242 of 2,076,000 scheduled
  requests but did not reach the offered 1,600 requests per second through the
  gateway, and 27 HTTP 503 responses have no identified cause. This is not
  capacity, overhead or SLO evidence; see the
  [measurement record](../deploy/azure-container-apps/ha/measure.md).
- **Control-state changes (MEAS-005):** Not measured on ACA.
- **Writer fencing (MEAS-006):** After earlier collection failures, ACA
  job `m6lf22a` measured writer check costs and transfer detection. The
  harness timed out waiting for cleanup; a later check confirmed deletion.
  This did not measure clock skew or bound how long a former writer can
  still acknowledge writes.
- **Reader sizing (MEAS-007):** Temporary ACA jobs measured resources during
  reader apply, index rebuild and compaction on test data. These were not
  serving workloads and do not establish a supported tenant size.

These are not availability, recovery-time or data-loss guarantees. There is
no qualified automatic failover. The dashboard shows the server's HA role and
replication status and the off-by-default switch for the
[unqualified supervisor](#automatic-failover-unqualified-off-by-default);
it does not perform failover. Use the operator procedures below;
see the [measurement record](projects/feature-aca-ha/feature-aca-ha.prd.md#measurement-plans-qualification-remains-gated)
for the fixtures and limitations.

## Prepare private inputs

Use an approved isolated environment, the matching `vlite-server` binary,
verified backups and archive, scoped Blob identity permissions, and a
recorded recovery decision. Do not touch the live singleton for a drill.
Measure capacity, polling, staleness and drain inputs; there are no
qualified timing defaults or promised RPO/RTO.

Examples below use PowerShell and Windows paths. Replace bracketed
placeholders before running; paths refer to private operator files, not
repository files. In Linux containers use the corresponding mounted paths.
Configuration schemas are in the
[API reference](API.md#gateway-mode-and-gateway-trusted-backends-experimental-opt-in-off-by-default);
target JSON is the cloud backup policy's target, not the whole policy.
Keep control and tenant archive targets separate.

Use the existing **Container Apps secrets**, the same way as the admin
token; no Key Vault or other new service is required. Project only the
role's required files read-only, with generation-specific immutable secret
names. Backends receive verification keys, never signing seeds; gateways
receive no admin token. Preserve private originals and verify permissions
on the actual platform. Follow the
[private material procedure](../deploy/azure-container-apps/ha/README.md#private-material-and-intended-reconciliation).
Never put key or token values in command lines, logs, examples, control-state
objects or Git. Disable transcripts, debug tracing and payload capture.
Use file arguments and `VLITE_AUTH_TOKEN_FILE`, not literal credentials.

To inspect shipped usage without accessing Azure, run these without arguments:

```powershell
vlite-server failover
vlite-server authority
vlite-server gateway
vlite-server gateway-keygen
vlite-server control-state
vlite-server cloud-sets
vlite-server cloud-restore
```

Missing-argument errors are expected. The following usage excerpts are quoted
verbatim; examples beneath them supply the required arguments.

## Initialize and claim writer authority

Initialize only for an operator-verified local database. After failover,
startup restores the authority's verified archived base before opening the
database, including when the local file is stale, ahead, or absent. Read the database's
16-character lowercase hexadecimal `lineage` from
`GET /v1/admin/serve-status` on that standalone server (a gateway-trusted
backend has no admin path); files without a v4 lineage are refused.
Stop that server before starting the authority-enabled writer.

```text
vlite-server authority init|show|seed-publish --target-file <json> [--shared-key-file <path>] [init only, all required: --installation-id <id> --scope-id <id> --lineage <16 lowercase hex>] [init only: --writer-profile legacy|disposable-v1] [init only: --authority-binding <32 lowercase hex>] [seed-publish only, all required: --installation-id <id> --scope-id <id> --archive-policy-file <json> --staging-dir <dir> --seed-id <32 lowercase hex> --dimensions <n>] [seed-publish only, optional pair: --tenant-id <32 lowercase hex> --approve-no-readers absent-v1]
```

```powershell
vlite-server authority init --target-file C:\private\authority-target.json `
  --installation-id <installation-id> --scope-id <scope-id> --lineage <lineage>
vlite-server authority show --target-file C:\private\authority-target.json
vlite-server C:\private\database.vlite --serve-mode writer `
  --token-file C:\private\admin-token.txt `
  --authority-target-file C:\private\authority-target.json `
  --authority-recheck-ms 5000
```

IDs use 1-128 ASCII letters, digits, `.`, `_` or `-`. A `disposable-v1`
target's installation ID must also be its archive runtime's: 16 lowercase
hexadecimal characters. Initialization creates
the authority once (`writer_authority_exists` otherwise); show never mutates
it. Both print schema, installation/scope IDs, lineage, epoch, revision,
phase, `writer_present`, base and head as JSON, never the full writer ID,
plus `etag`: the authority record's ETag as that read observed it (not part
of the record).

**Optional legacy writer binding.** Generate a new, nonsecret marker with
`[Guid]::NewGuid().ToString('N')`. Pass the same 32 lowercase hex digits to
`authority init --authority-binding` and the writer's `--authority-binding`
argument (`WriterAuthorityBinding` in the ACA template). `authority show`
prints `binding` only when set. Omit the option on both sides for an
unbound target. A mismatch refuses startup with
`writer_authority_binding_mismatch` before restore and is checked again
at claim. Keep the same marker for restarts and planned maintenance,
including recovery. This option is not supported for `disposable-v1`.

`--writer-profile` (default `legacy`) records the writer profile the target
is created for, permanently. A `disposable-v1` target also prints
`"writer_profile": "disposable-v1"`, and a legacy writer refuses it with
HTTP 409 `writer_profile_mismatch` before restoring or claiming anything.
With `disposable-v1`, `init` refuses any other installation ID before it
reads the target (`invalid_arguments: installation-id must be 16 lowercase
hexadecimal characters`). A disposable writer's start refuses a record that
holds one with HTTP 409 `archive_policy_invalid` and the same text, after
reading the authority and before restoring or claiming anything; its archive
runtime could never seed that ID.
For Azurite add `--shared-key-file <path>` to authority commands and
`--authority-shared-key-file <path>` to server startup. Authority options
have no environment-variable or ambient backup-key fallback.

Before binding a listener, startup reads authority, restores any archived
base in private staging, checks the lineage and sequence, and CAS-claims the
prepared epoch using that same authority observation. Missing, invalid, unavailable or unresolved
authority fails closed. A lineage mismatch returns
`writer_authority_lineage_mismatch`; an existing writer returns
`writer_authority_claimed`. With authority configured and no restore admitted,
a missing database also returns `writer_authority_lineage_mismatch` before
`--create-if-missing` can create a file at the path. A base verification mismatch (set, manifest,
installation/scope, lineage, epoch, index/chain or sequence) returns HTTP 409
`writer_authority_base_mismatch` without replacing the local file.
Unsupported recovery configurations return HTTP 409
`writer_authority_base_unverified` before downloading: nonpersistent
durability, a managed-compaction selected candidate, recovery mode, or a
configured database key on an unmanaged `disposable-v1` writer image.
If a keyless `disposable-v1` start instead finds an encrypted base, it
returns 409 `writer_authority_base_mismatch` at metadata planning, before
registering an attempt, reserving capacity, pinning or downloading payloads.
This does not release any existing reservation or quarantine.
The internal offline publisher can archive an existing encrypted seed using
its original handoff receipt and retained key version. It never generates a
replacement seed or key. Receipt recovery checks the staged ciphertext,
reads back both archived objects and rechecks the archive owner, authority
version and unextended head. After a manual transfer,
the internal restore permit checks free space before download, before
checkpoint replay and again before handing off the encrypted database for
installation. This last check also covers a baseline with no checkpoints.
The original key authenticates the baseline and checkpoints. A failed
restore quarantines the attempt and retains its capacity reservation.
In the internal encrypted writer rehearsal, a claim alone does not open
readiness, reads or writes. A confirmed first snapshot opens them. When
the unarchived write budget is exhausted, a failed upload leaves writes
blocked. A confirmed snapshot restores the budget, but a later acknowledged
write is absent from a restore of that snapshot. This is asynchronous
archiving with test capacity, not the archive-before-ack guarantee.

A separate internal rehearsal uses full durability and archive-before-ack.
Before claiming the epoch, the writer checks the open database's ciphertext
against the restore receipt, verifies both startup keys against the database
and checks the original archive policy. Server configuration requires the
claimed database and backup-state paths, policy and work ledger. It reuses
the restore's authenticated stores and confirms the first encrypted snapshot
before binding the listener. If publication fails, no listener opens.
Both grouped
and individual writes wait for the confirmed checkpoint and an empty
unarchived backlog. A failed upload or loss of local confirmation stops
the writer and returns `write_outcome_unknown`. A manual transfer after
an upload refusal recovered every acknowledged write in this rehearsal.

The ordinary server accepts an encrypted `disposable-v1` launch only for
the [first managed writer](#rehearse-the-first-encrypted-writer). It requires
the generated paths, startup token, six projected files, Full durability
and `--archive-before-ack`. Before restore and again before claim it checks
the E1 base and E2 authority, archive owner, write-enabled Create guard,
operation-bound app, deployment namespace and Pending projection for the
tenant, audience and lineage. It rechecks the Pending witness before the
claim CAS. Only the acknowledged read-only validator can access data while
Pending. This does not authorize ARM delivery, later-epoch recovery or a
customer route. `authority seed-publish` and the no-readers approval path
remain keyless.

An encrypted `legacy` writer restores with its own database key (`--encryption-key-file`,
`VLITE_ENCRYPTION_KEY` or `VLITE_ENCRYPTION_KEY_HEX`): the archived base must carry
the encrypted HA profile (`vlite.cloud-backup-ha-encrypted-manifest/1`) for that
key, and every checkpoint is authenticated while it is replayed. A missing or
wrong key, or a key with a plaintext archive, refuses without creating the database.
The CLI rejects `--durability none` before authority access.
A changed authority or lost claim CAS returns
`writer_authority_conflict`. No automatic reclaim or election occurs.
Even a restart requires an explicit, acknowledged operator failover, unless
an operator turned on and runs the unqualified
[automatic failover supervisor](#automatic-failover-unqualified-off-by-default).

Authority requires `--serve-mode writer` and persistent durability; gRPC is
refused because it has no response barrier. `--gateway-trust-file` remains
compatible. `--authority-recheck-ms` is 500-60000 (default 5000), only with
a target file. The writer verifies authority around writes and periodically
while idle; an observed replacement fences it, drains it and exits with code
1. A pre-commit authority outage fails readiness/writes closed but can recover
on a fresh periodic check without a write. Recheck timing is not a guaranteed
wall-clock zombie bound: store latency and process pauses still matter.
Without authority options there is no store access, recheck task or fence.

With a claimed authority, cloud-backup snapshots publish HA manifests and
advance the authority head by CAS; continuous archive checkpoints extend that
head through immutable HA indexes, never the legacy archive. Every archive
commit rechecks the writer epoch. `failover report` therefore reflects the
authority-bound archived sequence, not merely local backup status.
Retention never deletes the set named by the authority head or base. A
collection pass first classifies the target from its own authority record,
before it reads the catalog. If that record cannot be read or is invalid, the
whole pass is refused (`writer_authority_unavailable` or
`writer_authority_invalid`) and nothing changes; earlier versions still
finished deletes in progress and removed stale staging sets in that case. A
DD-009 managed target is never collected (`cloud_backup_collection_disabled`);
see the refusal codes below. A version older than this refusal ignores the
managed markers, so never run collection on a managed prefix from one.

A DD-009 disposable writer's live attempt reclaims only its own superseded
snapshot spools (decision 31(c)). Once a later snapshot of the same attempt
is published and its head receipt confirmed, the previous confirmed spool is
journaled in the attempt's work journal. Then the writer's ownership is
rechecked, and the spool is checked to be the file it copied immediately
before it is unlinked. It logs
`writer_spool_reclaimed`. A refusal logs `writer_spool_retained` with the
reason `journal`, `fence`, `identity` or `unlink`, and keeps that spool for
the attempt's life. The latest confirmed spool stays, and so does every
spool whose snapshot failed, stayed unknown or was never confirmed. Nothing
else is removed, and a dead attempt's files are never touched. A disposable
writer whose archive runtime has no work port refuses every archive step
with 503 `writer_attempt_work_unavailable` before any effect, so it takes no
spool and its data latch stays closed.

For an **admin-directory writer**, configure cloud backup with
`PUT /v1/admin/cloud-backup` before initializing authority:
`authority init --installation-id` must use the `installation_id` shown by
`GET /v1/admin/cloud-backup`.

For a **gateway-trust writer**, `VLITE_ADMIN_DIR` is prohibited. Use the
writer-only `--archive-policy-file <json>` together with
`--serve-mode writer --authority-target-file <json>`. There is no policy
environment variable or additional REST configuration route. The file is the
existing cloud-backup policy JSON, capped at 64 KiB; unknown fields, invalid
targets, out-of-range settings, `enabled:false`, and missing/disabled
`archive.enabled` refuse startup before listening with
`invalid_arguments: archive_policy_invalid`. It cannot be combined with an
admin directory: admin-directory writers must keep using the REST path.

The exact gateway-trust startup order is:

1. Prepare the durable v4/v5 database and record its lineage, then stop the
   preparatory server. Choose a **16-character lowercase hexadecimal**
   installation id (the backup runtime's format) and a scope id.
2. Run `authority init --target-file <archive-target.json>
   --installation-id <chosen-id> --scope-id <scope> --lineage <lineage>`.
   Authority initialization comes **before** the policy-enabled writer;
   neither its startup nor the policy file creates authority.
3. Mount the matching archive target and enabled policy JSON (in ACA,
   `/run/vlite/archive-target.json` and `/run/vlite/archive-policy.json`),
   then start the writer with both file flags and `--gateway-trust-file`.
   Startup validates the policy, restores/claims authority, and opens private
   state in `<database path>.cloud-backup/` (owner-only on Unix). It seeds
   `installation-id` from the authority record before configuring the policy;
   an existing different id refuses with
   `writer_authority_installation_mismatch`.
4. By default, after router construction, startup attempts one initial snapshot on a
   blocking worker if the runtime has no published set, even when the regular
   snapshot interval is days. Success/failure is logged to stderr; failure
   does not stop serving, remains visible in cloud-backup status, and is
   retried by scheduling. An existing published set skips this initial run.
   Restarts still require the explicit failover above; the next scheduled
   archive tick publishes a new epoch's base before extending its archive.

**Experimental encrypted writer: archive before acknowledgement.** Add
`--archive-before-ack` to a legacy authority writer with the policy file,
an encryption key and explicit `--durability full`. The option is off by
default. It requires REST, no admin directory and no automatic index
maintenance. The managed encrypted `disposable-v1` launch requires the
same option; a standalone disposable launch cannot use it. Instead of step 4, each
start must publish a fresh encrypted snapshot for the current epoch and
policy before binding the data listener, even with retained backup state.
A failure after claiming authority may leave a claimed writer. Inspect `authority show`
and follow the manual recovery procedure; do not clear the claim or assume
that a process which failed startup never claimed it.

The supported mutations are vector writes (including named vectors,
configuration, metadata and batches), collection creation, deletion and
settings, key-value entry and batch changes, and graph creation, deletion,
batch and schema changes. Other mutations, including imports, administrative
jobs, memory writes and login, are refused with `403 archive_ack_unsupported`.
Use the mounted credentials or gateway. Reads are not a promise of immediate
visibility on a separate reader.

The writer checks the current encrypted archive, live header, lineage,
policy and sequence before changing data. A competing backup or publication
can return `409 cloud_backup_busy` before the write. After local sync, the
writer withholds new data reads, writes and readiness while publishing the
checkpoint. A group shares one publication through its last commit. The
writer confirms the exact head against authority before returning success.
This adds Blob operations to write latency. At archive or segment limits,
or when log history is no longer available, a full snapshot can be required.
The check relies on durable, immutable archive objects; it does not download
and replay all prior data for each request.

If a commit or its publication cannot be confirmed, treat
`502 write_outcome_unknown` or a disconnect as **possibly committed**.
Do not automatically replay the mutation. The writer stops on uncertain
publication; reconcile the actual archive head and stopped source before
manual transfer. Transfer and publication contend on the same authority
record. This does not retract a response approved before transfer, prove
exclusive access to an Azure Files mount or qualify ACA failover.

For example, the policy (target fields must match the mounted authority target):

```json
{
  "target": {
    "account": "exampleaccount",
    "container": "archive-data",
    "coordination_container": "archive-coordination",
    "prefix": "tenant/",
    "auth": "managed_identity",
    "client_id": "<writer-managed-identity-client-id>"
  },
  "enabled": true,
  "interval_secs": 3600,
  "archive": { "enabled": true, "interval_secs": 300 }
}
```

In either configuration path, the backup target's account, container,
coordination container, prefix and endpoint must match the authority target.
Authentication mode and managed-identity client id are not part of that comparison.
Policy updates and each publish/archive refuse mismatches with HTTP 409
`writer_authority_target_mismatch` or
`writer_authority_installation_mismatch`, before uploading anything.
A concurrent head change returns HTTP 409 `writer_rebase_required`; the next
cycle takes a new snapshot rather than retrying the stale head observation.
Without authority, snapshot and checkpoint publication remain unchanged.

### Publish a disposable writer's seed (DD-009, offline)

`authority seed-publish` gives a new `disposable-v1` target its first head
without a writer process. In an existing staging directory it creates an
unencrypted, empty V5 seed database and its seed receipt. It creates the
authority if absent, with the seed's lineage and the `disposable-v1` profile,
claims it once at E=1 and publishes the seed through the ordinary HA set
protocol. It then prints the publication receipt
(`vlite.tenant-seed-publish-receipt/1`: `seed_receipt_digest`, the claim's
`writer_id` and `epoch`, and the `head`), and writes the same receipt
create-only as `<seed-id>.seed-publish-receipt.json` in the staging directory.
It starts no writer and binds no listener.

For a **fresh** seed only, add both `--tenant-id <32 lowercase hex>` and
`--approve-no-readers absent-v1` to explicitly capture an immutable ABSENT
origin policy before seeding. This returns a separate strict `/2`
publication receipt and retains the approval request, exact engine receipt,
finalized intent, publication receipt and authorization under the connected
coordination prefix's `seed-origins/v1/<tenant>/`. Success requires final
authorization readback and historical seed-publication verification.
Neither option is valid on another authority verb. Omitting both retains
the ordinary `/1` path; it does not authorize ABSENT closure. Approval
cannot be added to an existing seed or authority, and an approved origin
cannot resume without the same explicit pair. Preserve disputed artifacts;
never backfill or overwrite evidence. This is C1 only: WP-B4's authenticated
tenant provenance and C2-C6 remain required. Gates stay **NOT PASSED**.
Approved local database, engine receipt and `/2` receipt live under
`<staging>/<seed-id>.seed-absent-v1-<d>/`, where `<d>` is the first 32 lowercase hex characters of SHA-256 of the canonical approval-request bytes, not the legacy top-level paths.
Any retained origin object, even an orphan request from a refused attempt,
permanently blocks legacy publication/recovery on that prefix; there is no
in-product cleanup.

```powershell
vlite-server authority seed-publish --target-file C:\private\authority-target.json `
  --installation-id <installation-id> --scope-id <scope-id> `
  --archive-policy-file C:\private\archive-policy.json `
  --staging-dir C:\private\seed-staging --seed-id <32 lowercase hex> --dimensions <n>
```

- The lineage and the writer ID are outputs of the protocol, so neither is a
  flag. Encrypted seeds are not supported.
- `--archive-policy-file` is the disposable writer's own policy, admitted as
  its start admits it: enabled with `archive.enabled`, the authority target,
  and a `disposable_writer` budget. A refusal
  (`invalid_arguments: archive_policy_invalid` or
  `writer_authority_target_mismatch`) comes before anything is seeded or
  written. The seed set records that policy.
- A lifecycle guard that holds writes refuses before the claim
  (`lifecycle_write_disabled`).
- A rerun resumes after any interruption. An existing seed is verified, never
  overwritten, and a published seed head reconstructs the receipt without a
  second claim. A partial seed (`seed_artifact_unverified`) is kept; use a new
  staging directory or seed ID, which is a new lineage.
- The seed claim is cleared only by the managed transfer at T, which makes the
  seed head the base a disposable writer restores. Never clear or replace the
  writer directly.

## Measure a disposable writer's image volume (DD-009, read-only)

Run `vlite-server writer-image-probe --writer-image-root <dir>` as a run-owned
job with the writer's binary, image and volume specification. It reads no
environment variables, authority record or capacity file. The required flag
is accepted exactly once; there are no other flags or environment fallbacks.
The directory is never created: an existing root must be a real directory,
not a symlink; otherwise exactly its immediate parent must already be a real,
non-symlink directory. The probe creates, writes, locks and renames nothing.

Success prints one compact JSON line with schema
`vlite.writer-image-measurement/1`, `platform` (OS, architecture, filesystem,
and lowercase SHA-256 of the running executable), and `volume` (`measured`,
`total_bytes`, `available_bytes`, `total_inodes`, `available_inodes`).
`measured` is `root` or `parent`. Linux uses the measured directory's
`fstatvfs`: byte counts use `f_frsize`, and availability uses unprivileged
`f_bavail` and `f_favail`, not privileged free space. Zero block size, zero
total inodes, overflow or any unobservable value is refused, never replaced
with zero. Other platforms refuse with `writer_image_measurement_unavailable`
(`Linux statvfs required`).

The S8 generator copies `platform` into its capacity document and must refuse
a binary, OS or architecture mismatch with phase 1. A `disposable-v1` writer
start requires that document through `--writer-image-capacity-file <json>`
(flag only, no environment variable) and refuses with
`writer_image_capacity_invalid` (409) a document that is not this binary's
measured profile on the root's filesystem. This measurement is not a
capacity budget, writer admission, or qualification result. Errors print
`{"error":"<code>: <message>"}` on stderr and exit 1: `invalid_arguments`
(400 if mapped), `writer_image_root_unverified` (409), or
`writer_image_measurement_unavailable` (503). Success exits 0.
A database named `writer-image-probe` needs a `./` path prefix.

### Exercise an encrypted archive on a separate scratch volume

Use the actual Linux writer executable with a run-owned, empty scratch
directory on the proposed storage class. Never use a running writer's volume.
Read the epoch and revision with `authority show` and supply the original
encryption key through the existing file or environment mechanism:

```text
vlite-server maintenance measure-image --target-file <archive-target.json>
  --work-dir <empty-dir> --scratch-bytes <limit>
  --expected-epoch <epoch> --expected-revision <revision>
  --encryption-key-file <path>
  [--writer-image-capacity-file <capacity.json> --archive-policy-file <policy.json>]
```

For the local emulator only, also provide `--shared-key-file`. The command
uses the serving head or an unclaimed recovering base, including any archived
checkpoints. It needs archive reads and temporary reader-pin access. Before
downloading, the scratch limit and available bytes must cover three copies
of the database plus replay growth, the bundle and the restore margin.
After pinning, before replay and at each sample, the command rechecks the
private directory's allocated blocks plus the remaining payload against
the limit. It also checks free bytes (including the restore margin) and
free inodes for the remaining files. If they no longer fit, it returns
`writer_image_space_insufficient` rather than reporting a successful exercise.
The job authenticates the restored ciphertext, rereads the opened image and
verifies two simultaneous snapshot copies. It removes its private scratch
directory and releases its pin. If interrupted, inspect retained files and
pins before retrying; never assume that age proves they are unused.

To check a proposed `disposable-v1` replacement, supply **both** optional
files. The policy must match the archive target, enable archival and set
positive `disposable_writer.max_unarchived_commits` and
`disposable_writer.max_unarchived_bytes`. The latter is the growth window.
Omit both files for a scratch-only exercise.

Before creating a reader pin or downloading the database, the command
reads the manifest and any checkpoint index. It charges the full encoded
segment lengths, not just the bytes replay will append. It checks the
restore envelope, executable and platform, then opens a fresh capacity
ledger under scratch. The writer's startup checks use that volume's
allocated blocks, free bytes and inodes to check restore, claim, baseline
publication and first-write headroom. The ledger is removed before replay.
The exercise continues to enforce the candidate budget and free reserve
as well as the separate scratch limit.

On success, `replacement_check` reports `writer_profile` (`disposable-v1`),
`capacity_file_sha256`, `growth_bytes`, `budget_bytes` and
`restart_budget_bytes`. The last field is a logical floor for restarting
this archive with the proposed envelope and overhead, not a reservation
or a guarantee that another write fits. Free reserve is additional.
The top-level `writer_profile` still describes the source (`null` for
Legacy). The check does not attest the input measurement, replace the
controller's seed-only `capacity_trial` or enable encrypted writer startup.
`qualified` remains `false`.

`vlite.encrypted-image-exercise/1` reports the executable and filesystem,
archive identity and sizes, and the caller's `scratch_limit_bytes`. Each
sample includes `allocated_bytes` for files, `scratch_used_bytes` for the
whole private directory including its own blocks, `scratch_used_inodes`,
`files`, `available_bytes` and `available_inodes`. `scratch_used_inodes`
counts distinct inodes found by the same bounded, single-device walk that
sums the blocks. It includes the private directory and counts a hardlinked
file once. A sample whose files do not each have their own inode, such as a
spool hardlinked to the image, is refused with
`writer_authority_base_mismatch`. The count is null, and this check is
skipped, only when a test or fault-barrier build injects the measurement.

`resource_samples` records `pinned`, `fetched`, `replayed`, `restored`
(verified open), `first_spool` and `retained_pair` in order. `elapsed_us`
is cumulative Linux boot-clock time from pin verification, including
intervening checks and sampling, not total startup or request latency.
Each phase includes `scratch_used_bytes`, `scratch_used_inodes`,
`available_bytes` and `available_inodes`. The last three phases reuse the
same disk readings as `samples`. The replay reading precedes the verified
open and does not certify the size of the two remaining copies.
`rss_bytes` and `hwm_bytes` are process RSS and process high-water RSS.
`cgroup` reports `version`, `current_bytes`, `peak_bytes` and the group's
finite `limit_bytes` from the Linux memory controller (v1 takes precedence
over v2). A v2 `max` or v1 unlimited sentinel yields a null limit. A parent
can constrain the group further. On v1, `failcnt` counts limit hits, not
kills, and `oom_kill` is read from `memory.oom_control` when available.
On v2, `oom`, `oom_kill` and `oom_group_kill` are cumulative counters from
`memory.events` and can include descendants.
The probe resolves `/proc/self/cgroup` relative to the controller root
in `/proc/self/mountinfo`. If the mount already starts at the process's
group, it reads there; otherwise it descends only by the remaining path
components. Missing or ambiguous mounts, a mismatched root or controller,
or failure to find the process in `cgroup.procs` both before and after
sampling yields null, not the parent's counters.
Unavailable or malformed readings are null, not zero. Peaks and events can
predate the exercise; group counters can include other processes and file
cache. No counters are reset. These readings are separate from the capacity
measurement digest.

These are **samples, not upper bounds**. The
command does not impose a filesystem quota. It never claims
authority, installs an image, serves requests or publishes a snapshot. It
does not measure a writer's journal, upload failures or ongoing growth,
and does not substitute for approved capacity or ACA qualification.

**Encrypted recovery on ACA (diagnostic only).** On 2026-12-22, a West US 2
Consumption Job (`0cc4323cb53345ca827590fe34c02d3b`, build `ba2677ff`)
ran one replica with 1 CPU, 2 GiB and an ext4 `EmptyDir` at `/data`.
An encrypted Legacy writer started with 32,000 synthetic vectors and
acknowledged five more writes synchronously. The harness killed the writer
after the last acknowledgement, hashed and removed the original database,
then transferred authority manually. The loss report remained `unknown`:
it had no independent stopped-source position.

Before the replacement claimed epoch 2, `measure-image` replayed the
epoch-1 base through sequence 69 at both 128 MiB and the exact 99,390,959-byte
scratch limit. One byte less returned `writer_image_space_insufficient`.
The authority and archive owner stayed unchanged. The exact-limit exercise
used 32,284,672 allocated scratch bytes and four inodes with both spools
retained. All six phases reported process memory; the per-phase cgroup
readings were null. The replacement published a new baseline and returned
ready about 1.54 seconds after process launch, **not** after the original
failure. Its 10,759,216-byte ciphertext matched the original SHA-256.
Eight vector reads, including all five new records, and exact and
approximate searches succeeded. Both test prefixes were verified empty
and the Job was removed. This tests a fresh path within one replica,
not loss of the replica, an effective storage quota or a managed deployment.

**Checkpointed replacement on ACA (diagnostic only).** On 2026-12-23,
West US 2 Consumption Job `fd618b23ddee406fba386d7b418a2191` used the
ordinary server from `5a300666`, managed Blob storage and one 1 CPU,
2 GiB replica with ext4 `EmptyDir`. The harness killed an encrypted
Legacy writer immediately after the fifth synchronous acknowledgement
on a 32,000-vector baseline. After removing the source database and
manually transferring authority, it checked the proposed `disposable-v1`
profile against the unclaimed epoch-2 base at sequence 69.

The 10,757,216-byte baseline grew by 2,000 bytes, but admission charged
all 2,900 encoded checkpoint bytes. With a 1 MiB growth window, 2 MiB
overhead and separate 8 MiB free reserve, the command accepted a
125,075,228-byte logical restart budget and 99,390,959-byte scratch limit
together. Reducing the restart budget, replay ceiling or scratch limit
individually by one byte returned `writer_image_space_insufficient`.
The replay-ceiling test used the larger 184 MiB candidate budget.

All six phases verified cgroup v1 membership and a 2 GiB memory limit.
The group peak was 102,830,080 bytes, with no limit hits or OOM kills.
Both retained spools and the restored database occupied 32,284,672
scratch bytes and four inodes. Across the run, 301 samples of `/data`
at a nominal 50 ms interval observed up to 32,342,016 allocated bytes
and 20 inodes; the longest gap was 64.6 ms. Transient peaks are unknown.

A fresh **Legacy** process became ready 1.47 seconds after launch,
published a distinct baseline and recovered byte-identical ciphertext.
All five acknowledged records were present. The formal loss report was
still `unknown` without an independent stopped-source position. Exact
search worked immediately. `approximate_ready` returned `409 index_not_ready`
until an approximate search rebuilt the index. The Job exited without
restarts, verified both test prefixes empty and was removed. This was
not a replica failover, an effective quota measurement or a serving
`disposable-v1` deployment.

**Container memory layout.** A separate diagnostic Job in the same region
(`1b121107a5f44e1c9251c4629e454aa8`) found a v1 memory mount rooted at
the process's own two-component cgroup path. Appending the full path
returned `ENOENT`. Reading at the mountpoint verified membership and
reported a 2 GiB memory limit. This was a Python layout probe, not a
measurement by the updated server. It does not fill in the missing
samples from the earlier recovery run.

**Temporary storage visibility (diagnostic only).** On 2026-12-23, a
West US 2 Consumption app without an identity (`4076735251cc46759edb53706314fbe3`,
0.5 CPU, 1 GiB) held 102,027,264 bytes in `EmptyDir` and 8,388,608 bytes
in its writable layer simultaneously. Allocated blocks and readback hashes
matched for both files, with no restarts. Both paths reported a filesystem
size of 21,039,001,600 bytes. ARM reported `ephemeralStorage: "2Gi"` for
the app, not the revision. Neither number measures an enforced replica limit.

None of the 31 Azure Monitor metric definitions or live replica/container
fields reported temporary storage usage or quota. The storage detector
mentions evictions but could not verify the environment for either the
default window or an explicit window after creation. This does not rule
out eviction. The test used marker files, not an encrypted writer. The
revision drained to zero replicas, the app was deleted at 06:05:54 UTC
and the protected inventory matched its baseline. The 13-record evidence
seal has SHA-256 `182f8887eeaa7ce74ce919505cc1dfba90f171939e9773818c648a9f881112d9`.

## Planned or unplanned writer failover

**When:** preparing a manual handoff after maintenance or writer loss in an
approved isolated exercise. **Prerequisites:** existing valid authority,
access to its coordination target, archive verification, exclusive operator
control, and infrastructure proof that the old writer cannot run.

For planned work, first stop client writes, quiesce/flush the writer using
the existing shutdown procedure, and capture its final observed sequence/time
and archive status if available. For unplanned loss, missing observations
mean unknown loss, not zero loss.

An epoch change alone cannot prevent a late acknowledgement. In a local
fault-injection drill, the old writer paused after its final authority
check, then returned 204 after the successor began serving. The successor
did not have that write. Reconcile client acknowledgements against the
recovered data; do not replay a write just because the connection closed.

Publishing a higher directory epoch is not a fleet-wide fence. Check the
published generation on **every** serving gateway. A disconnected gateway
can still forward an old writer's pending success while its previous
snapshot is within `s_ctl_ms`. Once it sees the higher epoch or its snapshot
expires, it returns 502 `write_outcome_unknown` instead. Neither response
proves that the write reached the recovery archive.

Deactivate **all** old writer revisions, wait for **every** revision to have
zero replicas, and re-enumerate to confirm they remain stopped. Follow the
[deployment stop requirements](../deploy/azure-container-apps/ha/README.md#private-material-and-intended-reconciliation).
Do not treat one replica, single-revision mode, a dead process, or an expired
lease as fencing. Never acknowledge zero based only on app scale settings.

Exact usage:

```text
vlite-server failover report|execute --target-file <json> [--shared-key-file <path>] [--archive-status-file <json>] [--observed-sequence <n> --observed-unix-ms <ms>] [execute only, all required: --ack-report-id <id> --expected-epoch <n> --expected-revision <rev> --old-replicas <n>] [execute only, required on a bound authority: --authority-binding <32 lowercase hex>]; unqualified automatic failover (GATE-005 open, off by default): vlite-server failover auto --config <json> | failover policy show|enable|disable --target-file <json>
```

After confirming the stop, obtain and privately retain the report:

```powershell
vlite-server failover report --target-file C:\private\authority-target.json
```

Read both `report` and `text`. Check scope, lineage, epoch, revision,
archived position and disclosed loss. The authority's durable head is the
recovery boundary; a newer status checkpoint is not authority evidence.
Commits after the archived position are lost. An observation only measures
loss at that position; later loss can still be unknown.

If available, add `--archive-status-file C:\private\archive-status.json`
(the archive status object only, at most 64 KiB), and the paired
`--observed-sequence <n> --observed-unix-ms <ms>`. Use the **identical**
optional inputs for report and execute, or the acknowledgement changes.
Do not invent observations or replace unknown values with zero.

Only after explicitly accepting that exact loss report:

```powershell
vlite-server failover execute --target-file C:\private\authority-target.json `
  --ack-report-id <report.report_id> --expected-epoch <report.epoch> `
  --expected-revision <report.revision> --old-replicas 0
```

The acknowledgement is the exact `report_id`, epoch and revision, not a
general approval string. `--old-replicas 0` is an operator assertion; the
command does not inspect Azure. It refuses nonzero replicas with
`failover_fence_unconfirmed`, mismatches with `failover_ack_mismatch`, and
changed authority with `failover_report_stale` or `failover_conflict`.
For `failover_indeterminate`, inspect authority before any retry; never
blindly repeat a potentially successful transfer.

Both `report` and `execute` first classify the target from one read of its
authority record, before they change anything. A managed DD-009 target (its
record was created with the `disposable-v1` writer profile, for example by
`authority init --writer-profile disposable-v1`) is refused with
`failover_managed_target`: only its lifecycle operation may transfer its
authority. Move it with the
[managed transfer verbs](#transfer-a-managed-targets-writer-dd-009-command-line-only)
instead, and do not work around the refusal with a manual transfer. Which
unavailable code you get depends on which store call failed:

- `failover_profile_unavailable`: the classification read itself failed.
  Nothing was changed; restore access to the authority store before trying
  again.
- `failover_authority_unavailable`: the classification read succeeded, but a
  later read of the same record (the report's, or execute's re-read before its
  transfer) failed, or the store refused the transfer write. Nothing was
  transferred; inspect authority before retrying.
- `failover_authority_missing` and `failover_authority_invalid` keep their
  meaning: there is no record, or it does not parse or validate (an unknown
  writer profile included).

**Verify:** successful JSON contains `result.record` and `result.etag`.
The record has an incremented epoch, a new revision, phase `recovering`,
no writer ID, and the previous archived head as its base. Execute itself does
**not** restore, claim, start, route to, or enable serving on a new writer.
Start the replacement with the same authority target. Before opening its
database it pins and downloads the base, verifies the HA manifest, scope,
lineage and immutable index/chain, and replays exactly to `base.sequence`.
It syncs the staged file, moves an existing database aside using a no-replace
rename to `<database>.superseded-epoch<base.epoch>`, installs the restored
file and syncs its parent directory. On a normal return, including a reported
restore error, the writer attempts to release its operation pin and remove
its private staging directory. A pin release error is reported.
On Linux, this restore refuses a directly mounted SMB/CIFS parent, or a parent
whose filesystem type cannot be determined, with `writer_authority_unavailable`:
the Linux SMB client cannot guarantee no replacement against another client.
This check does not qualify overlay-on-CIFS or other network filesystems.
An existing superseded path refuses startup.
Disposable ANN caches are removed so no stale cache is loaded.
Only then does the writer claim the observed epoch, with no CAS retry.
The compare-and-swap picks **one winner** among eligible writers.
On an unbound target, a restarted predecessor that meets the same restore
and claim checks could win instead. To bind the next epoch, supply a fresh
`--authority-binding` to `failover execute` and only to the intended
replacement writer. Verify `result.record.binding` before starting it.
On a bound target, omission and reuse of the current marker are refused.
Never recycle earlier markers. Automatic and managed transfers cannot
replace a binding and refuse bound records. A copy of the replacement
template also has its marker: this check does not prove Azure revision
identity or exclusive file access. Keep previous writers excluded.
Commits after the verified base are not restored: they were never archived.
The superseded file preserves them for forensics only, is never served, and
operators may delete it after review. The next backup publishes a fresh HA
baseline at the new epoch. In a separately qualified recovery path,
verify restored data, sole ownership, authority, readiness,
tenant routing and a read/write check before admitting traffic;
`GET /v1/admin/serve-status` reports the claimed epoch only with authority
enabled (`null` otherwise) and is unavailable on a gateway-trusted backend,
where `authority show` reports the authority state instead; neither alone is
proof of recovery correctness.

**Recovery into an empty directory.** For an encrypted legacy writer with
`--archive-before-ack`, the local Azurite regression restores the transferred
base into a new directory without the old database or its adjacent
`.cloud-backup` state. Keep the original encryption key, authority target
and matching archive policy available separately. Without a measured
stopped-source sequence, report loss as `unknown` even if all expected
records are present. This does not qualify an ACA volume or replace the
managed installer's placement and ownership checks.

**If an encrypted legacy replacement reports a key mismatch:** keep
traffic off the replacement. For `writer_authority_base_mismatch` with
this diagnostic, check the original database key and intended archive.
Do not initialize a new database or issue another transfer to fix a key
mismatch. Verify that the same recovering epoch and base still have no
writer before starting the replacement with the correct key.

**If a legacy replacement is killed during recovery:** stop automated
restarts and keep traffic off the replacement. Check the termination
reason and memory events, then read `authority show` again. A kill can
leave a pin and a full download under `.vlite-cloud-restore-*` beside the
database. A new start creates its own staging directory; it neither reuses
the old download nor runs the offline restore command's cleanup. Account
for retained bytes as well as the next attempt's working space. The 1 GiB
archive ceiling is **not** a memory budget. Measure recovery, open and
initial archive publication together before retrying.

If the same epoch is still `recovering` with the expected base and no
writer, reconcile the interrupted attempt and prove exclusive ownership
before starting a properly sized replacement. Do not repeat the transfer.
If authority changed or is unreadable, resolve ownership first. Preserve
staging and pins for investigation; a free lock, elapsed time or a missing
replica alone does not establish that removal is safe. **Do not run an
offline cloud restore into the same parent while preserving evidence.**
Its stale-directory cleanup scans the parent, not just the requested
output. The staging name and PID do not identify a particular database
or epoch. Use a separate empty parent for an independent restore. This
is not a cleanup procedure for `disposable-v1` attempts.

**Back out:** before execute, cancel without changing authority, and resume
the old writer only after proving no handoff occurred and sole ownership
is intact. After execute or an uncertain result, leave old revisions
stopped. Do not decrement authority, overwrite it, or reactivate the old
writer as rollback.

## Automatic failover (unqualified, off by default)

> **Automatic failover is unqualified: GATE-005 has not passed.** When it is
> on, a supervisor that loses contact with the writer fences it and transfers
> authority without a person reviewing the loss report, so recent commits
> can be lost. Use it only in an approved isolated drill, never for
> production.

**When:** exercising unattended detection and transfer in an isolated
environment. **Prerequisites:** everything required for the manual
[writer failover](#planned-or-unplanned-writer-failover), plus a fence command
that reliably stops **every** old writer replica and proves it, and exactly
one operator-run supervisor per authority target. Nothing changes until the
switch is on **and** a supervisor is running.

**Switch it on or off.** One policy object beside the authority record
(`<prefix>auto-failover.json`) is the switch for every supervisor of that
target. A super administrator uses the dashboard under
**Administration → Backup & recovery → Automatic failover**, the REST route
`GET`/`PUT /v1/admin/auto-failover` on the writer (see the
[API reference](API.md#automatic-failover-unqualified-opt-in-off-by-default)), or:

```text
vlite-server failover policy show|enable|disable --target-file <json> [--shared-key-file <path>] [enable only: --expected-revision <rev> (when a policy exists) --acknowledge-unqualified true]
```

Turning it on needs the unqualified acknowledgement and the revision last
read (32 lowercase hexadecimal characters, required once a policy exists),
so two operators cannot silently overwrite each other. Turning it off needs
neither and always writes a fresh disabled revision, even if the policy is
already off or missing; this invalidates an enable based on an older
observation. It is the **kill switch**. The command-line
`failover policy disable` is the primary kill switch because it needs neither
the dashboard nor a running writer. A missing or unreadable policy counts as
off; if the store cannot be reached, supervisors hold with
`policy_unavailable` and fence nothing. Supervisors read the switch before
every probe, immediately before fencing and again after fencing. They check
it once more after building the loss report, immediately before authority
transfer. Disabling before that final check aborts promotion; a transfer
already past that check may still complete. Disabling cannot recall a fence
command that is already running.

**Run a supervisor** with a private config file of at most 64 KiB; unknown
fields are refused:

```json
{
  "target_file": "C:\\private\\authority-target.json",
  "writer_ready_url": "https://<writer-host>/ready",
  "probe_token_file": "C:\\private\\probe-token.txt",
  "probe_interval_ms": 5000,
  "probe_timeout_ms": 2000,
  "failure_threshold": 6,
  "fence_command": ["pwsh", "-NoProfile", "-File", "C:\\private\\fence-writer.ps1"],
  "promote_command": ["pwsh", "-NoProfile", "-File", "C:\\private\\start-replacement.ps1"],
  "command_timeout_ms": 300000
}
```

```powershell
vlite-server failover auto --config C:\private\auto-failover.json
```

`target_file` and `shared_key_file` (optional) are the same as for
`failover report`. `writer_ready_url` is http or https; use the writer's
`/ready`, not `/health`, which always succeeds. `/ready` needs a credential
unless the writer trusts a proxy: `probe_token_file` (optional) holds one
bearer token of any role, at most 4096 printable ASCII characters. Only
HTTP 200 with JSON `status: "ready"`, `mode: "writer"` and the expected
authority `epoch` counts as healthy. HTTP 401 or 403 holds the supervisor
with `probe_unauthorized`, a redirect with `probe_redirected`, throttling
(429) with `probe_throttled`, and a mismatched or malformed identity also
holds instead of counting as a failure. Redirects are not followed.
`probe_interval_ms` is
500 to 60000,
`probe_timeout_ms` is 100 or more and below the interval, and
`failure_threshold` is 2 to 100 consecutive failures. These are examples,
not qualified timing defaults. Each command is an argument list of 1 to 64
arguments run **without a shell**, with no standard input, a time limit
(`command_timeout_ms`, 1000 to 3600000, default 300000) and at most 64 KiB
of standard output; its standard error passes through. A command must not
leave a background process holding its standard output open. Each command
receives the writer it acts on in `VLITE_FAILOVER_EPOCH`,
`VLITE_FAILOVER_REVISION` and `VLITE_FAILOVER_WRITER_ID`; `promote_command`
also receives `VLITE_FAILOVER_NEW_EPOCH`.

Run **exactly one** supervisor per authority target; nothing stops a second
one. Turn the switch off before any planned maintenance, restart or manual
failover of the writer, or the supervisor may fence it. The switch is shared
by the target; starting multiple supervisors does not create independent
switches.

**What it does.** The supervisor counts consecutive failed probes for the
same authority epoch and revision; a healthy probe or any authority change
restarts the count. It acts only on a serving writer that it has itself seen
ready in the same epoch, so a probe URL that never reached the writer cannot
fence it; otherwise it holds with `writer_never_seen_healthy` or
`no_serving_writer`. Each tick first classifies the target from one read of
its authority record, before it reads the switch or probes: a managed DD-009
target holds with `failover_managed_target`, and a failure of that read holds
with `failover_profile_unavailable`, even while the switch is off. If the
store cannot return the switch, the tick holds with `policy_unavailable`. With
the switch on, a missing or invalid authority record, or a later failed read
of it, holds with `authority_unavailable`; with the switch off the tick
reports disabled. Every hold resets the count and fences nothing. At the
threshold it:

1. Reads the switch and the authority record again; if the switch is off it
   stops counting, and if authority changed it holds. Either way it fences
   nothing.
2. Runs `fence_command`, which must stop all old writer replicas, re-enumerate
   them and print exactly `{"old_replicas":0}`. This is the same operator
   assertion as `--old-replicas 0`: the supervisor cannot inspect Azure, so
   the fence command's proof is the safety boundary.
3. Checks the switch again.
4. Takes a loss report as `failover report` does and refuses if the epoch
   or revision changed.
5. Re-reads the switch immediately before transfer. If it is off, promotion
   aborts. This is the disable cutoff; a transfer already past this check may
   complete.
6. Runs the same transfer as `failover execute`, acknowledging that report.
7. Runs `promote_command`, if any, to start the replacement writer.

It makes **one** attempt and then exits. It never restores, verifies or
routes traffic itself; the replacement starts exactly as after a manual
`failover execute`, and the same verification applies before admitting
traffic. Supervisors log `auto_failover_started` and each changed
`auto_failover_tick` to standard error.

**Verify:** a promotion prints JSON with `state` `promoted`, `old_epoch`,
`new_epoch`, `report_id`, the full `report`, its `text`, and `standby`
(`started` or `not_configured`), and exits 0. The same JSON is logged as
`auto_failover_tick`. Retain that output and log privately and review the
disclosed loss exactly as for a manual failover. Then verify the replacement
as in [writer failover](#planned-or-unplanned-writer-failover).

If authority moved but `promote_command` failed, the supervisor exits
nonzero with `auto_failover_standby_failed`, naming both epochs and the
report; the logged tick has `standby` `start_failed`. The replacement's
state is unconfirmed: the command may have partially succeeded or timed out
after starting it. Inspect the authority and actual writer replicas before
deciding whether to start a writer manually as after `failover execute`.

Any other outcome exits nonzero with `auto_failover_aborted: <reason>`:
`fence_failed` or `fence_unconfirmed` (the fence command failed, or did not
report zero), `disabled_during_promotion`,
`policy_unavailable_during_promotion`, `report_failed`, `authority_changed`
(another operator or supervisor moved authority first), or
`transfer_failed`. After any abort the old writer may already be stopped.
After `transfer_failed` the transfer may have happened: inspect authority
before any retry; never blindly rerun the supervisor.

**Back out:** turn the switch off and stop the supervisor. Before a
transfer, resume the old writer only as the manual back-out allows. After a
promotion or an uncertain result, follow the manual back-out: leave old
revisions stopped and never decrement or overwrite authority.

## Add or replace a reader

**When:** adding isolated read capacity or replacing a stale/failed follower.
**Prerequisites:** a Published baseline and verified archive,
reader-scoped Blob permissions including operation pins, private
per-replica storage, and room for two follower generations plus staging.
Never mount the writer's database share on a reader. For an encrypted
database, start the reader with the writer's database key through the same
key options (`--encryption-key-file`, `VLITE_ENCRYPTION_KEY` or
`VLITE_ENCRYPTION_KEY_HEX`). Enrollment, following, rollover and standby then
fetch, replay and verify the encrypted HA archive with it, and both follower
slots stay encrypted. A missing or wrong key, or a key with a plaintext
archive, refuses enrollment without writing a slot.

Create `C:\private\reader-apply.json` with these fields (numbers below are
illustrative local inputs, not recommended defaults):

```json
{
  "target_file": "C:\\private\\archive-target.json",
  "follower_dir": "C:\\private\\follower",
  "capacity_bytes": 1073741824,
  "staleness_bound_ms": 60000,
  "poll_interval_ms": 1000
}
```

`target_file`, `follower_dir` and all three numeric fields are required.
`shared_key_file` is optional for the loopback emulator only. Unknown fields
and configuration over 64 KiB are refused. `follower_dir` must be absolute
without dot components. `capacity_bytes` is 1..1073741824 (1 GiB);
`staleness_bound_ms` is 1..3600000; `poll_interval_ms` is positive and
strictly below the staleness bound. These are implementation caps, not
ACA-qualified capacities.

`capacity_bytes` limits each database copy, not total disk usage or memory.
The reader checks the baseline before downloading it. Before fetching a
checkpoint bundle or its log segments, it also checks whether appending
all remaining frames would exceed the limit. An exact fit is allowed.

**Size the replica for the workload, not just the file.** A full 1 GiB
baseline needs **more than 2 GiB free** even for initial enrollment.
Before download the reader checks for twice the baseline length, plus
the recovery bundle and a 64 MiB margin. During rollover the serving
copy is still on disk when this check runs. Before replay the reader
checks for twice the remaining encoded segment bytes plus 64 MiB;
before duplicating a database it checks for one more copy plus 64 MiB.
These checks use the space available at each step, not a sum of all
steps. They skip an unavailable measurement and do not reserve space.

When rebuilding the standby after an HA rollover, the reader removes
only the disposable standby database before measuring free space. It
keeps the serving copy and its pin. If space is still short, the reader
retries without renewing freshness. Both `/ready` and direct reads can
return 503 `reader_stale` until a successful follow confirms the head.
Free space outside the follower slots; do not delete either slot by hand.

For ACA, compare those needs with the
[ephemeral storage shared by the whole replica](https://learn.microsoft.com/azure/container-apps/storage-mounts#ephemeral-storage),
including container files and `EmptyDir` volumes. For example, 0.5 vCPU
provides 2 GiB total, not 2 GiB per slot. A 1 GiB `capacity_bytes`
setting can still work with smaller files there, but it does not mean
a 1 GiB baseline will fit. Measure peak memory separately during serving,
replay, re-enrollment and index builds. A supported CPU/RAM pair and
successful enrollment alone do not establish headroom.

If a checkpoint on the current set would exceed the limit, the reader
appends none of its frames. It logs `reader_capacity_exceeded` and stops
following. `/ready` returns 503 `reader_apply_failed` immediately. Direct
reads can still see the last verified copy until its freshness expires,
then return 503 `reader_stale`. Check the required size and available
resources before re-enrolling; restarting with the same limit won't fit
the same oversized head. An HA rollover to a different set instead retries
without renewing the previous copy's freshness.

`isolated_pins` is optional (default `false`). When `true` the reader pins
with its own object `<prefix>reader-pins/<set>/<pin>.json` in the
coordination container instead of rewriting the set record, so it writes no
set record, authority or other control object and no data object
(design-tenant-provisioning ITEM-008; tested offline only). Enable it only
after every writer and janitor on the prefix runs a version that honours
reader pin objects: an older janitor ignores them and could collect a
non-head set the reader still follows. Azure RBAC/ABAC scoping of a grant to
that path is **not qualified**; this setting narrows what the reader needs,
not what a grant permits. Enrollment in this mode replaces only its own
reader pin objects; a record pin from earlier legacy runs stays until
removed. The forced-unpin route does not see reader pin objects.

With both `isolated_pins` and a strict `enrollment_target`, startup
creates a temporary operation pin, reads it back, deletes it and checks
that it is gone **before replacing either follower slot**. Each strict
release uses `If-Match` with the pin's original ETag (the observed ETag
for abandoned pins on restart). Cleanup never retries with a replacement
version or falls back to an unconditional delete. When a pin write has an
unknown outcome, `cloud_reader_pin_withdraw_failed` with
`reader_pin_version_unknown` reports possible cleanup debt. An identical
readback cannot prove which version the reader created. A refused delete
stops enrollment even on a clean replica. After permissions take
effect, restart with the same replica identity to release its stranded pin.
For a retired replica use the stopped-replica recovery procedure. This
check exercises the required operations, not the limits of the grant.

`New-VLiteHaReaderStorageGrants` (`deploy/azure-container-apps/ha/templates.ps1`)
is an offline, pure builder for the proposed per-tenant reader grants on the
existing storage account. By default it returns one custom pin-writer role and two
condition-version 2.0 assignments for the reader identity. The custom role
has blob data actions only (read/write/add/delete) and no control-plane
actions, so no container delete/write. Its name and GUID are derived
deterministically from the resource group. Each assignment also has a
deterministic GUID `name`, derived from its lowercased scope, principal ID and
role definition ID, so rebuilding the template yields the same role definition
and assignment names. On the coordination container it allows writes and deletes only
under `<prefix>reader-pins/`. The data container uses the built-in Storage
Blob Data Reader role with reads only. Both assignments allow reads only under
`<prefix>`, and lists only when the request prefix starts with `<prefix>`.
User delegation keys are a storage-account-level action, so these
container-scoped assignments cannot mint them. The builder requires
managed-identity targets, refuses `shared_key_file`, and refuses a sibling
tenant prefix that nests with (or equals) this one, or any input with a
trailing newline. The sibling list is asserted by the operator
(`sibling_inventory:"operator_asserted_complete"`), not discovered.

For a paired encrypted reader, pass the generated **reader** file contents
from `archive-target.json` as `-Target` and `control-target.json` as
`-ControlProjection`, not the location-only inputs to the generator. Both
must use the same account, managed identity `client_id` (lowercase GUID)
and `tenants/<deployment>/` namespace, with separate archive and control
containers. Their full prefixes may differ. This adds one Storage Blob Data
Reader assignment on the control coordination container (or the control
data container if coordination is omitted). It permits a read of exactly
`<control-prefix>control/projection.json`, without listing. Use the full
control prefix even when it already ends in `control/`. Without this option
the builder does not check `client_id` or grant control access.

`-PrincipalId` is the reader service principal's **object ID**, not the
client ID. The template cannot verify their association or exclude additional
inherited permissions. The controller requires authenticated evidence of
the exact object read, not read or list permission on a control prefix.
Readers of one tenant are cooperative: any of them can create or delete that
tenant's pin objects, so a stale-pin TTL or lease and a per-reader pin segment
remain follow-ups. It invokes nothing and its result reports
`offline_template_effective_access_unqualified`. Azure enforcement of these
conditions, whether every reader list carries the prefix, role-assignment
propagation and mount behaviour are all unqualified, and present reader fleets
still refuse `pin_scope_unproven`.

If Azure reports `RoleDefinitionLimitExceeded`, stop before assigning
the reader role for a tenant. The [custom role limit](https://learn.microsoft.com/azure/role-based-access-control/troubleshoot-limits#symptom---no-more-role-definitions-can-be-created)
is directory-wide. Ask the directory administrator for capacity for the
data-only pin role. Do not substitute Storage Blob Data Contributor on
shared or tenant storage: Blob path conditions cannot prevent it from
changing or deleting the coordination container.
Being able to create a new pin does not mean the reader can release it.

**Disposable tests only.** To rehearse without creating a role definition,
pass `-DisposableTestCoordinationScope` to `New-VLiteHaReaderStorageGrants`
with the exact, case-sensitive ARM ID of a new `ha-test-<32 lowercase hex>`
coordination container. Supply `-SiblingPrefixes @()` and a separate
`-ControlProjection`. Verify ownership, private access, an empty container
and no other tenants before assigning anything. The builder checks the
name and inputs, not Azure inventory. Use only synthetic data and a fresh
test identity. Revoke its assignments before removing the test resources.

The test template uses Storage Blob Data Contributor **only** at that
container, keeps the pin, read and list conditions, and excludes Blob moves.
The archive data and control projection grants stay read-only. The result
has schema `vlite-ha-reader-storage-test-grants/1`, `roleDefinition: null`
and qualification `disposable_test_only_container_management_unqualified`.
There is no automatic fallback. This template cannot prove effective
access or authorize managed reader deployment.

**Scoped Blob trial (2026-12-27 UTC).** The test directory refused the
custom role. A separate synthetic workload with narrower grants could
read and list the tenant archive, read the exact control projection and
create a pin. It could not delete that pin. Root and sibling listings
and writes to set records and authority were denied. The first replica
saw partially propagated grants; the results above are from a fresh
replica. This was not VLite enrollment or a complete permissions check.
The temporary apps, grants, identities and containers were removed.

**Disposable reader trial (2026-12-27 UTC, West US 2, `1d971c`).** A private
ACA app ran `vlite-server` against a synthetic, unencrypted archive.
The fixture publisher needed a fresh replica with unchanged grants after
an initial readback failed. All 40 Blob checks then matched, including 25
expected access denials. Deleting a replaced pin with its old ETag returned
412; deleting the current version returned 202 and a subsequent GET returned
404. The strict reader replayed the baseline at sequence 4 through checkpoint
6 and refused writes. After an identical-byte pin replacement, readiness
returned 503 after 513 ms. The last successful direct read had a reported
age of 9,959 ms; the first `reader_stale` refusal reported 10,161 ms.
Shutdown preserved the replacement. Restarting the process on the same
replica cleared the abandoned pin, replayed the checkpoint and released
the new pin on shutdown. Both apps drained to zero before removal and the
original Azure inventory was restored. This was not a live encrypted writer
and reader pair, a production freshness guarantee or a managed failover.

The positional served path must be exactly
`<follower_dir>\reader-a\database.vlite`; the second private slot is
`<follower_dir>\reader-b`. Enrollment replaces the two slot directories:
use a dedicated follower directory, never a recovery copy to preserve.
With `VLITE_AUTH_TOKEN_FILE` set to the mounted private token file:

```powershell
vlite-server C:\private\follower\reader-a\database.vlite `
  --serve-mode reader --reader-apply-file C:\private\reader-apply.json
```

For a gateway-trusted reader, also supply
`--gateway-trust-file C:\private\reader-trust.json`, with the reader's
audience/control configuration. Do not set `VLITE_ADMIN_DIR`, create flags,
durability flags, group commit, ANN snapshots or gRPC on a reader.
Enrollment selects the newest Published set, pins the whole set, follows
verified history and swaps read-only generations.
When a writer authority exists in the target's coordination container, the
reader instead follows the set named by the authority head (or its frozen
base during a prepared transfer) and applies only checkpoints committed by
that head. A non-HA or mismatched manifest is refused with
`reader_apply_reseed_required`; an authority naming no set is
`reader_apply_no_set`. Without an authority, enrollment is unchanged.
An enrollment failure exits the process before it serves HTTP.

**Verify:** require `/ready` success and an authorized read of expected data.
Inspect administrator-only `/v1/admin/serve-status` for `mode: reader`,
`read_only`, lineage, binding generation and `reader` progress:
`applied_sequence`, `age_ms`, `bound_ms`, `stale`, `failed`.
A gateway-trusted reader grants only scoped tenant roles, so this route is
unavailable there. Use `/ready`, authorized reads, the freshness headers
below and private logs, and record the missing admin evidence as a
qualification gap. Do not expose the backend, add admin secrets or disable
trust to obtain it.
Authenticated reader responses carry `x-vlite-lineage`,
`x-vlite-binding-generation`, `x-vlite-applied-sequence` and
`x-vlite-applied-age-ms`. An HA reader also sends `x-vlite-epoch`, the epoch
of the archived head it follows, once known; the gateway falls back to the
writer when that stamp is missing or older than the tenant's epoch. Age is
since the last confirmation of the archived head, **not** writer-commit lag.
Sequence is withheld when memory bindings
block metrics; lineage/age can be absent before available. Anonymous probes
and authentication failures get none of these headers. They provide no
position token or read-your-writes guarantee.

**Check search separately.** A reader can pass `/ready` and return the
correct exact result while `approximate_ready` returns 409 `index_not_ready`.
The HNSW graph belongs to the open database handle. A reader swap opens a
new handle; the writer's index build does not warm it. The gateway forwards
a correctly stamped reader's 409 rather than retrying at the writer.
For a nonempty collection, probe the intended metric with positive `k`.
Use `exact` without `ef_search` if an exact scan fits the workload. An
authorized `approximate` query can build the graph on the reader it reaches,
but may block other work and does not warm the fleet. Scoped callers need
`search_build` as well as `search`; do not expand grants to pass a probe.
Recheck after a swap, not just at enrollment. Even a new baseline at the
same applied sequence can replace a warm handle with a cold one.

No freshness confirmation or age beyond the bound causes 503 `reader_stale`
for readiness and authorized reads. A read admitted at the bound can still
expire while it runs. A read waiting for a database swap uses the sequence,
epoch and confirmation of the copy it actually reads. The final check and
response headers age that observation to completion; a later confirmation
cannot extend it. A request that needs a second database access after the
sequence or epoch changes returns 503 `reader_stale` instead of combining
positions. During strict incremental follow, the new position is unconfirmed
until the post-swap authority check succeeds. Strict isolated readers
also recheck the published set, installation, manifest and their own
operation pin after enrollment or rollover I/O, before each confirmation
or swap and after an incremental swap. Neither a record pin with the same
ID nor a rewrite with identical bytes can replace the acquired Blob version.
The last authority read follows the pin check. A transient read failure
does not refresh the last confirmation. An unconfirmed new position or
an expired previous confirmation returns `reader_stale`. If the same
writer publishes another checkpoint during either check, the reader verifies that it extends the
selected history, keeps its pin and retries from that newer checkpoint
without refreshing the old confirmation. A concurrent write is not a
reason to re-enroll. A changed claim or divergent history cannot use
this retry path.
A permanently failed follower fails
readiness with 503 `reader_apply_failed`; inspect private logs for the
reason. Without an authority, a newer published baseline requires
re-enrollment. With an HA authority, the reader can switch to a verified,
nonregressing baseline in the standby slot without a restart.
A frozen base is not a freshness confirmation. A running HA reader keeps
its previous confirmation and becomes stale **beyond** the configured
bound. A non-strict reader enrolling or restarting on the frozen base keeps
its verified sequence and epoch but has no confirmation (`age_ms: null`).
Readiness and authorized reads return 503 `reader_stale` until it verifies
a serving head. Repeated enrollment cannot reset the clock. Strict
enrollment does not use a frozen base. A transient authority read failure
is retried without advancing; a
removed authority fails the follower with `writer_authority_missing`.
A sequence regression within the same set requires re-enrollment.

**Local freshness clock.** On Linux, reader confirmation age, the backend
projection budget, control-state cache age, fleet observation age and
evidence leases use `CLOCK_BOOTTIME`, so
system suspend that the kernel reports counts toward their bounds. There is
no fallback clock. If it cannot be read, the reader publishes no
confirmation and returns `reader_stale`. A control-state poll fails with
`control_state_clock_unavailable` and serving returns
`control_state_stale`. The projection returns 503
`projection_clock_unavailable` and changes nothing. The offline evidence
collectors charge permission, platform and serving reads from before I/O.
An unreadable or backwards sample or reaching the lease limit invalidates
the evidence. This does not supply an authenticated production lease.
The ARM adapter also charges this elapsed time against the original
30-minute observation deadline, even if UTC stalls. If the deadline has
already passed after identity lookup, a bound create refuses before its
PUT (`observation_expired`). After dispatch, expiry leaves polling
unresolved, never permission to retry. This is not an actuator fence.
Other platforms use the
process monotonic clock, which may not count sleep. A VM pause or migration
the guest kernel does not report is not covered. This is not clock proof.

**Back out:** remove the reader from routing, stop it, and keep reads on the
writer (`read_routing: writer_only` in the directory). Keep ACA routing
writer-only until reader qualification passes. Never route writes to a
reader. Clean shutdown releases its operation pin; a crashed replica can
leave `reader-apply:<replica>` pins (maximum 16 per set). Remove abandoned
pins only after proving that replica is stopped, using the existing
[forced-unpin procedure](DOCKER-OPERATIONS.md#run-check-and-restore).
That procedure is an admin route, so it is unavailable on gateway-trusted
backends; there is no supported trusted-mode removal yet (a qualification
gap). Re-enrolling the same replica name replaces its pin; do not expose a
backend, add admin secrets or disable trust to remove one.
Restart with its dedicated private directory to enroll again; verify before
reintroducing reads.

### Provisioned reader fleets (offline contract, not available)

REST and CLI record `set_readers`. Named `work` can inspect a present fleet,
but production cannot prove reader pin scope or observe the whole fleet.
Keep routing `writer_only`. A successful submission is not deployment or
permission to serve traffic. Use the manual procedure above.

The controller has a read-only ARM inventory adapter, not a live approval
source. It requests a separate managed identity, checks its directory and
principal against ARM, and checks for a single visible, unconditional Reader
assignment on the resource group. It reads only the approved reader app,
its identity, revisions and replicas, plus the observer's own identity and
filtered role assignments. A different principal on token refresh, an
ambiguous response or an incomplete inventory stops the check.

The collector requires a second, independently requested inventory after
the serving sweep. Revision order and replica order may change, but the
app version, revision membership, replica names, container IDs and restart
counts must agree. Each expected container must be running, started and
ready. An inactive revision with replicas still draining invalidates the
inventory, even if its containers report ready. The second read consumes
the original time and evidence budgets; it cannot renew them.

These reads cannot establish the reader's effective Blob permissions or how
current the platform's replica list is. A successful GET, an ETag or a
configured timeout does not authorize publication.

For diagnostics during Pending validation, send a signed validator request
to `GET /v1/collections` without a query, with one `x-vlite-reader-challenge`
(64 lowercase hex characters, fresh per sweep). A successful protected read
on a healthy isolated reader returns a non-cacheable
`x-vlite-reader-observation`. It correlates the challenge, ACA revision and
replica, installed archive set and pin, approved freshness bound and ordinary
lineage, binding, epoch, sequence and age headers. The digest does not expose
the deployment names. It is **not a signature**: the validator envelope
authenticates the request, not the reply. The transport must authenticate
the intended backend.

The check needs a distinct answer for every independently listed replica.
It allows up to six requests per listed replica in total; repeated replies
never add coverage or refresh an earlier answer. Elapsed time counts against
freshness. The serving authority and all current-set pin objects, including
their ETags, must match before and after the sweep. Missing, unreadable,
malformed or extra pins block the check. Do not delete a pin to make the
counts match. Resolve abandoned pins only with stopped-replica proof.

After writer activation, Pending answers cannot qualify a reader change.
This sweep covers adding or restoring an endpoint with running readers,
not removal or scaling to zero.
The controller checks the reserved `set_readers` plan against the original
writer and the approved endpoint. It signs a separate `vlp1` request with
the tenant validator key. The signature binds the challenge to the control
generation, snapshot digest, writer-only route and acknowledged read-only
credential. An ordinary gateway or readiness envelope still authorizes
only ordinary reads on that route. Each answering reader must also
re-read its five mounted configuration files. The controller checks the
answer against the approved file digests, deployment, reader app and
secret generation. The startup token and database key are not part of
this check. A missing file refuses the diagnostic; a different file on
even one replica invalidates the sweep. This checks the bytes observed,
not exclusive access to the mount.

The reader must finish on the same unexpired, clock-qualified control
projection. Even a renewal during the read requires a fresh attempt.
Losing the operation claim, delivery acknowledgement or control object
version invalidates the sweep.

Before each Active GET, the controller checks the approved reader app
and its environment in ARM. Only the matching internal ACA hostname may
receive the signed request. The controller rechecks the reservation after
those reads and checks the origin again after the sweep. It verifies TLS
without a proxy, redirect or automatic retry. Each GET has at most ten
seconds, shortened by the remaining credential and freshness budgets.
Only a non-cacheable HTTP 200 with a complete format-5 collections listing
of at most 64 KiB counts. Larger listings block this diagnostic.

The controller reads the authority and pins for an Active sweep only from
the accepted binding's archive. That means its account at the default
endpoint, its data and effective coordination containers, its prefix and
its target generation. The controller uses its own managed identity
selection, not the reader identity or the Reader-only ARM observer. A
source opened for another tenant, create operation, account, container
or generation is refused before any ARM or reader request, even at the
same prefix. A passing sweep reports the
archive and generation it actually read.

The installed test uses one loopback HTTPS origin with a private test CA,
two encrypted in-process readers and an activated
copy of the controller state with a **test-only clock proof**. Its Azurite
source changes only the endpoint, account and shared key; the approved
containers and prefix stay the same. Wrong
inventory or replies from only one reader leave the endpoint unpublished.
Reaching both in a new sweep completes the same operation without another
app create. The route remains `writer_only`. Two separate non-root Docker
readers exercise the original Pending reservation for diagnostics only.
ARM, permissions, leases and backend selection are simulated. These checks
do not establish live ACA routing, load balancing or clock qualification.

For an encrypted writer, `New-VLiteHaTenantReaderProfile` in
`tenant-reader-profile.ps1` renders the profile and scaling rule offline.
Use the authenticated principal and a fresh lowercase v4 request UUID in
both the generator and dashboard. Match the original archive, projection,
writer identities and public verification bundle. Check the predicted
reader app ID before submitting. The administrator verifies the installed
writer's closed install step, delivery, receipt, lineage and route. This
evidence does **not** add the writer to the reader plan's stop targets.
Reader creation uses the retained database key and a distinct startup
token. Neither belongs in the form.

Choose exactly one reader address source, both here and in the paired command:

- `Endpoint` keeps `vlite.reader-profile/1`. Supply an explicit private HTTPS
  origin. This form still rejects generated `azurecontainerapps.io` names.
- `EnvironmentDefaultDomain` selects `vlite.reader-profile/1-aca-internal`.
  Check `properties.defaultDomain` on the intended managed environment.
  Supply the bare value, for example `blue-1.westus2.azurecontainerapps.io`:
  one lowercase DNS label, the exact `Location`, then `azurecontainerapps.io`.
  The encrypted profile and approval pin the environment ID, region and
  `https://<reader-app>.internal.<defaultDomain>`. The app name comes from the
  original reader create operation. Do not set `fqdn` on the app.

The controller checks the environment again before applying the change.
For an internal address it reads the environment and app from ARM before
fleet observation and again before each attempt to publish the address.
The resources must have finished provisioning, match the approved configuration
and identify the expected app owner, creator and private HTTPS ingress.
TCP transport, an exposed TCP port or extra port mappings fail this check.
An unconfirmed address stops publication (`served_endpoint_unproven`).
This does not prove DNS resolution, TLS connectivity, replica readiness or
permission to route customer reads. A replay cannot substitute a new address.

To scale, pass the **original reader creation operation ID** (32 lowercase
hex digits) as `-ReaderCreateOperation` and in the dashboard's scaling
field. Use a new request UUID. Only the minimum and maximum replicas may
change. The hint is not authorization: the worker verifies both approvals,
the original settled create and the same immutable runtime generation.
No credentials are staged again. The ARM readback adapter can poll an
existing, matching update within its original deadline; it cannot start
an update without a proven fence.

- **Desired vs observed:** the desired reader count, profile and private
  endpoint are fixed per operation in its durable plan. Observed state is the
  ACA app readback plus a fleet observation of each replica. A reader becomes
  eligible only when the writer authority is valid and serving with a head
  (otherwise `reader_base_transition`), the tenant's reader app is owned and
  runs the desired configuration in one active revision
  (`reader_revision_unproven`), and every replica runs in that app and
  revision, matches the head's set and applied sequence, has the same lineage,
  binding and epoch, is not failed, and is fresh within its bound
  (`replica_ineligible`). A pin alone cannot show that the replica applied a
  later checkpoint in the same set. The observer also checks the replica list
  of every inactive revision, even if ARM reports zero. Eligibility is proven
  again from a current observation on every attempt before an endpoint is
  published, so a retry never publishes on an earlier attempt's proof. Only
  a publication that already committed is recovered from its receipt without
  a new observation. Missing observations return
  `fleet_observation_unavailable` and duplicate replica names return
  `replica_identity_conflict`. More replicas than the maximum gives
  `reader_fleet_not_reduced`, fewer than the minimum `reader_fleet_below_min`.
  The maximum is a cost limit, not an availability or latency objective.
- **Anchoring:** every reader change names the tenant's latest succeeded
  receipt and current route (`readers_unanchored` otherwise). The
  reservation itself is taken only if the lifecycle slot is still released by
  the same operation and the route is unchanged, checked in the same
  compare-and-swap. A plan made before another change sealed or was
  cancelled is refused without taking the slot, even if the route is the
  same. Retirement is bound the same way (`retirement_receipt_mismatch`).
  A same-operation retry that already holds the slot continues only if the
  slot was reserved against its plan's route.
  REST/CLI submission of a reader change or retirement records the operation
  (phase `accepted`, `observed.reserved` false) but reserves nothing: only the
  plan-anchored actuator reserves, so a submission never blocks or poisons
  later anchoring. Only `create` is reserved on submission. Cancelling an
  accepted, unreserved reader change or retirement withdraws it in the same
  control-state compare-and-swap that would reserve it, so exactly one of the
  two wins. The withdrawal is a permanent marker in the control state, not a
  journal flag. The operation is sealed `cancelled` and can never reserve
  (`operation_terminal`), even on retry or after a restart. The slot, route
  and latest receipt stay as they were, so the next change anchors as before.
  If the reservation wins, the cancel goes through that reservation instead
  (refused with `readers_in_progress`, `retirement_in_progress` or
  `retirement_required` once the change has progressed) and the operation is
  not withdrawn. Slots reserved without a
  plan by builds from EPIC-002 through e36403e1 are refused when their route
  differs from the plan. One reserved at the same route after a newer receipt
  is indistinguishable (a reserved slot records no predecessor) and can be
  accepted by the same-operation retry path. Once cancelled, such a slot
  leaves no plan to anchor on, so later changes stay refused (fail closed).
  The missing history is not repaired. The first
  endpoint is published by compare-and-swap. A later operation must keep the
  same endpoint (`reader_endpoint_changed`). Reader apps are private copies
  owned by the plan. A writer app or a different reader gives
  `reader_app_mismatch`; writer and reader app IDs are compared ASCII
  case-insensitively (as ARM compares them), so a reader ID differing from a
  writer ID only in letter case is refused too, including in a persisted plan
  or anchor, before any endpoint change or ARM call. A deleted planned reader
  gives `reader_app_missing`.
  The writer's identity and intent are never changed. **Not enforced:** a
  reader profile must never mount the writer's storage. The check above only
  compares app names, and the profile schema that would expose mounts
  (OD-006) does not exist, so this is blocked, not implemented.
- **Removal (`absent`):** the reader endpoint is unpublished first, before any
  reader app is stopped. Once unpublished, the removal cannot be cancelled
  (`readers_in_progress`). It completes only after every reader app is proven
  stopped (`readers_incomplete` otherwise).
- **Scale-in (smaller `present` fleet):** the offline driver withdraws the
  endpoint before updating the reader app in place. It republishes only
  with a receipt after observing the reduced fleet eligible. An uncertain
  stop or update is never resent or reported as success. Reader routing
  remains `writer_only`; rollback of cancelled updates is still missing
  (ITEM-021).
- **Abandoned pins:** control may release only `reader-apply:<replica>`
  operation pins created before a proven stop of that replica
  (`replica_stop_unproven` without proof). Each release is journaled first and
  repeated runs are idempotent. This also frees a full set (16 pins) left by
  crashed replicas. Unknown termination stays refused. Never release a pin
  of a replica that may be running. The stop proof must name this tenant and
  one of its planned reader apps. The pins themselves carry only the replica
  name: no tenant, app or lineage. Recovery therefore scans every set, and
  replica names can collide (the follower falls back to the host name or
  `pid-<pid>`). An opt-in isolated-pin layout and offline tenant-scoped grant
  template exist (ITEM-008), but they do not add tenant identity to pin
  records or prove effective production scope. A production observation and
  stop-proof source does not exist.
- **Cleanup debt:** cancelling a reader add deletes only the reader it
  created. Cancelling after withdrawal does not restore the endpoint or
  roll back the app. Any dispatched update or stop must be proven terminal
  before cancellation can seal. A stopped
  reader app is retained and reused by the next scale-out. An uncertain pin
  release is resolved only by rerunning recovery. Retirement must name the
  latest receipt and also stops owned readers.
- **Missing production proof (all refuse):** reader pin scope (ITEM-008),
  qualified ARM preflight and stop/update evidence, a replica observation source,
  replica clock proof, reader qualification, profile/quota/budget (including
  the writer-storage mount check, OD-006) and end-to-end deployment.
- **Replica replacement and route drift:** there is no targeted replica
  replacement. The local fixture dispatches one guarded in-place update,
  without resending it. One failed replica keeps the change unsealed until
  an all-healthy fleet is observed on the same active revision used for the
  failed observations. This does not prove that an unchanged configuration
  rolls a new ACA revision or triggers replica replacement. Replica-side lag
  (stale age, older binding or epoch, replaced revision) is
  `replica_ineligible`. Control-side lag, meaning a route changed outside the
  lifecycle (for example a binding-generation advance through
  `control-state update --directory-file`), matches no receipt. Later reader
  changes then refuse `readers_unanchored` and retirement refuses
  `retirement_receipt_mismatch`, with no slot or effect. Nothing repairs this
  implicitly. The fixture restores the receipt's route to isolate the anchor
  check; that is not an operational rollback procedure. Republish that route
  only after verifying it still names the authoritative current writer,
  epoch and binding. Never undo an intentional rebind or writer/epoch move
  merely to match a receipt; otherwise leave the state unchanged and
  escalate. Reader-pin/Azure RBAC policy-propagation lag is not modelled by
  these fixtures and remains open under ITEM-008/ITEM-019.

## Managed tenant deployments (local intent only, not ACA-qualified)

Submitting a lifecycle **intent** does not dispatch an ARM create or route a
tenant. A linked encrypted create can also publish a seed. Separately, the
[control worker](#control-worker-and-aca-job), manual key delivery and
[approved installer worker](#approved-installer-worker) can contact Azure.
None establishes production readiness.

| Request | What runs locally today | Qualified on ACA |
|---------|-------------------------|------------------|
| `create` | Records the intent, creates **unrouted** VLite tenant metadata from the persisted ID and reserves the tenant (phase `reserved`). REST can also seed a linked encrypted installer when enabled. | No |
| `status` | Read-only view of the records (below). | No |
| `work` | Automatically selects only creates. Named reader changes and transfers have separate gates. A create needs its reservation, profile, archive binding and preflight evidence before a new claim. A provisioned tenant is still unrouted. | No |
| `seed-writer`, `deliver-writer-key` | Separate encrypted-create path. The former claims and publishes the seed; the latter can dispatch a bound writer create inside a proven isolation boundary. Neither proves installation or activates a route. | No |
| `bootstrap-writer` | [Irreversible first-writer rehearsal](#rehearse-the-first-encrypted-writer) on the original encrypted Create. Publishes the offline seed, then requires a separate loss acknowledgement to transfer it. No app or route. | No |
| `resume` | Records the action as an idempotent no-op; it never runs a cloud step. A `present` reader change answers 409 `pin_scope_unproven`. | No |
| `cancel` | Requests cancellation before activation. Sealing and release require settled actions and completed cleanup (`cleanup_pending` otherwise). An activated create needs retirement. Withdraws an unreserved reader change or retirement so it can never reserve; an unreserved `create` or `migrate` answers `transition_unavailable`. | No |
| `readers`, `retire` | Recorded as intents (`accepted`, `observed.reserved: false`). Named present-fleet work has separate gates; production retirement is not available. | No |
| `migrate`, `rollback`, `release` | Excluded (see below). | No |
| `transfer-report`, `transfer` | Command line only, for a managed (`disposable-v1`) target: moves its writer authority to the next epoch (T), and nothing after T ([transfer](#transfer-a-managed-targets-writer-dd-009-command-line-only)). `work` and `cancel` of a transfer also need the target's store. No HTTPS route accepts a transfer. | No |
| `issue-credentials`, `acknowledge-delivery`, `replace-credentials` | REST only for minting (the CLI refuses `issue-credentials` and `replace-credentials`). Deliver a reserved, seeded create's candidate credential once in the admin response, acknowledge it or replace a lost one ([API](API.md)). Without a recorded seed, issue answers `seed_unrecorded`; delivery never routes the tenant. | No |

**Before you start.** REST is off by default. Without the flag, authenticated,
well-formed requests answer 409 `tenant_deployments_not_configured`;
authentication and body validation can reject a request before this check. Start with
`vlite-server <db> --tenant-deployments-file <json>`, where the base JSON is
`{"target_file", "object", "shared_key_file"?}` (the same control-state
source as `control-state`). This also needs `VLITE_ADMIN_DIR` and an admin
token, and refuses `--insecure-local` and `--durability none`. While it runs,
the server holds the admin directory's lock, so the CLI answers
`admin_dir_busy`. Use either the server or the CLI, and retry through the
same surface and principal; they do not share an idempotency namespace:

```sh
vlite-server tenant-deployment create --request-file req.json \
  --target-file target.json --object gateway/control-state.json --admin-dir /data/admin
vlite-server tenant-deployment <readers|retire> --tenant <id> --request-file req.json \
  --target-file target.json --object gateway/control-state.json --admin-dir /data/admin
vlite-server tenant-deployment status --operation <id> --target-file ... --object ... --admin-dir ...
vlite-server tenant-deployment work [--operation <id>] [--aca-job <job resource id>] --target-file ... --object ... --admin-dir ...
vlite-server tenant-deployment <resume|cancel> --operation <id> --request-file action.json \
  --target-file ... --object ... --admin-dir ...
```

`--tenant` is required for `readers`/`retire` and refused for `create`.

`ready` validates a dedicated create's writer before activation:

```sh
vlite-server tenant-deployment ready --operation <id> \
  --writer-app <container app resource id> --gateway-trust-file trust.json \
  --validator <credential id> --authority-target-file archive.json \
  --target-file ... --object ... --admin-dir ...
```

It accepts only the operation's bound writer app, a `control_projection`
trust file for the create's tenant, and target files naming exactly the
archive and control projection that the create's archive-target record
binds. It checks these before connecting to the archive or projection
store. It publishes only the create's pending validation admission.
After probing an encrypted writer, it rereads the app from ARM and lists
its revisions. The app must still have the probed internal hostname and
the delivered secret names. Both the app and its single serving revision
must match the approved launch. A revision counts as serving if it is flagged
active or still has replicas. Missing inventory or unexpected mounts
prevent a readiness proof.

For a generated encrypted installer, both writer readiness and Active
reader checks verify the archive's `owner.json` and `authority.json`
against the original create operation, request digest, tenant and database
lineage. The serving manifest must be encrypted and name that installation,
tenant, lineage, writer and epoch. A missing owner is never recreated by
these checks. A change to either object's ETag, even a rewrite of identical
bytes, invalidates the observation. Retry with fresh evidence.

On success, `ready` prints the proof and the route it would activate. Activation is
reported as refused (`serving_freshness_unproven`) until a clocked
serving-freshness proof exists, so `ready` never activates a route.

The server runs the same check at
`POST /v1/admin/tenant-deployment-operations/{operation}/ready` and in the
dashboard's **Check writer readiness** form. The request carries only
`writer_app` and `validator`. The file paths come from an optional `ready`
object in the `--tenant-deployments-file` JSON:
`"ready": {"gateway_trust_file", "authority_target_file", "authority_shared_key_file"?, "validator_signer_file"?}`.
An explicit signer file under the admin directory takes precedence:
`{"public_key_bundle_file", "active_kid", "signing_key_file", "lifetime_ms"}`
(lifetime 1..=300000 ms). Otherwise, with private admin custody, `ready`
uses the tenant's automatic signer and reports its public `validator_key`.
The writer must trust the `validator-<tenant>` key in its own gateway
bundle. Without either signer the proof stays unauthenticated. Signing
does not establish serving freshness.
Without a `ready` configuration the route answers 409
`tenant_deployments_ready_not_configured`.

For an encrypted disposable successor, use
[`"ready":"successor"`](#successor-renewal-and-readiness). This mode
observes an existing Pending admission; it never uses installer evidence.

For generated encrypted installers, set `"ready": "installed"` instead
of configuring files for one tenant. The server derives the archive and
control projection from each create's retained launch. It uses the
controller's managed identity at the default Azure Blob endpoints and
the writer's audience (`backend-<tenant>`), object (`control/projection.json`)
and S_ctl (10 s). Before opening either tenant store, it verifies:

- the create is linked to its deployment and still held by the claim that
  seeded it;
- `writer_app` is the delivered writer;
- `validator` is the create's acknowledged, live, read-only candidate
  credential;
- the original seed, the settled installer delivery and the existing signer
  in locked admin custody. Readiness never creates a key or repairs a missing
  signer record.

A plain or key-only encrypted create is refused with
`ready_installer_unbound`. A missing or unacknowledged delivery is refused
with `credential_delivery_unacknowledged`, and another validator with
`validator_unbound`. Another app, or a changed delivery record, is refused
with `seed_key_provenance_unproven`. For `seed_install_unproven` after dispatch,
reconcile the original delivery by readback; a successful PUT alone is
insufficient. A cancelled create is refused with `operation_not_provisionable`.

**Installed readiness only renews an existing Pending admission.** An absent,
different or withdrawn admission returns `projection_pending_changed`; this
check cannot reinstate it. The CLI and the server's files mode retain explicit
publication. This administrator check is separate from periodic refresh and
does not approve a deployment, deliver credentials or activate a route.

In installed mode, the controller reads the retained managed environment
and writer app from ARM before `/ready`, before each signed read and after
the final inventory and archive checks. Both resources must be provisioned
in the expected region. The writer must match the original launch, creator
and tenant, with private HTTPS ingress at
`<writer>.internal.<environment default domain>`. That hostname must stay
the same throughout the check. Both signed responses must be uncached,
unambiguous format-5 collection listings (64 KiB maximum). The controller
verifies TLS directly, without a proxy, redirects or automatic retries.
These observations do not guarantee exclusive ownership or future availability.

Before each store connection and around the signed writer checks, the server
rechecks the original claim, credential acknowledgement and writer delivery
digest. Both the signed installation listing and the authenticated read must
succeed. A validator rejection on the latter returns
`validator_unauthenticated`, not an unauthenticated proof. During observation
a cancellation, a change to the control-state ETag (even for identical bytes),
or loss of Pending admission invalidates readiness. A consecutive renewal of
the same admission and source is allowed; a gap in observed revisions requires
a fresh check. These are separate object reads, not an atomic snapshot.

For Pending validation only, the backend's `/ready` includes the
`witness_revision` it used for that response. Unlike `generation`, this
counter advances on renewal even when the control source is unchanged.
It can show whether a replica has seen a publication; it does not extend
the response's freshness deadline or authorize activation.

**If publication races another change**, select **Check status** first.
`projection_source_changed` means the control state changed during
validation. `projection_conflict` means the projection changed before
the conditional write. Neither publishes a new admission from this check;
an earlier or concurrent admission may still exist. For
`projection_indeterminate`, have the operator read back the tenant's
projection and reconcile it with the expected operation and current
reservation before trying readiness again. Do not retry after cancellation
or withdrawal, or repeat writer-key delivery to resolve a readiness error.

Operation records live under `<prefix>tenant-operations/` beside the
control-state object. Routes, bodies and errors are listed in the
[API reference](API.md#managed-tenant-deployments-intent-only-opt-in-off-by-default).

**Dashboard.** A super administrator signed in to the server directly can
list the operations and their phases under **Administration → Users &
access → Tenants → Dedicated ACA provisioning**, 20 at a time.
Shared namespace creation and tenant lifecycle management now live on this
same **Tenants** page; there is no separate Tenant deployments navigation entry.
Existing `#admin-tenant-deployments` links still open the dedicated controls.
Expand the individual forms for dedicated creation, reader configuration,
retirement or first-key delivery. The same panel can also
submit `create`, `readers` and `retire` intents, check an operation's status
and `cancel` it. These forms do not deploy, route, stop or delete Azure
apps. An enabled server may already have published the encrypted seed, or
a separately authorized worker may have acted. Reader fleets still require
verified pin scope and fleet evidence. Every
submission asks for confirmation first, and each field explains where its
value comes from:

- Profiles are chosen as files or pasted. The browser computes their
  SHA-256 digests and sends the exact text in `contents`. The request
  inspector shows only counts and profile digests for the submission body,
  not the documents, Azure resource names or secret-version references.
  If authentication ends, the dashboard clears the inspector.
- **Use this operation** in the list fills in the operation, the tenant and,
  when one exists, the retirement receipt.
- Cancel always reads the latest status first and sends the tokens it just
  read. A stale token is explained, and **Check status** reads it again.
- `cleanup_pending` means the cancellation has **not** sealed. Escalate
  outstanding effects for reconciliation; repeating **Cancel** cannot
  delete an app. A cancel seals before it releases the reservation. If the
  release fails, status shows `cancelled` with `observed.reserved` still
  true and the next step `cancel again to release the reservation`. An
  exact resend of that cancel (same account, same key) finishes the
  release. The server also accepts a new cancel from any administrator that
  quotes the operation's current tokens, but only while this operation still
  holds that reservation. Once it is released, or for an operation that
  succeeded or retired, a new cancel is refused (`operation_terminal`). The
  panel saves each cancel it sends in this browser tab's `sessionStorage`,
  filed under the API address the dashboard sends its requests to, then the
  account the server verified at sign-in: a user account by its ID, or the
  bootstrap admin token (everyone using that token counts as one account). A
  role alone never counts as an account. The record holds the operation ID,
  the request key and the values it quoted, never a password or token. It is
  plain text, though, so anyone using the tab can read it until it is
  deleted.
  - **Same account after a reload:** **Cancel** resends it exactly. A password
    session that has not ended resumes by itself; a bootstrap token user
    types the token again.
  - **Another account in the same tab** cannot resend it. The panel says this
    tab has no saved cancel for the account signed in now, and **Cancel**
    sends a new cancel instead (see below). The first account's record stays
    until that account signs out or its session ends.
  - **Another dashboard on the same site** cannot resend or delete it.
    `sessionStorage` is shared by every page of a site in a tab, and one site
    can serve dashboards for different servers. For example, the Docker image
    reaches its API at `/api`, and another dashboard could use a different
    path. So records are filed by the exact API address the requests go to:
    scheme, host, port and path. The address never includes credentials, a
    query or a fragment. If the dashboard cannot work out that address (or
    the address includes any of those), the cancel is not saved.
  - **Deleted** when its account signs out, and when its session is seen to
    end: a 401 (expired or revoked session, rejected token), a typed token
    replacing this browser's password session, or a page load that finds no
    password session (user accounts only). A typed token refused with a 401
    (even one without a JSON body) also deletes the bootstrap admin token's
    records for this API address, even if the dashboard had not yet learned
    who signed in. Closing the tab deletes it too. On every sign-in and
    sign-out, including one where the dashboard does not know who was signed
    in, the panel deletes and never uses records it cannot attribute to an
    account, such as ones saved by an older version of the page, or damaged
    ones.
  - **No verified account or no API address:** the cancel is not saved; it is
    kept only while the operation stays selected on the page.
  - If the saved cancel is gone (another tab or browser, a sign-out or an
    ended session), the panel says so and **Cancel** sends the new cancel
    described above instead: a new request key and the tokens from the
    status it reads just before sending. If another account sent the
    earlier cancel from this tab and its session has not ended, that account
    can instead sign in again and resend it exactly.
  - **Refused new cancel** (`operation_terminal`): either another
    administrator or tab finished the release in between, or the server is
    older than this recovery. The panel says to select **Check status**
    first; nothing more is needed if the reservation is now released. If it
    is still held, only an exact resend works on that server, so the account
    that sent it can sign in again in this tab, or else report the operation
    ID to the server operator. **Cancel** then stays off for that operation
    until the page reloads or someone signs in or out.
- Each **Create** adds a tenant record at once. The record counts toward the
  tenant limit and stays even if the request is later cancelled.

Network errors, 408, 429, 5xx, or any code not on the settled list keep the
key: selecting the same button again resends the unchanged request with the
same key, so it is recorded only once. A success answer that does not name
the requested operation or tenant is also treated as unknown. Settled codes
discard the key. Some of them (for example `tenant_id_conflict`) can follow a
recorded request, because a resend repeats the same refusal; their
explanation says the request may stay recorded and to check **Load
operations**. `invalid_input` also keeps the key, because the request may be
recorded before the server refuses to add its tenant record. Resending at
once fails the same way, so the explanation says to fix the cause first and
then select the same button without changing the form. For `tenant capacity
reached`, the server already holds 1,024 tenant records, deleted tenants
included: report it to the server operator. Editing the form starts a new
request. For a bound create, plan a new UUID and matching writer first;
the dashboard refuses edits under the pending UUID. The panel
stays locked with open development access (no admin token), for reader and
tenant-scoped sign-ins, and through the HA gateway, which refuses admin
routes. `resume` is available only through the CLI or REST; migration and
the other actions stay excluded (below).

**Create.** Submit `{"idempotency_key", "request": {"kind": "create", ...},
"contents": [...]}`. `contents` holds the exact text of every profile it
names by SHA-256. Resubmitting the same key and content through the **same
surface and principal** returns the same operation (and reserves it if an
earlier attempt stopped before that). The CLI uses `cli:tenant-deployment`;
REST uses the authenticated admin principal. Switching surface or principal
creates a different operation and can allocate another unrouted tenant.
Within the same principal's namespace, the same key with different content
answers `operation_request_conflict`. The
tenant stays unrouted. `next_step` describes the operation records, not live
Azure state. Submission does not grant quota, approve a budget or deliver
credentials.

**Bind an encrypted writer at creation.** In **Request a dedicated tenant**,
use the same lowercase v4 UUID and administrator that planned the writer:

```sh
vlite-server tenant-deployment app-names --key <uuid> --labels writer --principal <actor>
```

Use `user:<user ID>` or `admin_token` as the actor, not the CLI default or
an actual token. Enter that UUID in **Planned request UUID**. Use the
returned `seed_key_reference` as the writer profile's
`seed_configuration.encryption.secretRef` (mode `secret_reference`) and
list it exactly once in **Secret versions**. Supply the profile's matching
Azure resource inventory and initialization settings.

Paste only the nonsecret `request.archive_target` object into **Archive
target binding**: `deployment_id`, `generation`, `account`, `container`,
optional `coordination_container`, `prefix` ending in `/`, and
`writer_identities` (each with `resource_id` and `client_id`). For dedicated
readers include `control_projection` with its own account, container,
optional coordination container and prefix. In the same account it must
not share either archive container. Never include a credential or URL.
Leaving both archive fields blank preserves the unbound request; no later
step attaches the deployment link. Binding makes a generated installer
eligible for opt-in seeding, not deployment, reader approval or routing.

**Prepare a reader from the same Create.** Before writer delivery, opt in
to reader trust on the dedicated tenant form. Use an automatically seeded
installer with archive and control prefixes under `tenants/<deployment_id>/`.
The controller pins the public verification bundle to this Create. Check
the first key's ID, public key and delivery generation against the operator's
independent gateway bundle. The second key must be the distinct validator
for the returned tenant. Stop on any mismatch; do not rotate keys or
create a second tenant to recover a missing response. Check the operation
and retry only the identical request with the same principal and UUID.
The dashboard checks the returned writer settings against the request
even on a terminal replay. Status and terminal replays do not return
the bundle.

Use the checked public JSON as `GatewayVerificationBundle` for
`New-VLiteHaTenantReaderProfile` with that tenant ID and a different
request UUID. Submit the resulting profile and scaling rule in **Configure
reader replicas**, keeping reads on the writer. These are separate requests.
The bundle is not a credential or an approval. Neither request launches
an app or enables a route. Leave the option off for an ordinary Create.

**Status.** `GET /v1/admin/tenant-deployment-operations/{operation}` (or
`status`) shows `phase` (`accepted`, `reserved`, `cancelling`, `activated`,
`succeeded`, `cancelled`, `retired`), `next_step`, the generation tokens
(`operation_generation`, `lifecycle_generation`, `receipt_digest`),
`desired`, and `observed` (`reserved`, `routed`, `cancellation_requested`,
`release_pending`, `journal_steps`, `uncertain_steps`, `terminal`). It never shows the
idempotency key, profile contents, secrets or tokens. `observed` reports the
operation records, not live Azure state. Linked creates also expose
`request_digest` in status and list entries. This is the SHA-256 of the
retained typed payload, **not** a profile hash, a hash of the submitted JSON
text, the operation ID or the lifecycle receipt.
For a paired Create, [reviewing its archived seed](#rehearse-the-first-encrypted-writer)
is a separate, explicit read. Normal status and list requests do not inspect
the encrypted archive.

**Resume and cancel.** Each action is
`{"idempotency_key", "expected_operation_generation",
"expected_lifecycle_generation", "expected_receipt"?}` with the tokens from
the latest status. Stale tokens answer 409 `operation_generation_stale` (read
the status again). The same key with a different request answers
`action_request_conflict`. `resume` is not cloud execution. `cancel` can
record the action and request cancellation before it can finish. Before
dispatch, a reserved `create` with no outstanding effects can seal and
release immediately. After dispatch, unresolved actions, an unreleased
guard or a created app without journaled deletion or absence block the
seal (`cleanup_pending`). The operation can remain `cancelling` with its
reservation held. Escalate for reconciliation and cleanup; only retry the
same request once the blockers are resolved. This differs from `cancelled`
with a failed release, which can be retried as described above. A cancelled
create keeps its non-routable tenant metadata.

**Encrypted writer exception.** Once `deliver-writer-key` records a
delivery intent, cancellation stays `cleanup_pending`, even after a
`names_present` readback or a later 404. This applies to both key-only
delivery and the generated installer, including older intents without a
matching journal step. The operation has no action that can prove and
finish deletion of that writer. Keep the reservation and escalate; neither
retrying `cancel` nor the release sweep can clear it. Seeding alone is not
delivery. A cancellation that seals before the create is recorded prevents
dispatch. That ordering requires **every** delivery process to record its
create step before sending it. Before enabling cancellation on an upgraded
deployment, stop older delivery processes and reconcile their outstanding
creates. A journal cannot fence an older process that already passed its
last check.

Cancelling an accepted, unreserved reader change or retirement **withdraws**
it atomically with its reservation and seals it `cancelled`. It can never
reserve afterwards, and the slot and route are left as they were. If its
reservation won first, the cancel follows the reserved reader and retirement
rules instead (see the anchoring contract above) and nothing is withdrawn.
The control-state object keeps at most 1,024 withdrawals across all tenants.
They are never pruned, because pruning would let a withdrawn operation
reserve; past the limit, cancel answers 409 `withdrawal_capacity` and writes
nothing. An unreserved `create` or `migrate` still answers
`transition_unavailable`.

**Readers and retirement.** Submissions only record intent. Present fleets
stay denied (`pin_scope_unproven`, ITEM-008) and reader routing stays
`writer_only`. The offline contract that a future qualified actuator must keep
is in [provisioned reader fleets](#provisioned-reader-fleets-offline-contract-not-available).
It covers removal (unpublish before stop), present scale-in (withdraw
before update), anchoring and cleanup debt. The retirement
contract removes the route and stops apps. It never deletes data
(`data_disposition` accepts only `retain`).

**Migration and release: excluded.** Existing-tenant migration (EPIC-006) is
not implemented and is outside this runbook. Do not submit `migrate`: the
route only records an unreserved intent and nothing runs it. `rollback` and
`release` (which first needs `ack_irreversible: true`, otherwise 422
`irreversible_ack_required`) answer 409 `transition_unavailable`, as does
credential delivery for a migration. There is no data
barrier, cutover, migration credential delivery or source release. Move tenants only
with the reviewed manual procedures.

**Retained data.** Cancellation and retirement keep databases, archives,
writer authority and control records. Requesting cancellation of a create
revokes its candidate credential in the same control-state write. In the offline contract,
cancellation deletes only apps that the operation itself created, and
retirement stops apps and removes the route. A resource that existed before
the first dispatch is refused, never adopted, even with the owner tag.
Neither admin `cancel` nor the worker's release sweep performs Azure
cleanup. A created app can remain live and billable. Do not delete
operation records, edit lifecycle entries by hand or remove control state to
"unstick" an operation.

**Uncertain outcomes.** `uncertain_steps > 0` means a journaled action's
outcome is unknown. Preserve the operation ID, attempt and records. The
operator must reconcile any persisted ARM operation and resource readback
before cleanup. Without conclusive evidence, leave the slot held. Do not
resend an unknown action, adopt a foreign resource or
manually clear the reservation. A cancel cannot seal while an action or
guard is unresolved. Slots reserved without a plan by
local builds from EPIC-002 (1d8000b9) through e36403e1 lack provenance and
have no automated repair. A differing route refuses. A same-route slot with
a newer receipt may be accepted by a same-operation retry. After it is
cancelled, later changes refuse (fail closed). Leave such state in place and
escalate.

**Schema upgrade and rollback.** The control-state object gains a
`lifecycle` field only once an operation reserves, and a `withdrawn` field
only once an unreserved operation is withdrawn; until then its bytes are
unchanged for older readers. Older binaries that refuse unknown fields fail
closed on an object that carries either. They do not ignore it. Locally this
is shown with strict pre-lifecycle and pre-withdrawal field sets, not by
running an old binary. Rolling back therefore means rolling the binary
forward again or keeping the new version. Never strip `lifecycle`,
`withdrawn`, reservations, receipts or operation records to make an older
binary start: stripping `withdrawn` would let a cancelled operation reserve.

**Effective permissions are not proven.** Legacy reader pins rewrite the
writer's set record, so that path cannot use a pin-only tenant grant. The
opt-in isolated-pin layout and offline per-tenant grant template now exist
(ITEM-008), but fake-store and template tests prove neither Azure RBAC/ABAC
enforcement nor mount isolation. Keep isolated mode disabled until every
writer and janitor on the prefix is upgraded and the cloud grant is qualified.
Writer-storage mount exclusion is also not enforced (OD-006). Treat every
permission statement here as a design requirement, not a verified property.

#### Generated encrypted writer

`New-VLiteHaTenantInstallerProfile` in `tenant-installer-profile.ps1` builds
a submission for the dashboard principal and creation UUID. Use that same
pair on submission. Bind one writer identity, its archive and a separate
tenant control projection. The writer's `/data` volume must name the verified
environment storage child. For `NfsAzureFile`, verify `ReadWrite`, server
`<account>.file.core.windows.net` and share `/<account>/<share>`. Do not
apply the `AzureFile` SMB mount options to NFS. The delivery and readiness
identities need read access to the approved NFS storage child. Before a new
installer delivery and again after signed readiness, the controller reads
that child from ARM and compares its server, share and access mode with the
accepted profile. An unreadable or changed mapping blocks the operation.
This does not prove which share is mounted, exclusive access or durability.

For an opt-in rehearsal, pass `-ArchiveBeforeAck` to the installer profile
generator (or `ArchiveBeforeAck = $true` in the onboarding writer parameters)
with an image that supports `--archive-before-ack`. Only the main writer
gets the flag. The selection is part of the submitted profile digest; do
not change it when replaying a create. It grants no deployment approval.

Give each generated writer its own storage child and Azure Files share.
Within one protected operations prefix the controller reserves both the
case-insensitive child ARM ID and the canonical `account/share` for that
create. Changing the child name or switching between SMB and NFS does not
make the same share available to another tenant. These are declarations,
not a physical mount lock. Keep the installer's on-disk claim and the live
mapping checks. Azure Files still fails production storage qualification.

Keep each linked writer's `tenants/` archive and control prefixes under
its own `tenants/<DeploymentId>/`. Native admission compares that exact,
case-sensitive segment before retaining a new create. It refuses another
deployment's namespace, a lookalike such as `tenants/<DeploymentId>x/` or a
differently cased alias with 409 `archive_target_namespace_mismatch`. Deeper
prefixes and separate storage accounts are allowed.

For an unpaired linked installer with a legacy prefix outside `tenants/`,
the controller also checks retained create intents and archive bindings in
the same operations store. `archive_target_conflict` (409) means an archive
or control path equals, contains or falls under an existing path in the
same account and container, including coordination containers. For example,
`backups/one/` conflicts with `backups/one/data/` but not `backups/one-more/`.
An incomplete create still reserves its paths. This scan requires strongly
consistent listing and runs before retention and again before the storage
receipt, not during normal serving or a completed replay. If both racing
intents are visible, both can be refused. The check does not migrate old
aliases, change unlinked creates or protect against other controllers
using a different operations prefix. Prefer deployment-specific prefixes.

On `writer_storage_conflict` or `archive_target_conflict`, load the operations
before retrying. A known conflict stops a new request before recording it,
but concurrent requests
or uncertain writes can leave an intent, original private key or partial
reservation. Retry only the identical request with its original key.
Before the first journal entry, that retry can finish an incomplete pair.
Once the pair has a receipt or the operation has a journal, missing records
block progress. Do not remove claims, reuse a cancelled tenant's share or
adopt an older installation without reconciling its ownership.

1. Place `tenant-gateway-public.json` in the locked `VLITE_ADMIN_DIR`: a
   private, single-link regular file of at most 64 KiB with exactly one
   gateway public key. The administrator adds the tenant validator public
   key from custody. Neither signing key belongs in the writer.
2. Reserve the create, verify automatic seed publication or run `seed-writer`,
   then use the administrator's
   `issue-credentials` endpoint. Preserve the one-time response. The
   published candidate must be live, bound to the seeded lineage, include
   `read`, and allow only `read`, `search` or `graph_read`. Delivery does
   not mint a credential. A missing or expired candidate gives
   `validator_unbound`; unsuitable permissions give `pending_validation_read_only`.
3. Use the [approved installer worker](#approved-installer-worker) below or
   run `deliver-writer-key` under the seed claim. After the isolation and
   absence checks, it establishes an unclaimed epoch-1 authority and publishes
   a pending witness to the bound projection store **before** recording the
   one-shot delivery intent. A pre-existing authority with a different
   identity, a claim or an intended-writer marker is not adopted. Once the
   intent exists, retries only reconcile the app; they never resend values.

The installer create supplies eight ACA secrets. Init gets the database key
and install bundle. The writer gets the same database key, an independent
startup token at `/run/vlite-token/backend.token`, and five files under
`/run/vlite`: `trust.json`, `public-keys.json`, `control-target.json`,
`archive-target.json` and `archive-policy.json`. Key-only delivery still
supplies just the key.

After checking the original encrypted seed and storage destination, but
before rendering runtime files, authorizing a new installation step or
sending an app request, the adapter reads the writer's declared
user-assigned identity once. It sends one GET of
`Microsoft.ManagedIdentity/userAssignedIdentities`, API version
`2023-01-31`, with the isolation actuator's management token. The body must
declare exactly that one retained identity. The response must name the same
resource, type and client ID, a valid principal that is neither the token's
object nor the actuator, and the token's own valid directory tenant. The
installer PUT requires the same management object and directory, even
after token refresh. A missing, malformed, ambiguous, mismatched or
failed read, or an invalid identity, declaration or token claim, refuses
`identity_association_unproven` and sends no PUT. An absent or non-actuator
token keeps its existing refusal.
One delivery reads the identity at most once; a later delivery reads it
again. The actuator needs read access to the identity resource; nothing
grants it. This is point-in-time evidence of the mapping only. It proves
no role assignment, effective permission, pull access or fence. The token
claims are decoded from the adapter's own managed-identity token, not
signature-verified. Key-only delivery and reconciliation of a recorded
intent do not read the identity.

For `ready`, use the generated `backend-<tenant_id>` audience, projection
object `control/projection.json` under the bound control prefix, and
`s_ctl_ms: 10000`. The backend polls on startup. Without clock proof, only
the pending validator can read, for at most ten seconds from the start of
the first backend GET that returned that witness. The GET and the wait to
install the result consume this budget. A late first response stays expired
on reread and still prevents replay of older revisions. A backwards step in
the backend's monotonic clock refuses admission until restart. `ready` publishes a new
checked witness and checks the live installation receipt and lineage. This
does not by itself provide continuous refresh, activate a route or qualify a reader fleet.

#### Dedicated tenant profiles

For an isolated managed-controller rehearsal, offer one preallocated
writer and reader pair per new tenant. The administrator can choose that
profile in **Tenants** without editing ARM JSON. Shared creation is
unchanged. A profile is a request template, **not** an approval to launch
an app or serve traffic.

Start with the [encrypted writer](#generated-encrypted-writer) parameter
dictionary `$writer` and the private gateway public file. Set `Principal`
to the dashboard administrator's exact `user:<32 lowercase hex>` ID or
`admin_token` for the bootstrap token. `TenantName` labels the profile;
the administrator supplies the actual name. Set `MaxVectors` to cap the
administrator's choice, or omit it for no operator ceiling. Keep both
UUIDs stable and unique across profiles and administrators. Use a distinct
deployment ID matching `^[a-z0-9][a-z0-9-]{0,62}$`, storage child, share and two
workload identities per pair. Both identities must be in the environment's
resource group and distinct from the controller. Both Blob prefixes must
be under `tenants/<DeploymentId>/`.

```powershell
. .\deploy\azure-container-apps\ha\tenant-installer-profile.ps1
$writer.ArchiveBeforeAck = $true
$slot = New-VLiteHaDedicatedTenantProfile -Writer $writer `
    -ReaderRequestId $savedReaderUuid -ReaderIdentityId $readerIdentityId `
    -ReaderClientId $readerClientId -EnvironmentDefaultDomain $environmentDefaultDomain `
    -MinReplicas 1 -MaxReplicas 3 -CapacityBytes 1073741824
$controller.dedicated_aca_profiles = @($slot)
$controller | ConvertTo-Json -Depth 32 -WarningAction Stop
```

Here `$controller` is the existing deployment configuration dictionary,
not the control target. Enable `auto_seed_installer`,
`watch_writer_publications` and `watch_writer_pending`, set `ready` to
`"successor"` and use the managed control identity. Keep the complete
file within 64 KiB. The example requests 1–3 replicas; the controller
accepts 1–16 and a positive per-replica database capacity up to 1 GiB.
These are input limits, not measured capacity or quota. Use the actual
environment default domain, not an app URL.

1. In **Tenants → Create a dedicated tenant**, choose a prepared slot,
   enter a name and optional limit, review both app names and confirm.
   The server reserves the tenant without routing traffic. If the response
   is lost, retry the same slot, name and limit. Both UUIDs are claimed
   before the Create is accepted. A partial claim can only be completed by
   that same request. Removing the slot does not free either ID.
2. Preserve and acknowledge the read-only validator. Complete the separate
   [writer decisions](#rehearse-the-first-encrypted-writer), including the
   exact transfer, capacity, Pending and launch approvals. No decision is
   implied by choosing a profile.
3. After authenticated Pending readiness, the controller checks the original
   writer projection and enrollment and records the separate reader request
   with `writer_only` routing. Under **Dedicated ACA provisioning**, select
   **Check status** on the Create. The controller retries an interrupted
   acceptance audit against the existing intent before reporting
   `reader_recorded`. Once it is true, choose
   **Use its recorded reader settings**, then **Prepare reader profile**.
   Review the documents. **Record reader request** replays that same
   request; **Approve first reader plan** is a separate decision. Keep the
   original profile configured for this workflow. Changing the catalog
   cannot replace the pair on an existing tenant.

If the writer PUT response is lost, the running controller and a restarted
controller both use the delivery intent to resume observation, never to
resend the PUT. The intent alone does not prove that the writer exists.
During startup or a temporary operation-store failure the controller
spaces out retries from five seconds up to one minute so Pending
renewals can run. If it reports
`tenant_first_reader_request_failed` with `reader_plan_unbound`, verify
the original profile, domain and Pending decisions before restarting the
controller with its retained state. Never resubmit the writer to rearm
the reader check.

This stops at the recorded and separately approved plan. Approval does
not provide the independent Blob permission and fleet evidence needed to
launch the reader. Pending readiness cannot authorize a customer key,
an Active route or automatic failover.

#### Paired writer and reader requests

Use `Invoke-VLiteHaTenantOnboarding` **before writer delivery** to submit
both intents for one new tenant. This is not an ACA deployment. Enable
`auto_seed_installer` as described below, install the gateway public file
above and start with no delivery approvals. Use PowerShell 7.4 or later.

`$writer` is the parameter dictionary for `New-VLiteHaTenantInstallerProfile`,
not its output. Use `Principal = 'admin_token'`, a trusted local `ServerPath`
and a saved lowercase v4 `CreateKey`. Preallocate distinct archive and
control storage under `tenants/<DeploymentId>/`. Native `reader_trust=true`
admission requires both prefixes there, even when it replays a create first
accepted without it (409 `archive_target_namespace_mismatch`). The helper
inherits the writer's image, environment, location, storage targets and
writer identity declarations. The reader needs its own identity, private
HTTPS origin and a **different** saved lowercase v4 UUID. Both identity client IDs must be
nonzero lowercase GUIDs. The helper rejects an all-zero placeholder before
contacting the controller. Native submission also rejects a zero writer
client ID before retaining a new create, and `approve-readers` rejects a
zero reader client ID before recording a new approval. Existing records
can still be read and replayed; replay does not qualify a live identity.
Supply the independently verified
one-key operator public bundle as a dictionary, not the signing key.

For a private Azure Container Registry (ACR), set
`$writer.ImageRegistryServer = 'example.azurecr.io'` **before preview**,
using the exact lowercase hostname of your digest-pinned `Image`. Do not
set it on `$reader`: the paired command inherits the registry, not the
writer's pull identity. Each app pulls with its own user-assigned identity;
the writer's init container uses the same image as its main container.
Both profile generators also accept `-ImageRegistryServer` when run
separately. Omitting it leaves the profile unchanged.

Verify pull access for **each** identity (`AcrPull` on a registry using
legacy RBAC, or the applicable repository pull permission). Generating a
profile neither grants access nor proves a live pull. It adds no password,
registry secret or additional identity. Permission to attach the identity
to a new app is separate from permission to pull the image.

```powershell
. .\deploy\azure-container-apps\ha\tenant-onboarding.ps1
$reader = @{
    RequestId = $savedReaderUuid
    EnvironmentDefaultDomain = 'blue-1.westus2.azurecontainerapps.io'
    Generation = 1; MinReplicas = 1; MaxReplicas = 2
    Cpu = 0.5; Memory = '1Gi'; CapacityBytes = 1073741824
    StalenessBoundMs = 10000; ReaderPollIntervalMs = 1000
    ReaderIdentityResourceId = $readerIdentityId
    ReaderIdentityClientId = $readerClientId
    GatewayVerificationBundle = $operatorPublicBundle
}
$pair = @{ Controller = 'https://admin.private.example'; Writer = $writer; Reader = $reader }
$plan = Invoke-VLiteHaTenantOnboarding @pair
# Review both predicted operation and app IDs before making any request.
$result = Invoke-VLiteHaTenantOnboarding @pair -Execute -AdminToken (Read-Host -AsSecureString)
```

Replace the example environment domain and controller origin. For a
non-ACA hostname, replace `EnvironmentDefaultDomain` with `Endpoint`.
Preview is offline and does not verify
permissions, DNS or Azure resources. Execution checks controller capabilities,
then submits `create` via `POST /v1/admin/tenant-deployments?reader_trust=true`.
It checks the returned gateway ID, public key and generation against the
operator input and requires a distinct `validator-<allocated tenant>` key.
Both keys go into the actual reader profile. The helper submits `set_readers`
for that tenant with `writer_only` routing. `Stage = IntentsOnly` means the
writer is `reserved` and the reader is `accepted`, **not** reserved. Reader
work still needs the succeeded writer receipt and released lifecycle slot.

The POSTs are not atomic. There are no automatic retries or redirects.
On an uncertain response, inspect both operation IDs on the same controller.
An exact retry uses the same principal, UUIDs and inputs. Do not replay a
terminal operation or try to reconstruct delivered trust from current files.
The first render (paired request or fresh writer bootstrap) stores a digest
of the two-key public bundle in the create's `reader-trust.json`. A changed
key or generation refuses replay and fresh dispatch. Before giving a new
encrypted reader its database key or startup token, the controller checks
the approved bundle against that same tenant and create. A missing or
different pin gives `reader_trust_mismatch`. An older delivery without a
pin cannot authorize a new encrypted reader; do not backfill it from the
reader or current operator file. Recorded writer delivery stays read-only.

Staging a new reader requires exactly the resolved identity in the app
body; otherwise it refuses `reader_secret_source_unproven`. For an
encrypted reader the worker also checks the live identity mapping before
opening the original database key or issuing a startup token. A failed
mapping blocks the attempt with `identity_association_unproven`, before
any new claim, journal step or app PUT. The worker rechecks the operation
after the GET and before claiming. A token refresh must preserve the
management object and directory at PUT. A change detected at that later
point refuses the already journaled dispatch (`cloud_action_failed`).

A plan or prerequisite check alone does not mean the create was sent.
Once the exact create has a journal entry, recovery polls or reads back
without staging credentials, repeating the identity GET or resending the
PUT. Scaling an existing reader does not stage secrets. Legacy token-only
readers do not require a live identity GET.

Review `$result.WriterRequestDigest` independently against the retained
create. `$result.ReaderApprovalDraft` is a separate, unsubmitted request.
Verify the tenant, app, identity, endpoint, profile, scaling rule and five
projected file digests against the retained inputs. The outer generation is
the **archive** generation; the reader's `Generation` selects runtime secret
names. To prepare these artifacts separately, the reader generator accepts
`-IncludeSubmission -ApprovalArchiveGeneration <archive generation>` and
returns `Submission`, `Path` and `ApprovalDraft` in addition to the profiles.

For a first encrypted reader prepared by the running controller, use
**Approve first reader plan** in **Tenants** as described below. For the
offline CLI path, only after independent review, save the approved draft as private UTF-8 JSON
(`ConvertTo-Json -Depth 20`). In a controlled window release the controller's
admin-directory lock, then use the same store and directory:

```powershell
& $writer.ServerPath tenant-deployment approve-readers --request-file $approvedDraftFile `
    --target-file $targetFile --object $controlObject --admin-dir $adminDir
```

Check the receipt's create ID, tenant, generation and both input digests.
An exact repeat returns `duplicate: true`. Restart the controller with its
reviewed settings. Reader approval neither issues credentials nor authorizes
writer delivery. The separate steps below and all storage, isolation,
fleet and freshness checks still apply, even with manual failover.

#### Approved installer worker

The following settings in `--tenant-deployments-file` are optional and
loaded at startup. Both flags default to `false`; approvals default to `[]`.
Start with no approvals. The file also accepts the existing `ready` settings.

```json
{
  "target_file": "target.json",
  "object": "gateway/control-state.json",
  "auto_seed_installer": true,
  "refresh_pending_installers": true,
  "installer_delivery_approvals": []
}
```

1. `auto_seed_installer` publishes an eligible encrypted seed under the
   server's existing admin-directory lock after the REST create is accepted
   and reserved. A failure can leave both records intact. Check status,
   resolve the cause and retry with the **same** principal, UUID and body.
   Concurrent duplicates share a per-operation lock. An interrupted manifest
   publication reuses the recorded database; never replace the original key.
2. Issue the validator with `read` and optionally `search` or `graph_read`
   (with graph names). Store its one-time token privately and acknowledge
   that exact credential. If an older server issued an incompatible key,
   **Replace** it before acknowledgement. Acknowledged keys cannot be
   replaced by this flow. The worker never mints the key. Neither
   acknowledgement nor the two flags authorize a fresh ARM create.
3. Independently review the retained request and its intended resources.
   From authenticated status copy `operation_id` and `request_digest`
   (**Request SHA-256 for operator approval**). To approve that one create,
   add `{"operation_id":"<32 lowercase hex>","request_digest":"<64 lowercase hex>"}`
   to `installer_delivery_approvals`, replacing both placeholders. Restart
   the control service with the reviewed file. No wildcard or duplicate ID
   is allowed. A nonempty list requires `refresh_pending_installers`.
4. Before dispatch the worker verifies custody, seed, reservation, validator,
   claim and exact approval. Qualification, storage, quota, budget and live
   isolation checks still apply. Missing evidence gives `qualification_missing`;
   `AzureFile` and `NfsAzureFile` remain `storage_unqualified` for automatic
   deployment. Do not substitute test proofs.

**Application access after activation.** The original administrator can
select the successful encrypted successor Create on **Tenants**, check its
status and choose **Issue application key** with an explicit grant and
expiry. Copy the token once. Use named collections through the gateway. If
the response is lost, check status and use **Revoke and replace application
key** for that generation. This never rotates the read-only validator or
changes routing. A new reservation blocks issuance. This path requires an
independently activated and released writer; it does not enable ACA
deployment, provide production clock evidence or qualify reader routing.

**Recovery boundary.** Before `writer-key-delivery.json` exists, only the
settled seed alone or that seed plus its exact unresolved `seed-install`
under the same claim can proceed. The worker checks absence in ARM and
cannot replace a different or withdrawn admission. Only the successful
creator of the immutable delivery record may send values. Once the record
exists, even a lost response or absent app leads to **readback only**.
The worker verifies the bound app, rechecks cancellation, credential,
custody and journal identity after the GET, then settles the original step.
Readback alone does not prove installation.

`refresh_pending_installers` also reconciles existing deliveries without
fresh-create approval. The worker waits one second between batches and
rotates through up to eight distinct candidates serially. It advances
past failed or ineligible candidates and stops starting new work in a
batch after one second. An in-flight operation can take longer; shutdown
joins the worker. Renewal requires the same existing Pending
admission, an unchanged source and a conditional write against the observed
projection version. It cannot create or restore a withdrawn witness. Watch
`tenant_pending_refresh_failed` and `tenant_writer_auto_seed_failed`;
successful automatic dispatch is audited as `worker:installer`. Slow reads
or too many pending operations can still exhaust the ten-second budget.
An in-flight validator read or `/ready` can return 503 `projection_stale`
even when a new probe succeeds: renewal does not extend a request's
original deadline. Check the reservation, current projection and refresh
failures before retrying. A clock regression (`projection_clock_regressed`)
requires a backend restart after the clock is trustworthy again; a later
successful poll cannot clear it. Do not repeat key delivery.
Pending is for signed validation only, never customer traffic. Active
admission still requires a qualified serving clock.

**Repeat the local onboarding check.** From the repository root on Ubuntu
24.04 x64 with Cargo, PowerShell 7.4+, Python 3 and local Docker, run
`python3 tests/ha_tenant_installer.py`. The HA Azurite CI job runs the
same command unless a manual dispatch disables Docker. It builds the server,
uses a fresh loopback Azurite instance and
starts encrypted writer and reader processes as non-root users. It checks
that the reader waits for writer activation and that a retry after startup
does not resend credentials. Only a copy of the controller state activates
with a test clock. The running processes serve signed Pending requests;
Azure management responses, identity permissions and fleet inventory are
modeled. A pass does **not** qualify storage or enable customer routing.

The runner also starts the ordinary `vlite-server` with the generated
encrypted disposable launch from a simulated ARM request. It substitutes
loopback Blob access, the local bind address and the measured Docker
platform. It checks the E2 baseline before service, signed validator reads,
denied writes, rejection of the startup bearer for data access and refusal
of a second writer in that epoch. While the writer is live, a separate
ordinary server starts with the generated first-reader arguments and a
test startup token. It verifies the actual loopback claim and first-head
receipts, pins the baseline and serves a signed Pending read. The check
opens the reader's local copy with the tenant key and refuses plaintext.
The Create stays reserved; this is not an Azure deployment.

Separately, the runner checks a standalone encrypted `DisposableV1` writer
in a separate Linux test process. The parent receives HTTP 204 over a
private Unix socket and immediately kills the writer with `SIGKILL`.
Restarting at the claimed epoch must leave membership and authority
unchanged. After an explicit, guard-checked transfer, a fresh volume
restores the acknowledged checkpoint byte for byte with the original
capacity file and key. The replacement publishes a new baseline and
acknowledges another write, which the test recovers independently from
Azurite. This is not a transfer of a dashboard reservation, an ACA
storage qualification or a general encrypted disposable recovery command.

**Exercise encrypted restore under disk pressure (local only).** On Linux
x64 with Python 3.11+, Cargo and local Docker with cgroup v2, run
`python3 tests/ha_encrypted_capacity.py` from the repository root. Use the
runner, not the ignored Rust tests directly. It builds the optimized
(`--release`) server test binary. Each case runs without a
network as UID 10001 in a fresh read-only container with half a CPU, 1 GiB
of memory and no swap. It checks the limits, private tmpfs sizes, 4 KiB
blocks and test executable digest before starting. Do not substitute a
host directory or shared volume.

On the 192 MiB pressure mount the writer refuses the former threshold
that omitted setup files. It also refuses one block below the corrected
requirement plus reserve, before registration or payload reads. At the
threshold, the encrypted restore passes the claim check.
Filling the mount during a later download leaves a
partial file and can prevent quarantine from being recorded. Reopening
the ledger still charges that attempt: the old threshold no longer
suffices. After releasing only the test filler, a **new** attempt restores
the same encrypted database. It neither resumes nor removes the partial
download. Never clear a reservation just because free space increased.
The new attempt then claims the writer. While it publishes the first
baseline, the test consumes real blocks until the first write no longer
fits with the original charge and reserve. The archive head advances,
but the listener must stay closed and the charge must remain intact.

The second case keeps the filler in place from the exact threshold
through claim, initial snapshot, `/ready` and the first synchronous
write. It then consumes real blocks outside the writer directory on the
same mount. With one block free, a grouped PUT returns
`507 writer_image_space_insufficient` without changing the database,
reservation ledger or archive head. The writer stays ready.

After space is restored, the same PUT commits locally at sequence 4.
The test pauses the archive before its first status-file replacement
and fills the mount. The PUT returns `502 write_outcome_unknown`, not an
acknowledgement. Freeing space does not revive this writer: readiness,
reads and writes return 503. An explicit transfer to a separate empty
mount recovers the byte-identical encrypted database at the acknowledged
sequence 3 and publishes a new epoch 3 baseline. Vector 4 is absent
because this failure preceded archive publication. A 502 alone does
**not** establish that a write was lost; do not blindly replay it.

The third case uses the separate 256 MiB temporary filesystem for a
writer that acknowledges writes after archival, replaces snapshots and
recovers through sequence 19.

The fourth case seeds 32,000 encrypted 64-dimensional vectors in batches
of 500, builds the HNSW index and checks five synchronous acknowledgements
against the epoch 2 archive head. After a clean stop and manual transfer,
the epoch 3 writer replays the checkpoints on a different empty 192 MiB
tmpfs using the original key and capacity file. It must publish a fresh
baseline at sequence 69 and serve all 32,005 vectors and payloads unchanged.
Exact search works before the in-memory HNSW index is rebuilt:
`approximate_ready` must return `409 index_not_ready` until `approximate`
builds it. The test checks both encrypted files after the searches.
This case tests replacement, not a process crash or automatic failover.

The JSON report
`vlite.encrypted-writer-local-exercise/1` includes phase samples and
cgroup memory events. Each phase must see the configured 1 GiB memory
limit, no OOM events or kills, and a peak no greater than the final
container reading. The optional group-kill counter must agree even when
absent. It always reports `qualified:false`: the executable
is a test binary, the archive is in memory, tmpfs consumes memory and
samples can miss transient disk peaks. This is not an ACA quota measurement
or a deployment approval.

**Installer startup on ACA (TEST only).** An isolated `seed-install` init
container read its generated bundle from a Secret volume and its key from
an app secret. On the same replica, a non-root witness verified the database
and completion digests before and after a main-container restart. The main
restart count rose to one; the init restart count stayed at zero. Do not
depend on init running again on every writer restart. This was an `EmptyDir`
probe, not a serving writer or persistent storage qualification. The generated
installer uses create-only sealed placement, not the generic `O_TMPFILE`
installer.

In a separate no-ingress test on a dedicated NFS share, a loopback-only
encrypted writer verified the opened installation, wrote a vector, and
read it back after both a main restart and a replica replacement. Stop
and confirm zero replicas before starting a replacement. This test used
one writer at a time, not archived HA maintenance. It does not establish
mount exclusion, recovery after node loss or production provisioning
authority. Keep the `storage_unqualified` refusal.

When the generated installer and main container both omit
`resources.ephemeralStorage`, their readback must either omit it on
both or show the same documented default on both. For example, ACA
reported `1Gi` on both containers at 0.25 vCPU in the NFS test. A
one-sided value, `null`, or the wrong size does not prove delivery.
Explicit sizes still have to match the request. A matching readback
alone does not prove the running writer opened the installed database.

**Local fault suites.** These run without Azure:

| Command | Shows | Does not show |
|---------|-------|---------------|
| `cargo test --features server --lib tenant_provisioning` | Durable intents and idempotency, reservation/route CAS, guards, fake-ARM create/update/delete/stop, unknown-outcome reconciliation, no adoption, retention on cancel/retire, reader anchoring/eligibility, schema compatibility, admin REST/CLI refusals and redaction | Real ARM/ACA behavior, Azure RBAC or mounts, clock/freshness, stop proofs, timing or storage measurements |
| `cargo test --features server --lib epic_005` | The reader/retirement subset, including stale plans, races, withdrawal-versus-reservation races, failed-to-healthy fleet observations and route drift | ACA replica replacement, reader-pin/RBAC policy-propagation lag (ITEM-008/019), reader routing or reader qualification (ITEM-021) |
| `cargo test --features server --lib tenant_provisioning::worker` | The control worker: one claim and one attempt per invocation, every gate refusing in order before the claim and the adapter, production never building the adapter without proofs, one test-proof attempt provisioning a writer through `ArmClient` on a loopback fake (`tenant_provisioning::arm`), a lost claim race and a foreign claim refusing `actuator_fence_unproven`, a refused dispatch reported `failed`, an unknown dispatch kept uncertain and never retried, cancelled operations, unknown IDs and store faults failing closed, no control-state write | Real Azure ARM, `ActuatorStopped` proofs, polling pace, a Job execution on ACA |
| `pwsh -NoProfile -File deploy/azure-container-apps/ha/test.ps1` | The worker Job template (TEST-014): manual trigger, parallelism 1, one completion, `replicaRetryLimit` 0, a dedicated identity that no serving role holds, only the control-target secret, the `work` invocation, never referenced by `deploy.ps1`, and the qualification gate still refusing | That the Job runs on ACA, the identity's RBAC grants, or that the projected `client_id` belongs to that identity |
| `cargo test --features server --lib -- transfer_verbs tenant_provisioning::transfer::` | The [transfer verbs](#transfer-a-managed-targets-writer-dd-009-command-line-only) on in-memory stores: a managed target moved to its next epoch end to end; a legacy target, another store or prefix and a moved generation refused before anything is reserved; the managed mark set only by a transfer's reservation and never removed; a report the authority outran never acknowledged; a dispatched transfer never cancelled, including dispatches racing the cancel; HTTPS cancel and work without the store refused `transfer_cli_only`; one canonical store ID; `work` refusing the steps after T in production (`qualification_missing`) and, with a fake suffix runner or E5's driver over pending ports, claiming, resuming and ending them | Azure Blob behavior, a running old or successor writer, production suffix ports, any ACA run |
| `cargo test --features server --test server_cli tenant_deployment` | Routes are opt-in and refused before a database is created; the transfer verbs ignore the ambient backup key | Any served lifecycle |
| `python tests/openapi_contract.py`, `python tests/admin_route_coverage.py` | Routes are registered with their OpenAPI contracts and are admin-only | Behavior |

Every test should pass. A refusal listed above is the expected result, not a
failure to work around. Passing suites do not complete the epic or any gate:
OD-002/004/005/006, ITEM-008, ITEM-021, MEAS-005/006 and GATE-005 stay open,
and auto-failover stays off by default.

### Control worker and ACA Job

`vlite-server tenant-deployment work` is the control worker
(design-tenant-provisioning ITEM-022). **This is not a dry run.** For a
create, the worker can read live usage and authorization data before a
claim and can dispatch a create after it. The ACA Job template is not a
qualified deployment path.

```sh
vlite-server tenant-deployment work [--operation <id>] [--aca-job <job resource id>] \
  --target-file target.json --object gateway/control-state.json --admin-dir /data/admin
```

The worker Job template passes `--aca-job`, its own exact resource ID
(`/subscriptions/<sub>/resourceGroups/<group>/providers/Microsoft.App/jobs/<job>`;
a malformed value is `invalid_arguments` before anything is read). Only with
it, and only when ACA's injected job name is that job, does the attempt ID
carry an `@aca-execution:<execution>` label that helps an operator find the
holding execution. The label is not evidence: a claim held by another
attempt is still refused `actuator_fence_unproven` (OD-002).

It takes the same `--target-file`, `--object`, `--admin-dir` and optional
`--shared-key-file` flags and the same admin-directory lock as the other verbs
(`admin_dir_busy` while a server or another CLI holds it). One invocation does
the following, once:

0. **Release sweep (ITEM-024).** Before selecting anything, it finishes
   every sealed cancellation whose reservation release failed: a slot
   still reserved by an operation with the cancellation requested, no
   receipt and a sealed `Cancelled` terminal record. It reuses that seal
   and the same release an admin cancel runs, and it never seals, activates
   or touches another operation's slot. Each confirmed release attempts an
   audit event (`tenant_deployment_release_recovered`) and is listed in the
   output's `releases_recovered`, with whether that event was recorded. If a
   record is unreadable or a release stays
   unconfirmed, the invocation fails, the error names the operation and
   ends `; no operation was attempted`, and nothing is selected or
   claimed. Errors after any confirmed releases list their operation IDs
   and audit-recording status in the error message.
1. **Select.** With `--operation`, that operation. Otherwise, scan unclaimed,
   unsealed `create` reservations in ascending operation ID, skipping
   cancellations. Defer valid encrypted creates to avoid starving ordinary
   creates; keep the first deferred one for diagnostics if no ordinary
   create is available. If neither exists, print
   `{"outcome": "idle", "releases_recovered": [...]}` and exits 0. An
   unknown ID answers `operation_not_found`. Without
   `--operation`, the worker lists the operations prefix once per invocation
   and stops at the first unreadable store or record (it fails closed rather
   than skipping it). Neither claims anything.

   Two named operations take other paths before the create gates below:
   - A `set_readers` change for a present fleet reloads the writer/archive
     binding and stored reader approval. For a managed writer, the worker
     reads the claim and first-head receipts from the Create's archive,
     never a destination supplied by the reader profile. It uses the
     control target's explicit managed identity, distinct from the writer
     and reader. Without that identity it refuses `reader_enrollment_unproven`.
     Passing enrollment and preflight does not prove pin permissions or
     fleet eligibility: production still refuses `pin_scope_unproven` before
     a claim. Only a named encrypted reader create can request the original
     tenant key and reader startup token after these gates. The adapter
     retains the admin lock, verifies the operation and enrollment, and
     reopens private custody at staging. Automatic selection and readback
     do not acquire credentials.
     This worker does not compose reader removal.
   - A [transfer](#transfer-a-managed-targets-writer-dd-009-command-line-only)
     requires the CLI and `--authority-target-file` for the bound store.
     Without that store it refuses `transfer_cli_only`. Do not pass the
     authority file for any other operation or for automatic selection.
2. **Create gates before a new claim:**
   `operation_not_provisionable` (the reservation is gone or cancelled, or the
   operation is sealed); `actuator_fence_unproven` if another attempt already
   holds the claim (see step 3); then the writer profile, which refuses 409
   `profile_unsupported` for a non-create that reaches this path,
   503 `operation_input_unavailable` if the retained
   profile content is missing or corrupt, and 422 `operation_request_invalid`
   if the profile is legacy or does not match the strict writer-profile
   schema. The accepted inventory and stored archive target must match.
   The worker reads `tenant-provisioning/preflight.json` under the locked
   admin directory (`vlite.tenant-preflight/1`). An absent or inapplicable
   qualification gives `qualification_missing`; a malformed record refuses
   `preflight_record_invalid`. The environment, pinned images and expiry
   must match. An owned app mounting Azure Files (including NFS) refuses
   `storage_unqualified` when evaluated for qualification. The worker then
   checks live Consumption core headroom and the operator's app allowance
   (`quota_unproven`, `quota_exceeded`) and the approved subscription and
   peak caps (`budget_unapproved`).

   The worker checks the seed launch and key binding next. For a valid
   `secret_reference` seed it refuses `seed_key_provenance_unproven` before
   building the adapter or claiming the operation. Use `seed-writer` for
   the separate custody-checked `admin-seed` claim or enable automatic
   seeding at REST submission. Neither releases another worker's claim.

   A new ARM create requires operation-bound names and a live proof of the
   declared resource group, actuator identity, host apps and environments.
   Without a bound adapter a new create refuses `create_primitive_unproven`;
   a declared but unproven boundary refuses `isolation_unproven`. The
   provisioning group's own listing must show an active, unconditional
   app-write assignment to the actuator at that exact group. A grant on
   an existing app or eligibility to activate a role is not enough.
   Conditional grants and eligible roles still count when checking for
   disallowed privileges. The optional built-in Container Apps Contributor
   role must be explicitly declared for the isolated group. It neither
   attests inherited admins nor grants managed-identity attachment.
   Do not grant it on a shared group.
   These checks do not authorize an in-place update, stop or delete.
   An unclaimed, uncancelled create remains eligible for selection.
   To run a different one, pass `--operation`, or cancel the refused one.
3. **Claim.** A compare-and-swap on the operation journal records this
   attempt under a fresh `worker-<hex>` ID. If another attempt claimed the
   operation first, or wins the race, the worker refuses
   `actuator_fence_unproven` and does not try another operation. A stale or
   foreign claim is never taken over: takeover keeps refusing
   `actuator_fence_unproven` until a production `ActuatorStopped` proof exists
   (OD-002). There is no flag to force it. Once the claim succeeds, the
   operation stays claimed by that attempt whatever its outcome
   (`provisioned`, `failed` or `unknown`): no later invocation selects it,
   and an explicit `--operation` refuses `actuator_fence_unproven`.
   Stopping the worker is not enough. The previous identity must be unable
   to submit another mutation, and every Azure operation it already
   submitted must have reached a known terminal outcome. A local timeout
   establishes neither condition. Preserve the journal and operation IDs;
   do not retry a timed-out request under a new identity.
4. **Attempt.** It runs one provision attempt. Each cloud action is journaled
   before it is sent and is settled only from an exact readback. The worker
   never retries an action, and apart from the step 0 release sweep it
   never writes the control state. Only the
   existing activation compare-and-swap publishes a route, and that needs
   separate readiness, delivery and serving-freshness evidence.

A result is printed as JSON on stdout with exit 0. An error is printed as
`{"error": "<code>: ..."}` on stderr with exit 1, the same as the other verbs.
Once an operation is selected, the error also ends with
`; operation <id>, attempt <id>, outcome <outcome>`:

| Outcome | Exit | Meaning | What to do |
|---------|------|---------|------------|
| `idle` | 0 | Nothing to claim. | Nothing. |
| `provisioned` | 0 | Every profile resource was created or verified, and every step is settled. The tenant stays unrouted. | Do not infer readiness or activation. |
| `blocked` | 1 | A gate or the claim refused. Nothing was dispatched. | Resolve the named code, or wait for its owner decision. Rerunning does not clear `actuator_fence_unproven`. |
| `failed` | 1 | The attempt ended without provisioning (for example, Azure refused an action), and every journaled step is settled. It is not retryable: the operation stays claimed by this attempt until an `ActuatorStopped` proof exists (OD-002). | Read `status`, then escalate. A new attempt cannot take over this claim. |
| `unknown` | 1 | A step's outcome, the claim's own write or the journal readback is unknown. A claim can be uncertain before any step is recorded, so zero `uncertain_steps` does not rule this out. | Do not rerun, and do not edit records. Escalate (see uncertain outcomes above). |

Each attempt on a selected operation appends a `tenant_deployment_attempt`
event (operation, attempt, outcome and refusal code) to the admin
directory's `audit.jsonl`. The operation journal in Blob storage is the
durable record.

**ACA Job (rendered and tested offline only).** `New-VLiteHaWorkerJobTemplate`
(`deploy/azure-container-apps/ha/templates.ps1`) renders a
`Microsoft.App/jobs` body for the worker. It is a pure, offline renderer.
`deploy.ps1` never calls it, and `Assert-VLiteHaQualification` still blocks
every HA deployment, so nothing in this repository creates or starts the Job.
Do not create it by hand. The rendered Job has:

- `triggerType` `Manual`, `parallelism` 1, `replicaCompletionCount` 1 and
  `replicaRetryLimit` 0. One execution starts one replica that runs `work`
  once. A retried replica would be a second attempt.
- `replicaTimeout` from `WorkerReplicaTimeoutSeconds` (default 1800, allowed
  300 to 14400).
- Its own user-assigned identity, `WorkerIdentityId`. This must differ from
  the gateway, writer and reader identities (compared case-insensitively).
- Exactly one secret, `control-target-g<SecretGeneration>`. It holds
  `ControlTarget` with only `client_id` replaced by the worker identity's
  client ID. That client ID must be a lowercase GUID and must differ,
  compared case-insensitively, from the `ControlTarget` and `ArchiveTarget`
  client IDs; the configuration has no other client IDs (serving identities'
  are not checked). The secret value is re-serialized from the validated
  object, so duplicate JSON keys cannot carry an unchecked value. Only
  managed identity is accepted, never a shared key. The secret is projected
  to `/run/vlite/control-target.json`. There is no admin token, seed, trust,
  archive or Azure Files mount, and no environment variables, ingress or
  probes.
- `--admin-dir /data` on an EmptyDir volume, so the audit log lasts for one
  execution only. Container logs carry the JSON result.

Inputs are `WorkerJobName`, `WorkerIdentityId`, `WorkerCpu`, `WorkerMemory`,
`ControlTarget` and, optionally, `WorkerReplicaTimeoutSeconds`. The offline
tests do not prove that the projected `client_id` belongs to
`WorkerIdentityId`, the identity's RBAC grants (none are rendered), or how ACA
runs the Job.

### Rehearse the first encrypted writer

**Only for an isolated test tenant.** The first recorded bootstrap step
precludes legacy installation, cancellation and release. There is no supported
encrypted `disposable-v1` launch on ACA yet. Do not use this to onboard a
customer. The command writes Blob state, not ARM resources.

Start with an unrouted, reserved, linked encrypted Create with a generated
installer, published seed and acknowledged live read-only credential. Request
`?reader_trust=true` on Create to retain the reader verification bundle.
If cancellation wins the journal update first, bootstrap is excluded even
if the control write fails. Retry the same cancellation to finish it. For
the CLI, stop the admin server to release its lock. Use the **same** private Linux admin
directory, control object and operation ID, not a second Create or Transfer.
The control target must identify a dedicated managed identity distinct from
the writer's, on the default Azure endpoint. No shared key or alternate
authority target is accepted.

```sh
vlite-server tenant-deployment bootstrap-writer --operation <create-id> \
  --request-file bootstrap.json --target-file control.json \
  --object gateway/control-state.json --admin-dir /data/admin
```

Use the Create status's digest and lifecycle generation, the credential ID
(never its token), and the exact retained archive target including the writer
client ID. Example test limits below are not qualified capacity:

```json
{
  "request_digest": "<create-digest>",
  "expected_lifecycle_generation": 1,
  "validator": "<credential-id>",
  "policy": {
    "target": {"account":"<account>","container":"sets","coordination_container":"coordination","prefix":"tenants/<deployment>/","client_id":"<writer-client-id>"},
    "enabled": true, "drill_every": 0, "archive": {"enabled":true},
    "disposable_writer": {"max_unarchived_commits":8,"max_unarchived_bytes":1048576}
  },
  "ack_irreversible": true,
  "step": {"kind":"publish"}
}
```

**Controller publication at startup.** For a paired dashboard Create,
add `writer_publication_approvals` to `--tenant-deployments-file` and restart
the controller. Each list entry contains only `operation_id` (the original
Create ID) and `request` (the complete object above, not a filename). Never
put a token or an acknowledgement of loss in the request. Omit the array
or set it to `[]` to disable startup approvals. IDs must be unique and disjoint
from `installer_delivery_approvals` and `pending_writer_renewals`. To allow
a later local transfer decision without another restart, also set
`"local_writer_transfers":["<create-id>"]` at startup. Only unique IDs in
the publication list are accepted. This list does not authorize transfer.

**Approval after startup (isolated Linux tests only).** To create tenants
in **Tenants** without restarting for every publication, set
`"watch_writer_publications":true` at controller startup. It defaults to
`false`. Use a private supported `VLITE_ADMIN_DIR` (mode `0700`) and a
dedicated managed controller. Startup refuses an unverifiable directory.
For a new paired Create, enable `auto_seed_installer`, request reader trust
and acknowledge the initial read-only credential as usual. The watch
does not authorize a publication by itself.

Once you have reviewed the Create, prepare this document as the controller's
OS user. Embed the complete reviewed `publish` request, not a string or
path. Use the `actor` in the original
`tenant_deployment_accepted` audit event for `principal`. Do not include
credentials or a loss acknowledgement.

```json
{
  "schema":"vlite.local-writer-publication/1",
  "operation_id":"<create-id>",
  "tenant_id":"<tenant-id>",
  "principal":"<original-create-actor>",
  "request":{
    "request_digest":"<create-digest>",
    "expected_lifecycle_generation":1,
    "validator":"<credential-id>",
    "policy":{
      "target":{"account":"<account>","container":"sets","coordination_container":"coordination","prefix":"tenants/<deployment>/","client_id":"<writer-client-id>"},
      "enabled":true,"drill_every":0,"archive":{"enabled":true},
      "disposable_writer":{"max_unarchived_commits":8,"max_unarchived_bytes":1048576}
    },
    "ack_irreversible":true,
    "step":{"kind":"publish"}
  },
  "watch_transfer":true
}
```

`watch_transfer` is optional and defaults to `false` (publication only).
Set it to `true` to watch for a **separate** transfer decision after
publication. To also let the controller record a separate operator review
of the transferred writer, include `"watch_configuration":true` alongside
`"watch_transfer":true` in this original file. It defaults to `false`
and is refused without transfer opt-in. Neither flag approves a decision.
In the locked admin directory, use a new private regular
file (mode `0600`, one link, at most 4096 bytes) and install it without
overwriting any prior approval. Here `op` is the original Create ID and
`approval` is the temporary filename in the same directory:

```sh
mv -nT -- "$approval" "tenant-publication-$op.json" && test ! -e "$approval"
```

If the temporary file remains, stop and inspect the existing approval.
The controller checks reserved Creates in rotation, alternating with
startup approvals. It ignores local publication files for IDs in any
startup publication, installer delivery or writer renewal list. It does
not rescan configuration or enumerate the directory. Keep the file
unchanged for review and any transfer. The publication attempt audit
records the file digest as `approval_sha256`, not its contents.
Removal cannot undo an admitted
action. On `tenant_writer_publication_failed`, inspect the journal, move
the rejected file out of the watched name and wait for
`tenant_writer_publication_waiting` before reinstalling. Editing in place
does not rearm the watch. Restarting checks retained decisions again.
After journal admission reconcile with the original request only.

The controller waits for credential acknowledgement, verifies the original
reservation, signer, pinned reader trust, seed and policy under its existing
lock, and archives the seed. It checks one approval at a time, independently
of Pending renewal. Audit actor `worker:writer-publication` records attempts,
not success. Watch for `tenant_writer_publication_failed` and check the
Create's `next_step` for loss review. A failed journal
write after profile selection can be reconciled with the same approval.
After verified publication the worker retires the entry unless configured
to watch for a local decision. It does not keep publishing while it waits.

**Review while the controller runs.** Leave the publication approval in
place. In **Tenants**, enter the original Create ID, select **Check status**,
then **Review seed loss report**. Sign in as the administrator who created
the tenant (all holders of the same bootstrap admin token share one identity).
The button requests
`GET /v1/admin/tenant-deployment-operations/{operation}?seed_review=true`.
The controller verifies the original custody, paired trust, acknowledged
validator, settled journal, owner version and current epoch-1 authority.
It reads the encrypted archive to compare the database and bundle with
the original seed. This can take longer than a status check.

The response adds `seed_review.report` and `seed_review.acknowledgement`
beside `operation`. The report ID is the CLI's original ID; epochs and
archive sequence are decimal strings to preserve precision. Do not hash
this presentation to reconstruct the ID. The acknowledgement contains
the values for a **separate** manual decision, not a record of approval.
Unauthenticated requests return 401. A different administrator or missing
or mismatched approval gives 409 `seed_review_unbound`. If the journal
changes during review (`seed_review_stale`), check status again. An interrupted,
damaged or transferred publication cannot be reviewed or repaired by GET.
Both review options default to `false` (status only). Enabling both, or
using malformed, repeated or unknown parameters, gives 400 `invalid_query`.

`published` means the encrypted epoch-1 seed is archived, not that an app is
serving. Review `seed_review.report` or the CLI's `bootstrap.report`
independently. Loss is **unknown**, not zero, without a source observation.
`ack_irreversible` selects the path; it does not accept loss. Choose only
one of the following ways to acknowledge that specific report.

**Local decision with the controller running (Linux).** Only for a Create
listed in `local_writer_transfers` or published with `watch_transfer:true`
in its private approval. As the controller's OS user,
prepare a new private file in the same locked `VLITE_ADMIN_DIR`, outside
the watched name. Use the Create status for the IDs and `request_digest`,
the original `tenant_deployment_accepted` audit event's `actor` for
`principal` (not a token), and the exact `seed_review.acknowledgement`.
Set `accept_unknown_loss` to `true` only after explicitly accepting that risk.
No other fields, paths, credentials or policy are accepted.

```json
{
  "schema":"vlite.local-writer-transfer/1",
  "operation_id":"<create-id>",
  "tenant_id":"<tenant-id>",
  "principal":"<original-create-actor>",
  "request_digest":"<create-digest>",
  "accept_unknown_loss":true,
  "acknowledgement":{"report_id":"<reviewed-id>","expected_epoch":"1","expected_revision":"<reviewed-revision>"}
}
```

Use a regular, single-link file of at most 4096 bytes, mode `0600`. Install
it atomically without replacing an earlier decision. For example, with
`op` set to the original 32 lowercase hex digits and `decision` the private
temporary filename in that directory, run there:

```sh
mv -nT -- "$decision" "tenant-transfer-$op.json" && test ! -e "$decision"
```

If the temporary file remains, stop and inspect the existing decision.
Installation authorizes the transfer; removal cannot cancel an in-flight
transfer. Keep the decision and original grant intact for reconciliation.
The controller checks the file identity and bytes again under the seed lock,
including after recording the transfer action. Its audit event names
`operator:local-writer-transfer` and the decision's `approval_sha256`, not a
verified human identity or a success receipt. For a watched publication it
also records `publication_sha256`. On `tenant_writer_transfer_failed`,
check the Create's status and preserve the rejected decision outside the
watched name. Wait for `tenant_writer_transfer_waiting` before installing
a reviewed decision again. Editing in place does not restart a failed attempt.
Restarting the controller checks a retained decision again. After a journal
write, reconcile only with the original acknowledgement.

A settled third journal step and the `first writer
transfer recorded` message mean the transfer completed, **not** that the
tenant is serving.

**Review the transferred writer while the controller runs.** Keep the
publication grant and local transfer decision in place. In **Tenants**,
as the original administrator, select **Check status** for the same Create,
then **Review writer configuration**. This requests
`GET /v1/admin/tenant-deployment-operations/{operation}?writer_review=true`.
The controller verifies the encrypted seed, original key and paired trust,
settled transfer and current unclaimed epoch-2 authority. If the grant,
transfer opt-in or decision is missing, expect 409 `writer_review_unbound`.
If the journal changes (`writer_review_stale`), check status again. A
missing or interrupted transfer cannot be completed by this read.

Compare `writer_review.approval_draft` (reserved app ID, configuration
digest, transfer receipt and binding hash), `authority_revision` and the
five `projection_sha256` values with the offline plan below. The preview
is `deployable: false`. It omits the ARM body and phase-two ID. It does
not record approval, send credentials, initialize Pending or route traffic.

**Record a reviewed configuration without stopping the controller.** This
option applies only to dynamic publications with both watches enabled.
After independent review, keep the original publication and transfer files
unchanged. Prepare a third private file using the same directory, size,
ownership and single-link rules. Use the lowercase SHA-256 of each original
file's exact bytes (including any final newline). Copy the entire
`writer_review` object from the authenticated GET, not the enclosing
response, a CLI body or a deployment approval. Replace the illustrative
empty object below; an empty or partial review is refused.

```json
{
  "schema":"vlite.local-writer-configuration/1",
  "operation_id":"<create-id>", "tenant_id":"<tenant-id>",
  "principal":"<original-create-actor>", "request_digest":"<create-digest>",
  "publication_sha256":"<publication-file-sha256>",
  "transfer_sha256":"<transfer-file-sha256>",
  "controller_pending":false,
  "writer_review":{}
}
```

Choose `controller_pending` explicitly: `false` for manual Pending, `true`
for separately granted controller initialization. The first recorded choice
is immutable. To wait for a separate live capacity request, also include
`"watch_capacity":true` before installing this file. It defaults off and
does not change the recorded approval. Install the reviewed file without
overwriting an existing one:

```sh
mv -nT -- "$configuration" "tenant-configuration-$op.json" && test ! -e "$configuration"
```

The controller audits the three file hashes, checks the current unclaimed
writer against the review and records the same create-only approval as
`approve_writer`. `tenant_writer_configuration_approved` confirms readback,
not deployment. The audit records an attempt, not success. This does not
initialize Pending, qualify capacity, contact ARM or change routing.
On `tenant_writer_configuration_failed`, inspect the operation before
retrying. Move the configuration decision out of its watched name and wait
for `tenant_writer_configuration_waiting`. Editing in place does not rearm
the watch. A restart checks retained files again. After an uncertain write,
reconcile only the same decision; removal cannot undo it.

**Review storage without stopping the controller.** After the configuration
approval is recorded, keep all three private decisions in place. As the
administrator who created the tenant, select **Check status** and then
**Review writer storage** in **Tenants**. This requests
`GET /v1/admin/tenant-deployment-operations/{operation}?capacity_review=true`.
Use only one review option per request. The writer must still be unclaimed
at epoch 2. Either Pending mode works; a Pending decision is not required.

`capacity_review` gives the authority revision, configuration approval
SHA-256, documented replica allowance, restore and initial writer floors,
and minimum storage budget including restart. `before_download` and
`before_claim` give **additional** bytes and inodes needed at those points,
not amounts to add together. The allowance is shared with the writable
container layer. These are the same calculations as `capacity_requirements`
below, not measured free space. Both `qualified` and `deployable` are false.
No scratch directory is accepted, no witness is published and no app is
created. Actual measurement requires a separate private request.

On `capacity_review_unbound`, check the original account and retained
decisions. On `successor_approval_missing`, check for confirmed approval;
this read cannot record it. If the operation changed during review,
check status again. Do not substitute a different approval or reuse an
estimate after a claim.

**Check compute without stopping onboarding.** With the same approvals
and unclaimed writer, select **Check writer compute quota** in **Tenants**
(`GET /v1/admin/tenant-deployment-operations/{operation}?compute_review=true`).
The controller checks the generated `EmptyDir` writer against the current
image and environment evidence, app allowance and subscription budget in
`tenant-provisioning/preflight.json` under its locked admin directory.
It reads the environment's `/usages` as the controller identity, not the
administrator's Azure account. The request takes no profile or quota values.

The response gives the configuration approval digest, epoch, authority
revision and peak demand including overlapping revisions. For example, a
single 0.5 CPU/1 GiB writer needs a peak of one app, 1,000 millicores
and 2,048 MiB. It does not expose raw usage or reserve that capacity.
For `quota_unproven`, check `Microsoft.App/managedEnvironments/usages/read`
and the Consumption meter. `quota_exceeded` (409) means the peak did not
fit. `budget_unapproved` means the operator budget did not cover it.

An existing delivery intent or a change to the approvals during the check
prevents success. This early check requires neither Pending consent nor a
deployment approval. It does **not** replace the `preflight_writer` CLI
step below, which also reproduces the reviewed capacity file and deployment
configuration. Neither check qualifies storage or authorizes deployment.

**Managed live check (not qualification).** On 2026-12-24, West US 2
Consumption Job `e38e0669e4c04506b2c98a94429d677c` ran the ordinary
`2c23ac0d` server with a synthetic paired Create. Unlike the CLI trial,
the controller kept its administrator lock throughout the HTTPS checks.
Its identity received four usage denials before a temporary Reader grant
on that environment took effect. The review then returned the example
peak above, with the same epoch, revision and approval digest as the live
storage review. Removing the operator record returned `qualification_missing`;
removing the private configuration instead returned `compute_review_unbound`.
Restoring both reproduced the successful result.

The operation stayed Reserved and unrouted. All 30 Blob entries and their
ETags stayed unchanged through review. There was no Pending initialization,
credential dispatch or writer deployment. The single replica finished
without a restart. Both synthetic prefixes were emptied, the grant and Job
removed and the protected inventory verified. The controller still needs
its own usage permission at runtime.

For [live Pending admission](#successor-renewal-and-readiness), leave all
three decisions in place. When switching to startup grants instead, preserve
the decisions outside their watched names and remove conflicting startup
entries. Offline commands still require stopping the controller.

**Offline CLI decision.** Stop the controller to release its administrator
lock. Remove any startup entries for the operation and preserve its local
decisions outside the watched names before restarting. To retrieve the report
offline, run the CLI above with the **unchanged** `publish` request. For a
settled publication this rechecks the archived seed without creating another
one. Only after approval replace `step` with the following, using the matching
`seed_review.acknowledgement` or `bootstrap.acknowledgement` values, and
run the command again. The epoch is a decimal **string**.

```json
{"kind":"transfer","acknowledgement":{"report_id":"<reviewed-id>","expected_epoch":"1","expected_revision":"<reviewed-revision>"}}
```

`transferred` returns the phase-two ID and receipt. The original Create
still holds its reservation; epoch 2 has a base but no writer. Retain the key,
staged files and receipts. On an interrupted response retry the same step
with the same inputs. Do not recreate missing evidence or repeat publication
after transfer. A claimed seed without a head requires investigation; a
successor that already claimed is not an unclaimed transfer replay.

To inspect the proposed writer **before it claims epoch 2**, keep the same
reviewed acknowledgement and replace `step` with:

```json
{"kind":"writer_plan","acknowledgement":{"report_id":"<reviewed-id>","expected_epoch":"1","expected_revision":"<reviewed-revision>"}}
```

`bootstrap.plan` is a **nondeployable preview** for the original reserved
app, not a second app. It shows one internal writer using `EmptyDir`, Full
durability and archive-before-ack. Check the transfer receipt, app ID,
configuration digest and five projected file hashes. The capacity file is
only a reference: the preview supplies neither a measurement nor a secret
value. It requires the recorded signer and trust bundle, does not change
the reservation, and stops working once a writer claims the transfer.
Do not submit the body to ARM. The original installer's approval does not
authorize this configuration.

After independently reviewing the preview, record the configuration decision
with `step.kind` set to `approve_writer`, the same `step.acknowledgement`,
and `step.approval` set to the exact `bootstrap.approval_draft` object.
Do not copy the body or add secrets. The command regenerates the draft from
the current unclaimed transfer and original key custody. An exact retry
reads back the same create-only record; a changed or conflicting approval
is refused. If the command is interrupted, retry the original request, not
a replacement. `writer_configuration_approved` still reports
`deployable: false`: it neither approves measured capacity nor sends
credentials, starts a replica or activates routing.

Choose who will start Pending validation **on the first approval**. For
manual `publish_pending`, omit `step.controller_pending` (the default is
`false`). For [controller initialization](#successor-renewal-and-readiness),
include `"controller_pending":true` in the `approve_writer` step, **not**
in `approval_draft`. This creates a distinct configuration approval that
refuses manual `publish_pending`. Existing approvals remain manual: retrying
cannot switch modes, even if the control projection is now absent.

To size that approved writer **before any deployment**, repeat the same
`step.acknowledgement` with `step.kind` set to `capacity_requirements` and
no other step fields. The command regenerates the review and requires the
recorded approval to match it byte for byte. It reads that record before
and after reading the transfer's archive metadata. A missing record returns
`successor_approval_missing`. A changed or corrupt record, or one made stale
by a later guard change, returns `successor_approval_mismatch`. The command
never creates, repairs or replaces the record.

The command uses the confirmed encrypted seed key to read the transferred
base. It reports the writer's database (D), replay segment (S) and bundle
(B) sizes, plus the restore floor `2(D+S) + B + 64 MiB`.
`bootstrap.headroom_bytes` is the documented Consumption ephemeral storage
for the approved size minus **only the restore floor**. It is not free
space for writes. The
[per-replica allowances](https://learn.microsoft.com/azure/container-apps/storage-mounts#ephemeral-storage)
are:

| Approved size | Allowance |
| --- | --- |
| 0.25 vCPU / 0.5Gi | 1 GiB |
| 0.5 vCPU / 1Gi | 2 GiB |
| 1 vCPU / 2Gi | 4 GiB |
| 2 vCPU / 4Gi | 8 GiB |

The command refuses with `seed_successor_capacity_unsupported` if the
writer has any other size, a workload profile, a second container or any
volume besides the `data` `EmptyDir` and `Secret` projections. It refuses
with `seed_successor_capacity_insufficient` if a writer phase or the
minimum restart budget exceeds the allowance, or if a snapshot would
exceed the size limit at first write or on the subsequent restart.

The result also binds the writer to its approval:

- the approval SHA-256
- the configuration digest, receipt and binding
- the phase-two ID and authority revision
- the base and the archive-policy SHA-256

An exact retry returns the same result. Apart from the local audit log,
sizing writes nothing.

`bootstrap.writer_floor_bytes` is the largest of three **logical**
floors: restore, `first_publication.floor_bytes` and `first_write.floor_bytes`.
The latter two describe the work of each phase, not all the files
created since the last volume sample. Each `floor_bytes` includes
the restored database once, not the released restore reservation.

- `first_publication` allows for the first snapshot, claim records,
  runtime state and journal.
- `first_write` includes the retained baseline (`retained_spool_bytes`)
  and a possible replacement snapshot. The reviewed policy's full
  `max_unarchived_bytes` (`growth_bytes`) must fit in both the database
  and the replacement. Do not add the retained spool a second time.

Use the separate `additional_bytes` and `additional_inodes` under these
two fields for the **live** startup checks. Do not sum them:

- `before_download` starts with the ledger already open. It covers the
  restored database, registration, intent, image, directories and empty
  work journal, plus the remaining claim and first-write requirement.
  The configured restore peak must also fit independently.
- `before_claim` starts after the restore reservation is released. The
  database and attempt files are now in measured use. Allow for the claim,
  backup state, journal entries and retained snapshot before the first write.

At each check, account for outstanding reservations, free reserve and
budget overhead. An empty scratch probe also needs four free inodes for
the capacity directory, lock, volume identity and ledger.

For a fresh replacement, budget `bootstrap.restart_metadata_bytes`
**in addition to** the largest phase floor and `overhead_bytes`. The
phase floors above describe the seed. Recalculate them at the proposed
database ceiling and use the configured restore peak, not just the seed's
restore size. The restart allowance covers the installed volume record
and ledger, attempt records, runtime files and first journal entries. It
allows one 4 KiB block for each of 12 directories and each of two file
tails (database and spool). This reference layout is not a measurement of
your filesystem. The ledger rewrite headroom remains separate. Do not
add the allowance to live samples that already count installed files.

`bootstrap.minimum_budget_bytes` is the lower bound for the candidate's
`budget_bytes`, not a recommended size. It uses the smallest database
ceiling that covers the restored seed plus one full growth window. At that
ceiling it takes the largest of the restore (including the maximum recovery
bundle), first publication and first write, then adds the restart allowance
and the minimum 2 MiB ledger overhead. The replacement still needs physical
space for a write, not a second logical growth window. A larger ceiling,
replay envelope or overhead can raise the required budget. Free reserve is
separate; budget plus reserve must fit the tier and the measured volume.

In the encrypted successor rehearsal, the writer checks first-write space
again after the baseline upload, before publishing the first-head receipt
and opening the listener. The volume sample already includes the retained
copy. If space or inodes run short, the archive can contain the new head
but the writer stays unready. Do not treat that head alone as a successful
installation. The check does not reserve space for future writes.

`capacity_requirements` reports `deployable: false` and `qualified: false`,
and keeps the plan's blockers. Its numbers are requirements, not
measurements. The allowance is shared with the container's own writable
layer. Sizing does not measure free inodes, allocation rounding, accumulated
journal use or memory. Qualify the encrypted writer image before deployment:
its restore envelope must cover the restore, and its budget must also cover
the later phases with measured use, reservations and overhead.

To rehearse that exact base on Linux without exporting the tenant key,
keep the same `bootstrap-writer` request and replace `step` with:

```json
{
  "kind": "measure_image",
  "acknowledgement": {"report_id":"<reviewed-id>","expected_epoch":"1","expected_revision":"<reviewed-revision>"},
  "work_dir": "/mnt/scratch/tenant-exercise",
  "scratch_bytes": 134217728
}
```

Use a fresh, empty directory with an absolute path outside administrator
storage. Choose `scratch_bytes` at least as large as `restore.floor_bytes`
plus `restore.restored_bytes` for the second spool, and no larger than
`writer.emptydir_allowance_bytes`. The example is not a recommended size.
The controller needs permission to create and remove temporary reader pins.
It resolves the original seed key in custody; do **not** supply another key
or use the tagged custody file as an encryption key file.

`seed_successor_measurement_failed` reports the underlying error code
without local paths. For `maintenance_pin_release_failed` it also identifies
the retained pin and set for operator recovery.

`image_measured` includes `requirements` and the local encrypted recovery
`exercise`. The application, archive and transfer must still match the
review; even a rewrite of the same approval bytes during the exercise
invalidates the result. A `seed_successor_measurement_failed` error includes
the underlying failure. Inspect any retained pin or scratch files before
retrying. This measures the **executing binary and scratch volume**, not a
deployed ACA replica. Both `deployable` and `qualified` remain false.

**Rehearse a candidate capacity file.** The S8 generator supports only
`linux/amd64`. On other architectures, `measure_image` can still exercise
the encrypted restore, but `measure_capacity` refuses before taking a pin
or fetching seed payloads. For an approved but unclaimed transfer on
`linux/amd64`, change `measure_image` to `measure_capacity`. Keep its
`acknowledgement`, `work_dir` and `scratch_bytes` and supply four more
required fields in `step`:

- `approval_sha256`: the exact `capacity_requirements` approval digest.
- `binary_sha256`: the expected SHA-256 of the executing Linux binary.
- `record`: the exact UTF-8 `vlite.s8-capacity-record/1` JSON **string**
  (at most 16 KiB), not an embedded object.
- `record_sha256`: SHA-256 of that string's UTF-8 bytes, including any
  whitespace, before escaping it for the request.

Before taking a reader pin or downloading seed payloads, the controller
checks the record against the approved size, restore envelope, growth
allowance and measured space and inodes. The budget plus free reserve
must fit both the documented replica allowance and available space.
`max_database_bytes` must cover the seed plus a full growth allowance
and must not exceed the reviewed `largest_spool_bytes`. Allow the full
8 MiB recovery bundle, not just the seed's bundle. Startup must fit at
the database ceiling, including the retained and replacement spools
and the fresh-volume allowance. Before a synchronous write, the writer
checks that a replacement could restart after a full growth window.
Insufficient space at that check returns `507 writer_image_space_insufficient`
without committing the write. A replacement can still reopen the last
acknowledged data even if another growth window no longer fits.
The private keyed writer also checks its own volume before
registering an attempt: the future database and startup files are additional
to existing use and reservations. It checks the actual volume again at
restore reservation and claim.

`capacity_measured` returns the same `requirements` and an encrypted
`exercise`. Retain `exercise.capacity_trial.measurement_line` exactly
as decoded, without adding a newline. Together with the original record it
reproduces the capacity file, including its final LF. Compare the file's
SHA-256 with `exercise.capacity_trial.capacity_file_sha256`.
`runtime_files` lists the six files in the approved volume's mount order.
Compare each relative `path` and `secretRef` with `writer_plan`, and each
`bytes` count and `sha256` with the exact file to be mounted. The policy
is the reviewed disposable policy, not the original installer's policy.
The inventory contains no file contents, database key or startup token.
`expected_writer_projection` is the combined witness for those same files.
This is a candidate for comparison, **not** independent
approval, effective quota evidence, deployment or a route. `qualified` and
`deployable` remain false. None of these preclaim steps is available after
the writer claims the transfer.

**Measure and review while the controller holds the lock.** On Linux/amd64,
use the dynamic configuration decision with `watch_capacity:true`. Leave
the publication, transfer and configuration files in place. Independently
read `successor-approval.json` from the Create's operation prefix and verify
its contents. Use the digest and ETag from the same read, preserving any
ETag quotes. Install `tenant-capacity-<operation>.json` atomically under
the same private file rules, with a 64 KiB limit for the escaped record.
Replace `step` below with the complete `measure_capacity` object above.
Use a canonical absolute scratch path outside the admin directory.

```json
{
  "schema":"vlite.local-writer-capacity/1", "operation_id":"<create-id>",
  "configuration_sha256":"<SHA-256 of exact tenant-configuration file bytes>",
  "approval_version":"<exact configuration approval ETag>",
  "step":{}
}
```

The controller audits the request and checks the candidate before taking
a temporary reader pin. It creates `tenant-trial-<operation>.json` once,
then records the SHA-256 of the complete private result in that file before
publishing `tenant-measured-<operation>.json` without replacement. On
`tenant_writer_capacity_measured`, verify the result digest and
`capacity_sha256` against the exact request bytes. Inspect `bootstrap`
as described above. Restart reuses the result, not a new measurement.
If the trial is incomplete, the result is missing or the two disagree,
retain both files and reconcile the archive pin and scratch space. Do
not remove the trial marker to force a retry.

Only after independently reviewing the result, install a separate private
`tenant-deployment-<operation>.json` (4,096 bytes maximum). Replace
`approval` with the entire `bootstrap.deployment_draft` object:

```json
{
  "schema":"vlite.local-writer-deployment/1", "operation_id":"<create-id>",
  "capacity_sha256":"<SHA-256 of exact tenant-capacity file bytes>",
  "measured_sha256":"<SHA-256 of exact tenant-measured file bytes>",
  "approval":{}
}
```

`tenant_writer_deployment_reviewed` confirms the same create-only approval
as `approve_deployment` below. Neither decision initializes Pending, sends
credentials to ACA or authorizes routing. HTTP requests cannot install
these files. For a refused input, inspect the error and retained state.
Withdraw the refused capacity or deployment decision and wait for
`tenant_writer_capacity_waiting` or `tenant_writer_deployment_review_waiting`
before reinstalling it. Editing in place does not rearm the watch.

**Managed ACA observation (not qualification).** On 2026-12-23, West US 2
Consumption Job `7d626563c29f40ca9dbf7554655e3e5b` ran the ordinary
`bc386b02` server on 0.5 CPU, 1 GiB memory and ext4 `EmptyDir`. The
controller used managed identity and Azure Blob storage. It accepted the
paired HTTPS Create and its duplicate, acknowledged the validator, published
the encrypted seed and recorded an explicit transfer with **unknown** loss.
After a separate configuration approval, the controller stopped and the
CLI reacquired the administrator directory lock and reproduced the reviewed plan.

For this empty 96-byte seed with 1 MiB growth and an 8 MiB free reserve,
`measure_capacity` refused a 95,940,895-byte budget and accepted the
reported minimum of 95,940,896 bytes. The epoch-2 exercise restored the
epoch-1 base at sequence 0 with 67,110,891 scratch bytes allowed. The six
scratch samples ranged from 4,096 to 16,384 allocated bytes. The v1 memory
cgroup peak was already 61,648,896 bytes at the start and did not increase;
the limit-hit and OOM-kill counters stayed zero. These are observations,
not recommended sizes or proof of an enforced disk quota.

Both trials left the Blob inventory and ETags unchanged. Cleanup emptied
both test prefixes and retired the Job. The writer identity was a declaration
only. The operation remained reserved: no Pending admission, writer claim,
tenant app deployment, reader fleet or customer route was exercised.

**Record the operator's deployment review.** Before claim, compare
`bootstrap.deployment_draft` with the original app, pinned image,
configuration approval, record, measurement, executing binary, generated
capacity file and six-file projection. Keep the original `bootstrap-writer`
request and replace only `step`:

```json
{
  "kind": "approve_deployment",
  "acknowledgement": {"report_id":"<reviewed-id>","expected_epoch":"1","expected_revision":"<reviewed-revision>"},
  "record": "<exact record string from measure_capacity>",
  "measurement_line": "<exact exercise.capacity_trial.measurement_line>",
  "approval": {
    "app_resource_id": "<original writer resource ID>",
    "image": "<pinned image>",
    "configuration_sha256": "<configuration approval digest>",
    "record_sha256": "<record digest>",
    "measurement_sha256": "<measurement digest>",
    "binary_sha256": "<binary digest>",
    "capacity_file_sha256": "<capacity file digest>",
    "projection_sha256": "<combined projection digest>",
    "binding_sha256": "<deployment binding digest>"
  }
}
```

Copy `approval` as the complete draft object, not a string. The controller
regenerates the file using the recorded root measurement, not the controller's
disk. Even a whitespace change to either input string or a new version of
the same configuration approval invalidates the draft
(`successor_deployment_mismatch`). `deployment_reviewed` returns the
`deployment_approval_sha256` of the operation's create-only
`successor-deployment-approval.json`. An exact retry reads back the same
record; a conflicting record is never replaced (`successor_deployment_conflict`).
The record holds no runtime values. This step sends nothing to ACA and
leaves `qualified` and `deployable` false. A reproducible measurement is
not independent evidence of capacity or platform admission.

**Check the reviewed writer's compute budget before delivery.** For the
original unclaimed transfer, use the following `step` with the file-only
`bootstrap-writer` command. Supply the exact strings from `approve_deployment`
and the digest returned by `deployment_reviewed`, not an approval object:

```json
{
  "kind": "preflight_writer",
  "acknowledgement": {"report_id":"<reviewed-id>","expected_epoch":"1","expected_revision":"<reviewed-revision>"},
  "record": "<original capacity record text>",
  "measurement_line": "<original measurement line>",
  "deployment_approval_sha256": "<reviewed digest>"
}
```

This checks the regenerated `EmptyDir` writer, not the Azure Files installer.
The locked admin directory's `tenant-provisioning/preflight.json` must
cover the pinned image, environment, subscription and peak budget. The
controller identity reads the environment's `/usages` once. For a 403,
check `Microsoft.App/managedEnvironments/usages/read` for that identity
on that environment. A successful read under the operator's sign-in cannot
substitute for it. Denied reads, incomplete pages and ambiguous Consumption
core meters give `quota_unproven`. Azure may omit `unit`; if present it
must be exactly `"Count"`, not null or a different unit. The
operator supplies the app allowance; memory headroom follows the
Consumption CPU ratio. No usage value here establishes a replica disk limit.

In test run `22b896a5454e4e118bf95be409b8b4d7`, one ACA Job replica
using the existing managed identity read that endpoint before, during and
after a temporary built-in Reader assignment on **only the environment**.
It received 403, then 200 (`currentValue: 0.25`, `limit: 500`, no unit),
then 403 again. The observer timed out before saving the middle result.
The original replica log placed it at 19:10:22 UTC on 2026-12-23, between
the Activity Log's successful assignment write at 19:05:13 and deletion at
19:10:33. The terminal log confirmed all three responses with no restart.
The Job and grant were removed and the original inventory restored. This
demonstrates one permission path, not a required role, permanent access,
immediate revocation, a writer deployment or a storage qualification.

`writer_preflight_checked` reports `peak.apps`, `peak.cores_milli` and
`peak.memory_mib`, including revision overlap. It does not reserve quota,
send credentials, create an app or write a delivery intent. An existing
delivery intent, a changed review version or a changed or expired preflight
record invalidates the check. Both `qualified` and `deployable` stay false.

**Managed preflight observation (not qualification).** On 2026-12-23,
West US 2 Consumption Job `5b78239d2c6848e9b3179b683f4723e1` ran the
ordinary `c0d8d60d` server with managed Blob access, 0.5 CPU, 1 GiB memory
and ext4 `EmptyDir`. After paired HTTPS Create, acknowledgement, transfer
and manual `/1` configuration approval, the controller retained its lock
and returned the same storage review twice. Withdrawing the private
configuration returned `capacity_review_unbound`; restoring it recovered
the original result. All 30 Blob entries and their ETags were unchanged.
After controller shutdown, all eleven fields matched the CLI. For this
96-byte seed, the CLI accepted 95,940,896 bytes and refused one byte less.
Repeating the six-file deployment review preserved its bytes and ETag.

With an isolated compute-only operator record, the ordinary CLI reported
25 usage denials (403) before `writer_preflight_checked` at 20:06:57 UTC.
The Activity Log places the temporary environment Reader grant at 20:01:49
and its removal at 20:07:13. The reported peak was one app, 1,000 millicores
and 2,048 MiB including overlap. Removing the operator record restored
`qualification_missing`. Delivery refused `encrypted_capacity_unqualified`
without an intent. The writer image was declared, not deployed. Cleanup
removed three data and 28 coordination entries, verified both prefixes
empty and retired the Job. This does not establish standing permission,
effective disk quota, a serving writer or a tenant route.

**Start only a Pending writer (controller only).**
The CLI `deliver_writer` step still refuses `encrypted_capacity_unqualified`
after a successful preflight. Neither a dashboard Create nor the v1 review
authorizes dispatch. For a new sequence-zero seed, enable `watch_writer_pending`,
`controller_pending` and `watch_capacity` as described above. Use a
`measure_capacity` record with `measurement_profile_id` `aca-pending-v1`,
`budget_bytes` 134217728 and `free_reserve_bytes` 8388608. The generated
writer must have a nominal Consumption allowance of at least 2 GiB.

In `tenant-provisioning/preflight.json`, set `qualification.images` to
exactly one digest-pinned writer image and `qualification.pending_writer_binary_sha256`
to the SHA-256 of its `vlite-server` binary (64 lowercase hex digits).
The controller must run the same binary. Keep the separate private Pending
decision in place for initialization and renewal. After reviewing the
measurement, install the following **instead of** v1, or atomically replace
the v1 decision at the same path without restarting the controller:

```json
{
  "schema":"vlite.local-writer-deployment/2", "operation_id":"<create-id>",
  "capacity_sha256":"<SHA-256 of exact tenant-capacity file bytes>",
  "measured_sha256":"<SHA-256 of exact tenant-measured file bytes>",
  "approval":{}, "launch":"aca-pending-v1"
}
```

Replace `approval` with the complete `bootstrap.deployment_draft` as for
v1. If necessary, the controller records that review first. It waits for
initialization, then requires the original review and ETag, current
Pending decision and published witness. An unchanged v1 stays idle.
Withdrawing a refused decision rearms the watch as described above; it
does not undo a consumed delivery intent.

Before a new dispatch the controller rechecks the canonical scratch path
outside the admin directory. Both there and on the writer's own `EmptyDir`
before attempt registration, Linux/amd64 must report ext4 and at least
272 MiB available. Each process allocates, syncs and checks 136 MiB in
an unnamed file, then drops the file. This checks space **at startup**,
not a lifetime reservation or an enforced replica quota. Restore and
write budgets and synchronous archive-before-ack still apply.

The connected rehearsal uses this controller path with loopback ARM and
identity endpoints and simulated isolation evidence. The writer adapter binds the
original operation and reserved app to the reviewed launch and hashes of
the six regenerated files. It requires a proven actuator and a resource
group that contains the app. The controller's live isolation check uses
the managed identity and the locked administrator directory's preflight
record. Neither the record alone nor the operator's review grants admission.

For apps with a managed identity, set `isolation.workload_identities` in
that record to the full resource IDs of the dedicated writer and reader
identities. Use distinct identities in the provisioning group, never the
controller identity. Assign the controller **Managed Identity Operator**
on each named identity, not on the group or subscription. Container Apps
Contributor alone cannot attach identities. The controller reads each
identity's assignments and eligibilities; only an active, unconditional,
nondelegated built-in grant on the identity itself qualifies. Each app
must request exactly one of the proven identities. This does not grant
storage access or replace the inherited-administrator review.

For a reviewed set of inherited administrators, use
`isolation.inherited_attestation` with a named `attested_by` and a
`principals` array of the approved object IDs. Do not populate it from
discovery on each run. It applies only at the tenant root, management
groups and the provisioning subscription, never at a resource group or
below. A new privileged principal requires review, not an automatic
addition. The controller cannot be one of the attested principals.

The controller reads Azure permissions before taking the operation's seed
lock, so Pending renewal can continue during the read. It checks the pinned
record again, takes the lock, rechecks the private decisions and uses the
current Pending witness. It never shares a proof between operations.

Delivery checks the original reservation, key, transfer, review versions
and current Pending witness. After confirming app absence and managed
identity association, it checks the generated writer's rollout budget
and reads current Consumption usage **before** creating the delivery
intent. A missing or expired qualification, insufficient quota or budget,
or changed preflight record stops the attempt without consuming the intent.
An earlier `writer_preflight_checked` result cannot replace this check.

Only an unambiguous create of `successor-delivery.json` permits a single
PUT. Delivery rechecks the approvals, control state, Pending witness and
exact intent ETag before assembling credentials. After obtaining the
management token it reads usage again and repeats those checks before
sending. The operator record must remain byte-identical to the one used
for isolation and unexpired through both checks. Even a same-byte
replacement of the intent fails the ETag check. The final check must
finish within the Pending window. Neither usage read reserves quota,
and Azure can still process a request after that window closes.

The intent contains no secret values. Once it exists, even a late local
refusal or lost response leaves retries limited to reading the original
app. Readback does not require scratch allocation, spare rollout quota or another usage read;
the existing isolation and custody checks still apply.
Treat `writer_key_delivery_unconfirmed` as unresolved. Never delete
the intent to retry a create.
`writer_dispatched` means ARM accepted the request; `writer_names_present`
means the expected launch and secret names were observed, not their
values. Neither means the app has claimed, is ready or serves traffic.
After claim, renewal, probing and reader planning require the linked
intent, original reviews and the exact capacity file from the claim.

**Managed Pending trial (2026-12-26 UTC, `615cf374`).** A controller
Container App without ingress used the Tenants REST API on loopback TLS
for a synthetic paired Create and duplicate. With separate managed
identities, private Blob containers and the reviewed local decisions,
the controller deployed one internal writer in West US 2 Consumption.
Pending advanced from revision 2 to 8 during authorization and dispatch.
The writer restored the encrypted seed on `EmptyDir`, claimed epoch 2
and confirmed its first archive baseline. The controller recorded and
approved the 1-3 replica reader plan, including duplicate submissions.

The first readiness check refused `projection_stale`. After renewal the
same read-only check verified revision 18, the six projected files, the
claim and HTTP 200 from both `/ready` and the signed `GET /v1/collections`.
It did not repeat delivery. This tested the API, not browser automation.
No reader app, activation, customer route or application key resulted.
The trial used disposable administrator storage for synthetic data only;
it does not qualify controller recovery or production storage. Both apps
were stopped and checked for zero replicas before removal. Cleanup removed
the temporary grants, identities, containers and images and verified the
original resource inventory.

**Dedicated dashboard trial (2026-12-26 UTC, West US 2).** In an isolated
test build, Chromium selected a PowerShell-generated slot in **Tenants**
and requested 42 vectors against a ceiling of 1,000. The original request
and retry returned the same tenant. After the separate operator decisions,
the controller dispatched one encrypted, internal writer. Without a
restart, it checked signed Pending readiness and recorded the reader
request before the browser reviewed it. The dashboard reused the request
and separately approved its 1–3 replica plan.

A repeat trial with bounded readiness retries logged three waits during
startup before recording the reader. A signed check observed epoch 2 at
witness revision 33 and renewal advanced it to 37. Some renewals found
the writer busy during startup and review; `projection_stale` appeared
only after controller shutdown. In both trials the writer served only
readiness and validator checks. There was no reader deployment, customer
application key or active route. Both apps were drained to zero replicas
before deletion and the original test inventory was restored.

**Writer inventory rehearsal (2026-12-27 UTC, West US 2).** In test
`0fd699`, two identical dashboard submissions reserved one tenant. The
controller dispatched one private writer. After three startup waits it
recorded the first reader request. The administrator replayed that request
and approved the plan separately. Signed Pending readiness observed
epoch 2 at witness revision 28; renewals advanced to 32. The first
independent startup sample was incomplete. Three complete ARM samples
around evidence collection then agreed on the same ready writer container
with no restarts. The writer logged only successful readiness and
collection-list GETs. The observed `projection_stale` errors began after
the controller stopped.

No reader was deployed. Customer routing and application-key issuance
remained refused. Both test apps drained to zero before removal. The
temporary assignments, identities, containers and images were removed,
and the original resource and access inventories matched. This verifies
Pending observation, not a serving lease, durable recovery or failover.

**Reader mount trial (2026-12-27 UTC, West US 2).** Two simultaneous
Consumption replicas ran a diagnostic image with the reader template's
five configuration files, separate token volume and `EmptyDir`. As UID
10001 each opened all six public markers as regular files on read-only
mounts and held distinct private files in both follower slots. ARM
reported the same running containers without restarts before and after
the checks. The app had no identity or ingress and was drained to zero
before deletion. This tests the mount layout, not the VLite reader,
effective permissions, storage capacity or serving freshness.

**ACA mount observation.** In a West US 2 Consumption test on 2026-12-22
(`745521caf66c4f38b0244a90dd7b63d3`), an isolated app without ingress or
identity mounted six public JSON markers under `/run/vlite` using the
writer's filenames. UID 10001 opened all six as regular files with
`O_NOFOLLOW` on a read-only volume. All bytes matched, including the
final LF on the 1,024-byte capacity marker. The revision was deactivated
and drained to zero replicas before deletion. This checks the observed
mount layout, not maximum secret sizes, a deployed writer or capacity.
Keep the regular-file requirement: a symlinked capacity file still fails.

**Combined ARM readback.** A separate internal Consumption app in West US 2
(`8361408a91644a06bb468dcf8cf394c0`, 2026-12-22) used the controller's
`2026-07-01` API. The app and single active revision preserved the submitted
environment entries, EmptyDir, token and runtime volumes and mount order.
The app reported all eight marker names without values, `Consumption` and
`2Gi` of ephemeral storage. The revision reported only CPU and memory in
its resources; the captured profile had no value. Both returned
`initContainers: null`. UID 10001 verified the marker environment value,
seven files on two read-only mounts and an initially empty data volume.
The revision drained to zero before deletion. This
tested public markers and a diagnostic image without a workload identity,
not writer startup, role assignments or deployment through the dashboard.

**Bounded EmptyDir observation.** On 2026-12-22, a separate West US 2
Consumption replica (`7f783e807e2742f684ab9b55935321ed`, 0.5 CPU, 1 GiB
memory) allocated and read back 136 MiB of random data as UID 10001.
The probe verified the content hash, exclusive locking, file and directory
sync, and no-replace rename. It removed the payload; the revision drained
to zero before deletion. The app reported `Consumption` and `2Gi` of
ephemeral storage, while the revision reported CPU and memory without a
storage size. These observations used ARM API `2025-01-01`, not the
controller's `2026-07-01`. The filesystem reported 21,039,001,600 total
bytes, far more than the app allowance. Neither that number nor the
successful allocation establishes the effective quota, crash durability
or capacity for an encrypted writer.

The memory-layout Job also saw `prjquota` on ext4. A separate Consumption
Job (`10cf524298064fa7be2654aa9ecf442b`, 1 CPU, 2 GiB memory) read the
project attributes of `/data` and a newly created private subdirectory
as UID 10001. Both reported project ID zero without project inheritance.
There was no dedicated project to query, so the probe did not allocate
a test payload. A mount option alone does not prove a per-replica quota
or absence of a platform limit. Both diagnostic Jobs were removed.

For a generated successor or managed reader, size only the declared CPU
and memory pair. Check the app and each serving revision separately:
`workloadProfileName` may be absent or exactly `Consumption`, and
`ephemeralStorage` may be absent or exactly the CPU-derived default.
Explicit nulls, other values and ambiguous key casing (including CPU and
memory) invalidate the observation. Never infer the revision's reported
profile from the app.

**Pending validation is separate from deployment.** The writer reads its
control projection before claiming. For manual initialization, with the
configuration approval intact and the original epoch-2 transfer unclaimed, use the same
`bootstrap-writer` request with this `step`:

```json
{
  "kind": "publish_pending",
  "acknowledgement": {"report_id":"<reviewed-id>","expected_epoch":"1","expected_revision":"<reviewed-revision>"}
}
```

`pending_published` identifies the source generation and witness revision
in the Create's own control projection. Only the acknowledged, read-only
validator for this tenant, operation and lineage is admitted. Use
`"kind":"renew_pending"` to refresh an existing witness, either before
claim or after the same writer has published its first head. Renewal
cannot initialize a missing projection. Neither operation can replace a
withdrawn or different admission. A concurrent change or a lost write
response requires checking the current projection before retrying.

#### Successor renewal and readiness

**Live approval for a new Create (isolated Linux tests only).** Set both
`"watch_writer_publications":true` and `"watch_writer_pending":true` in the
startup file. Both default off. The Pending watch requires the publication
watch, not a list of future operation IDs. It does not enable legacy
installer refresh or override a startup grant. Set `"ready":"successor"`
at startup if the same controller will later check the claimed writer.

Use the watched publication with `watch_transfer:true` and
`watch_configuration:true`, explicitly acknowledge the transfer, and
approve the configuration with `controller_pending:true`. None of this
admits the validator. Keep the three private files unchanged. Independently
read `successor-approval.json` under the original Create's operation prefix
in the control store. Check the `/2` controller approval against the reviewed
draft, operation, tenant and request. Use the SHA-256 of the **raw bytes**
and the exact ETag from that same read (including any quotes, JSON-escaped).
Do not use the deployment approval, the draft digest or reserialized JSON.

Prepare this fourth decision in the locked admin directory, using the same
private, single-link, 4,096-byte limit as the earlier decisions:

```json
{
  "schema":"vlite.local-writer-pending/1",
  "operation_id":"<create-id>", "tenant_id":"<tenant-id>",
  "principal":"<original-create-actor>", "request_digest":"<create-digest>",
  "configuration_sha256":"<SHA-256 of tenant-configuration file bytes>",
  "approval_sha256":"<SHA-256 of successor-approval.json bytes>",
  "approval_version":"<exact ETag>",
  "initialize_once":true, "renew_pending":true
}
```

```sh
mv -nT -- "$pending" "tenant-pending-$op.json" && test ! -e "$pending"
```

The separate Pending worker checks the full decision chain and synchronously
audits the decision and approval digests before each attempt. It uses the
same one-shot record and conditional projection writes described below.
Removing the Pending file stops future authorizations; it does **not**
withdraw an existing witness or cancel an already admitted write. On a
decision refusal, inspect the operation and remove the file until the worker
observes absence before reinstalling it. Editing a refused file in place
does not rearm the watch. Restart also rereads decisions but never resets
the one-shot record. No HTTP request can install these decisions.

The worker pauses renewal between a writer claim and its first archived
head (`pending_writer_transition`). A concurrent control update or
projection write also invalidates that pass, not the decision. On the next
pass the worker checks all four files and the live stores again. It can
only renew a matching witness, never repeat a spent initialization.

The signed Pending check reads the actual replicas of every writer
revision. The sole ready container must belong to the replica recorded
by the claiming writer; no older revision may still have replicas.
The controller checks the same container ID and restart count before
and after the signed read. A changed replica, an incomplete listing or
an expired witness means retry the observation, not the deployment.
This local elapsed-time check does not qualify a cross-host clock.

**Managed ACA observation (2026-12-23).** In test run
`d0a60660ec5644e4a852dfa54d2fb57e`, Job `ha-cap-d0a60660ec56` ran the
ordinary optimized server from `e28437bb` once (execution
`ha-cap-d0a60660ec56-mlc7s94`, zero restarts). The controller used its
managed identity and two existing Blob containers. Archive data and
metadata shared one; the projection used the other. Neither target specified
a second coordination container. The admin store used separate prefixes.

The same locked controller handled the paired HTTPS Create and duplicate,
validator acknowledgement, approved publication, explicit acceptance of
unknown loss for this test, transfer to epoch 2 and separate configuration
approval. Only the fourth decision initialized Pending. The witness advanced
from revision 1 to 3. With consent removed, revision 3 and its ETag stayed
unchanged for 11.055 seconds, past expiry. Restoring consent renewed the
existing witness to revision 4. After conditional deletion with its ETag,
restoring consent again produced `projection_pending_changed`, not a new
witness. There was one initialization and four audited renewal attempts,
including the refusal. The initialization record and three-step Create
journal stayed unchanged.

The same identity's separate environment usage GET returned
`403 AuthorizationFailed`. The writer identity was a declaration only.
The Create stayed reserved: no writer claim, reader deployment, tenant
ARM write or customer route. Both test prefixes were verified empty and
only the temporary Job was deleted. The protected inventory matched its
baseline. Receipt SHA-256:
`1cba968e7c0b2fb8a22aad3729fe505288e4f6e5b06c35cad54b69a8ef8b06f0`;
19-record manifest SHA-256:
`2f25c0195d23e32bfd24c3ffd732243a9323c8a543a4dabe39704cd7098cf727`.

**Static grants.** In manual mode, run `publish_pending` **before** starting the controller. The
running controller holds `VLITE_ADMIN_DIR`; another command using that
directory will fail with `admin_dir_busy`. To keep an existing admission
fresh, add `pending_writer_renewals` to `--tenant-deployments-file` and
restart the controller. Each entry has exactly two fields:

- `operation_id`: the original reserved Create's 32 lowercase hex digits.
- `request`: the complete reviewed `bootstrap-writer` JSON object, not a
  path. Keep `request_digest`, `expected_lifecycle_generation`, `validator`,
  `policy`, `ack_irreversible: true` and the original epoch-one transfer
  acknowledgement. Change only `step.kind` to `renew_pending`.

Use distinct controller and writer managed identities at the default Azure
endpoints. The controller identity comes from the same read as the control
store. Duplicate operations, overlap with `installer_delivery_approvals` or
`writer_publication_approvals`, and other steps fail startup. Omitting the array or setting it to `[]`
disables static successor renewal. It does not enable `refresh_pending_installers`.

For **controller initialization**, skip `publish_pending`. After manual
transfer and configuration approval with `controller_pending: true`, keep
the renewal entry above and add this field to the same startup file:

```json
{
  "pending_writer_initializations": [
    {
      "operation_id": "<same Create operation as the renewal>",
      "approval_sha256": "<bootstrap.approval_sha256 from capacity_requirements>"
    }
  ]
}
```

Use the configuration approval digest, **not** the deployment approval
digest. Omission or `[]` gives no static initialization authority. Each entry
must match a unique renewal and cannot supply a separate request. The
worker uses that renewal's original acknowledgement, validator and policy.
It checks the sealed, unclaimed epoch-2 transfer, custody and configuration
before recording a single attempt in `successor-pending-initialization.json`
under the Create. Only a confirmed new record permits a conditional create
of an absent projection. The audit action `bootstrap-writer-initialize-pending`
records an attempt, not success.

If the attempt record exists, including after a lost response or restart,
only renewal of an existing matching witness is possible. If the projection
is missing, different or withdrawn, stop and reconcile the operation;
**do not delete the attempt or change the approval**. This step cannot
accept loss, transfer authority, deploy the writer or activate a route.

With legacy installer refresh off, the controller runs up to eight Pending
operations concurrently, at most one per Create. A slow archive request
occupies one slot across polls. Other tenants can initialize and renew
without waiting for it. A watched Create waiting for consent advances the
cursor without taking a slot. Shutdown waits for outstanding renewals.
If `refresh_pending_installers` is on, the whole batch remains serial
because installer work can send an ARM request.

The worker starts at most eight operations per batch, stops starting
new work after one second and waits one second between batches. Local
checks count against the time limit. Failures and legacy installer checks
still use a slot. Each renewal rechecks the original reservation, seed,
validator and approval.
After claim it also needs the verified first head, installed policy and
claim-time capacity record. Watch for `tenant_pending_refresh_failed`.
If a readiness check or another operation holds the same writer's lock,
`pending_writer_busy` defers that writer without spending its initialization
attempt or waiting on the lock. The worker can continue with other tenants
and rechecks the deferred writer's current approvals on its next turn.
Slow store reads, a long readiness check or a full set of busy slots can
still outlast the ten-second witness. The worker does not extend that
deadline or restore a withdrawal.

With a static renewal or the live Pending watch, set `"ready":"successor"` to check
the writer from the same controller after its first head. Use the dashboard
or authenticated `POST /v1/admin/tenant-deployment-operations/{operation}/ready`
with only `{"writer_app":"<original ARM resource ID>","validator":"<acknowledged credential ID>"}`.
An unmatched operation or validator returns `ready_successor_unbound`;
another app returns `writer_unbound`. The check and renewal use the same
per-operation lock. The check does not publish or renew admission.

Alternatively, with the controller stopped, use `"kind":"probe_writer"` with the same
acknowledgement for a **read-only** check. Run it from a controller with
access to the internal ACA hostname. Both checks derive the origin from ARM
and require a complete revision inventory: only the latest ready revision
may be active, with one replica and the reviewed launch. An older revision
still running disqualifies the observation. `/ready` must match the exact Pending
witness, epoch, six-file mount and SHA-256 of the writer's claim receipt.
A signed `GET /v1/collections` must confirm the same claim. The app,
approval, authority, validator and projection must remain stable through
the check. The probe never renews the ten-second witness. A renewal
during the check invalidates the observation; start a fresh check.

`writer_observed` includes an authenticated causal proof and a proposed
WriterOnly route. `activation.state` is `refused` with
`serving_freshness_unproven`. This is not a deployment receipt or proof
of Active freshness.
None of these steps dispatches an app, qualifies capacity, releases the
reservation or routes customers. `activated` and `deployable` remain false.

Once the successor claims and publishes its first encrypted baseline, the
same command can prepare reader inputs while the Create is still unrouted.
Keep the reviewed acknowledgement and replace `step` with:

```json
{
  "kind": "reader_plan",
  "acknowledgement": {"report_id":"<reviewed-id>","expected_epoch":"1","expected_revision":"<reviewed-revision>"},
  "reader": {
    "request_id": "<new-idempotency-key>",
    "identity": {"resource_id":"<reader-UAMI-resource-id>","client_id":"<reader-client-id>"},
    "environment_default_domain": "<environment-label>.westus2.azurecontainerapps.io",
    "min_replicas": 1, "max_replicas": 3, "capacity_bytes": 1073741824
  }
}
```

Use a distinct reader identity and the actual environment domain. The
replica bounds and reader capacity above are examples. Planning checks
the writer's claim against the configuration approved **before** startup,
including the transfer's original authority version, writer identity and
archive policy. A missing or changed approval stops planning; this step
cannot create or repair it. Ordinary checkpoints by the same writer do
not require another writer review.

With the controller running, sign in as the original Create administrator.
Select **Use this operation** on the Create in **Tenants**, then open
**Configure reader replicas → Prepare the first reader profile from the writer**.
Keep searches on the writer. Enter the replica bounds (minimum one),
reader managed identity and client ID, environment domain and per-copy
capacity in bytes. Use a different identity from the controller and writer.
Leave the request UUID blank to generate one. **Prepare reader profile**
fills only empty documents. Check both before **Record reader request**.

This uses `POST /v1/admin/tenant-deployment-operations/{operation}/reader-plan`
with only the inner `reader` object above. The server takes the original
acknowledgement, validator and policy from its matching `pending_writer_renewals`
entry or the current private decision chain and spent initialization record,
not the browser. The reply uses `reader_plan` in place of the CLI's
`bootstrap` below. Reusing a recorded reader request ID with different
inputs returns `operation_request_conflict`. Previewing neither records an
intent nor renews validation, issues a credential, approves or deploys.

After recording the unchanged documents, select **Approve first reader plan**.
Check the tenant, app, identity, replica limits, capacity and digests in the
confirmation. This is a separate create-only approval, not permission to
launch. The controller retains its administrator lock. If you leave the
form, prepare and record the same request with the original UUID and
settings before approving it. Do not generate a new UUID to retry.

For REST, post to
`/v1/admin/tenant-deployment-operations/{operation}/approve-readers` using
the **Create** ID in the path. Send the original preview input as `reader`,
the preview's `reader_operation_id` and `approval_draft`, and
`expected_writer_projection.projection_sha256` as `writer_projection_sha256`.
The controller regenerates the plan against the current writer and renewal,
checks the retained documents and records only the matching server-generated
draft. Check `reader_approval` for both operation IDs, tenant, deployment,
generation and document digests. An identical retry while waiting returns
`duplicate: true`. Approval and retries require the writer's published
Pending admission to be current. If it is withdrawn, you can still preview
the plan with the matching renewal, but neither action restores admission.
Approval does not issue a key, start an app or change routing.

Compare `bootstrap.expected_writer_projection` with `secret_projection`
from the intended writer's authenticated `/ready` response. The expected
report combines the five reviewed files with `writer-image-capacity.json`
from the attempt that claimed this transfer, not the newest attempt.
The file must cover the original encrypted seed restore, including the
recovery bundle. Its restore peak plus overhead must fit the budget, and
the budget **plus the free-space reserve** must fit the reviewed
Consumption replica's allowance. Free space reported by the host can
exceed the replica's limit.
The later claim sample must admit both the first publication and the
first write independently, including free bytes and inodes. Budget at
least the larger of measured use and the restored database length, not
their sum. A low allocation cannot waive the logical floor. The sample does not
establish how much space was free before the restore or remains now.
`seed_successor_capacity_unproven` means its membership, capacity or
claim-time sample could not be verified. Planning does not contact the
writer. Even an exact match does not qualify the capacity profile, prove
replica identity or activate a route.

For a disposable writer, ARM readback must match the reviewed internal
app, launch and mounts, with no installer or other init container. The
secret inventory must name only the operation's encryption key, backend
token and six projected files, each once. ARM confirms names and
references, not the secret values or which files a replica loaded.

In the encrypted disposable writer rehearsal, the writer checks space
before claiming, before each synchronous write or write group, and before
cutting a full snapshot. A write must leave room for the metered growth
in both the database and a replacement snapshot if checkpointing cannot
continue. The old snapshot is already counted in measured use.

The same capacity file must also admit recovery on a fresh volume.
Checkpoint sizing counts **all** encoded segments since the baseline,
including the wrappers that the per-write frame budget excludes. The
writer uses the database plus those encoded bytes as an upper bound for
the next writer's baseline. If the next checkpoint would exceed a limit,
the writer takes a checked full snapshot instead, before publishing the
checkpoint. A zero replay allowance therefore requires a full snapshot
for every change.

At the logical growth limit a replacement can still restore, publish its
baseline and serve reads. It must pass the same physical startup checks,
including first-write space and inodes. Only a new mutation requires room
for **another** full growth allowance in the recovery profile. A pre-write
`507 writer_image_space_insufficient` leaves the database unchanged.
Freeing disk space alone cannot increase a profile limit. These checks
cannot reserve shared space: a failure after commit can still return
`502 write_outcome_unknown` and stop the writer.

Each reader must fit the current encrypted baseline plus the log frames
appended by its checkpoints. Repeated segment headers and digests do not
count toward `capacity_bytes`. An exact fit leaves no room for growth;
allow headroom for later writes. `reader_capacity_exceeded` means the
current head already exceeds that limit.

`reader_storage_insufficient` means the current head cannot be installed
within one reader replica's Consumption allowance, even if a single copy
fits. Planning checks the largest of three requirements, each with a
64 MiB margin: twice the baseline plus its recovery bundle, the baseline
plus twice the encoded checkpoint bytes during replay, and two finished
copies. The check uses the current head, not the configured ceiling.
It does not measure available space or cover later rollover while an old
copy is serving. The reader still checks free space at runtime.

The result does not deploy, issue a token or grant approval.
POST `bootstrap.submission` unchanged
to `/v1/admin/tenant-deployments/<tenant-id>/readers` as the original Create
principal. Review `bootstrap.approval_draft` separately before using
`approve-readers`. Submission and approval alone do not activate the writer,
launch readers or change the writer-only routing policy.

**How an installed successor authorizes readers.** A clock-qualified,
authenticated activation retains a `vlite.seed-successor-activation/1`
record before publishing the writer route. The successful Create receipt
must name its exact digest. The record binds the reviewed deployment and
delivery, seed handoff, transfer, guard version, archive owner, writer claim,
first head and original key projection. Neither a stray record nor a
`writer_observed` response can authorize delivery. The controller reopens
the closed Create journal and checks the current enrollment against those
bindings. It never substitutes an Azure Files installer receipt.

**An approved plan does not reserve capacity.** Before a new reader create
or scale update, the worker sizes the current Serving head again using the
approved **reader** CPU, memory and per-copy limit. It verifies the encrypted
header against the sealed seed handoff. If growth exceeds the limit
(`reader_capacity_exceeded`) or initial enrollment no longer fits the
replica (`reader_storage_insufficient`), the worker stops before contacting
ARM or claiming a fresh operation. `reader_capacity_unsupported` means the
reader size or storage configuration is not supported. Adding replicas
does not enlarge any one replica. A bounds-only scale cannot change the
per-copy limit.

Credential custody checks independently before opening the original key.
The driver checks capacity and permission to manage reader pins again after
ARM pre-reads, before creating an app or withdrawing the endpoint for an
update. If the writer advances during withdrawal (`reader_enrollment_stale`)
or the permission evidence expires (`reader_evidence_unproven`), the reader
endpoint stays withdrawn. The writer route and reservation are unchanged.
If no update was recorded, the same attempt can retry with fresh evidence.

After recording a fresh create or scale update, the driver checks that the
Managed writer authority still has the revision and ETag used for sizing.
The create adapter repeats the check after obtaining its management token.
Even rewriting identical authority bytes changes the ETag. A changed
or unreadable authority stops the request. Pin permission must still hold
after the authority read, and the create must have time left for readback.
If a final check fails, no mutation is sent and the recorded action is
spent. An uncertain response after sending is **not** a local refusal.
These checks cannot prevent a pause or a change while a request is in transit.
An already dispatched action can still reconcile by readback after growth;
it cannot send another create or update. The app and revision inventory
reject unexpected storage or a workload profile inconsistent with the
approved reader size. A matching echo is not proof of free
disk space or a guarantee that the head will not advance after the check.

Before the first managed reader create, the worker records the original
enrollment digest and ETag and the authority revision and ETag in a
`vlite.reader-enrollment-witness/1` record. After dispatch, retries read
these records without repairing them or resending credentials. Checkpoints
and full snapshots can advance under the same claim. The original claim,
first head, target and recorded enrollment must still match. A scale request
needs its own approved profile and rule, but reuses the successful reader
creation's app, identity, files, secret references and enrollment. Change
only the minimum and maximum in both the app template and the scaling rule.
Use a new request ID for the change. Retrying the identical request with
that ID returns the same operation. A missing original enrollment, witness
or previously dispatched update's intent stops reconciliation; resubmitting
the request does not recreate that evidence.
The worker withdraws the endpoint before updating and requires a new fleet
observation before publishing it again.

This path is exercised on an isolated control copy, not a live ACA tenant.
It uses encrypted followers and signed HTTPS responses, with a test clock,
scripted management responses and recorded permission evidence. An eligible
endpoint is directory metadata, **not** permission to route customer reads.
The production adapter still refuses new updates (`update_fence_unproven`).

### Transfer a managed target's writer (DD-009, command line only)

A managed DD-009 target is one whose authority record carries the
`disposable-v1` marker. Outside the first-writer rehearsal above, use these
verbs to move the writer authority to its next epoch (T). `failover report` and
`execute` and the automatic supervisor refuse it (`failover_managed_target`).
**Not ACA-qualified.** The verbs stop at T: nothing here starts, stops or
deploys a writer or routes the tenant. The steps after T are not available
yet (DD-009 ruling D9), so a transfer whose T moved a published head, or one
of a routed tenant, stays reserved (its status says so) and its `work`
refuses `qualification_missing` once T landed. A headless transfer of a never-routed
tenant (its old writer claimed but never published a head) ends at T: the
same `work` seals it `succeeded` and releases the reservation (DD-009
decision 28).

T moves the authority to epoch E+1, which fences the old writer whether or
not it is still running. Nothing in this procedure claims that the old writer
stopped, and no `--old-replicas` assertion is asked for or accepted. The
guarantee is fencing, not stopping: from E+1 on, every ownership check of the
old writer's claim fails, so it cannot advance the head or publish; no
authority compare-and-swap of the old epoch lands after T; and once a
cancellation is observed, no new grant is issued. The old process may still
run until it is stopped, but nothing it does that needs ownership succeeds.

```sh
vlite-server tenant-deployment transfer-report --tenant <id> \
  --authority-target-file authority-target.json [--authority-shared-key-file <path>] \
  --target-file target.json --object gateway/control-state.json --admin-dir /data/admin
vlite-server tenant-deployment transfer --tenant <id> --request-file transfer.json \
  --authority-target-file authority-target.json [--authority-shared-key-file <path>] \
  --target-file ... --object ... --admin-dir ...
vlite-server tenant-deployment work --operation <id> \
  --authority-target-file authority-target.json [--authority-shared-key-file <path>] \
  --target-file ... --object ... --admin-dir ...
vlite-server tenant-deployment status --operation <id> --target-file ... --object ... --admin-dir ...
vlite-server tenant-deployment cancel --operation <id> --request-file action.json \
  --authority-target-file authority-target.json [--authority-shared-key-file <path>] \
  --target-file ... --object ... --admin-dir ...
```

`--authority-target-file` names the target's own authority store, in the
format of a writer's `--authority-target-file`; `--target-file` and
`--object` still name the control state. The authority file's `auth` decides
how to connect: a shared-key (emulator) target needs
`--authority-shared-key-file`, and no environment variable stands in for it
(`VLITE_CLOUD_BACKUP_SHARED_KEY_FILE` is ignored). One store is named by one
`authority_store_id`: lower-case scheme and host, no default port and no
trailing slash, with `https://<account>.blob.core.windows.net` when the file
names no endpoint, then the coordination container (else the container).
Together with `authority_prefix` it names exactly one authority.

1. **Report (read-only).** `transfer-report` reads the authority once and
   prints `text` (the loss report, ending with what T does to the old
   writer), `report` (`report_id`, `epoch`, `revision`), `profile`
   (`disposable-v1`, or `legacy` with the refusal a transfer would get),
   `target` (installation, scope, lineage, `authority_store_id`,
   `authority_prefix` and the `lifecycle_generation` the transfer must
   reserve), `tenant` (`routed`, `reserved`) and `next_step`.
   Unlike a legacy `failover report`, this verb takes no source observation
   or archive-status file. Its loss is **unknown**, not zero, even if the
   reported archive head looks recent.
2. **Submit.** `transfer` takes this request file:

   ```json
   {"idempotency_key": "<key>",
    "request": {"kind": "transfer", "tenant_id": "<tenant>",
      "target": {"target_id": "...", "app_resource_id": "...", "environment_resource_id": "...",
        "installation_id": "...", "scope_id": "...", "lineage": "...",
        "authority_store_id": "...", "authority_prefix": "...",
        "route_receipt_digest": "<64 hex>", "lifecycle_generation": "<n>"},
      "acknowledgement": {"report_id": "...", "expected_epoch": "<E>", "expected_revision": "..."}}}
   ```

   Copy `target` and the acknowledgement from the report. The report does not
   print `target_id`, `app_resource_id`, `environment_resource_id` or
   `route_receipt_digest`. The binding records these permanently. For a
   never-activated tenant, including headless recovery, hash the exact
   original engine seed receipt bytes (including the final LF) with SHA-256.
   Hash the ASCII text `vlite.not-activated/1`, one LF, then the 64 lowercase
   hex characters of that first digest, with no final LF. Use the lowercase
   hex result as `route_receipt_digest`. Do not reserialize the receipt or
   hash the publication receipt. Stop if the original cannot be verified:
   the transfer binds the submitted digest but does not recompute it before
   moving the epoch. A later staged bootstrap check cannot undo T.

   Before anything is written, `transfer` reads the authority once more
   and requires the marker (`transfer_target_not_managed`), the request's
   installation, scope and lineage, and exactly the store and prefix the flags
   name (`lifecycle_target_mismatch`). It then accepts the operation and, in
   one control-state compare-and-swap, reserves the tenant at
   `lifecycle_generation` and records the tenant as managed. That mark never
   goes back: legacy control edits and admin deletion then refuse the tenant
   (`lifecycle_managed_tenant`). Last, it binds the target to the
   reservation, create-only. If the generation moved, it answers
   `lifecycle_target_mismatch` and the operation stays accepted and unreserved:
   cancel it and start again from a fresh report. Any error after acceptance
   ends `; transfer operation <id> was accepted: read its status`, and an
   exact resend continues.
3. **Work.** `work --operation <id>` runs one attempt under a fresh
   `worker-<hex>` ID. It checks that the operation holds the tenant's
   reservation for exactly the bound target, claims the operation and holds
   the target's lifecycle guard, then reads the authority, checks the
   acknowledgement against that read, records the dispatch and sends T: one
   compare-and-swap of the authority record to epoch E+1. It then enables
   writes on the guard for this operation and records T in the operation
   journal. A headless transfer of a never-routed tenant then ends in the
   same `work`: it is sealed `succeeded`, this operation's custody of the
   guard ends and the reservation is released, so the tenant may be reserved
   again. Any other transfer stays reserved until its suffix (steps 7-10)
   seals it `succeeded` with its successor's route receipt. The suffix does
   not run in production yet (DD-009 slice E, ruling D9), so `work` on such
   a transfer refuses `qualification_missing` once T landed and is recorded:
   nothing after T is claimed, writes stay enabled for the successor and the
   reservation stays held. Where a suffix may run, `work` claims it, runs it
   and, once it completes, ends the transfer in the same invocation; a
   pending suffix keeps the reservation and the work exits 0 with
   `transfer.suffix_pending` naming why, and any attempt resumes it later
   with no claim of steps 1-6 and no T. Once a suffix sealed the transfer, a
   `work` by any attempt finishes it with no claim and no T: it releases
   this operation's guard, then the reservation. Each attempt appends a
   `tenant_deployment_attempt` audit event.
   Outcomes:

   | Outcome | Exit | Meaning | What to do |
   |---------|------|---------|------------|
   | `transferred` | 0 | T landed: the authority is at `transfer.epoch` with `transfer.receipt_digest`, writes are enabled and the operation journal records T. `transfer.ended: true` means the transfer ended (headless, never-routed tenant, or sealed by its suffix); otherwise it stays reserved, and `transfer.suffix_pending` says why its suffix is pending if this attempt ran it. | The successor writer may claim the new epoch. A transfer that stays reserved waits for the steps after T; do not cancel it (refused). |
   | `transferred` | 1 | T landed, but this attempt failed after it (enabling writes, recording T in the operation journal, the steps after T, or ending the transfer), or a later attempt was refused (`actuator_fence_unproven`, or `operation_terminal` once the transfer ended). T never runs twice. In production the steps after T refuse `qualification_missing` (ruling D9). | Do not cancel. For `qualification_missing`, leave the transfer reserved and escalate: it completes once its suffix is qualified. If the message says T "is recorded, but the transfer did not end" with another code, run `work` again: it finishes the end with no claim and no T. Otherwise read `status` and escalate. |
   | `blocked` | 1 | T was not dispatched and none can follow: this attempt claimed the transfer and its own check refused, or the operation is sealed cancelled. | Resolve the code. If the transfer is still reserved, cancel it and submit a new one from a fresh report. |
   | `unknown` | 1 | T was dispatched and its outcome is not settled, the transfer's records could not be read, or another attempt claimed the transfer (`actuator_fence_unproven`) and may still send T. T may have landed, or may yet land. | Do not rerun. Read `status`. If the claiming attempt ended before T was dispatched, cancel the transfer (the cancel refuses once T was dispatched) and submit a new one from a fresh report; otherwise escalate. |

4. **Status.** On the command line `status` adds `transfer`: the phase-two
   operation, its `stage` (`absent`, `not_dispatched`, `dispatched` or
   `landed`), `epoch`, `receipt_digest` and phase-two status, or
   `transfer.error` if they cannot be read. The HTTPS status and the
   dashboard show the phase and next step only.
5. **Cancel, before T only.** A transfer is cancelled only from the command
   line, with the authority flags; the HTTPS route and the dashboard answer
   `transfer_cli_only`. The cancel checks that T was never dispatched, before
   and after it requests cancellation, then fences the target's lifecycle
   guard so no T of this transfer can land, seals `cancelled` and releases the
   reservation. An accepted transfer that reserved nothing is withdrawn. Once
   T was dispatched, or may have been, it answers `transfer_dispatched`:
   nothing goes back past T. If an attempt recorded its dispatch while a
   cancel ran, the reservation stays held, the guard fence still keeps that T
   from landing, and status shows `cancelling` until the transfer is settled;
   that settlement is not available yet, so escalate. A cancel never removes
   the tenant's managed mark.

| Code | HTTP | Meaning | What to do |
|------|------|---------|------------|
| `transfer_target_not_managed` | 409 | The target's authority record has no `disposable-v1` marker. Nothing was written. | Move a legacy target with `failover report` and `execute`. |
| `transfer_cli_only` | 409 | A transfer's cancel was sent over HTTPS or from the dashboard, or its `work` lacked `--authority-target-file`. Nothing was written. | Run `tenant-deployment cancel` or `work` with `--authority-target-file` naming the target's store. |
| `transfer_dispatched` | 409 | T was dispatched, or may have been, so the transfer cannot be cancelled. | Read `status`. Nothing goes back past T; escalate an unsettled dispatch. |
| `transfer_acknowledgement_mismatch` | 409 | The acknowledged report no longer describes the authority (it changed after the report, or the request quotes another report). T was not sent. | If T was not dispatched, cancel the transfer and submit a new one from a fresh report. |
| `transfer_indeterminate` | 503 | A transfer step's outcome is unknown or its store is unavailable. T may have been dispatched. | Read `status` before anything else. Do not rerun or cancel blindly. |
| `transfer_refused` | 409 | A record T needs is missing, belongs to another operation or generation, changed concurrently or is invalid; the message says which. | Read `status`, then escalate. Do not edit records. |
| `lifecycle_target_mismatch` | 409 | The request names another store, prefix, installation, scope or lineage than the authority read, or the reservation binds another target or lifecycle generation. | Run `transfer-report` against the right store and submit from its output; cancel an accepted transfer first. |
| `lifecycle_slot_unavailable` | 503 | The tenant's lifecycle slot could not be read. | Retry once the control state is reachable. |
| `lifecycle_slot_not_held` | 409 | The operation does not hold the tenant's lifecycle slot. | Read `status`; the operation may have ended. |
| `lifecycle_slot_foreign` | 409 | Another operation holds the tenant's lifecycle slot. | Let that operation finish or cancel it. Never edit the control state. |
| `lifecycle_cancellation_requested` | 409 | Cancellation was requested, so the transfer takes no new step and binds no target. | Finish the cancel. |
| `lifecycle_guard_held` | 409 | Another operation holds the target's lifecycle guard, so the transfer cannot bind it. | Wait for that operation to end. |
| `lifecycle_transfer_write_enabled` | 409 | Writes are already enabled on the target, so no transfer is admitted: T never runs twice. | Read `status`. |
| `qualification_missing` | 409 | T landed and is recorded, but the steps after T (the transfer's suffix) have no accepted qualification evidence yet (DD-009 slice E, ruling D9), so they did not run: nothing after T was claimed, writes stay enabled for the successor and the reservation stays held. | Do not cancel (refused). Leave the transfer reserved and escalate; it completes once its suffix is qualified. |
| `operation_suffix_only` | 409 | T landed and the transfer's suffix (steps 7-10) owns the operation, so no generic claim, journal change, seal (or replay of the suffix's terminal record) or cancellation applies, and no step up to T runs again. The suffix does not run in production yet (DD-009 slice E, ruling D9), so nothing sets this today. Nothing was written. | Read `status`. Never edit the operation journal; escalate. |
| `suffix_completion_mismatch` | 409 | The transfer suffix's completion is not the one its log committed last under its current owner, or it does not name the route receipt the reservation holds, so the transfer was not sealed. Nothing was written. | Read `status`. The suffix resolves its completion again on its next run; never edit the operation journal; escalate if this repeats. |
| `operation_cancelled` | 409 | A cancellation was requested after T (it raced the suffix's claim), so the transfer is neither sealed nor cancelled and its reservation stays held: nothing goes back past T (DD-009 ruling D5). Nothing was written. | Read `status`. Do not edit the control state or rerun the cancel; escalate: recovering it forward needs a separate decision. |

Statuses and meanings come from `src/server/tenant_provisioning/transfer.rs`,
`src/server/tenant_provisioning/suffix_seal.rs`,
`src/server/failover_lifecycle.rs` and
`src/server/tenant_provisioning/binding.rs`, with the
[S5 record](projects/feature-aca-ha/design-tenant-provisioning/dd009-s5-prefix.md).

#### ACA old-volume closure limitation (Decision 33)

**Gate `aca-old-volume-closure`: NOT PASSED.** Decision 33 limits this
DD-009 delivery on Container Apps to **at most one completed failover per
tenant**. A landed transfer publishes the successor route and the successor
serves, but that handoff is not suffix completion. While any old registered
volume is inaccessible, its round stays retained `Unknown` and the suffix
stays `Pending`, with custody held (guard, slot and reservation). Completion
requires at least one volume round; an empty roster cannot bypass it.
This is the post-T delivery boundary, not a qualification of the T-only
commands above.

For a seeded tenant, the bootstrap transfer lands and the successor serves,
but the bootstrap suffix stays `Pending`: **no further transfer after
bootstrap** is available in this delivery. The operator sees:

- The next `tenant-deployment transfer` refused with 409 `lifecycle_reserved`:
  `another operation or migration holds the tenant`. The transfer reserves
  through `src/server/tenant_provisioning/transfer.rs:293-298`; the held-slot
  refusal is in `src/server/control_state.rs:1326-1335` (409 status at
  lines 239-240).
- A restart of the claimed epoch refused with
  `writer_authority_claimed: explicit failover is required before another writer starts`
  (`src/server/writer_authority/disposable.rs:125-129`). Restarting does not
  release the held slot or make another transfer possible.

No current exec-free source can close an old EmptyDir the successor cannot
read. ARM revision/replica GET/LIST, Activity Log or system-log messages,
replica absence, desired readers zero, a higher epoch and elapsed lease or
termination bounds never prove closure or `PlatformDisposed`. Keep the
custody and unknown work; do not clear records or delete retained data to
unblock the tenant. A silence timer may only trigger an irreversible local
stop, never custody release or a refund of unknown work.

In particular, [replica-scoped storage](https://learn.microsoft.com/azure/container-apps/storage-mounts#replica-scoped-storage)
survives a container restart within the replica. [Revision deactivation](https://learn.microsoft.com/azure/container-apps/revisions-manage#revision-deactivate)
stops running replicas, but the revision can be reactivated. Neither a
restart nor the [shutdown grace period](https://learn.microsoft.com/azure/container-apps/application-lifecycle-management#shutdown)
is a receipt identifying and closing a registered volume.

**CR-HA-R3 is deferred, not implemented in this delivery:**
`SelfClosedRetained/v1` would provide graceful-only, retained-only
cooperative closure by a live, fenced old writer. It would allow planned
transfers to complete, not crash completion. `PlatformDisposed` remains
unavailable without a supported exact-lifetime platform source. See
Decision 33 in the
[tenant-provisioning PRD](projects/feature-aca-ha/design-tenant-provisioning/design-tenant-provisioning.prd.md)
for the evidence and required closure conditions; no safety gate is relaxed.

### Publish a seed to a managed target (DD-009 decision 23(c))

`vlite-server authority seed-publish` (its usage is in
[Publish a disposable writer's seed](#publish-a-disposable-writers-seed-dd-009-offline))
runs the logic in `src/server/tenant_provisioning/seed/bootstrap.rs`. It
bootstraps a seeded install's managed authority, once:

1. It runs the offline seed in a staging directory, or verifies an existing
   one.
2. If no authority record exists, it creates one from the seed's lineage with
   the `disposable-v1` marker.
3. It checks the target's lifecycle guard and claims the authority once.
4. It publishes the seed as the first HA baseline (the head).
5. It writes the create-only receipt `<seed-id>.seed-publish-receipt.json`:
   the seed receipt's digest, the `writer_id` its claim generated, the epoch
   and the head.

It takes no writer ID and no lineage: both are outputs. It never binds a
listener or serves, and it writes no control state, guard, route or
operation journal. A rerun after the head was published rebuilds a missing
receipt without claiming, only for the seed's own unextended head. A receipt
records that publication; it is not permission to publish or serve, and a
later transfer makes it historical. The seed then reaches its first writer
through an ordinary transfer (above), which moves the authority to the next
epoch with the seed as its base.

| Code | HTTP | Meaning | What to do |
|------|------|---------|------------|
| `seed_publish_claimed` | 409 | A writer holds the seed authority with no recovery base and no seed head: a seed-publish stopped after its claim. | Keep the artifacts. Clear the claim with a transfer (above): it is headless, so it ends at T. Then run seed-publish again; it publishes at the next epoch. Never clear or replace the writer directly. |
| `seed_publish_base_present` | 409 | The authority has a recovery base (whether or not a successor writer claimed it), or a head while it is not serving, so it is not an empty bootstrap target. | Keep it. Move it with the transfer verbs or restore it; seed-publish never replaces a base. A successor that claimed a base is not a stopped seed publication: do not transfer it to clear a claim. |
| `seed_publish_receipt_mismatch` | 409 | The head, its manifest or the receipt does not describe this seed publication: another database than the seed's, a head past the seed's baseline, or a Published record or manifest that is malformed or beyond its size bound. | Keep every artifact and investigate. Do not claim, replace the receipt or pick another listed set. |
| `authority_identity_mismatch` | 409 | The authority's installation, scope, lineage or marker differs from the seed and target given. | Check the target and staging inputs. Never reset the authority to make them match. |
| `lifecycle_write_disabled` | 409 | An operation holds the target's lifecycle guard (a transfer before its handoff). Nothing was claimed. | Wait for that operation, then run seed-publish again. |
| `seed_artifact_unverified` | 409 | A seed artifact in the staging directory is missing, partial or does not match its receipt. | Keep it, and seed again under a fresh staging directory or seed ID, which gives a new lineage; a partial seed is never overwritten. |
| `seed_configuration_unsupported` | 422 | The seed is encrypted. Nothing was written. | Publish an unencrypted seed. |

Statuses and meanings come from
`src/server/tenant_provisioning/seed/bootstrap.rs`, with the
[seed-publish record](projects/feature-aca-ha/design-tenant-provisioning/dd009-seed-publish.md).

## Recover control-state availability or publish a refresh

**When:** gateways/trusted backends fail readiness after a control-store
outage, or credentials/tenant routes need publication.
**Prerequisites:** authoritative admin directory, correct control target and
object, permissions, and a reviewed tenant directory file. Do not confuse
control policy generation with writer authority epoch.

Exact usage:

```text
vlite-server control-state publish|update --target-file <json> --object <name> [--shared-key-file <path>] --admin-dir <dir> [--directory-file <json>] [update only, at most one of: --revoke-credential <id> | --suspend-tenant <id> | --resume-tenant <id> | --reimport-if-generation <n>]
```

For first initialization only:

```powershell
vlite-server control-state publish --target-file C:\private\control-target.json `
  --object control.json --admin-dir C:\private\admin `
  --directory-file C:\private\directory.json
```

`publish` is create-only and refuses an existing object. For reviewed route
replacement or importing newly issued credentials/tenants:

```powershell
vlite-server control-state update --target-file C:\private\control-target.json `
  --object control.json --admin-dir C:\private\admin `
  --directory-file C:\private\directory.json
vlite-server control-state update --target-file C:\private\control-target.json `
  --object control.json --admin-dir C:\private\admin `
  --reimport-if-generation <current-generation>
```

A bare update is refused. Reimport requires the exact published generation,
else `control_state_generation_mismatch`; it preserves existing security
restrictions. Revocation/suspension/resumption options change the local
admin directory first, then CAS-update only that ID remotely. If publication
fails, the local change remains; retry that same mutation after repair,
not a blind reimport. `admin_dir_busy` means another command holds the
directory lock.

**Verify/recover:** restore store connectivity, identity permissions and the
valid object first; an outage alone needs no publication. Startup requires a
successful control read. Running gateway/trusted backend copies older than
`s_ctl_ms` fail closed with 503 `control_state_stale`; `/ready` also fails.
They poll and recover after confirming fresh state. Check `/ready` and its
`generation` on every gateway/backend, then verify both an allowed request
and a revoked/suspended denial. Returned mutation JSON reports `generation`
and `object`. A regressed generation is refused (`control_state_regressed`),
not accepted as recovery.

A gateway can also return `control_state_stale` while `/ready` is healthy.
If the generation changes while the gateway buffers a body or waits for a
reader, it refuses the next send rather than using the old route. Check
the current generation and route. This refusal is distinct from
`write_outcome_unknown`: for an uncertain write, read back the result
before deciding whether to repeat it.

Each tenant lineage that has published an authority-enabled dedicated route
keeps its route epoch as a permanent floor. `POST /v1/admin/tenant-deployments`,
`POST /v1/admin/tenant-deployment-operations/{operation}/{action}` and
`vlite-server control-state update` refuse a change that would lower that
epoch or remove writer authority from the route with HTTP 409
`route_epoch_regression`. Nothing was published and the generation is
unchanged. Check status, then repeat the request only if it is still needed;
if the refusal repeats, inspect the server log. Correct the route with a
reviewed CAS update at an epoch no lower than the floor; never lower an
epoch or restore an older object to get past it.

A DD-009 managed tenant is one whose create marked its writer profile in the
control state, the twin of its authority record's marker; the mark is
permanent. `vlite-server control-state update` (directory replacement,
reimport, revoke, suspend or resume) may only restrict such a tenant: suspend
it, revoke its credentials or shorten their expiry. Any other change to it,
including a reimport that deletes it, is refused with HTTP 409
`lifecycle_managed_tenant`: nothing was published and the generation is
unchanged. On a server started with `--tenant-deployments-file`,
`DELETE /v1/admin/tenants/{id}` refuses such a tenant with the same code
before it changes the admin directory, and answers 503
`control_state_unavailable` or `control_state_invalid` while the control state
cannot be read. On other servers the local deletion still happens, and
publishing it is refused. Change or retire a managed tenant only through its
lifecycle operations; never edit the control object or remove the mark to get
past the refusal. Until DD-009 creation is reachable no tenant carries a mark.

**Back out:** keep unavailable replicas out of traffic; never disable trust,
raise staleness to hide an outage, or restore an older control object.
Correct routes with another reviewed CAS update. Do not undo revocations
or suspensions merely to restore service.

## Rotate gateway signing keys with overlap

**When:** planned signing-key replacement.
**Prerequisites:** pinned current material/revisions, fresh immutable secret
names, space for both generations and a reviewed rollout/drain budget.
Exact key-generation usage:

```text
vlite-server gateway-keygen --kid <kid> --generation <n> --signing-key-out <new-file> --public-bundle-out <new-file>
```

Generate privately; existing output files are refused:

```powershell
vlite-server gateway-keygen --kid <new-kid> --generation <next-generation> `
  --signing-key-out C:\private\new-signing-key `
  --public-bundle-out C:\private\new-public-bundle.json
```

Follow the required
[manual staged overlap procedure](../deploy/azure-container-apps/ha/README.md#manual-staged-overlap-rotation-not-automated):
roll backends accepting old+new verification keys first, then gateways
signing with the new key. Keys/bundles load at process start; changing an
app secret alone is not a rollout. The gateway command is exactly
`vlite-server gateway --config <json>`; use the approved config, for example
`vlite-server gateway --config C:\private\gateway.json`.

**Verify:** require exact ready revisions and authorized requests at every
stage. Confirm all old signing replicas are stopped; wait the maximum old
envelope lifetime plus skew and in-flight/drain allowance before removing
old verification keys. Remove retired secret references only after all
referencing revisions/replicas are gone.

**Back out:** stop at the failed stage and retain overlap. A non-compromised
old signer may be restored only while all backends still accept it; never
drop an old verifier mid-rollout. Emergency compromise revocation can
deliberately interrupt service. Rotation is not automated, and the writer's
blocked handoff/qualification is not bypassed by key rotation.

## Restore an archive checkpoint offline

**When:** recovering an isolated copy to a verified durable checkpoint.
**Prerequisites:** a Published set with archive, scoped target access, private
password file, stopped destination server, and an existing private output
parent with sufficient free space. Output must not exist.

```powershell
vlite-server cloud-sets --target-file C:\private\archive-target.json
vlite-server cloud-restore --target-file C:\private\archive-target.json `
  --set <set-id> --archive-checkpoint latest --mode rekey `
  --output C:\private\restored --admin-username recovery-admin `
  --admin-password-file C:\private\admin-password
```

Exact usage excerpt: `[--archive-checkpoint latest|<sequence>]`.
Replace `latest` with an exact checkpoint sequence when required. Take it
from a retained checkpoint report or the archive status; `cloud-sets` lists
sets, not checkpoint sequences. A refused value's message lists the
available sequences.
Times, intermediate sequences and rounding are refused
(`pitr_target_unsupported`). No archive gives `pitr_archive_missing`.
For an HA set, `latest` and the listed sequences are only the checkpoints
committed by the authority head (or base) for that set.
Only rekey is supported: new lineage, imported accounts disabled, no
credentials/sessions restored; seed mode is refused. This is not a
same-lineage writer promotion.

**Verify:** inspect the JSON report and `archive` checkpoint details, then
validate the isolated data and fresh admin sign-in before selecting or
routing anything. Nothing starts or selects automatically. Reissue
credentials and review restored memory bindings. Exit 3
`restore_cleanup_failed` means complete output but an unreleased pin,
not an absent restore. Follow the existing
[checkpoint restore and limits](DOCKER-OPERATIONS.md#continuous-log-archive-and-checkpoint-restore-opt-in)
and [restore security procedure](DOCKER-OPERATIONS.md#run-check-and-restore).

**Back out:** leave production routing/files untouched; keep or discard only
the isolated output after inspection. Never overwrite the old database to
test recovery or reuse old credentials on the new lineage.

## Offline compaction with an authority handoff (TEST only, unqualified)

**When:** reclaiming space in a legacy-profile HA writer's database while
keeping its lineage, credentials, accounts and memory bindings. Downtime is
expected; ordinary failover (which restores an archived base) is never used
for this. The [standalone ACA fixture](#standalone-writerreader-fixture)
has exercised both modes, not qualified production use. Run it only on
synthetic data in the TEST subscription. No production schedule is configured.
**Prerequisites:** a legacy writer on an NFS Azure Files share
(`WriterStorageType = 'NfsAzureFile'` in the HA config; SMB is refused because
the install step needs `rename_no_replace`), a `MaintenanceJobName`, an
optional `MaintenanceWindow = 'HH:MM-HH:MM'` (UTC, enforced again by `run`),
and the image that carries `vlite-server maintenance`. If that image is in a
private Azure Container Registry, set `ImageRegistryServer =
'<name>.azurecr.io'` (`Image` must be pulled from it): the app and maintenance
Job templates then pull with each role's own identity (the writer identity for
the Job), so grant those identities AcrPull. Without it, no registry is emitted.

Every phase runs as a one-shot ACA Job execution using the writer identity,
because the authority store is managed-identity only. The Job mounts only
the archive target as a secret (`/run/vlite/archive-target.json`) and, for
`run`, `abort`, `recover-claim`, `finalize` and `scheduled`, the writer's NFS
share at `/data`.
Encrypted data phases also need the key projection described below. Run the
phases with the driver; it is a dry run that prints the plan unless
`-Execute` is given, and it refuses the production resource group, storage
account and app names:

```powershell
$d = 'deploy\azure-container-apps\ha\maintenance-driver.ps1'
$op = '<32 lowercase hex operation id>'
pwsh $d -ConfigPath C:\private\ha-test.psd1 -Step status -OperationId $op -Execute
pwsh $d -ConfigPath C:\private\ha-test.psd1 -Step freeze -OperationId $op `
  -ExpectedEpoch <E> -ExpectedRevision <revision> -Execute
pwsh $d -ConfigPath C:\private\ha-test.psd1 -Step stop-writer -Execute
pwsh $d -ConfigPath C:\private\ha-test.psd1 -Step run -OperationId $op -Execute
pwsh $d -ConfigPath C:\private\ha-test.psd1 -Step start-writer -Execute
# verify data, credentials, readers' rollover, then:
pwsh $d -ConfigPath C:\private\ha-test.psd1 -Step finalize -OperationId $op -Execute
```

1. `freeze` moves the authority to E+1 in state `Frozen` only if it still
   matches the observed epoch and revision; the serving writer is fenced.
2. `stop-writer` lists revisions with `--all`, deactivates active revisions
   and confirms zero replicas, including on inactive revisions that may
   still be draining. `run`, `abort`, `recover-claim` and `start-writer`
   repeat the inventory check and
   refuse an empty revision list, any active revision or any remaining
   replica. This is a point-in-time check, not a platform fence.
3. `run` keeps the frozen file as `<db>.pre-maintenance-<op>`, compacts it
   with the identity-preserving primitive, verifies the candidate, installs
   it, journals the intended handoff (`publishing`) and marks the
   authority `Ready`.
4. `start-writer` requires the app's latest revision to belong to the writer
   and appear exactly once in that inventory before activation. This cannot
   exclude a later platform action or bind a claim to a deployment.
   Exactly one startup consumes `Ready`
   (single use), serves the compacted file under the same lineage and
   publishes a fresh archive base; readers roll over to it with the
   nondestructive same-claim baseline rollover.
5. `finalize` removes the preserved original after the handoff was consumed.
   Finalize before transferring again: the evidence is a writer in the
   frozen epoch or a retained archive base from that epoch at or beyond
   the handed-off sequence. A later epoch alone can also follow `discard`
   and is not proof. If neither witness remains, keep the original and
   reconcile the operation; do not force cleanup.

**Encrypted writers:** `run`, `abort`, `recover-claim` and `scheduled` read the database, so
they need its key from exactly one of `--encryption-key-file`,
`VLITE_ENCRYPTION_KEY` or `VLITE_ENCRYPTION_KEY_HEX`, parsed as at server
startup (a 32-byte file is a raw key, any other file a passphrase with
trailing CR/LF removed; hex is exactly 64 characters). `freeze`, `discard`,
`finalize` and `status` never read the database and reject the flag. A
missing or wrong key, or a key for a plaintext database, fails with
`maintenance_database_invalid` before any candidate exists and leaves the
handoff `Frozen`; rerun with the right key or `abort`. The candidate keeps
the lineage, key ID and encryption descriptor, and the restarted writer
consumes `Ready` with its own startup key. With `WriterEncrypted = $true` in
the driver configuration, `run`, `abort`, `recover-claim` and `schedule` mirror the writer's
own key custody: before applying the Job, the driver reads the writer's
`vlite` container, requires exactly one `VLITE_ENCRYPTION_KEY_HEX` or
`VLITE_ENCRYPTION_KEY` env entry backed by a `secretRef` (the provisioning
installer's shape), reads that secret's value and stores it in the Job's own
secret `encryption-key-g<SecretGeneration>`, projected as the same variable
by `secretRef`. The key never appears in argv, plans, output or logs; the
temporary manifest lives in a private directory removed after the apply.
`freeze`, `status`, `finalize` and `discard` get no key secret or variable.
It refuses, before any Job apply: `WriterEncrypted` set for a writer without
a key variable (or not a `[bool]`), a writer key variable without
`WriterEncrypted`, a literal `value` instead of a `secretRef`, several or
non-ordinal key variable names, a writer reading `--encryption-key-file`
(not mirrored: a projected file is a passphrase unless exactly 32 raw bytes,
so the driver keeps the writer's variable instead) and a malformed key.
Plaintext manifests are unchanged.

**Provisioning-installed writers on Linux:** keep the private
`<db>.install-claim.json` file in place. The database inode changes during
compaction; the claim does not. `seed-install` takes a shared lock on that
file while checking a replay. `run`, `abort` and `recover-claim` take an exclusive lock
before reading the journal and handoff. They hold it through file changes
and handoff, not while waiting for a successor. If a successor consumed
the handoff during the lock wait, `abort` leaves its database in place.
The writer does not take this lock: keep it stopped throughout an abort.
On contention, replay waits up to 10 seconds (`seed_install_failed`) and
maintenance up to 30 seconds (`maintenance_database_busy`). Check `status`
and retry the same operation after contention clears. Never remove a claim
to clear a refusal. A missing claim on a legacy database requires no such
lock. The lock neither stops a writer nor proves storage isolation.

The journal `<authority prefix>maintenance/<op>.json` is advanced only by
conditional writes. Rerunning any phase with the same operation ID resumes or
refuses; it never guesses. Exit 4 (`maintenance_unresolved`) means the
outcome is unknown: rerun `status`, then the same phase. The driver reports
an execution that outlives `TimeoutSeconds` as unknown, not failed.

**Interrupted handoff:** `publishing` records the original or compacted
file before a startup can claim it. Check both the journal and authority:

- If still `Frozen`, retry the same phase with the same key. `run` verifies
  the installed file against the recorded intent before retrying publication.
- If `Ready`, the job reconciles the operation, frozen epoch, outcome,
  sequence and digest without replacing the database. An older `installing`
  journal without an outcome needs an exact, still visible compacted handoff.
- If the writer already claimed it, use `finalize` after verifying the
  successor. A scheduled execution can finalize directly from `publishing`
  even if the last journal write failed. Never replay installation over a
  serving writer.

Use an upgraded maintenance Job for recovery. Older Jobs do not understand
`publishing`; stop older executions before switching versions.

**Planned encrypted maintenance (opt-in, TEST only).** Upgrade all readers,
writers (including replacement revisions), authority tools and Jobs before
enabling this mode. Older strict parsers reject marked records. Do not
downgrade with an outstanding operation. Set `PlannedMaintenanceCut = $true`
and `WriterEncrypted = $true` for the legacy writer (use `-Encrypted` when
preparing the standalone fixture). The driver adds `--planned-cut encrypted-v1`
only to `freeze` and `scheduled`. Freeze checks the writer's key reference
without fetching its value. Omitting the setting keeps the ordinary handoff.

1. Keep the writer running while requesting the cut. A `requested` plan
   blocks mutations but is not a freeze or evidence of reader freshness.
   The writer publishes and independently restores a full encrypted archive,
   drains worker permits and verifies the synced open file against that
   archive (lineage, sequence, length and ciphertext digest). Only a conditional
   authority update against the verified version can seal it.
2. Check `maintenance status` for the new epoch, `maintenance.state: frozen`
   and `planned.state: sealed`. Both `maintenance.operation_id` and
   `planned.cut.operation_id` must match the operation. A `frozen` journal
   entry alone is insufficient. On `maintenance_cut_pending`, check status
   and retry the same operation with the original revision and planned mode.
   To cancel a still-unsealed request, use the acknowledged `discard` step.
   This retires the request authorization; after freeze, discard has the
   data-loss semantics below.
3. Follow the stopped-writer procedure. Only a non-strict encrypted follower
   that restored and pinned the exact sealed generation can renew freshness
   during recovery. It rechecks the manifest, pin, authority, open generation
   and ciphertext. For a sealed full image it reuses the authenticated
   download verification and opens the standby read-only, without replaying
   an empty checkpoint list. If the Job moves the same operation from `Frozen` to
   `Ready` during restore, the reader can keep the verified copy only if
   the revision and ETag both changed, every field except revision and
   handoff is unchanged, the pin still matches, and another authority read
   confirms that exact `Ready` version. This does not restart the freshness
   clock. Failed checks do not renew the anchor. Ordinary frozen
   readers and strict enrollment gain no exception. Full-file hashing and
   restore time count against freshness; the archive limit is 1 GiB.
4. The successor consumes `Ready` but cannot write until its own verified
   baseline retires the seal. Before finalizing, require a matching successor
   head, explicit `maintenance: null` and no `planned` in `maintenance status`.
   `authority show` omits handoff details. Never treat a missing field there
   as confirmation. A scheduled execution may report `awaiting_writer`.

**If a sealed successor claimed and then stopped:** a timeout is not proof
of failure. Unschedule first, reconcile any in-flight Job, stop the writer,
confirm all replicas are gone and exclude other activations. Use `status`
for the *current* claimed epoch and revision, not the pre-freeze values:

```powershell
pwsh $d -ConfigPath C:\private\ha-test.psd1 -Step recover-claim -OperationId $op `
  -ExpectedEpoch <claimed-epoch> -ExpectedRevision <claimed-revision> -Execute
```

The Job requires `--writer-stopped confirmed`, a matching sealed operation,
publication evidence and the database key. It authenticates the locked
installed file, checks the lifecycle guard, journal version and pathname
identity, and updates authority conditionally. Open-file identity verification
fails closed outside Unix. With no published head it reissues the same
`Ready` outcome (original or compacted) in the same epoch. With a published
head it independently restores that archive and advances to a new recovering
epoch using the verified head as base; it does **not** reuse the published
writer's epoch. The latter path drops the seal and can interrupt reads.
Recheck status before starting a replacement. Verify the successor, then
finalize; keep the original if evidence is inconclusive.

**Back out:** before `start-writer`, `abort` reinstalls the original source
and hands it off instead, so the original resumes after an aborted stop.
It authenticates the saved source before withdrawing the candidate. A
missing or incorrect key cannot replace a ready candidate. Withdrawal
conditionally restores `Frozen` before any file moves; if interrupted here,
keep writers stopped and retry `abort` with the same operation ID, even if
the journal still says `ready`.
`discard -AcknowledgeUnarchivedLoss` drops the handoff: the next start
restores the archived base and loses unarchived writes. Never delete the
journal, the preserved original or the authority record to clear a refusal.

`status` also answers before any freeze: with no journal for the operation it
reports `journal: null` with the current authority epoch and revision, which
are the `-ExpectedEpoch` and `-ExpectedRevision` for `freeze`. `run` refuses
before any cleanup or change when `--work-dir` overlaps the database, its
preserved original or the admin directory (aliases and symlinks resolved),
and it never removes a pre-existing work directory it did not create.

Memory receipts keep their identity: compaction preserves each graph record's
revision (image flag 128), so a replayed request returns its original receipt
ID and sequence after the handoff. Upgrade readers before the first
compaction; older binaries refuse flagged images (`UnsupportedFeature`). Graph
change-feed cursors and `graph_sequence` are not preserved; consumers resume
from a fresh read.

### Scheduled execution

With `MaintenanceWindow` and `MaintenanceSchedule` (five-field cron, UTC) in
the HA config, `-Step schedule` applies the Job with a `Schedule` trigger
(parallelism 1, no retries) running `vlite-server maintenance scheduled`;
it does not start an execution. The scheduled Job is named
`<MaintenanceJobName>-sched` (so `MaintenanceJobName` is at most 26
characters), distinct from the manual Job `MaintenanceJobName`; neither step
creates, replaces or deletes the other's Job. `-Step unschedule` deletes only
the owned `-sched` Job with a `Schedule` trigger (and a Job an older driver
scheduled under `MaintenanceJobName` itself). Manual steps still refuse while
the scheduled Job exists, so no cron execution races them: run `unschedule`
first. Each execution:

- skips when another execution holds `<db>.maintenance.lock`, outside the
  window, within `--min-interval-hours` (default 20) of a finalized operation,
  or when no archived writer is serving;
- otherwise freezes the authority; the serving writer fences itself and
  exits, and its restarts refuse while the handoff is `Frozen`;
- waits up to `--stop-timeout-seconds` for the writer's database lock to
  free, runs, installs the candidate (`Ready`), waits up to
  `--claim-timeout-seconds` for the restarted writer to consume it, then
  finalizes;
- writes the operation journal before pointing
  `<authority prefix>maintenance/scheduled.json` at it. Later executions
  resume unfinished operations even outside the window. Neither an abandoned
  intent nor a legacy pointer without a journal counts as completed maintenance.

The writer-lock probe runs immediately, then every 250 ms for the first
10 seconds and every 5 seconds thereafter. The remote claim check runs
immediately and then every 5 seconds. Sleeps are capped at the remaining
timeout; zero still probes once. These intervals do not change the reader
staleness limit or guarantee a restart within it.

If an execution stopped after saving the original but before installing
the candidate, the active pathname can be absent. Only for a frozen
`installing` operation does the schedule then probe the preserved
`<db>.pre-maintenance-<op>` for the writer lock. Recovery still checks
the journaled files before installing. Do not create an empty database
or rename the original by hand.

ACA must restart the fenced writer container for it to consume `Ready`. This
was observed on the standalone TEST writer, not established as a platform
guarantee. Use `abort` (after `unschedule`) to
back out a frozen scheduled operation.

**Acceptance evidence:** `-Step observe -Execute` is read-only. It prints one
JSON record: the writer's latest and latest-ready revisions, each revision's
active/running/health state, each replica's `restartCount`, `ready`,
`started` and `runningState` (including replicas on inactive revisions),
and the five latest executions (name, status,
start, end) of both the manual and `-sched` Jobs. Run it before `freeze` or
`schedule`, while frozen (the writer's `restartCount` rises as fenced
restarts refuse), and after the claim (one ready replica, the execution
`Succeeded`). Pair each record with the Job and writer console logs and with
`status` output (journal `Ready`, then consumed and finalized). With
`EnableReaders`, the record carries the same fields for the reader app. A
nondestructive reader rollover keeps the same reader replica name and
`restartCount` across the new archive baseline. A Job or
fixture process does not prove ACA restart behaviour; only these records from
a real ACA writer do.

**NFS install (unqualified):** an isolated ACA probe on an `NfsAzureFile`
mount (nfs4) returned `EINVAL` for `renameat2(RENAME_NOREPLACE)`. When that
no-clobber rename reports unsupported and both directories are on NFS (and
the source is a regular file), `run` and `abort` instead hard-link the file to
the free destination name (an occupied name is refused, never replaced),
fsync the destination directory, unlink the source name and fsync the source
directory. An interruption between the link and the unlink leaves both names
on one inode; a rerun of `run` completes the move in the install direction,
and `abort` keeps the database name and drops the alias. Any other dual-name
or mismatched-inode state is refused. SMB/CIFS and unidentified filesystems
still refuse. The ACA probe established the link, collision, flock and crash
primitives. A default maintenance acceptance run and the six-case process
abort and interruption matrix on the ACA NFS mount have since passed (see the
next paragraph). Cross-host interruption and power loss are not yet qualified.

**NFS exclusive read lock:** the NFSv4 client refuses an exclusive `flock` on
a read-only descriptor with `EBADF`, which made automatic baseline publication
and `cloud-backup/run` fail on the ACA NFS mount (both verify and inspect the
staged file under an exclusive lock). Maintenance sources and exclusive
directory reads now retry only that `EBADF` through a second handle opened
read-write, which is never written, and keep it only when it names the same
file (device and inode) as the read-only handle. Reads still use the read-only
handle. A held lock still returns `Locked`, and a replaced path, a refused
write-capable open or any other lock error fails closed. Local filesystems
are unchanged. With this fix (commit `720ebce7`), the default maintenance
acceptance ran on an isolated ACA Job with the writer and admin directories on
an nfs4 `NfsAzureFile` mount. It used the unchanged production binary with no
diagnostic preload. Execution `ha-maint-nfs-46b476-3fkwv1n` passed all 25
checks, including the automatic baseline and `cloud-backup/run`. Its writer
and reader were processes inside that Job, so this run does not qualify a
standalone ACA writer restarting after fencing. The same commit, image and
nfs4 mount then passed all six process abort and interruption cases, each
with full fixture cleanup (execution names prefixed `ha-maint-nfs-46b476-`):

| Case | Execution | Checks |
|------|-----------|--------|
| abort while frozen | `tnfxfa7` | 25 |
| abort once Ready | `cz8b385` | 27 |
| resume after the original was linked | `zsrfs9g` | 28 |
| resume after the candidate was linked | `5g4vdmv` | 28 |
| abort after the original was linked | `3wdthl9` | 28 |
| abort after the candidate was linked | `vdrhqtw` | 28 |

These interrupt processes inside one Job. The separate app runs below
did not repeat this interruption matrix. Cross-host interruption and
storage power loss remain unqualified.

Dashboard sign-in sessions do not survive the writer restart; sign in again.
Revoking the configured read-only token persists in
`<admin dir>/read-only-token-revocations.json` (SHA-256 of the token), so an
unchanged token configuration stays revoked after any restart.

### Standalone writer/reader fixture

`deploy/azure-container-apps/ha/standalone-fixture/` (see its `README.md`)
renders one synthetic tenant from the production templates:
- a writer app on its own NFS share;
- a reader app;
- a gateway;
- the manual and scheduled maintenance Jobs.

It is TEST-only. The default render creates a plaintext database. For a
new encrypted fixture, add `-Encrypted` to the
[standalone `prepare.ps1` invocation](../deploy/azure-container-apps/ha/standalone-fixture/README.md#prerequisites).
Use one render for the entire run: each invocation generates a different
database key. The writer, reader and boot-init manifests carry the key as
an ACA secret referenced by `VLITE_ENCRYPTION_KEY_HEX`. Use the generated
`driver.psd1` (`WriterEncrypted = $true`) for maintenance; the driver
copies the deployed writer's key into the Job's own secret. Neither the
gateway nor boot-route needs a key. Removing local manifests does not
remove deployed secrets.

`local-topology.py` runs that complete topology as local processes against
Azurite. It drives traffic through the gateway across a manual cycle and a
scheduled cycle (epoch 1→2→3). Each cycle must finalize its journal and
reclaim at least 64 KiB. The checks are:
- scoped credentials, revocation and admin state stay unchanged;
- deleted ids stay deleted;
- the reader answers every reader-phase read itself, at the new epoch, which
  the reader-only `x-vlite-*` headers prove;
- the gateway never falls back during each reader-check round;
- the gateway and reader are never restarted.

The rounds run **before and after** each cutover. They do not prove that
reads stay available while the writer is down. During a separate local
encrypted run, both rounds after maintenance passed, but continuous probes
saw gateway 502s after the reader exhausted its 10-second freshness budget.
Measure one-shot reads during the gap, verify the reader-only headers and
check the fallback counter across the entire run. A running reader process
or an eventual 200 from the writer is not enough.

For synthetic runs only, `standalone-fixture\prepare.ps1
-ReaderOnlyQualification` sets the gateway's `read_policy` to
`reader_only_qualification` and adds `--require-reader-only-qualification`
to the gateway's immutable arguments. The process refuses a policy mismatch
before contacting the control store or listening. Reads require an eligible reader distinct
from the writer and cannot retry on the writer. Writes and local endpoints
are unchanged. Before using this as evidence, verify the binary and policy
on every gateway revision and replica receiving traffic, including all
ingress paths. `Test-VLiteHaStandaloneGatewayInventory` checks the app,
revision and replica snapshots against the rendered launch. It does not
measure fleet counters. Bounded log tails alone cannot rule out fleet-wide fallback.
Omitting the switch keeps normal routing and retry behavior. For the same
policy locally, use `local-topology.py --reader-only-qualification`. The
continuous probes and explicit reader rounds reject missing, ambiguous or
out-of-bound confirmation ages on reader results.

To bind that synthetic gateway's startup to the exact `gateway.json`
bytes, use `-PinGatewayConfig` with strict mode, observation storage and
the launch ledger. Select the same option independently for installed
rendering and inventory. Keep the intended render private and separate
from ARM readback. See the [fixture procedure](../deploy/azure-container-apps/ha/standalone-fixture/README.md#gateway-continuity-vs-reader-backed-evidence).
This does not attest key files, prove execution or qualify a fleet.

For direct process timing and whole-stream fallback counts, use the
[synthetic process receipt procedure](../deploy/azure-container-apps/ha/standalone-fixture/README.md#synthetic-process-receipts)
with the `cutover-measure` image and a separate observation share. Check
every launch against independently established inventory and bound the
clock differences before counting reads in a writer gap. Missing shutdown
evidence or a gateway drain timeout cannot be counted as zero fallbacks.

Gateway reads that follow a write may reach a reader that has not yet applied
it. The reader staleness limit bounds time since confirmation of the archive
head, **not** time since a writer commit. An unchanged head can be confirmed
while a write is still waiting for the next archive checkpoint. The fixture
retries continuity reads for a bounded time and records `consistency_retries`.
Continuous cutover reads never retry.

The scheduled Job makes no ARM calls and needs no Container Apps role. Only
the operator who runs `maintenance-driver.ps1` needs ARM actions.

Known deviations:
- one shared identity;
- the reader uses the operator control target, not DD-009 reader permission;
- no serving-freshness proof.

One live ACA run of this fixture passed on 2026-12-14 in the TEST
subscription, at source `7a3e78cb` with image `sha256:809de1f7…2454b`. It
covered a manual cycle (epoch 1→2) and a genuine cron cycle (epoch 2→3), each
reclaiming about 1.2 MB. ACA restarted the writer once; the reader rolled over
without restarting. A strict gateway-identity check failed because ACA
autoscaled the gateway. The record, including that failure and its follow-up,
is in the fixture README. The run does not qualify later commits, the
integrated image, or production. The README also records a local-topology pass
of the `7eec2a8d` image; that is local evidence only. It also records an
actual-container topology pass of the merged `2f1cdf61` image (run `4caae1f4`).
That is local validation only, not final-image, ACA or production
qualification.

On 2026-12-14 the integrated `aa558f78` image
(`sha256:f796e23d5bc40bcdfebce5b71b56ed17304bc36c9b7de5d3eb88af17fe802b66`)
passed a manual handoff and a real ACA cron handoff in each of two isolated
fixtures: plaintext `ha-sa-aa5-maint-sched-29954610` and encrypted
`ha-sa-ae5-maint-sched-29954850`. Both reached epoch 3, preserving sequence
18 in the manual cycle and 32 in the scheduled cycle. The encrypted writer
restarted and the same reader rolled over without restarting. The gateway
autoscaled; its replica set was not constant. The schedules were removed.

Those runs used fixture-specific gateway assertions and the encrypted run
used a private post-render key projection, not the later native renderer.
They do not cover an automatically provisioned writer, isolated workload
permissions, fault tolerance during storage interruption or production
activation. See the [HA change log](projects/feature-aca-ha/feature-aca-ha.prd.md#15-change-log)
for the evidence and limitations.

## Writer and reader refusal codes

The HTTP column gives the `ApiError` status, not a promise of an HTTP response:
reader startup failures exit before serving, and managed-reader input resolution
remains an offline contract. These entries do not qualify DD-009 or enable its
blocked dispatch. Writer archive admission applies to disposable writers only.

| Code | HTTP | Meaning | Operator action |
|------|------|---------|-----------------|
| `writer_archive_not_ready` | 503 | This writer attempt's first archive baseline is not confirmed; data admission stays closed. | Restore archive access and wait for this attempt's confirmed baseline. An ownership recheck alone cannot open admission. |
| `writer_unarchived_budget_exceeded` | 503 | The configured unarchived commit or byte cap refuses new writes. | Let the archive catch up. Zero caps intentionally admit no writes; do not change or remove the attempt's fixed budget to bypass the refusal. |
| `writer_archive_position_unknown` | 503 | The verified archive position is unknown or a cut/receipt cannot establish it; new writes stay refused. | Investigate the archive publication or receipt failure and obtain a new confirmed baseline cut after the unknown mark. Neither cached status nor an ownership recheck clears it. |
| `writer_attempt_work_unavailable` | 503 | **At a `--writer-profile disposable-v1` start:** the restore's reservation on the volume's capacity ledger could not commit. The ledger changed under each of 4 samples (another start on the same volume), its lock wait ran out, or a commit was ambiguous; or the ledger is full (`capacity ledger full`: its next write would pass its 1 MiB bound, several thousand live charges), which no retry clears. The refusal comes before the intent, and an ambiguous reservation stays charged. A reservation is released at most once and never retried: by a start whose attempt then cannot be registered in its epoch's history or allocated, which refuses with that step's own code, or by a restored attempt before it serves. An uncertain release leaves whatever its one durable operation produced, so the charge may already be gone. A restored attempt whose release is uncertain is quarantined at stage `restored` and never served. **On a running disposable writer:** its attempt work port (S6 slice C's capacity ledger and work journal on the writer image volume) did not admit a snapshot spool or one archive step's uploads. The ledger changed under its bounded retry, a commit was ambiguous, or exclusivity or durability is unproven. It is also the answer when the runtime has no port, or a port that accounts for another attempt: every archive step then refuses, and the data latch stays closed. It refuses before the spool file exists and before the step's first store write. An ambiguous reservation or registration stays charged. Since slice C2d the binary installs the claimed attempt's port on its archive runtime: its reservations on the image volume's capacity ledger, and its own work journal at `<attempt>/work/`, which records each spool and each upload step before the port answers. At a start, a restored attempt whose work journal cannot be created durably is quarantined at stage `restored`. Some causes never clear on a retry: a runtime without its attempt's port (a startup defect), the volume's identity changed (a remount or a replaced volume), the ledger is bound to another capacity file while charges are outstanding, or the capacity ledger or the work journal is full. The work journal holds at most 4096 open items (`work journal full`): reserved and retained spools, open upload objects and upload debt. | Let the archive retry or start again; new writes stay limited by the unarchived budget meanwhile. If it persists, inspect the attempt's ledger and work journal under the writer image root. For the causes that never clear, restore the capacity file that admitted the outstanding charges, or replace the volume (on ACA, the replica), as the `writer_image_capacity_invalid` and `writer_image_root_unverified` rows describe. A full work journal needs a new attempt: fail over to a new writer, and the full attempt stays for inventory. Under a long store outage the journal fills with upload debt: each failed baseline or checkpoint step keeps its 3 objects open, so about 1,365 failed steps fill its 4096 items. That is about 23 hours of failed checkpoints at the policy's 60 s minimum, after which new archive work answers this 503 until a new attempt. On Container Apps, decision 33 allows no further transfer after the bootstrap one (see "ACA old-volume closure limitation (Decision 33)" above), so fix the storage before that point. Never delete retained spools or ledger or journal records to clear it. |
| `writer_image_space_insufficient` | 507 | Two meanings. **At a `--writer-profile disposable-v1` start:** the exact base's restore plan needs more free space than the image root has, or the free space cannot be measured. The plan may also lie outside the capacity file's measured restore envelope, or the volume's ledger may have no room to reserve the restore's measured peak (other attempts on the volume hold it, or the volume cannot be measured). These refusals come before the intent, so nothing is registered. Only one kind of failed start returns its charge: a start that itself sees its attempt's history registration or allocation fail, before any restore work, releases its reservation once. Every other failure keeps its charge: a crash, a reservation whose answer was lost, and a failed or interrupted restore. So the volume is free of lasting charges only in that synchronous case, and retained charges can fill it. Alternatively, the volume had no space for the attempt's history registration (before the intent; the reservation is released once) or its claim request (the restored attempt is quarantined at stage `restored`, and no claim is sent); or it filled during the restore's download or replay, and the attempt is quarantined at stage `intent`; or, once restored, the volume had no space for the attempt's work journal, or could not be measured for its capacity record just before its claim requests (decision 41), and it is quarantined at stage `restored` with no claim request and no claim. **On a running disposable writer:** the attempt's ledger has no reservable space for a snapshot spool or for an archive step's uploads, or a spool's copy filled the volume. The snapshot is not taken, a partial spool stays, and writes stay limited by the unarchived budget. A permitted restore whose strict space check fails answers it too. Retained snapshot spools count against the budget (decision 31): a capacity file sized without them runs out after a few snapshots. The live attempt reclaims each spool that a later confirmed snapshot supersedes (decision 31(c)), but failed, unknown and unsettled spools stay. The attempt's work journal stays too: it is append-only, and its bytes grow with each snapshot and checkpoint for the attempt's life. | Grow or free the writer image volume without deleting any attempt's retained work, then start again or let the archive retry. Never remove retained spools or downloads, or ledger or work-journal records, to make room. When the charges that fill the ledger belong to crashed or failed starts, start on a new, empty writer image volume (on ACA, a new replica); the old volume stays for inventory. Size the capacity file's budget for the restore envelope plus (S+1) database-sized spools, where S is the scenario's declared snapshot count, plus at least 2 MiB of ledger overhead, plus the work journal over the attempt's planned life (decision 31(b)): 5 lines for each snapshot, manual run or retry and 2 for each checkpoint, each line at most 64 KiB, and a summary of at most 16 MiB at each rotation (every 4096 lines or 1 MiB of journal). A transfer to a new writer starts on a fresh volume, but on ACA this delivery allows at most one completed failover per tenant (see the [old-volume closure limitation](#aca-old-volume-closure-limitation-decision-33)), so size for the writer's whole planned life. |
| `writer_image_capacity_invalid` | 409 | A `--writer-profile disposable-v1` start's capacity file (`--writer-image-capacity-file`, `vlite.writer-image-capacity/1`) is missing, unreadable or invalid, or it is not the measured profile of this binary (its SHA-256, OS and architecture) on this root's filesystem. A load refusal comes before the image root is created or the authority is read; a platform mismatch comes before the volume's ledger is opened. It is also the answer when the volume's ledger holds live charges admitted under another capacity file (`capacity file mismatch`). Nothing is claimed. | Build the capacity file from a fresh `writer-image-probe` manifest of this exact binary and volume specification, then start again. For `capacity file mismatch`, start with the capacity file the live charges were admitted under. Another file binds only once the volume holds no live charge, so a volume that keeps a failed attempt's charge needs a new, empty writer image volume. Never edit or delete the ledger or its records. |
| `writer_image_root_unverified` | 409 | The writer image root (`--writer-image-root`) or its volume is unproven. Either the root fails its owner, mode, filesystem or path checks, or, at a `--writer-profile disposable-v1` start, its capacity directory cannot prove the volume. The root may hold entries but no `capacity-v1` (its lifetime is unprovable), its volume identity may not match the root (`volume identity`: a copied, restored or replaced volume), or its ledger may be unreadable or invalid. A refusal of the root, or of its volume when the start opens the ledger, comes before the authority is read. A ledger found unproven later, when the start reserves the restore's peak or releases it, comes after the authority read; a restored attempt is then quarantined at stage `restored`. Nothing is claimed. | Preserve the root and every attempt under it. Never delete, edit or re-create `capacity-v1`, its ledger or its identity to get past the refusal. Correct the root's owner, mode or filesystem, or start the writer on a new, empty writer image volume; retained attempts on the old volume stay for inventory. |
| `cloud_backup_collection_disabled` | 409 | Collection is refused because the archive is quarantine-only: this server is a DD-009 disposable writer, the target's writer authority names a writer profile, or the target holds managed writer history (`writer-attempts/`) beside a missing or unmarked authority record. It is refused before the catalog is read, and nothing changes. | Leave the target's staging sets, pending deletions and late uploads in place; collection of a managed archive is not provided. Never delete or re-create the authority record or `writer-attempts/` objects to get past the refusal. |
| `cloud_backup_drill_disabled` | 409 | A DD-009 disposable writer never drills a backup set: the download would land on its image volume, outside its reserved space. | Drill the set from another server. |
| `cloud_backup_restore_disabled` | 409 | A DD-009 disposable writer never restores a backup set, for the same reason. | Restore offline from another server ([Restore an archive checkpoint offline](#restore-an-archive-checkpoint-offline)). |
| `writer_fenced` | 409 | This writer no longer holds the authority. This is also a log event name, but the authority error has this status. | Stop using the stale writer, inspect current authority and follow the guarded failover procedure. Do not retry with the old claim. |
| `writer_memory_bindings_unsupported` | 409 | A `--writer-profile disposable-v1` start configures a memory-bindings file (`--memory-bindings-file` or `VLITE_MEMORY_BINDINGS_FILE`). DD-009 v1 tenants are not memory tenants. The refusal comes before the image root is created or the authority is read; nothing is created or claimed. | Remove the flag and the variable from the disposable writer's configuration, then start it again. Keep memory bindings on legacy writers. Do not switch the target's writer profile to work around the refusal. |
| `archive_policy_invalid` | 409 | At a `--writer-profile disposable-v1` start: the authority record's installation ID is not 16 lowercase hexadecimal characters (`installation-id must be 16 lowercase hexadecimal characters`), the only format the attempt's archive runtime can seed. The start refuses after reading the authority and before the attempt's first effect, so nothing of the attempt is created and nothing is claimed. `authority init --writer-profile disposable-v1` refuses such an ID before it reads the target, with `invalid_arguments` and the same text. An archive runtime gives the same refusal when it is seeded with such an ID. | An authority record's installation ID never changes, so no disposable writer can start on this record. Leave the record in place and provision a new target (a new prefix) initialized with a 16-character lowercase hexadecimal installation ID. Never edit, delete or re-create the authority record to change its ID. |
| `writer_archive_state_not_fresh` | 409 | A `--writer-profile disposable-v1` start found its attempt's private `backup-state` directory not empty: retained backup state such as a staging download, `state.json` or an installation ID. A disposable writer's archive runtime never clears or reuses retained state, so the start stops after its claim and before any listener binds, and the files are kept. A fresh attempt directory cannot normally hold anything. | Preserve the attempt directory under the writer image root and investigate what wrote into it; do not delete the files to retry. The attempt is claimed, so the next start refuses `writer_authority_claimed` until the guarded failover procedure moves the authority. |
| `writer_image_attempt_exists` | 409 | A `--writer-profile disposable-v1` start found a path of its new attempt already present under the writer image root: its history registration (`history/<nonce>.json` in the epoch directory, or its staging name in `history-staging/`) when it registered the attempt, its intent or directory when it allocated it, its restored attempt's `work/`, or its claim request (`history/<nonce>.claim.json`) before its claim. Its central claim request in the authority store (`writer-attempts/v1/e-<E:020>/members/<nonce>.claim.json`, decision 38), or its capacity record there (`members/<nonce>.capacity.json`, decision 41), holding other bytes is the same refusal. The last four quarantine the attempt at stage `restored`. Attempt nonces are 128-bit random, so something else created that path. The start stops before any claim; the existing files are kept and never used, and a start that finds them when it registers or allocates the attempt releases its restore reservation once. | Preserve the writer image root and investigate what created the path; do not delete or reuse it. Never delete an epoch's `history/` records one by one: they leave only with their epoch directory. Never edit or delete the authority store's membership objects (`writer-attempts/v1/e-<E:020>/members/`) either. Nothing was claimed, so a new start draws a new nonce. |
| `writer_image_membership_sealed` | 409 | A `--writer-profile disposable-v1` start found the attempt membership of the epoch it would claim sealed (`writer-attempts/v1/e-<E:020>/members/head.json` in the authority store, decision 38). The operation that retired that epoch has closed its roster, so the authority has moved past the epoch the start observed. The start refused before any effect on the writer image volume: nothing is reserved, registered or allocated, no member is written, and nothing is claimed. | Nothing to clean up. Start again: the new start reads the current authority. If it repeats, check that the writer reads the right authority target and that the transfer that retired the epoch completed. Never edit or delete a membership head or member. |
| `writer_authority_unavailable` | 503 | A step a writer's start needs could not complete: the authority store could not be reached or its outcome is unknown, or, for a legacy restore, the restore's parent filesystem is SMB/CIFS or undeterminable (see the failover section above). **At a `--writer-profile disposable-v1` start** it also covers: a step on the writer image root that failed other than with a full volume or an existing path (its layout, its epoch's attempt history, its intent or attempt directory); an attempt history record (`history/<nonce>.json` or `<nonce>.claim.json`) that did not read back exactly after its write; and, on Linux, this process's identity, which could not be read from `/proc`. It also covers the epoch's attempt membership in the authority store (decision 38): a member that could not be registered, before any effect on the volume (nothing is reserved), and a central claim request that could not be published, which quarantines the restored attempt at stage `restored` and sends no claim. So does its capacity record (`members/<nonce>.capacity.json`, decision 41), published just before its claim requests, when it could not be written or read back exactly, or disagrees with its member: the restored attempt is quarantined at stage `restored`, and no claim request and no claim are sent. A history registration failure comes before the intent. An allocation failure comes before any restore work, but may leave the intent, or a quarantined attempt directory. Either releases the restore reservation once. A claim request failure quarantines the restored attempt at stage `restored` and sends no claim. | Restore access to the authority store, or start again: a new start draws a new nonce. If it persists, check the writer image volume's health; a record that does not read back means the volume lost or changed a write. Preserve the root and its `history/` records. |
| `seed_publish_claimed` | 409 | `authority seed-publish` found a writer holding the seed authority with no recovery base and no committed seed head. | Preserve the staging artifacts. Use the managed headless transfer to clear the claim at T, then rerun `authority seed-publish` at E+1. Never clear or replace the writer directly. |
| `seed_publish_base_present` | 409 | `authority seed-publish` found an authority with a recovery base (whether or not a successor writer claimed it) or a head, or one that is not an empty bootstrap target. | Preserve it. Use the ordinary restore or transfer path, not seed publication. A successor that claimed a base is not a stopped seed publication: do not transfer it to clear a claim. |
| `seed_publish_receipt_mismatch` | 409 | The head, its manifest or the staged publication receipt does not describe this seed's publication: another database than the seed's, a head past the seed's baseline, or a Published record or manifest that is malformed or beyond its size bound. | Preserve all artifacts and investigate the identity or receipt mismatch. Do not claim, replace the receipt or choose a newer listed set. |
| `authority_identity_mismatch` | 409 | The authority's installation ID, scope ID, lineage or writer profile differs from what `authority seed-publish` was given or seeded. | Verify the target and the staging inputs. Never reset the authority to make them match. |
| `reader_apply_invalid` | 409 | Strict enrollment identity/head fields are invalid, or the archive-target file is unreadable, oversized, invalid, digest-mismatched or bound to another authority prefix. | Correct the strict enrollment and exact target bytes against the trusted configuration before restarting. Do not disable strict enrollment to bypass validation. |
| `reader_memory_bindings_unsupported` | 409 | A reader with a strict `vlite.reader-enrollment/2` target configures a memory-bindings file through `--memory-bindings-file` or `VLITE_MEMORY_BINDINGS_FILE`. Configuration validation refuses before binding a listener, reading authority, or changing reader pins or slots. | Remove both the flag and variable before restarting the strict reader. Legacy readers and writers are unchanged; do not remove strict enrollment to bypass the refusal. |
| `reader_anchor_unavailable` | 409 | The tenant's writer apps are missing or not valid Container App resource IDs, so the reader app cannot be shown distinct. | Establish verified writer-app anchors before resolving the reader; do not assume the reader app is distinct. |
| `reader_approval_unavailable` | 503 | No controller approval of the retained reader inputs is available. | Keep the operation blocked until trusted controller approval for those inputs exists. |
| `reader_archive_unavailable` | 503 | The tenant's writer archive is unknown, so reader storage targets cannot be bound. | Establish the tenant's verified writer archive binding; do not substitute a target from the reader profile. |
| `reader_delivery_unapproved` | 409 | Declared secret-projection digests differ from the controller's approval. | Use the exact approved projections; obtain fresh controller approval for changed bytes. |
| `reader_identity_unanchored` | 409 | Writer identities are missing or invalid as user-assigned identities, so reader identity separation cannot be established. | Establish verified writer identity resource IDs and client IDs before checking reader separation; never assume distinctness. |
| `reader_materialization_conflict` | 409 | A well-formed recorded materialization binds the generation or operation differently. | Inspect the existing operation/generation binding. Do not overwrite or adopt the conflicting record for a retry. |
| `reader_materialization_invalid` | 503 | A recorded materialization is invalid. | Preserve the record and escalate coordination-state recovery; do not delete and recreate it to force a retry. |
| `reader_profile_invalid` | 400 | The reader profile fails schema, resource or delivery-layout validation. | Correct the reported profile error and obtain controller approval for changed retained inputs. |
| `identity_association_unproven` | 409 | The declared workload identity could not be verified in the management directory, or the management subject changed before dispatch. No app PUT was sent. A reader mapping refusal blocks before credential acquisition or a new claim. A later subject mismatch at reader dispatch settles the recorded step as failed (`cloud_action_failed`). | Check the retained resource and client IDs, directory, actuator and identity read access. A matching mapping does not prove assignment or workload permissions. |

Statuses and meanings come from `src/server/archive_admission.rs`,
`src/server/authority.rs`, `src/server/writer_authority/disposable.rs`,
`src/server/writer_authority/image.rs` (the capacity refusals),
`src/server/cloud_backup.rs`, `src/server/backup_policy.rs` (the collection,
drill and restore refusals, and `Runtime::open_attempt`, its status from
`writer_authority.rs::refusal_status`),
`src/server/tenant_provisioning/seed/bootstrap.rs` (the seed-publish
refusals, using `tenant_provisioning.rs::conflict`),
`src/server/reader_apply/strict.rs` (using
`follower.rs::error`), `src/server/tenant_provisioning/reader_inputs.rs`
(using `tenant_provisioning.rs::conflict`) and
`src/server/tenant_provisioning/arm.rs` (the identity association
refusal), with the
[S2 interface](projects/feature-aca-ha/design-tenant-provisioning/dd009-s2-interface.md),
[S3 admission](projects/feature-aca-ha/design-tenant-provisioning/dd009-s3-admission.md)
and [S4 strict-reader](projects/feature-aca-ha/design-tenant-provisioning/dd009-s4-strict-reader.md)
slice records. A log event or field alone is not an HTTP error code.

## What is not provided

- Qualified (GATE-005) automatic failover, or an ACA-qualified,
  deployment-orchestrated completed fenced handoff; `failover execute` itself
  only prepares the transfer.
- Multi-writer operation or additional write capacity.
- Cross-region failover or geo-failing the authority.
- Power-loss-qualified Azure Files or production availability/durability SLOs.
- ACA gateway load and staleness measurements, or a completed ACA run of the
  Blob fencing measurement.
- Query routing of writes to readers, position tokens or read-your-writes overrides.
- Production qualification of the
  [offline compaction handoff](#offline-compaction-with-an-authority-handoff-test-only-unqualified).
  Standalone maintenance does not fence ARM mutations. ACA ignored
  `If-None-Match: *` and overwrote an existing resource, so neither a GET
  before the PUT, tags nor elapsed time can fence a stale actuator.
- Automatic managed tenant provisioning, reader fleets, retirement or
  migration on ACA: neither a recorded intent nor an isolated create
  proves safe activation (see
  [managed tenant deployments](#managed-tenant-deployments-local-intent-only-not-aca-qualified)).
- Qualified secret projection. When the HA template sets the four
  non-secret `VLITE_HA_PROJECTION_*` env vars, writer and reader `/ready`
  include a value-free `secret_projection` digest of the role's planned
  `/run/vlite` files. The public, unauthenticated gateway `/ready` deliberately
  omits this secret fingerprint. If a planned file is missing or an extra file
  is present on a backend, `/ready` returns 503.
  `deploy/azure-container-apps/ha/secret-projection.ps1` checks one report
  against the materialization plan offline. Nothing collects proof from every
  replica, so this is not qualification evidence. A disposable one-replica
  probe confirmed that ACA secret-volume files matched the UTF-8 bytes of
  synthetic ASCII and multibyte values; this does not prove VLite runtime
  projections or production qualification.
