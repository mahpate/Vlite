# DD-009 S8 go gate

## Mechanism

Coordinator rulings 1 and 2 allow Image and Rehearsal only after review. They never authorize Run.
The candidate is the go commit itself, not a separate later commit. Its sole parent is the reviewed commit.
Its only change from that parent adds deploy/azure-container-apps/ha/s8-go.json.
The record therefore names the reviewed parent without trying to embed its own commit hash.

The coordinator reviews the parent, creates the record-only go commit, and pushes that go commit.
The harness caller must establish a clean checkout with HEAD equal to candidateSha before using this gate.
Test-VLiteS8Go receives that candidateSha as Head. It reads committed Git objects, not a working-tree JSON file.
It does not establish checkout cleanliness, move HEAD, create commits, push, or start either mode.
A successful result unlocks only the requested named mode; the caller remains responsible for that execution.

The window starts at the go commit's committer time, not its author's time or the reviewed parent's time.
It ends exactly 72 hours later. A commit up to 300 seconds ahead of the supplied clock is tolerated.
There is no grace period at expiry.

## Record and interface

Dot-source deploy/azure-container-apps/ha/s8-go.ps1 to load the two public functions.
New-VLiteS8GoRecord takes Reviewed and Modes and returns a byte array.
Reviewed must be 40 lowercase hexadecimal characters.
Modes must be a nonempty, unique subset of Image and Rehearsal. The constructor sorts them ordinally.
The constructor throws on invalid input and does not modify the supplied modes array.

For a parent whose hash is forty lowercase a characters, the two-mode record is:

{"modes":["Image","Rehearsal"],"reviewed":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","schema":"vlite.s8-go/1"}

The bytes are UTF-8 without a byte-order mark, with exactly one LF after the closing brace.
Single-mode records contain just that mode. There is no candidate field, timestamp, signature, or review assertion.
The schema is vlite.s8-go/1 and the path is fixed; field spelling, order, and formatting are part of the contract.

Test-VLiteS8Go takes Repository, Head, Mode, Now, and an optional Git script block.
Now must already be an actual UTC DateTime; text, local time, and unspecified time are not converted.
The result is an ordered dictionary with go, reviewed, modes, committedAt, and expiresAt in that order.
Go is Head. The two time strings are UTC, in yyyy-MM-ddTHH:mm:ssZ form.

An injected Git runner takes Repository and Arguments and returns ExitCode as an integer and Stdout as raw bytes.
The default runner uses System.Diagnostics.Process, with -C Repository and -c core.autocrlf=false.
It drains stderr, checks exit status, and reads stdout through BaseStream so a JSON byte-order mark survives.
Runner errors and invalid results are refusals for the rule being checked; they never yield an approval.
The commands, in order, are:

1. cat-file -e, to require the record at Head.
2. cat-file blob, to read that record's raw bytes.
3. rev-list --parents -n 1, to require Head and exactly the reviewed parent.
4. diff --no-renames --name-status, from reviewed to Head, to require the single addition.
5. show -s --format=%ct, at Head, to read the committer time.

## Refusals in order

Every refusal throws exactly s8_go_refused: followed by a space and the rule name.
All text comparisons are ordinal and case-sensitive. A failure stops further Git commands.

1. mode: the requested mode is neither Image nor Rehearsal.
2. head: Head is not exactly 40 lowercase hexadecimal characters.
3. now: Now is not a UTC DateTime.
4. absent: the record does not exist at Head, or Git cannot establish its existence.
5. record: the raw bytes are not exactly the constructor's output for the record's own fields.
6. mode-not-named: the canonical record does not name the requested mode.
7. parents: Head does not have exactly one parent equal to reviewed.
8. diff: the diff is not exactly one addition line for deploy/azure-container-apps/ha/s8-go.json.
9. future: the committer time is more than 300 seconds ahead of Now, or cannot be read as a timestamp.
10. expired: Now is at or beyond the committer time plus 72 hours.

The record check rejects a byte-order mark, CRLF, whitespace, extra or reordered keys, changed schema,
uppercase hashes, Run, wrong-case modes, duplicate modes, unsorted modes, and invalid JSON or UTF-8.
The diff check rejects modifications, renames, and changes to any other file.
The parents check rejects root commits, merge commits, and a record naming a different parent.
Git's parent and diff output must have the expected single LF-terminated line.

## Callers

`-Mode Image` (`Invoke-VLiteS8ImageMode`, in qualify-disposable-writer.ps1) asks for the Image go, and
`-Mode Rehearsal` (`Invoke-VLiteS8Rehearsal`, in s8-rehearsal.ps1) for the Rehearsal go. Each passes candidateSha as
Head and the UTC clock as Now. Each first checks the attestation and the rehearsal's wiring, then validates its inputs,
and that validation refuses a dirty checkout or a HEAD other than candidateSha. The go comes before any Azure call, and
its refusal is the mode's refusal, with azureCalls=0. Run never asks: it keeps the live refusal until the campaign's go.

## Executed checks

The standalone suite is deploy/azure-container-apps/ha/s8-go.test.ps1.
It uses real temporary Git repositories under the system temporary directory, with trailing separators trimmed.
It sets local user.name and user.email and fixed author and committer dates, restores its environment,
and removes its repositories, indexes, object files, and mutant copies after execution.
It does not change the source checkout's branch or commits.

Results on 2026-12-05, after the ordinal guard's fixes (the comparisons are now `[string]::Equals` with
`Ordinal` and integer casts; the behaviour and the anchors' meanings are unchanged):

| Shell | Base suite | Mutants | Comment-only control | Always-pass stub |
| --- | --- | --- | --- | --- |
| PowerShell 7.6.10 | 96 checks passed | G01-G16 killed | G00 survived, 96 checks passed | Failed the suite |
| Windows PowerShell 5.1 | 96 checks passed | G01-G16 killed | G00 survived, 96 checks passed | Failed the suite |

Run the file normally for the base suite. Add -Mutants for the sixteen in-file find-and-replace mutants.
Add -RedFirst to run the always-pass stub first. Both switches can be combined.
Each changed module is copied to disk and parsed before its suite runs in a fresh process of the same shell.
A mutant must fail a suite assertion; a broken anchor, syntax error, or setup failure is not counted as a kill.
G00 changes only a comment and must pass. The red-first stub always approves and fails the first mode refusal.
Successful base execution prints s8-go: 96 checks passed. Failures exit nonzero.

The suite covers both modes, both single-mode records, every refusal, raw CRLF and byte-order-mark records,
Run, unsorted and duplicate modes, uppercase hashes, root and merge go commits, and another changed file.
It covers a record modified instead of added, exactly 72 hours versus one second before expiry,
301 seconds versus 300 seconds of clock skew, subsecond precision, and committer rather than author time.
It also checks rule precedence, exact result order, exact Git arguments, runner failures, and malformed Git output.
The mutants weaken the mode, head, clock, existence, canonical-byte, named-mode, parent, and diff checks;
change the time boundaries, window, skew, schema, sorting, and uniqueness; or strip the raw stdout byte-order mark.

## Residual trust

The harness cannot verify that review occurred or that the reviewer was authorized.
The reviewed field establishes ancestry only; it is not proof of review.
The coordinator is responsible for review and for pushing the go commit.
The caller is responsible for the clean candidate checkout and a trustworthy UTC clock and Git runner.
Nothing in this module grants Run, authenticates a coordinator, or replaces the other S8 safety gates.
