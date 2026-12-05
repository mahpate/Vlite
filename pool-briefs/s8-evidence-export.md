# Pool brief: the S8 evidence exporter (rehearsal ruling 4)

Repository `mahpate/Vlite`. The plan's base is this branch's head: `b22f9379` plus this brief.
Code lives in `deploy/azure-container-apps/ha` (PowerShell). Every S8 module and suite runs on pwsh 7
and on Windows PowerShell 5.1. Nothing here contacts Azure: the suites are offline, with fake senders.

## Why

Cleanup (`Remove-VLiteS8Run` in `qualify-disposable-writer.ps1`) refuses without the preconditions
`evidenceExported` (true) and `evidenceManifestSha256` (64 lowercase hex). It then deletes the `s8-evidence`
container and the storage account. So the evidence must be captured first. Coordinator ruling 4 (2026-12-05):
the exporter is a new file with its own suite, and the rehearsal mode calls it before cleanup. The caller (the
CI child's R2) passes the run's evidence target and a private evidence directory outside every checkout.

## Exclusive write scope: these three new files, and nothing else

1. `deploy/azure-container-apps/ha/s8-evidence-export.ps1`
2. `deploy/azure-container-apps/ha/s8-evidence-export.test.ps1`
3. `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-evidence-export.md`

Do not edit any other file, `pool-briefs/` included: not QDW, `s8-evidence-store.ps1`, `ci.yml`, W1a, the
readiness doc or any suite. The CI child wires the module, the CI lists and the producer policy afterwards.
If a change elsewhere seems necessary, say so in your final message instead.

## Read first

- `s8-evidence-store.ps1`, the whole file. Reuse its target check (`Assert-VLiteS8EvidenceTarget`), its token
  arguments (`Get-VLiteS8EvidenceTokenArguments`: the pinned S8 subscription, never the CLI default), its limits
  (`Get-VLiteS8EvidenceLimits`), its ETag pattern, its state and blob read (`New-VLiteS8EvidenceState`,
  `Get-VLiteS8EvidenceBlob`), and its sender's hardening (`Invoke-VLiteS8EvidenceSend`,
  `Read-VLiteS8EvidenceResponseBody`). Use the same seams: TokenRunner, Exchange and Clock.
- `s8-evidence-store.test.ps1`: the fake-Send style and the in-file `-Mutants` runner to mirror.
- `s8-ordinal.test.ps1`. It scans every non-test `s8-*.ps1`, so your module must show `violations=0`. Use
  ordinal comparisons only: `[string]::Equals(..., [StringComparison]::Ordinal)`, `-ceq`, `-cmatch`, never `-eq`
  on strings.
- The evidence target is `@{ account = 'vhas8<runId>'; container = 's8-evidence'; prefix = 's8/' }`
  (`qualify-disposable-writer.ps1`, `$script:VLiteS8EvidencePrefix`).

## The function

`Export-VLiteS8Evidence -Target <target> -OutputRoot <dir> [-Send <sb>] [-LogSend <sb>] [-ListSend <sb>]`
returns `[ordered]@{ manifestPath; manifestSha256; blobs; bytes; classes = [ordered]@{ content; fixed;
request; other } }`.

Refusals throw `s8_evidence_export_refused: <rule>` and never echo a token, a body or a response.

1. Check the target. `OutputRoot` must be an existing directory, in which `s8-evidence-export` must not exist yet.
   Create that directory and write only inside it.
2. **List the whole container**, without a prefix filter, through a separate list sender
   (`New-VLiteS8EvidenceListSender`, which the module builds by default):
   - only GET, to exactly
     `https://<account>.blob.core.windows.net/<container>?restype=container&comp=list&maxresults=1000`, plus
     `&marker=<[Uri]::EscapeDataString(marker)>` on later pages;
   - only the headers `x-ms-version: 2023-11-03` and the bearer token;
   - no redirects, a 4 MiB response cap and a body deadline;
   - parse with `XmlReader`, with `DtdProcessing=Prohibit` and `XmlResolver=$null`;
   - read `EnumerationResults/Blobs/Blob`: `Name` and `Properties/{Content-Length, Content-Type, Etag,
     BlobType}`, then `NextMarker`;
   - refuse a `BlobPrefix`, any `BlobType` other than `BlockBlob`, more than 100 pages, or more than 10000
     blobs.

   A listed `Etag` has no quotes, while a GET's `ETag` header has them. Compare them with the quotes added.
3. **Classify** each name:
   - `content`: `s8/objects/<64 lowercase hex>`;
   - `request`: `s8/requests/v1/<step>/<digit>.json`;
   - `fixed`: `s8/receipts/v1/...` or `s8/control/v1/...`;
   - `other`: anything else. It is exported and counted, never refused: the export keeps everything.
4. **Validate every name before writing anything.** Each `/`-segment must match
   `\A[A-Za-z0-9._-]{1,255}\z` and must not be `.` or `..`. The full local path must be at most 240 characters.
   Refuse `name` otherwise.
5. **Download each blob** by its exact URL, with the store's machinery: 16 MiB, or 64 MiB `text/plain` through
   `-Log` (`Get-VLiteS8EvidenceLimits`). Require:
   - a 200;
   - a length equal to the listing's;
   - the same ETag and `Content-Type`;
   - for `content`, a SHA-256 equal to the name's hex.

   Hash every blob. Write it create-only (`FileMode.CreateNew`) under `blobs\`, with `/` as directories.
6. **List again.** Names, lengths and ETags must equal the first listing, or refuse `listing changed`.
7. **Write the manifest**, `vlite.s8-evidence-export/1`. Its members:
   - `schema`, `account`, `container` and `prefix`;
   - `blobs`, sorted ordinally by name, each `{name, class, byte_length, content_type, etag, sha256}`;
   - `counts`.

   It has no timestamp. Write its canonical bytes (`ConvertTo-VLiteS8C4Canonical`, `s8-c4-evidence.ps1`)
   create-only as `manifest.json`, read them back, and return their SHA-256. An empty container is valid.

## Tests

Offline: fake ListSend, Send and LogSend. Cover:
- **The happy path:** multi-page, every class, a golden manifest SHA-256, files byte-equal.
- **Each refusal:** the export directory exists; the target has an extra key; a DTD; a response over the cap;
  101 pages; a `BlobPrefix`; a page blob; a content hash mismatch; ETag, length or type mismatch; unsafe names
  (`..`, an empty segment, a backslash, `:`, a leading `/`, a segment of only `.`); the listing changed; a
  404, 403 or 500.
- **The list sender itself:** it refuses non-GET, an extra query, `sig=` or `sv=` before it fetches the token.
  It refuses a token of the wrong form and never follows a redirect. The token never appears in output.
- **Red first:** the suite fails against a stub module.
- **Mutants:** in-file `-Mutants`, each killed, plus a comment-only control that survives, on both shells.
- **The ordinal guard:** `s8-ordinal.test.ps1` passes on both shells.

## Finish

Make one commit with the trailer `Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>`.
The doc states the API, the rules, the counts on each shell and the mutant table. The final message gives:
- the commit SHA;
- the check counts on both shells;
- the mutants killed on each shell;
- any change you needed outside the scope.
