# DD-009 S8 go gate

## Mechanism

Coordinator rulings 1 and 2 allow Image and Rehearsal only after review. The batch-73 ruling adds Run to the same go,
one mechanism with no second: a record names the modes it unlocks. Run's composition, the campaign's call, is not yet
wired; it is batch 74's (the coordinator's ruling (b), 2026-12-07). So go-2 names Image and Rehearsal only: Rehearsal
with the producer policy approval, to the CANDIDATE foundation stop, then cleanup and postflight, and no Run. A record
that names Run unlocks nothing yet: Run refuses at its start check with the live refusal.
Batch 74 (the coordinator's ruling Q4) moves the record to version 2, which adds `landed`: a record that names Run
also attests which of the scenario table's prerequisites have landed, and the coordinator, who reviews the go, attests
it (the Landed paragraph below). Version 1 records, go-1b's and go-2's, stay admitted for Image and Rehearsal.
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

Dot-source deploy/azure-container-apps/ha/s8-go.ps1 to load the two public functions. It also loads s8-scenarios.ps1,
the scenario table, from its own folder, unless a caller has loaded it already (QDW loads both). It reads that list
through `Get-Variable`, so a caller under `Set-StrictMode -Version Latest` can load the go alone.
New-VLiteS8GoRecord takes Reviewed, Modes and, for a record that names Run, Landed. It returns a version 2 record's
bytes.
Reviewed must be 40 lowercase hexadecimal characters.
Modes must be a nonempty, unique subset of Image, Rehearsal and Run. The constructor sorts them ordinally.
One list holds the three (`$script:VLiteS8GoModes`), and `Test-VLiteS8GoMode` compares a name with it ordinally, for
the constructor and the gate alike.
Landed is given exactly when Modes names Run; otherwise the constructor refuses. An empty list is an attestation:
nothing has landed. The coordinator's call for go-2, `New-VLiteS8GoRecord <sha> @('Image','Rehearsal')`, passes no
Landed and is unchanged.
The constructor throws on invalid input and does not modify the supplied modes or landed arrays.

For a parent whose hash is forty lowercase a characters, the two-mode record is:

{"modes":["Image","Rehearsal"],"reviewed":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","schema":"vlite.s8-go/2"}

A record for Run with nothing landed, and one for every mode with both prerequisites landed, are:

{"landed":[],"modes":["Run"],"reviewed":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","schema":"vlite.s8-go/2"}

{"landed":["K2b","S5 slice E"],"modes":["Image","Rehearsal","Run"],"reviewed":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","schema":"vlite.s8-go/2"}

The bytes are UTF-8 without a byte-order mark, with exactly one LF after the closing brace.
Single-mode records contain just that mode. There is no candidate field, timestamp, signature, or review assertion.
The schema is vlite.s8-go/2 and the path is fixed; field spelling, order, and formatting are part of the contract.

**Version 1** is the same record without `landed`, with schema vlite.s8-go/1: go-1b's and go-2's records. The gate
still admits it for Image and Rehearsal, since it rebuilds each record in that record's own version. A version 1
record that names Run, or holds `landed`, refuses `record`: version 1 cannot attest what has landed. The constructor
writes only version 2.

**Landed** (the coordinator's ruling Q4; dd009-s8-run-composition.md section 1.3). A version 2 record holds `landed`
exactly when it names Run. It is a sorted, unique list of names from the scenario table's prerequisites,
`$script:VLiteS8ScenarioPrerequisites` (s8-scenarios.ps1: `S5 slice E` and `K2b`).
- That list is the one source. The module keeps no copy, and `Test-VLiteS8GoLanded` compares a name with it
  ordinally. So a name in another case, a near name, or a listed name with an ignorable character (U+00AD, U+200B,
  U+200D, U+FEFF) is not a prerequisite.
- The constructor sorts the names ordinally, and refuses a null list, an unknown name and a duplicate.
- The gate's canonical-byte check refuses the rest: landed without Run, Run without landed, a landed that is not a
  list of strings, unsorted or repeated names, `Landed` in another case, and any other spelling or order.

Test-VLiteS8Go takes Repository, Head, Mode, Now, and an optional Git script block.
Now must already be an actual UTC DateTime; text, local time, and unspecified time are not converted.
The result is an ordered dictionary with go, reviewed, modes, landed, committedAt, and expiresAt in that order.
Go is Head. landed is a string array: the record's own, sorted, and empty for a record that does not name Run
(version 1's included). The two time strings are UTC, in yyyy-MM-ddTHH:mm:ssZ form.

An injected Git runner takes Repository and Arguments and returns ExitCode as an integer and Stdout as raw bytes.
The default runner uses System.Diagnostics.Process, with -C Repository and -c core.autocrlf=false, and starts git with
no inherited GIT_* variable (Clear-VLiteS8GitEnvironment; see the Git environment section below).
It drains stderr, checks exit status, and reads stdout through BaseStream so a JSON byte-order mark survives.
Runner errors and invalid results are refusals for the rule being checked; they never yield an approval.
The commands, in order, are:

1. rev-parse --show-toplevel, to require that git reads Repository itself, not a checkout above it.
2. cat-file -e, to require the record at Head.
3. cat-file blob, to read that record's raw bytes.
4. rev-list --parents -n 1, to require Head and exactly the reviewed parent.
5. diff --no-renames --name-status, from reviewed to Head, to require the single addition.
6. show -s --format=%ct, at Head, to read the committer time.

## Refusals in order

Every refusal throws exactly s8_go_refused: followed by a space and the rule name.
All text comparisons are ordinal and case-sensitive. A failure stops further Git commands.

1. mode: the requested mode is not Image, Rehearsal or Run.
2. head: Head is not exactly 40 lowercase hexadecimal characters.
3. now: Now is not a UTC DateTime.
4. repository: git's top level from Repository is not Repository (Test-VLiteS8GitTopLevel), or git cannot report it
   as one LF-terminated line.
5. absent: the record does not exist at Head, or Git cannot establish its existence.
6. record: the raw bytes are not exactly the constructor's output for the record's own version and fields.
7. mode-not-named: the canonical record does not name the requested mode.
8. parents: Head does not have exactly one parent equal to reviewed.
9. diff: the diff is not exactly one addition line for deploy/azure-container-apps/ha/s8-go.json.
10. future: the committer time is more than 300 seconds ahead of Now, or cannot be read as a timestamp.
11. expired: Now is at or beyond the committer time plus 72 hours.

The record check rejects a byte-order mark, CRLF, whitespace, extra or reordered keys, changed schema,
uppercase hashes, a mode outside the three (Postflight), wrong-case modes (run), duplicate modes, unsorted modes, and
invalid JSON or UTF-8.
Since batch 74 it also rejects version 1 naming Run or holding `landed`, version 2 naming Run without `landed` or
holding it without Run, a `landed` that is null, a string, an object or holds a number, a name the scenario table does
not list (`k2b`, `K1b`, `K2b` with U+00AD or U+200B, raw or escaped), unsorted or repeated names, `Landed`, `landed`
after `modes`, the key twice, and version 3.
Each such record refuses `record` whichever mode is asked for, since the record check comes before the named mode's.
The diff check rejects modifications, renames, and changes to any other file.
The parents check rejects root commits, merge commits, and a record naming a different parent.
Git's parent and diff output must have the expected single LF-terminated line.

## Callers

`-Mode Image` (`Invoke-VLiteS8ImageMode`, in qualify-disposable-writer.ps1) asks for the Image go, and
`-Mode Rehearsal` (`Invoke-VLiteS8Rehearsal`, in s8-rehearsal.ps1) for the Rehearsal go. Each passes candidateSha as
Head and the UTC clock as Now. Each first checks the attestation and the rehearsal's wiring, then validates its inputs,
and that validation refuses a dirty checkout or a HEAD other than candidateSha. The go comes before any Azure call, and
its refusal is the mode's refusal, with azureCalls=0. Each also admits the run's private folder and the paths it writes
there before any Azure call: the rehearsal before its validation, Image after its go (lane 1, F4;
[`dd009-s8-rehearsal-mode.md`](dd009-s8-rehearsal-mode.md)). `-Mode Run`'s transport is built for the Run go
(`New-VLiteS8LiveTransport -GoMode Run`), so its sender asks for that go before its first request. Until batch 74
composes the campaign's call, Run still refuses at its start check with the live refusal, before any request.

Batch 74: the result now carries `landed`. Image prints the go's result as canonical JSON on its `go=` line, and the
rehearsal records it in rehearsal.json (`$Record.go`), so both gain `"landed":[]` for a record without Run. Run's
composition, which the CI child wires, takes `landed` from the Run go's result and passes it to the campaign, where
it decides which scenario rows can run (dd009-s8-run-composition.md section 1.3).

## Git environment and checkout binding (L1-F2)

Pre-go lane 1, finding 2 (report `58f8d5a7`): an inherited GIT_DIR and GIT_WORK_TREE made the harness read another
clean checkout, with nothing mocked. `Get-VLiteS8LocalState` reported that checkout's HEAD and `dirty=false`, and
`Test-VLiteS8Go` accepted that checkout's go. Two rules close it. The first applies to every git process the harness
starts (the table below). The second applies to this module's runner and to `Invoke-VLiteS8Git` in
qualify-disposable-writer.ps1 (QDW), which every read of the harness's own checkout uses: its local state, source
blobs, the producer policy and ancestry.

**No inherited GIT_* variable.** `Clear-VLiteS8GitEnvironment` (this module) removes every variable whose name
starts with GIT_, in any letter case, from a `ProcessStartInfo` before git starts. Both runners call it, and add no
variable of their own. Git honours each GIT_* variable as an override, so none passes:
- git's own list of repository-local variables (`git rev-parse --local-env-vars`; for git 2.56: GIT_DIR,
  GIT_WORK_TREE, GIT_IMPLICIT_WORK_TREE, GIT_INDEX_FILE, GIT_OBJECT_DIRECTORY, GIT_ALTERNATE_OBJECT_DIRECTORIES,
  GIT_COMMON_DIR, GIT_GRAFT_FILE, GIT_SHALLOW_FILE, GIT_NO_REPLACE_OBJECTS, GIT_REPLACE_REF_BASE, GIT_PREFIX, GIT_CONFIG,
  GIT_CONFIG_PARAMETERS and GIT_CONFIG_COUNT);
- the rest of the coordinator's list: GIT_NAMESPACE, GIT_CEILING_DIRECTORIES, GIT_EXEC_PATH, and every GIT_CONFIG*
  name (GIT_CONFIG_GLOBAL, GIT_CONFIG_SYSTEM, GIT_CONFIG_NOSYSTEM, GIT_CONFIG_KEY_<n> and GIT_CONFIG_VALUE_<n>);
- any name a later git adds, since this is a prefix, not a list.

Letter case is ignored because Windows variable names are case-insensitive and Git for Windows reads them so: an
inherited git_dir is GIT_DIR there. This is not hypothetical: the shells these suites ran from inherited
GIT_CONFIG_COUNT, GIT_CONFIG_KEY_<n>, GIT_CONFIG_VALUE_<n>, GIT_CONFIG_PARAMETERS and GIT_EXEC_PATH from their launcher.

**Every git the harness starts** (coordinator, batch 72). The harness's modules are QDW and the closure it
dot-sources, which W1a pins. They start git in five places, and each starts it with no GIT_* variable, by the same
predicate:

| Site | What it reads | How the variables are removed |
| --- | --- | --- |
| `Invoke-VLiteS8Git` (QDW) | the harness checkout: local state, source blobs, the producer policy, ancestry | `Clear-VLiteS8GitEnvironment` on its `ProcessStartInfo` |
| `Invoke-VLiteS8GoGit` (this module) | the go gate's reads | the same |
| `Read-VLiteS8CapacityGit` (s8-capacity.ps1, S2's) | Run's W1b listing check: the commit, then W1b's blob | the same. s8-capacity.ps1 dot-sources this module when the helper is not loaded yet, as in its own suite |
| `$script:VLiteS8BuildRunner` (s8-build.ps1) | E1: `worktree add`, `remove` and `prune`, and the candidate worktree's `rev-parse` and `status` | every step's, not only git's, since a tool a step runs (cargo, az) may start git itself. The runner adds every inherited GIT_* name to the step's `Unset`, and saves and restores them as it does `Unset`'s. A name is saved once, compared as the platform compares names |
| `New-VLiteS8S7GitResolver` (s8-s7-provenance.ps1) | the workflow file's blob at the head commit | inline: its closure sees no script function. It clears every GIT_* variable around its two reads, and restores them |

These are not spawns: s8-plan-commands.ps1's `New-VLiteS8LocalCommand ... 'git'` entries are plan records of the
build runner's steps. Outside the harness: measure.ps1's three `& git` reads belong to the MEAS-* measurement tool,
which no S8 module dot-sources and W1a does not pin.

**The checkout read is the one named.** `Test-VLiteS8GitTopLevel` compares git's `rev-parse --show-toplevel` with the
named directory. Both go through GetFullPath, which gives one spelling of separators and 8.3 names, and letter case is
ignored on Windows, where git prints the on-disk case.
- `Test-VLiteS8Go` asks it first, through its runner, and refuses `repository`.
- `Get-VLiteS8LocalState` asks it for `$script:VLiteS8Repo`, before HEAD and status. Otherwise it throws "git's
  checkout <top> is not the harness checkout <repo>". Input validation reads the local state before any other read of
  the checkout, so it refuses with that reason (Test-VLiteS8Inputs, Test-VLiteS8ImageInputs).

So these refuse:
- a harness directory below another checkout;
- an empty Repository: git's `-C ""` is the caller's directory;
- a checkout named through a junction, symbolic link or subst drive, since git prints a link's real path. Run the
  harness from the checkout's real path.

The two rules overlap only in part. Without the strip, the binding still refuses GIT_WORK_TREE's redirect, since git's
top level moves. It does not refuse GIT_DIR alone or a borrowed object store (G17 and G19 below).

**Residual trust.**
- Only GIT_* variables are removed. PATH chooses the git binary, and HOME and the installation choose git's global
  and system configuration. Those are the operator's own, as before, and ordinary configuration still applies (for
  example core.autocrlf to `status`).
- CR-L1-1 (s8-build.ps1's git steps passed GIT_* variables on) is fixed: the build runner is in the table above.

**Tests.** s8-go.test.ps1's L1-F2 section records every case before one assertion, so a run against the pre-change
module lists each failure. It builds the reviewer's fixture, a second clean repository whose HEAD is a valid go of its
own, and saves and clears every inherited GIT_* variable around its cases. It checks:
- six redirects: GIT_DIR with GIT_WORK_TREE, GIT_DIR, GIT_OBJECT_DIRECTORY, GIT_ALTERNATE_OBJECT_DIRECTORIES,
  GIT_COMMON_DIR, and git_dir in lower case (Windows). The gate must refuse `absent`, since the foreign go is not in
  Repository.
- each variable alone: the 19 the coordinator listed, git's own list, git_dir and Git_Config_Parameters, 25 names. Each
  carries a unique marker in its value. A `!env` alias run through the runner must exit 0, show an ordinary inherited
  variable, and not show the marker. GIT_PREFIX passes this before and after the change, because git sets it itself
  for an alias, so the unit case covers it.
- the binding:
  - a subdirectory of the checkout, an empty Repository, a directory outside every checkout and a junction to the
    checkout refuse `repository`;
  - the checkout spelled with forward slashes, a trailing separator, or in upper case passes;
  - a top level that is not one LF-terminated line refuses `repository`.
- the unit case: `Clear-VLiteS8GitEnvironment` removes every name above, GIT_PREFIX included, and GIT_* names in any
  case from a `ProcessStartInfo`, and keeps GITX and MY_GIT_DIR. `Test-VLiteS8GitTopLevel` gives its basic answers.

QDW's `Test-GitEnvironmentBehaviour`, in qualify-disposable-writer.test.ps1, checks the same through `Invoke-VLiteS8Git`
and `Get-VLiteS8LocalState`:
- three redirects of the local state (GIT_DIR with GIT_WORK_TREE, GIT_DIR, and git_dir);
- an alternate object store lending a foreign commit;
- the 24 observable variables;
- the binding. A subdirectory and a junction refuse. The foreign checkout named as the harness's own, a trailing
  separator, and upper case pass.

It checks the build runner too, as E1 calls it:
- the 24 observable variables, each with its marker: none may reach a git step's `!env` alias, and each must be
  restored after the step;
- GIT_DIR naming the foreign repository must not change a git step's `rev-parse HEAD`;
- GIT_DIR must not reach a step that is not git's (the shell, printing it).

It runs in the full suite, and alone with `-GitEnvOnly`: 114 checks on both shells (64 before the build runner's
cases).

The other two sites have cases of their own. Each saves and clears every inherited GIT_* variable, and records every
case before one assertion:
- s8-capacity.test.ps1, "L1-F2: the listing reads the checkout it is given, whatever GIT_* variable is inherited". A
  scratch checkout lacks the candidate commit. A foreign repository has that commit, with an approved W1b that lists
  the record. Under GIT_DIR, GIT_DIR with GIT_WORK_TREE, GIT_OBJECT_DIRECTORY, GIT_ALTERNATE_OBJECT_DIRECTORIES and
  git_dir (Windows), each naming the foreign repository or its objects, the listing must refuse "W1b is not a document
  at candidateSha", as it does with none.
- s8-s7-provenance.test.ps1, after the resolver's cases. A foreign repository has its own workflow file. Under the
  same five, the resolver must resolve this checkout's commit to its blob and refuse the foreign commit.

**Red.** Each was run against the pre-change modules at `7df29955`, on pwsh 7.6.10 and Windows PowerShell 5.1.
- The go suite, with `-ModulePath` naming the pre-change s8-go.ps1: 38 cases fail on both shells.
  - All six redirects accept the foreign go.
  - 24 variables reach git, all but GIT_PREFIX.
  - The subdirectory and the junction are read as the repository.
  - An empty path and a directory outside every checkout refuse `absent`, not `repository`.
  - The three malformed top levels pass.
  - The helpers do not exist.
- QDW, with `-GitEnvOnly` in a clone at `7df29955` that holds only the new suite: 30 cases fail on both shells.
  - The three redirects give the foreign HEAD.
  - The alternate store lends the foreign commit.
  - 24 variables reach git.
  - The subdirectory and the junction give the checkout's state.

The other three sites' cases were run against their pre-change modules at `5031f284` (this branch with S2's
`bf24e7e9` merged), on both shells:
- the capacity suite: its L1-F2 check fails, since all five redirects admit the foreign listing (657 checks,
  1 failed);
- the s7 suite: nine failures across the five cases. Under GIT_DIR, GIT_DIR with GIT_WORK_TREE, GIT_OBJECT_DIRECTORY
  and git_dir, this checkout's commit gives "not a blob" and the foreign commit resolves. Under
  GIT_ALTERNATE_OBJECT_DIRECTORIES, the foreign commit resolves;
- QDW `-GitEnvOnly`: 25 failures, and none in the earlier cases. The 24 variables reach the build runner's git, and
  GIT_DIR gives its `rev-parse HEAD` the foreign HEAD. The non-git step's case came after this run; Q04, which is
  the runner without its scrub, shows it red.

**s8-ordinal.** S2's s8-capacity.ps1 at `bf24e7e9` failed the ordinal guard (R1): it had three `-ccontains` tests of
W1b's key names. They are now `[Array]::IndexOf([string[]]@(...Keys), '<name>') -ge 0`, the same ordinal test. S2's
spelling cases (`Status`, `Capacity` and `Approved_Records`) pin it, and O1 below shows it.

**Mutants.** G17 to G24 are in s8-go.test.ps1's table, and run with `-Mutants`. Q01 to Q04 are in
qualify-disposable-writer.test.ps1, and run with `-GitEnvMutants`: each runs `-GitEnvOnly` in a fresh process, in a
scratch clone that holds this checkout's scripts, with Q00 as a comment-only control. All are killed on both shells,
and Q00 survives (`-GitEnvMutants`: 119 checks passed). The cases that kill each are pwsh's. The 5.1 campaign kills the
same mutants, by the same cases.
- `gitEnvironment` is in s8-s7-provenance.test.ps1's table, and runs with `-Mutation gitEnvironment`. Its `control`
  survives, and `blobType`, whose anchor the scrub moved into a `try`, is still killed by its own case.
- C01 and O1 change s8-capacity.ps1 in place. A driver saves the file's bytes, runs the suite in a fresh shell, then
  restores the bytes and checks their SHA-256.

| Id | Patch | Killed by |
| --- | --- | --- |
| G17 | The go's runner does not clear the environment | all six redirects (GIT_DIR with GIT_WORK_TREE refuses `repository`, not `absent`) and the 24 observable variables |
| G18 | Names match with their case | git_dir's redirect, and git_dir and Git_Config_Parameters |
| G19 | Only GIT_DIR* names are removed | four redirects, 22 variables and the unit case |
| G20 | No top-level comparison, only its line format | a subdirectory, an empty path and a junction |
| G21 | The comparison keeps letter case | the checkout spelled in upper case |
| G22 | Repository is compared as given | the checkout spelled with forward slashes |
| G23 | Repository keeps its trailing separator | the checkout spelled with a trailing separator |
| G24 | Any top-level output is taken as one line | the top level printed without its LF |
| Q01 | QDW's runner does not clear the environment | 28 cases: the three local-state redirects (GIT_DIR with GIT_WORK_TREE throws at the binding; GIT_DIR and git_dir give the foreign HEAD), the alternate store, and the 24 observable variables |
| Q02 | `Get-VLiteS8LocalState` does not bind the top level | a subdirectory and a junction |
| Q03 | It binds the top level to itself | a subdirectory and a junction |
| Q04 | The build runner keeps every inherited GIT_* variable | 26 cases: the 24 observable variables reach a git step, GIT_DIR redirects its `rev-parse HEAD`, and GIT_DIR reaches a step that is not git's |
| gitEnvironment | The s7 resolver keeps every inherited GIT_* variable | the resolver's L1-F2 cases: all nine failures |
| C01 | `Read-VLiteS8CapacityGit` does not clear the environment | the listing's L1-F2 check: all five redirects (657 checks, 1 failed) |
| O1 | W1b's `status` key is found without its case (`-contains`) | S2's "the draft refuses, by G's criterion (status is not exactly approved)" |

## Executed checks

The standalone suite is deploy/azure-container-apps/ha/s8-go.test.ps1.
It uses real temporary Git repositories under the system temporary directory, with trailing separators trimmed.
It sets local user.name and user.email and fixed author and committer dates, restores its environment,
and removes its repositories, indexes, object files, and mutant copies after execution.
It does not change the source checkout's branch or commits.

Results on 2026-12-05, after the ordinal guard's fixes (the comparisons are now `[string]::Equals` with
`Ordinal` and integer casts; the behaviour and the anchors' meanings are unchanged), and then with L1-F2 (above):

| Shell | Base suite | Mutants | Comment-only control | Always-pass stub |
| --- | --- | --- | --- | --- |
| PowerShell 7.6.10 | 144 checks passed | G01-G24 killed | G00 survived, 144 checks passed | Failed the suite |
| Windows PowerShell 5.1 | 144 checks passed | G01-G24 killed | G00 survived, 144 checks passed | Failed the suite |

Batch 73 (Run joins), each run with an empty Azure CLI profile that stayed empty:

| Shell | Base suite | Mutants | Comment-only control | Always-pass stub |
| --- | --- | --- | --- | --- |
| PowerShell 7.6.10 | 171 checks passed | G01-G29 killed | G00 survived, 171 checks passed | Failed the suite |
| Windows PowerShell 5.1 | 171 checks passed | G01-G29 killed | G00 survived, 171 checks passed | Failed the suite |

Batch 74 (go version 2 and landed), each run with an empty Azure CLI profile that stayed empty:

| Shell | Base suite | Mutants | Comment-only control | Always-pass stub |
| --- | --- | --- | --- | --- |
| PowerShell 7.6.10 | 338 checks passed | G01-G48 killed | G00 survived, 338 checks passed | Failed the suite |
| Windows PowerShell 5.1 | 338 checks passed | G01-G48 killed | G00 survived, 338 checks passed | Failed the suite |

Batch 74 follow-up, 2026-12-07 (S3's report at `7f0eb0f5`): the load read the scenario list directly, so a caller under
`Set-StrictMode -Version Latest` that loads the go alone failed at load. s8-capacity.test.ps1 at `7f0eb0f5` failed before
its first check on both shells (`VariableIsUndefined` at s8-go.ps1:15). The load now reads the list through
`Get-Variable`. Red first: the suite against `7f0eb0f5`'s module failed its `go v2` assertion on that one case on both
shells. Rerun: the mutants whose anchor changed (G30, G44) and the new G49. The others were not rerun: the module changed
only that line, and the suite only added the case.

| Shell | Base suite | Mutants rerun | Comment-only control | s8-capacity.test.ps1 |
| --- | --- | --- | --- | --- |
| PowerShell 7.6.10 | 339 checks passed | G30, G44 and G49 killed | G00 survived, 339 checks passed | 657 checks, 0 failed |
| Windows PowerShell 5.1 | 339 checks passed | G30, G44 and G49 killed | G00 survived, 339 checks passed | 657 checks, 0 failed |

Before L1-F2, the base suite was 96 checks and the mutants G01-G16. Red first for batch 73: the new suite against the
module before Run joined failed on both shells with `assertion: expected a go record for Run: s8_go_refused: record`.
Red first for batch 74: the new suite against the module before version 2 (`fb77f974`'s s8-go.ps1, through
`-ModulePath`) failed its `go v2` assertion with the same 65 cases on both shells: the module does not load the
scenario list, the constructor writes version 1 and has no `-Landed`, and the gate refuses every version 2 record and
returns no `landed`.
Run the file normally for the base suite. Add -Mutants for the forty-nine in-file find-and-replace mutants.
Add -RedFirst to run the always-pass stub first. Both switches can be combined.
Each changed module is copied to disk and parsed before its suite runs in a fresh process of the same shell.
A mutant must fail a suite assertion; a broken anchor, syntax error, or setup failure is not counted as a kill.
G00 changes only a comment and must pass. The red-first stub always approves and fails the first mode refusal.
Successful base execution prints s8-go: 339 checks passed. Failures exit nonzero.

The suite covers all three modes, each single-mode record, an Image and Run record, every refusal, raw CRLF and
byte-order-mark records, a mode outside the three, run and RUN, unsorted and duplicate modes, uppercase hashes, root
and merge go commits, and another changed file.
It covers a record modified instead of added, exactly 72 hours versus one second before expiry,
301 seconds versus 300 seconds of clock skew, subsecond precision, and committer rather than author time.
It also checks rule precedence, exact result order, exact Git arguments, runner failures, and malformed Git output.
The mutants weaken the mode, head, clock, existence, canonical-byte, named-mode, parent, and diff checks;
change the time boundaries, window, skew, schema, sorting, and uniqueness; strip the raw stdout byte-order mark;
or weaken the git environment's strip and the repository binding (G17-G24); or drop Run, compare a mode in any case,
admit a fourth mode, drop the constructor's mode check, or sort the caller's array in place (G25-G29).

Batch 74's section, "go v2", records every case before one assertion. It covers:
- the constructor's version 2 bytes: without Run and without landed (the coordinator's call), and for Run with nothing,
  either or both prerequisites landed, sorted ordinally, with Image, and with every mode; each listed prerequisite
  alone; and the caller's landed array left unsorted;
- its refusals: Run without `-Landed`, `-Landed` without Run, a null list, duplicates, and 18 names that are not
  prerequisites (case variants, near names, a mode's name, empty, and `K2b` or `S5 slice E` with U+00AD, U+200B,
  U+200D or U+FEFF);
- the one source: the go reads the list it is given, and loading the go again keeps a list a caller loaded;
- a caller under `Set-StrictMode -Version Latest` loads the go alone, in a fresh process of the same shell, and it
  finds the scenario table's list;
- the gate: version 1 records (go-1b's, Image only, Rehearsal only) and version 2 records with and without Run, each
  for every mode it names (the result's keys and its `landed`) and not for the others (`mode-not-named`);
- 26 records the gate refuses as `record` for all three modes: version 1 naming Run or holding landed, version 2
  naming Run without landed or holding it without Run, a landed that is null, a string, an object or holds a number,
  unknown, lower-case or invisible-character names (raw and escaped), unsorted or repeated names, `Landed`, landed
  after modes, whitespace, the key twice, version 3, and CRLF.

G30-G48 weaken it: the scenario list not loaded (G30) or always reloaded (G44); Run without landed (G31) or landed
without Run (G32) admitted in version 2; no check that a name is listed (G33); landed unsorted (G34) or repeated
(G35); version 1 naming Run (G36) or holding landed (G37); only a nonempty landed attests (G38); names compared without
case (G39) or by culture (G40); the caller's landed sorted in place (G41); version 1 no longer admitted (G42); the
result's landed always empty (G43); the reader never finding landed (G45) or rebuilding every record as version 2
(G46); the constructor writing version 1 (G47); and a null landed failing on its own error instead of `record`
(G48). G49 restores the load's direct read of the unset list, which strict mode refuses.

## Residual trust

The harness cannot verify that review occurred or that the reviewer was authorized.
The reviewed field establishes ancestry only; it is not proof of review.
The coordinator is responsible for review and for pushing the go commit.
The caller is responsible for the clean candidate checkout and a trustworthy UTC clock and Git runner.
The default runner removes inherited GIT_* variables, as does every other git the harness starts, and the gate binds
Repository to git's top level (L1-F2). PATH, which chooses git, and git's global and system configuration remain the
operator's.
A record naming Run unlocks only Run's live go check. Nothing in this module starts a mode, authenticates a
coordinator, or replaces the other S8 safety gates.
`landed` is the coordinator's attestation (ruling Q4). The gate checks its form only: names the scenario table lists,
sorted and unique, in a record that names Run. It cannot verify that what the list names has landed, any more than
it can verify the review.
