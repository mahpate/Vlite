# Pool brief T2: DD-009 decision 41 W2 sources, the GitHub raw-capture transport (B-CI)

You are a pool worker for the CI child of the VLite HA effort (repository mahpate/Vlite, public). Work only in
the files listed under "Write scope". Do not commit, push or switch branches: the pool collects your changes.

## Goal

The D9 provenance record W2 (`vlite.s8-s7-result/1`, decision 41 section 2, in
`docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1.md`) retains three raw GitHub sources,
"exactly as returned": the workflow run attempt object, the job object, and the job's raw log. The product's
verifier (`src/server/tenant_provisioning/d9_readers/s7.rs`, read it) re-reads them under fixed bounds and
cross-checks them. Build the harness side that captures those bytes from the GitHub REST API: a new PowerShell
module `deploy/azure-container-apps/ha/s8-github-capture.ps1`, with its offline suite. A later packet (not you)
composes it with the W2 assembler and the evidence-store publisher.

## Required behaviour

1. `Find-VLiteS8GitHubJob -Repository <owner/repo> -RunId <u64> -Attempt <u64> -JobName <string> -Sender <s>`:
   lists `GET https://api.github.com/repos/{repo}/actions/runs/{run}/attempts/{attempt}/jobs?per_page=100&page=N`
   (follow pages until `total_count` jobs are seen, at most 10 pages). Return the job ID of the one job whose
   `name` equals JobName ordinally. Refuse none or more than one, or a page that disagrees with `total_count`.
2. `Get-VLiteS8GitHubSources -Repository -RunId -Attempt -JobId -Sender` returns `@{ run = [byte[]]; job = [byte[]];
   log = [byte[]] }`:
   - `run`: `GET /repos/{repo}/actions/runs/{run}/attempts/{attempt}`, 200, JSON, at most 1,048,576 bytes.
   - `job`: `GET /repos/{repo}/actions/jobs/{job}`, 200, JSON, at most 1,048,576 bytes.
   - `log`: `GET /repos/{repo}/actions/jobs/{job}/logs` must answer 302 with one absolute `https` Location without
     userinfo. GET that URL once, with NO Authorization header, and require 200, at most 67,108,864 bytes. Any
     other status, a second redirect, or a missing, relative, `http` or userinfo Location refuses.
   - Bytes exactly as received after HTTP content decoding: no text decoding, BOM or newline change.
   - Minimal identity before returning: run `id` and `run_attempt`; job `id`, `run_id` and `run_attempt`. The
     content checks (conclusion, names, sections) belong to the W2 assembler, not here.
3. The sender: `New-VLiteS8GitHubSender [-Handler <HttpMessageHandler>] [-TokenSource <scriptblock>]
   [-TimeoutMilliseconds <int>]`. It creates its own HttpClient with AllowAutoRedirect off. It sends
   `Authorization: Bearer <token>`, `Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28` and a
   User-Agent to api.github.com only. Read every body with the existing
   `Read-VLiteS8BoundedBody` (`s8-arm-transport.ps1`, coordinator ruling 5: cap plus deadline, Oversized before any
   read when the declared length is over the cap). The default token source runs `gh auth token --hostname
   github.com`. The token must never appear in any output, error message, exception, verbose stream or return value,
   and must not be kept beyond the request.
4. Every refusal throws a message starting `s8_github_capture_refused: ` and names the step, never a body byte.

## Tests (`s8-github-capture.test.ps1`, offline only, both pwsh 7 and Windows PowerShell 5.1)

Follow the existing suites' style (for example `s8-evidence-store.test.ps1`, `s8-arm-transport.test.ps1`): a
plain script with Assert/Same helpers and a final `<name>: N checks passed` line, exit 1 on any failure. Use
`s8-body-fake.test-helper.ps1` (FixtureHandler, FixtureContent, FixtureBody) as the HTTP seam; never open a
socket. Cover at least:
- happy paths for the three sources and the job lookup (two pages);
- the exact bytes returned, including CRLF and a non-ASCII UTF-8 sequence in the log;
- Authorization reaches api.github.com but not the redirect target;
- each refusal above;
- oversize by declared length and by streamed length, for 1 MiB + 1 and 64 MiB + 1 without allocating 64 MiB in
  the declared-length case;
- a stalled body past its deadline;
- token source failure or empty output;
- a scan of every captured message and output proving the token string never appears.

Write tests first and show them failing against stubs (red), then implement. Then run hand-applied mutants: at
least 15, each dropping one guard. Run each in its own process on both shells; every one must be killed, and a
comment-only control must survive. Record the commands and counts.

## Constraints

- No new dependencies. No live network call in tests. No Azure, no CI dispatch.
- Do not touch `qualify-disposable-writer.ps1` or any other existing file. Do not dot-source the new module from
  the harness; integration is a later packet's.
- Use `[string]::Equals(a, b, [StringComparison]::Ordinal)` for new string comparisons, not `-ceq` (decision 41
  ruling 6). Use `$PSScriptRoot`-relative dot-sourcing, like the other modules.

## Write scope (exclusive)

- `deploy/azure-container-apps/ha/s8-github-capture.ps1`
- `deploy/azure-container-apps/ha/s8-github-capture.test.ps1`
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-github-capture.md` (the contract, the refusal
  table and the executed evidence: red run, green counts on both shells, mutant table)
- `pool-results/t2-github-capture.md` (a short report: what was built, the exact commands, results, open issues)
