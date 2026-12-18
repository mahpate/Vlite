# HA reader-apply measurement protocol (ITEM-001, ITEM-002, ITEM-003)

This is the exported-segment first cut of MEAS-001/002/007, **not an HA
qualification or a benchmark campaign**. It uses existing engine APIs only.
It does not implement a continuously serving reader, an archive consumer,
fencing or a gateway. The ITEM-001 `--smoke` mode does not prototype the reader
strategies; only the ITEM-002 `--measure` mode does, as local harness
prototypes rather than runtime reader implementations. It chooses
no strategy, staleness bound, enrollment limit or production capacity ceiling.
GATE-001 and GATE-002 remain open. The ITEM-001 text below describes the
`--smoke` mode; ITEM-002 added a separate `--measure` mode that prototypes
the three strategies on local synthetic fixtures (see
[ITEM-002 local strategy measurements](#item-002-local-strategy-measurements)).
The owner confirmed incremental apply with baseline-plus-tail recovery. A
separate `--resource-evidence` mode adds a bounded local resource probe for
those paths and compaction; it does not rerun ITEM-002's strategy cells.
ITEM-003 still needs qualified MEAS-007 evidence; runtime refusal will be wired
into the later reader enrollment path (see the HA PRD ITEM-003 blocker note).

## Reproduce the bounded smoke

From the repository root in PowerShell:

```powershell
cargo test --locked --features json --example ha-reader-apply --test replica
cargo run --quiet --locked --features json --example ha-reader-apply -- --smoke
```

The second command prints one JSON document. Redirect stdout to a new artifact
path outside the repository to retain observations. Build diagnostics go to
stderr. The harness accepts exactly one argument, `--smoke`, `--measure`, or
`--resource-evidence`, and rejects anything else. It takes no database, endpoint,
credential or production input. It creates fresh temporary files on the local
temporary filesystem and removes them on success or error. Run from this
checkout so the reported Git revision/dirty flag identifies the harness source.
Record the command and retain that source revision/diff alongside the output.
The reported `rustc` is the compiler on PATH at execution time; reproduce using
the same build toolchain. A dirty-source capture is not a released-build result.

Two deterministic fixtures contain 8 and 32 baseline records, 8 dimensions,
64-byte payloads, and three rounds of update/delete/insert (three independently
acknowledged Full-durability commits per round). The source is an unencrypted,
single-file V5 log with one collection, no timestamp anchors, no graph, memory
bindings, admin state or ANN snapshot sidecars. Vectors use the modular formula
in `vector`; HNSW uses m=4, construction ef=16, seed=42, squared L2, no
quantization. A ready-only ANN query uses k=1, ef=64, and must match the exact
answer. This tiny query check is not a recall study.

The fixture sizes are correctness probes, not a scaling curve. No concurrent
load, repetitions for statistical significance, timing thresholds, warmup
policy or cold-cache control is provided. Debug and release numbers must not be
compared. Host contention, filesystem, hardware and OS caches affect all times.
No Azure resources, network operations or production copies are used.

## Procedure and boundaries

1. Ingest and close the synthetic source. Use `maintenance::backup` to publish a
   validated byte-identical baseline, then the same API to restore a follower
   copy. Open it through `ReplicaFollower`. Record each inclusive operation.
2. Update ID 0, timestamp its successful return with a monotonic local clock,
   then delete an existing ID and insert a new ID. Export a delta after the
   follower position with a 1 MiB frame target. The smoke asserts all three
   commits fit this segment; the engine target is not a hard encoded-size cap.
3. Save the `VLSEG001` file, load/verify it, and apply it to the follower.
   Verify all fixture IDs, vectors, payloads, metadata, revisions and counts,
   as well as lineage, applied sequence and zero observed lag. Record the time
   from the oldest acknowledgement to this verified exact-read visibility.
4. Drop the follower, open the same file with `Database::open_read_only`, build
   HNSW explicitly, and check a ready-only query. Record reopen and index-build
   durations separately, and the inclusive oldest-ack-to-detached-index-ready
   interval. Drop this handle and reopen `ReplicaFollower`; verify the data and
   applied position again before the next delta.
5. Outside the acknowledgement intervals, refuse duplicate, gap and foreign
   lineage applies; reject corrupt and truncated serialized files at the
   decoder. Verify rejected operations leave the follower file unchanged.
   Resume from the reopened position in the next round.
6. Sample file lengths; retain the baseline and all deltas through the case.
   Verify empty-tail apply is a no-op, close the source and follower, check
   byte-for-byte log equality, and independently verify the follower file.

All durations are raw monotonic nanoseconds, not distributions or promises.
Failed verification exits nonzero; no success JSON is printed on a case failure.

| Output | Includes / excludes |
|---|---|
| `baseline.backup_inclusive_ns`, `restore_backup_inclusive_ns` | Existing backup API: validation, staging, sync, publication and inspection. Not an isolated copy or Blob baseline-download measurement. Windows directory-entry power-loss qualification is not implied. |
| `baseline.follower_open_ns`, `follower_reopen_ns` | Follower open/full replay/residency work. Not apply, transport, or index building. |
| `export_ns` | `Database::export_log`, including scanning/validation and segment construction. Not serialization or Blob upload. |
| `save_ns` | Serialization, local staged write, sync and rename via `LogSegment::save`. Not network or a durable archive head commit. |
| `load_verify_ns` | Local read, parse and SHA-256 verification. Not apply. |
| `apply_inclusive_ns` | Append, fsync and full database replay as one engine operation. **Do not add separately estimated fsync/replay costs.** `apply_fsync_ns` and `apply_replay_ns` are null (UNMEASURED). |
| `read_only_reopen_ns`, `detached_index_build_ns` | Separately reopened read-only database and explicit in-memory HNSW build. The follower has no mutable database view, so this is not an in-place follower rebuild or an implemented runtime reader strategy. |
| `oldest_ack_to_exact_visible_ns` | First successful write return through the remaining writes, export, local shipping, apply and exhaustive data verification. Not commit-start-to-visible age, per-record staleness or archive staleness. |
| `oldest_ack_to_detached_index_ready_ns` | The preceding interval plus dropping the follower, separate read-only reopen, index build and exact/ready-query check. Includes harness work; **overlaps** the previous interval and operation timings. Not additive or a serving SLO. |
| `frame_bytes`, `serialized_segment_bytes` | Raw frames versus actual serialized segment file length (including envelope, header and digest). |
| `files.retained_staging_bytes` | Baseline plus all saved delta file lengths. Excludes the source and active follower. |
| `files.sampled_total_bytes` | Source + follower + retained staging, cross-checked against the case directory. Logical lengths sampled after each round, **not a high-water mark**, allocated disk blocks, memory use, transient `.part` files, compaction headroom or ACA capacity. The source is a test-only colocation cost. |

`ReplicaFollower` replays on apply and drops its in-memory indexes, but exposes
only `&Database`. This experiment deliberately avoids `promote` or engine changes
to obtain a mutable index-building handle. It observes index construction on
the identical local state after a separate read-only reopen. It does not measure
index loss on an indexed continuously serving follower. Reopening also resets
the follower's last-observed primary head to its applied sequence; the smoke
reaches the exported head before each reopen and makes no live lag claim.

## Concrete gates before extending these observations

Status refreshed on 2026-11-19 against the HA PRD
(`docs/projects/feature-aca-ha/feature-aca-ha.prd.md`). Delivered prerequisites
are not measurements; every row still marked UNMEASURED has no qualifying result.

| Measurement / dependency | Status and required evidence |
|---|---|
| MEAS-001 separate fsync/replay costs | **UNMEASURED**. Requires individually instrumented engine phases; this slice measures only inclusive apply. |
| MEAS-001 strategy comparison (a)/(b)/(c) | **Measured locally by ITEM-002** on synthetic fixtures only (see below). Representative workloads and ACA qualification remain UNMEASURED. Detached index-build time is not evidence that any strategy is qualified. |
| MEAS-002 Blob upload/verified-head latency | **UNMEASURED**. Prerequisites are delivered in code: EPIC-PITR-001 baseline-first archive with progress reporting, Q-1..Q-6 accepted (including the in-process archiver for memory-bound tenants, Q-5), the runtime HA archive (ITEM-038) and authority-bound reader follow (ITEM-039). No harness mode measures this latency yet. Local segment save is not a substitute. |
| MEAS-002 ACA staleness distribution | **UNMEASURED**. The archive, authority-bound follow, startup restore (ITEM-040) and writer archive wiring (ITEM-041) exist and are tested locally over Azurite only. Still requires a measurement mode (the ACA harness accepts only MEAS-007), polling/scheduling and representative load on the intended platform, with source-commit and visible-position correlation. No p50/p99 or staleness bound is derived from these three samples. ITEM-002 recorded a local single-process ack-to-exact-visible distribution for strategy (b) only, and the Azurite TEST-006 visibility time is set by that test's archive interval; neither is an ACA staleness distribution. |
| MEAS-007 local/ACA capacity | **Local sampled file-length high-water marks and compaction measured by ITEM-002.** ACA development-fixture jobs at 0.5/1/2 vCPU (`meas007c`, recorded under ITEM-033) completed apply, baseline-plus-tail and compaction; they are observations, not qualification. Otherwise **UNMEASURED**. Requires baseline download/staging lifetime, allocated-space peaks, compaction scratch, process/index memory, effective vCPU entitlement (the container's cgroup quota does not reflect the requested vCPU) and workload-size qualification; do not infer a ceiling from smoke sizes. |
| Archive continuity and fencing | **Delivered in code; UNMEASURED.** The writer authority carries a fenced epoch, the archive head advances only by epoch-bound CAS, every archive commit re-verifies the epoch, and retention never deletes the head or base set (ITEM-038/039). These are tested locally over Azurite only. Fencing overhead and zombie window (MEAS-006) and Blob fault outcomes and loss window (MEAS-003) have no measured result. Q-1..Q-6 are accepted, and GATE-001 is a code-implementation go only. |

ITEM-001 delivers this protocol and repeatable first-cut harness only. An
owner-approved future qualification must record the exact source, host and
filesystem, durability/format/index settings, workload and concurrency, every
cost boundary, raw results and correctness evidence. Only that later evidence
can support ITEM-002's strategy decision or ITEM-003's capacity/refusal work.

## ITEM-003 bounded local resource probe

Run this separately from `--measure`; it does not execute or duplicate any
ITEM-002 strategy-comparison cells:

```bash
cargo run --quiet --locked --release --features json --example ha-reader-apply -- --resource-evidence > <artifact.json>
```

The mode is Linux-only and fails if allocated-block or `/proc` telemetry is
unavailable. It uses the existing fixture, apply/reseed, full
HNSW rebuild and compaction helpers. Its selected **development inputs** are a
110,000-record, 64-dimensional baseline and a 300-mutation tail, with 64-byte
payloads, Full durability, and the existing deterministic synthetic vectors.
These are not qualified limits or a representative tenant workload.

An operator may select other inputs with `VLITE_RESOURCE_RECORDS` (at most
2,000,000), `VLITE_RESOURCE_DELTA` (at most 100,000) and
`VLITE_RESOURCE_DIMENSIONS` (at most 1,024). Each must be a plain decimal; the
delta must leave room for its deletions (`2 * (delta / 3) + 2 <= records`), and
records times dimensions must not exceed 32,000,000 vector values. Any invalid
value fails before work starts. The report names each input's source, and any
override marks the profile as operator-selected rather than the development
profile. These bounds keep the probe safe to run; they are not capacity claims.
If a read-only container mount cannot resolve the checkout's Git metadata, pass
both `VLITE_RESOURCE_SOURCE_REVISION` (full commit ID) and
`VLITE_RESOURCE_SOURCE_DIRTY_PATHS` (raw `git status --porcelain` output) from
the host; supplying only one fails, and the report names the provenance source.
Optionally set `VLITE_RESOURCE_HOST_NOTE` to describe the host (for example,
the container image and VM); otherwise the report records an unrecorded host.

For baseline-plus-tail apply, fresh baseline-plus-tail recovery, and
compaction, a sampler records allocated blocks (512-byte units) and sampled
process RSS every 10 ms. Each phase reports its sample count, maximum observed
sample gap, and maximum scan duration; peaks between samples may be missed.
The output also records Linux `VmHWM`, the process-wide RSS high-water since
process start (KiB precision; includes harness/model and ANN memory), and the
container CPU/memory limits the kernel exposes: cgroup v2 `memory.max` and
`cpu.max`, or else cgroup v1 `memory.limit_in_bytes` and the CFS quota/period
(v1 values of 2^62 or more mean unlimited). `limits_status` is `finite` only
when both a memory limit and a CPU quota are present; otherwise it is
`incomplete`, the raw text is kept, the report lists the missing limit as
unqualified, and no requested platform tier is substituted. No telemetry
failure is converted to zero. The probe verifies reader data/position/ANN
results and compaction output before printing JSON.

The resource report uses `schema_version` 2. It adds two kinds of CPU
observation. Each measured phase's `telemetry.cpu` records:

- the raw delta of every `cpu.stat` counter (cgroup v2 preferred, else v1
  `cpuacct`/`cpu`), computed only when the same file was read before and after
  the phase;
- `mean_cgroup_cores_used` (the `usage_usec` delta divided by wall time);
- `cgroup_throttled_period_fraction`, computed only when the `nr_periods` delta
  is positive, so it is null without a CFS quota;
- the process's own `/proc/self/stat` CPU time at clock-tick resolution, using
  the tick rate from `getconf CLK_TCK`. This time includes the resource sampler
  thread.

A missing counter, an unreadable file or a decreasing counter (a reset) stays
null and is never converted to zero.

`source.effective_cpu_signals` records:

- the affinity CPU list and count;
- the online CPU list and count;
- Rust's `available_parallelism`;
- the process's `/proc/self/cgroup` line, and whether its cgroup v2 path is the
  root;
- cgroup v2 `cpu.weight` or v1 `cpu.shares`.

These are kernel observations that label the run. They do not attest the
effective vCPU allocation, and the ACA report keeps that allocation
unqualified. The cgroup counters cover every process in the cgroup mounted at
`/sys/fs/cgroup`. When `cgroup_v2_path_is_root` is false, that cgroup may be an
ancestor that also counts unrelated work. A local WSL run on a busy host showed
about 13–14 cgroup cores against 1–2 probe cores. Compare the process figures
against the cgroup figures before drawing any conclusion.

When both `CONTAINER_APP_JOB_NAME` and `CONTAINER_APP_JOB_EXECUTION_NAME` are
set (Azure Container Apps injects them into job replicas), the report labels the
platform `azure_container_apps_job` and its scope becomes
`ACA_JOB_RESOURCE_MEASUREMENT_EVIDENCE_NOT_SERVING_QUALIFICATION`. That label
comes from the environment and is not an attestation. Otherwise the scope is
`LOCAL_LINUX_RESOURCE_DEVELOPMENT_EVIDENCE_NOT_ACA_QUALIFICATION`.

Local runs are Linux/container development observations only. They do not
qualify ACA ephemeral storage or CPU tiers. Neither local nor ACA job runs
qualify tenant workloads, concurrency, serving load, restart behaviour or a
capacity ceiling; they also do not isolate reader memory from harness/model
memory or show ANN readiness during an apply. Preserve the JSON output outside
the repository with its source revision and dirty-path record. ITEM-003 remains
Blocked, GATE-002 remains open, and no enrollment refusal is implemented.

## ITEM-002 local strategy measurements

**Scope: SYNTHETIC_LOCAL_MEASUREMENT_NOT_ACA_SLO.** These numbers come from local
files on one shared developer host, using synthetic fixtures. They involve no Azure,
network, Blob or production data. They do not qualify any strategy for ACA,
and they set no staleness SLO or capacity ceiling. GATE-002 remains open.

### Command and source

```powershell
cargo run --quiet --release --locked --features json --example ha-reader-apply -- --measure > <path outside the repo>.json
```

- Artifact (outside the repo): `C:\Users\mahpate\.copilot\session-state\53d6b337-fd4c-4687-94a7-8e2a27d67b53\files\ha-item002-measure-20261117T051850Z.json`.
  Progress was written to stderr in `...051850Z.json.stderr.log`. Total harness elapsed time was 266.7 s.
- Source revision: `607f9b22590e55a72bc95933776a0411c842f438` (package 0.7.8).
  `working_tree_dirty=true`. The only dirty paths were the owner's three
  uncommitted `deploy/azure-container-apps/{README.md,deploy.ps1,test.ps1}` edits.
  The harness sources were clean at that revision.
- Host: Windows, x86_64, 16 logical CPUs, `rustc 1.99.1 (58cf8f9c3 2026-10-13)`,
  release profile. The temporary files were on `Q:\Temp`. The host was shared:
  other sessions and builds may have run concurrently, and the OS cache was warm and
  uncontrolled. No cold-cache claim is made.
- An earlier run at revision `3cc29131` exited nonzero partway through the
  100,000-record cells. The ANN verification query (ef_search 128) missed the exact
  top-1. No numbers from that run are used. `607f9b22` raised only the
  verification `query_ef` to 512. The HNSW build parameters did not change.

### Parameters

| Parameter | Value |
|---|---|
| Fixture | splitmix64 vectors in [0,1), 64 dimensions, 64-byte payload, one collection, V5 single-file, unencrypted |
| Baseline ingest | `write_batch` of 1,000 records per commit, Full durability |
| Sizes × deltas | {1,000, 10,000, 100,000} records × {100, 1,000} mutations |
| Delta mix | for k = i/3: update ID 2k, delete ID 2k+1, insert ID records+k. One Full-durability commit each, so a delta of 100 is 100 commits |
| HNSW | m 16, ef_construction 64, seed 42, squared L2, no quantization. Verification query k 1, ef 512 |
| Repetitions | 5 per cell. Strategy order rotated per rep: (a,b,c), (b,c,a), (c,a,b), ... |
| Segment cap | 256 MiB per `export_log` |
| MEAS-002 | 10,000-record baseline, 200 commits/s target, Full durability, 15 s per ship interval, intervals 250 ms and 1,000 ms |

The 100,000-record top size was kept because the whole run took 266.7 s, within
the roughly 15-minute budget.

### What each strategy times

- **(a) snapshot refresh.** The steps are:
  1. Source-side `maintenance::backup`.
  2. Reader-side copy, using `maintenance::backup` from the shipped snapshot.
  3. Ship cleanup.
  4. `Database::open_read_only`.
  5. `build_hnsw`.
  6. Swap: drop the old handle and delete the old file.

  `refresh_inclusive` covers all of these and excludes harness verification and
  byte sampling. Because `backup` takes an exclusive lock, the source writer is
  closed for the source backup. A live-writer baseline path is UNMEASURED.
- **(b) incremental apply.** `exact_visible_inclusive` covers `export_log` after
  the follower position, `LogSegment::save`, load/verify,
  `ReplicaFollower::apply` and segment cleanup. `index_ready_inclusive` adds the
  follower drop, a detached `open_read_only` and a **full** `build_hnsw`.
  `ReplicaFollower` drops in-memory indexes on apply and exposes only
  `&Database`, so **in-place incremental index maintenance is UNAVAILABLE** today.
  The follower is closed while the index is rebuilt.
- **(c) baseline replacement.** The steps are:
  1. Copy the latest baseline.
  2. Run `export_log` for the tail since that baseline, then `save`.
  3. `ReplicaFollower::open`, load/verify and `apply`.
  4. Cleanup and follower drop.
  5. `open_read_only` and `build_hnsw`.
  6. Swap.

  The tail length equals the delta, which is the mutation count since the baseline.
- **Restore stand-in (deviation).** `maintenance::restore` assigns a new lineage,
  and the follower in (c) would refuse the tail. The harness therefore uses
  `maintenance::backup`, which is byte-identical and keeps lineage, for the
  reader-side restore in (a) and (c).
- **Verification.** Every rep checks the reader against an in-memory model: ids,
  vectors, payloads, lineage and head sequence. It also checks that the approximate
  top-1 for the updated record equals the exact top-1. Any failure exits nonzero.
  This run verified every rep.
- **fsync and replay.** These run inside the single `apply` call, so
  `apply_fsync`/`apply_replay` are null (UNMEASURED).

### MEAS-001 results (ms, median with min–max over 5 reps; converted from raw ns in the artifact)

| Records | Delta | (a) refresh_inclusive | (a) build_hnsw | (b) exact_visible_inclusive | (b) apply_inclusive | (b) index_ready_inclusive | (c) refresh_inclusive | (c) apply_inclusive |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1,000 | 100 | 344.8 (335.4–357.2) | 328.4 (321.4–343.9) | 4.5 (4.3–11.2) | 2.1 (1.9–8.5) | 340.7 (323.7–345.2) | 334.5 (315.7–352.2) | 2.0 (1.9–2.1) |
| 1,000 | 1,000 | 367.8 (338.5–398.2) | 338.0 (305.8–364.9) | 12.9 (12.4–13.7) | 5.8 (5.6–6.5) | 350.2 (340.1–365.5) | 357.5 (343.3–367.2) | 6.0 (5.6–12.8) |
| 10,000 | 100 | 648.2 (622.2–673.3) | 569.8 (546.1–593.7) | 17.6 (16.6–19.2) | 11.4 (11.1–11.9) | 588.6 (570.2–627.2) | 634.4 (619.4–648.3) | 11.1 (10.5–11.6) |
| 10,000 | 1,000 | 666.8 (631.9–688.9) | 571.7 (538.9–598.7) | 24.1 (23.5–25.3) | 14.3 (13.9–15.2) | 592.8 (579.1–656.0) | 650.6 (626.6–665.2) | 14.4 (14.2–14.7) |
| 100,000 | 100 | 5,979.1 (5,696.1–6,347.2) | 5,275.1 (4,971.2–5,624.1) | 145.4 (143.4–159.4) | 107.7 (106.0–110.2) | 5,390.9 (5,259.8–5,493.6) | 5,892.2 (5,678.7–6,013.9) | 103.4 (101.4–104.8) |
| 100,000 | 1,000 | 6,067.0 (5,873.0–6,132.2) | 5,342.6 (5,169.9–5,374.9) | 160.1 (152.0–167.6) | 116.7 (109.2–124.2) | 5,533.0 (5,412.4–5,630.6) | 5,878.5 (5,704.0–6,028.3) | 109.0 (107.2–113.3) |

At 100,000 records, the copy phases took the following time (median ms):

| Strategy | Phase | 100 delta | 1,000 delta |
|---|---|---:|---:|
| (a) | `source_backup` | 298.9 | 309.0 |
| (a) | `reader_restore` | 298.2 | 298.1 |
| (c) | `baseline_restore` | 308.3 | 304.9 |

Segment sizes were 26,756 serialized bytes for 100 commits and 265,556 for
1,000 commits.

Observations. The ratios are derived from the medians above.

- In every cell, the full `build_hnsw` takes most of the index-ready time for every
  strategy. At 100,000/100, (a) `build_hnsw` is 5,275.1 ms of a 5,979.1 ms
  `refresh_inclusive`, about 88% (derived).
- (b) exact-visible cost grows with database size even for a fixed delta: 4.5,
  17.6 and 145.4 ms at a delta of 100. It stays far below a full refresh. At
  100,000/100, 5,979.1 / 145.4 ≈ 41× (derived), for (a) refresh versus (b) exact
  visible.
- Index-ready times for (a), (b) and (c) are within about 11% of each other in
  each cell. At 100,000/100 they are 5,979.1, 5,390.9 and 5,892.2 ms. All three
  are dominated by the same full HNSW build.

### MEAS-002 local staleness, strategy (b) only

The latency is measured from the writer's `put` returning, captured under the
writer lock, to `ReplicaFollower::apply` returning, captured with a monotonic clock.
Everything runs in one process on the local filesystem. It **excludes Blob upload,
the durable archive head, ACA scheduling and network**. It is not an SLO, and it
measures exact-read visibility, not index readiness.

| Ship interval | Achieved commits/s | Commits | Ships | p50 ms | p90 ms | p99 ms | max ms | min ms | Per-ship apply_inclusive median (min–max) ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 250 ms | 199.86 | 3,001 | 61 | 152.3 | 252.1 | 272.7 | 287.3 | 16.8 | 16.5 (10.6–24.6) |
| 1,000 ms | 199.82 | 3,001 | 16 | 528.7 | 928.8 | 1,017.9 | 1,025.9 | 17.4 | 16.7 (11.1–23.3) |

The final follower state verified equal to the source after each interval. In
both runs, per-ship `apply_inclusive` rose over the 15 s window (raw series in the
artifact) while the follower database grew; the
cause was not isolated.

Staleness for (a) and (c) is **UNMEASURED**. No distribution and no modeled
bound is given. The refresh costs in MEAS-001 are per-refresh costs, not
per-commit staleness.

**Erratum (post-review).** An earlier version of this section, and the saved
artifact's `unmeasured.staleness_for_a_and_c` annotation, stated that the
staleness of (a)/(c) was at least the "refresh interval + refresh cost", as a
derived lower bound. That is incorrect as a per-commit bound. For example, a
commit just before a snapshot cutoff waits almost no interval time.

That annotation is superseded. The harness annotation now reads UNMEASURED
without a bound. The artifact is preserved unchanged (SHA-256
`C285130DF3B807D5559E002C0BEAABA3BA5F217735D984816EF8FB63A6CE9D04`), and its
measured values remain valid.

### MEAS-007 local sampled bytes

These are logical file lengths sampled at phase boundaries. They are not allocated
blocks, RSS or transient staging between samples. The reader directory and the
ship (snapshot) directory are sampled separately. Source bytes are a test
colocation cost and are excluded. All 5 reps gave identical byte values.

| Records | Delta | Reader file bytes | (a) reader peak (ratio) | (a) ship peak | (b) reader peak (ratio) | (c) reader peak (ratio) |
|---:|---:|---:|---:|---:|---:|---:|
| 1,000 | 100 | 362,724 | 698,808 (1.927) | 362,724 | 389,480 (1.074) | 725,564 (2.000) |
| 1,000 | 1,000 | 601,524 | 937,608 (1.559) | 601,524 | 867,080 (1.441) | 1,203,164 (2.000) |
| 10,000 | 100 | 3,387,192 | 6,747,744 (1.992) | 3,387,192 | 3,413,948 (1.008) | 6,774,500 (2.000) |
| 10,000 | 1,000 | 3,625,992 | 6,986,544 (1.927) | 3,625,992 | 3,891,548 (1.073) | 7,252,100 (2.000) |
| 100,000 | 100 | 33,631,872 | 67,237,104 (1.999) | 33,631,872 | 33,658,628 (1.001) | 67,263,860 (2.000) |
| 100,000 | 1,000 | 33,870,672 | 67,475,904 (1.992) | 33,870,672 | 34,136,228 (1.008) | 67,741,460 (2.000) |

The ratio is the derived reader peak divided by the reader file bytes.

- The (a) reader peak occurs at `reader_restore`, when the old and new reader files
  coexist. At that phase the separately sampled ship snapshot is also present. For
  example, the 100,000/100 samples were reader 67,237,104 and ship 33,631,872.
  A colocated reader volume would therefore hold about 3× the reader file (derived).
- The (c) reader peak is the old reader plus the new baseline-plus-tail during
  `apply`.
- The (b) peak is the follower file plus the in-flight segment.

Compaction (`maintenance::compact` on the post-delta, reader-size database; one run per size, 1,000-mutation delta; peak from ~1 ms background polling):

| Records | Input bytes | Output bytes | Sampled peak bytes | Peak ÷ input (derived) | compact ms |
|---:|---:|---:|---:|---:|---:|
| 1,000 | 601,524 | 389,116 | 990,640 | 1.647 | 16.4 |
| 10,000 | 3,625,992 | 3,890,116 | 7,516,108 | 2.073 | 106.3 |
| 100,000 | 33,870,672 | 38,900,116 | 72,770,788 | 2.148 | 1,077.2 |

Output records were verified equal to the input. At 10,000 and 100,000 records the
compacted file is **larger** than its input. The harness does not investigate the
cause and records it as observed.

### Still UNMEASURED or unavailable after ITEM-002

- Blob upload latency and the durable or verified archive head. `ObjectStore` is
  server-internal, and no network or Blob use was authorized.
- The ACA staleness distribution. The ACA capacity, vCPU and storage tiers.
- Separate fsync and replay time inside `apply`. This would require engine
  instrumentation.
- Process peak memory. No existing dependency exposes it.
- In-place incremental HNSW maintenance on a follower. This is unavailable in the
  engine today.
- A live-writer (online) baseline. The (a) source backup required the writer to be
  closed.
- Allocated-block disk usage and staging between samples. Cold-cache behaviour.
  Representative (non-synthetic) workloads. Sizes above 100,000 records.
- The ITEM-003 capacity ceiling and enrollment refusal.

## ITEM-003 follower apply phases (MEAS-001 fsync/replay split)

**Scope: SYNTHETIC_LOCAL_MEASUREMENT_NOT_ACA_SLO, `qualified=false`.** One local
run of an opt-in, ignored lib test on a shared WSL2 host with synthetic fixtures.
It used no Azure, network, Blob or production data. It qualifies no strategy for
ACA and sets no staleness SLO or capacity ceiling. GATE-002 remains open. The
ITEM-002 text above, including its UNMEASURED fsync/replay entries, is left as the
historical record of that run.

### Command, source and host

```bash
# Ubuntu-24.04 (WSL2), fresh target directory, 4 build jobs
VLITE_MEAS001_APPLY_PHASES=1 CARGO_TARGET_DIR=/root/ha-apply-phases-5fdcab93-item003-target \
  cargo test --locked --release -j 4 --lib replica::apply_phases::meas001_apply_phase_probe \
  -- --exact --ignored --nocapture
```

- Source: base `5fdcab9382dce859be989ed391e9fd4b383d283c` plus the ITEM-003
  change. That change adds `src/replica/apply_phases.rs`, its `#[cfg(test)]`
  module declaration in `src/replica.rs`, and two `#[cfg(test)]` hook guards in
  `src/lib.rs`. The run used that tree before commit; only this report section
  was added afterwards.
- Test binary: `/root/ha-apply-phases-5fdcab93-item003-target/release/deps/vlite-3254dad8a4c3744f`,
  30,934,552 bytes, SHA-256
  `cc3b24619af33bc17cfb03aab73743608d8b4efe58c9411228ddd0d109d76030`.
- Run: 2026-12-18 07:38:32Z to 07:40:57Z (including a 2 min 01 s release build).
  The test itself took 23.25 s. Load average at start was 2.22.
- Host: WSL2 Ubuntu-24.04, x86_64, Intel Xeon Platinum 8370C, 16 logical CPUs,
  31 GiB RAM, `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, release profile,
  `debug_assertions=false`. Fixture files were in `tempfile` under `/tmp` (ext4 on
  the WSL virtual disk). The host was shared, and the page cache was warm and
  uncontrolled.

### What is timed

- `sync_all_ns` is the `sync_all` inside `Database::replica_append`, after the
  segment bytes are written.
- `reload_with_ns` is the `format::reload_with` inside `Database::replica_reload`:
  the full-file replay, which re-reads the header and decrypts and replays every
  frame. It excludes the seek before it and the lineage/sequence checks after it.
- `inclusive_apply_ns` is the whole `ReplicaFollower::apply` or `apply_owned`
  call. Both run the real engine path; the probe does not reimplement either.
- The residual is derived as inclusive − sync − reload. It is not measured. It
  covers admission and header checks, the `write_all`, dropping the old in-memory
  state (before the replay for `apply_owned`, at install for `apply`), and install.

The hooks are thread-local guards compiled only under `cfg(test)`. They record
only while the probe thread has armed them, and an unarmed hook takes no
timestamp. Non-test builds contain no hook code. Two non-ignored unit tests
check that:

- each appended segment records exactly one sync and one replay through both
  entry points, including one rejected during replay, whose rollback-truncate sync
  is not counted;
- empty, replayed, gapped, foreign-lineage and wrong-header segments record no
  sample, and no measurement carries samples from an earlier apply.

### Fixture

| Parameter | Value |
|---|---|
| Format | V5 single file, **encrypted** (`CreateOptions::encryption`, fixed test key, not printed), one collection |
| Records | splitmix64 vectors in [0,1), 64 dimensions, 64-byte payload (the ITEM-002 generators). Baseline `write_batch` of 1,000 records per commit, Full durability |
| Baseline | the primary's first `export_log(0)` segment, bootstrapped with `ReplicaFollower::create`. Every sample uses a fresh copy of the same baseline, written and `sync_all`ed before `ReplicaFollower::open` |
| Tail | 1,000 single-mutation Full commits. For k = i/3: update ID 2k, delete ID 2k+1, insert ID records+k (334 updates, 333 deletes, 333 inserts), shipped as one `export_log` segment |
| Sizes | 1,000, 10,000 and 100,000 baseline records |
| Repetitions | 5 per size. `apply` then `apply_owned` on even reps, reversed on odd reps |
| HNSW | after the reps, one full `build_hnsw` (m 16, ef_construction 64, seed 42) on the last follower, reopened and promoted. Queries use k 1, ef 512 |

### Results (ms, median with min–max over 5 reps; converted from raw ns below)

| Records | Variant | inclusive apply | `sync_all` | `reload_with` | residual (derived) |
|---:|---|---:|---:|---:|---:|
| 1,000 | `apply` | 6.2 (6.0–7.2) | 2.1 (2.0–2.6) | 3.7 (3.5–4.1) | 0.4 (0.4–0.5) |
| 1,000 | `apply_owned` | 6.5 (6.2–6.8) | 2.4 (2.0–2.7) | 3.7 (3.6–3.8) | 0.5 (0.4–0.5) |
| 10,000 | `apply` | 18.9 (17.7–21.3) | 2.4 (2.4–2.7) | 13.8 (13.1–16.7) | 2.4 (1.9–2.7) |
| 10,000 | `apply_owned` | 18.0 (17.1–18.3) | 2.6 (2.3–2.6) | 13.4 (12.9–13.5) | 2.1 (1.9–2.4) |
| 100,000 | `apply` | 151.2 (144.2–167.0) | 2.6 (2.5–3.0) | 128.6 (123.4–139.1) | 19.0 (18.2–24.9) |
| 100,000 | `apply_owned` | 143.4 (140.9–145.3) | 2.7 (2.5–2.8) | 115.5 (113.4–116.1) | 25.1 (24.6–26.6) |

| Records | Baseline bytes | Tail frame bytes | Final bytes | Baseline → final sequence | Live records | Full `build_hnsw` ms (one run) | Query IDs |
|---:|---:|---:|---:|---:|---:|---:|---|
| 1,000 | 336,176 | 293,440 | 629,616 | 1 → 1,001 | 1,000 | 1,087.3 | 0, 833, 1,332 |
| 10,000 | 3,360,896 | 293,440 | 3,654,336 | 10 → 1,010 | 10,000 | 1,702.1 | 0, 5,333, 10,332 |
| 100,000 | 33,608,096 | 293,440 | 33,901,536 | 100 → 1,100 | 100,000 | 8,114.8 | 0, 50,333, 100,332 |

Observed in this run, without causal claims:

- `sync_all` of the same 293,440-byte append stayed at about 2–3 ms at every size.
- `reload_with` grew with file size. Its median was about 73–74% of the median
  inclusive apply at 10,000 records and 80–85% at 100,000 records.
- The full HNSW rebuild was 54–57× the median inclusive apply at 100,000 records.

These figures are not comparable to the ITEM-002 table: that run was unencrypted
on Windows and timed different intervals.

### Verification

Every sample passed these checks before the JSON was printed:

- `ReplicaStatus` lineage, applied sequence and primary head matched, with lag 0.
- The live count matched the in-memory model, and every model ID's vector and
  payload matched. Together these mean no deleted ID was present.
- After close, the follower file was byte-for-byte the baseline followed by the
  tail frames.
- The same status and content checks passed again after reopen.

After each rebuild, each query ID's exact top-1 was itself, and the
`search_approximate_ready` top-1 equalled the exact result. The query IDs were
an updated, an untouched and an inserted ID.

### Raw output

```text
MEAS001_APPLY_PHASES {"arch":"x86_64","debug_assertions":false,"fixture":"encrypted V5 single-file disk follower; ITEM-002 splitmix64 vectors, 64 dims, 64-byte payload; baseline write_batch 1,000/commit, Full durability; tail of single-mutation Full commits cycling update/delete/insert","hnsw":{"ef_construction":64,"m":16,"query_ef":512,"seed":42},"measurement":"MEAS-001 ITEM-003 follower apply phases","os":"linux","qualified":false,"reps":5,"results":[{"baseline_bytes":336176,"baseline_records":1000,"baseline_sequence":1,"final_bytes":629616,"final_sequence":1001,"hnsw_query_ids":[0,833,1332],"hnsw_rebuild_ns":1087263649,"live_records":1000,"samples":[{"inclusive_apply_ns":7214607,"reload_with_ns":4079704,"rep":0,"sync_all_ns":2593703,"variant":"apply"},{"inclusive_apply_ns":6846807,"reload_with_ns":3753804,"rep":0,"sync_all_ns":2576002,"variant":"apply_owned"},{"inclusive_apply_ns":6820907,"reload_with_ns":3674104,"rep":1,"sync_all_ns":2698902,"variant":"apply_owned"},{"inclusive_apply_ns":6309806,"reload_with_ns":3663203,"rep":1,"sync_all_ns":2231203,"variant":"apply"},{"inclusive_apply_ns":5960706,"reload_with_ns":3473504,"rep":2,"sync_all_ns":2062002,"variant":"apply"},{"inclusive_apply_ns":6179906,"reload_with_ns":3696803,"rep":2,"sync_all_ns":2038601,"variant":"apply_owned"},{"inclusive_apply_ns":6485906,"reload_with_ns":3676904,"rep":3,"sync_all_ns":2352202,"variant":"apply_owned"},{"inclusive_apply_ns":6221406,"reload_with_ns":3672404,"rep":3,"sync_all_ns":2141502,"variant":"apply"},{"inclusive_apply_ns":5982305,"reload_with_ns":3496503,"rep":4,"sync_all_ns":2045302,"variant":"apply"},{"inclusive_apply_ns":6300106,"reload_with_ns":3560103,"rep":4,"sync_all_ns":2289602,"variant":"apply_owned"}],"tail_commits":1000,"tail_deletes":333,"tail_frame_bytes":293440,"tail_inserts":333,"tail_updates":334},{"baseline_bytes":3360896,"baseline_records":10000,"baseline_sequence":10,"final_bytes":3654336,"final_sequence":1010,"hnsw_query_ids":[0,5333,10332],"hnsw_rebuild_ns":1702148457,"live_records":10000,"samples":[{"inclusive_apply_ns":21071720,"reload_with_ns":16661816,"rep":0,"sync_all_ns":2544902,"variant":"apply"},{"inclusive_apply_ns":18042917,"reload_with_ns":13376412,"rep":0,"sync_all_ns":2550603,"variant":"apply_owned"},{"inclusive_apply_ns":18209118,"reload_with_ns":13466913,"rep":1,"sync_all_ns":2637003,"variant":"apply_owned"},{"inclusive_apply_ns":21349621,"reload_with_ns":16199015,"rep":1,"sync_all_ns":2686903,"variant":"apply"},{"inclusive_apply_ns":18915318,"reload_with_ns":13831513,"rep":2,"sync_all_ns":2371003,"variant":"apply"},{"inclusive_apply_ns":18332617,"reload_with_ns":13378813,"rep":2,"sync_all_ns":2572202,"variant":"apply_owned"},{"inclusive_apply_ns":17853117,"reload_with_ns":13284813,"rep":3,"sync_all_ns":2474003,"variant":"apply_owned"},{"inclusive_apply_ns":18462717,"reload_with_ns":13586513,"rep":3,"sync_all_ns":2436502,"variant":"apply"},{"inclusive_apply_ns":17704417,"reload_with_ns":13144312,"rep":4,"sync_all_ns":2357403,"variant":"apply"},{"inclusive_apply_ns":17121317,"reload_with_ns":12858512,"rep":4,"sync_all_ns":2339902,"variant":"apply_owned"}],"tail_commits":1000,"tail_deletes":333,"tail_frame_bytes":293440,"tail_inserts":333,"tail_updates":334},{"baseline_bytes":33608096,"baseline_records":100000,"baseline_sequence":100,"final_bytes":33901536,"final_sequence":1100,"hnsw_query_ids":[0,50333,100332],"hnsw_rebuild_ns":8114761114,"live_records":100000,"samples":[{"inclusive_apply_ns":167032063,"reload_with_ns":139080235,"rep":0,"sync_all_ns":3032303,"variant":"apply"},{"inclusive_apply_ns":145301942,"reload_with_ns":116141313,"rep":0,"sync_all_ns":2591503,"variant":"apply_owned"},{"inclusive_apply_ns":143356440,"reload_with_ns":115468812,"rep":1,"sync_all_ns":2740002,"variant":"apply_owned"},{"inclusive_apply_ns":155196651,"reload_with_ns":134164430,"rep":1,"sync_all_ns":2500203,"variant":"apply"},{"inclusive_apply_ns":144213241,"reload_with_ns":123350220,"rep":2,"sync_all_ns":2640702,"variant":"apply"},{"inclusive_apply_ns":143034739,"reload_with_ns":115655612,"rep":2,"sync_all_ns":2781503,"variant":"apply_owned"},{"inclusive_apply_ns":140864037,"reload_with_ns":113396611,"rep":3,"sync_all_ns":2516703,"variant":"apply_owned"},{"inclusive_apply_ns":146552543,"reload_with_ns":124701822,"rep":3,"sync_all_ns":2888203,"variant":"apply"},{"inclusive_apply_ns":151165347,"reload_with_ns":128604325,"rep":4,"sync_all_ns":2538703,"variant":"apply"},{"inclusive_apply_ns":143774540,"reload_with_ns":114462512,"rep":4,"sync_all_ns":2728603,"variant":"apply_owned"}],"tail_commits":1000,"tail_deletes":333,"tail_frame_bytes":293440,"tail_inserts":333,"tail_updates":334}],"timers":{"inclusive_apply_ns":"the whole ReplicaFollower::apply or apply_owned call","reload_with_ns":"the format::reload_with inside Database::replica_reload","sync_all_ns":"the sync_all inside Database::replica_append"},"verified":true}
```

### Caveats

- This is one local run with 5 single-sample reps per cell, on a warm,
  uncontrolled page cache on a shared host. No cold-cache claim is made.
- The storage was ext4 on a WSL2 virtual disk, not ACA ephemeral or Azure Files
  storage. `sync_all` latency here says nothing about ACA storage.
- The tail is a single 1,000-commit segment. The probe did not vary the segment
  size, the record size beyond 100,000 records, or the dimensions.
- The residual is derived. Allocation and drop costs are not split further.
- The HNSW rebuild is a single sample per size, taken on a different handle after
  the apply. It is not an in-place incremental index, which remains unavailable.
- Process memory, the ACA staleness distribution, Blob latency, and the ITEM-003
  capacity ceiling and enrollment refusal remain UNMEASURED or unimplemented.

## ITEM-003: constrained encrypted follower trials (2026-12-18)

The same Linux AMD64 release test from `30eb1a4adbbe4bd63712263ce02a679262ee42cc`
ran as UID/GID 10001. The executable SHA-256 was
`6838728dd9b0999b030eb47b660233e968160afdd2f1429917a23b7274fdccdf`.
Each run started three independent test processes, each in a fresh temporary
directory. Each process exercised the three sizes above, with five applications
per variant and size (90 total), and nine separate full index builds per run.
These are synthetic observations, not independent samples of production load.

### Docker controls

The containers ran without networking, with a 0.5 CPU quota, 1 GiB memory and
no swap. The second image retained the exact test executable and changed the
runner's replica identification and batch. Each cell gives separate medians in
milliseconds across 15 samples: **inclusive apply / sync / replay**. Sync and
replay are already inside apply; the three medians are not additive.

| Records | Variant | `f43622` | `6a8875` |
|---:|---|---:|---:|
| 1,000 | `apply` | 6.644 / 2.578 / 3.595 | 6.743 / 2.623 / 3.773 |
| 1,000 | `apply_owned` | 6.675 / 2.677 / 3.541 | 6.452 / 2.286 / 3.620 |
| 10,000 | `apply` | 20.128 / 2.743 / 13.811 | 19.802 / 2.686 / 13.466 |
| 10,000 | `apply_owned` | 22.159 / 2.701 / 14.000 | 18.099 / 2.479 / 13.359 |
| 100,000 | `apply` | 366.913 / 3.284 / 295.494 | 315.279 / 2.987 / 285.182 |
| 100,000 | `apply_owned` | 305.038 / 4.390 / 227.978 | 301.563 / 2.893 / 272.038 |

| Observation, in trial order where applicable | `f43622` | `6a8875` |
|---|---|---|
| HNSW rebuild, 1k (s) | 0.455, 0.404, 0.460 | 0.394, 0.393, 0.417 |
| HNSW rebuild, 10k (s) | 3.560, 3.395, 3.399 | 3.402, 3.700, 3.491 |
| HNSW rebuild, 100k (s) | 93.371, 93.099, 93.327 | 84.902, 85.491, 89.609 |
| Child elapsed (s) | 119.408, 119.087, 119.224 | 108.212, 109.687, 112.998 |
| Child CPU (s) | 54.011, 53.826, 54.099 | 49.495, 49.975, 51.630 |
| Largest child HWM (KiB) | 212,728 | 212,596 |
| Cgroup memory peak (B) | 641,916,928 | 640,176,128 |
| Largest sampled file allocation (B) | 406,544,384 | 406,544,384 |
| Longest sampling gaps (ms) | 66.791, 78.932, 100.039 | 67.121, 68.431, 67.221 |

The child high-water mark is a maximum, not a sum. Cgroup memory includes the
runner and cache; the runner read the executable for hashing. The disk sampler
counted allocated blocks under the temporary directory, nominally every 10 ms.
No scan lost a file mid-scan, but the gaps can hide short-lived peaks.

### ACA evidence boundary

The first manual Job execution `ha-apply-f43622c21703-da5u6b7` succeeded on
Consumption. ARM listed one terminated replica with zero restarts. The runner
read `HOSTNAME` from the environment and recorded **null**. Although the Job,
execution and compressed frames matched, the replica check failed. No timings
from that execution are accepted. The original capture was preserved, not
rewritten or replayed, and the Job was retired at 08:08:43 UTC with the
protected inventory and storage fingerprint unchanged.

SHA-256 references (private run receipts, not public verification artifacts):

| Batch | OCI manifest | Docker receipt |
|---|---|---|
| `f43622c2170340d5a2eb5b0e85e5b36f` | `6724e65ab18650af465b590c5cccb357e463e7a56a5d7541dbd10dcccf234966` | `99e3d7afc5d272388fa31d87abb70d6250eea3bfc2eee401280b4858b33e8761` |
| `6a8875b93bcb4585adbd5a1b5de37595` | `29447e583dd565abcf2ece65f855e158934dedc255bd0f6a9a05f8502e1c4b71` | `37c2a763fce1a404d68ffbf2da64d638bd8cb3e23a0bfa1820d2d0aaf3b76a0a` |

Rejected ACA capture SHA-256:
`f64d7976a3cf44f779882b4407eb4d412175db6f1e9e49537239a185e9188f82`.

### ACA Consumption: replica-verified run `6a8875`

Execution `ha-apply-6a8875b93bcb-3irrvxh` ran from 08:20:54 to 08:27:15 UTC.
The runner checked the kernel nodename against `/proc/sys/kernel/hostname`
and rechecked it after the trials. `HOSTNAME` was again absent. The kernel
name matched the sole ARM replica `ha-apply-6a8875b93bcb-3irrvxh-rcmft`;
its only container, `vlite`, terminated with zero restarts. Independent
decoding of the replica's stdout reproduced the validated receipt and the
following medians (15 samples per row, milliseconds).

| Records | Variant | Inclusive apply | `sync_all` | Replay |
|---:|---|---:|---:|---:|
| 1,000 | `apply` | 6.456 | 1.909 | 3.995 |
| 1,000 | `apply_owned` | 6.412 | 2.029 | 3.947 |
| 10,000 | `apply` | 21.240 | 2.558 | 16.541 |
| 10,000 | `apply_owned` | 40.267 | 2.352 | 34.782 |
| 100,000 | `apply` | 352.926 | 2.913 | 298.485 |
| 100,000 | `apply_owned` | 313.453 | 2.429 | 265.510 |

| Trial | Full HNSW rebuild at 1k / 10k / 100k (s) | Elapsed (s) | Child CPU (s) | Disk scans | Longest gap (ms) |
|---:|---|---:|---:|---:|---:|
| 1 | 0.147 / 5.153 / 122.881 | 150.703 | 69.768 | 4,723 | 189.454 |
| 2 | 0.301 / 3.107 / 76.022 | 100.483 | 44.703 | 7,280 | 78.744 |
| 3 | 0.321 / 3.106 / 74.917 | 99.899 | 44.079 | 7,245 | 79.087 |

ARM requested 0.5 vCPU and 1 GiB. The visible cgroup v1 CPU quota was
400,000/100,000 before the first child and 50,000/100,000 after each child.
These snapshots do not tell us when the quota changed or establish a constant
allocation. Memory limit was 1,073,741,824 B; peak cgroup usage was 638,623,744 B
and the largest child HWM was 213,388 KiB. The largest sampled file allocation
was 406,540,288 B. No file vanished mid-scan; the same sampling limits apply.

Replay took most of the apply time at 100k. The separate full index rebuild
took much longer than applying the tail. Neither operation measures end-to-end
reader visibility. This Job used local temporary storage without serving load,
Blob download, re-seeding or compaction. It establishes neither Azure Files
durability nor a production capacity ceiling, availability guarantee or SLO.
The verdict remains `qualified=false`.

The Job was retired at 08:32:42 UTC. The ten protected resources and retained
storage fingerprint matched the pre-run baseline. Private SHA-256 references:

- Replica stdout capture: `7e02d2120011c7bf6b29a52d0a2382880fbac2e891fe5bd77252dd72006904b8`.
- Validated ACA receipt: `b4c47962be9309bf986301516e8cf7807f54b12e85e7030bb07acd80418b3a04`.
- Retirement receipt: `4b0ec155970f2e811d995c2bf2b9dcafdd86add3ceba371e36da729a764866b9`.
