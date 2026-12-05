# DD-009 S8 evidence export: contract and validation blockers

## Source and integration status

Inspected the exact prerequisite module at
`ef8156673c7de1caeb82e5d0dea4b1cab6af3edd` and suite at
`31934c9a4b37ad52f1b1c2868ee26d14b94930b0`, including their complete source,
not their task summaries. **Neither new file is present in this checkout.**
The contract below describes that inspected module, not a verified merged release.
Validation and integration are incomplete.

The collecting peer must merge both prerequisite files. The collecting CI peer
must then load and invoke the exporter before `Remove-VLiteS8Run`, update CI
module/test lists and producer policy, and pass the run's evidence target and a
private evidence directory outside every checkout. These changes belong to
other owners; this task changes only this document.

Cleanup deletes the evidence container and storage account. Only a successful,
verified export may supply `evidenceExported = true` and the returned
`evidenceManifestSha256` (64 lowercase hex) to cleanup. A refusal or partial
directory is not export evidence and must not authorize cleanup.

## API and sender seams

```powershell
Export-VLiteS8Evidence -Target $Target -OutputRoot $Directory `
    [-Send $Send] [-LogSend $LogSend] [-ListSend $ListSend]

New-VLiteS8EvidenceListSender -Target $Target `
    [-TimeoutSeconds 60] [-TokenRunner $TokenRunner] `
    [-Exchange $Exchange] [-Clock $Clock] `
    [-BodyDeadlineMilliseconds 60000]
```

All three export senders have signature `(method, url, body, headers)` and return
one dictionary `{StatusCode = <int>; Headers = <map>; Body = <byte[]>}`.
`Send` downloads ordinary blobs; `LogSend` downloads exact `text/plain` blobs.
Inject all three for an entirely offline export; omitted senders use live
transport. The list factory exposes `TokenRunner(arguments)`,
`Exchange(HttpRequestMessage, timeoutSeconds)` and `Clock()` seams.
Timeout range is 5-300 seconds; body-deadline range is 1-300000 milliseconds.

The list transport obtains an Entra bearer token through
`Get-VLiteS8EvidenceTokenArguments`: resource `https://storage.azure.com/`,
pinned S8 subscription `82506e98-9fdb-41f5-ab67-031005041a26`, never the CLI
default. Tokens must be 16-16384 characters matching the RFC 6750 b64token
grammar and are refreshed after more than four minutes. Method, URL, body and
headers are validated before token acquisition. There is no Shared Key or SAS.

Target validation reuses `Assert-VLiteS8EvidenceTarget`: exactly three
case-exact keys `account`, `container`, `prefix`, with the store's account,
container and prefix grammars. The campaign target is
`@{account = 'vhas8<runId>'; container = 's8-evidence'; prefix = 's8/'}`.
The validator does not itself enforce those campaign-specific values.
The exporter copies the target; `prefix` is manifest metadata, not a list
filter or a prefix to prepend to downloaded container-relative names.

`OutputRoot` must already be a directory. Its ancestors must pass
`Assert-VLiteS8NoLink` (no reparse points). Its child `s8-evidence-export` must
not exist, even as an empty directory or file. The exporter creates that child;
blobs go under `blobs\`, and the manifest is `manifest.json`. Privacy and
outside-checkout placement are caller requirements, not enforced by this API.

## Whole-container listing and local names

Each listing starts with exactly:

```text
GET https://<account>.blob.core.windows.net/<container>?restype=container&comp=list&maxresults=1000
```

Later pages append only `&marker=<Uri.EscapeDataString(marker)>`. No prefix,
delimiter, extra query, SAS, fragment, alternate host or redirect is allowed.
The caller supplies only `x-ms-version: 2023-11-03`; the live sender adds bearer
authorization. GET bodies must be null. The live handler disables redirects;
non-200 list responses refuse as `http <status>`.

Responses are capped at 4 MiB, including declared and streamed lengths.
The default request timeout and separate body deadline are both 60 seconds.
XML uses `XmlReader` with `DtdProcessing = Prohibit`, `XmlResolver = $null`
and a 4 MiB character bound; the resulting document also has a null resolver.
The parser requires one `EnumerationResults/Blobs` and one `NextMarker`.
Each `Blob` must contain one scalar `Name` and
`Properties/{Content-Length,Content-Type,Etag,BlobType}`. A `BlobPrefix`,
malformed XML, invalid nonnegative integer length or non-`BlockBlob` refuses.

Each complete listing permits at most 100 pages and 10000 blobs. Duplicate
ordinal names refuse `listing changed`; repeated continuation markers or
markers over 8192 characters refuse `pages`. An empty terminal page is valid.
The list sender additionally requires canonical marker escaping, bounded to
32768 encoded characters.

All names from every first-list page are validated before any download or
blob/manifest write (the export directory already exists). Slash-separated
segments must match `\A[A-Za-z0-9._-]{1,255}\z`. Empty segments, `.` and `..`,
backslashes, colons, spaces, percent escapes and leading slashes therefore
refuse `name`. The implementation also rejects trailing dots, Windows device
names (including extensions), case-insensitive local path collisions and
file/directory prefix collisions. Full destination paths are at most 240
characters. Safe uppercase names retain their exact case in blob URLs.

Classification uses these case-exact grammars; class does not filter export:

| Class | Container-relative name |
| --- | --- |
| content | `s8/objects/<64 lowercase hex>` |
| request | `s8/requests/v1/<step>/<one digit>.json`, step matching `[a-z0-9]+(?:-[a-z0-9]+)*` |
| fixed | Any nonempty suffix of `s8/receipts/v1/` or `s8/control/v1/` |
| other | Every other safe name, including names outside `s8/` |

## Download, consistency and manifest

Downloads use the exact container-relative URL with no query or conditional
header. The module reuses `New-VLiteS8EvidenceState`,
`Get-VLiteS8EvidenceBlob` and `Get-VLiteS8EvidenceLimits`. Safe lowercase
default GETs reuse `Invoke-VLiteS8EvidenceSend`; the export transport supports
uppercase names without changing their identity and shares the store's
bounded response reader. Default download timeout/body deadline are 60 seconds.

The byte cap is 16 MiB, or 64 MiB for exact `text/plain` through the log path.
Listed size is checked before that blob's download; actual bytes are checked
again. Listed sizes are not separately prevalidated for the entire container.
Every GET must resolve to a 200/present blob with the listed byte length,
Content-Type and strong ETag. Listing ETags are unquoted; the parser adds
quotes and validates the store pattern `\A"[\x21-\x7e]{1,126}"\z`, rejecting
embedded quotes. GET comparisons include those quotes and are ordinal.
Every blob receives a raw SHA-256; a `content` blob's hash must also equal its
name's hex suffix. Unknown classes are preserved rather than refused.

Each file is written with `FileMode.CreateNew`, exclusive sharing, flushed to
disk and read back for byte equality. Parent paths are checked for links.
Nothing is overwritten. Refusals leave any already-created directory/files
in place; rerunning against that output root refuses rather than resuming.

A second complete, independently bounded listing must match the first
ordinal name set, byte lengths and quoted ETags, regardless of page order.
Mismatch refuses `listing changed` before sealing a manifest. Content-Type is
checked against the first listing during GET, not compared between listings.
Relisting is a consistency check, not an atomic container snapshot.

The timestamp-free manifest has schema `vlite.s8-evidence-export/1`, members
`schema`, `account`, `container`, `prefix`, `blobs` and `counts`. Blobs are
ordinally sorted by name, with exact members
`{name,class,byte_length,content_type,etag,sha256}`. Counts are exactly:

```text
{blobs,bytes,classes:{content,fixed,request,other}}
```

Serialization uses `ConvertTo-VLiteS8C4Canonical` and strict BOM-free UTF-8,
with no timestamp or added newline. `manifest.json` is create-only and
byte-checked on readback. Its readback bytes supply the returned SHA-256.
The ordered result is
`{manifestPath,manifestSha256,blobs,bytes,classes:{content,fixed,request,other}}`.
An empty container still gets two listings and a manifest with zero counts.

Public errors are sanitized `s8_evidence_export_refused: <rule>`. The module
preserves only its closed rule set and numeric list HTTP statuses, maps blob
read failures to `download`, filesystem failures to `output`/`write`, and
unexpected failures to `export`. It never copies arbitrary exception text,
tokens, response bodies or response-header values into public errors.
Injected senders remain responsible for not emitting their own secret output.

## Measured offline checks (2026-12-05)

Normal, `-Mutants` and `-RedFirst` invocations of the exporter suite were
attempted on both installed shells. All stopped before script execution:
the suite file is absent. PowerShell 7 reported the argument was not
recognized as a script file (exit 64); Windows PowerShell reported the
`-File` argument does not exist (exit -196608). These are infrastructure
blockers, **not red-first evidence or mutant kills**. The prerequisite summary
claims red-first success, but no independently verifiable run artifact was
available here. Reproduction with a stub copy was not performed: neither new
file is merged, and this task owns no scratch-copy paths.

| Check | pwsh 7.6.10 | Windows PowerShell 5.1.26100.9711 |
| --- | --- | --- |
| Export suite, normal | Unavailable: missing suite; no checks executed | Unavailable: missing suite; no checks executed |
| Export suite, `-Mutants` | Unavailable: missing suite | Unavailable: missing suite |
| Export suite, `-RedFirst` | Unavailable: missing suite | Unavailable: missing suite |
| `s8-ordinal.test.ps1` | 51 passed; scanned modules have 0 violations | 51 passed; scanned modules have 0 violations |
| `s8-evidence-store.test.ps1` | 483 passed | 483 passed |
| `s8-c4-evidence.test.ps1` | 538 passed | 538 passed |

The ordinal result does **not** cover the absent exporter. No Azure requests,
CI changes, module/suite edits, commits or pushes were made.

The inspected suite also conflicts with the inspected module: its happy
fixture includes both `A-outside.json` and `a-outside.json`. Loading the exact
module source in memory and calling `Assert-VLiteS8EvidenceExportNames` with
that pair produced exactly `s8_evidence_export_refused: name` on both shells,
without writing files. Thus that happy fixture cannot pass this module's
portable local-path collision rule. **Export-suite and export-module owners
must reconcile this contract**, and the collecting peer must rerun normal,
red-first, mutants and the exporter-inclusive ordinal guard after merging.

The suite's mutant inventory is below. Outcomes are unavailable on both
shells; the comment-only control is intended to survive, not measured here.

| ID | Change | pwsh 7 | Windows PowerShell 5.1 |
| --- | --- | --- | --- |
| EX00 | Comment-only surviving control | Unavailable | Unavailable |
| EX01 | Drop exported blob count | Unavailable | Unavailable |
| EX02 | Drop exported byte count | Unavailable | Unavailable |
| EX03 | Omit other class count | Unavailable | Unavailable |
| EX04 | Return unrelated manifest digest | Unavailable | Unavailable |
| EX05 | Permit 101 list pages | Unavailable | Unavailable |
| EX06 | Permit 10001 blobs | Unavailable | Unavailable |
| EX07 | Permit 4 MiB + 1 list body | Unavailable | Unavailable |
| EX08 | Permit 241-character destination | Unavailable | Unavailable |
| EX09 | Misclassify requests as fixed | Unavailable | Unavailable |
| EX10 | Append noncanonical manifest newline | Unavailable | Unavailable |
