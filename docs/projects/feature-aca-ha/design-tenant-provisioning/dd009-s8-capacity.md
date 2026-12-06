# DD-009 S8 capacity-file core: integration evidence

## Status and immutable inputs

**GREEN offline; live verification and S8 wiring remain outstanding.**
On 2026-12-03, both pwsh and Windows PowerShell executed 611 capacity
checks: all passed, exit 0. Integration repaired the test fixture's array
precedence and object-property assignment, and bound checked measurements
to their validated identity and content before live encoding. Seven added
checks cover valid-looking measurement changes and copied measurements.
No Azure run or harness wiring was performed.

The S8 owner's review the same day ("Owner review" below) derives the
journal term's k from the pinned constants, refuses every test profile the
product's own sources use, refuses scenario rows that use the deferred w1,
and adds the suite to CI's Windows PowerShell 5.1 list. 631 checks now pass
on both shells.

The authoritative specification is
`pool-briefs\dd009-s8-capacity-implement.md`, at base
`7d1fe92f` (the brief added to candidate
`58f630041a56bac9cd0e6bfb6df23267247ede37`).
Product sources cited below are identical at those two bases.
The merged prerequisite versions were:

| Dependency | Commit | File | Verified Git blob |
|---|---|---|---|
| capacity-core | `667a3745ea69c836d70af3ec2d84b6f81fed7b56` | `deploy\azure-container-apps\ha\s8-capacity.ps1` | `fc85e1d540aebbe97a642ace935d3e39ad938a28` |
| capacity-tests | `51f273549983f2d86adf91872759deb7fb04dedf` | `deploy\azure-container-apps\ha\s8-capacity.test.ps1` | `182a40d693538d6a41fcffa2dbda5334c61a3ac4` |

The merge step modifies only those two dependency files and this document.
It does not commit, push, switch branches, or change any harness wiring.

## Public API

All 30 functions are exposed by dot-sourcing
`deploy\azure-container-apps\ha\s8-capacity.ps1`; there is no module export
boundary. Its first line requires PowerShell 5.1. Dot-sourcing defines
the functions and one empty cache of product test profiles, and emits
nothing. If the harness's JSON reader (`ConvertFrom-VLiteS8Json`) is not
loaded yet, it first dot-sources `s8-disposable-writer-evidence.ps1` for
the listing check; QDW loads that module before this one. The core is offline and has no new
dependency. Deliberate refusals use fixed `s8_capacity_refused: <rule>`
messages, not input contents. The helpers below expect their documented
argument shapes; ordinary PowerShell parameter/type errors are not an
additional input-validation protocol.

In the API table, `M` means that module path, with final module line numbers.
Assertions return no success output. Every enclosing
operation also propagates its helpers' refusals.

| Function (M:line) | Inputs | Output and refusals |
|---|---|---|
| `Get-VLiteS8CapacityConstants` (6) | None | Object containing schemas, pinned bounds and ordered field lists below; no refusal. |
| `Get-VLiteS8CapacitySha256` (36) | `Bytes: byte[]` | Lowercase SHA-256; refuses null hash bytes. |
| `ConvertTo-VLiteS8CapacityU64` (43) | Integer string, integral CLR integer, or decimal | Exact UInt64; refuses sign, leading zero, fraction, exponent, unsupported type or out-of-range value. Numeric JSON fields separately refuse strings. |
| `Add-VLiteS8CapacityU64` (61) | `Left`, `Right` u64-compatible values | UInt64 sum using decimal arithmetic; refuses invalid operands or intermediate u64 overflow. |
| `Multiply-VLiteS8CapacityU64` (69) | `Left`, `Right` u64-compatible values | UInt64 product; refuses invalid operands, decimal overflow or u64 overflow. |
| `Skip-VLiteS8CapacityJsonSpace` (79) | Parser state with `Text`, mutable `Position` | Advances across JSON space, tab, CR and LF; internal helper, no independent refusal. |
| `Read-VLiteS8CapacityJsonString` (84) | Parser state | Decoded string and advanced position; refuses missing/unterminated strings, controls, invalid escapes or invalid Unicode. |
| `Read-VLiteS8CapacityJsonValue` (124) | State and `Depth` | PSCustomObject, string or UInt64; refuses depth above 8, malformed objects/separators, duplicate keys (including case aliases), unsupported JSON values or invalid u64 tokens. |
| `ConvertFrom-VLiteS8CapacityJson` (163) | JSON `Text` | Strict parsed value; refuses trailing content and parser failures. Arrays, booleans, null, comments, BOMs and non-u64 numeric lexemes are not accepted. |
| `Get-VLiteS8CapacityField` (171) | Dictionary/object `Value`, field `Name` | Field value, or null if absent; no independent refusal. |
| `Assert-VLiteS8CapacityFields` (179) | Object/dictionary and exact `Fields` | Refuses nonobjects, wrong field count or case-sensitive unknown names. Duplicate detection belongs to the parser. |
| `Assert-VLiteS8CapacityHash` (191) | Hash | Refuses nonstring or anything other than 64 lowercase hex characters. |
| `Get-VLiteS8BinaryHashTask` (197) | `Registry`, `Repository`, `Digest` | One-step ACR task YAML ending in LF, pinned to the digest, `entryPoint: sh`; refuses registry/repository/digest grammar. Registry is 5-50 ASCII alphanumerics. Repository is at most 255 characters: lowercase alphanumeric components separated by `/`, with internal `.`, `_`, `__` or runs of `-`. Digest is `sha256:` plus 64 lowercase hex. |
| `Read-VLiteS8BinaryHash` (211) | Run `Status`, console `Log` | Binary hash only; requires case-sensitive `Succeeded` and exactly one marker-bearing line, exactly `VLITE_S8_BINARY_SHA256=<64 lowercase hex>`. Refuses all other statuses, malformed, prefixed, zero or multiple markers. |
| `Get-VLiteS8CapacityPlatform` (220) | Platform string | `{ os = linux; architecture = x86_64 }`; refuses anything except exact `linux/amd64`. |
| `Assert-VLiteS8CapacityPlatformTable` (225) | Platform object | Refuses OS/architecture other than `linux`/`x86_64`. |
| `Assert-VLiteS8CapacityMeasurement` (232) | Measurement, platform, optional `WithHash` | Checks exact manifest/nested fields, schema, OS/architecture binding, binary-hash syntax, filesystem spelling, measured-directory enum, exact volume numbers and optional measurement-hash syntax. Also refuses zero total bytes/inodes or availability above totals. Does not authenticate measurement provenance or recompute its hash. |
| `Read-VLiteS8Measurement` (264) | Console `Log`, phase-1 `BinarySha256`, platform | Parsed measurement plus `measurement_sha256`; requires exactly one nonempty line and Q1 binary/OS/architecture equality. Hashes that line's exact UTF-8 bytes, including its spaces but excluding log terminators and empty lines. Registers the returned object's identity and complete content (including the hash) in a script-local weak table. Refuses invalid UTF-8 encoding, line count, hash syntax or manifest validation. Execution success/timeout remains the caller's responsibility. |
| `Get-VLiteS8ProductTestProfileIds` (286) | Optional `CheckoutRoot`, defaulting to the checkout the module sits in | The sorted product test profiles: every `measurement_profile_id` string literal in a Rust source under `src` or `tests`, plus `measured-profile`, read once per checkout and process. Refuses a checkout without `src`, `tests` or any such literal. The argument exists for the suite. |
| `Assert-VLiteS8CapacityRecordFields` (313) | Record, optional `AllowFixture` | Validates exact record/envelope fields and all bounds below; refuses bad schema, ID, fixture prefix unless explicitly allowed, a product test profile ID even when fixtures are allowed, numeric strings/types, zero C/inodes, restored-size floor, H floor, envelope floor or arithmetic overflow. Does not establish approval provenance. |
| `Get-VLiteS8CapacityRecordJson` (355) | Structurally valid record | Canonical compact record JSON, including `largest_spool_bytes`; used for approval-integrity comparison. Refuses invalid numeric conversions; not a substitute for record validation. |
| `Read-VLiteS8CapacityRecord` (372) | UTF-8 `Bytes`, `ApprovedSha256` | Validated record; hashes original bytes before parsing, refuses mismatch, invalid UTF-8, strict JSON or record rules. Registers object identity and canonical content in a script-local weak table, initialized only on validation. |
| `Get-VLiteS8JournalLinesPerSegment` (386) | Optional `EntriesPerSegment`, `SegmentMaxBytes`, `MaxLineBytes`, defaulting to the pinned constants | k = min(entries, floor(segment / line)) as UInt64, 16 at the pinned constants; refuses invalid operands, a zero line size or k = 0. The arguments exist for the suite. |
| `Get-VLiteS8JournalBytes` (404) | `Snapshots`, `Checkpoints`, `FailedAppends` as exact unsigned integer strings | Checked UInt64 J using the formula below, with k from `Get-VLiteS8JournalLinesPerSegment`; refuses missing/malformed counts or any intermediate overflow. |
| `Measure-VLiteS8CapacityBudget` (417) | Record and scenario `Rows` | `{ Rows = [{id, required_bytes}, ...]; BindingRow = row-or-null }`. Only rows containing exact `w0` participate; a row containing exact `w1` refuses, because decision 35(h) defers w1. Refuses missing/invalid S or counts, overflow or C below requirement; equality passes. Maximum requirement binds; first row wins ties. Nonwriter/empty inputs give no binding row. Structurally permits fixtures for offline arithmetic; does not encode or approve records. |
| `Assert-VLiteS8CapacityVolume` (445) | Record, measurement with hash, CPU string | Refuses bad CPU syntax/range, overflow or any of the three volume inequalities. C + free reserve and the restore peak (`additional_peak_bytes` + free reserve) must each fit both the CPU tier's allotment and the probe's available bytes; the peak inodes fit the available inodes. CPU must be positive, at most 4, with at most two fractional digits, no exponent/sign/leading zero; decimal parsing is exact. Structurally permits fixture records for offline checks. |
| `ConvertTo-VLiteS8CapacityFile` (473) | Validated record, checked measurement with hash, platform; test-only `AllowFixture` | `{ Bytes: byte[]; Sha256: string }`. Refuses record/measurement structural rules, missing or changed record approval provenance, fabricated/copied/modified measurement provenance, or output above 16 KiB. `AllowFixture` bypasses both provenance checks and fixture-prefix restrictions for the golden test only; never use it in live wiring. Does not itself run row-budget or volume checks. |
| `Assert-VLiteS8ImageRoot` (518) | Root string | Admits only `/data/<name>` with ASCII `A-Za-z0-9._-`, excluding `.` and `..`; refuses `/data`, deeper paths, traversal, trailing separators or other characters. |
| `Read-VLiteS8CapacityGit` (524) | `Repository`, git `Arguments` | One git command's exact stdout bytes, or null if it fails; its stderr is never surfaced. Internal helper of the listing check, which passes only a validated SHA and the pinned path. |
| `Assert-VLiteS8CapacityListed` (550) | `CandidateSha`, `CapacitySha256`; `Repository` for the suite, defaulting to the checkout the module sits in | The W1b listing check (coordinator ruling, 2026-12-05). Reads W1b at `ACCEPTOR_POLICY_PATH` from git at `candidateSha` with `cat-file blob`, the byte-exact form of `git show <sha>:<path>`, never from the working tree. Refuses, in this order: a `candidateSha` that isn't 40 lowercase hex (`listing: candidateSha`); the record hash's syntax; a `candidateSha` that isn't a commit, or a commit without W1b (`W1b is not a document at candidateSha`); more than 65536 bytes; anything but a strict UTF-8 JSON object without repeated or case-alias keys (`W1b is malformed`); a `status` other than exactly `approved`, G's criterion (`not approved`); and a `capacity.approved_records` that doesn't list the record's SHA-256 exactly once, compared ordinally (`does not list the capacity record once`). Offline: git only, before any Azure call. |

Record fields are exactly `schema`, `measurement_profile_id`, `budget_bytes`
(C), `overhead_bytes` (H), `free_reserve_bytes`, `largest_spool_bytes` (L),
and `restore_envelope`. Its schema is `vlite.s8-capacity-record/1`.
The ID is 1-128 ASCII `A-Za-z0-9._-`, excluding case-insensitive
`s7-harness-fixture` and `s8-fixture` prefixes on the approved path, and
excluding, case-insensitively and on every path, every test profile the
product's own sources use (`Get-VLiteS8ProductTestProfileIds`). Those are
the string literals that a Rust source under `src` or `tests` gives a
`measurement_profile_id`, as a JSON member, a struct field or an assignment,
plus `measured-profile`, an S6 `writer_profile` fixture in the
image-quarantine tests. The module reads them once per process from the
checkout it sits in, the candidate's own sources, so a lane's new test
profile refuses without any edit here. A checkout without `src`, `tests` or
any such literal refuses, so the read never fails open. With HA batch 44
merged, the set is `bootstrap-azurite.1`, `cli-fixture.1`, `m` (from the
history tests' `"m".repeat(128)`), `measured-profile`, `membership-fixture.1`,
`other`, `probe-round-trip`, `s-fixture.1`, `s2-fixture.1`,
`test-only-measurement` and `test-profile.1`. HA batch 45 adds `lane-a.1` and
`measured-s8`, which the same code refuses unchanged.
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
| Red-first, two-shell green, unchanged regressions and mutation isolation/control | B:123-165. Historic red-first evidence is unavailable; reproducible replays and final green results are distinguished below. |

The pinned constants are: capacity file 16384 bytes, ledger 1048576,
restore margin 67108864, entries per segment 4096, segment 1048576 bytes,
line 65536 bytes, summary 16777216 bytes; capacity and measurement schemas
are the strings above. The listing check pins W1b's path,
`src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json`
(`trusted_invocation.rs` compiles it in), and its 65536-byte bound (`policy.rs`). Source-drift, field-order, probe-key, fixture-ID,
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

With N = 5*snapshots + 2*checkpoints, F failed appends and k the maximal
lines one segment holds, the offline charge is:

```text
k = min(ENTRIES_PER_SEGMENT, floor(SEGMENT_MAX_BYTES / MAX_LINE_BYTES)) = 16
J = (N+F)*65536 + (max(0, ceil(N/k)-1)+F)*16777216
required(row) = max_restored_bytes + additional_peak_bytes
              + (retainedSpools+1)*largest_spool_bytes + overhead_bytes + J
```

The module derives k from its pinned constants (owner review) rather than
writing 16, and uses `floor((N-1)/k)` only for N>0 to avoid overflowing N+k-1.
N=0,16,17 produce 0,1048576,17891328 bytes without failures.
Each planned failed append adds 16842752 bytes. These checks passed on
both shells; K1-K5 and K30 independently disturb their results.

## Red evidence and two-shell integration results

The dependency summaries did not supply historic red-first counts or
complete transcripts; these cannot be certified. The preceding verification
document recorded 605 checks, 22 failures on both shells against the initial
merge. The merge step independently reproduced those 22 failures on pwsh
before repairs.

For reproducible red evidence, the final suite was replayed in isolated
temporary checkout-shaped copies against both the preintegration core and
a generated 26-function skeleton. Each skeleton function preserved its
signature and threw exactly `not implemented`. These are retrospective
replays, not evidence that the original dependency followed red-first.

| Run | Shell | Checks | Passed | Failed/threw | Exit |
|---|---|---:|---:|---:|---:|
| Dependency's historic red-first run | pwsh | unavailable | unavailable | unavailable | unavailable |
| Dependency's historic red-first run | Windows PowerShell | unavailable | unavailable | unavailable | unavailable |
| Initial merge, independently reproduced before repairs | pwsh | 605 | 583 | 22 | 1 |
| Final suite against preintegration core, replay | pwsh | 611 | 601 | 10 | 1 |
| Final suite against preintegration core, replay | Windows PowerShell | 611 | 601 | 10 | 1 |
| Final suite against throwing skeleton, replay | pwsh | 611 | 4 | 607 | 1 |
| Final suite against throwing skeleton, replay | Windows PowerShell | 611 | 4 | 607 | 1 |
| Final merged files | pwsh | 611 | 611 | 0 | 0 |
| Final merged files | Windows PowerShell | 611 | 611 | 0 | 0 |

Commands used `-NoProfile -NonInteractive -ExecutionPolicy Bypass -File`
with `deploy\azure-container-apps\ha\s8-capacity.test.ps1`, with `pwsh`
and `powershell.exe`. Both final runs are green and confirm source-only
premises, golden bytes, fixture/hash extraction and task-text assertions.

### Integration repairs

| Initial failures | Cause | Repair |
|---:|---|---|
| 1 | Profile fixture concatenation was not parenthesized in an array; a legal bare sentinel became a negative case. | Parenthesize the concatenation; preserve admission of legal profile IDs. This removes one spurious check from the original 605. |
| 20 | `Set-Field` indexed parsed PSCustomObjects as dictionaries, so mutation cases failed before exercising the encoder. | Assign dictionary entries for IDictionary, named properties otherwise, including nested targets. All original record-integrity cases now exercise and pass the existing guard. |
| 1, plus newly exposed measurement mutations | The encoder checked shape/hash syntax but did not prove the manifest had passed Q1 or remained unchanged. | Store validated measurement identity and complete content/hash; compare before live encoding, following the existing record-provenance pattern. Add six valid-looking field mutations and an identical-content copy refusal. |

Final check count: 605 minus one spurious profile case plus seven new
measurement-integrity cases = 611. No requirement was weakened to turn
the suite green. The explicit `AllowFixture` golden route remains test-only.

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
| `s8-capacity.test.ps1` | 611 checks, 0 failed | 0 |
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

All three scoped files are tracked at this merge base, so `git diff --check`
covers the final integration edits.

## Isolated mutation verification

K1-K30 and comment-only K00 each ran on pwsh in a distinct temporary
checkout-shaped directory outside the checkout, under the uniquely named
`vlite-s8-merge-mutants-` temporary parent. Every copy contained the final
suite and its six Rust source inputs at their normal checkout-relative
paths. Only that copy's module was mutated. The driver asserted exactly
one occurrence of each target text and a changed module before execution.
K23 was rerun separately with property enumeration that avoids an
incidental strict-mode error on empty objects; the table uses this clean
rerun. All generated temporary copies were cleaned up.

Every run completed all **611** checks. K1-K30 each exited **1**, with a
named check that passes on the green baseline. K00 exited **0**, with all
611 checks passing. `Failed` counts all failing named checks for each
mutant; because the baseline is green, all are newly failing.

Named-check aliases, expanded exactly except for the explicitly defined
64-character substitutions in marker/hash checks:

- `Budget` = `budget all terms equality and exact requirement (K6,K7,K9)`.
- `Golden` = `golden independently composed UTF8 bytes, SHA, order, size and newline (K26,K27)`.
- `UpperMarker` = `marker refusal -1 [VLITE_S8_BINARY_SHA256=<A repeated 64 times>] (K18,K19)`.
- `TwoMarkers` = `marker refusal -1 [VLITE_S8_BINARY_SHA256=<a repeated 64 times>\nVLITE_S8_BINARY_SHA256=<a repeated 64 times>] (K18,K19)`; `\n` is literal escaped text in the printed check name.
- `Q1Binary` = `measurement Q1/schema/enum [platform.binary_sha256=<b repeated 64 times>] (K22)`.

| Mutant | Exact behavioral change applied | Named killing check | Failed | Exit |
|---|---|---|---:|---:|
| K1 | Do not add F to rotations | `journal failed only (K1)` | 15 | 1 |
| K2 | Replace floor((N-1)/16) with floor((N+15)/16), retaining the N>0 guard | `journal N2 checkpoint (K5)` | 16 | 1 |
| K3 | Use ceil(N/16)-1 without the zero clamp | `journal N0 (K3)` | 10 | 1 |
| K4 | Multiply snapshots by 4, not 5 | `journal N5 snapshot (K4)` | 16 | 1 |
| K5 | Multiply checkpoints by 1, not 2 | `journal N2 checkpoint (K5)` | 16 | 1 |
| K6 | Add 0, not 1, to S before multiplying L | Budget | 11 | 1 |
| K7 | Refuse C <= requirement instead of C < requirement | Budget | 10 | 1 |
| K8 | Compute addition helper's sum with `[double]` operands | `budget exact above 2^53 equality and adjacent refusal (K8)` | 1 | 1 |
| K9 | Start row requirement with max_database_bytes instead of max_restored_bytes | Budget | 12 | 1 |
| K10 | H floor is 1*MAX_LEDGER_BYTES | `record bound [overhead_bytes=2097151] (K10,K11,K12)` | 2 | 1 |
| K11 | Add 0 instead of RESTORE_SPACE_MARGIN to envelope need | `record bound [restore_envelope.additional_peak_bytes=67108912] (K10,K11,K12)` | 4 | 1 |
| K12 | Multiply D+S_seg by 1 instead of 2 | `record bound [restore_envelope.additional_peak_bytes=67108912] (K10,K11,K12)` | 3 | 1 |
| K13 | Remove allotment disjunct from budget-volume fit | `volume CPU [0.01] allotment equality and plus one (K13,K15)` | 8 | 1 |
| K14 | Remove available-bytes disjunct from budget-volume fit | `volume C plus reserve available equality and one byte short (K14)` | 1 | 1 |
| K15 | Set <=0.5 tier to 4294967296 | `volume CPU [0.26] allotment equality and plus one (K13,K15)` | 3 | 1 |
| K16 | Delete E+reserve comparison with available bytes | `volume E plus reserve independent equality and one byte short (K16)` | 1 | 1 |
| K17 | Delete peak-inode comparison | `volume inodes independent equality and one inode short (K17)` | 1 | 1 |
| K18 | Make marker regex case-insensitive | UpperMarker | 1 | 1 |
| K19 | Permit multiple markers and select index 0 | TwoMarkers | 2 | 1 |
| K20 | Delete successful-status guard | `marker status [] (K20)` | 8 | 1 |
| K21 | Emit architecture amd64 instead of x86_64 | `platform linux/amd64 maps Rust architecture (K21)` | 46 | 1 |
| K22 | Delete Q1 binary-hash equality guard | Q1Binary | 1 | 1 |
| K23 | Extend accepted top-level manifest field list with observed unknown properties | `measurement unknown key [] (K23)` | 1 | 1 |
| K24 | Delete record approved-hash equality guard | `record approval hashes original bytes, not reserialized JSON` | 2 | 1 |
| K25 | Disable fixture-prefix guard | `record profile grammar/prefix [s7-harness-fixture] (K25)` | 5 | 1 |
| K26 | Swap schema and writer_profile in actual encoder document | Golden | 1 | 1 |
| K27 | Remove encoder's trailing LF | Golden | 3 | 1 |
| K28 | Allow optional child after /data | `root refuses [/data] (K28,K29)` | 1 | 1 |
| K29 | Permit multiple child segments | `root refuses [/data/a/b] (K28,K29)` | 5 | 1 |
| K30 | Pin module MAX_LINE_BYTES to 32768, leaving Rust unchanged | `drift constant MAX_LINE_BYTES (K30)` | 19 | 1 |
| K00 | Add only `# Comment-only mutation control.` after Requires | Survived: all 611 checks pass | 0 | 0 |

There are no noncontrol survivors requiring an equivalence argument.
This establishes offline mutation sensitivity, not live Azure correctness
or the unavailable historic red-first chronology.

## Owner review (2026-12-03)

The S8 owner reviewed the pool's core (pool `f369bda3`, commit `b7149183`),
replayed on `mahpate-ha-ci-green` as `85e5462c` with its three new files
only, and changed four things:

| Change | Why |
|---|---|
| k derives from the pinned constants. `Get-VLiteS8JournalLinesPerSegment` returns min(`ENTRIES_PER_SEGMENT`, floor(`SEGMENT_MAX_BYTES` / `MAX_LINE_BYTES`)), 16 today, and J's rotation term divides by it. A zero line size or k = 0 refuses. | The core wrote 16. Readiness section 8 requires the generator to take the journal bounds from its pinned constants, never from values written down, so that a tightening carries through. The drift guards already tie those constants to `journal.rs`. |
| Every test profile the product's own sources use refuses, case-insensitively and even under `AllowFixture`, with `s8_capacity_refused: measurement_profile_id product test`. `Get-VLiteS8ProductTestProfileIds` reads them from the checkout ("Public API"). | 24(d) admits no fixture profile, but the prefix rule knows only the harness's own fixtures. The review first refused a fixed list of seven, each drift-guarded from its test line, with a scan that failed the suite on any other literal (`714440b0`). Merging HA batch 43 showed the cost: the scan failed on lane S's new `s-fixture.1`, and batches 44 and 45 bring three more. Each would have turned a lane's new test into a red HA batch, so the module now reads the set itself. |
| A scenario row that uses w1 refuses with `s8_capacity_refused: writer row w1 deferred`, and only w0 rows are budgeted. | Decision 35(h) defers w1, and the plan and the scenario table no longer have it. Budgeting or skipping such a row would hide a row the table must not contain. |
| `s8-capacity.test.ps1` joins `ci.yml`'s Windows PowerShell 5.1 list. | The core supports 5.1, and the `ha-powershell` job already ran the suite on pwsh. |

The suite's writer rows changed with the third item: `Writer-Row` uses
gw and w0, and the binding test's high row uses w0. Readiness section 8
also described `measured-profile` as C1's test profile; it is an S6
`writer_profile` fixture, and the text now says so.

Evidence, under the conditions above (pwsh 7.6 and Windows PowerShell 5.1,
`-NoProfile -NonInteractive -ExecutionPolicy Bypass -File`):

- **Green:** 631 checks pass on both shells, exit 0. That is 20 more than
  the merge's 611: nine k checks, three w1 rows, and eight for the product
  test profiles. Those eight are the suite's own re-derivation compared with
  the module's; a scratch checkout with every literal form and files that
  must be ignored; the refusal of a checkout without `src`, `tests` or any
  literal; one read per checkout; every profile of this checkout refused in
  three cases on both paths; one character more admitted; and
  `measured-profile` in two cases.
- **No edit for a new test profile:** on HA batch 45's tree (`5b260e8b`),
  with only this module and suite copied in, the suite passes its 631 checks
  on both shells, and the module refuses all 13 profiles there, `lane-a.1`,
  `measured-s8` and `membership-fixture.1` included.
- **Red first,** the same on both shells:
  - The review's first suite (`714440b0`, 647 checks) against `85e5462c`'s
    module: 24 failed. They are its exact list and scan (the constant was
    absent), the nine k checks (the function was absent), its ten refusals
    and the three w1 rows. On the HA batch 43 merge (`5d287fa4`) the same
    suite failed exactly its scan, naming lane S's `s-fixture.1`.
  - The final suite against the merge's module, which refuses the fixed
    seven: 5 of 631 failed. They are the four checks of the read (the
    function is absent) and the refusal of every profile of this checkout
    (`m`, `other` and `s-fixture.1` were admitted).
- **Mutants:** KR00-KR19 on the final module, each run on both shells in
  its own scratch worktree, one at a time in each, with the edited file
  restored byte for byte and re-hashed after its run. Every mutant is killed
  on both shells except the comment-only control KR00, with the same killing
  check and failure count on each shell. KA01 and KA02 are not mutants: they
  edit product test sources, and the suite must stay green because the
  module and the suite both read the new literal.

| Mutant | Exact change | First killing check | Failed |
|---|---|---|---:|
| KR00 | A comment line after `#Requires` | Survived: all 631 checks pass | 0 |
| KR01 | J divides by 15 instead of k | `journal N16 (K2)` | 2 |
| KR02 | The derivation returns 16 whatever its inputs | `journal k [entries=4096 segment=1048576 line=131072] is 8` | 4 |
| KR03 | k ignores `ENTRIES_PER_SEGMENT` | `journal k [entries=8 segment=1048576 line=65536] is 8` | 2 |
| KR04 | k ignores the byte bound | `journal k derives from the pinned constants and is 16 today` | 8 |
| KR05 | k = 0 admitted | `journal k refuses a segment that holds no line [entries=4096 segment=1048576 line=1048577]` | 2 |
| KR06 | The read skips `tests` | `product test profiles are this checkout's own, re-derived independently` | 4 |
| KR07 | Case-sensitive comparison | `record refuses every product test profile of this checkout, in any case and on both paths` | 2 |
| KR08 | The refusal skipped under `AllowFixture` | `record refuses every product test profile of this checkout, in any case and on both paths` | 3 |
| KR09 | Prefix match instead of equality | `record admits one character more than a product test profile` | 1 |
| KR10 | w1 rows budgeted | `a writer row using the deferred w1 refuses [w1]` | 3 |
| KR11 | w1 rows skipped | `a writer row using the deferred w1 refuses [w1]` | 3 |
| KR12 | The zero-line guard dropped | `journal k refuses a segment that holds no line [entries=4096 segment=1048576 line=0]` | 1 |
| KR13 | The read matches the `:` forms only, missing an assignment | `product test profiles are this checkout's own, re-derived independently` | 3 |
| KR14 | The read doesn't recurse | `product test profiles are this checkout's own, re-derived independently` | 3 |
| KR15 | An empty read admitted | `product test profiles: a checkout without src, tests or any literal refuses` | 1 |
| KR16 | One cache for every checkout | `product test profiles: every literal form, both trees, recursively, and nothing else` | 3 |
| KR17 | `measured-profile` dropped | `product test profiles are this checkout's own, re-derived independently` | 6 |
| KR18 | A missing `src` or `tests` not refused | `product test profiles: a checkout without src, tests or any literal refuses` | 1 |
| KR19 | Every file type read, not only `.rs` | `product test profiles: every literal form, both trees, recursively, and nothing else` | 1 |
| KA01 | `contract_tests.rs:34` renames its profile to `renamed-measurement` | Stays green, as designed: all 631 checks pass | 0 |
| KA02 | `server_writer_authority_cli.rs:51` uses `cli-fixture.2` | Stays green, as designed: all 631 checks pass | 0 |

- **Fresh verify:** a fresh worktree of the pushed head: every HA
  PowerShell suite passes on pwsh, and the eight suites CI runs on 5.1 pass
  there too (27 runs).

## Wiring by the S8 owner

Done: the phase-1 step and image receipt v3 (decision 41 W7), then the rest on 2026-12-05 (readiness section 8, "Implemented"):

- the phase-1 step, image receipt v3, `-Mode Plan`'s printing and `Assert-VLiteS8CommandScope`'s admission;
- the phase-2 probe execution and its readout (`Invoke-VLiteS8WriterImageProbe`, `Read-VLiteS8StepLine`), printed and admitted the same way;
- `configurations.capacity` as the approved record, read against its `sha256` as the approved hash. The s8-inputs version is unchanged: the record replaces the hash-only file in place;
- `templates.ps1`'s secret `writer-image-capacity-g1` and the allowlist;
- body admission of the flag and path for w0 (w1 is deferred by decision 35(h)), and its refusal for gw and drv;
- generation before w0 exists: `Read-VLiteS8Measurement`, `Assert-VLiteS8CapacityVolume` at w0's vCPUs, `Measure-VLiteS8CapacityBudget` over the w0 rows, then `ConvertTo-VLiteS8CapacityFile`;
- the evidence fields: the record's, the line's and the file's exact bytes, published create-only after the evidence container's readiness, as phase 2's `writerImageCapacity` ArtifactRefs.

`Assert-VLiteS8CapacityVolume` also bounds the restore peak (`additional_peak_bytes` + `free_reserve_bytes`) by the CPU tier's allotment, with the same `restore volume fit` refusal. S2 measured statvfs at ACA's `/data` as the node's disk, so that bound held only through the budget before. The inode fit stays node-level. The suite's red run and its 647 checks on both shells are recorded in readiness section 8's last bullet.

S2 ported the wiring onto the CI line (`113451db`, on N5's `fa2dd8b9`) and, under the coordinator's capacity rows ruling (2026-12-05), declared each w0 row's terms (`77da832b`):

- The scenario table carries S, snapshots, checkpoints and failed appends for each live or refusal row on w0, derived in readiness section 8 ("S per scenario"): (1, 9, 96, 0) for S8-01, -02, -03, -04 and -14, and (0, 0, 0, 0) for the two S8-03 refusals. With the fixture record, S8-01 binds at 791,478,272 bytes.
- ValidateInputs checks the record's budget over every w0 row before any Azure call, and refuses a run longer than 8 h or with snapshots more often than hourly or checkpoints more often than every 5 minutes. Generation checks the budget again.
- **The generator against the product's, byte for byte.** D9's mode (a) regenerates the admitted file from the retained record and measurement with `writer_authority::image::capacity::generator::generate` (`d9_readers/capacity.rs`, `verify_capacity`), so the harness's file must be exactly that output. Both suites already pin the same 620-byte golden (`1dc90096…`; `generator/tests.rs` `the_golden_output_is_the_harness_bytes_and_production_refuses_its_profile`, and K26/K27 here). S2 also checked two more vectors once, outside the checkout (WSL, rustc 1.99.1, a scratch test over the port's first tree, on `8d5e0d0d`; the generator, the D9 reader, `capacity.rs` and `cloud_backup.rs` are unchanged from there to `fa2dd8b9`):
  - the qualify suite's own record (`vlite-s8-qual-0p5cpu.1`) and probe line, as phase 2 generates and publishes them: 656 bytes, SHA-256 `6c790f087fd8bb03daeeea15891f7674de8debac9984bb9178340e057f860e70`;
  - an edge vector, with a u64::MAX budget and volume, `"measured":"root"` and an unnamed filesystem magic (`0x2fc12fc1`): 628 bytes, SHA-256 `39d04343e87b6c514468080d75df2d867bdce2400f572335baefc18b50b8a2a1`.
  - `generate(record, line)` returned each file's exact bytes. A copy with one changed digit failed the same test, so the comparison is real.
- **The filesystem.** S2 measured ACA's `EmptyDir` at `/data` as `ext4` (`0xef53`), and the foundation refuses `overlay`, so the rehearsal records `platform.filesystem` as measured (readiness section 8).

**The W1b listing: done** (coordinator ruling, 2026-12-05). D9's `verify_capacity` refuses unless the approved record's SHA-256 is in the committed acceptor policy's list (`d9_readers/capacity.rs`). The harness now refuses the same thing before any Azure call, with `Assert-VLiteS8CapacityListed` (Public API above, `2d94fceb`, on HA `c75756db`):

- It reads W1b from git at `candidateSha`, never from the working tree. It requires G's own approval criterion: `authorize.rs` refuses "acceptor policy is a draft" unless the status is `PolicyStatus::Approved`, which `policy.rs` spells `approved`.
- `capacity.approved_records` must list `configurations.capacity.sha256` exactly once, compared ordinally.
- Run's start check in `Invoke-VLiteS8Qualification` calls it once, for valid inputs only, with `candidateSha`, `configurations.capacity.sha256` and the checkout (batch 72); its refusal is one of Run's start reasons. Rehearsal and Image are exempt. The committed W1b is still the draft, with a 64-zero placeholder, so Run refuses until an approved W1b lists the record. That is the intent. QDW's suite pins the call: Run against the checkout's HEAD refuses `W1b at candidateSha is not approved`; with the check stood in, only Run asks, with exactly those three arguments, a passing listing adds no reason, and a refusal reaches Run's reasons unchanged.
- **Red** against the base's module (`c75756db`, the same blob as `41d89c72`'s), with the final tests, on both shells: 656 checks, 9 failed. They are the nine listing checks: the function and the two constants don't exist yet.
- **Green** at `2d94fceb`: 656 checks, 0 failed, on pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711.
- **Mutants:** 23 single edits of `s8-capacity.ps1`, each run on both shells in a detached worktree of `fe8b0c9a`, whose module and suite are byte-identical to `2d94fceb`'s. 21 are killed on both shells. The comment-only control survives, and ML10 is equivalent:

  | ID | Mutant | Killed on both shells by |
  |---|---|---|
  | ML00 | Comment-only control | Survives (control) |
  | ML01 | candidateSha's syntax check removed | `a commit without W1b, an unknown commit or a malformed candidateSha refuses` |
  | ML02 | The record hash's syntax check removed | `the record's SHA-256 is lowercase hex` |
  | ML03 | The commit check removed, so a tree SHA is read | `a commit without W1b, an unknown commit or a malformed candidateSha refuses` |
  | ML04 | The absent-blob check removed | `a commit without W1b, an unknown commit or a malformed candidateSha refuses` |
  | ML05 | The size check removed | `a malformed or oversized W1b refuses` |
  | ML06 | The size bound off by one (`-ge`) | `a malformed or oversized W1b refuses` |
  | ML07 | Lenient UTF-8 decoding | `a malformed or oversized W1b refuses` |
  | ML08 | The top-level object check removed, so `[<policy>]` reads as the policy | `a malformed or oversized W1b refuses` |
  | ML09 | The reader's refusal not mapped to the fixed message | `a malformed or oversized W1b refuses`; `errors never echo listing input` |
  | ML10 | The object type check removed | Survives: equivalent. Past the top-level `{` check, the shared reader always returns a hashtable, so the check only keeps the refusal's fixed message. |
  | ML11 | `status` matched in any case | `the draft refuses, by G's criterion` |
  | ML12 | `approved` compared in any case | `the draft refuses, by G's criterion` |
  | ML13 | The status check removed | `the draft refuses, by G's criterion`; `W1b is read at candidateSha, never from the working tree` |
  | ML14 | `capacity` matched in any case | `a record W1b doesn't list exactly once, compared ordinally, refuses` |
  | ML15 | `approved_records` matched in any case | `a record W1b doesn't list exactly once, compared ordinally, refuses` |
  | ML16 | The capacity object check removed | `a record W1b doesn't list exactly once, compared ordinally, refuses` |
  | ML17 | The records array check removed | `a record W1b doesn't list exactly once, compared ordinally, refuses` |
  | ML18 | The record string check removed | `a record W1b doesn't list exactly once, compared ordinally, refuses` |
  | ML19 | Records compared in any case | `a record W1b doesn't list exactly once, compared ordinally, refuses` |
  | ML20 | At least once instead of exactly once | `a record W1b doesn't list exactly once, compared ordinally, refuses` |
  | ML21 | git's exit code ignored | `a commit without W1b, an unknown commit or a malformed candidateSha refuses` |
  | ML22 | W1b read from the working tree | `W1b is read at candidateSha, never from the working tree`; `a commit without W1b, an unknown commit or a malformed candidateSha refuses` |

**The listing cases hold under either W1b status** (the coordinator, 2026-12-05, before the approval lands). The cases built every variant from the committed W1b by rewriting its literal `"status":"draft"`. Under an approved W1b that rewrite matched nothing, so three cases committed approved bytes where they meant a draft and failed: `the draft refuses, by G's criterion`, `W1b is read at candidateSha, never from the working tree` and `a malformed or oversized W1b refuses`. The fixture now rewrites the status and the records whatever they are, and refuses a rewrite that doesn't match exactly once (`Set-ListedField`), so no case can read the committed bytes unchanged by accident. The committed W1b itself is checked by its status: a draft refuses with its placeholder record; an approved one admits exactly the records it lists and refuses any other.
- **Red:** the old cases, with the approved W1b (run actor `72f988bf…`, record `91b7fc83…`) written over the committed one: 657 checks, 3 failed, on pwsh 7.6.10.
- **Green:** 657 checks, 0 failed, under the committed draft and under that approved W1b, on pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711.
- **Mutants** (pwsh 7.6.10, each run under the committed draft and under that approved W1b, with the same killers under both):
  - the comment-only control survived (657 checks, 0 failed);
  - the status check removed (ML13's edit) was killed by `the draft refuses, by G's criterion` and `W1b is read at candidateSha, never from the working tree`;
  - W1b read from the working tree (ML22's) was killed by `W1b is read at candidateSha, never from the working tree` and `a commit without W1b, an unknown commit or a malformed candidateSha refuses`;
  - `approved` compared in any case (ML12's) was killed by `the draft refuses, by G's criterion`.

  These are the table's killers for ML13, ML22 and ML12.

**The approvals record's listing: a deliberate non-check** (coordinator ruling, 2026-12-05). The approvals record is opaque and checked by hash only, by design. W1b's `approved_records` is the authoritative listing, and D9's `verify_capacity` enforces it in the product.

**Agent decisions 1-3: confirmed** (coordinator, 2026-12-05):

1. The capacity logic stays in QDW. There is no `s8-capacity-wiring.ps1`.
2. MR00 is dropped. MQ00 is QDW's comment-only control.
3. MZ11 is equivalent: `Get-VLiteS8SortedKeys` reads `PSBase.Keys`, which is empty for every non-dictionary, so the exact-keys test refuses with the same message. The type test stays, so W1a isn't re-staled.

## Live verification still required

- the ACR run and its marker
- the allotment table
- `statvfs` on an `EmptyDir`

## The writer's secret-projection witness (`55aeefd2`)

**The defect.** S7a found it on 2026-12-05 and the coordinator verified it. `templates.ps1` projects `writer-image-capacity.json` for every disposable-v1 writer (readiness section 8), but `secret_projection.rs`'s `role_files("writer")` planned only five files. With the witness env set, every such writer's `/ready` answered 503 `secret_projection_incomplete`, "unplanned: [writer-image-capacity.json]". So no disposable-v1 writer from `templates.ps1` or `deploy.ps1`, and no S8 w0, could become ready.

**The fix** (`55aeefd2`, on batch 70's `52b2e703`; batch 71):

- `role_files(role, capacity)` adds the writer's capacity set: its five files and `writer-image-capacity.json`, in byte order.
- `SecretProjection::plan_writer_image_capacity(capacity_file)` plans the file, and so requires it, exactly when the writer starts with `--writer-image-capacity-file` (disposable-v1). Without the flag the plan is unchanged, so a mounted capacity file stays unplanned. A gateway or reader binding refuses.
- `vlite-server.rs` applies it right after the profile checks, so refusal precedence and the env contract are unchanged.
- A drift guard in `disposable-writer-template.test.ps1` parses `role_files` as written. It renders the gateway, the legacy writer, the disposable-v1 writer and the reader through `templates.ps1`, and requires each projected set to equal its `role_files` set, in byte order. It also requires `secret-materialization.ps1`'s legacy sets to match.

**Evidence** (toolchain 1.100.0; pwsh 7.6.10):

- **Red,** against a no-op stub that keeps the old plan: the two new tests in `secret_projection.rs` fail with "unplanned: [writer-image-capacity.json]". One of them fails at `/ready`, which answers 503 where 200 is expected. The guard, against batch 70's `role_files`, fails with "templates.ps1 projects the writer+capacity files [...], but secret_projection.rs role_files plans []".
- **Green:**
  - fmt, and clippy with all targets and features and `-D warnings`;
  - the lib with `server` (4340 passed, 17 ignored) and with `server,ha-fault-barriers` (4407, 17);
  - `server_cli` (35) and `server_writer_authority_cli` (8);
  - the template suite, with 175 refusals as at base. It runs on pwsh only (`#Requires -Version 7.2`);
  - W1a is unchanged: `s8-producer-policy.test.ps1` passes 271 checks on both shells.
  - On batch 71's merged tree (`c75756db`), the coordinator reran clippy with all features, the template suite and the secret-projection tests: all green.
- **Mutants:** single edits in a detached worktree of `55aeefd2`. Each runs against the lib's `secret_projection` tests and the template suite; the call-site mutants also run against both CLI suites.

| ID | Mutant | Result | Killed by |
|---|---|---|---|
| RW0 | Comment-only control in `secret_projection.rs` | Survives (control) | - |
| RW1 | The conditional negated | Killed | Both new Rust tests |
| RW2 | Always plans the file | Killed | Both new Rust tests |
| RW3 | Never plans it (the defect) | Killed | Both new Rust tests |
| RW4 | Plans it for any role | Killed | `only_a_writer_plans_its_capacity_profile_and_the_digest_binds_it` |
| RW5 | The capacity set drops the file | Killed | Both new Rust tests; the guard |
| RW6 | The capacity set out of byte order | Killed | `only_a_writer_…`; the guard's byte-order check |
| RW7 | Every binding plans the capacity set | Killed | 6 of the 7 `secret_projection` tests |
| GW2 | The gateway set drops `signing-key` | Killed | 3 existing Rust tests; the guard |
| GW3 | The reader set renames `reader.json` | Killed | The guard only |
| GW4 | `secret-materialization.ps1`'s writer set drifts | Killed | The guard only |
| GW0 | Comment-only control in `templates.ps1` | Survives (control) | - |
| BW1 | The call site never plans the file | Survives | - (residual below) |
| BW2 | The call site always plans it | Survives | - (residual below) |

All ten mutants of the conditional, the sets and the guard's sources are killed, and both controls survive.

**Residual: the call site.** `vlite-server.rs`'s call, `plan_writer_image_capacity(writer_image_capacity_file.is_some())`, has no unit seam: the binary has no unit tests, and the witness mount is fixed at `/run/vlite`. So BW1 and BW2 survive every local suite. Their end-to-end check is S8 w0's `/ready` with the witness env set.
