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
