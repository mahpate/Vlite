# DD-009 S2: D9's runtime and capacity readers (decision 41, packet P2)

Owner: S2. Decision 41 (D9 v1, `dd009-d9-v1.md`) gives S2 packet P2: the
evidence w0 publishes at its claim, and plain reader functions that S5's P5
delegates `TrustedInvocation`'s `runtime()`, `capacity_file()`,
`verify_capacity()` and the `s2-c` part of `verify_prerequisite()` to. S2
does not edit `trusted_invocation.rs` or `qualification.rs`; every reader
returns G's refusal, 409 `qualification_missing` naming the failed check, so
each delegation is one line.

| Part | What | Where |
|---|---|---|
| P2a | W4: w0's capacity record, `members/<nonce>.capacity.json` | `writer_authority/image/membership.rs`, `disposable.rs` (`claim_steps`) |
| P2b | The unmemoized executable hash and `S2C_PROTOCOL` | `writer_authority/image/capacity.rs` |
| P2c | The S8 capacity-file generator, ported | `writer_authority/image/capacity/generator.rs` |
| P2d | The readers | `tenant_provisioning/d9_readers/{capacity,runtime}.rs` |

## P2a: the capacity record (W4)

Specified in `dd009-s2-membership.md` (W4, `vlite.writer-image-claim-capacity/1`).
In `claim_steps`, after the restore's release and `check_write_enable`, and
before the local and central claim requests, w0 samples its volume under the
ledger lock (`Volume::sample`). A volume that can't be measured refuses 507
`writer_image_space_insufficient`; a ledger fault refuses as C2's
reservations do (`image::capacity_refusal`). It then publishes the record
create-only with an exact readback. Other bytes at the name refuse 409
`writer_image_attempt_exists`; a store error refuses 503
`writer_authority_unavailable`. Either way, no claim is sent.

## P2b: the fresh hash and the protocol

- `capacity::fresh_binary_sha256()`: the running executable's SHA-256 on
  every call, never memoized. It reads `/proc/self/exe` on Linux and
  `current_exe()` elsewhere (agent decision 31). `running_binary_sha256()`
  keeps its memo and shares the hashing helper.
- `capacity::S2C_PROTOCOL = "vlite.s2-c/1"`. It is bumped on any change to a
  C format or to C's admission.

## P2c: the generator

`generator::generate(record, measurement_line) -> Result<Vec<u8>, &str>`
regenerates the capacity file byte for byte as the harness's
`ConvertTo-VLiteS8CapacityFile` writes it (`dd009-s8-capacity.md:100-108`),
with checked arithmetic. Its 29 tests port the vectors of
`deploy/azure-container-apps/ha/s8-capacity.test.ps1`. P2d adds
`generator::measured_volume(line)`: the line's available bytes and inodes,
checked by the same parser.

## P2d: the readers

All take explicit inputs; nothing is cached between calls.

### The successor (decision 41 section 1)

`capacity::successor(authority, prefix, point, retained_file) -> Successor`
reads the authority record afresh, then:

- **Mode (a)** (`Successor::Seed { epoch, file }`): only at
  `CallPoint::Publication`, and only while the record's `base` is None, E's
  `writer-attempts/v1/e-<E>/claim.json` is NotFound and E's membership head is
  NotFound. Only then is `retained_file()` called, and its bytes are the
  capacity file.
- **Mode (b)** (`Successor::Claimed`) otherwise, and always at
  `CallPoint::Work`. Before w0's claim it refuses: "writer epoch E has no
  claim yet (pending)". The claim receipt must name E twice and the record's
  writer. The member is `Membership::lookup(receipt.attempt.nonce)`, never
  the latest member; it must have its claim request, and its observation
  (revision, etag, base) must be the receipt's. Its capacity record must
  verify against it, and the record's file is the capacity file (agent
  decision 33).

Every unreadable read refuses, naming it.

### `capacity_file()` and `verify_capacity()`

- `capacity::capacity_bytes(authority, prefix, point, retained_file)`: the
  successor's file, exactly.
- `capacity::verify_capacity(successor, file, approval)`, where `Approval`
  carries the retained measurement line and approved record (G's
  `artifact()`), W1b's `capacity.approved_records` and the trusted clock:
  1. the parsed file is the successor's bytes;
  2. the approved record's SHA-256 is listed;
  3. the generator regenerates exactly those bytes from the record and the
     measurement;
  4. C2's `admit` admits the restore envelope's additional peak on a fresh
     volume of the measured size (agent decision 30). This is attributed, not
     observed.
  5. In mode (b) only: the capacity record is the file's (digest), E's and
     the member's (nonce); its claim-time sample admits at a zero peak; and
     it was sampled no later than the claim, which is no later than now.

"Fresh" in v1 means the claim-time sample, taken under the ledger lock just
before the claim, plus C2's re-sample and 507 on every reservation while
serving. Residual: no headroom proof at D9 time.

### `runtime()`

- `runtime::read_image_receipt(evidence, name)`: W7's exact bytes, at most
  16 KiB, read once.
- `runtime::image_receipt(bytes, run_id, candidate_commit)`: W7,
  `vlite.s8-image-receipt/3`, strictly. It must be closed, re-encode to its
  exact bytes, and hold printable ASCII only. Its schema, a `sha256:` digest,
  a 64-hex `binary_sha256`, an alphanumeric `binary_run_id` of 1-32 bytes, and
  `platform` = `linux/amd64` are checked. `runId` and `candidateSha` must be
  the binding's.
- `runtime::runtime_observation(receipt, run_id, candidate_commit, process,
  successor) -> Runtime`, where `Process::observe()` is `std::env::consts`
  plus `fresh_binary_sha256()`:
  - the fresh hash must be W7's `binary_sha256`, and in mode (b) the claimed
    member's;
  - the process must be `linux`/`x86_64`, W7's `linux/amd64`;
  - `image_digest` is W7's digest, and `filesystem` is the admitted capacity
    file's `platform.filesystem`. Both are attributed, not observed. w0's
    `check_platform` proved that filesystem against `statfs` before it
    registered.

  Residual: v1 proves the executable, not the image's other layers.

### `s2-c`

`verify_prerequisite` for kind `s2-c` is three checks:

- the compiled `S2C_PROTOCOL`;
- the committed policy's entry for it (P5 and W1b);
- in mode (b), `capacity::s2c_live_fact(successor, binary_sha256)`: the
  claimed member is a `disposable-v1` writer, measured by the admitted file
  (its `capacity_profile_digest` is the file's SHA-256), running the
  binding's binary.

There is no ancestry check.

### P5's delegations

- `runtime()` = `runtime_observation(&read_image_receipt(evidence, locator)?,
  &binding.run_id, &binding.candidate_commit, &Process::observe(),
  &successor(..)?)`
- `capacity_file()` = `capacity_bytes(authority, prefix, point, &|| retained)`
- `verify_capacity(candidate, file)` = `verify_capacity(&successor(..)?, file,
  &Approval { measurement, approved_record, approved_records, now_unix_ms })`,
  with the measurement and record read by `artifact(&candidate.capacity.*)`

`point` is G's call point, which P5 knows; the authority prefix, the evidence
locator and the `retained_file` closure come from P5's trusted context.

## W7, agreed with the CI child

`vlite.s8-image-receipt/3` is v2's 19 camelCase fields plus `binary_sha256`
and `binary_run_id`. It is canonical C(x) in the restricted profile, with no
BOM and no LF. It has no `runtime_platform` (agent decision 32). The golden
vector is 1183 bytes, SHA-256
`c334a61f7621d7fc5adfe685a678628de291f48ee89a1f15258762a26e1c050e`; the
runtime tests pin it, and the CI child's W7 producer pins the same bytes.
The entrypoint is `/usr/local/bin/vlite-server` (Dockerfile:80, :88), and the
harness admits exactly that command (`Assert-VLiteS8Body`,
qualify-disposable-writer.ps1:503), so `/proc/self/exe` is the file W7 hashes.

## Agent decisions for confirmation

- **30.** Mode (a)'s arithmetic is C2's own `admit` on a fresh volume of the
  measured size (zero used, reserved and reserved inodes) at the restore
  envelope's additional peak. An admitted positive peak implies a zero peak
  admits. Mode (b) adds `admit` of the claim-time sample at a zero peak.
- **31.** The fresh hash reads `/proc/self/exe` on Linux.
- **32.** W7 has no `runtime_platform`. Decision 41's "plus platform" is v2's
  `platform`, mapped explicitly. W7 is bounded at 16 KiB and must re-encode
  exactly.
- **33.** Successor resolution also requires the member's claim request and
  its observation to equal the claim receipt's. A claimed member without a
  capacity record refuses, with no fallback to the retained file.

## Test-first evidence (Windows, stable 1.99.1)

- P2a/P2b red, 6a27760f:
  - `server`: `FAILED. 2 passed; 4 failed`
  - `server,ha-fault-barriers`: `FAILED. 2 passed; 7 failed`
- P2a/P2b green, 709c6841:
  - `server`: `ok. 6 passed`
  - `server,ha-fault-barriers`: `ok. 9 passed`
  - `writer_authority::` + `image_quarantine::`: `ok. 308 passed; 0 failed; 1 ignored`
- P2d red (each reader stubbed to refuse): `FAILED. 1 passed; 11 failed`
- P2d green: `ok. 41 passed` (the 12 reader tests and the 29 generator tests)

## Mutants

Each mutant is a single edit, applied to a pristine copy outside the checkout
(a `git archive` tar). The selector runs once, then the file is written anew
from the tar and compared byte for byte before the next mutant. Stable 1.99.1;
the Linux lanes ran in WSL Ubuntu 24.04.

- **P2a and P2b**: 27 mutants at 709c6841 (Linux, `server`, selector
  `server::writer_authority::`). 25 are killed.
  - W4-V08 and W4-V09 survive alone, at 8d80eb25 too: they are an equivalent
    pair. `valid_capacity` also checks the parsed file's measurement against
    the member's, and that digest is the SHA-256 of the same bytes. So each
    check follows from the other, and both refuse with the same error.
  - Their double mutant drops both checks, and
    `a_capacity_record_that_disagrees_with_its_member_is_refused` kills it
    (at 8d80eb25).
  - The first lane didn't apply mutants 0-14: the tar has CRLF line endings.
    They were rerun with a CRLF-aware applier.
  - In that rerun, W4-V08 was "killed" only by the probe flake that
    8d80eb25 fixes. It was run again at 8d80eb25, where it survives.
- **P2d**: 46 mutants at 5246524d (Windows, `server`, selectors `d9_readers::`
  and `capacity::generator::`). 45 are killed.
  - D9-R12 drops `read_image_receipt`'s own bound. It survived because the
    fake store enforces `get`'s bound itself.
  - 40cee435's `Unbounded` store test kills it (at 40cee435).
- **P2c**: 50 of 50 are killed (the generator's tests, on Windows, by the P2c
  agent).

P2a and P2b:

| Mutant | Verdict | Killed by |
|---|---|---|
| W4-V01 schema unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V02 epoch unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V03 nonce unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V04 volume unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V05 sample volume unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V06 sample profile unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V07 sample measurement unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V08 record digest vs member unchecked | SURVIVED (equivalent; see the pair) | - |
| W4-V09 bytes vs record digest unchecked | SURVIVED (equivalent; see the pair) | - |
| W4-V10 zero sample time accepted | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V11 file measurement unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V12 budget unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V13 overhead unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-V14 free reserve unchecked | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-P01 publish skips verification | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-P02 readback accepts other bytes | KILLED | `a_capacity_record_is_confirmed_by_its_readback`, `a_capacity_record_that_cannot_be_published_sends_no_claim` |
| W4-P03 no readback after a put | KILLED | `a_capacity_record_is_confirmed_by_its_readback` |
| W4-P04 unknown put not read back | KILLED | `a_capacity_record_is_confirmed_by_its_readback` |
| W4-R01 absent record is an error | KILLED | `a_capacity_record_is_published_once_and_read_back_against_its_member` |
| W4-R02 reader skips verification | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |
| W4-D01 no publication | KILLED | `a_capacity_record_that_cannot_be_published_sends_no_claim`, `a_start_publishes_its_capacity_record_before_its_claim_request`, `a_volume_that_cannot_be_sampled_before_the_claim_sends_no_claim` |
| W4-D02 publication after the claim request | KILLED | `a_capacity_record_that_cannot_be_published_sends_no_claim`, `a_start_publishes_its_capacity_record_before_its_claim_request` |
| W4-D03 publication failure ignored | KILLED | `a_capacity_record_that_cannot_be_published_sends_no_claim` |
| W4-D04 unmeasurable volume not 507 | KILLED | `a_volume_that_cannot_be_sampled_before_the_claim_sends_no_claim` |
| P2b-01 fresh hash is the memo | KILLED | `the_fresh_binary_hash_reads_the_executable_on_every_call` |
| P2b-02 fresh hash ignores the test seam | KILLED | `the_fresh_binary_hash_reads_the_executable_on_every_call` |
| P2b-03 Linux hashes another file | KILLED | `the_fresh_binary_hash_reads_the_executable_on_every_call` |
| W4-V08+V09 the record's digest bound to neither the member nor its bytes | KILLED | `a_capacity_record_that_disagrees_with_its_member_is_refused` |

P2d:

| Mutant | Verdict | Killed by |
|---|---|---|
| D9-S01 mode (a) ignores the base | KILLED | `seed_preflight_is_mode_a_only_while_s2s_guard_holds` |
| D9-S02 mode (a) ignores the claim receipt | KILLED | `seed_preflight_is_mode_a_only_while_s2s_guard_holds` |
| D9-S03 mode (a) ignores the membership head | KILLED | `seed_preflight_is_mode_a_only_while_s2s_guard_holds` |
| D9-S04 work may be mode (a) | KILLED | `seed_preflight_is_mode_a_only_while_s2s_guard_holds` |
| D9-S05 unreadable head treated as present | KILLED | `an_unreadable_record_receipt_or_head_refuses` |
| D9-S06 unreadable claim receipt treated as absent | KILLED | `an_unreadable_record_receipt_or_head_refuses` |
| D9-S07 receipt writer unchecked | KILLED | `a_claim_that_does_not_resolve_one_successor_exactly_is_refused` |
| D9-S08 receipt epoch unchecked | KILLED | `a_claim_that_does_not_resolve_one_successor_exactly_is_refused` |
| D9-S09 claim request not required | KILLED | `a_claim_that_does_not_resolve_one_successor_exactly_is_refused` |
| D9-S10 member revision unchecked | KILLED | `a_claim_that_does_not_resolve_one_successor_exactly_is_refused` |
| D9-S11 member etag unchecked | KILLED | `a_claim_that_does_not_resolve_one_successor_exactly_is_refused` |
| D9-S12 member base unchecked | KILLED | `a_claim_that_does_not_resolve_one_successor_exactly_is_refused` |
| D9-V01 parsed file not the admitted one | KILLED | `mode_a_verifies_the_approved_record_the_generator_and_the_measured_volume` |
| D9-V02 approval list unchecked | KILLED | `mode_a_verifies_the_approved_record_the_generator_and_the_measured_volume` |
| D9-V03 generator output not compared | KILLED | `mode_a_verifies_the_approved_record_the_generator_and_the_measured_volume` |
| D9-V04 generator refusal ignored | KILLED | `mode_a_verifies_the_approved_record_the_generator_and_the_measured_volume` |
| D9-V05 mode (a) admits a zero peak only | KILLED | `mode_a_verifies_the_approved_record_the_generator_and_the_measured_volume` |
| D9-V06 measured volume is its total bytes | KILLED | `mode_a_verifies_the_approved_record_the_generator_and_the_measured_volume` |
| D9-V07 measured volume is its total inodes | KILLED | `mode_a_verifies_the_approved_record_the_generator_and_the_measured_volume` |
| D9-V08 record digest unchecked | KILLED | `mode_b_also_verifies_the_successors_claim_time_sample` |
| D9-V09 record epoch unchecked | KILLED | `mode_b_also_verifies_the_successors_claim_time_sample` |
| D9-V10 record nonce unchecked | KILLED | `mode_b_also_verifies_the_successors_claim_time_sample` |
| D9-V11 claim-time sample not admitted | KILLED | `mode_b_also_verifies_the_successors_claim_time_sample` |
| D9-V12 sample after the claim accepted | KILLED | `mode_b_also_verifies_the_successors_claim_time_sample` |
| D9-V13 future claim accepted | KILLED | `mode_b_also_verifies_the_successors_claim_time_sample` |
| D9-L01 live fact ignores the profile | KILLED | `s2c_live_fact_names_the_claimed_disposable_writer_of_the_admitted_file` |
| D9-L02 live fact ignores the measurement | KILLED | `s2c_live_fact_names_the_claimed_disposable_writer_of_the_admitted_file` |
| D9-L03 live fact ignores the binary | KILLED | `s2c_live_fact_names_the_claimed_disposable_writer_of_the_admitted_file` |
| D9-R01 receipt not canonical | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R02 receipt not printable ASCII | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R03 receipt schema unchecked | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R04 digest hex unchecked | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R05 binary hash unchecked | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R06 run id length unchecked | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R07 run id alphabet unchecked | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R08 receipt platform unchecked | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R09 receipt campaign unchecked | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused`, `runtime_names_the_receipts_digest_only_for_the_running_executable` |
| D9-R10 receipt candidate unchecked | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R11 receipt size unchecked | KILLED | `an_image_receipt_that_is_not_canonical_or_not_bound_is_refused` |
| D9-R12 read bound unchecked | KILLED | `the_image_receipt_is_read_once_and_bounded` |
| D9-T01 receipt executable unchecked | KILLED | `runtime_names_the_receipts_digest_only_for_the_running_executable` |
| D9-T02 member executable unchecked | KILLED | `runtime_names_the_receipts_digest_only_for_the_running_executable` |
| D9-T03 process OS unchecked | KILLED | `runtime_names_the_receipts_digest_only_for_the_running_executable` |
| D9-T04 process architecture unchecked | KILLED | `runtime_names_the_receipts_digest_only_for_the_running_executable` |
| D9-T05 filesystem not attributed | KILLED | `runtime_names_the_receipts_digest_only_for_the_running_executable` |
| D9-T06 unhashed executable accepted | KILLED | `runtime_names_the_receipts_digest_only_for_the_running_executable` |

## Validation at 8d80eb25 (P2 merged with HA 291888f4)

- Windows, stable 1.99.1:
  - `cargo fmt --all -- --check`: clean.
  - clippy `--workspace --all-targets --all-features -- -D warnings`: clean,
    at f7efe774. That's the same code except for two test files.
  - `server,ha-fault-barriers`, `d9_readers::` (P1, P2, P3) and
    `image::capacity::`: 115 passed.
- Linux, WSL Ubuntu 24.04:
  - `server,ha-fault-barriers`, `writer_authority::`, `d9_readers::` and
    `image_quarantine::`: 410 passed, 0 failed, 1 ignored (an Azurite case).
  - The full lib, `server`: 4204 passed, 0 failed, 13 ignored.
  - clippy 1.100.1, `--workspace --all-targets --all-features -- -D
    warnings`: clean.
  - MSRV 1.89.0, `check --workspace --all-targets --all-features`: clean.
  - The CLI case under `server,ha-fault-barriers`: 1 passed.
- `tests/api_reference.py` and `tests/graph_build_boundary.py` pass.
- 40cee435 adds only the D9-R12 test. On Windows the runtime tests pass (5),
  and so do the D9 selectors (84, the R12 lane's pristine run).

## Test fixes that ride with P2

- **f7efe774: the capacity child's stdout.**
  `two_real_processes_cannot_oversubscribe_and_exit_stays_charged` re-executes
  the test binary. Its children inherited stdout, so their libtest lines
  joined the parent's section, which W2 reads per group. Running the 130
  `s2-c` lib cases by `--exact` with stderr dropped:
  - before: 5 `test result:` lines, and 125 of 130 cases on whole lines;
  - after: 1 `test result:` line, and 130 of 130.
- **8d80eb25: the probe's statvfs test**
  (`the_volume_is_statvfs_of_the_measured_directory`). Totals compare
  exactly. Free counts must lie in the bracket of two samples taken around
  the probe, widened by 1 GiB and 65536 inodes for churn. 30 runs while 4
  loops churn /tmp:
  - before: 13 failed;
  - after: 0 failed.

## P5: G's live readers, wired (decision 41; `dd009-e7-scope.md` section 17)

On lane I's skeleton `c26efca9` (`mahpate-ha-s5-item8-compose`), S2's file
`trusted_invocation_live_s2.rs` wires "P5's delegations" above over the
invocation's trusted context (`9c2acb98`):

| Reader | P2's reader | Its inputs |
|---|---|---|
| `runtime(inv)` | `runtime_observation` | W7 from the evidence pair at W1b's `locators.image_receipt` under its prefix; the binding's `run_id` and `candidate_commit`; `Process::observe()`; the successor |
| `capacity_file(inv)` | `capacity_bytes` | the authority pair's store and prefix; `call_point()`; the retained file |
| `verify_capacity(inv, candidate, file)` | `verify_capacity` | the successor; `candidate.capacity.measurement` and `approved_record` through G's `artifact()`; W1b's `capacity.approved_records`; `now_unix_ms()` |
| `s2c_live_fact(inv)`, new | `s2c_live_fact` | the successor and the binding's `binary_sha256`, for lane I to compose into `verify_prerequisite` for `s2-c` |

- The successor is P2's `successor` over the authority pair's store and
  prefix at `call_point()`, resolved again by every reader.
- The retained file is `retained_capacity()` read through G's `artifact()`
  (1 MiB). At `work`'s call point there is none, and asking for it refuses
  `qualification_missing`: "capacity: work's call point has no retained
  capacity file (mode (b) only)". P2 asks only in mode (a), which needs
  publication.
- `runtime()` reads W7, then observes the process, then the successor.
  `verify_capacity()` reads the successor, then the retained evidence, then
  the clock.
- Two in-file test seams: `runtime_of(inv, observe)` takes the process
  observer, and `verify_listed(inv, candidate, file, approved)` the approved
  list, since the draft W1b lists only a placeholder. The production entry
  points are pinned too: `runtime()` hashes the running executable, and
  `verify_capacity()` refuses under the compiled W1b what a listing admits.

**Agent decisions, confirmed as written** (coordinator, 2026-12-05, with batch 69,
`23f58f40`).

- **34.** The seams are S2's, in S2's file: lane I needs no `Process` seam.
- **35.** The retained file at `work`'s call point refuses with P2's
  `missing`, S2's reason, not lane I's `unauthentic`.
- **36.** `verify_capacity()` reads the clock last, after the successor and
  the retained evidence, so a claim made between the reads is never "in the
  future".
- **37.** Lane I's `item8_g_refuses_every_reader_without_an_authentic_input`
  pinned the stubs' "no authentic" for S2's three readers. Without a change
  the wired readers fail it: "runtime: DD-009 decision 41 (S2): D9 image
  receipt (W7) is not retained". `1b0a5ed1` (lane I's file, a request to S5)
  required P2's prefix for them. Lane I's line had since given each row its
  own reason, so the merge of that line (`ce384643`) into this branch
  resolves to that form, with each S2 row's own reason: `runtime`, "D9 image receipt
  (W7) is not retained"; `capacity_file` and `verify_capacity`, "D9
  successor: writer epoch 1 has no claim yet (pending)". With every reader
  wired, the merge also removes lane I's `unauthentic`, which no reader
  calls any more, so dead code doesn't fail clippy.

**Tests** (`trusted_invocation_live_s2_tests.rs`). The world is lane I's
owner fixture with S2's evidence written by its product paths: the
authority record; the successor's `Membership::register`,
`publish_capacity` and `request_claim`, and its claim receipt; W7 at its
locator; and the candidate's capacity evidence through `World::retain`.

| Test | Pins |
|---|---|
| `capacity_file_is_the_retained_file_only_at_publication_in_mode_a` | Mode (a) at publication is the offered retained file, through `artifact()` (its retention revision, and G's 1 MiB); at `work` the same state is pending, and the retained file refuses |
| `capacity_file_in_mode_b_is_the_claimed_members_record` | Mode (b) is the capacity record's file, at `work` and at publication, where the retained file is never read |
| `runtime_observes_the_running_executable` | `runtime()` hashes this process: on Linux x86_64 it is W7's runtime; elsewhere it refuses the platform; W7 naming another executable refuses |
| `runtime_reads_w7_at_its_locator_for_the_binding` | W7 at W1b's locator under the evidence prefix, for the binding's run and candidate; absent, outside the prefix, or another run's or candidate's refuses; at `work` before the claim, pending |
| `runtime_in_mode_b_is_the_claimed_members_executable` | In mode (b) the executable must also be the member's; the filesystem is its record's file's |
| `verify_capacity_reads_the_retained_evidence_under_the_compiled_w1b` | Listed, mode (a) verifies. The production reader follows the compiled W1b's membership: it refuses an unlisted record and verifies a listed one, whether or not W1b is a draft (the draft lists only a placeholder). A measurement off its revision, or another approved record, refuses; at `work`, pending |
| `verify_capacity_in_mode_b_checks_the_claim_against_the_trusted_clock` | Mode (b) verifies; a claim after the trusted clock refuses |
| `s2c_live_fact_is_the_claimed_member_running_the_bindings_executable` | The member running the binding's executable passes; another refuses; mode (a) has no live fact; at `work` before the claim, pending |

**Red** (Windows, `server`, against the skeleton's stubs, with the seams
already stubbed): all 8 failed on "no authentic ... exists yet" at the
reader call, after every fixture was built (`p5-red/red-stub.txt`).
**Green**: 8 passed, 0 failed.

**Mutants** (single edits in a copy outside the checkout, `Q:\Temp\mut-p5`,
from the git archive of `1b0a5ed1`; Windows, `server`, selector
`server::tenant_provisioning::trusted_invocation`, whose pristine run is 43
passed, 0 failed; each restored and compared byte for byte). All 19 are
killed:

| Id | Patch | Killed by |
|---|---|---|
| P5S-1 | `capacity_file` always at publication's call point | `capacity_file_is_the_retained_file_only_at_publication_in_mode_a` |
| P5S-2 | `capacity_file` always at `work`'s call point | the same |
| P5S-3 | the successor always at publication's call point | `runtime_reads_w7_at_its_locator_for_the_binding`, `s2c_live_fact_is_the_claimed_member_running_the_bindings_executable`, `verify_capacity_reads_the_retained_evidence_under_the_compiled_w1b` |
| P5S-4 | the successor always at `work`'s call point | those three, and `runtime_observes_the_running_executable` |
| P5S-5 | `work`'s call point offers an empty retained file | `capacity_file_is_the_retained_file_only_at_publication_in_mode_a` |
| P5S-6 | the retained file read at the raw log's 64 MiB, not through `artifact()` | the same |
| P5S-7 | W7 at W1b's `request_prefix`, not its `image_receipt` | the three `runtime` tests |
| P5S-8 | W7 outside the evidence prefix | the three `runtime` tests |
| P5S-9 | W7 from the authority store | the three `runtime` tests |
| P5S-10 | W7 bound to the candidate commit as its run | the three `runtime` tests |
| P5S-11 | `runtime()` against a seed of the admitted file, so no member | `runtime_in_mode_b_is_the_claimed_members_executable` |
| P5S-12 | the measurement read from the candidate's capacity file | both `verify_capacity` tests |
| P5S-13 | the approved record listed by itself, not by W1b | `verify_capacity_reads_the_retained_evidence_under_the_compiled_w1b` |
| P5S-14 | an unbounded clock | `verify_capacity_in_mode_b_checks_the_claim_against_the_trusted_clock` |
| P5S-15 | `s2-c` against the binding's image digest, not its executable | `s2c_live_fact_is_the_claimed_member_running_the_bindings_executable` |
| P5S-16 | the successor under the evidence prefix | six of the eight |
| P5S-17 | `capacity_file` from the archive store | both `capacity_file` tests |
| P5S-18 | the platform not observed: always linux/x86_64 | `runtime_observes_the_running_executable` (on Windows; on Linux x86_64 the patch is equivalent) |
| P5S-19 | the executable not hashed: a constant | `runtime_observes_the_running_executable` |

**Validation.**

- Windows, stable 1.99.1, `server`: `live_s2` 8 passed; `trusted_invocation`
  43 passed at `1b0a5ed1` (the mutants' pristine run); `suffix_context` 21
  passed at `369579dd`; `cargo fmt --all -- --check` clean.
- Linux, WSL, stable 1.99.1, at `369579dd`. The tree was compared equal to
  that commit's git archive.
  - `trusted_invocation`, `d9_readers` and `suffix_context`: 161 passed, 0
    failed. That includes the 8, with `runtime_observes_the_running_executable`
    on its Linux x86_64 branch, and lane I's refusal test with `1b0a5ed1`.
  - The full lib: 4407 passed, 0 failed, 17 ignored.
  - clippy 1.100.1 `--workspace --all-targets --all-features -- -D
    warnings`: clean.
  - MSRV 1.89.0 `check --workspace --all-targets --all-features`: clean.
- At `9c2acb98`, before `1b0a5ed1`, Linux's full lib had 4405 passed and 1
  failed: lane I's refusal test (agent decision 37).
- `tests/api_reference.py` (952 items) and `tests/graph_build_boundary.py`
  pass. Every new item is `pub(super)` or private.
- At `2338b8b1`, the merge of lane I's line `ce384643` (agent decision 37):
  - Windows, `server`: `trusted_invocation`, `d9_readers` and
    `suffix_context`, 179 passed, 0 failed;
  - Linux (the tree compared equal to its git archive): the same selectors
    179 passed, 0 failed; the full lib 4432 passed, 0 failed, 17 ignored;
    clippy 1.100.1 and MSRV 1.89.0 clean.

## FU-D3-1: the suffix world's rewritten variant (`369579dd`)

S5's D3-M9 feeds K's enrollment check no lifecycle record instead of T's.
It survives over `World::new`, whose successor claims T's record by
construction. `World::rewritten()` (S2's `suffix_world.rs`):

- T lands at E+1. Then E+1's record is rewritten raw with T's epoch, writer
  state and base but another revision, `"f" x 32`.
- The successor registers, claims and confirms its first head over that
  revision, so its claim receipt's attempt names it.
- So its strict enrollment verifies with no lifecycle record, and refuses at
  T's: "strict enrollment lifecycle or route differs".
- Nothing else differs from `World::new`. `build` takes a `Start`
  (`Unstarted`, `Started`, `Rewritten`) instead of a `bool`.

`the_rewritten_successor_enrolls_only_unbound_to_t` pins both outcomes. A's
admission makes the same check, so a D3 test that kills D3-M9 calls K's
replay port directly.

- Windows, `server`, `server::tenant_provisioning::suffix_context`: 21
  passed, 0 failed, the world's smoke tests and D3's end-to-end tests
  unchanged. Linux: within the 161 above.
- Mutant FU-M1, the rewritten world that does not rewrite (it is
  `World::new`): killed by `the_rewritten_successor_enrolls_only_unbound_to_t`
  (Windows, from the git archive of `369579dd`; pristine 21 passed).

## Appendix: `s2-c`'s required cases (for W1b)

S2's slice C, from a Linux `--list` at 349ec029: every test under
`image::capacity` (C1, P2b and P2c), `image::probe` (C2a), `image::journal`
(C2b) and `image::history` (C2c); the W4 capacity-record tests of
`image::membership` (P2a); C2c's, C2d's and P2a's named start tests in
`disposable::tests`; and the CLI's capacity-file precheck. Sorted by target,
then case. The Azurite case
`authority_bootstrap_azurite::two_starts_at_the_capacity_boundary_reserve_the_restore_once`
is one of S7's required cases (the `ha-azurite` job), and D9 checks S7 at
the same candidate commit, so `s2-c` doesn't repeat it.
All 130 lib cases passed on Linux with `server,ha-fault-barriers`.
On 2026-12-05, C2b's byte-bound tests J18 to J20 joined (batch 59). The list
now has 134 cases (lib 133, and the CLI's 1), and its SHA-256 is
`a4ba1c59b1478f9b5961c60b5e50d3f9355381fffc8647b4bf3d8f3ca42d46f7`, which W1b
pins from batch 61. J18 to J20 passed on Linux with
`server,ha-fault-barriers` at `87030e65`.

`lib` (`cargo test --locked --features server,ha-fault-barriers --lib`), 133:

```text
server::writer_authority::disposable::tests::a_reservation_resamples_only_a_moved_ledger_and_at_most_four_times
server::writer_authority::disposable::tests::flow::a_capacity_record_that_cannot_be_published_sends_no_claim
server::writer_authority::disposable::tests::flow::a_claim_request_that_cannot_be_published_sends_no_claim
server::writer_authority::disposable::tests::flow::a_claimed_attempt_accounts_its_work_on_its_volume_and_journal
server::writer_authority::disposable::tests::flow::a_failed_allocations_release_is_never_retried
server::writer_authority::disposable::tests::flow::a_failed_release_quarantines_the_restored_attempt
server::writer_authority::disposable::tests::flow::a_planted_work_directory_quarantines_the_restored_attempt
server::writer_authority::disposable::tests::flow::a_release_whose_answer_is_lost_is_never_retried
server::writer_authority::disposable::tests::flow::a_restored_attempt_releases_its_charge_and_a_failed_one_keeps_it
server::writer_authority::disposable::tests::flow::a_root_with_entries_but_no_ledger_is_refused_before_the_authority_read
server::writer_authority::disposable::tests::flow::a_short_volume_at_the_download_quarantines_the_attempt_before_any_payload
server::writer_authority::disposable::tests::flow::a_start_publishes_its_capacity_record_before_its_claim_request
server::writer_authority::disposable::tests::flow::a_start_registers_its_history_after_its_reservation_and_before_its_intent
server::writer_authority::disposable::tests::flow::a_volume_that_cannot_be_sampled_before_the_claim_sends_no_claim
server::writer_authority::disposable::tests::flow::capacity_platform_drift_refuses_before_the_ledger_and_the_authority_read
server::writer_authority::disposable::tests::flow::gate::a_volume_filled_at_the_continue_gate_refuses_the_reservation
server::writer_authority::disposable::tests::flow::review_allocation_failure_does_not_leak_unused_restore_reservations
server::writer_authority::disposable::tests::flow::the_claim_request_is_published_before_the_one_claim_cas
server::writer_authority::disposable::tests::flow::the_restore_envelope_bounds_the_plan_before_any_reservation
server::writer_authority::disposable::tests::flow::the_restore_reservation_precedes_the_attempt_and_admits_equality
server::writer_authority::disposable::tests::the_capacity_file_is_required_and_loaded_at_the_precheck
server::writer_authority::image::capacity::generator::tests::adding_the_margin_overflows
server::writer_authority::image::capacity::generator::tests::an_envelope_term_at_u64_max_overflows_a_checked_addition
server::writer_authority::image::capacity::generator::tests::case_aliases_and_loose_json_refuse_both_inputs
server::writer_authority::image::capacity::generator::tests::doubling_overflows_before_the_margin
server::writer_authority::image::capacity::generator::tests::each_record_bound_refuses_with_its_rule
server::writer_authority::image::capacity::generator::tests::every_number_refuses_each_lexeme_that_is_not_an_exact_u64
server::writer_authority::image::capacity::generator::tests::exact_large_u64_values_are_admitted
server::writer_authority::image::capacity::generator::tests::filesystem_spellings
server::writer_authority::image::capacity::generator::tests::invalid_utf8_refuses_either_input
server::writer_authority::image::capacity::generator::tests::legitimate_profiles_are_admitted_and_carried
server::writer_authority::image::capacity::generator::tests::malformed_record_json_refuses
server::writer_authority::image::capacity::generator::tests::measured_directory_is_root_or_parent
server::writer_authority::image::capacity::generator::tests::measurement_fields_missing_null_or_repeated_refuse
server::writer_authority::image::capacity::generator::tests::measurement_malformed_or_not_one_line_refuses
server::writer_authority::image::capacity::generator::tests::measurement_nonstring_or_nonobject_values_refuse
server::writer_authority::image::capacity::generator::tests::measurement_schema_platform_and_binary_syntax_refuse
server::writer_authority::image::capacity::generator::tests::measurement_unknown_keys_refuse
server::writer_authority::image::capacity::generator::tests::output_at_the_size_limit_is_admitted_and_one_byte_more_refuses
server::writer_authority::image::capacity::generator::tests::profile_grammar_and_fixture_prefixes_refuse
server::writer_authority::image::capacity::generator::tests::record_bounds_admit_their_boundary_values
server::writer_authority::image::capacity::generator::tests::record_fields_missing_null_or_repeated_refuse
server::writer_authority::image::capacity::generator::tests::record_nonstring_or_nonobject_values_refuse
server::writer_authority::image::capacity::generator::tests::record_unknown_keys_refuse
server::writer_authority::image::capacity::generator::tests::record_whitespace_is_admitted
server::writer_authority::image::capacity::generator::tests::the_encoder_carries_the_measured_filesystem_and_binary
server::writer_authority::image::capacity::generator::tests::the_exact_overhead_and_peak_floors_are_admitted_as_a_product_capacity_file
server::writer_authority::image::capacity::generator::tests::the_golden_output_is_the_harness_bytes_and_production_refuses_its_profile
server::writer_authority::image::capacity::generator::tests::the_measurement_hash_covers_exactly_the_line
server::writer_authority::image::capacity::generator::tests::volume_counts_refuse_zero_totals_and_availability_above_totals
server::writer_authority::image::capacity::tests::a_new_volume_at_the_same_path_has_a_new_random_id
server::writer_authority::image::capacity::tests::a_root_replaced_while_a_reserve_waits_for_the_lock_is_refused_after_locking
server::writer_authority::image::capacity::tests::capacity_directory_with_public_permissions_refuses_without_writing
server::writer_authority::image::capacity::tests::capacity_file_binding_refuses_live_charges_and_rebinds_only_when_drained
server::writer_authority::image::capacity::tests::capacity_process_worker
server::writer_authority::image::capacity::tests::corrupted_ledger_and_replaced_volume_identity_fail_closed
server::writer_authority::image::capacity::tests::drained_ledger_rebind_invalidates_an_older_sample
server::writer_authority::image::capacity::tests::each_capacity_inequality_allows_equality_and_refuses_one_over
server::writer_authority::image::capacity::tests::empty_release_changes_nothing
server::writer_authority::image::capacity::tests::fresh_volume_is_durable_and_incomplete_or_nonempty_roots_refuse
server::writer_authority::image::capacity::tests::full_release_compacts_but_partial_release_keeps_the_charge
server::writer_authority::image::capacity::tests::injected_filesystem_drift_refuses_platform
server::writer_authority::image::capacity::tests::injected_filesystem_matches_platform_and_latest_value_wins_per_root
server::writer_authority::image::capacity::tests::injected_unreadable_filesystem_refuses_platform
server::writer_authority::image::capacity::tests::injections_use_canonical_roots_and_latest_values
server::writer_authority::image::capacity::tests::ledger_and_volume_reads_are_bounded_at_the_exact_limit
server::writer_authority::image::capacity::tests::ledger_sum_overflow_is_invalid_not_capacity
server::writer_authority::image::capacity::tests::load_bounds_and_hashes_the_exact_regular_file
server::writer_authority::image::capacity::tests::native_walk_errors_are_never_counted_as_zero
server::writer_authority::image::capacity::tests::outstanding_bytes_and_inodes_participate_in_every_bound
server::writer_authority::image::capacity::tests::oversized_ledger_write_is_refused_before_any_file_is_written
server::writer_authority::image::capacity::tests::parser_accepts_exact_bytes
server::writer_authority::image::capacity::tests::parser_refuses_invalid_inputs_without_echoing_content
server::writer_authority::image::capacity::tests::parser_rejects_unknown_duplicate_and_oversized_documents
server::writer_authority::image::capacity::tests::parser_requires_all_fields_and_integer_numbers_at_every_level
server::writer_authority::image::capacity::tests::platform_checks_binary_filesystem_os_and_architecture
server::writer_authority::image::capacity::tests::reincarnated_root_and_copied_identity_refuse
server::writer_authority::image::capacity::tests::replaced_lock_file_refuses_after_locking
server::writer_authority::image::capacity::tests::reservations_cas_and_partial_release_preserve_charge
server::writer_authority::image::capacity::tests::restore_envelope_limits_and_checked_arithmetic
server::writer_authority::image::capacity::tests::sample_file_and_ledger_fields_are_bound
server::writer_authority::image::capacity::tests::the_fresh_binary_hash_reads_the_executable_on_every_call
server::writer_authority::image::capacity::tests::two_real_processes_cannot_oversubscribe_and_exit_stays_charged
server::writer_authority::image::capacity::tests::unknown_and_fresh_measurements_fail_without_writes
server::writer_authority::image::capacity::tests::walk_accounting_is_platform_neutral_and_fail_closed
server::writer_authority::image::capacity::tests::walk_cap_accepts_exactly_the_cap_including_root
server::writer_authority::image::capacity::tests::walk_includes_subtrees_temporary_files_and_deduplicates_hardlinks
server::writer_authority::image::capacity::tests::zero_peaks_invalid_owners_and_arithmetic_overflow_refuse
server::writer_authority::image::history::tests::a_linked_history_epoch_or_fingerprint_directory_is_never_read
server::writer_authority::image::history::tests::a_record_is_bounded_before_it_is_written
server::writer_authority::image::history::tests::a_record_is_never_replaced_or_reopened
server::writer_authority::image::history::tests::a_record_that_does_not_read_back_exactly_refuses
server::writer_authority::image::history::tests::a_registration_and_its_claim_request_are_published_whole_and_read_back
server::writer_authority::image::history::tests::a_registration_under_a_root_is_in_its_attempts_epoch
server::writer_authority::image::history::tests::a_replica_name_is_recorded_verbatim_or_as_null
server::writer_authority::image::history::tests::an_absent_or_unreadable_history_is_never_an_empty_roster
server::writer_authority::image::history::tests::every_field_of_a_record_is_checked
server::writer_authority::image::history::tests::the_history_is_owner_only
server::writer_authority::image::history::tests::the_process_identity_names_this_process_of_this_boot
server::writer_authority::image::history::tests::the_reader_is_closed
server::writer_authority::image::journal::tests::a_created_journal_reads_back_every_acknowledged_entry
server::writer_authority::image::journal::tests::a_failed_append_changes_nothing_and_the_next_append_rotates
server::writer_authority::image::journal::tests::a_line_is_read_up_to_its_byte_bound_and_refused_above_it
server::writer_authority::image::journal::tests::a_reclaimed_name_reclaims_again_only_after_its_re_registration
server::writer_authority::image::journal::tests::a_rotation_cut_after_its_summary_reads_as_that_summary
server::writer_authority::image::journal::tests::a_segment_is_read_up_to_its_byte_bound_and_refused_above_it
server::writer_authority::image::journal::tests::a_summary_is_read_up_to_its_byte_bound_and_refused_above_it
server::writer_authority::image::journal::tests::a_torn_final_line_is_not_written_and_anywhere_else_is_corrupt
server::writer_authority::image::journal::tests::a_torn_summary_is_ignored_and_a_segment_above_the_newest_summary_is_corrupt
server::writer_authority::image::journal::tests::create_refuses_an_existing_directory
server::writer_authority::image::journal::tests::entries_and_summaries_round_trip_strictly
server::writer_authority::image::journal::tests::nothing_is_replaced_renamed_or_deleted
server::writer_authority::image::journal::tests::persisted_strings_are_json_inert_printable_ascii
server::writer_authority::image::journal::tests::reclaim_cross_checks_name_path_materialized_state_and_bytes
server::writer_authority::image::journal::tests::rotation_happens_after_exactly_b_e_entries
server::writer_authority::image::journal::tests::rotation_happens_before_a_line_would_pass_the_segment_bytes
server::writer_authority::image::journal::tests::the_journal_is_owner_only
server::writer_authority::image::journal::tests::the_largest_open_state_fits_one_summary
server::writer_authority::image::journal::tests::the_open_state_admits_b_s_items_and_refuses_the_next_opening_entry
server::writer_authority::image::journal::tests::transitions_refuse_what_the_open_state_does_not_hold
server::writer_authority::image::journal::tests::upload_debt_survives_settlement_and_rotation
server::writer_authority::image::membership::tests::a_capacity_record_is_confirmed_by_its_readback
server::writer_authority::image::membership::tests::a_capacity_record_is_published_once_and_read_back_against_its_member
server::writer_authority::image::membership::tests::a_capacity_record_that_disagrees_with_its_member_is_refused
server::writer_authority::image::membership::tests::the_capacity_record_is_frozen_beside_its_claim_request
server::writer_authority::image::probe::tests::a_capacity_file_built_from_the_manifest_passes_check_platform
server::writer_authority::image::probe::tests::a_file_symlink_or_missing_parent_root_is_refused
server::writer_authority::image::probe::tests::an_absent_root_is_measured_through_its_parent_and_never_created
server::writer_authority::image::probe::tests::an_unmeasurable_value_is_refused_never_zero
server::writer_authority::image::probe::tests::the_manifest_has_exactly_the_schema_keys_and_types
server::writer_authority::image::probe::tests::the_platform_is_the_running_binary_os_architecture_and_filesystem
server::writer_authority::image::probe::tests::the_probe_writes_nothing
server::writer_authority::image::probe::tests::the_volume_is_statvfs_of_the_measured_directory
```

`server_writer_authority_cli` (`cargo test --locked --features server --test server_writer_authority_cli`), 1:

```text
disposable_capacity_files_are_checked_before_the_authority_is_read
```
