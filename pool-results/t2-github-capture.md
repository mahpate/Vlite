# T2 GitHub raw-capture result

Built `s8-github-capture.ps1`: bounded attempt/job/log capture, ordinal paginated
job selection, exact raw bytes, minimal invocation identity, single anonymous
HTTPS log redirect, per-request GitHub tokens, and sanitized fixed-step refusals.
The harness and existing modules are unchanged.

Tests-first red: both commands below exited 1 against throwing stubs with
`s8_github_capture_refused: stub`. Final green: both exited 0 with **269 checks**.

```powershell
pwsh -NoProfile -File deploy\azure-container-apps\ha\s8-github-capture.test.ps1
powershell -NoProfile -File deploy\azure-container-apps\ha\s8-github-capture.test.ps1
```

PowerShell 7.6.10 and Windows PowerShell 5.1.26100.9711 each killed **19/19**
hand-applied guard mutants in fresh processes; comment-only controls survived
with 269 checks. Exact matrix commands, substitutions, outcomes, contract and
refusal table are in
`docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-github-capture.md`.
The changing-total fixture was strengthened after its first mutant survived;
the complete final matrix passed. Mutants are in-memory only.

No required offline check was unavailable. No network, Azure, CI dispatch,
commit, branch switch, or push was performed. Live capture and W2/publisher
integration were not run because they are outside this packet. No open issues.
