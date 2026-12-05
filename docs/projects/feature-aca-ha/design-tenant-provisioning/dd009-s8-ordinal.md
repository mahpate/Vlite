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

Pending phase 2, and only these eight:
`qualify-disposable-writer.ps1`, `s8-arm-transport.ps1`,
`s8-c4-evidence.ps1`, `s8-evidence-store.ps1`, `s8-log-channel.ps1`,
`s8-plan-commands.ps1`, `s8-driver-steps.ps1`, `s8-secrets.ps1`.
All were left unchanged. D9 prerequisites is scanned, not pending, and neither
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
implement membership. The eight pending modules remain the phase-2 residual.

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

**Phase 2** owns the eight pending modules, and a rule R6 for maps. R6 refuses an empty `@{}` or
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
