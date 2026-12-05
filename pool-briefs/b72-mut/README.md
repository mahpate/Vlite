# Batch 72 external mutants (CI child, evidence only)

`run-ext-mutants.ps1` runs the mutants in `b72-mutants.json` (built by the CI child's `b72-spec.ps1`) against this
commit's tree: each edits one module in place, runs `qualify-disposable-writer.test.ps1` (or its prefix through the
mutant's cut line) or `s8-arm-transport.test.ps1` in a new process of the chosen shell, restores the module's exact
bytes and checks their SHA-256. Nonzero exit without a parse error = killed; the comment-only controls must survive.
Results go to `pool-results/b72-mut-<lane>-<shell>.md`.