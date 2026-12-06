# DD-009 S8 evidence export

The exporter copies the whole run evidence container to a private local directory before cleanup deletes it
(rehearsal ruling 4, 2026-12-05). `s8-evidence-export.ps1` holds it, and `s8-evidence-export.test.ps1` tests
it offline.

## Source and integration status

The worker pool built the module (`ef8156673c7de1caeb82e5d0dea4b1cab6af3edd`), the suite
(`31934c9a4b37ad52f1b1c2868ee26d14b94930b0`) and a first version of this document
(`4ad9b62129772d7290f8c57f864e1e785360a55c`) as independent tasks from the CI child's brief. The CI child
integrated them, reconciled the module with the suite (section "Reconciliation", below), and measured the
results here.

The exporter is wired. The rehearsal (`s8-rehearsal.ps1`) and `-Mode Cleanup` call it once cleanup requires an
export (`Test-VLiteS8EvidenceExportRequired`, `s8-cleanup.ps1`: the run actor's grant on s8-evidence read back), with
the run's evidence target and the next free `export-<k>` in the run's private evidence directory (ruling 11: one folder
per run ID, outside every checkout). Cleanup (S3's `Invoke-VLiteS8Cleanup`) takes the exporter's own result, never an
operator's or a caller's assertions, and checks it in full: the canonical manifest and its target, every listed blob's
length and hash, and no unlisted file. A refusal or a partial directory is never export evidence, and never authorizes
cleanup. The harness loads the module, so it is in W1a's closure.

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
refuse `name`. The implementation also refuses:

- a segment that ends in a dot;
- a Windows reserved device name, with or without extensions: `CON`, `PRN`, `AUX`, `NUL`, `COM1` to `COM9` and
  `LPT1` to `LPT9`, in any case (Win32 "Naming Files, Paths, and Namespaces"; its superscript-digit forms cannot
  match the segment grammar);
- two names whose local paths differ only in case, compared ordinally ignoring case, never by the current
  culture;
- a name that is a file and also a directory of another name, such as `s8/a` and `s8/a/b`.

The export directory is on Windows, where those paths cannot coexist, and the evidence store never writes such
names, so the exporter refuses the whole export before anything is written rather than export part of it.
Full destination paths are at most 240 characters. Safe uppercase names keep their exact case in blob URLs.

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
Every listed size is checked, for the whole listing, before any download or
write, as every name is; each download's actual bytes are checked again.
The whole export is capped too (pre-go lane 2): listed sizes totalling over
1 GiB refuse `total` before any download or write. Without the cap, 10000
blobs of 64 MiB would be 625 GiB; a rehearsal's evidence is a few MiB. A capped
export leaves cleanup refused at `export-missing`, which has no override, so
the run stays up: the refusal's message tells the operator to review the
listing for objects the run did not write, then rerun `-Mode Cleanup` once a
reviewed change admits the export.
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
preserves only its closed rule set (of which `total` alone carries a fixed
sentence: the operator's next step) and numeric list HTTP statuses, maps blob
read failures to `download`, filesystem failures to `output`/`write`, and
unexpected failures to `export`. It never copies arbitrary exception text,
tokens, response bodies or response-header values into public errors.
Injected senders remain responsible for not emitting their own secret output.

## Reconciliation

The module and the suite were built independently and disagreed. The CI child resolved each disagreement:

- **Case-colliding names.** The suite's happy fixture held `A-outside.json` and `a-outside.json`, which the
  module refuses (`name`). The rule stays (section "Whole-container listing and local names"). The happy fixture
  keeps `A-outside.json` alone; its golden manifest SHA-256 is recomputed by the same independent Python method,
  which reproduces the earlier golden with the colliding name added back. The colliding pair became a refusal
  case, beside four more: a directory spelled in two cases, a file that is also a directory (in both listing
  orders), and the same with the case differing.
- **Turkish culture.** The ordering case under `tr-TR` named `i`, `I`, `a` and `A`, which collide. It now uses
  non-colliding names that still sort differently by culture. A new case checks that `Ix.json` and `ix.json`
  collide under `tr-TR`, where only an ordinal comparison ignoring case equates `I` and `i`.
- **Device names and trailing dots.** The module refused them, but no case tested them. Ten names now refuse,
  and seven lookalikes (`CONSOLE.json`, `COM0`, `COM10`, `LPT0`, `nul-x`, `auxiliary.txt`, `x.y`) are exported.
- **Listed sizes.** The suite expects every listed size checked before any write, but the module checked each
  size only before that blob's download, and the case passed only because its oversized blob sorted first. The
  module now checks the whole listing first, and the case's valid blob sorts first, so a per-download check alone
  fails it.
- **The live responders.** The responders are closures (`GetNewClosure`). They called `$httpReply`, which only
  the fake exchange set at run time, so every responder threw. The live success case failed, and the redirect and
  live-list refusal cases passed only as `send` refusals. The suite now binds `$httpReply` and `$toBytes` before
  any responder is made.
- **Scratch.** The suite wrote its scratch directories into the checkout's root. They now go to the temporary
  directory, like every other S8 suite's, without a trailing separator, which would escape the quote that
  `Run-Copy` puts around the path.

## Measured offline checks (2026-12-05)

| Check | pwsh 7.6 | Windows PowerShell 5.1 |
| --- | --- | --- |
| `s8-evidence-export.test.ps1` | 31127 checks passed | 31127 checks passed |
| `-RedFirst`, against the API stub | 10 checks; the stub fails the happy path's counts | the same |
| `-Mutants` | EX01-EX14 killed, the control EX00 survives (2879 s); with the 1 GiB total cap, EX15 and EX16 killed and EX00 surviving (457 s) | EX01-EX14 killed, the control EX00 survives (4298 s); with the cap, EX15 and EX16 killed and EX00 surviving (803 s) |
| `s8-ordinal.test.ps1` | 57 checks; `s8-evidence-export.ps1` has violations=0 | the same |

Each mutant runs the whole suite on a changed copy of the module, and counts as killed only when an assertion
fails, never on a parse or infrastructure error. The comment-only control must survive.

| ID | Change |
| --- | --- |
| EX00 | Comment-only control (survives) |
| EX01 | Drop the exported blob count |
| EX02 | Drop the exported byte count |
| EX03 | Omit the `other` class count |
| EX04 | Return an unrelated manifest digest |
| EX05 | Allow 101 list pages |
| EX06 | Allow 10001 blobs |
| EX07 | Allow a 4 MiB + 1 list body |
| EX08 | Allow a 241-character destination |
| EX09 | Count requests as fixed |
| EX10 | Append a newline to the manifest |
| EX11 | Compare local paths case-sensitively |
| EX12 | Compare local paths by the current culture, ignoring case |
| EX13 | Check each listed size only at its download |
| EX14 | Drop the file/directory collision |
| EX15 | Allow 1 GiB and one byte |
| EX16 | Drop the total cap |

There is no device-name mutant: without that refusal the export could open `CON`, the console, and its readback
could wait for console input. CI runs the suite on both shells (`ci.yml`, `ha-powershell`).
