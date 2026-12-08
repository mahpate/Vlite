# DD-009 S8 rehearsal ruling 9: the image's own help (R2)

Base: `8e5b10f31da5422cd9a4db470843dae0293f66a5` (the B-HW line with HA batch 65).
Windows shells: pwsh 7.6 and Windows PowerShell 5.1. Offline work only: no Azure, no Docker, no CI dispatch.

## Ruling

The coordinator's ruling 9 on the rehearsal plan (2026-12-05): capture `configurations.localImageHelp` with
`az acr run --subscription <pinned>` against the receipt's **digest**, never the tag, running `--help` on the image's
entrypoint, and read the output with `az acr task logs`. No local Docker.

`-Mode ValidateInputs` already checks that help for the frozen S2 help line and every runtime flag (G2). Until now,
nothing produced it: the operator had no command-line path to the image's own output.

## Design

`s8-image-help.ps1`, loaded by `qualify-disposable-writer.ps1` after `s8-image.ps1`:

- **When.** `Invoke-VLiteS8ImagePhase` calls `Invoke-VLiteS8ImageHelp` right after it writes the receipt, with the
  receipt's digest. A refusal there leaves the receipt (and the ledger and baseline) for the phase-1 postflight, as a
  failed build leaves its ACR to cleanup. The receipt's schema (`vlite.s8-image-receipt/3`, which the product's W7
  reader parses strictly) is unchanged.
- **The task** (`Get-VLiteS8ImageHelpTask`). A one-step ACR task with `entryPoint: sh`, in the binary hash task's
  shape. It runs `$script:VLiteS8ServerCommand --help`: the binary the run's bodies execute, the image's entrypoint,
  with `--help` as its sole argument, which reads no environment and opens nothing (`src/bin/vlite-server.rs`). The
  image is named `<registry>.azurecr.io/vlite-s8@<digest>`. The help is printed between `VLITE_S8_HELP_BEGIN` and
  `VLITE_S8_HELP_END`, each printed from two halves, so an echoed task never holds a whole marker. Registry,
  repository, digest and server command are checked against their grammars first.
- **The run.** `az acr run` with the binary hash's arguments (`Get-VLiteS8ImageHashArguments`), so
  `Assert-VLiteS8CommandScope` admits it for the run ACR in the S8 subscription, in the image phase only. The task
  file is written create-only, UTF-8 without BOM, in a fresh directory `vlite-s8-help-<runId>-<guid>` under the build
  root, outside the checkout, which is removed whatever happens; a directory that is not removed refuses. The run ID
  must be 1-32 ASCII letters or digits and differ from the build's and the hash's.
- **The log** (`Read-VLiteS8ImageHelp`). `az acr task logs` is read raw, never trimmed, and split on CRLF, LF or CR.
  The run's status must be exactly `Succeeded`. Exactly one line holds the begin marker and exactly one the end
  marker; each must be the whole line, and the end must follow the begin. The lines between them are the help: each
  printable ASCII (0x20-0x7e), at least one of them nonempty, joined with LF and ended with one LF, at most 64 KiB.
  Batch 72c (the coordinator's ruling 2, 2026-12-07): a help run that did not succeed refuses before its log is read,
  and the log is read again, 15 seconds later and at most 12 times (batch 73, the coordinator's ruling after go-1b:
  widened from 6 reads 10 seconds apart), until it holds the run's whole line `Run ID: <run
  ID> was successful after <duration>` (`Read-VLiteS8CompleteTaskLog` in `s8-image.ps1`, shared with the binary hash).
  Only that complete log is parsed; one that never completes refuses with that reader's fixed message.
- **The output.** Phase 1 writes the help create-only to `-HelpPath`, an external path checked with the other outputs
  before any call, and returns `helpSha256` and `helpRunId`. The frozen line and the flags stay ValidateInputs' check,
  so there is one source of truth for G2.
- **The command list.** `Get-VLiteS8ImageCommands` ends with the help's two commands (step `image-help`, purposes
  `image-help` and `image-help-logs`, placeholders `<image-help-task>` and `<image-help-run-id>`), after the build's
  worktree cleanup. Since batch 72c the logs command carries the bounded read as its `when`.

Refusals use the namespace `s8_image_help_refused: <rule>`; a run or logs command that fails refuses as the build
steps do (`az acr run failed (exit N); the run refuses: ...`).

## Measured offline checks (2026-12-05)

| Check | pwsh 7.6 | Windows PowerShell 5.1 |
| --- | --- | --- |
| `s8-image-help.test.ps1` | 110 checks passed | 110 checks passed |
| `-RedFirst`, against the API stub | the stub fails the first check (the task) | the same |
| `-Mutants` | HM01-HM23 killed, the control HM00 survives (84 s) | HM01-HM23 killed, the control HM00 survives (62 s) |
| `s8-ordinal.test.ps1` | `s8-image-help.ps1` has violations=0 | the same |

Each mutant reloads a changed copy of the module over the real one (`-ModuleOverride`) and runs the whole suite in
its own process. It counts as killed only when an assertion fails, never on a parse or infrastructure error. The
comment-only control must survive.

### Batch 72c (2026-12-07)

The coordinator's ruling 2 (the log is read until it is complete) and the early status check, at `15ade0bd` (the
mutants ran at `f6aaf2b8`, whose help module and suite are the same bytes), with an empty `AZURE_CONFIG_DIR`:

| Check | pwsh 7.6 | Windows PowerShell 5.1 |
| --- | --- | --- |
| `s8-image-help.test.ps1` | 111 checks passed | 111 checks passed |
| Red first: this suite against `62edd250`'s module (run at `be8f97a8`, the same tree) | fails its one recorded assertion on 3 cases: an empty first read then the complete log (refused `help markers` after 1 read), a help without the completion line then the complete log (the stale help parsed after 1 read), and a help that never completes (parsed after 1 read) | the same |
| `-Mutants` | HM01-HM24 killed, the control HM00 survives (384 s) | HM01-HM24 killed, the control HM00 survives (354 s) |

The refusal table's failed run and run without a status now run one command, not two: the status refuses before the
log is read. HM19 now trims the log handed to `Read-VLiteS8ImageHelp`, since the raw read moved to the shared reader
(whose own trim, M10, the W7 lane kills). HM22 drops the early status check; the parser's own check (HM01) still
refuses, so the table's command count kills it. HM24 replaces the shared reader with one raw read.

| ID | Change |
| --- | --- |
| HM00 | Comment-only control (survives) |
| HM01 | Drop the run status check |
| HM02 | Accept a begin line that only holds the marker |
| HM03 | Accept an end line that only holds the marker |
| HM04 | Accept two begin markers |
| HM05 | Accept two end markers |
| HM06 | Drop the marker order check |
| HM07 | Drop the printable ASCII check |
| HM08 | Accept an empty help |
| HM09 | Allow one byte over 64 KiB |
| HM10 | Drop the final LF |
| HM11 | Join the help with CRLF |
| HM12 | Print whole markers in the task |
| HM13 | Name the image by a tag |
| HM14 | Allow another phase-1 run's ID |
| HM15 | Loosen the run ID grammar |
| HM16 | Keep the task directory |
| HM17 | Allow the task directory in the checkout |
| HM18 | Accept another phase's plan |
| HM19 | Trim the raw log (since batch 72c: the log handed to the reader) |
| HM20 | Run another argument than `--help` |
| HM21 | Drop the earlier refusal from a cleanup refusal |
| HM22 | Ignore the run's own status (since batch 72c: read the log of a run that did not succeed) |
| HM23 | Write the task as UTF-16 |
| HM24 | Read the log once, complete or not (batch 72c) |

Phase 1's wiring runs in `qualify-disposable-writer.test.ps1` over the fake ARM: the help file's exact bytes, hash and
run ID; the help after the build's cleanup and the receipt; a refused help run, a log without the help and a reused
run ID each keeping the receipt and writing no help file; an existing help file, one in the checkout and a missing
path refusing before any call; and phase 1's printed commands against the fake runner, placeholders filled.

The CLI's `-Mode Image` gives phase 1 its four new files: `-Ledger`, `-Baseline`, `-Receipt` and `-ImageHelp`, the help
file. It runs only with `-AttestExclusiveResourceGroup` and under the go for Image (rulings 1 and 6). On success it
prints `S8_IMAGE_BUILT`, then `go=`, then `image=`, which holds:

- the receipt and its SHA-256;
- the baseline's and the help file's SHA-256;
- the help's run ID;
- the image reference.

The qualify suite runs it over the fake ARM with a stand-in go, and checks the refusal without a go.

## Not done

- The live ACR log format was assumed from `az acr task logs` as the binary hash's reader assumes it: the container's
  output lines unprefixed between ACR's own timestamped lines. The coordinator's ACR trial (2026-12-07, run `cc6`, record
  `Q:\vlite-s8-runs\trial-acr-45bec5b3\`) ran the exact help task against a real image digest: its first log read was
  complete, ending `Run ID: cc6 was successful after 5s`, and `Read-VLiteS8ImageHelp` accepted it (6406 characters,
  9 lines). The rehearsal shows it again.
