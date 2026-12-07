# DD-009 decision 41 ruling 6: S8 ordinal comparisons, phase 1

Base: `b4332f089816cd86ceedb5c9a0abf2f169b8d5ea`.
Windows shells: pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711.
This is offline PowerShell work; no Rust build, Azure dispatch or remote network access.

## Ruling and guard

W1a Hardening requires exact text comparisons to use
`[string]::Equals(a, b, [StringComparison]::Ordinal)`.
Reproduction: on pwsh, `("ha-s2-c" + [char]0x200B) -ceq 'ha-s2-c'`
and `([char]0xFEFF + 'x') -ceq 'x'` both returned `True`.
On Windows PowerShell, the latter returned `True`.

`s8-ordinal.test.ps1` discovers the entry and every non-test, non-helper
`s8-*.ps1`, parses all of them (including pending modules), and refuses:

- R1: culture-sensitive case-sensitive comparisons/membership/wildcards and
  case-insensitive membership, wildcards and regex operators. Regex uses the
  case-sensitive operators; membership uses ordinal string Array.IndexOf.
- R2: plain equality/order unless an operand is visibly numeric, boolean, null,
  LASTEXITCODE, count or length. Numeric/enum/boolean/time comparisons have
  explicit numeric or boolean operands, not text conversions.
- R3: string switch clauses, regardless of flags. Scalar dispatch uses ordinal
  if/elseif; JSON escapes retain their default refusal.
- R4: culture-sensitive string search/comparison overloads and ToLower/ToUpper.
  Search uses explicit Ordinal or a char overload; normalization is Invariant.
- R5: culture-sensitive sorting/grouping/uniqueness and comparison commands.
  Keys use Array.Sort with StringComparer.Ordinal, reusing Get-VLiteS8SortedKeys
  for scenario maps; uniqueness uses ordinal sets.

The five refusal fixtures each trigger exactly one rule; their ordinal rewrite
is clean. Same-line exemptions must be actual comment tokens and their per-file
counts are pinned. There are **zero exemptions**, pinned to zero for every
scanned non-pending module; no exception comments were added.

Pending phase 2, and only these nine:
`qualify-disposable-writer.ps1`, `s8-arm-transport.ps1`,
`s8-c4-evidence.ps1`, `s8-checkpoint.ps1`, `s8-evidence-store.ps1`,
`s8-log-channel.ps1`, `s8-plan-commands.ps1`, `s8-driver-steps.ps1`,
`s8-secrets.ps1`.
Phase 1 listed the other eight. `s8-checkpoint.ps1` (HW3's checkpoint) joined
the list in `f19740b7`, the B-HW integration, after phase 1.
Phase 1 edited none of them. D9 prerequisites is scanned, not pending, and neither
its module nor suite was edited.

## Red and green

Base guard results were identical on both shells. Each violation was emitted as
`file:line: rule: text`; per-file totals were:

| Module (s8- prefix, .ps1 suffix) | Base violations | Final violations |
| --- | ---: | ---: |
| acceptor-policy | 9 | 0 |
| build | 60 | 0 |
| capacity | 48 | 0 |
| d9-prerequisites | 0 | 0 |
| disposable-writer-evidence | 68 | 0 |
| github-capture | 10 | 0 |
| image | 13 | 0 |
| producer-policy | 23 | 0 |
| s7-provenance | 9 | 0 |
| scenarios | 33 | 0 |
| Total | 273 | 0 |

No D9 prerequisites lines were flagged.

Behavioural regressions use U+200B and U+FEFF: policy status and grant assignee,
capacity platform/schema/binary-run status, evidence schema, S7 event membership,
scenario disposition, compiler-variable name, image schema and GitHub job name.
The six changed suites that exercise newly converted input checks failed against
the base on pwsh in a temporary clone, and passed after conversion on both shells.
Base build admitted `CL` plus U+FEFF; base image passed the suffixed schema and
first refused its null createdAt. GitHub already used ordinal job-name equality;
its added cases preserve that existing protection.

| Suite | pwsh checks | Windows PowerShell checks |
| --- | ---: | ---: |
| s8-ordinal | 45 | 45 |
| s8-acceptor-policy | 78 | 78 |
| s8-capacity | 637, 0 failed | 637, 0 failed |
| s8-disposable-writer-evidence | 173 | 173 |
| s8-producer-policy | 151 | 151 |
| s8-s7-provenance | 288 | 288 |
| s8-scenarios | 603 | 603 |
| s8-github-capture | 282 | 282 |
| s8-d9-prerequisites (unchanged) | 142 | 142 |
| qualify-disposable-writer | 2789 | 2789 |

Every other HA `*.test.ps1` and `ha/test.ps1` passed on pwsh.
Additional counted suites: disposable writer template 171 refusals, ARM transport
571 checks, C4 evidence 538, evidence store 358, log channel 517.
The remaining suites report success without a numerical assertion count.
Those are `measure-gateway`, `measure`, `qualification-protocol`,
`route-inventory-collection`, `runtime-capability-help`,
`secret-materialization`, `secret-observation`, `secret-projection-collection`,
`secret-projection` (all `.test.ps1`), and `ha/test.ps1`.

## Mutation and regenerated W1a

Guard scratch mutants on **each shell**: one -ceq, one string switch, one
one-argument StartsWith and one Sort-Object each produced exactly one violation
and failed; the comment-only control survived.
The copies were created under TEMP and removed.

| Suite | pwsh killed / controls survived | Windows PowerShell killed / controls survived |
| --- | ---: | ---: |
| s8-acceptor-policy | 32 / 1 | 32 / 1 |
| s8-producer-policy | 56 / 1 | 56 / 1 |
| s8-s7-provenance | 57 / 1 | 57 / 1 |
| s8-d9-prerequisites (unchanged) | 14 / 1 | 14 / 1 |
| qualify-disposable-writer W7 | 10 / 1 | 10 / 1 |
| s8-github-capture | 21 / 1 | 21 / 1 |
| s8-ordinal guard | 4 / 1 | 4 / 1 |

All changed anchors retain their original weakening. Producer's enum and S7's
numeric-ID substring anchors were also re-anchored. Every GitHub mutation anchor
was separately checked to match exactly once (22 including its control).
W7 anchors were already ordinal and needed no changes to that suite.
Acceptor mutant mode reports 111 checks, producer 208 and W7 38 on each shell.
All module mutants were behaviorally killed, not parser/anchor failures.
Every comment-only control survived on both shells.

W1a was regenerated only with `s8-producer-policy.test.ps1 -WritePolicy`,
then checked without that switch on both shells: 151 checks each.
It is 5514 bytes, SHA-256
`c090a913f1a1ad9bbdd8dc1447721536bd925bf1380f27a7fa234f92d212c2b4`.
W1b is byte-identical to base, SHA-256
`cc95f860c98db25261631e792aff7a79e4939f766047a0cf9f94881a84e56dd1`.

## Residuals and ownership

Maps keep case-insensitive keys, and their comparer depends on how they are built. A `@{}` or
`[ordered]@{}` literal is OrdinalIgnoreCase on pwsh 7.6, but CurrentCultureIgnoreCase on Windows
PowerShell 5.1, which ignores U+FEFF (not U+200B): there, `@{ 'ha-s2-c' = 1 }[[char]0xFEFF + 'ha-s2-c']`
finds the entry. Maps built with an explicit comparer behave the same on both shells. The two JSON
decoders in the scanned modules now build theirs that way (see "Merge onto the CI child's line"). Other
literals are policy field maps, scenario catalogs, evidence indexes and build/environment receipts: either
constant keys looked up by constants, or untrusted keys refused first by an ordinal closed-member check or
a key pattern. Phase 2 checks that claim with a guard rule. JSON duplicate-key sets deliberately use
OrdinalIgnoreCase to refuse case aliases; these are not culture comparisons.

Deliberate case-insensitive semantics use invariant normalization followed by
ordinal operations: fixture profile exclusions, secret-field detection, script
suffix/import-command recognition, HTTP media type and evidence-root containment.
Build environment lookup and Windows path deduplication retain their existing
OrdinalIgnoreCase comparers because Windows names and paths are case-insensitive.
Existing null/type/nonempty checks were retained; arrays are not joined to
implement membership. The nine pending modules remain the phase-2 residual.

No commits, pushes or branch switches were made: the peer collection instruction
overrides the brief's commit request. Scratch clones and mutants stayed under
TEMP. Rust, Azure and the known Windows Python gateway-fixture failure were not
run, as directed. `git diff --check` and changed-file ASCII checks passed;
`git status --porcelain` lists only the 19 changed paths in the write scope.
No required PowerShell check remains unfinished.

## Merge onto the CI child's line (2026-12-04)

The phase-1 result (`f9d442cc`) was cherry-picked onto `7c03f0f2`: W3's residual-name check and B-D9's
candidate assembler. The pick was clean. The follow-up commit does four things.

- **The new module.** The guard scans `s8-d9-candidate.ps1` without being told to, and found 7 R2 sites in it:
  numeric and time comparisons between two variables, each after `Test-VLiteS8D9Count`'s integer check. They
  now take an explicit `[decimal]` operand on the right, as the converted modules do, and the four mutant
  anchors that quote them (`artifactMax`, `s7Counts`, `validityNow`, `validityFrom`) moved with them. The
  suite still passes 150 checks there, and all 30 of its mutants are killed on each shell, with the control
  surviving.
  `s8-d9-prerequisites.ps1` with the residual check is clean. The guard passes 47 checks: one parse check and
  one exemption pin more, for the new module.
- **R2 and the left operand.** PowerShell compares by the left operand's type, so a numeric right operand alone
  doesn't make a comparison numeric. On pwsh, `('1' + [char]0x200B) -eq 1` is True. At the merge, 235 R2 sites
  pass on a non-text right operand only. Each was reviewed. A left operand read from JSON is always
  type-checked first: by `-is [int]`, `-is [long]` or `-is [decimal]`, by `Test-VLiteS8Natural`,
  `Test-VLiteS8D9Count` or `Test-VLiteS8HeadRef`, or by an `-is [string]` refusal followed by
  `ConvertTo-VLiteS8CapacityU64`. Every other left operand is a length, a count, an index, a byte, an enum or
  a method's numeric result. New code must keep that order: check the type, then compare. A numeric cast on
  the right operand must not turn an unchecked value into a number either (`[decimal]$null` is 0), so a right
  operand read from JSON is type-checked first too, as the third review fix below does.
- **Maps on Windows PowerShell 5.1.** `ConvertFrom-VLiteS8Json` (in `s8-disposable-writer-evidence.ps1`) is
  the JSON decoder of almost every S8 module. It built each object as a `@{}` literal. On 5.1 that literal
  compares keys by culture, so a key with a leading U+FEFF read as the key without it: for
  `{"\ufeffwriter_profile": ...}`, `.Contains('writer_profile')` was True, and the value read through.
  `ConvertFrom-VLiteS8CapacityJson` built `[ordered]@{}`, where on 5.1 a U+FEFF-prefixed key and the same key
  without it collapsed into one member, so the closed-member check never saw the extra key. Both now build
  their maps with `[StringComparer]::OrdinalIgnoreCase`, which is what pwsh 7's literals already do, so pwsh's
  behaviour is unchanged. New checks for U+200B and U+FEFF in each suite were red first on 5.1 only, against
  the modules before the fix: `s8-disposable-writer-evidence.test.ps1` stopped at "a \ufeff-prefixed key read
  as writer_profile", and `s8-capacity.test.ps1` failed its U+FEFF key check. With the fix they pass on both
  shells: 177 and 639 checks. Those red runs are also these two lines' mutants. On pwsh, a reverted line is
  equivalent.
- **W1a and CI.** The closure holds both edited modules, so W1a is regenerated: 5514 bytes, SHA-256
  `3fec247b456ab4cb21a94c6675417fe16146cfbcb68c291f37de933b49ce10f4`, and 151 checks on both shells. W1b is
  unchanged. `ci.yml` runs this guard on Windows PowerShell 5.1 as well, so there are fifteen S8 suites.

**Phase 2** owns the nine pending modules, and a rule R6 for maps. R6 refuses an empty `@{}` or
`[ordered]@{}` literal in a scanned module. A map that takes keys at run time states its comparer, and the
JSON decoders in the pending modules follow these two.

## Review fixes (2026-12-04)

A review of `dc7273ef` found four places where the conversion changed more than the two intended things
(ignorable characters no longer compare equal; exact inputs are case-exact). Each refuses again as it did
before the conversion, or more strictly, and stays ordinal.

1. **Hash-cycle names lost their case-insensitivity** (`s8-disposable-writer-evidence.ps1`,
   `Test-VLiteS8Evidence`, weakening). A raw manifest listing `Summary.json` or `Envelopes/notes.txt` was
   refused by `-match`; `-cmatch` accepted it, although on Windows the path resolver finds the real file and
   `$index` and `$rawIndex` ignore case. Both patterns now match `relativePath.ToLowerInvariant()`. The
   gate-name clause now lowercases the name too, so `trials/Runtime_Capability.json` refuses; that clause was
   case-sensitive (`-cin`) even before the conversion.
2. **A missing Content-Type no longer refused** (`s8-github-capture.ps1`, `Read-VLiteS8GitHubJson`). With no
   Content-Type, `@($null).Count` is 1: `$null -notmatch` refused, but `.ToLowerInvariant()` threw "You
   cannot call a method on a null-valued expression", and under `Continue` with no enclosing `try` the `if`
   was skipped and the JSON returned (seen on both shells). A value that is not a string now refuses before
   the method call. No mutant anchor quotes that line.
3. **A raw evidence reference without a byteLength matched a 0-byte file** (`s8-disposable-writer-evidence.ps1`,
   the envelope's `rawEvidence`, weakening). `0 -ne $null` refused; `[decimal]$null` is 0, so the reference
   passed, and a text or array length threw a cast error instead of the refusal. The length must now be an
   `[int]` or `[long]` before the comparison. A text `'0'` passed even before the conversion (`0 -ne '0'` is
   False) and now refuses too.
4. **Capacity rows without apps threw** (`s8-capacity.ps1`, `Measure-VLiteS8CapacityBudget`, breaking).
   `'w0' -cnotin $null` skipped a row with no or a null `apps`; `[Array]::IndexOf` throws on a null array.
   Both lookups take `[string[]]@($apps)`, so the row is skipped again.

Each fix has checks that were red against the unfixed modules first, with the same lines on pwsh 7.6.10 and
Windows PowerShell 5.1.26100.9711, and green after:

| Fix | New checks (suite) | Red on both shells | Green on both shells |
| --- | --- | --- | --- |
| 1 | `Summary.json`, `Envelopes/notes.txt`, `trials/Runtime_Capability.json` in the raw manifest (evidence) | `Expected hash cycle, got ''` three times: accepted | the hash-cycle refusal |
| 2 | no Content-Type (GitHub capture) | `Expected refusal at run JSON content type` | `run JSON content type` |
| 3 | no `byteLength`, and `'0'`, for a 0-byte raw file (evidence) | `Expected raw evidence reference mismatch, got ''` twice | `raw evidence reference mismatch` |
| 4 | a row with no `apps`, and one with a null `apps`, then a w0 row (capacity) | `FAIL`, twice: `Exception calling "IndexOf" with "2" argument(s): "Value cannot be null.` | `PASS`: skipped, and the w0 row budgeted and bound |

The evidence and GitHub suites stop at their first failure, and each stopped at its first new check. Their
per-check lines above come from the same suites with `Assert` made non-fatal in memory: 5 and 1 red lines, and
no other. The evidence suite also accepts the 0-byte reference with an integer length, and verifies the
restored evidence after these cases. The GitHub case adds two checks, because the suite's token scan counts
the refusal it captured.

| Suite | Before | pwsh | Windows PowerShell |
| --- | ---: | ---: | ---: |
| s8-disposable-writer-evidence | 177 | 184 | 184 |
| s8-github-capture | 282 | 284 | 284 |
| s8-capacity | 639, 0 failed | 641, 0 failed | 641, 0 failed |
| s8-producer-policy | 151 | 151 | 151 |
| s8-ordinal (zero violations) | 47 | 47 | 47 |

All 22 GitHub mutant anchors still match exactly once; all 21 mutants are killed on each shell by their
earlier assertions, and the comment-only control survives with 284 checks. On pwsh, `s8-scenarios` (603),
`s8-s7-provenance` (288), `s8-d9-prerequisites` (201), `s8-d9-candidate` (160) and
`python tests/ci_workflows.py` pass. W1a's closure holds both edited modules, so it was regenerated with
`-WritePolicy`; only their two blob IDs changed. It is 5514 bytes, SHA-256
`dddc0ccd83556e7e940475e17a25a3c02c634ae5dcf731deadea3a29afd0f19e`, and passes 151 checks on both shells.
W1b is unchanged.

## Phase 2, G1: names as PowerShell resolves them (2026-12-05)

The pool's review of the merged phase 1 (report 927ac22a, finding G1) found that the guard knew PowerShell's names
only in their canonical spelling: `.startswith('x')`, `.tolower()`, `sort-object` and `[STRING]::Compare('a', 'b')`
parsed and produced no violation, on both shells. PowerShell resolves a name without case, and a command or parameter
also by alias, module qualification or prefix, so the guard now reads each name the way PowerShell resolves it. Only
`s8-ordinal.test.ps1` changes: no scanned module spelled a refused name another way.

- **Comparer.** Variable, type, member, command and parameter names match with `OrdinalIgnoreCase`
  (`Test-SyntaxName`), the comparer PowerShell resolves them with, rather than a lower-cased key. Measured on both
  shells: it folds neither U+017F, the Kelvin sign U+212A nor U+0130 onto ASCII, and `Get-Command` finds no
  `sort-object` spelled with U+017F; `ToLowerInvariant` folds the Kelvin sign onto `k` on pwsh, which PowerShell's own
  resolution does not.
- **Commands** (`Get-SyntaxCommand`). A command resolves through its built-in aliases, the same on both shells
  (`Get-Alias -Definition`): `sort`, `group`, `compare` and `diff`, `gu`, `select`, `sls`, `where` and `?`. A
  module-qualified name (`Microsoft.PowerShell.Utility\Sort-Object`) resolves by its last segment, and
  `& 'sort-object'` by its name.
- **Parameters** (`Test-SyntaxParameter`). A parameter binds by any prefix of its name or alias: `select -u` is
  `-Unique`, and Where-Object's comparison parameters are its 28 names and their `I` aliases (`-IEQ`, `-IIn`, ...),
  each by prefix (`-mat`, `-NotCont`, `-ie`). The exact `-Not`, a prefix of four of them, is not one: pwsh 7 binds it
  to its own switch, and Windows PowerShell finds it ambiguous.
- **Select-String.** `-SimpleMatch` compares by culture even with `-CaseSensitive`: on pwsh,
  `'a' + [char]0x200B + 'b'` matched `ab`, and on both shells `[char]0xFEFF + 'x'` matched `x`. It now refuses, by any
  prefix. Only a bare `-CaseSensitive` exempts the regex form, spelled at least `ca` (`-c` is ambiguous with
  `-Context` and `-Culture`); `-CaseSensitive:$false` does not.
- **Operands and arguments.** `$NULL`, `$True`, `$LastExitCode`, `.count`, `.LENGTH` and `.GET_COUNT()` are the same
  non-text operands as their canonical spellings, and `[stringcomparison]::ordinal` and `[CHAR]'x'` the same ordinal
  and char arguments, so those spellings no longer refuse.
- **Discovery** (`Test-ScannedModule`). Module file names match without case (`S8-X.PS1`,
  `Qualify-Disposable-Writer.ps1`), as Windows resolves them. The twenty scanned modules are the same.

Red first: the guard's recognition at `41d89c72` with the final fixtures (`Test-ScannedModule` holding the old
discovery condition), its `Assert` made non-fatal in a scratch copy so that every failing line shows. The output was
identical on pwsh 7.6.10 and Windows PowerShell 5.1.26100.9711: 50 red lines.
- 32 spellings that must refuse did not, for example `spelling must refuse R4 once: $x.startswith('x') (got 0: )`,
  `& 'sort-object' -InputObject $x`, `Select-String x $path -CaseSensitive -SimpleMatch` and
  `$x | ? Name -Match 'x'`.
- 15 that must be clean refused, for example `spelling must be clean: $x -eq $NULL (got 1: R2)`,
  `$x.IndexOf([CHAR]'x') (got 1: R4)` and `Select-String x $path -casesens (got 1: R5)`.
- 3 module names went unscanned: `Qualify-Disposable-Writer.ps1`, `S8-X.PS1` and `s8-x.Ps1`.
- The guard itself stopped at the first: `spelling must refuse R4 once: $x.startswith('x') (got 0: )`, exit 1 on each
  shell.
- The other fixtures passed on the old recognition, so they are no failing-first evidence: `select-object -UNIQUE`
  and `select-string`, which it already took without case; the `-ieq`, `-IIn` and `-CLike` its pattern already took;
  `-c`; an `OrdinalIgnoreCase` comparison and a `[string]` argument; and the clean `CompareOrdinal`,
  `select -First 1`, scriptblock `where`, `sls ... -CaseSensitive`, `-Not`, `& $command` and
  `$x.indexof([char]'x')`.

Green on both shells: `s8-ordinal: 204 checks passed` (67 before), with every scanned module at zero violations. The
guard's file is not in W1a's closure, and W1a passes unchanged (271 checks).

Mutants: 43 and a comment-only control, each run as the guard in a scratch copy of `ha/`, on both shells. All 43 were
killed, each by the same fixture on both shells, and the control survived with 204 checks.

| Mutant | Change | Killing fixture |
|---|---|---|
| M01, M32 | names compared with case; the search methods compared with case | refuse `$x.startswith('x')` |
| M02, M03, M04 | a parameter prefix compared with case, only whole, or the wrong way round | refuse `$x \| Select-Object -u` |
| M05, M41, M42 | no `sort`; an alias returned as spelled; only canonical names matched | refuse `$x \| sort Name` |
| M06, M07, M08, M09, M10 | no `group`, `compare`, `diff`, `gu` or `select` | refuse `$x \| group Name`, `COMPARE $a $b`, `diff $a $b`, `$x \| gu`, `$x \| select -Unique` |
| M11, M43 | no `sls`; the `-CaseSensitive` count inverted | refuse `sls x $path` |
| M12, M19, M40 | no `where`; no `EQ`; no Where-Object clause | refuse `$x \| where Name -eq 'x'` |
| M13, M20 | no `?`; no `Match` | refuse `$x \| ? Name -Match 'x'` |
| M14 | a module-qualified name kept whole | refuse `Microsoft.PowerShell.Utility\Sort-Object -InputObject $x` |
| M15 | a command with no name (`& $command`) left null | clean `& $command -InputObject $x`: `You cannot call a method on a null-valued expression.` |
| M16 | the exact `-Not` read as a comparison | clean `$x \| Where-Object -Not Name` |
| M17, M18, M21, M22 | no `I` spellings; no `C` spellings; no `NotContains`; no `In` | refuse `-ieq`, `-CLike`, `-NotCont`, `-IIn` |
| M23, M24, M25 | `-SimpleMatch` taken; `-CaseSensitive:$false` exempts; `-c` exempts | refuse each |
| M26 | `-CA` no longer exempts | clean `Select-String x $path -CA` |
| M27 | module names compared with case | `Qualify-Disposable-Writer.ps1` must be scanned |
| M28, M29 | variable names, then member names, compared with case | clean `$x -eq $NULL`, `$keys.count -eq $n` |
| M30, M33 | `[string]`, then `Compare`, compared with case | refuse `[STRING]::Compare($a, $b)`, `[system.string]::COMPARE($a, $b)` |
| M31, M38 | `ToLower` and `ToUpper` compared with case, on entry and in the verdict | refuse `$x.tolower()`, `$x.toupper([StringComparison]::Ordinal)` |
| M34, M35 | `StringComparison`, then `Ordinal`, compared with case | clean `$x.StartsWith('x', [stringcomparison]::ordinal)` |
| M36, M37 | the char-search methods, then `[char]`, compared with case | clean `$x.indexof([char]'x')`, `$x.IndexOf([CHAR]'x')` |
| M39 | `Select-Object` refused without `-Unique` | clean `$x \| select -First 1` |

Residuals. The guard reads names; it does not follow indirection: a splatted parameter (`Select-Object @parameters`),
a dynamic member (`$x.$name()`), a command held in a variable (`& $command`), `Invoke-Expression`,
`[scriptblock]::Create` and an alias a script defines itself. As before, `[string]::Equals` with a culture
`StringComparison` and the static `[char]::ToLower` pass, and an enum argument given as text (`'Ordinal'`) refuses.
The guard stays syntactic prevention, not semantic assurance.

## Phase 2, T2-3: the scanned modules pinned (2026-12-07)

Batch 72's lane-2 review (T2-3, LOW) found the guard's module set unpinned. The guard found modules by name
(`Test-ScannedModule`) and asserted only that their violations totalled zero. So the set grew from 20 to 21 modules
when `s8-cleanup.ps1` joined, with no test change. A module renamed out of `s8-*.ps1`, deleted or moved would have left
the scan the same way.

The coordinator's scope for batch 73 is test-only. No pending module is converted: S7a is editing QDW and
`s8-secrets.ps1`, and the CI child QDW and `s8-go.ps1`. R6's conversions follow the campaign.

Only `s8-ordinal.test.ps1` changes:
- **`$scanned`** lists the 23 modules the guard checks, next to `$pending`'s 9, which it only parses. Together they
  are every module on this line, and on the CI child's `a9efa38b`.
- **`Get-ModuleDrift`** compares a set of module names with a pinned list, ordinally. It reports a name listed twice,
  a name listed but not found, and one found but not listed. A pinned name is its file's own name, so renaming a file,
  even its case, edits its list too.
- **Two pins.**
  - The files found (`Test-ScannedModule`) must be exactly `$scanned` and `$pending`, each listed once. This catches a
    module added, removed, renamed or moved.
  - The modules the loop checked must be exactly `$scanned`. This catches a scan that skips one.
- **Six fixtures** pin the drift function. The guard also prints what it checked:
  `s8-ordinal: 23 modules checked and 9 pending, as pinned`.

Adding or removing a module now edits a list in the same commit, and R6 moves a module from `$pending` to `$scanned`
when it converts it.

**`$pending` only shrinks** (the coordinator's rule, after `6a89ecf9`). A new `s8-*.ps1` module goes into `$scanned`
and passes the ordinal scan in the commit that adds it. It is never added to `$pending`. A pending module leaves the
list only when R6 converts it. The pins alone don't enforce the direction, since a name added to `$pending` still
matches them, so the guard checks it against a frozen list ([below](#phase-2-d3-pending-only-shrinks-2026-12-07)).

**Red first, identical on both shells.** `98100077`'s guard passes four trees in which the scanned set changed. Each
tree is a scratch copy of `ha/`'s top-level `.ps1` files:

| Tree | `98100077`'s guard | The new guard |
|---|---|---|
| unchanged | 210 checks passed | 218 checks passed |
| T1: `s8-go.ps1` renamed `x-s8-go.ps1` | 208 checks passed | `the modules found are not s8-ordinal.test.ps1's pinned lists: missing: s8-go.ps1` |
| T2: `s8-image-help.ps1` deleted | 208 checks passed | `...: missing: s8-image-help.ps1` |
| T3: a clean `s8-new.ps1` added | 212 checks passed | `...: unlisted: s8-new.ps1` |
| T4: `s8-go.ps1` moved into `sub\` | 208 checks passed | `...: missing: s8-go.ps1` |

The old guard's count moves by 2 per module: each module's parse check and its exemption-count check.

**Green, both shells:** 218 checks: the 210, plus the six fixtures and the two pins.

**Mutants.** Each mutant runs as the guard in a scratch copy, on both shells. G01-G11 were killed, each by the same
check on both shells, and the comment-only control G00 survived with 218 checks.

| Mutant | Change | Killed by |
|---|---|---|
| G01 | the scan skips `s8-go.ps1`: the review's "drops one module from the scan" | `the modules checked are not the pinned scanned list: missing: s8-go.ps1` |
| G02 | discovery skips `s8-go.ps1` | `the modules found are not ...: missing: s8-go.ps1` |
| G03, G04, G05 | the drift function's check deleted: missing, then unlisted, then listed twice | the fixtures `a listed module not found`, `a module found but not listed`, `a module listed twice` |
| G06, G07 | the listed set, then the found set, compared with `OrdinalIgnoreCase` | `a module found in another case` (got `missing: a.ps1`, then `unlisted: A.ps1`) |
| G08 | the found pin without `$pending` | `the modules found are not ...: unlisted: qualify-disposable-writer.ps1; ...`, all 9 pending |
| G09 | the checked pin with `$pending` too | `the modules checked ...: missing: qualify-disposable-writer.ps1; ...` |
| G10 | each pending module counted as checked | `the modules checked ...: unlisted: qualify-disposable-writer.ps1; ...` |
| G11 | `s8-go.ps1` dropped from `$scanned`, with no file change | `the modules found are not ...: unlisted: s8-go.ps1` |

Deleting either pin's assertion is not in the table: on a tree that matches the lists, such a guard still passes. T1-T4
are trees that don't match, and the new guard refuses each of them.

**Residual.** The pending modules stay unscanned until R6 converts them, after the campaign. They are the class that
batch 72b's review found in QDW's body allowlist (culture-aware `-ccontains` and `-cne`), which S7a is fixing in QDW
itself.

## Phase 2, D3: `$pending` only shrinks (2026-12-07)

The review of `98100077` and `6a89ecf9` (D3, Low) found the coordinator's rule unenforced: a module listed in
`$pending` is never scanned, and the guard passed one that broke the rules. The coordinator ruled: freeze the current
nine names in a list that is never extended, and assert, ordinally and with fixtures, that every pending name is in it.
R6's moves into `$scanned` must still pass.

Only `s8-ordinal.test.ps1` changes:
- **`$pendingFrozen`** holds the nine pending names at batch 73. Its comment says it is never extended.
- **`Get-PendingGrowth`** names each pending name that isn't frozen (`not frozen: <name>`), comparing names ordinally.
  A frozen name that is no longer pending passes: that is an R6 move.
- **Seven fixtures** pin the function against the frozen list:
  - the frozen nine;
  - an R6 move (`s8-secrets.ps1` scanned);
  - a new module listed pending (`s8-new.ps1`);
  - a scanned module moved to pending (`s8-go.ps1`);
  - a frozen name in another case, with a soft hyphen, and with a zero-width space.
- **One assertion:** no pending name is outside the frozen list.

**Judgment call: R6 takes a converted module's name out of `$pendingFrozen` too.** That shrinks the list, and never
extends it. Otherwise a converted module could move back to `$pending`, unscanned, since its name would still be
frozen, and that is the likeliest way for the rule to break: a converted module gains a violation and is parked
instead of fixed. The ruling's moves still pass with or without the name taken out (P3, P3b below).

**Red first, identical on both shells.** `6a89ecf9`'s guard passes both of the reviewer's trees. The new guard refuses
them and passes the R6 moves. Each tree is a scratch copy of `ha/`'s top-level `.ps1` files, with the guard's own lists
edited:

| Tree | `6a89ecf9`'s guard | The new guard |
|---|---|---|
| unchanged | 218 checks passed | 226 checks passed |
| P1: `s8-new.ps1`, with `$a -ceq 'x'`, listed in `$pending` | 220 checks passed, `10 pending` | `$pending only shrinks (the coordinator's ruling): a new module goes into $scanned: not frozen: s8-new.ps1` |
| P2: `s8-go.ps1` moved from `$scanned` to `$pending` | 218 checks passed, `22 modules checked` | `...: not frozen: s8-go.ps1` |
| P3: an R6 move: `s8-checkpoint.ps1` converted (here, replaced by a clean module) and moved to `$scanned` | 218 checks passed, `24 modules checked and 8 pending` | 226 checks passed, the same |
| P3b: P3, its name also taken out of `$pendingFrozen` | (no frozen list) | 226 checks passed |
| P4: after P3b, the converted module moved back to `$pending` | (no frozen list) | `...: not frozen: s8-checkpoint.ps1` |

T1-T4 (T2-3's trees) still fail on the new guard, with T2-3's messages.

**Green, both shells:** 226 checks: the 218, plus the seven fixtures and the assertion.

**Mutants.** As in T2-3, each mutant runs as the guard in a scratch copy, on both shells. G01-G18 were killed, each by
the same check on both shells, and the comment-only control G00 survived with 226 checks. 5.1 wraps a long message at
its console width, so its deciding text is compared on the part before the wrap. G01-G11 are T2-3's, with unchanged
deciding checks.

| Mutant | Change | Killed by |
|---|---|---|
| G12, G13 | the frozen set compared with `OrdinalIgnoreCase`; with `InvariantCulture` | `pending growth for a frozen name in another case`; `... with a soft hyphen` (got `''`) |
| G14 | the function's check deleted | `pending growth for a new module listed pending` |
| G15 | the assertion reads `$scanned`, not `$pending` | `$pending only shrinks ...: not frozen: s8-acceptor-policy.ps1; ...`, all 23 |
| G16 | `s8-go.ps1` added to the frozen list | `pending growth for a scanned module moved to pending` |
| G17 | `s8-new.ps1` added to the frozen list | `pending growth for a new module listed pending` |
| G18 | the pending list must be the whole frozen list | `pending growth for an R6 move ...: got 'not pending: s8-secrets.ps1', wanted ''` |

Deleting the assertion is not in the table: on a tree whose pending names are all frozen, such a guard still passes.
P1, P2 and P4 are trees whose aren't, and the new guard refuses each of them.

**Residual.** A commit can extend the frozen list along with `$pending`, and the guard can't tell. The fixtures catch
it only for the two names they use (G16, G17). The list's comment and review hold that edit.
