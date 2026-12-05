# DD-009 S8 GitHub raw capture

Implements decision 41 W2's three raw GitHub sources, read by
`src/server/tenant_provisioning/d9_readers/s7.rs`. This is transport only:
it does not assemble W2, publish evidence, dispatch CI, or qualify a result.
Dot-source `deploy\azure-container-apps\ha\s8-github-capture.ps1` explicitly;
the disposable-writer harness is unchanged.

## Contract

`Find-VLiteS8GitHubJob -Repository owner/repo -RunId 7 -Attempt 2
-JobName wanted -Sender $sender` returns one positive UInt64 job ID.
It reads the attempt-specific jobs endpoint with `per_page=100&page=N`,
counts jobs against a stable unsigned `total_count`, and stops after at most
ten pages. Empty incomplete pages, overflowing counts, duplicate IDs, malformed
items, and pages containing more than 100 jobs refuse. The entire listing is
read before accepting exactly one ordinally equal job name.

`Get-VLiteS8GitHubSources -Repository owner/repo -RunId 7 -Attempt 2
-JobId 9 -Sender $sender` returns a hashtable with exactly `run`, `job`, `log`,
each a `byte[]`:

| Source | Request | Required status | Maximum decoded bytes |
|---|---|---|---|
| run | `/repos/{repository}/actions/runs/{run}/attempts/{attempt}` | 200 | 1,048,576 |
| job | `/repos/{repository}/actions/jobs/{job}` | 200 | 1,048,576 |
| log redirect | `/repos/{repository}/actions/jobs/{job}/logs` | 302 | 1,048,576 |
| log | The redirect's absolute HTTPS Location | 200 | 67,108,864 |

Run and job must be JSON objects with a JSON media type and strict UTF-8.
Parsing is only for identity checks: run `id` and `run_attempt`; job `id`,
`run_id` and `run_attempt`. Member spelling is case-sensitive, duplicate/case-alias
members refuse through the existing JSON helper, and numeric strings/floats are
not identities. Inputs are positive UInt64 IDs (including the full UInt64 range).
Original bytes, whitespace, CRLF, and non-ASCII log bytes are returned unchanged;
there is no re-encoding, newline normalization, or BOM removal. Conclusions,
workflow identity, job-name content checks, and log sections remain W2 assembler
and verifier responsibilities.

The redirect requires exactly one absolute HTTPS Location with no userinfo.
Fragments also refuse. It is fetched exactly once, anonymously, even if its
host is `api.github.com`. A second redirect is a status refusal.

`New-VLiteS8GitHubSender [-Handler <HttpMessageHandler>]
[-TokenSource <scriptblock>] [-TimeoutMilliseconds 60000]` returns the sender.
Its internal call shape is `& $sender $url $maxBytes $step [$anonymous]`;
the result is `{StatusCode, Headers, Body}`, with a raw byte-array Body.
The optional handler is caller-owned and reusable. Each exchange creates and
disposes its own HttpClient; a default handler is disposed too. A native
`HttpClientHandler`, whether the default or an injected one, gets two settings
before the token step: automatic redirects off, and gzip/deflate content
decompression on. Each property is set only when it differs, because a handler
that has already sent throws on any property set, even to the value it has. So
an injected native handler serves every exchange, and a started one that still
follows redirects refuses `{step} request`. Injected handlers are trusted test
seams, not a way to relax the URL contract.

Only authenticated requests to the default HTTPS port of `api.github.com` get
Bearer Authorization, `Accept: application/vnd.github+json`,
`X-GitHub-Api-Version: 2022-11-28`, and the capture User-Agent. Other requests
get none of these headers. The default token source executes
`gh auth token --hostname github.com` for each API request. All token-source
streams are captured; errors and ambiguous/empty output refuse without echoing
them. Tokens are not cached or returned, and Authorization is cleared from the
request immediately after sending, including on failure.

Every response, including errors and redirects, uses the existing
`Read-VLiteS8BoundedBody`. A declared oversized Content-Length refuses before
opening/reading the body. Streamed lengths are bounded independently.
Headers and the complete body read each get TimeoutMilliseconds; the body
deadline includes opening its stream. There are no retries. Disposing every
response also terminates stalled bodies. Signed URLs, body text, and original
exception messages are not interpolated into refusals.

## Refusals

Every refusal starts `s8_github_capture_refused: `, followed by a fixed step:

| Step suffix | Meaning |
|---|---|
| `repository`, `run id`, `attempt`, `job id` | Invalid repository or positive UInt64 input |
| `sender timeout` | Non-positive sender timeout |
| `{step} token` | Token source failed, emitted non-token output, or returned no usable token |
| `{step} request` | Invalid request URL or failed HTTP exchange |
| `{step} body`, `{step} deadline`, `{step} oversized` | Body unavailable, stalled, or beyond its cap |
| `{step} sender`, `{step} response` | Injected sender failed or returned an invalid response |
| `{step} status` | Status differs from the endpoint's required status |
| `{step} JSON content type`, `{step} JSON` | Missing/non-JSON media type or invalid JSON object |
| `run identity`, `run attempt` | Run source differs from the requested invocation |
| `job identity`, `job run`, `job attempt` | Job source differs from the requested invocation |
| `jobs name`, `jobs total_count`, `jobs total_count changed` | Invalid name/count or inconsistent page totals |
| `jobs page`, `jobs item`, `jobs id`, `jobs duplicate id` | Malformed listing or repeated job identity |
| `jobs count`, `jobs pages`, `jobs match count` | Incomplete/overflowing count, page limit, or non-unique match |
| `log location count`, `log location` | Missing/multiple or unsafe redirect Location |

Here `{step}` is `run`, `job`, `jobs`, `log redirect`, or `log`.
No refusal contains response bytes or a token.

## Executed offline evidence (2026-12-04)

Shells: PowerShell **7.6.10** and Windows PowerShell **5.1.26100.9711**.
All requests used `s8-body-fake.test-helper.ps1`'s FixtureHandler,
FixtureContent, and FixtureBody. No socket, GitHub/Azure request, CLI token
lookup, or CI dispatch was made.

Tests were written first. With only three throwing function stubs, both commands
below exited **1**, printing `s8_github_capture_refused: stub` (the red run).
After implementation and test strengthening, both exited **0**, printing
`s8-github-capture.test.ps1: 269 checks passed`:

```powershell
pwsh -NoProfile -File deploy\azure-container-apps\ha\s8-github-capture.test.ps1
powershell -NoProfile -File deploy\azure-container-apps\ha\s8-github-capture.test.ps1
```

Coverage includes a 101-job/two-page success, exact raw bytes with CRLF and
UTF-8 non-ASCII log content, API-only headers, anonymous redirects including
API-host redirects, all status/identity/Location refusal categories, declared
and streamed cap+1 at both 1 MiB and 64 MiB, acceptance exactly at both caps,
declared oversize with zero body reads and no 64 MiB allocation, body-open and
body-read stalls, token-source failures across all streams, and a scan of all
captured diagnostic/output records for the sentinel token.

### Hand-applied guard mutants

`-Mutation` applies one explicit source substitution in memory, never editing
the module or shared helper on disk. Body-reader mutants alter the loaded
`Read-VLiteS8BoundedBody` function before constructing senders. Every invocation
uses a fresh shell process. The comment-only control loads the same dynamic
module path as other module mutants.

The pool's final matrix killed **19/19** guard mutants on **each** shell (38
kills); both controls survived with **269 checks**. Initial exploratory dynamic loads
had a missing PSScriptRoot; those bootstrap failures were excluded and the
loader fixed. The first valid `total` mutant survived because an empty-page
guard masked the changing-total guard; the fixture was strengthened to keep
the page otherwise valid, then the entire matrix was rerun successfully. The
integration below added `redirects` and `decoding`, and reran all 21.

| Mutant | Removed/weakened guard | PS 7 exit | PS 5.1 exit | Killing assertion |
|---|---|---|---|---|
| status | Required status | 1 | 1 | log redirect refusal |
| runId | Run id equality | 1 | 1 | run identity refusal |
| runAttempt | Run attempt equality | 1 | 1 | run attempt refusal |
| jobId | Job id equality | 1 | 1 | job identity refusal |
| jobRun | Job run equality | 1 | 1 | job run refusal |
| jobAttempt | Job attempt equality | 1 | 1 | job attempt refusal |
| locationCount | Exactly one Location | 1 | 1 | log location count refusal |
| https | HTTPS Location | 1 | 1 | log location refusal |
| userinfo | No Location userinfo | 1 | 1 | log location refusal |
| duplicate | Exactly one job-name match | 1 | 1 | jobs refusal |
| ordinal | Ordinal name equality changed to case-insensitive | 1 | 1 | jobs refusal |
| total | Stable total_count | 1 | 1 | jobs total_count changed refusal |
| overflow | Count overflow/empty-incomplete-page | 1 | 1 | jobs count refusal |
| pages | Ten-page limit relaxed to eleven | 1 | 1 | jobs pages refusal |
| declared | Declared Content-Length cap | 1 | 1 | run oversized refusal |
| streamed | Streamed byte cap | 1 | 1 | bounded oversized refusal |
| deadline | Pending-body deadline | 1 | 1 | stall deadline refusal |
| auth | API-only credential/header gate | 1 | 1 | redirect must not receive auth |
| token | Token cardinality/type gate | 1 | 1 | secret token refusal |
| redirects | A native handler's redirects turned off | 1 | 1 | injected native handler never follows redirects |
| decoding | A native handler's gzip/deflate decoding turned on | 1 | 1 | injected native handler decodes gzip and deflate |
| control | Comment only | 0 | 0 | 278 checks passed |

Final matrix commands (run from repository root; the same block was executed
with `pwsh` and then with `powershell` in place of `pwsh`):

```powershell
$test = 'deploy\azure-container-apps\ha\s8-github-capture.test.ps1'
& pwsh -NoProfile -File $test
if ($LASTEXITCODE -ne 0) { throw 'Baseline failed' }
$mutants = @('status','runId','runAttempt','jobId','jobRun','jobAttempt',
    'locationCount','https','userinfo','duplicate','ordinal','total','overflow',
    'pages','declared','streamed','deadline','auth','token','redirects','decoding','control')
foreach ($m in $mutants) {
    $output = & pwsh -NoProfile -File $test -Mutation $m 2>&1
    $code = $LASTEXITCODE
    '{0}: exit={1}; {2}' -f $m,$code,($output -join ' ')
    $control = [string]::Equals($m, 'control', [StringComparison]::Ordinal)
    if (($control -and $code -ne 0) -or (-not $control -and $code -eq 0)) {
        throw "Unexpected mutation outcome: $m"
    }
}
```

No required offline check was unavailable. Live capture, evidence-store
publication, W2 assembly and harness integration were intentionally not run:
they are prohibited or assigned to later packets.

### Integration (CI child, 2026-12-04)

Two review changes, then the whole matrix again on the same two shells:
- `Find-VLiteS8GitHubJob` kept its job-name matches in `$matches`, which is
  PowerShell's automatic `$Matches`: any `-match` in that function would have
  overwritten it. It is now `$found`, and the `duplicate` and `ordinal` anchors
  follow.
- A native handler's two settings are now set only when they differ. On both
  shells, after one send through an `HttpClientHandler`, setting
  `AllowAutoRedirect` to the value it already had threw. So an injected handler
  failed its second exchange with `{step} request`, against the contract above.
  A new case injects a fresh native handler and runs two exchanges that stop at
  the token step, so nothing is sent. After each, redirects are off and
  gzip/deflate decoding is on. Mutants `redirects` and `decoding` each drop one
  setting.

Results: 278 checks on both shells. That is the new case's 7, plus 2 in the
token scan for its two refusals. All 21 mutants are killed on each shell, and
the comment-only control survives with 278. The suite runs on both shells in
the `ha-powershell` CI job.
