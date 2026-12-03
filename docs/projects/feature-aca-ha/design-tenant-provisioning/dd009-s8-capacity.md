# DD-009 S8 capacity-file core: integration evidence

## Status and immutable inputs

**NOT GREEN; not ready for S8 wiring.** On 2026-12-03, both PowerShell
shells executed 605 capacity checks: 583 passed, 22 failed, exit 1.
The unchanged regression sweep passed except for the same capacity suite.
All K1-K30 mutations produced a newly failing, named check relative to the
unmodified baseline. K00 survived by producing the identical baseline failures;
it did not produce a green exit. No Azure run or harness wiring was performed.

The authoritative specification is
`pool-briefs\dd009-s8-capacity-implement.md`, at base
`7d1fe92f` (the brief added to candidate
`58f630041a56bac9cd0e6bfb6df23267247ede37`).
Product sources cited below are identical at those two bases.
The exact prerequisite commits were inspected and their individual files
restored into this checkout, without committing, switching branches, or
changing either file:

| Dependency | Commit | File | Verified Git blob |
|---|---|---|---|
| capacity-core | `667a3745ea69c836d70af3ec2d84b6f81fed7b56` | `deploy\azure-container-apps\ha\s8-capacity.ps1` | `fc85e1d540aebbe97a642ace935d3e39ad938a28` |
| capacity-tests | `51f273549983f2d86adf91872759deb7fb04dedf` | `deploy\azure-container-apps\ha\s8-capacity.test.ps1` | `182a40d693538d6a41fcffa2dbda5334c61a3ac4` |

Only this document is newly authored by the integration task. The two
dependency files remain byte-for-byte their committed Git contents.

## Public API

All 26 functions are exposed by dot-sourcing
`deploy\azure-container-apps\ha\s8-capacity.ps1`; there is no module export
boundary. Its first line requires PowerShell 5.1. Dot-sourcing defines
functions only and emits nothing. The core is offline and has no new
dependency. Deliberate refusals use fixed `s8_capacity_refused: <rule>`
messages, not input contents. The helpers below expect their documented
argument shapes; ordinary PowerShell parameter/type errors are not an
additional input-validation protocol.

In the API table, `M` means that module path, with line numbers at the
capacity-core commit. Assertions return no success output. Every enclosing
operation also propagates its helpers' refusals.

| Function (M:line) | Inputs | Output and refusals |
|---|---|---|
| `Get-VLiteS8CapacityConstants` (3) | None | Object containing schemas, pinned bounds and ordered field lists below; no refusal. |
| `Get-VLiteS8CapacitySha256` (26) | `Bytes: byte[]` | Lowercase SHA-256; refuses null hash bytes. |
| `ConvertTo-VLiteS8CapacityU64` (33) | Integer string, integral CLR integer, or decimal | Exact UInt64; refuses sign, leading zero, fraction, exponent, unsupported type or out-of-range value. Numeric JSON fields separately refuse strings. |
| `Add-VLiteS8CapacityU64` (51) | `Left`, `Right` u64-compatible values | UInt64 sum using decimal arithmetic; refuses invalid operands or intermediate u64 overflow. |
| `Multiply-VLiteS8CapacityU64` (59) | `Left`, `Right` u64-compatible values | UInt64 product; refuses invalid operands, decimal overflow or u64 overflow. |
| `Skip-VLiteS8CapacityJsonSpace` (69) | Parser state with `Text`, mutable `Position` | Advances across JSON space, tab, CR and LF; internal helper, no independent refusal. |
| `Read-VLiteS8CapacityJsonString` (74) | Parser state | Decoded string and advanced position; refuses missing/unterminated strings, controls, invalid escapes or invalid Unicode. |
| `Read-VLiteS8CapacityJsonValue` (116) | State and `Depth` | PSCustomObject, string or UInt64; refuses depth above 8, malformed objects/separators, duplicate keys (including case aliases), unsupported JSON values or invalid u64 tokens. |
| `ConvertFrom-VLiteS8CapacityJson` (153) | JSON `Text` | Strict parsed value; refuses trailing content and parser failures. Arrays, booleans, null, comments, BOMs and non-u64 numeric lexemes are not accepted. |
| `Get-VLiteS8CapacityField` (161) | Dictionary/object `Value`, field `Name` | Field value, or null if absent; no independent refusal. |
| `Assert-VLiteS8CapacityFields` (169) | Object/dictionary and exact `Fields` | Refuses nonobjects, wrong field count or case-sensitive unknown names. Duplicate detection belongs to the parser. |
| `Assert-VLiteS8CapacityHash` (181) | Hash | Refuses nonstring or anything other than 64 lowercase hex characters. |
| `Get-VLiteS8BinaryHashTask` (187) | `Registry`, `Repository`, `Digest` | One-step ACR task YAML ending in LF, pinned to the digest, `entryPoint: sh`; refuses registry/repository/digest grammar. Registry is 5-50 ASCII alphanumerics. Repository is at most 255 characters: lowercase alphanumeric components separated by `/`, with internal `.`, `_`, `__` or runs of `-`. Digest is `sha256:` plus 64 lowercase hex. |
| `Read-VLiteS8BinaryHash` (201) | Run `Status`, console `Log` | Binary hash only; requires case-sensitive `Succeeded` and exactly one marker-bearing line, exactly `VLITE_S8_BINARY_SHA256=<64 lowercase hex>`. Refuses all other statuses, malformed, prefixed, zero or multiple markers. |
| `Get-VLiteS8CapacityPlatform` (210) | Platform string | `{ os = linux; architecture = x86_64 }`; refuses anything except exact `linux/amd64`. |
| `Assert-VLiteS8CapacityPlatformTable` (215) | Platform object | Refuses OS/architecture other than `linux`/`x86_64`. |
| `Assert-VLiteS8CapacityMeasurement` (222) | Measurement, platform, optional `WithHash` | Checks exact manifest/nested fields, schema, OS/architecture binding, binary-hash syntax, filesystem spelling, measured-directory enum, exact volume numbers and optional measurement-hash syntax. Also refuses zero total bytes/inodes or availability above totals. Does not authenticate measurement provenance or recompute its hash. |
| `Read-VLiteS8Measurement` (254) | Console `Log`, phase-1 `BinarySha256`, platform | Parsed measurement plus `measurement_sha256`; requires exactly one nonempty line and Q1 binary/OS/architecture equality. Hashes that line's exact UTF-8 bytes, including its spaces but excluding log terminators and empty lines. Refuses invalid UTF-8 encoding, line count, hash syntax or manifest validation. Execution success/timeout remains the caller's responsibility. |
| `Assert-VLiteS8CapacityRecordFields` (269) | Record, optional `AllowFixture` | Validates exact record/envelope fields and all bounds below; refuses bad schema, ID, fixture prefix unless explicitly allowed, numeric strings/types, zero C/inodes, restored-size floor, H floor, envelope floor or arithmetic overflow. Does not establish approval provenance. |
| `Get-VLiteS8CapacityRecordJson` (308) | Structurally valid record | Canonical compact record JSON, including `largest_spool_bytes`; used for approval-integrity comparison. Refuses invalid numeric conversions; not a substitute for record validation. |
| `Read-VLiteS8CapacityRecord` (325) | UTF-8 `Bytes`, `ApprovedSha256` | Validated record; hashes original bytes before parsing, refuses mismatch, invalid UTF-8, strict JSON or record rules. Registers object identity and canonical content in a script-local weak table, initialized only on validation. |
| `Get-VLiteS8JournalBytes` (339) | `Snapshots`, `Checkpoints`, `FailedAppends` as exact unsigned integer strings | Checked UInt64 J using the formula below; refuses missing/malformed counts or any intermediate overflow. |
| `Measure-VLiteS8CapacityBudget` (351) | Record and scenario `Rows` | `{ Rows = [{id, required_bytes}, ...]; BindingRow = row-or-null }`. Only rows containing exact `w0` or `w1` participate. Refuses missing/invalid S or counts, overflow or C below requirement; equality passes. Maximum requirement binds; first row wins ties. Nonwriter/empty inputs give no binding row. Structurally permits fixtures for offline arithmetic; does not encode or approve records. |
| `Assert-VLiteS8CapacityVolume` (377) | Record, measurement with hash, CPU string | Refuses bad CPU syntax/range, overflow or any of the three volume inequalities. CPU must be positive, at most 4, with at most two fractional digits, no exponent/sign/leading zero; decimal parsing is exact. Structurally permits fixture records for offline checks. |
| `ConvertTo-VLiteS8CapacityFile` (401) | Validated record, checked measurement with hash, platform; test-only `AllowFixture` | `{ Bytes: byte[]; Sha256: string }`. Refuses record/measurement structural rules, missing or changed record approval provenance, or output above 16 KiB. `AllowFixture` bypasses record provenance and fixture-prefix restrictions for the golden test only; never use it in live wiring. Measurement provenance is currently not enforced (see failures). Does not itself run row-budget or volume checks. |
| `Assert-VLiteS8ImageRoot` (438) | Root string | Admits only `/data/<name>` with ASCII `A-Za-z0-9._-`, excluding `.` and `..`; refuses `/data`, deeper paths, traversal, trailing separators or other characters. |

Record fields are exactly `schema`, `measurement_profile_id`, `budget_bytes`
(C), `overhead_bytes` (H), `free_reserve_bytes`, `largest_spool_bytes` (L),
and `restore_envelope`. Its schema is `vlite.s8-capacity-record/1`.
The ID is 1-128 ASCII `A-Za-z0-9._-`, excluding case-insensitive
`s7-harness-fixture` and `s8-fixture` prefixes on the approved path.
All byte/inode values are integer JSON tokens in `[0, 18446744073709551615]`,
without signs, leading zeroes, fractions or exponents.
C and `additional_peak_inodes` must be positive;
`max_restored_bytes >= max_database_bytes`;
`H >= 2097152`; and
`additional_peak_bytes >= 2*(max_database_bytes + max_replay_segment_bytes)
+ max_bundle_bytes + 67108864`, with every intermediate checked.

The output uses `writer_profile = disposable-v1` and these declaration orders:

```text
Input:
schema, writer_profile, measurement_profile_id, measurement_sha256,
platform, budget_bytes, overhead_bytes, free_reserve_bytes, restore_envelope
Platform:
os, architecture, filesystem, binary_sha256
RestoreEnvelope:
max_database_bytes, max_bundle_bytes, max_replay_segment_bytes,
max_restored_bytes, additional_peak_bytes, additional_peak_inodes
Manifest:
schema, platform, volume
Manifest volume:
measured, total_bytes, available_bytes, total_inodes, available_inodes
```

The manifest schema is `vlite.writer-image-measurement/1`; `measured` is
`root` or `parent`. Filesystems are `ext4`, `xfs`, `tmpfs`, `overlay`,
`btrfs`, or `0x` followed by lowercase hex. The encoder copies the observed
filesystem and binary hash, emits compact UTF-8 without BOM and exactly one
terminal LF, then hashes those bytes. The fixed golden output is 620 bytes,
SHA-256 `1dc90096c2e99459b46215de1352da6c342f296a23fbf1cabc4b3ca0e776d674`;
its manifest-line SHA-256 is
`479c51c3bd408ecf3b0c860012f0283e2b1feb4a4b9bf3c52ff78686bc657e82`.
Both shells passed the independently composed golden check.

## Rules and sources at the brief's base

The following citation aliases identify complete repository-relative files:
`B` = `pool-briefs\dd009-s8-capacity-implement.md`;
`R` = `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s8-readiness.md`;
`C` = `src\server\writer_authority\image\capacity.rs`;
`P` = `src\server\writer_authority\image\probe.rs`;
`J` = `src\server\writer_authority\image\journal.rs`;
`W` = `src\server\cloud_backup\work.rs`.
Every citation in this section is file:line at base `7d1fe92f`, not at a
moving branch head.

| Rule | Source and implementation contract |
|---|---|
| Offline, function-only, 5.1-compatible, prefixed names and fixed sanitized refusals | B:21-26. No Azure/network operation is part of the core. |
| Exact u64 tokens, decimal arithmetic, every intermediate checked | B:28-31; product typed fields C:41-47,96-106 and checked admission C:751-770. |
| One-step digest-pinned ACR binary hash; marker assembled at runtime; successful status and exactly one lowercase marker | B:32-40; R:604-611. The task script hashes `/usr/local/bin/vlite-server`, with `set -eu`, and prints the marker from separate pieces. |
| Only linux/amd64, mapped to Linux's Rust architecture x86_64 | B:41; R:586-589; C:186-203 observes Rust OS/ARCH. |
| Strict single-nonempty-line manifest, exact keys/schema, Q1 binding, byte-exact line hash | B:42-50; P:20-40 emits schema/fields; C:30-37 supplies the four platform fields; R:612-623 supplies probe/readout/Q1 context. |
| Product filesystem spellings | B:49; C:943-952 contains all five names and lowercase magic fallback. |
| Approved hash and exact capacity-record shape; profile syntax and fixture-prefix exclusion | B:51-55,61; `tests\support\ha_disposable_writer\capacity.rs:35` pins `s7-harness-fixture-v1`; R:633. |
| Positive C/inodes, restored floor and six exact envelope fields | B:56-57; C:39-48,93-123. |
| H at least twice the 1 MiB ledger bound | B:58; C:26 and C:589-600 (temporary ledger then rename); R:638. |
| E at least 2(D+S_seg)+B+M | B:59; C:159-180; `src\server\cloud_backup.rs:67` sets M to `64 << 20`. |
| Journal N, failed appends and rotation charge | B:62-70; J:18-23,309-385; W:35-62,277-322; detailed verification below. |
| Every writer row supplies S and counts; C >= U0+E+(S+1)L+H+J; equality admitted; overflow refused; largest requirement binds | B:71-76; R:634-650; C:159-180 establishes restored/envelope meanings, C:751-770 the live admission inequalities. |
| C+reserve <= min(available, CPU allotment); E+reserve <= available; peak inodes <= available inodes | B:77-80; R:651-658; C:751-770,982-988 uses f_bavail/f_favail, not f_bfree. |
| Exact positive CPU decimal <=4, <=2 fractional digits; <=0.25/0.5/1/>1 gives 1/2/4/8 GiB | B:82 (coordinator ruling); R:656-658. This is a pinned offline table, not a live ACA verification. |
| Encoder inputs, declaration order, disposable-v1, compact UTF-8, no BOM, one LF, size and digest | B:83-87; C:23-24,30-48,93-136; R:577-585. |
| Direct child root only | B:88; R:615; P:43-65 measures a missing root's immediate parent without creating it. |
| Drift guards for constants/schemas/field order/probe keys/S7 profile | B:89-93; C:23-48,96-106; P:30-40; J:18-23; `src\server\cloud_backup.rs:67`; `tests\support\ha_disposable_writer\capacity.rs:35`. |
| Red-first, two-shell green, unchanged regressions and mutation isolation/control | B:123-165. Historic red-first evidence is unavailable; fresh replay and actual non-green results are distinguished below. |

The pinned constants are: capacity file 16384 bytes, ledger 1048576,
restore margin 67108864, entries per segment 4096, segment 1048576 bytes,
line 65536 bytes, summary 16777216 bytes; capacity and measurement schemas
are the strings above. Source-drift, field-order, probe-key, fixture-ID,
filesystem and dot-source-silence checks all passed on both shells.

## Journal assumptions verified

**Minimum 16 maximal lines: verified for a segment without an append failure.**
J:18-20 gives `min(4096, floor(1048576/65536)) = 16`.
J:244 and J:378 create empty segment files; J:381-382 resets both counters.
J:315-321 checks the encoded line, including its checksum and LF
(J:450-456), against MAX_LINE_BYTES. J:324-326 rotates only when the next
line would exceed the segment or entry limit, not at equality.
J:342-343 charges exactly that encoded line's bytes; there is no extra
segment header or trailer. Summaries are separate files (J:354-378),
bounded at J:363. A failed append can end a segment earlier: J:333 marks
rotation due before write/sync, and only J:344 clears it after success.
Those interruptions are explicitly charged by F.

**Snapshot/checkpoint port-call bound: verified, with the production-port
integration limitation stated explicitly.** W:35-62 defines five mutating
calls: reserve spool, settle spool, register uploads, settle uploads and
reclaim spool (`attempt` is an accessor). W:277-289 registers once;
W:308-322 consumes the step to settle once. Snapshot reservation and
settlement occur at `src\server\backup_policy.rs:1391-1410` and
`:493-538`. Baseline publication creates/settles one upload step at
`src\server\cloud_backup.rs:1365-1378`, registering at `:1431`.
One confirmed snapshot can reclaim one earlier spool:
`src\server\backup_policy_reclaim.rs:145-163,181-205`; it is not retried.
Thus a snapshot has at most five mutating port calls. Checkpoint publication
has just one upload step and settlement
(`src\server\cloud_backup\archive.rs:582-602`, registration at `:731`),
so at most two. J:121-145 defines the corresponding five entry variants.

At this base, W's only `AttemptWork` implementation is the test Fake
(W:657); the production port-to-journal adapter is not present. Therefore
the inspected code proves the call-count premise, not a live adapter's
one-entry-per-call behavior. That adapter must preserve the bound when
wired. Neither inspected bound contradicts the brief; no replacement J
formula is implied by these sources.

With N = 5*snapshots + 2*checkpoints and F failed appends, the offline charge is:

```text
J = (N+F)*65536 + (max(0, ceil(N/16)-1)+F)*16777216
required(row) = max_restored_bytes + additional_peak_bytes
              + (retainedSpools+1)*largest_spool_bytes + overhead_bytes + J
```

The module uses `floor((N-1)/16)` only for N>0 to avoid overflowing N+15.
N=0,16,17 produce 0,1048576,17891328 bytes without failures.
Each planned failed append adds 16842752 bytes. These checks passed on
both shells; K1-K5 and K30 independently disturb their results.

## Red evidence and two-shell integration results

The returned prerequisite summaries were truncated and neither dependency
provided a report path. The test commit contains the suite only, not its
historic red transcript or counts. Its returned summary claims 605 named
checks and successful fixture hashes/source extraction on both shells,
while saying green/mutants were blocked by the absent module. The core
summary claims cross-shell smoke/escaping/strict-mode work but supplies no
recoverable smoke counts. **Actual independent-task red counts/exit codes
and complete smoke transcripts were not supplied and cannot be certified.**
Success status is not treated as test evidence.

For reproducible current red evidence, integration separately replayed the
unchanged suite in two external checkout-shaped copies against a generated
26-function skeleton. Each original function signature was preserved and
each body threw exactly `not implemented`. This happened after the real
integration run: it is not evidence that the dependency followed red-first.

| Run | Shell | Checks | Passed | Failed/threw | Exit |
|---|---|---:|---:|---:|---:|
| Dependency's historic red-first run | pwsh | unavailable | unavailable | unavailable | unavailable |
| Dependency's historic red-first run | Windows PowerShell | unavailable | unavailable | unavailable | unavailable |
| Integration skeleton replay | pwsh 7.6.10 | 605 | 4 | 601 | 1 |
| Integration skeleton replay | Windows PowerShell 5.1.26100.9711 | 605 | 4 | 601 | 1 |
| Real merged files, first integration run | pwsh 7.6.10 | 605 | 583 | 22 | 1 |
| Real merged files, first integration run | Windows PowerShell 5.1.26100.9711 | 605 | 583 | 22 | 1 |
| Real merged files, required unchanged regression sweep | pwsh 7.6.10 | 605 | 583 | 22 | 1 |

Commands used `-NoProfile -NonInteractive -ExecutionPolicy Bypass -File`
with `deploy\azure-container-apps\ha\s8-capacity.test.ps1`, first with
`pwsh`, then `powershell.exe`. No green result is claimed.
The actual runs independently confirm source-only premises, golden bytes,
fixture/hash extraction and the binary-task smoke check on both shells.

### Remaining failures and exact dependency repairs

All 22 failures have the same names/categories on both shells:

| Count | Failure | Responsible task and necessary repair |
|---:|---|---|
| 1 | `record profile grammar/prefix [DO_NOT_ECHO_capacity_input_9472] (K25)` | capacity-tests: parenthesize `($script:Sentinel + '/')` in the profile-case array at test lines 417-418. PowerShell's current array/concatenation precedence yields the legal bare sentinel as a negative profile case. The core should not reject a legal profile to satisfy this erroneous case. |
| 1 | `live encoder rejects unvalidated measurement` | capacity-core: the encoder checks measurement shape and hash syntax only, and accepts a fabricated otherwise-valid measurement with an arbitrary hash. Bind parsed measurements to their original checked bytes/Q1 context and verify identity/content/hash integrity before live encoding; refuse fabricated or post-validation modified measurements. Preserve the explicitly test-only golden route. This is an unmet checked-manifest expectation, not an equivalent behavior. |
| 9 | `live encoder rejects measurement modified after validation [...]` | capacity-tests: `Set-Field` (test lines 104-108) must assign dictionary entries for IDictionary and named properties for PSCustomObject, including nested targets. These cases currently throw `Unable to index into an object ... PSObject` before calling the encoder. Then capacity-core must address any exposed measurement-integrity failures; structural revalidation alone cannot detect valid-looking changed numbers or hashes. |
| 11 | `live encoder rejects record modified after approval [...]` | capacity-tests: the same `Set-Field` repair. These cases currently fail before exercising the existing core record-provenance comparison. Do not infer that comparison passed or failed from these broken test cases. |

The nine measurement fields are schema, platform.os, platform.architecture,
platform.filesystem, platform.binary_sha256, volume.measured,
volume.available_bytes, volume.available_inodes and measurement_sha256.
The eleven record fields are measurement_profile_id, budget_bytes,
overhead_bytes, free_reserve_bytes, largest_spool_bytes and all six
restore-envelope fields. These dependency repairs were not applied here,
as required by the integration task's read-only dependency scope.

### Required unchanged regressions

Each listed HA script ran once in the pwsh regression sweep, unchanged.
Where a script does not emit a total check count, `not emitted` means an
executed-check count cannot be recovered from its output without changing
or instrumenting it; no count has been invented.

| `deploy\azure-container-apps\ha\` script | Reported count | Exit |
|---|---|---:|
| `disposable-writer-template.test.ps1` | 171 refusals; zero Azure dispatches | 0 |
| `measure-gateway.test.ps1` | not emitted | 0 |
| `measure.test.ps1` | not emitted | 0 |
| `qualification-protocol.test.ps1` | not emitted | 0 |
| `qualify-disposable-writer.test.ps1` | 2030 checks | 0 |
| `route-inventory-collection.test.ps1` | not emitted | 0 |
| `runtime-capability-help.test.ps1` | not emitted | 0 |
| `s8-arm-transport.test.ps1` | 255 checks | 0 |
| `s8-capacity.test.ps1` | 605 checks, 22 failed | 1 |
| `s8-disposable-writer-evidence.test.ps1` | 173 checks | 0 |
| `s8-scenarios.test.ps1` | 568 checks | 0 |
| `secret-materialization.test.ps1` | not emitted | 0 |
| `secret-observation.test.ps1` | not emitted | 0 |
| `secret-projection-collection.test.ps1` | not emitted | 0 |
| `secret-projection.test.ps1` | not emitted | 0 |
| `test.ps1` | not emitted; native assertions and recording-mock deployment safety passed, no Azure access | 0 |

The measurement suites' simulated resource-retention, log-fallback and
role-propagation warnings are mock-path output, not live Azure changes.

| Other required command | Reported count/result before documentation | Exit | Post-documentation exit |
|---|---|---:|---:|
| `python tests\agent_docs.py` | nine core MCP tools, six local KV tools, nine remote memory tools, four skills; no assertion total emitted | 0 | 0 |
| `python tests\release_docs.py` | 15 pages/READMEs, release 0.7.12 | 0 | 0 |
| `python tests\content_budget.py` | all 10 budgets met | 0 | 0 |
| `python tests\ci_workflows.py` | 72 tests, OK | 0 | 0 |
| `git diff --check` | no diagnostics | 0 | 0 |

Because these collected files are untracked at this integration base,
`git diff --check` alone does not inspect them. An additional byte-level
check of the new document found no trailing whitespace and a final LF
(exit 0). A supplemental `git diff --no-index --check -- NUL <document>`
emitted no whitespace diagnostics and returned 1 for the differing files;
that is not recorded as a green process exit.

## Isolated mutation verification

K1-K30 and comment-only K00 each ran on pwsh in a distinct directory under
`Q:\Temp\mahpate\dd009-integration-aa22fbdb`, outside the checkout.
Every copy contained the original suite and its six Rust source inputs at
their normal checkout-relative paths. Only that copy's module was mutated.
For each mutation the driver asserted exactly one occurrence of the target
text, applied one replacement, asserted a changed module, and read back
the written UTF-8 bytes. No live module, suite or Rust source was mutated.
The driver and its explicitly resolved temporary copies were cleaned up
after recording these results.

Every run completed all **605** checks. Every process, including the
unmodified external baseline and K00, exited **1** because the baseline is
already red. A kill below means the named check passed on the unmodified
baseline and failed with the mutant. It is not inferred from exit 1 or
from an existing failure. `New` counts newly failing names, not merely the
change in the total failure count.

Named-check aliases, expanded exactly except for the explicitly defined
64-character substitutions in marker/hash checks:

- `Budget` = `budget all terms equality and exact requirement (K6,K7,K9)`.
- `Golden` = `golden independently composed UTF8 bytes, SHA, order, size and newline (K26,K27)`.
- `UpperMarker` = `marker refusal -1 [VLITE_S8_BINARY_SHA256=<A repeated 64 times>] (K18,K19)`.
- `TwoMarkers` = `marker refusal -1 [VLITE_S8_BINARY_SHA256=<a repeated 64 times>\nVLITE_S8_BINARY_SHA256=<a repeated 64 times>] (K18,K19)`; `\n` is literal escaped text in the printed check name.
- `Q1Binary` = `measurement Q1/schema/enum [platform.binary_sha256=<b repeated 64 times>] (K22)`.

| Mutant | Exact behavioral change applied | Named killing check | Failed / New | Exit |
|---|---|---|---:|---:|
| K1 | Do not add F to rotations | `journal failed only (K1)` | 37 / 15 | 1 |
| K2 | Replace floor((N-1)/16) with floor((N+15)/16), retaining the N>0 guard | `journal N16 (K2)` | 38 / 16 | 1 |
| K3 | Use ceil(N/16)-1 without the zero clamp | `journal N0 (K3)` | 24 / 2 | 1 |
| K4 | Multiply snapshots by 4, not 5 | `journal N5 snapshot (K4)` | 38 / 16 | 1 |
| K5 | Multiply checkpoints by 1, not 2 | `journal N2 checkpoint (K5)` | 38 / 16 | 1 |
| K6 | Add 0, not 1, to S before multiplying L | Budget | 33 / 11 | 1 |
| K7 | Refuse C <= requirement instead of C < requirement | Budget | 32 / 10 | 1 |
| K8 | Compute addition helper's sum with `[double]` operands | `budget exact above 2^53 equality and adjacent refusal (K8)` | 23 / 1 | 1 |
| K9 | Start row requirement with max_database_bytes instead of max_restored_bytes | Budget | 34 / 12 | 1 |
| K10 | H floor is 1*MAX_LEDGER_BYTES | `record bound [overhead_bytes=1048576] (K10,K11,K12)` | 24 / 2 | 1 |
| K11 | Add 0 instead of RESTORE_SPACE_MARGIN to envelope need | `record bound [restore_envelope.additional_peak_bytes=49] (K10,K11,K12)` | 26 / 4 | 1 |
| K12 | Multiply D+S_seg by 1 instead of 2 | `record bound [restore_envelope.additional_peak_bytes=67108895] (K10,K11,K12)` | 25 / 3 | 1 |
| K13 | Remove allotment disjunct from budget-volume fit | `volume CPU [0.25] allotment equality and plus one (K13,K15)` | 30 / 8 | 1 |
| K14 | Remove available-bytes disjunct from budget-volume fit | `volume C plus reserve available equality and one byte short (K14)` | 23 / 1 | 1 |
| K15 | Set <=0.5 tier to 4294967296 | `volume CPU [0.5] allotment equality and plus one (K13,K15)` | 25 / 3 | 1 |
| K16 | Delete E+reserve comparison with available bytes | `volume E plus reserve independent equality and one byte short (K16)` | 23 / 1 | 1 |
| K17 | Delete peak-inode comparison | `volume inodes independent equality and one inode short (K17)` | 23 / 1 | 1 |
| K18 | Make marker regex case-insensitive | UpperMarker | 23 / 1 | 1 |
| K19 | Permit multiple markers and select index 0 | TwoMarkers | 24 / 2 | 1 |
| K20 | Delete successful-status guard | `marker status [Failed] (K20)` | 30 / 8 | 1 |
| K21 | Emit architecture amd64 instead of x86_64 | `platform linux/amd64 maps Rust architecture (K21)` | 51 / 30 | 1 |
| K22 | Delete Q1 binary-hash equality guard | Q1Binary | 23 / 1 | 1 |
| K23 | Extend accepted top-level manifest field list with observed unknown properties | `measurement unknown key [] (K23)` | 22 / 1 | 1 |
| K24 | Delete record approved-hash equality guard | `record approval mismatch (K24)` | 24 / 2 | 1 |
| K25 | Disable fixture-prefix guard | `record profile grammar/prefix [S7-HARNESS-FIXTURE-v1] (K25)` | 27 / 5 | 1 |
| K26 | Swap schema and writer_profile in actual encoder document | Golden | 23 / 1 | 1 |
| K27 | Remove encoder's trailing LF | Golden | 25 / 3 | 1 |
| K28 | Allow optional child after /data | `root refuses [/data] (K28,K29)` | 23 / 1 | 1 |
| K29 | Permit multiple child segments | `root refuses [/data/a/b] (K28,K29)` | 24 / 2 | 1 |
| K30 | Pin module MAX_LINE_BYTES to 32768, leaving Rust unchanged | `drift constant MAX_LINE_BYTES (K30)` | 41 / 19 | 1 |
| K00 | Add only `# Comment-only mutation control.` after Requires | Survived: identical 22 baseline failure names, no newly failing check | 22 / 0 | 1 |

K21 and K23 also make one baseline-negative case pass, so aggregate failure
differences alone would miscount their kills; the named baseline-to-mutant
comparison is essential. There are no noncontrol survivors requiring an
equivalence argument. Mutation sensitivity does not repair the 22 baseline
failures, provide the missing historic evidence, or establish a green
mutation score/control run.

## Wiring left to the S8 owner

- the phase-1 step, image receipt v3, `-Mode Plan`'s printing and `Assert-VLiteS8CommandScope`'s admission;
- the phase-2 probe execution and its readout;
- the inputs version bump, with the record pinned in approvals, replacing `configurations.capacity`;
- `templates.ps1`'s secret `writer-image-capacity-g1` and the allowlist;
- body admission of the flag and path for w0 and w1, and its refusal for gw and drv;
- each scenario row's S and counts;
- the evidence fields;
- adding the suite to `ci.yml`'s Windows PowerShell 5.1 list.

## Live verification still required

- the ACR run and its marker
- the allotment table
- `statvfs` on an `EmptyDir`
