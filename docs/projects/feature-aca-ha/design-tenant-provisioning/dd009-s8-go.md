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

1. mode: the requested mode is neither Image nor Rehearsal.
2. head: Head is not exactly 40 lowercase hexadecimal characters.
3. now: Now is not a UTC DateTime.
4. repository: git's top level from Repository is not Repository (Test-VLiteS8GitTopLevel), or git cannot report it
   as one LF-terminated line.
5. absent: the record does not exist at Head, or Git cannot establish its existence.
6. record: the raw bytes are not exactly the constructor's output for the record's own fields.
7. mode-not-named: the canonical record does not name the requested mode.
8. parents: Head does not have exactly one parent equal to reviewed.
9. diff: the diff is not exactly one addition line for deploy/azure-container-apps/ha/s8-go.json.
10. future: the committer time is more than 300 seconds ahead of Now, or cannot be read as a timestamp.
11. expired: Now is at or beyond the committer time plus 72 hours.

The record check rejects a byte-order mark, CRLF, whitespace, extra or reordered keys, changed schema,
uppercase hashes, Run, wrong-case modes, duplicate modes, unsorted modes, and invalid JSON or UTF-8.
The diff check rejects modifications, renames, and changes to any other file.
The parents check rejects root commits, merge commits, and a record naming a different parent.
Git's parent and diff output must have the expected single LF-terminated line.

## Callers

`-Mode Image` (`Invoke-VLiteS8ImageMode`, in qualify-disposable-writer.ps1) asks for the Image go, and
`-Mode Rehearsal` (`Invoke-VLiteS8Rehearsal`, in s8-rehearsal.ps1) for the Rehearsal go. Each passes candidateSha as
Head and the UTC clock as Now. Each first checks the attestation and validates its inputs, and that validation refuses
a dirty checkout or a HEAD other than candidateSha. The go comes before any Azure call, and its refusal is the mode's
refusal, with azureCalls=0. Run never asks: it keeps the live refusal until the campaign's go.

## Git environment and checkout binding (L1-F2)

Pre-go lane 1, finding 2 (report `58f8d5a7`): an inherited GIT_DIR and GIT_WORK_TREE made the harness read another
clean checkout, with nothing mocked. `Get-VLiteS8LocalState` reported that checkout's HEAD and `dirty=false`, and
`Test-VLiteS8Go` accepted that checkout's go. Two rules close it. Both apply to this module's runner and to
`Invoke-VLiteS8Git` in qualify-disposable-writer.ps1 (QDW), which every read of the harness's own checkout uses:
its local state, source blobs, the producer policy and ancestry.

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

**Residual trust, and CR-L1-1.**
- Only GIT_* variables are removed. PATH chooses the git binary, and HOME and the installation choose git's global
  and system configuration. Those are the operator's own, as before, and ordinary configuration still applies (for
  example core.autocrlf to `status`).
- s8-build.ps1's runner still passes GIT_* variables to its git: E1's `worktree add` from the checkout, and the
  candidate worktree's `rev-parse` and `status` (`Assert-VLiteS8CandidateWorktree`). **CR-L1-1**, for that file's
  owner: name every inherited GIT_* variable in those steps' `Unset`, or start them through
  `Clear-VLiteS8GitEnvironment`.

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

It runs in the full suite, and alone with `-GitEnvOnly` (64 checks on both shells).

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

**Mutants.** G17 to G24 are in s8-go.test.ps1's table, and run with `-Mutants`. Q01 to Q03 are in
qualify-disposable-writer.test.ps1, and run with `-GitEnvMutants`: each runs `-GitEnvOnly` in a fresh process, in a
scratch clone that holds this checkout's scripts, with Q00 as a comment-only control. All are killed on both shells,
and Q00 survives (`-GitEnvMutants`: 68 checks passed). The cases that kill each are pwsh's. The 5.1 campaign kills the
same mutants, and Q01 to Q03 by the same cases.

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

Before L1-F2, the base suite was 96 checks and the mutants G01-G16.
Run the file normally for the base suite. Add -Mutants for the twenty-four in-file find-and-replace mutants.
Add -RedFirst to run the always-pass stub first. Both switches can be combined.
Each changed module is copied to disk and parsed before its suite runs in a fresh process of the same shell.
A mutant must fail a suite assertion; a broken anchor, syntax error, or setup failure is not counted as a kill.
G00 changes only a comment and must pass. The red-first stub always approves and fails the first mode refusal.
Successful base execution prints s8-go: 144 checks passed. Failures exit nonzero.

The suite covers both modes, both single-mode records, every refusal, raw CRLF and byte-order-mark records,
Run, unsorted and duplicate modes, uppercase hashes, root and merge go commits, and another changed file.
It covers a record modified instead of added, exactly 72 hours versus one second before expiry,
301 seconds versus 300 seconds of clock skew, subsecond precision, and committer rather than author time.
It also checks rule precedence, exact result order, exact Git arguments, runner failures, and malformed Git output.
The mutants weaken the mode, head, clock, existence, canonical-byte, named-mode, parent, and diff checks;
change the time boundaries, window, skew, schema, sorting, and uniqueness; strip the raw stdout byte-order mark;
or weaken the git environment's strip and the repository binding (G17-G24).

## Residual trust

The harness cannot verify that review occurred or that the reviewer was authorized.
The reviewed field establishes ancestry only; it is not proof of review.
The coordinator is responsible for review and for pushing the go commit.
The caller is responsible for the clean candidate checkout and a trustworthy UTC clock and Git runner.
The default runner removes inherited GIT_* variables and the gate binds Repository to git's top level (L1-F2), but
PATH, which chooses git, and git's global and system configuration remain the operator's.
Nothing in this module grants Run, authenticates a coordinator, or replaces the other S8 safety gates.
