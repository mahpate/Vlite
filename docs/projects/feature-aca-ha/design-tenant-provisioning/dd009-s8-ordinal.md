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

Hashtables and ordered maps retain OrdinalIgnoreCase keys: policy field maps,
scenario catalogs, parsed JSON maps, evidence indexes and build/environment
receipts. JSON duplicate-key sets deliberately use OrdinalIgnoreCase to refuse
case aliases; these are not culture comparisons.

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
