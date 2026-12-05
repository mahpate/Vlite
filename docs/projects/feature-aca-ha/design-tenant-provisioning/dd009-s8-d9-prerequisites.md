# DD-009 S8 D9 prerequisites (W3 producer)

Implements decision 41 W3's producer, `deploy/azure-container-apps/ha/s8-d9-prerequisites.ps1` (packet B-EVID).
From the candidate commit's successful CI run, it produces the three prerequisites that a D9 candidate carries
(`qualification.rs`, `prerequisites: [Prerequisite; 3]`). Each is the W2 producer's record for its kind
([`dd009-s8-s7-provenance.md`](dd009-s8-s7-provenance.md)): a W2 result for the kind's W1b job and required cases at
the candidate commit, retained by the run actor. Its reference alone is the evidence. B-D9 passes in the run actor's
GitHub sender and the store's publishers. Nothing here dispatches CI or calls Azure.

## Contract

- **`Get-VLiteS8D9PrerequisiteExpectations -Policy <W1b bytes>`** returns each kind's W2 expectation in G's order:
  `s2-c`, `s3-b2`, then `cr-s4-1`. It refuses unless all of these hold:
  - each kind's W1b entry passes the W2 producer's reading: C(policy), the kind listed once, a protocol, a job, and
    real cases in order with no placeholder;
  - each protocol is its owner's compiled constant (`dd009-d9-v1.md` section 1.6): `vlite.s2-c/1`, `vlite.s3-b2/1`
    and `vlite.cr-s4-1/1`;
  - W1b lists exactly those three capabilities, in that order, as P1's parser requires ("capability kinds or order").
- **`Invoke-VLiteS8D9Prerequisites`** takes W1b, the candidate commit, one run ID and attempt, T2's sender, the two
  publishers, the resolver and a clock.
  - It checks W1b first, so a bad entry for any kind refuses before GitHub is reached.
  - Then, for each kind in G's order, it runs `Invoke-VLiteS8S7Provenance` with those same inputs, so every W2 is
    its own job's in the one attempt.
  - It checks each record against G's rules: the kind in its place, `implementation_commit` equal to the candidate
    commit, the compiled protocol, and `evidence` exactly `{artifact}`, equal to the kind's W2 reference, with no
    `semantic_digest` (P4 ruling 1).
  - It returns `prerequisites` (the three records, in order) and `results` (each kind's W2 bytes, reference and
    sources).

Each kind checks everything before it retains anything. A later kind's refusal leaves the earlier kinds' objects
retained. They are content-addressed and create-only, nothing references them, and a retry re-publishes the same
sources under the same names. Refusals throw `s8_prerequisites_refused: <rule>`. A kind's own refusal is carried as
`s8_prerequisites_refused: <kind>: <its message>`.

## Golden vectors for the product

`src/server/tenant_provisioning/d9_readers/prerequisite_vectors.json` is this producer's golden production, for S3's
Rust test, which runs each record through `verify_prerequisite`. One canonical line:
- `acceptor_policy`: the exact bytes of a complete, approved fixture W1b, which P1's `parse_acceptor_policy` reads.
  Its entries carry the suite's fixture jobs and cases, and residuals that lead with the names S3 compiles.
- `candidate_commit`: the binding's candidate commit (forty `b`s), which each W2's `head_sha` must equal.
- `prerequisites`: the three records, in G's order.
- `objects`: the ten retained objects, sorted by name, each `{bytes, media_type, name}` with its exact bytes as text.
  They are the one run, then each kind's job, log and W2 result.
- `provenance` and `schema` (`vlite.s8-d9-prerequisite-vectors/1`).

The suite regenerates the file and requires the committed text, ignoring a trailing CR or LF; `-WriteVectors`
rewrites it. A change to this producer's output therefore changes the file, and the product's test, in the same
commit.

## Executed offline evidence (2026-12-04)

Pwsh 7.6 and Windows PowerShell 5.1, on the W2 producer's commit (`2ac157ed`):
- **`s8-d9-prerequisites.test.ps1`: 142 checks on both shells.** It runs against fake GitHub and store APIs, a
  fixture W1b and the committed W1b.
  - The fakes: one run attempt whose job list holds each kind's job, each with its own log in P3b's grammar, and
    recording publishers. The run is P3c's golden run.
  - Production: the records in G's order, each W2 its own job's with its required cases, the captures kind by kind,
    and nothing reached or retained when W1b refuses.
  - W1b refusals: a missing, extra, repeated or reordered capability; a protocol that differs from the compiled one
    by version, case, a trailing space or a swap; a placeholder or unsorted cases in any kind.
  - Production refusals: a failed job, a job missing from the attempt, a required case not run, another kind's log,
    and a job at another commit. Each carries its kind, and the later kinds are never reached.
  - A shadowing producer whose s3-b2 record is wrong in one way: a `semantic_digest`, another kind, commit or
    protocol, an extra or missing member, no record, evidence that is not exactly W2's reference.
  - The committed W1b: its three capabilities in G's order with the compiled protocols, and logs that run exactly its
    cases (s2-c's 131 included) give the three prerequisites.
  - The golden vectors: a complete, approved fixture W1b gives the same records, every retained object is printable
    ASCII with LF, the shared run object is the same bytes each time, and the committed vector file is this
    production.
- **Red:** against a stub module whose functions return nothing, both shells fail at
  `golden: exactly three prerequisites`.
- **Mutants:** 14 and a comment-only control, each run in its own process by `-Mutants`. All are killed on both
  shells, and the control survives. They drop the W1b pre-check, the protocol pin (or make it case-insensitive),
  the capability count or order, the kinds' order, the kind in a carried refusal, each record rule, or the records'
  order.

## Not in it

- **B-D9:** the candidate assembler that takes these records with the S7 evidence from the same run, and the run
  actor's wiring of the sender and publishers.
- **S2's mode (b) live fact for `s2-c`,** a product check (section 1.6).
