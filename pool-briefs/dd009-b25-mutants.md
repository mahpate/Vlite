# DD-009 batch 25: independent spot-mutant replay (report only)

Repository mahpate/Vlite. The base is this commit: batch 25, which is 700a5a96 plus these pool-briefs. Batch 25 contains:
- S5's transfer verbs and decision 28;
- the E3 K3 closure journal and replay;
- the S2d review follow-ups;
- the seed-publish library;
- the D7/F3/F3b control channel;
- the S8 harness.

Task: run ONE mutant group exactly as given and report the results.
- Do not change any code.
- Your only output is your report file.

Run this command from the checkout root, with no changes to the runner or the scripts:

    python pool-briefs\b25-pool-mutants.py GROUP

GROUP is given in your task title: **A** or **B**.

How the runner works:
- It clones the committed HEAD into %TEMP%\b25-mutrun-GROUP; your checkout is never mutated.
- It builds into %TEMP%\b25-mutrun-GROUP-target.
- For each script, it first runs the unmutated baseline for every selector, then each mutant in turn.

A mutant's verdicts:
- **KILLED**: at least one selected test failed.
- **SURVIVED**: all selected tests passed.
- **COMPILE-ERROR**: the mutated code does not build.

The first build takes 10-20 minutes; each mutant then rebuilds incrementally.

## Report contents

1. The exact command, the HEAD the runner printed, the Python and cargo versions, and the start and end times.
2. The runner's complete stdout, verbatim, in a fenced block.
3. A table with one row per mutant: name, verdict, and the first failing test.
4. Any BASELINE line with failures. If a baseline selector fails, every KILLED verdict for that selector is unproven; say so explicitly.
5. For each SURVIVED or COMPILE-ERROR mutant, a short static analysis with file:line references:
   - Is it equivalent?
   - Or which test would kill it?
6. Confirmation that the runner printed `temp clone clean after all groups: True`, and that your checkout still has no changes.

Afterwards, delete %TEMP%\b25-mutrun-GROUP and its -target directory, and say that you did.

Do not claim results you did not observe.
