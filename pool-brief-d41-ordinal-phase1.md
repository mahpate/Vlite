# Pool brief: DD-009 decision 41 ruling 6, phase 1: ordinal exact-text compares in the S8 harness, with an AST guard

You are working in `mahpate/Vlite` on a Windows machine. This is a self-contained PowerShell task: no Rust build, no
Azure, no network beyond git. The checkout's base already contains everything you need. Do NOT edit this brief file.

## The ruling (accepted; do not re-litigate)

`docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1.md`, section 2, W1a, "Hardening":
> PowerShell's `-ceq` is culture-aware: it ignores U+FEFF, and on pwsh also U+200B and U+001C-1F. Every exact-text
> compare in the S8 harness uses `[string]::Equals(a, b, [StringComparison]::Ordinal)`.

Reproduce it first (record the output in your report):
- pwsh 7: `("ha-s2-c" + [char]0x200B) -ceq 'ha-s2-c'` is `True`; `([char]0xFEFF + 'x') -ceq 'x'` is `True`.
- Windows PowerShell 5.1 (`powershell.exe`): `([char]0xFEFF + 'x') -ceq 'x'` is `True`.
The same culture comparison sits behind `-cne`, `-cin`, `-cnotin`, `-ccontains`, `-cnotcontains`, `-clt`/`-cgt`,
`switch` string clauses (with or without `-CaseSensitive`), and the plain `-eq`/`-ne`/`-in`/`-contains`/`-like`
family on strings (which are also case-insensitive). .NET's one-argument `String.StartsWith`, `EndsWith`, `IndexOf`
(string), `LastIndexOf` (string), `CompareTo`, `String.Compare(a, b)`, `ToLower()` and `ToUpper()` are culture-
sensitive too; `Sort-Object`, `Group-Object`, `Compare-Object`, `Get-Unique` and `Select-Object -Unique` compare by
culture and case-insensitively. Regex operators `-cmatch`, `-creplace`, `-csplit` are ordinal; `-match`, `-notmatch`,
`-replace`, `-split` are case-insensitive. Note: in the PowerShell AST, plain `-eq` is TokenKind `Ieq`, `-ne` is `Ine`,
`-match` is `Imatch`, and so on.

## Scope: exclusive write ownership

You may change ONLY these files:
1. Modules to convert (all in `deploy/azure-container-apps/ha/`): `s8-acceptor-policy.ps1`, `s8-build.ps1`,
   `s8-capacity.ps1`, `s8-disposable-writer-evidence.ps1`, `s8-image.ps1`, `s8-producer-policy.ps1`,
   `s8-s7-provenance.ps1`, `s8-scenarios.ps1`, `s8-github-capture.ps1`, `s8-d9-prerequisites.ps1`.
2. Their suites, only to add behavioural tests and to re-anchor mutants whose anchor text you changed:
   `s8-acceptor-policy.test.ps1`, `s8-capacity.test.ps1`, `s8-disposable-writer-evidence.test.ps1`,
   `s8-producer-policy.test.ps1`, `s8-s7-provenance.test.ps1`, `s8-scenarios.test.ps1`, `s8-github-capture.test.ps1`,
   `s8-d9-prerequisites.test.ps1`, and `qualify-disposable-writer.test.ps1` (only its W7 mutant anchors into
   `s8-image.ps1`, if they break).
3. New: `deploy/azure-container-apps/ha/s8-ordinal.test.ps1` (the guard suite).
4. `src/server/tenant_provisioning/d9_readers/s8-producer-policy.json` (W1a), regenerated only by its generator.
5. New: `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-ordinal.md` (the record).

Out of scope; leave byte-identical (they are being rewritten by another integration and are phase 2):
`qualify-disposable-writer.ps1`, `s8-arm-transport.ps1`, `s8-c4-evidence.ps1`, `s8-evidence-store.ps1`,
`s8-log-channel.ps1`, `s8-plan-commands.ps1`, `s8-driver-steps.ps1`, `s8-secrets.ps1`. Do not edit `.github/`,
`dd009-s8-readiness.md`, any Rust source, `s8-acceptor-policy.json` (W1b: its bytes must not change), or anything
else. Do not create files outside the list (a stray untracked file fails the task).

## Deliverable 1: the guard suite `s8-ordinal.test.ps1` (tests first)

Write it first and run it against the base: it must be RED, listing the violations (record the count per file).
- It parses (`[System.Management.Automation.Language.Parser]::ParseFile`) every S8 harness module: in its own
  directory, `qualify-disposable-writer.ps1` and every `s8-*.ps1` that is not `*.test.ps1` and not `*test-helper*`,
  discovered at run time (so a new module is guarded without editing the suite). It fails on any parse error.
- A `$pending` list names exactly the eight out-of-scope modules above (phase 2). The suite requires every pending
  name to exist, and skips only those. Everything else must be clean.
- Refusals (each reported as `file:line: rule: text`, and the suite fails if there is at least one):
  - R1 operators: `Ceq Cne Cin Cnotin Ccontains Cnotcontains Clt Cgt Cle Cge Clike Cnotlike Ilike Inotlike Iin
    Inotin Icontains Inotcontains Imatch Inotmatch Ireplace Isplit` (use ordinal APIs, or the `-c` regex operators).
  - R2 plain `Ieq Ine Ilt Igt Ile Ige` unless one operand is evidently not text: a numeric constant, `$null`, `$true`,
    `$false`, a cast to a numeric or bool type, `$LASTEXITCODE`, or a member/method that is a count or length
    (`.Count`, `.Length`, `.LongLength`, `.get_Count()`, `.get_Length()`). Text must use
    `[string]::Equals(a, b, [StringComparison]::Ordinal)`.
  - R3 `switch` with any string clause (constant or expandable), whatever its flags. Use `if`/`elseif` with
    ordinal `Equals`, or an ordinal `Dictionary`.
  - R4 instance `.StartsWith .EndsWith .IndexOf .LastIndexOf .CompareTo` and static `[string]::Compare` without a
    `[StringComparison]::Ordinal` argument (a `[char]` first argument to `IndexOf`/`LastIndexOf` is allowed);
    `.ToLower()` and `.ToUpper()` always (use the `Invariant` forms). Static `[Array]::IndexOf` is allowed.
  - R5 commands `Sort-Object Group-Object Compare-Object Get-Unique`, `Select-Object -Unique`, `Select-String`
    without `-CaseSensitive`, and `Where-Object` with a comparison parameter (`-EQ`, `-CEQ`, `-Like`, `-Match`, `-In`,
    `-Contains` and their variants). Sort with `[Array]::Sort([string[]]$keys, [StringComparer]::Ordinal)`.
- Exceptions only where case-insensitive matching is the real semantics (for example an HTTP header name, or an ARM
  resource ID, which Azure compares case-insensitively): a same-line comment `# ordinal-guard: <reason>` exempts that
  line. The suite pins the exact number of exempted lines per file, so a new exemption fails until the pin is
  changed, and the record lists each one with its reason. Prefer an ordinal rewrite (`ToLowerInvariant()` on both
  sides plus ordinal `Equals`) over an exemption.
- Self-tests inside the suite: a fixture module text containing one instance of each rule is refused once per rule,
  and its ordinal rewrite is clean (parse fixtures from strings with `Parser::ParseInput`).

## Deliverable 2: the conversion of the ten in-scope modules

- Preserve behaviour except where an ignorable code point or a case difference used to compare equal. Watch out:
  - `$null`: `$x -ceq ''` is False for `$null`, but `[string]::Equals([string]$x, '')` is True. Keep null checks.
  - arrays: `-ceq`/`-cin` on an array filters or tests membership; `[string]` on an array joins it. Use a loop or
    `[Array]::IndexOf([string[]]$list, [string]$x) -ge 0` (ordinal for strings) where membership is meant.
  - numbers written with `-ceq`/`-cne`: just use `-eq`/`-ne` with a numeric operand per R2.
  - Hashtables and `[ordered]` are OrdinalIgnoreCase (not culture). Out of the ruling; list notable ones in the record.
- For each module whose exact-text compare guards input (most of them), add at least one behavioural test to its
  suite that a value differing only by U+200B (pwsh) or U+FEFF (both shells) is now refused: red against the base on
  pwsh, green after.
- Re-run each touched suite's mutant mode on BOTH shells: `s8-acceptor-policy.test.ps1 -Mutants`,
  `s8-producer-policy.test.ps1 -Mutants`, `s8-s7-provenance.test.ps1 -Mutants`, `s8-d9-prerequisites.test.ps1
  -Mutants`, `s8-github-capture.test.ps1` (its `-Mutation` table; see the file), `qualify-disposable-writer.test.ps1
  -W7Mutants`. A mutant whose anchor no longer matches exactly once must be re-anchored to the new text with the
  same weakening, and must still be killed; every comment-only control must survive.
- Regenerate W1a in the same commit: `pwsh -File deploy/azure-container-apps/ha/s8-producer-policy.test.ps1
  -WritePolicy`, then run that suite without the switch on both shells.
- Guard mutants for `s8-ordinal.test.ps1` (run in scratch copies, never left in the tree): reintroduce one `-ceq`,
  one string `switch`, one one-argument `StartsWith`, one `Sort-Object` in an in-scope module: each must make the
  guard fail; a comment-only change must not.

## Validation (all must pass; record exact counts in the record and in your report)

Run each as `& <shell> -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <suite>` from the repo root, with
`<shell>` both `pwsh` and `powershell.exe`:
`s8-ordinal.test.ps1`, `qualify-disposable-writer.test.ps1` (about 10 min on pwsh, 25 on 5.1), and every touched
suite. Also run on pwsh every other `deploy/azure-container-apps/ha/*.test.ps1` and `ha/test.ps1`
(`measure-gateway-fixture.test.py` is a known Windows-only path failure; ignore it). Then
`git diff --check`, an ASCII check of every changed file, and `git status --porcelain` shows only in-scope paths.

## The record `dd009-s8-ordinal.md`

Short and factual: the ruling, the rules R1-R5 with their rationale, the pending list (phase 2), the per-file
counts before and after, the behavioural tests, the mutant results per shell, and residuals (hashtable keys; any
compare you deliberately left, with its reason). Plain ASCII.

## Commit

One commit (or one per module plus one for the guard, your choice) on top of the base, message prefix
`DD-009 decision 41 ruling 6:`, trailer `Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>`.
