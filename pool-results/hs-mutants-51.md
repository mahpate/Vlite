# H-steps repository mutants: Windows PowerShell 5.1

## Environment and baseline

- Date: 2026-12-04.
- `git rev-parse HEAD`: `556f0d0c6de683334b876657c628f6160bc70104`.
- `git rev-parse HEAD~1`: `1b57846a5fc7e9b4170d3b7c42da55df73527a47`.
- Runner shell, `pwsh`: `7.6.10`.
- Suite shell, `powershell.exe`: `5.1.26100.9711`.
- Logical CPU count, `[Environment]::ProcessorCount`: `16`.
- Scratch worktrees: `C:\t\hs51-908f73e4\s1`, `C:\t\hs51-908f73e4\s2`, `C:\t\hs51-908f73e4\s3`; each created detached at `HEAD`, outside this checkout.
- Baseline: exit `0`, **597.1 seconds**, output `qualify-disposable-writer: 2505 checks passed`.

Baseline command:

```powershell
& powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File C:\t\hs51-908f73e4\s1\deploy\azure-container-apps\ha\qualify-disposable-writer.test.ps1
```

The 47 mutants were partitioned by zero-based index modulo 3, preserving input order, into lanes of 16, 16, and 15 mutants. Three concurrent `pwsh` processes ran the unmodified repository runner with `-Shell powershell.exe`, `VLITE_MUTANT_DETAIL=1`, and the `qualify-disposable-writer.test.ps1` suite. Every runner exited `0`; all three runner stderr logs were empty.

## Results

`MUTANTS=47 KILLED=46 NOT_KILLED=1`

**Matches expectation:** only the comment-only H00 control survived. All H01-H33 and R01-R13 were killed; no BAD-MUTANT results or unexpected survivors occurred, so no diagnostic reruns were required.

The table preserves the runner's fields. Every `FirstFail` was empty; the last column therefore reports `Evidence`. Empty Summary/Evidence cells are the runner's actual empty strings. `Failed=0` is the runner's count of lines beginning `FAIL `, not a claim that the killed suite passed; terminating PowerShell errors instead produced exit `1`.

| Id | Result | Exit | Seconds | Failed | Summary | FirstFail or Evidence |
|---|---|---|---|---|---|---|
| H00 | SURVIVED | 0 | 591.6 | 0 | qualify-disposable-writer: 2505 checks passed | qualify-disposable-writer: 2505 checks passed |
| H01 | killed | 1 | 375.9 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H02 | killed | 1 | 378.2 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H03 | killed | 1 | 378.8 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H04 | killed | 1 | 381.9 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H05 | killed | 1 | 381.1 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H06 | killed | 1 | 378.8 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H07 | killed | 1 | 381.3 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H08 | killed | 1 | 379.6 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H09 | killed | 1 | 372.5 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H10 | killed | 1 | 100.1 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H11 | killed | 1 | 102.1 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H12 | killed | 1 | 373.2 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H13 | killed | 1 | 372.4 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H14 | killed | 1 | 374.0 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H15 | killed | 1 | 371.9 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H16 | killed | 1 | 2.3 | 0 | | |
| H17 | killed | 1 | 224.7 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H18 | killed | 1 | 236.8 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H19 | killed | 1 | 25.7 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H20 | killed | 1 | 29.0 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H21 | killed | 1 | 32.2 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H22 | killed | 1 | 30.7 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H23 | killed | 1 | 34.3 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H24 | killed | 1 | 39.8 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H25 | killed | 1 | 40.4 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H26 | killed | 1 | 45.2 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H27 | killed | 1 | 27.9 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H28 | killed | 1 | 102.2 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H29 | killed | 1 | 48.7 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H30 | killed | 1 | 165.3 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H31 | killed | 1 | 376.1 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H32 | killed | 1 | 373.3 | 0 | | `+     if (-not $Value) { throw $Message }` |
| H33 | killed | 1 | 370.3 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R01 | killed | 1 | 383.8 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R02 | killed | 1 | 389.3 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R03 | killed | 1 | 370.4 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R04 | killed | 1 | 382.2 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R05 | killed | 1 | 380.4 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R06 | killed | 1 | 372.6 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R07 | killed | 1 | 370.3 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R08 | killed | 1 | 372.5 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R09 | killed | 1 | 359.7 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R10 | killed | 1 | 373.4 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R11 | killed | 1 | 367.8 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R12 | killed | 1 | 373.4 | 0 | | `+     if (-not $Value) { throw $Message }` |
| R13 | killed | 1 | 369.8 | 0 | | `+     if (-not $Value) { throw $Message }` |

## Restoration and scope

All three scratch worktrees had empty `git status --porcelain` output after their lanes completed. The runner's SHA-256 restoration checks completed without errors. All three worktrees were then removed with `git worktree remove --force`. The primary checkout had no changes before creating this report; its final status contains only this results file.

All requested checks ran. No network calls, Azure operations, or cargo builds were performed. No tracked production/test/mutant files were changed, and no commits, branch switches, or pushes were made.

## Raw runner output

The following blocks reproduce each lane's stdout verbatim, including its original spacing and blank lines.

### Lane 1

```text

Id        : H00
Result    : SURVIVED
Exit      : 0
Failed    : 0
Summary   : qualify-disposable-writer: 2505 checks passed
FirstFail : 

Id        : H03
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H06
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H09
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H12
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H15
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H18
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H21
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H24
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H27
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H30
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H33
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R03
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R06
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R09
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R12
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 



Id  Result   Exit Seconds Evidence                                      Failed FirstFail Summary
--  ------   ---- ------- --------                                      ------ --------- -------
H00 SURVIVED    0  591.60 qualify-disposable-writer: 2505 checks passed      0           qualify-disposable-writer: 2505 checks passed
H03 killed      1  378.80 +     if (-not $Value) { throw $Message }          0           
H06 killed      1  378.80 +     if (-not $Value) { throw $Message }          0           
H09 killed      1  372.50 +     if (-not $Value) { throw $Message }          0           
H12 killed      1  373.20 +     if (-not $Value) { throw $Message }          0           
H15 killed      1  371.90 +     if (-not $Value) { throw $Message }          0           
H18 killed      1  236.80 +     if (-not $Value) { throw $Message }          0           
H21 killed      1   32.20 +     if (-not $Value) { throw $Message }          0           
H24 killed      1   39.80 +     if (-not $Value) { throw $Message }          0           
H27 killed      1   27.90 +     if (-not $Value) { throw $Message }          0           
H30 killed      1  165.30 +     if (-not $Value) { throw $Message }          0           
H33 killed      1  370.30 +     if (-not $Value) { throw $Message }          0           
R03 killed      1  370.40 +     if (-not $Value) { throw $Message }          0           
R06 killed      1  372.60 +     if (-not $Value) { throw $Message }          0           
R09 killed      1  359.70 +     if (-not $Value) { throw $Message }          0           
R12 killed      1  373.40 +     if (-not $Value) { throw $Message }          0           


MUTANTS=16 KILLED=15 NOT_KILLED=1
```

### Lane 2

```text

Id        : H01
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H04
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H07
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H10
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H13
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H16
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H19
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H22
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H25
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H28
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H31
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R01
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R04
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R07
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R10
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R13
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 



Id  Result Exit Seconds Evidence                                  Failed FirstFail Summary
--  ------ ---- ------- --------                                  ------ --------- -------
H01 killed    1  375.90 +     if (-not $Value) { throw $Message }      0           
H04 killed    1  381.90 +     if (-not $Value) { throw $Message }      0           
H07 killed    1  381.30 +     if (-not $Value) { throw $Message }      0           
H10 killed    1  100.10 +     if (-not $Value) { throw $Message }      0           
H13 killed    1  372.40 +     if (-not $Value) { throw $Message }      0           
H16 killed    1    2.30                                                0           
H19 killed    1   25.70 +     if (-not $Value) { throw $Message }      0           
H22 killed    1   30.70 +     if (-not $Value) { throw $Message }      0           
H25 killed    1   40.40 +     if (-not $Value) { throw $Message }      0           
H28 killed    1  102.20 +     if (-not $Value) { throw $Message }      0           
H31 killed    1  376.10 +     if (-not $Value) { throw $Message }      0           
R01 killed    1  383.80 +     if (-not $Value) { throw $Message }      0           
R04 killed    1  382.20 +     if (-not $Value) { throw $Message }      0           
R07 killed    1  370.30 +     if (-not $Value) { throw $Message }      0           
R10 killed    1  373.40 +     if (-not $Value) { throw $Message }      0           
R13 killed    1  369.80 +     if (-not $Value) { throw $Message }      0           


MUTANTS=16 KILLED=16 NOT_KILLED=0
```

### Lane 3

```text

Id        : H02
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H05
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H08
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H11
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H14
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H17
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H20
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H23
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H26
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H29
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : H32
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R02
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R05
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R08
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 

Id        : R11
Result    : killed
Exit      : 1
Failed    : 0
Summary   : 
FirstFail : 



Id  Result Exit Seconds Evidence                                  Failed FirstFail Summary
--  ------ ---- ------- --------                                  ------ --------- -------
H02 killed    1  378.20 +     if (-not $Value) { throw $Message }      0           
H05 killed    1  381.10 +     if (-not $Value) { throw $Message }      0           
H08 killed    1  379.60 +     if (-not $Value) { throw $Message }      0           
H11 killed    1  102.10 +     if (-not $Value) { throw $Message }      0           
H14 killed    1  374.00 +     if (-not $Value) { throw $Message }      0           
H17 killed    1  224.70 +     if (-not $Value) { throw $Message }      0           
H20 killed    1   29.00 +     if (-not $Value) { throw $Message }      0           
H23 killed    1   34.30 +     if (-not $Value) { throw $Message }      0           
H26 killed    1   45.20 +     if (-not $Value) { throw $Message }      0           
H29 killed    1   48.70 +     if (-not $Value) { throw $Message }      0           
H32 killed    1  373.30 +     if (-not $Value) { throw $Message }      0           
R02 killed    1  389.30 +     if (-not $Value) { throw $Message }      0           
R05 killed    1  380.40 +     if (-not $Value) { throw $Message }      0           
R08 killed    1  372.50 +     if (-not $Value) { throw $Message }      0           
R11 killed    1  367.80 +     if (-not $Value) { throw $Message }      0           


MUTANTS=15 KILLED=15 NOT_KILLED=0
```
