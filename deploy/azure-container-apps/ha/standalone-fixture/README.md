# Standalone ACA writer/reader maintenance fixture (TEST-ONLY)

Synthetic data only. This fixture runs the production templates
(`..\templates.ps1`, `..\maintenance-driver.ps1`) for one dedicated tenant
(gateway + writer + reader) and exercises a manual and a scheduled offline
maintenance cycle. It is not a production deployment path and must never name
production resources: `prepare.ps1` and `maintenance-driver.ps1` refuse
`asendme-rg`, `asendmeops96997023` and `vlite-app`.

| File | Role |
|---|---|
| `config.psd1` | Fixture config (test subscription/RG/environment, names, Blob prefixes, timings). |
| `prepare.ps1` | Offline render of every manifest plus the driver config. No Azure call. |
| `bootstrap.sh` | Bootstrap Job script (`init`, `route`); also used by the local runner. LF only. |
| `assert.ps1` | Data/credential assertions through the gateway (`seed`, `churn`, `verify`, `reader`). |
| `local-topology.py` | Complete local topology qualification (Linux + Azurite, real processes). |
| `reader_visibility.py` | Bounds visibility of one fresh synthetic write using the caller's strict transport and clock. |
| `local-topology.test.py` | Offline stdlib tests for strict and planned cutover (`python3 -B local-topology.test.py`). |

Image is a parameter. Label every result with the image's source pin. For
example, `vlitehaq121346b476.azurecr.io/vlite-s8@sha256:24b8a020...e566` proves
`4809ede7` only.

## 1. Local complete-topology qualification (no Azure)

```
# WSL, as root; build the exact checkout under test
CARGO_TARGET_DIR=/root/<own-target> cargo build --features server --bin vlite-server
python3 deploy/azure-container-apps/ha/standalone-fixture/local-topology.py \
  --bin /root/<own-target>/debug/vlite-server --work /root/sa-topo \
  --result /mnt/q/Temp/<new-dir>/local-topology.json [--keep] [--check-cutover-reads] \
  [--persistent-cutover-reads | --overlap-cutover-reads] [--planned-cut] \
  [--reader-only-qualification [--measure-reader-visibility]]
```

Requires docker (Azurite 3.38.0), pwsh 7.2+ and python3. Each run owns:

- one `sa-topo-azurite-<hex>` container;
- `<work>/run-<hex>`;
- the processes it spawned.

Cleanup stops and joins the writer restart loop, then removes exactly those.
`--keep` retains the run directory only. Exit code 0 and `"status": "passed"`
mean every check passed AND every cleanup flag is true (`writer_loop_stopped`,
`processes_stopped`, `azurite_removed` and, without `--keep`,
`run_dir_removed`); incomplete cleanup fails the run with exit 1. The result
JSON records:

- `bin_sha256`;
- every step and check;
- per-phase assertion summaries;
- the journals and reclaimed bytes;
- writer restarts;
- the cleanup outcome.

The runner starts `bootstrap.sh init`, then a writer under a restart loop (the
ACA restart stand-in), a reader and the gateway. All three use the production
arguments, with loopback and Azurite substitutions. It then runs:

1. `seed`, then `churn` (four overwrite passes of 300 × 256-dim vectors, then
   280 deletes), then `reader/1`.
2. **Manual cycle**:
   - `maintenance freeze` (expected epoch/revision), after which the writer
     exits;
   - `maintenance run --writer-stopped confirmed --window`, leaving the
     journal `ready`;
   - the writer restart claims the candidate (head epoch == authority epoch);
   - `maintenance finalize`.
   It then checks:
   - the journal step is `finalized`;
   - reclaimed bytes ≥ 64 KiB;
   - the epoch advanced and no handoff is left;
   - the route stays at epoch 1.
   Then `verify/1` and `reader/2` at the new epoch.
3. `churn/2`, which creates fresh dead bytes with the same final state.
4. **Scheduled cycle**: one `maintenance scheduled --window` execution must
   report `started`/`finalized`. The same journal checks apply, and an
   immediate rerun must be `skipped`/`recently_maintained`. Then `verify/2` and
   `reader/3`.
5. The reader and gateway processes were never restarted.

### Gateway continuity vs reader-backed evidence

The gateway sends reads to the reader only when the route has
`read_routing: "readers"` plus a reader URL (`bootstrap.sh route <writer>
<audience> <reader>`). Otherwise reads, and reader failures via fallback, are
served by the writer in the default configuration.

For a synthetic ACA run, pass `-ReaderOnlyQualification` to `prepare.ps1`
to set `read_policy: "reader_only_qualification"` in the gateway's generated
configuration and append `--require-reader-only-qualification` to its
launch. A gateway with that argument refuses a missing or nonmatching
policy before contacting the control store. Authenticated backend reads (including read-classified POSTs)
then require a distinct reader origin. A missing or ineligible reader, a
writer-only route or an upstream failure cannot dispatch the read to the
writer. Writes still go to the writer. A refreshed request must qualify again.
Omitting the switch leaves the normal policy unchanged.

**Pin the startup configuration (opt in).** For synthetic runs, add
`-PinGatewayConfig` to `prepare.ps1` with `-ReaderOnlyQualification`,
`-ObservationStorageName <DeploymentId>-obs` and
`-LaunchLedgerStorageName <DeploymentId>-starts`. Use a measurement
image supporting both the pinned command and its ledger guard. The
observer requires `--require-launch-ledger` before this native command:

```text
gateway --config /run/vlite/gateway.json --require-reader-only-qualification --require-gateway-config-pin
```

The template sets `VLITE_GATEWAY_CONFIG_SHA256` from the intended
gateway-config secret string encoded as UTF-8 without a BOM. Do not
reserialize the JSON or change line endings. The gateway checks the
same bytes it parses; even an added newline changes the digest. The
digest is a plain environment value visible to ARM readers. Use this
only for the fixture configuration, never for a file containing keys.

Keep the original private render. Select `-PinGatewayConfig` explicitly
on `New-VLiteHaInstalledRender` if installing and on
`Test-VLiteHaStandaloneGatewayInventory` with both storage names. Do not
choose the mode from ARM. The checker compares the intended launch to the
app and active revision; the receipts alone do not identify pin mode.
Neither the pin nor a matching snapshot attests referenced key, bundle
or target bytes, proves execution, or sets `-ConfigurationAttested`.
Leave the switch off for historical unpinned runs.

For the same gateway policy locally, pass `--reader-only-qualification` to
`local-topology.py`. It sets both the configuration and launch guard, records
`gateway_read_policy` and enables strict continuous reads. The `reader`
rounds also fail immediately if a reader returns a 200 or 404 without a
valid confirmation age within 10 seconds. A later retry cannot erase it.

`--measure-reader-visibility` requires that strict mode. After `reader/3`,
it checks that vector `docs/901` is absent at or above the previous
reader position, sends **one** PUT through the loopback gateway, then
polls for the exact record every 200 ms with a 240-second total budget.
The same local writer process must be alive before every request and
when accepting the result, even if the epoch is unchanged. On Linux the
driver also checks the kernel child status without reaping it: the restart
thread may still be publishing an exit. Never retry
an ambiguous PUT. The ID is reserved only in this run's fresh
synthetic collection. The extra write does not change either journal.

`reader_visibility` records monotonic offsets in nanoseconds. Commit falls
between PUT dispatch and acknowledgment. For this single continuous reader,
visibility falls between the later of dispatch and the last absent GET's
start, and the first matching GET's completion. `commit_to_visible_ns`
subtracts opposite endpoints, with a minimum of zero. Confirmation age
is reported separately. One interval is not a fleet distribution, an
archive-upload timestamp or a production SLO; `qualified` stays false.

Verify the pinned gateway image, mounted configuration, ingress and every
serving revision and replica before attributing observations to that policy.
This measures reader availability without fallback; it does not measure
fallback frequency in normal mode. Bounded log tails are not fleet counters.

`Get-VLiteHaStandaloneGatewaySnapshot` in `gateway-snapshot.ps1` takes
`-SubscriptionId`, `-ResourceGroup`, `-GatewayName` and a read-only `-Get`
script block that takes one ARM URL and returns one dictionary. It reads
the app, all revisions, each revision's replicas (including inactive and
empty revisions), then the app again. A continuation link or app drift
invalidates the sample. Keep the raw results private. Pass the returned
dictionary directly as `@snapshot` to `Test-VLiteHaStandaloneGatewayInventory`
in `gateway-inventory.ps1`, with `-Render`, `-Config`, `-ExpectedImage`,
`-ExpectedRevision` and `-ExpectedFqdn`. ACA may return `Http` for `http`
and reorder the three probes; each probe must still match exactly once.
The main container's resources must match the render in the app and in the
active revision, each judged on its own. ACA may add only `ephemeralStorage`
at its documented default for the rendered CPU: `1Gi` for the fixture's
0.25 vCPU and `0.5Gi` (live readback shows it on the app, not the revision).
Any other size, CPU or memory drift, or extra field fails. Scale must equal
the render exactly in both: the replica limits and the one `gateway-http`
rule with its rendered `concurrentRequests` threshold. Extra, renamed or
missing rules, metadata or scale fields fail. Pass inventory values as
dictionaries, objects, lists, strings or scalars; any other collection,
such as a `Queue` or `HashSet`, fails rather than standing in for its items.
The active revision must be healthy and running within the rendered replica
limits; `RunningAtMaxScale` requires exactly the configured maximum.
This checks one inventory, not
membership between samples. `-ConfigurationAttested` is a caller assertion,
not independent evidence of mounted bytes or a qualification result.

For the standalone encrypted writer, collect the same snapshot with
`-GatewayName $config.WriterName` (the collector only issues app GETs).
Dot-source `writer-inventory.ps1` and pass `@snapshot` to
`Test-VLiteHaStandaloneWriterInventory` with the private `writer.json`
as `-Render`, the imported `driver.psd1` as `-Config`, and independently
pinned `-ExpectedImage`, `-ExpectedRevision`, `-ObservationStorageName`
and `-LaunchLedgerStorageName`. Use `-Encrypted -ReaderOnlyQualification
-CausalWriter` and both mappings at render time. The check requires the
configured writer identity, registry, encryption secret reference and
one ready writer replica. Inactive revisions must have empty replica
lists. Its `minimumLaunches` includes observed restarts. The app must
return the rendered `revisionSuffix`. On the active revision, an explicit
null is acceptable only after the full revision name and resource ID
match. A missing field or a different suffix is rejected. Outside installed
mode the writer's main resources follow the gateway's rule. In both modes
scale must equal the render, which has the replica limits, no rule and no
other field. ACA reads the rendered empty `rules` list back as an explicit
`null` in the app and the active revision. Only that `null`, under the
exact `rules` key, is accepted in place of `[]`; a missing, renamed,
malformed or non-empty rule list fails. For a render
from `prepare.ps1 -HoldAfterWriterExit`, also pass `-HoldAfterWriterExit`.
The result then carries `holdAfterWriterExit: true`, which is the caller's
opt-in and does not prove that any hold ran.

For an **installed** generation-1 fixture, pass the transformed private
writer render and both `-ExpectedOperationId` (32 lowercase hex digits)
and `-ExpectedSessionId` (lowercase hyphenated UUID). Supply these from
the installation plan, not the ARM recording. The checker regenerates
the operation-bound key and bundle names and requires a single pinned
`seed-install` init container in both the app and active revision. Only
that init container mounts the bundle; it shares the key reference and
data mount with the writer. A replica may report that init by name.
Without those parameters the ordinary writer still rejects init containers.

To build these **synthetic** manifests offline, run `prepare.ps1` with
generation 1, `PlannedMaintenanceCut = $true`, `-Encrypted`,
`-ReaderOnlyQualification`, `-CausalWriter`, `-ObservationStorageName`
and `-LaunchLedgerStorageName`. Load its `driver.psd1` and the five
private JSON manifests (`writer`, `reader`, `gateway`, `boot-init`,
`boot-route`) with `ConvertFrom-Json -AsHashtable` for each JSON file.

```powershell
. .\installed-render.ps1
$installed = New-VLiteHaInstalledRender -Config $driver -Manifests $manifests `
    -SessionId $session -OperationId $operation -EncryptionKeyHex $keyHex `
    -BundleJson $bundleJson -InstalledBootstrap $installedInit
```

Add `-HoldAfterWriterExit` only for manifests from `prepare.ps1
-HoldAfterWriterExit`. The installed writer keeps that command.

Use the original verified key and exact bundle text for the operation.
The returned copies contain secrets: never log them or put values on
the command line. Only the writer, reader and `boot-init` receive the
replacement key. Only the writer and `boot-init` receive the bundle in
their init containers. `boot-init` runs the supplied script **after**
installation; `boot-route` keeps the prepared script. The renderer
checks structure and shared projections, not the authenticity of the
inputs. Independently pin the Job names, environment domain, bootstrap,
seed, lineage and any additional bootstrap-only state. Issue a separate
read-only credential for the collector, not the normal workload token.
Rendering does not create resources or establish that installation ran.

The installed writer's main and init resources must match the independent
render in both the app and its active revision. For the fixture's 0.25 vCPU
and `0.5Gi` memory, ACA can add `ephemeralStorage: 1Gi` to **both**
containers in a template that omitted it. One-sided additions, CPU or
memory drift and unrelated defaults fail. As in every mode, the main
container's `resources` key must match exactly; `Resources` fails. Keys
such as `Count` and `Keys` are data, not substitutes for the dictionary's
size or entries.

Pass the same `-ExpectedSessionId` to the gateway checker when using a
session-tagged gateway. Both roles require the exact fixture tags and
matching `vlite-session` in this mode. A gateway with no expected session
rejects that tag; gateways always reject init containers. A matching
snapshot proves neither the mounted secret contents nor execution of
the installer. `completeInventoryProven` and `qualified` remain false.

- **`seed`, `churn`, `verify`: gateway continuity only.** Any backend may
  answer. Because reads go to a reader that tails the archive, each read
  retries until it matches, for up to `-ConsistencySeconds` (default 60, longer
  than the reader staleness bound). The retries are recorded as
  `consistency_retries`.
- **`reader`: reader-backed evidence.** Every data read must carry the
  reader-only response headers:
  - `x-vlite-applied-sequence`;
  - `x-vlite-lineage` equal to the tenant lineage;
  - `x-vlite-epoch` ≥ the post-maintenance epoch.
  `--serve-mode reader` alone emits these, and the gateway forwards them only
  after its lineage, binding and epoch checks. The per-read evidence is saved
  in `reader-<round>.json`. The local runner also requires:
  - zero new `gateway_reader_fallback` events during the phase;
  - the same reader PID.
  No admission or freshness gate is bypassed: the route is the normal
  fixture route.

### Strict cutover reads (`--check-cutover-reads`, opt-in)

Off by default. `--persistent-cutover-reads` also enables these checks and
reuses one HTTP connection per cycle. It accepts loopback HTTP or verified
HTTPS, fixes the origin, and records a dropped connection as a failed sample.
Only the next sample may reconnect. The default transport, timing limits
and pass criteria are unchanged.

`--overlap-cutover-reads` enables strict sampling with up to four in-flight
GETs. Each lane owns a persistent connection. They share **one** 200 ms
cadence: a slow GET can finish after the next one starts, but there are no
queued catch-up requests or retries. Saturation at the next scheduled start,
a failed lane or an unjoined request fails the cycle. The sampler retains
both start and completion order. Positions must not regress in either;
overlapping responses that disagree on ordering cannot qualify. Coverage
still uses actual start times on both clocks, not scheduled times.
`cutover_reads.<cycle>.sampler.window` retains the unrounded monotonic
`origin`, `cycle_start` and `observed_end` plus the stop request's wall
time `wall_end` in seconds. The stop request precedes thread joins;
do not substitute the last completion or a separate serial probe window.

For scheduled ACA runs, `restart_observations.evaluate_restart` checks a
chronological sequence of observations of the same writer revision and
replica. It requires a ready baseline, a not-ready Waiting state during the
execution, one restart and ready recovery. Its intervals bound the observed
transitions; they are not process exit/launch timestamps or a qualification
verdict.

### Synthetic process receipts

From the repository root, build `docker build --target cutover-measure .`
and pin the resulting registry digest. The ordinary API image does not
include Python. Mount a separate empty NFS share, not a second
mapping of the writer share. Pre-create `writer` and `gateway` directories
writable by UID 10001. Check mount identity, write access and directory
fsync from the actual environment. Supply `-ReaderOnlyQualification
-ObservationStorageName <DeploymentId>-obs` to `prepare.ps1` and the same
`-ObservationStorageName` to `Test-VLiteHaStandaloneGatewayInventory`.
The writer and gateway run `/usr/bin/python3 -I -B
/usr/local/bin/observe_process.py` with their original server arguments.
The reader and bootstrap Jobs do not mount the receipt store.

Build `docker build --target cutover-collector .` separately for the
independent collector and pin its own digest. This child stage adds the
builder's existing CA bundle for verified HTTPS and the sampler, visibility
and clock modules. The build checks imports and the default trust store
as UID 10001. It does **not** include a deployment-specific controller,
credentials or evidence. Mount the independently pinned controller at
`/run/vlite-collector/collect.py` read-only, never on either application
share. The default command requires it and runs with `python3 -I -B`.
In that controller add only the image-owned `/usr/local/bin` to `sys.path`
before importing `causal_window`, `observe_process` and `reader_visibility`.
Use `causal_window.topology.CutoverSampler` and the writer witness in the
same process. Do not disable TLS verification or pool clocks across
executions. A successful image build is not evidence of endpoint trust,
collector isolation or a completed cutover.

For an instrumented snapshot, `minimumLaunches` maps each currently
running replica to one plus its ARM `restartCount`. Missing or
invalid counts fail the snapshot. Keep the highest count per replica
across snapshots, including replicas that later disappear. A closed
roster must cover these lower bounds; do not use them as the roster.
They count container starts, not successful native child launches, and
can miss entire replicas between snapshots.
Pass each role's chronological list of validated `minimumLaunches` maps
as `snapshots=` to `reconcile` below. It rejects regressing counters and
missing starts, even for replicas that subsequently disappeared. Each
writer snapshot must name just one ready replica; supply both its closed
causal ledger and its witness. Keep the original snapshots separately:
the report does not assert they were supplied.

Collect `/measurement/cutover/<role>/*.jsonl` after **all** processes have
stopped. The parent syncs a registration before spawning, times the launch
and records the exit after consuming the whole stderr stream. The parent
polls the pipe in 100 ms intervals so it can forward a pending stop even
when the child is silent or partway through a line. A poll timeout never
counts as EOF, a shutdown or evidence of a stopped writer. It does not
store arguments, configuration or raw stderr. Do not use log tails or the
presence of a file to infer a clean gateway lifetime.

In `observe_process.py`, call `reconcile(directory, expected, roster)` per
role. Supply the pinned `deployment`, `app`, `role`, `revision`, integer
`generation` and `server_sha256` (executable, not image) and an independent
map of replica names to launch counts, including restarts. More than 4,096
launches, missing, extra or incomplete receipts, and gateway drain timeouts
cannot qualify. Require zero gateway fallbacks and check that the roster
covers every traffic-bearing lifetime, including short-lived replicas.

**Independent launch ledger (opt in).** Add `-LaunchLedgerStorageName
<DeploymentId>-starts` to both the instrumented render and gateway
inventory check. Create a separate, fresh share with empty `writer` and
`gateway` directories. Give only the independent collector write access.
Map it **ReadOnly** at `/measurement/starts` for the two observed apps.
Verify the actual environment mappings, share identities and absence of
other writable paths to that share; template names alone prove none of
this. Check the deployed image digest, command, revision and configuration
on every traffic-bearing revision before using these receipts.

For the offline mapping check, dot-source `observation-storage.ps1` in
PowerShell 7.4 or later. Pass the three unmodified ARM storage child GET
results in any order as `-Mappings` to `Test-VLiteHaObservationStorage`.
Supply `-EnvironmentId`, `-DeploymentId`, `-StorageAccount`,
`-WriterStorageName`, `-WriterShareName`, `-ObservationShareName` and
`-LedgerShareName` from the independent deployment plan, **not** from the
responses. Use three distinct exports: ReadWrite writer data and receipts,
and a ReadOnly launch ledger. Neither `maintenance-nfs` nor the retained
`maintenance-qualification` share is available for this fixture.

To check the collector too, pass its single ARM child GET separately as
`-CollectorMapping`. It must map `<DeploymentId>-collector` ReadWrite to
the same export as the applications' ReadOnly `<DeploymentId>-starts`.
Check `mappingCount=4`: omitting this parameter checks only the three
application mappings. For `collect.py` additionally pass `-EvidenceMapping`
and `-EvidenceShareName`. Require `mappingCount=5`: `<DeploymentId>-evidence`
must map a distinct fourth export ReadWrite, mounted **only** by the
collector. Unknown parameter names fail binding. All results
return `qualified=false`: they do not establish effective mount permissions,
rule out other mappings or prove collector isolation.

The parent requires a read-only mount with `--require-launch-ledger`.
It writes a new registration per attempt and lists the permit directory
every 50 ms to avoid caching a negative lookup before the collector
publishes the name. Once listed, the file must contain the exact same
registration bytes. The parent refuses
missing, mismatched or late permission (60 seconds, including Linux
kernel-reported suspend). The launch lower bound precedes this wait.
Report the additional startup latency separately from the writer hold.

Before launching, instantiate `ledger = LaunchLedger(permit_root / role,
expected, causal=use_challenges)` per role in the independent collector.
Use the pinned identity above, never values copied from a registration.
Continuously call `ledger.collect(receipt_root / role)` serially per ledger,
independently of the GET sampler. Keep the collector running through final
shutdown. A failed scan, publication, restart of the collector or incomplete
lifetime invalidates the run; never backfill permissions. After all parents
stop, take a final scan, call `roster = ledger.close()` and retain the exact
registration bytes, roster, permits and receipts outside app-writable
storage. Pass `ledger=ledger` to `reconcile` along with that roster and the
gateway snapshots or writer witness as applicable. A permit alone does not
prove that a native child launched, served or stopped cleanly.

For each finalized operation call `writer_gap(report, operation_id, start_ns,
end_ns, offsets)` with the reconciled writer report, journal ID, observation
window and independent per-launch `[minimum, maximum]` offsets **added** to
local monotonic nanoseconds to obtain sampler time. These bounds must cover
the whole process lifetime. Use `[0, 0]` only in a verified common clock
domain. Count requests strictly after `exit_upper_ns` and completed before
`restart_lower_ns` for the enforced hold. A refused attempt ends that hold
but is not a serving successor. Confirm service separately with the actual
authority and reader data. Shared files cannot independently prove fleet
membership, clock correspondence or authenticity. A consistent report
still says `qualified: false`.

**Different clock domains.** With `-CausalWriter` on the instrumented
render, the writer parent reads `writer-challenge` before registration
and again after waiting for the child. Challenges add two file reads but
no acknowledgement wait. When combined with the launch ledger, set
`causal=True` only for the writer ledger. The command places
`--require-launch-ledger` before `--causal-writer`.

**Synthetic writer hold after exit (opt-in).** `prepare.ps1
-HoldAfterWriterExit` needs `-Encrypted -ReaderOnlyQualification
-ObservationStorageName -LaunchLedgerStorageName -CausalWriter` and
appends `--hold-after-writer-exit` after `--causal-writer`, on the writer
only. That observer then stays alive for a fixed 55 s after its native
child exits, without restarting the server. It holds only when the child
exited with code 1 and had exactly one start, one shutdown and no unparsed
line, after stderr is drained, the child is reaped and the exit receipt is
synchronized. Exit code 1 does not prove a planned cut. A `SIGTERM` or
`SIGINT` before or during the wait stops it, and the observer returns 1. The
wait is interruptible, bounded on `CLOCK_BOOTTIME` and checked at least
once per second. Receipts and replay are unchanged. Registration and permits
for the incoming writer are never deferred. Three failed liveness probes
at 30 s intervals would nominally span 60 s. That is not a timing
guarantee, and ACA may still stop or restart the replica earlier. Not for
production. Pass `-HoldAfterWriterExit` to both `writer-inventory.ps1` and
`installed-render.ps1`. Each refuses the flag without the switch and the
switch without the flag in the render, app or active revision. The opt-in
is never inferred from a manifest.

On the sampler host, create `witness = WriterWitness(receipt_root)` on
the same mount. Call `witness.publish()` **before** creating the writer.
Keep calling `collect()` and `publish()` serially on that witness during
the run, independently of GET dispatch. Collect the initial launch before
each window, publish after the window ends and before stopping the successor,
and collect again after shutdown. Discard the run on any observation error.
Retain `published` and `observed` with the sampler evidence off the mount.

Pass `witness=witness` to writer `reconcile`, then use
`causal_writer_gap(report, operation_id, start_ns, end_ns)` instead of
supplying offsets. The sampler timestamps each random challenge before
publication and hashes each complete launch/exit record prefix on first
read. The first observed exit is an upper bound on child exit; the challenge
read before the next spawn gives a lower bound on that spawn. Stale reads
shrink the provable gap or make it ambiguous. The post-wait challenge bounds
the **receipt**, not when the process was last alive. Check service and
journal correspondence separately. This needs a continuous sampler clock,
trusted instrumentation and independent roster coverage; it does not
authenticate shared storage or qualify production clocks.

**Offline replay.** To reconcile after the collector exits, retain each
role's `ledger.starts` as `{file name: ASCII registration line}` and the
witness `published` and `observed` maps as JSON, outside the mount. Load
that JSON with `object_pairs_hook=unique`, then pass
`LaunchLedger.replay(permit_root / role, expected, grants, causal=...)` and
`WriterWitness.replay(published, observed)` to `reconcile` with
independently supplied pins, starts per replica and role snapshots. Do
not reuse the collector's pins, rosters or reports. Ledger replay rejects
any grant over 8192 bytes before parsing, rechecks each grant as `collect`
did, then closes over the real permit directory. A
missing, extra or changed permit or grant is rejected. Witness replay
requires well-formed, publication-ordered challenges and launch-then-exit
observations; `reconcile` then matches the real receipts and rejects an
observation earlier than its own challenge. A replayed ledger is closed,
and a replayed witness refuses `collect` and `publish` with `ValueError`.
Results stay `qualified: false`. Replay does not establish the authenticity,
completeness or provenance of the retained files or rosters. It also does
not establish a shared clock domain. Gateway launch and exit lines have no
retained digest.

`collector_replay.py` reconstructs **both** reports together from a closed
export. Give it independent role pins and the chronological snapshot maps,
not values copied from the export. Each local root has `writer` and `gateway`
directories containing the original `.jsonl` files. Load the export with
duplicate-key rejection and preserve challenge publication order.

```python
from collector_replay import replay_collector
from observe_process import unique
import json

reports = replay_collector(
    receipt_root=receipt_root, permit_root=permit_root,
    expected=planned_pins, snapshots=validated_snapshots,
    evidence=json.loads(export_bytes, object_pairs_hook=unique))
writer, gateway = reports["writer"], reports["gateway"]
```

`pins`, `rosters`, `grants` and `reports` in the export are maps keyed
by those two roles. `published` and `observed` are the writer witness
maps. Replay derives each roster from the independent grants and checks
the retained pins, rosters and reports including scalar types. Reject
`ValueError`. A match is not a cutover verdict: verify zero fallbacks,
the collector clock and each operation's window separately.

**Single-replica controller (synthetic only).** Run `collect.py` in one
ingress-disabled `<DeploymentId>-collector` Container App. Before starting
either observed role, mount **empty** writable receipt, collector ledger
and evidence roots at `/measurement/cutover`, `/measurement/starts` and
`/independent`. This controller creates the role directories itself. Mount
`collect.py`, `reader.token` (the fixture read credential without a newline)
and `plan.json` read-only under `/run/vlite-collector`. Pin the exact
controller and plan bytes via `VLITE_COLLECTOR_SHA256` and
`VLITE_COLLECTOR_PLAN_SHA256`. Verify the image, command, projection,
identity and effective mounts independently; self-checks cannot prove them.
The plan contains only `run` (32 random lowercase hex digits), `lineage`
(16 lowercase hex digits), `domain` (the ACA environment DNS suffix) and
`pins` (the two role maps above). The gateway app and domain determine the
HTTPS origin. Keep `/tmp` private and writable. A durable `started` file
prevents reusing a prior run, including after replica replacement.

Use the same exact replica for the whole run. Invoke
`/usr/bin/python3 -I -B /run/vlite-collector/collect.py RUN COMMAND ...`;
require one `vlite.collector/1 RUN ` line with the expected reply. `status`
reports the phase. Submit each signal **once** and require `submitted`:

| Phase | Command and arguments |
|---|---|
| `ready` | `begin-manual FLOOR OPERATION EXPECTED_REVISION` |
| `sampling-manual` | `end-manual SEQUENCE OPERATION CUT_REVISION` |
| `complete-manual` | `begin-scheduled FLOOR` |
| `sampling-scheduled` | `end-scheduled SEQUENCE OPERATION CUT_REVISION` |
| `complete-scheduled` | `close` |

Wait for `sampling-*` **before** issuing the corresponding native action.
Use the independent reader floor and the exact manual freeze arguments.
Take the end positions from independently validated finalized journals;
the scheduled command chooses its own cut. Stop all observed processes
before `close`. Fail the run on `failed`, missing or ambiguous replies,
loss of the original replica, clock failure or an incomplete export.
After `closed LENGTH SHA256`, retrieve `chunk OFFSET` at byte offsets
0, 24576, ... within 30 minutes. Strictly decode each base64 response,
verify lengths and the final digest and retain the original gzip bytes
privately. Both compressed and expanded sizes are limited to 32 MiB.

Call `collector_replay.replay_export(archive=raw, sha256=digest, plan=plan,
snapshots=snapshots, records=records)` off-box. Supply the independent
plan and snapshot maps above, plus `records` keyed by `manual` and
`scheduled`. Each record contains `operation_id`, `high_water` (the
`[epoch, floor]` pair) and `journal`; manual also requires
`expected_revision`. Reject exceptions and require `passed` on **both**
returned verdicts. Neither verdict qualifies production. The collector
checks its three clocks at most one second apart, refuses offset spreads
of 100 ms or more and stops before an hour of BOOTTIME. Replay checks
summary bounds and coverage, not the authenticity of the clocks or the
completeness of platform observations.

**ACA operator (PowerShell 7.4+, synthetic only).** Dot-source
`collector-operator.ps1`. `New-VLiteHaCollectorApp` renders the single
ingress-disabled collector; it does not deploy it. Use the installation's
session ID, environment and existing registry identity in the same resource
group, an immutable ACR digest and the independently prepared plan. The
controller is projected as LF UTF-8 even from a CRLF checkout. The plan is
projected byte-for-byte as UTF-8, including any trailing whitespace.
The render contains the reader credential. Keep it private and independent
of the live ARM readback. Do not print, log or commit it.

```powershell
$expected = New-VLiteHaCollectorApp -DeploymentId $deployment -SessionId $session `
    -Location $region -EnvironmentId $environment -RegistryIdentityId $identity `
    -Image $image -PlanJson $planJson -ReaderToken $readerToken
# After deployment and verification of all five mappings:
$collector = @{SubscriptionId=$subscription; ResourceGroup=$group; ExpectedApp=$expected; Run=$run}
$first = Invoke-VLiteHaCollectorCommand @collector -Arguments @('status')
$collector.Target = $first.target
$ack = Invoke-VLiteHaCollectorCommand @collector -Arguments @(
    'begin-manual', $floor, $operation, $requestedRevision)
```

The first status must be `ready`. Reuse **that** target for every subsequent
call, including status reads. Pass arguments as strings. Follow the phase
table above; `submitted` is not proof that sampling has started. Do not
retry a signal after an uncertain result. The operator checks the app,
all revisions and replicas before and after each command or complete
transfer. It requires one healthy revision and one ready collector with
no restarts. Matching endpoint, creation time, container ID, environment,
identity and pins at both ends cannot prove uninterrupted ownership.

The inventory comparison accepts ACA display regions such as `West US 2`
for `westus2`, the observed `containerapps` app ID segment and
`resourcegroups` identity key segment. A null **revision** suffix is
accepted only after checking the full revision name and ID. The **app**
must still specify its suffix. A collector-only ACA run returned `ready`
twice on the same pinned target. It sent no maintenance commands and
did not exercise live export.

```powershell
# After closed, using independent observations and journals, not collector values:
$saved = Invoke-VLiteHaCollectorCommand @collector -ExportDirectory $newAbsolutePath `
    -Snapshots $snapshots -Records $records
# Preserve $saved.operatorSha256 independently of both files.
python -B .\collector_replay.py $newAbsolutePath $saved.operatorSha256
if ($LASTEXITCODE -ne 0) { throw 'Collector replay failed' }
```

Use a previously absent directory under a trusted operator-only parent.
Use exactly `writer` and `gateway` for the snapshot arrays and `manual`
and `scheduled` for the record objects. These keys are case-sensitive.
On success the operator has flushed and rehashed `closed.json.gz` and
`operator.json`. The latter binds the former's SHA-256, the target, exact
`planJson`, chronological role snapshots and both operation records. Discard
partial output on failure. The offline CLI verifies the external digest
before parsing the record, checks the projected plan against the target,
and calls `replay_export`. It prints only `passed`, `qualified`, `hold_ns`
and `past_bound_valid_samples` for each cycle. Success requires both cycles
to pass with `qualified: false`. Neither a successful transfer nor replay
proves that the operator collected authentic and complete evidence.

**Overlapping read replay.** Retain the actual `CutoverSampler.samples`
after joining all lanes. The bounded topology summary alone is insufficient.
On the witness host use the same monotonic clock for all four GET lanes
and the witness. After replaying both roles, check each operation:

```python
from causal_window import evaluate_causal_window

sampler = cycle["sampler"]  # cutover_reads.manual or cutover_reads.scheduled
verdict = evaluate_causal_window(
    writer_report=writer, gateway_report=gateway, operation_id=expected_operation,
    journal=finalized_journal, high_water=(prior_epoch, prior_sequence),
    samples=overlap_samples, lanes=sampler["lanes"], **sampler["window"],
    thread_alive=sampler["alive_at_stop"], thread_stopped=sampler["stopped"],
    thread_error=sampler["error"])
```

Use the independently recorded operation and preceding reader round,
not values inferred from a candidate. The finalized journal must carry
the planned `cut_revision` (32 lowercase hex digits). Check it against
the requested revision where independently known. The planned manual
runner records `manual_expected_revision` before freeze and checks this
match; `scheduled` selects its own revision inside the native job.
Reject `ValueError` or a false
`passed`. The hold ends at the **first** possible restart, even if
refused. `past_bound_valid_samples` counts only complete reads strictly
inside that hold after 10 seconds, allowing for float conversion. Every
such read must serve the sealed predecessor epoch and sequence. Use
the top-level count and `hold_ns`, not the nested float diagnostics.
An in-flight GET may complete after the stop request, but the first
converged successor response must complete by that request. This check cannot
attest provenance, lifetime coverage or clock continuity; even success
returns `qualified: false`.

### Continuous read criteria

The retrying phases above can't show whether reads stayed reader-served
*during* maintenance. A local container run had 81/81 reader reads before and after
maintenance, but 133 HTTP 502s across it. With the flag, the runner samples
each manual and scheduled cycle separately. It sends one
`GET /v1/collections/docs/vectors/1` (fixture token, expected `[1.0,0.0]`)
through the gateway about every 200 ms. Each read is a single attempt with no
retry, no redirect following (a 3xx is recorded as a failed read) and a 5 s
timeout. Error responses are closed. A background thread stamps every read
with `time.monotonic()`. Sampling starts before the freeze: the first read
must complete before the cycle begins. It continues through rollover until the
reader serves the successor epoch at an applied sequence ≥ the journal
candidate's sequence (at most 240 s, the same as the reader assert timeout).
The observation ends when the runner requests the sampler to stop.

A cycle passes only if all of the following hold:

- Every read returned 200 with the reader-only headers. A 502, any other
  status, a transport error, or a writer-served 200 (no
  `x-vlite-applied-sequence`) fails the cycle.
- Every read carried a positive applied sequence, the tenant lineage, the
  seed vector, and the predecessor or successor epoch. Each response must
  carry exactly one decimal `x-vlite-applied-age-ms` within the fixture's
  10,000 ms bound, including during the writer hold. This is confirmation
  age, not the time from a write to its appearance on a reader.
- Positions (epoch, applied sequence) never regress.
- Positions are ≥ the high-water of the preceding `reader` round. The
  predecessor before the scheduled cycle may lag `churn/2`, but not that
  floor.
- The last read shows the converged successor. No successor-epoch read was
  below the journal candidate's sequence, even if a later read converged.
- There were no new `gateway_reader_fallback` events. Both counters must
  be nonnegative integers. Two missing counters do not prove a zero delta.
- No interval between read starts exceeded 1 s on either the monotonic or wall
  clock, including the final interval to observation end. Missing wall stamps
  and backwards wall steps fail the run. This catches gaps such as a host
  sleep when wall time advances but monotonic time pauses. It does not prove
  suspend-safe freshness on ACA.
- At least one complete valid read fell strictly after the old writer exited
  and before the running successor writer was launched. The writer marks are
  monotonic, taken before spawn and after exit. Restarts refused while frozen
  fall inside this gap.
- The sampler thread was still running when stop was requested, raised
  nothing, and was joined.

Anything incomplete fails: a cycle exception, an unknown successor, or a
missing writer mark. So does a final `cutover_reads` entry that is not
`passed: true` for both cycles. Cleanup stops the samplers first and adds
`cutover_samplers_stopped` to the cleanup flags. No freshness bound,
staleness bound or frozen base is changed. If the reader cannot stay within
its 10 s staleness bound across maintenance, the gateway falls back to the
stopped writer and the strict check fails. That is the intended signal.

`result.cutover_reads.<manual|scheduled>` records bounded, nonsecret
evidence:

- `passed`, plus up to 20 `failures` and their `failure_count`;
- the sample counts and `status_counts`;
- `writer_served_200` and `max_applied_age_ms`;
- the floor, the predecessor and successor epochs, and the candidate
  sequence;
- the per-epoch sequence range, `position_regressions` (start order),
  `completion_regressions`, `below_floor` and `below_candidate`;
- the cycle start, the old writer exit, the successor launch and
  `observed_end_s`, as seconds from sampling start;
- `interim_writer_launches`, `gap_samples` and `gap_valid_samples`;
- `max_wall_start_interval_s` and `wall_clock_backwards_intervals`;
- `converged_s`, `longest_read_s` (including slow overlapping requests),
  `max_start_interval_s`, the fallback counts and the sampler state
  (`alive_at_stop`, `stopped`, `error`, and `lanes` in overlapping mode);
- run-length `segments` (≤ 40, with the middle elided).

No token, response body or header value is stored. Sampler exceptions are
redacted.

### Encrypted planned cutover (`--planned-cut`, opt-in)

Use a `vlite-server` build that supports `maintenance freeze --planned-cut
encrypted-v1` and `maintenance scheduled --planned-cut encrypted-v1`. The
runner checks both parsers without a target or a key, before creating the
run directory or starting Azurite. An older or incompatible binary is
rejected without a topology run or result file; there is no legacy fallback.

The runner generates a fresh database key in memory for each run. The
existing `bootstrap.sh init` creates the encrypted database through its
temporary server. The legacy standalone writer archives it and the same
reader tails the encrypted archive across both maintenance cycles. The key
is supplied as `VLITE_ENCRYPTION_KEY_HEX` only to bootstrap init, writer,
reader, and the key-consuming `maintenance run`, `abort`, and `scheduled`
verbs. It is not passed to route, freeze, finalize or gateway, or written
to arguments, configuration, logs or results.

This mode automatically enables strict cutover probes. It leaves the reader's
10 s staleness bound unchanged and waits 21 s after each actual writer exit
before launching any restart. Each cycle must show a measured hold of at
least 20 s and a complete valid reader response that both starts past 10 s
after the exit and finishes before the first restart. A refused restart
cannot lengthen the measured hold. All the strict checks still apply, including
no retry or fallback and convergence on the journal candidate. Manual
finalize waits for the successor head, explicit `maintenance: null` and an
absent `planned` field in that operation's `maintenance status` response.
`authority show` alone omits handoff details and cannot prove retirement.
The scheduled command drives its own finalization; the fixture also checks
that its completed authority has no remaining handoff or planned cut.

The result adds `planned_cut: "encrypted-v1"` and, for each cycle,
`first_writer_restart_s`, `writer_hold_s`, `successor_launch_gap_s`, and
`past_bound_valid_samples` in `cutover_reads`.

### Result recorded at integration

Local Linux run, real processes plus Azurite, at the commit that added this
file. All checks passed:

| Item | Result |
|---|---|
| seed / churn / churn-2 | 11 / 44 / 44 checks |
| reader rounds 1 / 2 / 3 | 26 / 27 / 28 reader-backed reads at epochs 1 / 2 / 3, 0 fallbacks |
| manual cycle | finalized, epoch 1→2, reclaimed 1,231,573 bytes |
| scheduled cycle | started/finalized, epoch 2→3, reclaimed 1,253,171 bytes; rerun skipped |
| verify rounds 1 / 2 | 32 / 33 checks: same token valid, revoked token still 401, admin refused, deleted ids stay 404 |
| restarts | writer restarted only by maintenance; reader and gateway never restarted |

Fixture defects found and fixed by this run, which would also have failed on
ACA:

- the issued credential lacked the `search` operation (403 `forbidden_scope`);
- the seed value `0.7` is not exact in f32;
- read-after-write continuity reads did not tolerate reader lag.

## 2. Standalone ACA run (parent session executes every Azure mutation)

Target: subscription `82506e98-9fdb-41f5-ab67-031005041a26`, RG
`vlite-ha-delivery-1212-46b476`, environment `vlite-ha-env-46b476`.

### Owned inventory (the only things cleanup may delete)

| Kind | Names (from `<OutDir>\fixture.json`) |
|---|---|
| Apps | `ha-sa-w-46b476` (writer, NFS), `ha-sa-r-46b476` (reader, EmptyDir), `ha-sa-gw-46b476` (gateway, external ingress) |
| Jobs | `ha-sa-boot-init`, `ha-sa-boot-route`, `ha-sa-maint` (manual), `ha-sa-maint-sched` (cron `*/15 * * * *`, window `00:00-23:59`) |
| Blob | account `vlitehablob121346b476`, containers `maintenance-data` + `maintenance-coordination`, only under `ha/standalone/ha-sa-46b476/tenant/` and `ha/standalone/ha-sa-46b476/control/` |
| NFS | the fixture's OWN share (`-NfsShareName`) in `vlitehanfs121246b476` and its OWN environment storage mapping (`-NfsStorageName`) |
| Local | `<OutDir>`, the key directory, `tokens.txt`, evidence dir |

Retained and never modified:

- the environment;
- UAMI `ha-maint-live-46b476`;
- the ACR and storage accounts;
- the existing `maintenance-qualification` share and `maintenance-nfs` mapping
  (`prepare.ps1` refuses both);
- the completed `ha-maint-nfs-46b476` Job;
- all production resources.

Cleanup deletes the inventoried apps, Jobs, Blob prefixes, the owned mapping
and the owned share as resources. Never clear or repurpose share-root contents
of any other share.

### Prerequisites

1. `az containerapp env show`: `properties.defaultDomain`, `location`,
   `vnetConfiguration.infrastructureSubnetId`.
2. Parent provisions a NEW NFS share in `vlitehanfs121246b476` plus a NEW
   environment storage mapping. `bootstrap.sh init` refuses unless the share
   root is an empty directory writable by the image user (uid 10001). It does
   not check UID/GID ownership itself; making the root owned by `10001:10001`
   is the usual way to meet the writable requirement.
3. Fresh Blob prefixes. A rerun needs a new `DeploymentId`, new app/Job names
   and new prefixes in `config.psd1`. A second writer against an existing
   authority is refused (`writer_authority_claimed`), by design.
4. Private keys (never commit; delete after):
   `vlite-server gateway-keygen --kid ha-sa-k1 --generation 1 --signing-key-out <keys>\sk --public-bundle-out <keys>\pk.json`
5. Render (OutDir must not exist; it holds secret values):

```
pwsh -File prepare.ps1 -Image <registry/vlite-s8@sha256:...> -Location <loc> -SubnetId <subnetId> `
  -EnvironmentDomain <defaultDomain> -SigningKeyFile <keys>\sk -PublicKeyBundleFile <keys>\pk.json `
  -NfsShareName <owned share> -NfsStorageName <owned mapping> -OutDir <new private dir> [-RepoRoot <pinned checkout>] [-Encrypted]
```

`-Encrypted` (opt-in; the default render is plaintext and unchanged) renders
the encrypted maintenance custody natively, so no post-render edits are needed:

- each render draws one fresh, cryptographically random 32-byte key (64
  lowercase hex characters);
- only `writer.json`, `reader.json` and `boot-init.json` carry it, each as its
  own ACA secret `encryption-key-g<SecretGeneration>` read through a secretRef
  variable `VLITE_ENCRYPTION_KEY_HEX`. It never appears as an argument, a
  literal environment value or mounted key file;
- `boot-init` creates the database encrypted, the reader opens the encrypted
  archive with the same key, and `boot-route` and `gateway.json` hold no key;
- `driver.psd1` sets `WriterEncrypted = $true`, so the maintenance Job mirrors
  the writer's key reference (`maintenance-driver.ps1` checks it live);
- `fixture.json` records only the value-free custody under `encryption`
  (secret name, variable, roles), and the console output never prints the key.

Rendering twice yields two different keys. Do not mix renders or render a
new key for an existing database. Deleting OutDir removes the three local
manifest copies, not the secrets in deployed apps or Jobs. Keep the key
available until the fixture data is no longer needed, then remove the
fixture resources and local files as part of cleanup.

Outputs:

- `driver.psd1`;
- `writer.json`, `reader.json`, `gateway.json`;
- `boot-init.json`, `boot-route.json`;
- `fixture.json` (inventory, URLs, prefixes, revision; with `-Encrypted`, also
  the value-free `encryption` custody).

Before writing manifests, the renderer restricts the new OutDir to the
current user: a protected ACL on Windows, mode 0700 on Linux and macOS.

Offline refusals verified:

- the existing share or mapping name;
- invalid share or mapping names;
- an existing OutDir;
- unequal audiences;
- protected production names;
- a config `WriterEncrypted` that is not a boolean or disagrees with the render
  mode (`$true` only with `-Encrypted`);
- a rendered manifest that already carries database key custody or has no
  single `vlite` container.

`standalone-fixture-prepare.test.ps1` (one level up) checks both modes offline.

### If an assertion loses its response

`assert.ps1` uses one web session per round. It clears headers and cookies
between requests and does not follow redirects. `TimeoutSec` is 30 seconds.
Where the cmdlet supports `OperationTimeoutSeconds` (PowerShell 7.4+), the
script also limits stalls between body reads to 30 seconds. This is not a
total deadline: a response that keeps making progress can take longer.

A transport exception stops the round. Preserve `<phase>-<round>.json`
in the private state directory. Its failed `gateway transport` check and
`transport_failure` give the request ordinal, method, path, completed check
count and `ambiguous_mutation`. The script does not credit or retry that
request. This differs from retrying a returned but not yet consistent read;
the HTTP stack may also retry a dropped GET independently.

If `ambiguous_mutation` is true, **do not repeat the write or rerun the
round**. Reconcile the authority and data read-only. Current state cannot
prove an earlier acknowledgement. Save any new reader round in a separate
directory. If the cut requires one exact position, check every response:
even a successful round can straddle two published sequences. Keep the
original result. These setup checks do not replace continuous sampling.

### Sequence

`$rg='vlite-ha-delivery-1212-46b476'; $o=<OutDir>; $ha=<repo>\deploy\azure-container-apps\ha`

1. **Bootstrap.** `az containerapp job create -g $rg -n ha-sa-boot-init --yaml $o\boot-init.json`, then
   start it and wait for Succeeded. Save the single `VLITE_FIXTURE_TOKENS {...}`
   log line to a private `tokens.txt`.
2. **Writer.** `az containerapp create -g $rg -n ha-sa-w-46b476 --yaml $o\writer.json`.
   It is ready when `maintenance-driver.ps1 -Step status` shows head epoch 1.
3. **Route.** Create and start `ha-sa-boot-route`; expect `VLITE_FIXTURE_ROUTED`
   with the reader URL (read_routing `readers`).
4. **Reader, then gateway.** Create both from `reader.json` and `gateway.json`. The reader log must
   show `reader_apply_enrolled`, then `reader_apply_applied`.
5. **Data.** `pwsh -File assert.ps1 -GatewayUrl <gatewayUrl> -TokensFile tokens.txt -StateDir <evidence>`
   with `-Phase seed`, then `-Phase churn`, then `-Phase reader -Round 1`.
6. **Manual maintenance.** Run `pwsh -File $ha\maintenance-driver.ps1 -ConfigPath $o\driver.psd1 -Execute -Step ...`,
   using one `-OperationId <32 lowercase hex>` for the whole cycle:
   - `status` (record epoch E and revision R);
   - `freeze -ExpectedEpoch E -ExpectedRevision R`;
   - `stop-writer`;
   - `run`;
   - `start-writer`;
   - `finalize`.
   Omit `-Execute` to print each command first. The abort path is `abort`,
   which resumes the original source after an aborted stop. Save the
   `finalize` output: its `finalized` journal must name the requested
   operation and successor epoch. For both cycles, the local runner checks
   the `compacted` outcome, unchanged sequence and exact source minus
   candidate byte count (at least 64 KiB reclaimed). Other records in the
   report cannot supply the journal's `reclaimed_bytes`.
7. **Verify.** Run `assert.ps1 -Phase verify -Round 1`, then `-Phase reader -Round 2 -MinReaderEpoch <new epoch>`.
   Also record:
   - reader `restartCount` unchanged;
   - reader log `reader_apply_rollover` (not `..._refused`);
   - `driver -Step observe`.
8. **Scheduled maintenance.**
   1. Run `assert.ps1 -Phase churn -Round 2`.
   2. Run `driver -Step schedule -Execute`, which creates `ha-sa-maint-sched`.
   3. Wait for one execution with `{"scheduled":"started","stage":"finalized"}`
      and positive reclaimed bytes.
   4. Run `verify -Round 2`, then `reader -Round 3 -MinReaderEpoch <new epoch>`.
   5. Run `driver -Step unschedule -Execute`. It deletes the owned Job once and
      then confirms absence with a read-only job list. A failed delete, failed
      readback or a Job still listed is reported as an unknown outcome and is
      never retried; run `driver -Step observe` before rerunning unschedule.

## RBAC boundary

- **Scheduled Job (`ha-sa-maint-sched`):** makes no ARM calls. It uses the
  Blob freeze/handoff, NFS file locking (`<db>.maintenance.lock`) and ACA's
  automatic restart of the frozen writer. Its UAMI needs only:
  - AcrPull;
  - Storage Blob Data Contributor on the archive/coordination containers;
  - the NFS mount.
  Do NOT grant it Container Apps or RG roles.
- **Manual cycle:** only the operator running `maintenance-driver.ps1` needs ARM
  actions:
  - `Microsoft.App/containerApps/read` and `write` (stop/start, revision
    deactivate/activate);
  - `Microsoft.App/jobs/read`, `write`, `start/action` and
    `executions/read`;
  - `Microsoft.App/managedEnvironments/join/action`.
  All of these are scoped to the fixture RG and given to the operator
  principal, not the workload UAMI. The parent alone grants any such role.

## Deviations (do not over-claim)

- **Shared identity:** one shared UAMI serves every role (writer, reader,
  gateway, Jobs).
- **Reader control access:** the reader's control access is the operator
  control target bound to the reader client. This is NOT DD-009 reader
  permission or a store-bound projection.
- **Not freshness proof:** this run is not production serving-freshness proof,
  and does not activate DD-009 tenant readiness.
- **Audience:** `ReaderAudience` must equal `WriterAudience`.
- **Restart stand-in:** local runs replace ACA's restart with a restart loop and
  use loopback http.
- **Not proved here:** storage or host power loss, cross-host failover,
  constant gateway replica membership under ACA autoscaling or any
  production schedule (none is authorized). The writer restarted in the
  `7a3e78cb` run below and in the [plaintext and encrypted `aa558f78`
  runs](../../../../docs/HA-ACA.md#standalone-writerreader-fixture).
  These observations are specific to those deployments, not an ACA restart
  guarantee or qualification of later images. The `aa558f78` encrypted run
  predated `-Encrypted` and used a private post-render edit.
- **Dashboard sessions:** they do not survive a writer restart (documented, not
  asserted).

## Live ACA qualification record (7a3e78cb)

On 2026-12-14 the parent session ran this fixture once in the TEST
subscription `82506e98-9fdb-41f5-ab67-031005041a26`. The run used source
`7a3e78cbc3e0cd7a04b854c016a5b20f01da9a72` and image
`sha256:809de1f75550c959981256320b9678f7513e30a61b8e42f84c27ebcc0a02454b`
(binary SHA-256 `5f2f518e…dd34`). It is an isolated nonproduction record. It
does not qualify any later commit, the integrated image, or production.

Results:
- **Manual cycle:** epoch 1→2. The journal finalized `compacted` and
  reclaimed 1231573 bytes.
- **Scheduled cycle:** a real ACA cron execution (06:30Z, `Succeeded`) took
  epoch 2→3. It reclaimed 1253171 bytes. The writer replica was restarted by
  ACA exactly once (`restartCount` 0→1).
- **Lineage:** installation and lineage stayed unchanged across both cycles.
- **Seed and churn assertions:** they passed in every phase.
- **Reader rollover:** the reader answered every reader-phase read itself, at
  epochs 1, 2 and 3. That was 26, 27 and 28 responses, with zero gateway
  fallbacks. The reader never restarted.
- **Control state:** three Blob control-route readbacks showed it unchanged at
  generation 3.

Recorded failures, kept rather than replaced:
- **Gateway membership:** the strict post-cron check that the gateway replica
  identities were unchanged failed. ACA events show HTTP-metric scale-in 4→2
  before the cron and scale-out 2→4 after it. The accepted follow-up proves:
  - the reader and the two surviving gateway replicas did not restart;
  - the new gateway replicas had zero restarts.
  It does not prove constant gateway membership.
- **Unschedule:** the Job was deleted, but the CLI wrapper then falsely
  rejected the empty successful output. Absence was confirmed by an
  independent read. The wrapper is fixed in a later commit; that fix is
  covered by tests, not by this live run.

Cleanup passed:
- the fixture apps, Jobs, Blob prefixes, NFS share and mapping are removed;
- the private state is removed;
- the shared foundation (10 resources) is retained.

Limitations remain: a shared identity, the operator control projection for the
reader, Azure Files power-loss durability unqualified, and production
activation still `serving_freshness_unproven`.

## Local-topology record (7eec2a8d)

On 2026-12-14 the parent session built the Linux image of source
`7eec2a8d3f854d0a4d868cd9ff9884dfd1bcd49b` (binary SHA-256
`516602e41f11e002a9e90fdd976d327d96ad6467693723c698c4a189a7ed5f39`). It then
ran `local-topology.py` with the binary extracted from that image, as host
processes rather than in running containers (run `d274f503`). The run
passed 54 checks with 0 failures.

What the run showed:
- **Manual cycle:** epoch 1→2, finalized and `compacted`, reclaiming 1231573
  bytes.
- **Scheduled cycle:** epoch 2→3, finalized and `compacted`, reclaiming
  1253171 bytes.
- **Identity:** installation and lineage stayed unchanged.
- **Reader:** at epochs 1, 2 and 3 there were 26, 27 and 28 reader-backed
  reads. The reader process stayed the same and there were no gateway
  fallbacks.
- **Control route:** three live Blob readbacks showed it unchanged at
  generation 3 with `read_routing` set to `readers`.
- **Parent cleanup gates:** every cleanup flag was set. No owned processes,
  container or run directory remained.

An earlier attempt (run `422d72fb`) is preserved as `failed` with the error
`cleanup incomplete`. Every cleanup flag in that run was true. The parent's
own wrapper had dropped cleanup's boolean return; with the corrected wrapper,
a fresh retry passed.

The parent session also started the actual 7eec2a8d API container, with an
ephemeral token and no network (`--network none`). It returned HTTP 200, ran
as user 10001:10001, and the database was owned by 10001:10001. The binary
SHA-256 matched the one above, and the exact container was removed afterwards.
The evidence file is `ha-7eec2a8d-parent-container-smoke-authenticated.json`
(SHA-256 `bfd928c36077b90350e9d99354d7aaec149b1c85bf3eca935a014ee37b8f8307`).

The container's default refusal when no auth is configured is preserved as a
separate result, in `ha-7eec2a8d-parent-container-smoke.json` (SHA-256
`76fb9507de658f32d76d71c84a1d4b58e3643640a912c27e0a6cafa9a002f6a0`). It is not
reclassified as a pass.

This smoke test proves only that the container starts as non-root. It does not
qualify the HA container topology.

The parent session then ran a container-topology adapter,
`ha-container-topology.py` (SHA-256
`a113634743b03879861e56946812cf1feedecf471ee901a416fd5310d0288ad7`), with the
same 7eec2a8d image. The writer, reader, gateway, bootstrap and maintenance
steps all ran inside non-root containers. All 78 topology checks passed, and
all 7 parent gates passed.

What the run showed:
- **Manual cycle:** epoch 1→2 at sequence 18, reclaiming 1231573 bytes.
- **Scheduled cycle:** epoch 2→3 at sequence 32, reclaiming 1253171 bytes. An
  immediate retry was skipped.
- **Reader:** rounds 1, 2 and 3 produced 26, 27 and 28 reader-backed
  responses, with zero fallbacks.
- **Unchanged containers:** the actual reader and gateway container IDs,
  server PIDs and `StartedAt` times did not change.
- **Live Blob control:** generation 3, epoch 1 and the ETag were unchanged.
- **Cleanup:** all 19 API containers were removed, along with the exact
  Azurite container, the clients and the owned directory. The parent checked
  this independently.

The evidence is `ha-7eec2a8d-parent-container-topology.json` (SHA-256
`04b79e34ee06d6cc45664c60ec76f5ce4c3c81b4e42298dd004a4c2991b83d37`) and
`.parent-gates.json` (SHA-256
`668ea7715c0f098c13c38280caea2b3849b098b1b232edafe8e70a5c8b1d1261`).

This run used the host network, Azurite and a native bind directory. It does
not qualify ACA, NFS, a genuine cron trigger, the final image or production
freshness.

This is intermediate local evidence for 7eec2a8d only. It is not ACA
qualification, and it does not qualify the final image. The evidence is in
the parent session's files, as `ha-7eec2a8d-parent-retry-topology.json` and
`.parent-gates.json`.

## Container-topology record (2f1cdf61, merged image)

The parent session checked out published commit
`2f1cdf6138f43e6bf8bcc06e81283681db16fb7d` in a new, clean detached
directory and built the API image from it. That commit includes provisioning
checkpoint 6290a0c6.

Build identity:
- Image: `sha256:9ca80a3782c906cf9d9f94c44500ec85acc74f592188979a57b19044a6a4ba95`.
- OCI config, from the build output:
  `sha256:bc675992f9762ad9021ce93e52d61560652ad2c5f2a5b9ddac7b6e176add7baa`.
- Binary SHA-256:
  `0309096a30437809bc50efdb2fe9c25a90fbc48d49ec73d36ea8ec612a21cc72`.

The parent then ran the unchanged `ha-container-topology.py` adapter as run
`4caae1f4`, with every component in actual containers. All 78 checks and all
7 parent gates passed.

What the run showed:
- **Manual cycle:** epoch 1→2 at source and candidate sequence 18, reclaiming
  1231573 bytes.
- **Scheduled command:** epoch 2→3 at sequence 32, reclaiming 1253171 bytes.
  An immediate replay was skipped as `recently_maintained`.
- **Reader:** rounds 1, 2 and 3 produced 26, 27 and 28 reader-backed
  responses, with zero fallbacks.
- **Unchanged containers:** the actual reader and gateway container IDs,
  server PIDs and `StartedAt` times did not change.
- **Runtime identity:** UID 10001 and the binary were verified at every phase.
- **Live control:** generation 3, epoch 1 and the ETag were unchanged.
- **Cleanup:** all 19 API containers, Azurite, the clients and the owned
  directory were cleaned up. An independent check confirmed the API containers
  and directory were absent, and the checkout stayed clean.

Evidence files, in the parent session's files:

| File | SHA-256 |
| --- | --- |
| `ha-2f1cdf61-parent-container-topology.json` | `d914b2add7888ddb6cba3f8a794124d897de2bb303acb97f76c5dd59542436fc` |
| `.parent-gates.json` (companion) | `668ea7715c0f098c13c38280caea2b3849b098b1b232edafe8e70a5c8b1d1261` |
| `image-build.log` | `2c41f9c05ceafd3197af66f00bc4fb96cbbdd9de63991f17ca17ea3987e570f8` |

A run log (`.log`) is also kept.

This validates the merged image locally only. It does not cover pending
provisioning automation, the final image, ACA or NFS, a real cron trigger, or
production freshness. Existing production refusals remain in place.

## Integration record: provisioning checkpoint 6ff41680

This branch merges provisioning checkpoint
`6ff41680c9b356acaa0d309619dc2b4ff7eb9ec8` without conflicts. After the merge,
`src`, `tests`, `site` and the Cargo files are byte-identical to that
checkpoint.

What the checkpoint changes:
- **Encrypted creates:** `ready` now refuses an encrypted create unless both
  of these hold:
  - writer-key delivery provenance is bound to that operation's own verified
    published seed;
  - a launch of the writer that carries that provenance is observed.
- **Unencrypted creates:** they must carry no provenance.

What it does not prove: seed installation in the writer, runtime receipt of
the key, or production freshness.

The parent session independently ran Linux tests on a clean checkout of
`6ff41680`:

| Test selectors | Passed / failed / ignored | Log | Log SHA-256 |
| --- | --- | --- | --- |
| custody and ready | 23 / 0 / 0 | `ha-6ff41680-parent-custody-ready-linux.log` | `ebf2e533ec3bd815cfb2579caca77377f751b286971ee3fbbe7e48766aec6f14` |
| ready composition, activation, runtime lock and REST ready | 13 / 0 / 0 | `ha-6ff41680-parent-ready-composition-linux.log` | `93b7b51047d73d1d72a96eb83d27a7897bc92a82df5b0b8416c6a98ab610f6f0` |

These are intermediate results. No new image or ACA qualification was run.

These checks ran on the merged tree `4ac5ccc4`, which is published as
`8ded994e` with these docs added. All of them passed:

| Check | Result |
| --- | --- |
| Linux `cargo test --locked --features server --lib -- server::tenant_provisioning server::gateway server::credentials` | 1469 passed, 0 failed, 4 ignored |
| `cargo test --locked --features server,mcp --test graph_surface_parity` | 7 passed, 0 failed |
| `cargo clippy --locked --features server --all-targets -- -D warnings` | clean |
| `maintenance-driver.test.ps1` | passed |
| `test.ps1` | passed |
| `disposable-writer-template.test.ps1` | 196 refusals |
| `s8-ordinal.test.ps1` | 232 checks |
| `qualify-disposable-writer.test.ps1` | 5976 checks |
| `build_site_docs.py` | 44 docs rendered |
| `tests/api_reference.py` | 954 items |

Limitations:
- **Evidence form:** the results are filtered console output, not retained
  full logs. The parent session recovered the commands and results into
  `ha-8ded994e-integration-execution.json` (SHA-256
  `424a185ff70dc3d7d89196c96d6d9b9d92c4a58c25faf3d73593b3d56d4f2ec3`). That
  file is not an independent rerun.
- **Not run:**
  - the full Linux lib suite and Windows cargo tests
  - the Azurite tests
  - the dashboard, site-link and diagram checks; those files are unchanged
    from `6ff41680`
  - any image build or container, topology or ACA run

## Control/seed baseline record (2f1cdf61 image, fixture 9a2132cd)

The parent session ran an actual-container control and Azurite fixture
(run `9a2132cd`) on the accepted `2f1cdf61` image
`sha256:9ca80a3782c906cf9d9f94c44500ec85acc74f592188979a57b19044a6a4ba95`.
All 26 checks passed.

What it showed:
- **Control container:**
  - It served with native, verified TLS and ran as UID 10001.
  - A REST create and its replay, authenticated with `admin_token`, succeeded
    and were audited.
  - The private original state stayed unchanged.
- **Seed CLI while control runs:** a separate seed CLI run was refused with
  `admin_dir_busy`. The control container ID, server PID and start time
  stayed unchanged.
- **Seed CLI after control is explicitly stopped:**
  - Seed publication and its replay succeeded identically.
  - The CLI audit actor was `cli:tenant-deployment`.
  - The OD-002 and activation refusals were retained.
  - No checked response or audit entry contained the original key or token.

This demonstrates the restart-free gap at baseline: seeding currently requires
control to be stopped. It does **not** close that gap.

The run's first attempt failed an unauthenticated OpenAPI assertion because of
fixture setup. That evidence is preserved as baseline-a, and the corrected
authenticated read passed.

All 7 containers and the owned work directory were removed, and the parent
independently verified their absence. There was no Azure work and no new image.

The parent session's files are in
`C:\Users\mahpate\.copilot\session-state\46b47623-8544-48a4-a35e-453a8af167f1\files`:

| File | SHA-256 |
| --- | --- |
| `ha-2f1-control-seed-baseline-c.json` | `cf618ae877a733c6d1a649dc51b5d29b707123a6be03837fa568547eae1c5929` |
| matching `.log` | `a97c3d62035d89e756253ed4ec4d3f326a73dcd6f7b047760ddaff083ff545e6` |
| `ha-control-seed-baseline-c-2f1.py` (the preserved script for this run; the working runtime script has since changed) | `3d227214fd35f8b563a8e4355907ef63d00ef39e18e4318b8efd89b4c2a495b5` |

## Integration record: provisioning checkpoint 257fa324 (in-process seed/key routes)

This branch merges provisioning checkpoint
`257fa324dd5112b827081d510625b3c4da6ed249` as merge commit `c83fc95e`, with
no conflicts. After the merge, `src`, `tests`, `site`, `docs/API.md` and the
Cargo files are byte-identical to that checkpoint.

The checkpoint adds two admin routes:

- `POST /v1/admin/tenant-deployment-operations/{operation}/seed-writer`
- `POST /v1/admin/tenant-deployment-operations/{operation}/deliver-writer-key`

They do the same work as the CLI verbs, in the serving process and under the
admin directory that process already holds locked:

- **No restart:** a second process is not needed, so control does not stop.
- **Request binding:** the body is `{"deployment_id"}` only. A deployment
  that does not link the create named in the path gets 409
  `deployment_operation_mismatch` before anything changes.
- **Audit:** the audited actor is the authenticated administrator.
- **Key delivery:** it authenticates as the server's control target
  identity. It is still refused (`create_primitive_unproven`) unless there is
  a qualified isolation boundary.
- **Refusals kept:** `install` (OD-002) and `activation` are always refused.

The checkpoint also adds a positive encrypted `ready_create` composition
case, on the delivered, operation-bound writer. The parent session ran it as
part of its acceptance; see the record below.

The CLI verbs are still refused `admin_dir_busy` while a server holds the
admin directory.

This closes the restart-free seeding gap from the 9a2132cd baseline **in
source only**. The parent's runtime gate for it is recorded separately, in
"Parent acceptance record: restart-free seed publication" below.

My checks ran on `c83fc95e`. Each command wrote a full log to my session files
`ha-c83fc95e-checks/`, and its exit status was printed separately. The
wrappers were **not** fail-fast:

- The bash wrapper used `set -o pipefail` but not `set -e`, and chained the
  checks with `;`.
- The PowerShell loop printed `$LASTEXITCODE` without throwing or exiting.

Every printed status was 0:

| Check | Result | Log SHA-256 |
| --- | --- | --- |
| Linux `cargo test --locked --features server --lib -- server::tenant_provisioning server::gateway server::credentials` (`pipefail`) | 1471 passed, 0 failed, 4 ignored; exit 0 | `2fefe9ca6f99212cec086e517e8e7a882a4b71840596293cf8f21bdcc8bbbcaf` |
| `cargo test --locked --features server,mcp --test graph_surface_parity` | 7 passed, 0 failed; exit 0 | `db5ef930cea02ee7a1df43fdadd766e2e3f1aed330f9fa11443ea3456026300b` |
| `cargo clippy --locked --features server --all-targets -- -D warnings` | exit 0 | `3b8f44e3cd8b5a9c7895ca4ec121d866c5d688f09c3aeeef804c82158014e76d` |
| `cargo fmt --check` | exit 0 (empty log) | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `tests/openapi_contract.py` | OK; exit 0 | `c3fec1f077fd8e740901ee0135f259cea1b28e3bfced9e79ed94d571d7d88dc7` |
| `tests/admin_route_coverage.py` | 72 method/actions across 61 paths; exit 0 | `2995c539b316ddbbb0b407ba5232270a93e7618d27f367bf28b8cc80ea7c00de` |
| `tests/api_reference.py` | 956 items (REST 192); exit 0 | `d5ac807c20e5d01177fd2948c25f24abd5bbc41abd8383fc3394ea6c733fd0ed` |
| `build_site_docs.py` | 44 docs rendered; exit 0 | `8199321dd55f4aaaea90ac5a337bd066a6ba48e3b9d9470be2ba1d4640f14d18` |
| `maintenance-driver.test.ps1` | passed; exit 0 | `04fa238d43ab394fe64ac935fc17f73d52ff70a86e1120600ae766dab920da2c` |
| `test.ps1` | passed; exit 0 | `92e10473a658d3f913853072d81010c523cde15e921a3ac5407c33713c56431e` |

The provisioning owner reported these results for `257fa324`. They are the
owner's evidence, and I did not rerun them:

- QDW: 5976 checks passed, exit 0
- Windows: 1442 passed, 0 failed, 4 ignored
- WSL: 1466 passed, 0 failed, 4 ignored
- parity: 7 passed
- clippy and fmt: clean
- four Python checks
- 956 API items

Not run on the merge:

- QDW (the source is identical to `257fa324`)
- the full Linux lib suite and Windows cargo tests
- the Azurite tests
- the dashboard, site-link and diagram checks
- any image build or container, topology or ACA run

Still unproven or refused: seed installation (OD-002), runtime receipt of the
key, reader secret delivery, and production activation and freshness
(`serving_freshness_unproven`).

## Parent acceptance record: restart-free seed publication (257fa324, run b73cd8c9)

The parent session qualified checkpoint
`257fa324dd5112b827081d510625b3c4da6ed249` on its own. This record is copied
from the parent handover section "December 14: restart-free seed publication
independently qualified". I did not rerun any of it, and the files listed are
in the parent session's files.

**Source tests.** These ran on a clean detached Q: checkout of exactly
257fa324:

- 39 focused Linux tests passed, 0 failed, 0 ignored.
- They cover custody, both new Linux tests, readiness and activation
  composition, and runtime lock and authentication.
- Full output: `ha-257fa324-parent-runtime-readiness-linux.log`, SHA-256
  `ff5402160f63137dcd4e27aca4464a44eb85244dd6af57935bc884ceecc482ac`.

The owner's report, including QDW 5976 with exit 0, is kept separately in
`ha-257fa324-owner-report.json`, SHA-256
`a1206f6be1269e04400a179a98b0e34db73379af39f3bb210de01eb15be421c9`. That
report is not an independent rerun, and it is not full logs.

**Image.** The repository Dockerfile built target `api` with these settings:

- `VLITE_IMAGE_TESTS=0`
- `VLITE_IMAGE_BINS=shipped`
- the full source revision label

These settings mean the image-build test suite did not run. Pins:

- Image/index: `sha256:908970f51f7e9d3f86692f2a8d1ef4328954919c872e731fd815de1c07c9bcdf`
- Runtime manifest: `sha256:d7a784c86ed7b77dcd3a6aaebb2ae647e958a5637672fea66b1bde4a4166d9c2`
- OCI config: `sha256:69eee016bbb567c3baf647cf58caaa84e1ca43df468a1900baf8cd2d5e8c2699`
- Server binary: `f990eb01df7338e4bb5092dc171cc2e1dbdd0bd29f2741234bfd60de691bea15`
- Build artifacts: `ha-257fa324-parent-image-build.log` (SHA-256
  `3db1d3473e3dd8be5a46b20a0a857a61c3b3caf7a86530a1f01565a4891eae02`),
  `ha-257fa324-parent-image-inspect.json`, `ha-257fa324-parent-image.id` and
  `ha-257fa324-parent-binary.sha256`.

**Runtime run.** The unchanged isolated runtime fixture passed 47 of 47
checks in run `b73cd8c9`. It is not a weakened harness: the fixture hash
(`66e05a79...`) and the imported plumbing hash
(`eef5a9b874feb858705d882a9f8807671b0e334cd198273622625813d02f7103`) are the
same as in the 2f1 runtime run that failed first.

What the run showed:

- **Seed publication:** the real authenticated `seed-writer` POST succeeded,
  and a replay gave the same result.
- **No restart:** the control container's ID, PID and start time stayed the
  same at four points: before create, after a refused CLI call, after REST
  publication, and after the replay.
- **Request refusals:** both stage routes refused unauthenticated, read-only,
  unknown-field and operation-mismatch requests.
- **Key delivery:** without a qualified isolation boundary, it stays refused
  `create_primitive_unproven`.
- **CLI:** both standalone CLI verbs still return `admin_dir_busy`.
- **Secrets:** the original key is retained, and the audit records the
  authenticated actor. Captured responses, CLI output and the audit contain no
  key material or bearer tokens.

Evidence:

- `ha-257fa324-control-isolated-runtime.json`: SHA-256
  `eeeb2a7dccb28b05ac17df9af0704328da4da0f35911f19d077a33e98163ded5`
- the matching `.log`: SHA-256
  `85f4f4b4f086d0b769ced39c6a6ca2c8f45299577367b481a008788c4c08e17f`

Cleanup succeeded. The parent checked separately that all session-labelled
containers and networks, and `/tmp/ha-control-runtime-257fa324-46b476`, are
gone. No Azure operations were done.

**Scope.** This closes, locally, the restart-free seeding gap shown by the
9a2132cd baseline. It qualifies only local restart-free seed publication and
the refusal behavior.

It does not qualify:

- live ARM key delivery
- validator trust bootstrap
- reader lifecycle or reader secret delivery
- writer-mount installation
- ACA operation
- the final integrated image

OD-002 and `serving_freshness_unproven` are still enforced.

## Integration record: provisioning checkpoint b4862de5 (automatic validator signer custody)

This branch merges provisioning checkpoint
`b4862de579f0f38affaba244eb87ef8d42670320` as merge commit `4601bd0c`, with
no conflicts. After the merge, `src`, `tests`, `site`, `docs/API.md`,
`docs/projects`, `build.rs`, `.cargo` and the Cargo files are byte-identical
to that checkpoint.

**What the checkpoint adds:** with Linux admin custody, provisioning now
generates one Ed25519 validator signer per tenant automatically.

- **Key file:** `tenant-validator-<tenant>.key` in the admin directory. It
  holds a binding tag and the seed, and must be private, single-link and of
  the exact length.
- **Public record:** a create-only record,
  `<ops prefix>/validators/<tenant>.json`
  (`vlite.validator-signer/1`), commits the public key.
- **Refusal instead of regeneration:** if the key is lost, replaced or
  tampered, or its record does not match, the request is refused with 409
  `validator_signer_custody_unproven`. A new key is never generated.
- **Crash recovery:** a crash between writing the key and writing its record
  is completed on the next call.
- **Ready report:** it now includes `validator_key` (`{kid, public_key}` or
  null).
- **Signer precedence:** an explicit `validator_signer_file` still wins and
  is `required: true`, so a rejection refuses. The automatic signer is
  `required: false`: a rejection leaves the proof unauthenticated, and only a
  200 authenticates it.

**What it does not do:**

- It does not deliver writer trust. Provisioning cannot install the public
  key into the writer bundle, so default readiness stays unauthenticated
  until an operator adds that key.
- It does not unblock activation.
- `install` (OD-002), `activation`, `create_primitive_unproven` and
  `serving_freshness_unproven` are all still refused or reported as before.

The parent independently accepted `b4862de5` for the **targeted validator
slice only**:

- **Checkout:** an immutable, clean checkout of the exact SHA at
  `Q:\Temp\vlite-ha-validator-b4862de5-46b47623`.
- **Command:** Linux
  `cargo test --locked --features server --lib -- server::tenant_provisioning::admin::tests::custody server::tenant_provisioning::tests::epic_004 server::tenant_provisioning::ready::tests`,
  run under `set -euo pipefail` with `tee`. The outer PowerShell got WSL
  exit 0.
- **Result:** 188 passed, 0 failed, 0 ignored, 4422 filtered out. Diff-check
  passed.
- **Parent files:**
  - `ha-b4862de5-parent-validator-linux.log`, SHA-256
    `ccadba503a57c5f9efab8ab042bfe42829edab42e913c670a458d7b0864c5a27`
  - `ha-b4862de5-parent-validator-qualification.json`, SHA-256
    `cb74d5d45a720c1e4eca1c528c4525240bb47663341b2272b3cda950fb4de7c7`

That acceptance is **not**:

- a full-suite run
- a failing-first run
- a new image or runtime run
- acceptance of writer trust

Earlier image and runtime acceptance (`7eec`, `2f1cdf61`, and `257fa324` run
b73cd8c9) applies to its own source. It does **not** carry over to this
changed source. No new image was built for this intermediate checkpoint.

My checks ran on `4601bd0c`, using genuinely fail-fast wrappers. Logs,
statuses and wrappers are in my session files `ha-4601bd0c-checks/`.

- **Linux:** `linux-checks.sh` uses `set -euo pipefail` and an `ERR` trap,
  and writes `START`/`EXIT` lines to `status.txt`.
- **Windows:** the PowerShell wrapper uses `$ErrorActionPreference='Stop'`,
  writes `START`/`EXIT` lines to `win-status.txt`, and throws on the first
  nonzero `$LASTEXITCODE`.

Two first attempts failed because of wrapper mistakes, not the product. Both
were stopped by the fail-fast logic, and their evidence is kept:

- The Linux attempt exited 127 because `cargo` was not on `PATH` in the
  non-login shell (`status-attempt1-cargo-not-on-path.txt`).
- `test.ps1` exited 64 because I gave pwsh the wrong path
  (`test.ps1-attempt1-wrong-path.log`, `win-status-attempt1.txt`).

After fixing only the wrappers, every check passed:

| Check | Result | Log SHA-256 |
| --- | --- | --- |
| Linux `cargo test --locked --features server --lib -- server::tenant_provisioning server::gateway server::credentials` | 1472 passed, 0 failed, 4 ignored; exit 0 | `74d8aa229bd4ad1bc99919f80e18b64e9173c6420e4b380cd62e70d9c577c1f0` |
| Linux `cargo test --locked --features server,mcp --test graph_surface_parity` | 7 passed, 0 failed; exit 0 | `ce0cc2c4aa8265bada9df9e6acc7fe721eeaa69d49a2057bbddf3d450d1569c6` |
| Linux `cargo clippy --locked --features server --all-targets -- -D warnings` | exit 0 | `afeb6de3a7fa66233cb55f436dfb1b0f01212d9f671737a521d8cf1a459b514a` |
| Linux `cargo fmt --check` | exit 0 (empty log) | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `tests/openapi_contract.py` | OK; exit 0 | `31975e7eecf0ed24ccda2469dc016e996e0b2f0ee678c8fd2db30eb808fd414f` |
| `tests/admin_route_coverage.py` | 72 method/actions across 61 paths; exit 0 | `2995c539b316ddbbb0b407ba5232270a93e7618d27f367bf28b8cc80ea7c00de` |
| `tests/api_reference.py` | 956 items (REST 192); exit 0 | `d5ac807c20e5d01177fd2948c25f24abd5bbc41abd8383fc3394ea6c733fd0ed` |
| `build_site_docs.py` (scratch output removed) | 44 docs rendered; exit 0 | `fd56a034de5886cd6804e747e279029bc136eb3973d8d6c3d6453faeb3ae3139` |
| `maintenance-driver.test.ps1` | passed; exit 0 | `04fa238d43ab394fe64ac935fc17f73d52ff70a86e1120600ae766dab920da2c` |
| `test.ps1` | passed; exit 0 | `92e10473a658d3f913853072d81010c523cde15e921a3ac5407c33713c56431e` |
| `qualify-disposable-writer.test.ps1` (pins `admin.rs` lines, which changed) | exit 0; `qualify-disposable-writer: 5976 checks passed` | `ec76d488fa92968f310937e06936275571f844cf0adf7a95041277bdcc86e717` |

Wrapper hashes: `linux-checks.sh`
`e82c0cef9b177d554134d336c3762537f75d5d87f7c857f7d0b18ec94a70c7f0`; final
`status.txt` `e1534df0fee328cd77f20db619cb1281a5d73098381d4fbe836026d6f9f78961`;
final `win-status.txt` (ends `ALL_OK`)
`d3c09629422dae56f81831de0add68d18163ea04986c7815a3beb2c72d820635`.

Not run on the merge:

- the full Linux lib suite and Windows cargo tests
- the Azurite tests
- the dashboard, site-link and diagram checks
- any image build or container, topology or ACA run

Still unproven or refused:

- seed installation (OD-002)
- runtime receipt of the key
- validator public-key delivery into the writer bundle
- reader secret delivery
- production activation and freshness (`serving_freshness_unproven`)

## Parent evidence record: seed open-file placement probe (ext4 vs ACA NFS)

The parent session qualified the Linux placement primitive behind seed
installation on its own. Its probe mirrors `seed.rs::create_unplaced` and
`seed.rs::name_opened` from source `257fa324`. **This is not production
qualification**, and it is not an installer run.

The probe, `evidence/seed-openfile/verify-ha-seed-openfile.py`, is reusable.
Run it as root inside a Linux container:

`python verify-ha-seed-openfile.py --target <canonical dir> --expect-filesystem <ext4|nfs4> --run <8 hex>`

As root, the parent only:

- checks the mount type from `/proc/self/mountinfo`
- creates and chowns a run directory
- runs the checks in a UID/GID 10001 child

The child runs seven stages:

1. `identity_and_mount`
2. `open_unnamed_tmpfile` (`O_TMPFILE`)
3. `write_and_sync_exact_bytes`
4. `existing_destination_refused`
5. `name_opened_file` (`linkat` through `/proc/self/fd`)
6. `repeat_link_refused`
7. `directory_sync_and_close`

The parent then removes only the files it expects, after checking them, and
prints a `VLITE_SEED_OPENFILE_REPORT=` line.

Results. Both runs used image
`docker.io/library/python@sha256:e123d49d13f666b842ae2b925bf30703910481c67c89edc0a6b42e09d2b2168d`:

| Run | Filesystem | Result |
| --- | --- | --- |
| `8a21d4f0` (local Docker) | ext4, UID/GID 10001 | all 7 stages passed; directory removed |
| `a936b5f2` (synthetic ACA job `ha-seed-openfile-a936b5f2`, test subscription, resource group `vlite-ha-delivery-1212-46b476`, NFS Azure Files volume `maintenance-nfs`) | nfs4, UID/GID 10001 | `identity_and_mount` passed; `open_unnamed_tmpfile` failed with errno 95 `EOPNOTSUPP`; child exit 1; directory removed |

On the NFS run, `linkat` was never attempted. Stages 3 to 7 are listed under
`nfs_not_attempted`.

Cleanup:

- The probe job is absent afterwards.
- The pre-existing maintenance job `ha-maint-nfs-46b476` was preserved: the
  `jobs-before` and `jobs-after` inventories are identical.
- The local directory was removed.

**Conclusion:** the current Linux seed placement primitive is unsupported on
this actual ACA NFS mount, because `O_TMPFILE` fails before `linkat`. This
rules out the current installer, unchanged, on that mount. It does not rule
out every possible installer.

OD-002 stays refused. The evidence covers only synthetic, single-client
syscall observations. It does not cover:

- the complete Rust installer
- placement authority
- power loss
- multiple clients
- production

**Harness history (kept on purpose):**

- The first create attempt was rejected with ARM `MismatchingResourceName`,
  because the copied job request still had the old name
  `ha-nfs-probe-46b476`.
- Inventory then showed no new job. Only `request.name` was corrected.
- See `ha-seed-openfile-first-create-error.json`. The first NFS log fetch,
  `ha-seed-openfile-nfs.log`, has only connection lines. The report is in
  `ha-seed-openfile-nfs-second.log`.

**Evidence files:**

- All files in `evidence/seed-openfile/` are committed byte-for-byte as the
  parent recorded them. Line endings are not normalized, because the
  directory `.gitattributes` sets `* -text`.
- Each committed blob's SHA-256 equals the parent's recorded hash. The
  binding manifest, `ha-seed-openfile-qualification.json`, is
  `560423cc8e5a68f4c798d8f8846d501bd805fa533bfa0688bff14399a0159422`.
- The probe input was recorded with **CRLF** line endings: 8861 bytes and
  201 CRLF lines. Its SHA-256 is
  `ef85c7bf5e0e7d65082affe283dfa9b8453a6f360c7a1ec5572430975b23e683`. That
  is the value the job decoded and the value the probe self-reported as
  `source_sha256`.
- An LF-normalized copy would be 8660 bytes, with SHA-256
  `149d954e1abeff26fd776eba004eadacb9f74c772faaf240a66bb086544a64df`, which
  does not match the run. That is why the file is kept unnormalized.

Other files and their SHA-256:

| File | SHA-256 |
| --- | --- |
| `ha-seed-openfile-ext4.log` | `3bd6f0b207cc4bbd0575008994a379f212dec475a0ea0141f0b298b174f47ee9` |
| `ha-seed-openfile-nfs-second.log` | `4279f3853a9c4c6ae98079bcebd10f287f808a96cbeb87f2765e723680cc5964` |
| `ha-seed-openfile-executions.json` | `271c8de0bde7261833cd980e7520c987661a529df2d7b66da28a64548b9c4552` |
| `ha-seed-openfile-job-request.json` | `8985bbc6978104a70b65a7827e24d807cf2e0baef6518714d38206864e238c02` |
| `ha-seed-openfile-jobs-before.json` and `jobs-after.json` | `84159e3046c7a767aa2b79409cfe2bea8458b6551d22f03603e51c98711daace` |
| `ha-seed-openfile-delete-ownership.json` | `b94d4b1d432491169c4adbda2191acae2b111c610eec2569397c2657e19b875a` |
| `ha-seed-openfile-first-create-error.json` | `beec2c5d9eee6eeac7535add2301173d9adc331cbcf51a4bd50685f17a101fe3` |

Also committed, though not listed in the manifest:

- `create-intent` (no identity or secrets)
- `start`
- `job-response`
- `nfs.log` (the first fetch)

The job carried no identity and no secrets; the response shows `"secrets": null`.
## Parent evidence record: named-staging open-FD link probe (ext4 and ACA NFS)

The parent session ran a second, separate probe. It tests an alternative
placement technique for NFS, kept next to the `O_TMPFILE` failure above:
exclusive named staging, then `linkat` through `/proc/self/fd`. This does
**not** extend product or image acceptance. The probe is not product code
(`candidate_is_product_implementation: false`). The existing implementation
it is compared with is `257fa324`.

The probe is reusable: `evidence/seed-named-fd/verify-ha-seed-named-fd.py`.
Run it as root inside a Linux container:

`python verify-ha-seed-named-fd.py --target <canonical dir> --expect-filesystem <ext4|nfs4> --run <8 hex> [--link-source fd|path]`

The root parent does only the setup and runs the checks in a UID/GID 10001
child with no extra groups. The child runs eight checks:

1. `identity_and_mount`
2. `create_exclusive_private_staging_and_sync`
3. `existing_destination_refused` (the occupied destination is preserved)
4. `replace_original_staging_path`
5. `link_open_descriptor_not_replacement` (the final name is the original
   open inode, not the replacement)
6. `repeat_link_refused`
7. `quiescent_fixture_unlink_and_close`
8. `directory_sync`

All runs used image
`docker.io/library/python@sha256:e123d49d13f666b842ae2b925bf30703910481c67c89edc0a6b42e09d2b2168d`:

| Run | Filesystem | Link source | Result |
| --- | --- | --- | --- |
| `bc80ef61` (local) | ext4 | `fd` | all 8 passed; directory removed |
| `e924a71d` (local negative control) | ext4 | `path` | checks 1 to 4 passed; failed at `link_open_descriptor_not_replacement`, "Final does not identify the original open file", which is the intended inode assertion and not scaffolding; child exit 1; directory removed |
| `f7c09a2e` (synthetic ACA job `ha-seed-named-fd-f7c09a2e`, test subscription, resource group `vlite-ha-delivery-1212-46b476`, NFS volume `maintenance-nfs`) | nfs4 | `fd` | all 8 passed; execution `Succeeded`, exit 0; directory removed |

Cleanup:

- The probe job is absent afterwards.
- `ha-maint-nfs-46b476` is preserved: the `jobs-before` and `jobs-after`
  inventories are identical.
- The local containers and directories were checked independently and are
  absent.

**Limits.** This is not a production replacement:

- The existing `seed.rs::place` forbids removing a pathname. The probe
  unlinks the held staging pathname only inside its quiescent synthetic
  fixture.
- None of the following is proved:
  - race-safe staging cleanup
  - placement authority
  - OD-002 isolation
  - a production installation caller
  - multiple clients
  - crash or power loss
- The unchanged `O_TMPFILE` installer still fails on NFS.
- No product code or activation gate changed.
- A pinned Python syscall probe is not the Rust installer.

OD-002 stays refused.

**Harness corrections (kept on purpose; the files listed are in the
manifest):**

- WSL argument transport expanded the scratch variable too early, so no
  directory was created (`ext4-invocation-error.log`).
- A stdin attempt kept a trailing CR in the final argument, so both
  invocations were refused before the probe ran
  (`ext4-invocation-error-2.log`, `control-invocation-error.log`).
- Base64 transport fixed the input. The first real child was then refused
  with EACCES, because its root-owned bind parent had mode 0700
  (`ext4-parent-permissions-error.log`).
- Only that synthetic bind parent was changed, to mode 0755. Each probe
  directory stayed private: mode 0700, owned by UID 10001.

**Evidence files:**

- All files in `evidence/seed-named-fd/` are committed byte-for-byte as the
  parent recorded them. Line endings are not normalized, because the
  directory `.gitattributes` sets `* -text`.
- Each committed blob's SHA-256 matches the parent file, including every
  entry in the manifest's `evidence` list. The manifest,
  `ha-seed-named-fd-qualification.json`, is
  `4bd26cea1eabac0074325fb73a6a533e9c9e08bf2d132e629c4ccaf35d9c78d4`.
- The probe that was executed has **CRLF** line endings: 11263 bytes and
  245 CRLF lines. Its SHA-256 is
  `e7daff88a2aeee615884f133e2e559e41f7bb1ab8d45676fa93257fc05539380`, and
  every run self-reported that value as `source_sha256`.
- LF-normalized Git text would be 11018 bytes, with SHA-256
  `8681a0ae993c4a8c5a671d80e18576aa7dea072d728df20a1568a740ca569d09`, which
  does not match the runs.
- Raw logs: `ha-seed-named-fd-ext4.log`
  (`4daeaa5ce7d4ffb7fe1f531ce5d866be77ed3800b8ae388b1e45459db8019bd4`),
  `ha-seed-named-fd-negative-control.log`
  (`abcfd2b5417c383b61256bc2b9685f453867d4eb43e7aac6d33cfed0e5f113df`) and
  `ha-seed-named-fd-nfs.log`
  (`2f860c046187132ff22e951a39af00f4c3e33fd8d603f352f817a50f112dc37d`).
- The request, execution, replica, start, inventory and delete-ownership
  records are bound by the manifest. `create-intent` is committed but not
  listed in the manifest.

## Parent acceptance record: integration checkpoint 47e27187

The parent session independently accepted
`47e2718738c0fdac79081a9f886ebe69b692ad0f`. The acceptance covers the merge
composition and the local checks recorded above. It is **not** a new runtime
or image acceptance.

What the parent verified:

- All 11 log hashes in the `b4862de5` check table.
- All 32 published probe evidence blobs.

Provenance: parent files `ha-4601bd0c-integration-execution.json`, SHA-256
`fee8138a71327e94bb83abaa339c630eb4584d314b3b2a9f96aefdc9d3ccd456`.

**Nuance in the `b4862de5` record.** The inner Linux runner
(`linux-checks.sh`) was fail-fast. The outer PowerShell wrapper, however,
*printed* the WSL exit status instead of propagating it. The parent recovered
the actual `wsl` exit code, which was 0, so the acceptance does not rely on
the outer process's exit code. The wrappers for the next checkpoint (below)
propagate the WSL exit code and fail on it.

## Integration record: provisioning checkpoint 897ab16e (reader-token custody and create-time reader secret staging)

Provisioning checkpoint `897ab16e51383214d54bc6606a466d94fb7f5713` was merged
no-ff into the accepted baseline `47e27187` as
`c27779cd349e4ce30018eae1c551cd9faba347f3`. The merge had no conflicts. Its
direct parent is `b4862de5`.

On the merge, the following match `897ab16e` exactly (empty diff): `src`,
`tests`, `site`, `docs/API.md`, `Cargo.toml`, `Cargo.lock`, `build.rs`,
`.cargo` and `docs/projects`. `deploy` is unchanged from `47e27187`, so all
earlier byte-exact probe evidence is retained as it was.

**Scope, as stated by the provisioning owner:**

- **Token custody.** Each tenant gets one random reader token under the
  locked admin directory. Only its SHA-256 is committed, in a create-only
  Blob record. A lost, tampered or foreign token refuses with
  `reader_token_custody_unproven`; it is never regenerated.
- **Create-time staging.** `Arm::stage_reader_secrets` stages the exact
  checked secret set of a reader create into the bound PUT.
- **Dormant in production.** OD-006 (`profile_unsupported`) and
  `pin_scope_unproven` refuse before the adapter is built, so no reader is
  created.

What this checkpoint is **not**:

- completed reader admission, enrollment or scaling;
- live ARM delivery;
- seed installation.

Who presents the reader token is undecided. These refusals are unchanged:

- `update_fence_unproven`
- `reader_enrollment_unproven`
- `projection_freshness_unproven`
- `serving_freshness_unproven`
- writer-only routing

**Parent source qualification of `897ab16e` (independent, in parallel).**
These files are in the parent session's files directory.

- **Linux selector run.** The parent compiled a clean detached Q: checkout
  fresh on Linux and ran the tenant-provisioning selector: 1387 passed,
  0 failed, 4 ignored (Azurite cases).
  - Log: `ha-897ab16e-parent-readers-linux.log`, SHA-256
    `9ff70cef8637ef4f789b0b1d027407ff076d89f111a0fad86be473d3cfa68b32`.
  - Manifest: `ha-897ab16e-parent-reader-qualification.json`, SHA-256
    `fd172d638d32f5196e8443d8771d95cf100a34fc27095db5d83149428c6aac93`.
  - The parent's initial Linux-git guard failed before any test ran, because
    of the Windows gitdir metadata. The corrected native Windows guard is
    preserved, and both the WSL and outer exit codes were 0.
- **Container carrier run.** The exact `897ab16e` reader-token custody
  regression also passed as UID/GID 10001 inside the parent's existing
  pinned Python carrier. The container had no network, all capabilities
  dropped, a read-only root, and private ext4 storage.
  - Manifest: `ha-897ab16e-reader-custody-container-qualification.json`,
    SHA-256
    `36c8a7e180ec6e7eaf1e9a7b0e91f983fc459499ebae0464378356edc108ec6d`. It
    binds the runner, success and failure logs.
  - The first try used tmpfs storage. The existing custody filesystem
    allowlist correctly refused it.
  - This is a library-test carrier, **not** an application-image
    acceptance.

The parent hashes above were rechecked in this session. Earlier parent image
and runtime acceptances apply to their own sources and do not carry over.

The unwired sealed-placement candidate `76af4069` belongs to the provisioning
lane and is **not** part of this integration.

My checks ran on `c27779cd`. Logs, statuses and wrappers are in my session
files under `ha-c27779cd-checks/`.

- **Outer wrapper (`run-checks.ps1`):**
  - Sets `$ErrorActionPreference='Stop'` and first checks the exact HEAD.
  - Records `START`/`EXIT <rc>` for every command in `win-status.txt`, and
    exits with the first nonzero code. That includes the **`wsl` exit code
    itself**.
  - Then requires `status.txt` to end with `ALL_OK`.
  - Its own exit code is captured in `outer-exit.txt`.
- **Inner Linux runner (`linux-checks.sh`):** uses `set -euo pipefail` with
  an `ERR` trap and runs no git. The outer wrapper's Windows HEAD check binds
  the tree.

| Command | Exit | Result | Log SHA-256 |
|---|---|---|---|
| `wsl -e bash linux-checks.sh` (outer) | 0 | inner `status.txt` ends `ALL_OK` | `wsl-linux-checks.log` (empty) |
| Linux `cargo test --locked --features server --lib -- server::tenant_provisioning server::gateway server::credentials` | 0 | 1476 passed, 0 failed, 4 ignored (Azurite) | `a8b504e5d45a66a84b6f5ac1fa5ccbd4065cb47417007aac7e98ddd5281a4c1a` |
| Linux `cargo test --locked --features server,mcp --test graph_surface_parity` | 0 | 7 passed | `3d1285095efdcf455de25325baf5389f412a90568e7b5762ac6e4b82cddce422` |
| Linux `cargo clippy --locked --features server --all-targets -- -D warnings` | 0 | clean | `4d62d028833f39debc1f31b6b4a9009d4217dce6f303e4a897082d6154ac0595` |
| Linux `cargo fmt --check` | 0 | clean (empty log) | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `python tests/openapi_contract.py` | 0 | OK | `d390fe2360bdae4b11899fc14a3d6690ad83b29f32d2b786c2561066f4bf22c4` |
| `python tests/admin_route_coverage.py` | 0 | 72 method/actions, 61 paths | `2995c539b316ddbbb0b407ba5232270a93e7618d27f367bf28b8cc80ea7c00de` |
| `python tests/api_reference.py` | 0 | 956 public API items documented | `d5ac807c20e5d01177fd2948c25f24abd5bbc41abd8383fc3394ea6c733fd0ed` |
| `python scripts/build_site_docs.py site <tmp>` | 0 | built; temp output removed | `33f1e15e6fbbb7400fb22efae611385de23aea20f92346f7336f7ce0a87c6392` |
| `pwsh maintenance-driver.test.ps1` | 0 | passed | `04fa238d43ab394fe64ac935fc17f73d52ff70a86e1120600ae766dab920da2c` |
| `pwsh test.ps1` | 0 | native assertions and recording mocks passed; no Azure | `92e10473a658d3f913853072d81010c523cde15e921a3ac5407c33713c56431e` |
| `pwsh qualify-disposable-writer.test.ps1` | 0 | 5976 checks passed | `ec76d488fa92968f310937e06936275571f844cf0adf7a95041277bdcc86e717` |

Wrapper and status hashes:

- `run-checks.ps1`: `9f16ee480ec39e98c642de165ce610131741348c4c104834867565b98cea1bea`
- `linux-checks.sh`: `045172e9c97c94d2cabe582f93a6c283183e4af763938e503aa2d69c09be5ec3`
- `win-status.txt`: `d75b3490d907ed25b2f2d44b44355908ed478dffc21354a94fc2d6e0323c850e`
- `status.txt`: `e1534df0fee328cd77f20db619cb1281a5d73098381d4fbe836026d6f9f78961`
- `outer-exit.txt` (`run-checks.ps1 exit=0`): `ee3e1d62d50adb58c35770ea939bded4e89a62fe9243fcfdfd8a936f685c77f8`

**Attempt 1 (preserved, `-attempt1` suffixes).** The first inner runner
checked HEAD with git inside WSL. WSL git cannot read this worktree's Windows
gitdir pointer, so it failed before any test. The wrapper stopped on that
`wsl` exit 1 (`outer-exit-attempt1.txt`: `run-checks.ps1 exit=1`). The rerun
moved the HEAD check to the Windows wrapper only; the checks are unchanged.

**Not run for this checkpoint:**

- Windows cargo
- Azurite tests
- dashboard tours and site-link checks (no `src/dashboard` or `site` change from `897ab16e`)
- any image build, container run or ACA run

The checkpoint is source-identical to `897ab16e`, so the owner's evidence and
the parent qualifications above apply to the same source. My own runs are
local checks only, not runtime acceptance.

**Still refused or unproven:**

- OD-002 installation
- OD-006
- `pin_scope_unproven`
- `update_fence_unproven`
- `reader_enrollment_unproven`
- `projection_freshness_unproven`
- `serving_freshness_unproven`
- writer-only routing
- final image and ACA qualification

**Excluded:** the docs-only `5efd661c` and the sealed-placement candidate
`76af4069` (provisioning lane).

## Parent acceptance record: integration checkpoint 0699c873

The parent accepted `0699c873c73ee0ca2c3b5e628c6b452f83c80a04` for source
composition and the recorded checks only. It verified:

- the parents `47e27187` and `897ab16e`;
- exact source and build-input equality with the already qualified `897ab16e`;
- all 16 committed log, wrapper and status hashes;
- all 32 probe blobs and the 2 attribute files;
- the completed `c27779cd` checks with outer rc=0, keeping the first attempt's
  outer rc=1.

Manifest: `ha-0699c873-integration-qualification.json` in the parent session's
files, SHA-256 `a66ea7398a38900af8a0ea77edbdcbc03e62c0466565875266fcefc2d2c38691`.
This accepts no new runtime, image, installer, encryption or freshness behavior.

## Integration record: R-WAUTH-READER-ADOPTION (current generated reader template)

Implemented on `0699c873` at `acfeb2b7625e645e6a374dcca71eff077aadcda3`. Only
the reader sections of `aca.rs` and `arm.rs` changed, plus `reader_inputs.rs`,
one `worker/readers.rs` Spec literal, `secret_projection::declared`, and tests.

**What changed:**

- `tests/fixtures/ha/reader-template-g7.json` is the actual
  `New-VLiteHaReaderTemplate` output. `test.ps1` regenerates the template and
  compares it with the fixture.
- `aca::reader_delivery` accepts the legacy `reader_layout` exactly, or exactly
  `reader_token_layout`: that layout plus the `vlite-token` Secret volume, which
  projects only `backend-token-g<N>` as `backend.token` at `/run/vlite-token`.
- The reader's arguments admit `--token-file` only at
  `/run/vlite-token/backend.token`, and only with that volume. A reader takes
  its token from exactly one source; never also `VLITE_AUTH_TOKEN`.
- The four projection-witness env values are checked as one binding (deployment
  grammar, the owned app and the generation). They are removed only from the
  copy that `parse_reader` runs the secret screen on; the retained profile and
  every digest keep the original body, env included.
- The fixture comparisons in `test.ps1` use `[string]::Equals(..., Ordinal)`.
  `-ceq` ignores U+00AD and U+200D, so a fixture `backend-token-g7` followed by
  U+00AD passed. Negative controls append each mark to a fixture secret name and
  to the app name, and must be refused.
- The token's secret is named for delivery and staging only, and is outside the
  projection and readiness digests. `ArmClient::stage_reader_secrets` refuses a
  token reference that differs from the delivered token.
- `reader_inputs::generate` emits the same shape when given a projection
  deployment ID. It refuses a token reference other than `backend-token-g<N>`
  and an invalid binding.
- The legacy pre-W-AUTH layout and the `VLITE_AUTH_TOKEN` secret-reference
  profile are unchanged and still accepted.

**Tests:**

- `the_current_generated_reader_template_resolves` resolves the fixture and
  checks the secret names, that the token is excluded from the approval's
  delivery, generator equality with the fixture, and g8. It also checks that a
  foreign-app binding and a legacy-token approval are refused.
- `the_current_template_refuses_every_token_or_binding_deviation` covers 24
  resolver and 4 generator negatives with exact codes.
- **Failing-first:** with token-layout acceptance removed from `reader_delivery`,
  both tests failed on assertions (7 passed, 2 failed), and the restore was
  confirmed by source grep. With the fixture changed from g7 to g8, `test.ps1`
  failed (exit 1) on the volumes comparison.

**Checks on `acfeb2b7`.** These are fail-fast wrappers in my session files
under `ha-rwauth-checks/`:

- The PowerShell wrapper checks HEAD, resets and propagates every command's
  exit code (the `wsl` exit included), and requires the inner `ALL_OK`.
- The inner runner uses `set -euo pipefail` with an `ERR` trap.
- The outer wrapper exited 0.

| Command | Exit | Result | Log SHA-256 |
|---|---|---|---|
| `wsl -e bash linux-checks.sh` | 0 | inner `ALL_OK` | empty log |
| Linux `cargo test --locked --features server --lib -- server::tenant_provisioning server::secret_projection server::gateway server::credentials` | 0 | 1485 passed, 0 failed, 4 ignored (Azurite) | `d10b8fef7542e80b72e2b8a7220c8621954bb86b0f89fd2b4b98139c7a7f44e3` |
| Linux `cargo test --locked --features server,mcp --test graph_surface_parity` | 0 | 7 passed | `5212e3675206756dfde9d02d376b876df32ea0bf5247aaa1ac521d854569e899` |
| Linux `cargo clippy --locked --features server --all-targets -- -D warnings` | 0 | clean | `f773bf60fef2fbb8f443d31e17f03abc3677cca18e47b28f03e1815d2ebab4a7` |
| Linux `cargo fmt --check` | 0 | clean | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `python tests/openapi_contract.py` | 0 | OK | `2593ffc16797a92baed1808a11f28f1f52b4865d3dd5ed4dedacc09331e01687` |
| `python tests/admin_route_coverage.py` | 0 | 72 method/actions, 61 paths | `2995c539b316ddbbb0b407ba5232270a93e7618d27f367bf28b8cc80ea7c00de` |
| `python tests/api_reference.py` | 0 | 956 items | `d5ac807c20e5d01177fd2948c25f24abd5bbc41abd8383fc3394ea6c733fd0ed` |
| `python scripts/build_site_docs.py site <tmp>` | 0 | built; temp removed | `1f9837749a31a06bd11d5622e537684c21f07973b32025630719811821f82af0` |
| `pwsh maintenance-driver.test.ps1` | 0 | passed | `04fa238d43ab394fe64ac935fc17f73d52ff70a86e1120600ae766dab920da2c` |
| `pwsh test.ps1` | 0 | passed, including fixture equality; no Azure | `92e10473a658d3f913853072d81010c523cde15e921a3ac5407c33713c56431e` |

Wrapper and status hashes:

- `run-checks.ps1`: `71dab3b264797f11e8507364c9daefeb2f57176cb663c4ab66260f00f9b38e45`
- `linux-checks.sh`: `0d9a151fb6fdfce86da9aa0dcd62958f21ee890883fe8fe3c1b82010b5946b6a`
- `status.txt`: `117e38856eac9a4439426db149aa91b1fc1d889e9e3a50ee8c034cf0d93d6b16`
- `win-status.txt`: `124591c27440b90990f5876a841729fbde53babd0cd80b37f09e5ecf7c01c4e8`
- `outer-exit.txt` (exit=0): `ee3e1d62d50adb58c35770ea939bded4e89a62fe9243fcfdfd8a936f685c77f8`

**Not run:**

- `qualify-disposable-writer.test.ps1` (no change to `admin.rs` or `writer_authority.rs`)
- Windows cargo, Azurite and dashboard tours
- any image, container or ACA run

**Scope.** This is reader profile adoption only, not reader lifecycle
completion. Still refused or unproven:

- production `reader_secret_source_unproven`
- OD-006
- `pin_scope_unproven`
- `update_fence_unproven`
- `reader_enrollment_unproven`
- `projection_freshness_unproven`
- `serving_freshness_unproven`
- writer-only routing
- live ARM delivery and installation (OD-002)
- final image and ACA qualification
- **encrypted reader catch-up.** On `76af4069` an encrypted seeded writer with
  an archive policy refuses before its initial archive publication, and cloud
  fetch and replay are keyless. Encrypted archive and keyed replay
  (`acafa853`, `12756b75` and the keyed drill) are the next convergence
  prerequisite.