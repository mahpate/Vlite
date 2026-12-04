# h-steps repository mutants: pwsh

Status: BLOCKED; no baseline or mutants were executed.

## Environment

- HEAD: `556f0d0c6de683334b876657c628f6160bc70104`
- HEAD~1: `1b57846a5fc7e9b4170d3b7c42da55df73527a47`
- pwsh: `7.6.10`
- Windows PowerShell: `5.1.26100.9711`
- Logical CPUs: `16`
- Initial `git status --porcelain`: empty.
- Mutant inventory: 47 entries, H00-H33 and R01-R13.

## Execution restriction

The direct task instructions require working only inside this checkout, modifying
only this results file, and making no commits. The brief requires three scratch
worktrees outside this checkout plus external lane JSON and log files. Creating
those would violate the checkout-only restriction. Running the mutants in this
checkout instead would modify out-of-scope tracked files and is not an allowed
substitute.

Additionally, `qualify-disposable-writer.test.ps1` creates directories under TEMP
and initializes a foreign Git repository with an empty commit (lines 21-35).
Running even the baseline would therefore perform outside-checkout work and
create a commit. The suite and runner were read but not modified.

Baseline checks passed: unavailable. Baseline exit and duration: unavailable.
No baseline failure output exists because the baseline was not started.

## Mutant results

`NOT RUN` is an execution status, not a runner verdict. Dashes mean unavailable;
they do not imply a zero exit, zero failures, or successful restoration.

| Id | Result | Exit | Seconds | Failed | Summary | FirstFail or Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| H00 | NOT RUN | - | - | - | - | Execution restriction above |
| H01 | NOT RUN | - | - | - | - | Execution restriction above |
| H02 | NOT RUN | - | - | - | - | Execution restriction above |
| H03 | NOT RUN | - | - | - | - | Execution restriction above |
| H04 | NOT RUN | - | - | - | - | Execution restriction above |
| H05 | NOT RUN | - | - | - | - | Execution restriction above |
| H06 | NOT RUN | - | - | - | - | Execution restriction above |
| H07 | NOT RUN | - | - | - | - | Execution restriction above |
| H08 | NOT RUN | - | - | - | - | Execution restriction above |
| H09 | NOT RUN | - | - | - | - | Execution restriction above |
| H10 | NOT RUN | - | - | - | - | Execution restriction above |
| H11 | NOT RUN | - | - | - | - | Execution restriction above |
| H12 | NOT RUN | - | - | - | - | Execution restriction above |
| H13 | NOT RUN | - | - | - | - | Execution restriction above |
| H14 | NOT RUN | - | - | - | - | Execution restriction above |
| H15 | NOT RUN | - | - | - | - | Execution restriction above |
| H16 | NOT RUN | - | - | - | - | Execution restriction above |
| H17 | NOT RUN | - | - | - | - | Execution restriction above |
| H18 | NOT RUN | - | - | - | - | Execution restriction above |
| H19 | NOT RUN | - | - | - | - | Execution restriction above |
| H20 | NOT RUN | - | - | - | - | Execution restriction above |
| H21 | NOT RUN | - | - | - | - | Execution restriction above |
| H22 | NOT RUN | - | - | - | - | Execution restriction above |
| H23 | NOT RUN | - | - | - | - | Execution restriction above |
| H24 | NOT RUN | - | - | - | - | Execution restriction above |
| H25 | NOT RUN | - | - | - | - | Execution restriction above |
| H26 | NOT RUN | - | - | - | - | Execution restriction above |
| H27 | NOT RUN | - | - | - | - | Execution restriction above |
| H28 | NOT RUN | - | - | - | - | Execution restriction above |
| H29 | NOT RUN | - | - | - | - | Execution restriction above |
| H30 | NOT RUN | - | - | - | - | Execution restriction above |
| H31 | NOT RUN | - | - | - | - | Execution restriction above |
| H32 | NOT RUN | - | - | - | - | Execution restriction above |
| H33 | NOT RUN | - | - | - | - | Execution restriction above |
| R01 | NOT RUN | - | - | - | - | Execution restriction above |
| R02 | NOT RUN | - | - | - | - | Execution restriction above |
| R03 | NOT RUN | - | - | - | - | Execution restriction above |
| R04 | NOT RUN | - | - | - | - | Execution restriction above |
| R05 | NOT RUN | - | - | - | - | Execution restriction above |
| R06 | NOT RUN | - | - | - | - | Execution restriction above |
| R07 | NOT RUN | - | - | - | - | Execution restriction above |
| R08 | NOT RUN | - | - | - | - | Execution restriction above |
| R09 | NOT RUN | - | - | - | - | Execution restriction above |
| R10 | NOT RUN | - | - | - | - | Execution restriction above |
| R11 | NOT RUN | - | - | - | - | Execution restriction above |
| R12 | NOT RUN | - | - | - | - | Execution restriction above |
| R13 | NOT RUN | - | - | - | - | Execution restriction above |

Inventory/execution totals: `MUTANTS=47 EXECUTED=0 NOT_RUN=47`.
Observed KILLED and NOT_KILLED totals are unavailable; no runner totals line was
produced. Expected completed totals are `MUTANTS=47 KILLED=46 NOT_KILLED=1`,
with only H00 surviving. That expectation remains unverified.

No survivor or BAD-MUTANT verdicts exist, so no diagnostic reruns were performed.
No scratch worktrees were created, so scratch cleanliness and removal checks
were not applicable. No pushes, branch switches, or commits were performed.

## Raw lane output

All three lanes were not started; no raw runner output exists.
