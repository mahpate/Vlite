# DD009 S8 private evidence directory

Coordinator ruling 11 requires rehearsal evidence outside every checkout, in one private folder per run ID.
The folder belongs to the current Windows user and has no inherited access rules.
Coordinator ruling 7 requires the phase 2 result to be written create-only there and its SHA-256 printed.
This module provides the directory and byte-file primitives. It does not run phase 2 or change other harness files.

## API

Dot-source deploy\azure-container-apps\ha\s8-evidence-dir.ps1. Loading it produces no output.
Both scripts require PowerShell 5.1 or newer. The supported execution environment is Windows.
Every function, including the two validation helpers, throws s8_evidence_dir_refused: os on another OS.
String equality is ordinal. Grammar checks use explicit ASCII ranges and exact end-of-input anchors.

New-VLiteS8EvidenceRoot -Parent <path> -Name <name> creates the private root once and returns its full path.
Ruling 11 makes the root itself a private directory: only its owner can add entries to it.
The name follows the file-name rules below. The parent passes the same path, link, and checkout checks as a root.
The new root gets the same owner-only ACL as a run folder, created exclusively and verified the same way.

New-VLiteS8EvidenceDirectory -Root <path> -RunId <run ID> returns the new folder's full path.
The run ID is exactly 12 lowercase hexadecimal characters. Root must already exist.
Root is a fully qualified local drive path, not a relative, drive-relative, UNC, device, or network-drive path.
Root and every ancestor are checked for reparse points, then for a .git file or directory.
Root must then pass the ACL predicate below, so no other principal can add an entry to the run folder
before its own ACL is installed. Create the root with New-VLiteS8EvidenceRoot.
The directory is created exclusively, so an existing run folder or file is never adopted.

The new directory's owner is WindowsIdentity.GetCurrent().User.
Its DACL is protected from inheritance and has exactly one explicit access rule for that same SID.
That rule allows FullControl with ContainerInherit and ObjectInherit and None propagation.
The ACL is installed and verified before the path is returned or any evidence bytes are written.
If installation or verification fails, the new empty directory is deleted and the acl refusal is thrown.

Test-VLiteS8EvidenceDirectory -Path <path> returns true only for that exact ACL on a non-reparse directory.
It checks the owner, protection, rule count, SID, rights, inheritance, propagation, and Allow rule type.
A missing path, file, reparse directory, unreadable ACL, or different ACL returns false.
Unlike creation, this predicate checks only the supplied directory, not its ancestry.

Assert-VLiteS8EvidenceFolderAdmitted -Path <path> returns the folder's full path, or refuses. It is for a folder supplied
at admission, which need not have been created here (pre-go lane 1, finding 4), so it checks again what creation checks:
- Path is canonical: exactly GetFullPath's spelling of it, with no trailing separator, so the folder admitted is the
  folder used. A relative or drive-relative path, a forward slash, a `.` or `..` segment, a trailing dot or space and an
  8.3 short name refuse root. So do UNC, device and network-drive paths, and anything that is not an existing directory.
- The folder and every ancestor have no reparse point (link) and no .git file or directory (checkout), so the folder
  is outside every checkout.
- The folder passes the exact ACL predicate above (private).

Assert-VLiteS8EvidenceFileAdmitted -Folder <folder> -Path <path> returns the file's full path, or refuses. It admits the
folder as above. Then Path must be exactly <folder>\<name>, directly in the folder; the folder's spelling may differ
only in letter case. A subfolder, a forward slash or the folder itself refuses outside. The name follows the file-name
rules below (name), which also refuse an alternate data stream such as x.json:s, and no reparse point may be at that
name (link). The file need not exist: a reader and a create-only writer each check that themselves. The callers (the
rehearsal's folder check, and Image's manifest and outputs) are wired separately.

Write-VLiteS8EvidenceFile -Directory <path> -Name <name> -Bytes <byte array> returns a lowercase SHA-256 string.
Names contain 1 to 128 ASCII letters, digits, dots, underscores, or hyphens and cannot start with a dot.
They also cannot end with a dot, which Windows drops, or be a reserved device name with or without an extension:
CON, PRN, AUX, NUL, COM0 to COM9, or LPT0 to LPT9, in any letter case. Windows would open the device,
so a write would vanish while create-only appeared to succeed.
The directory must pass the exact ACL predicate. FileMode.CreateNew prevents replacement of existing bytes.
The stream is written, durably flushed with Flush(true), and disposed before the hash is returned.
The caller should print the returned hash when recording the phase 2 result, for example with Write-Host.
The hash covers the supplied bytes, without text conversion or newline insertion.

Read-VLiteS8EvidenceFile -Directory <path> -Name <name> returns a byte array, including an empty byte array.
It applies the same name and directory checks and refuses an absent file.
The caller must select a trusted parent for the root and avoid concurrent changes to its ancestors.
These primitives do not lock ancestry against other processes or treat the owner as an adversary.
Unexpected operating-system I/O errors propagate rather than returning a success-shaped result.

## Refusal rules

Every rule refusal has exactly the message s8_evidence_dir_refused: <rule>, without echoing input.
The OS check precedes all other checks.
Creation checks run, root, link, checkout, private, and exists in that order. ACL failure uses acl.
Root creation checks name, root, link, checkout, and exists, then acl.
Writing checks name, directory, and exists. Reading checks name, directory, and absent.
For writes, exists also covers a directory occupying the requested file name.
Folder admission checks root (its canonical spelling first), link, checkout, and private, in that order.
File admission checks the folder's rules, then outside, name, and link.

## Verification

Run deploy\azure-container-apps\ha\s8-evidence-dir.test.ps1 with either shell.
Add -Mutants to run the mutation campaign and its controls in fresh instances of that same shell.
Scratch roots are unique folders beneath IO.Path.GetTempPath(), with its trailing separator trimmed.
The suite removes its scratch folders, including the junction, after execution.
Counts refer to named checks; many checks contain several independent assertions.

Results on Windows, recorded on December 5, 2026, after the ordinal guard's fixes and the private root, and then with
admission (L1-F4, below):

| Shell | Normal suite | With -Mutants | Mutants killed | D00 | Red-first |
| --- | --- | --- | --- | --- | --- |
| pwsh 7.6.10 | 95 passed | 130 passed | 32 of 32 | Survived | Both stubs failed as required |
| powershell.exe 5.1 | 95 passed | 130 passed | 32 of 32 | Survived | Both stubs failed as required |

Before admission, the normal suite passed 85 checks, and 109 with 22 mutants.
The final mutation runs printed s8-evidence-dir: 130 checks passed and exited zero on both shells.
The pool's first version passed 50 and 69 checks with 17 mutants. The guard (s8-ordinal.test.ps1) then refused six
enum comparisons, which now compare as integers, and the root's privacy, device names and trailing dots were added.
The suite checks every refusal rule, rule precedence, exact ACL creation, and independent ACL inspection.
It checks that an ordinary root and a root with an added Everyone rule are not private, and that the root's name,
parent, existence and ACL failure refuse as the run folder's do.
It checks fifteen reserved or dot-ending names against both file operations, and seven near misses that stay legal.
It tests a junction both as Root and as an ancestor, plus .git directories and .git files in both positions.
Real ACL tampering adds Everyone, re-enables inheritance, and adds a second principal, the LocalSystem SID.
Each makes the predicate false and both file operations refuse directory.
Additional isolated ACL fixtures test individual fields without removing this process's cleanup rights.
The ACL update helper persists only modified sections, avoiding a request to write the system audit ACL.
An injected Set-Acl failure proves that creation refuses acl and deletes the new directory.
The file checks verify the first bytes survive a second write, empty-byte reads, and the 128-character name limit.
The returned digest equals Get-FileHash's SHA-256, converted to lowercase.
Durable flushing is checked against the source; the suite does not simulate power loss.

The mutants are in-file text replacements applied to copies of the module, never to the original.
Each anchor must occur exactly once in the module.
Each mutant must exit nonzero and reach the suite's checks-failed result, not merely fail to parse.

| ID | Changed behavior | pwsh 7 | Windows PowerShell 5.1 |
| --- | --- | --- | --- |
| M01 | Admit uppercase run IDs | Killed | Killed |
| M02 | Remove the absolute local root prefix check | Killed | Killed |
| M03 | Report checkout instead of link | Killed | Killed |
| M04 | Report root instead of checkout | Killed | Killed |
| M05 | Leave the new ACL unprotected | Killed | Killed |
| M06 | Admit more than one ACL rule | Killed | Killed |
| M07 | Skip the ACL protection check | Killed | Killed |
| M08 | Admit a leading dot in file names | Killed | Killed |
| M09 | Use Create instead of CreateNew | Killed | Killed |
| M10 | Report exists instead of absent | Killed | Killed |
| M11 | Return an uppercase digest | Killed | Killed |
| M12 | Skip the FullControl check | Killed | Killed |
| M13 | Skip the inheritance-flags check | Killed | Killed |
| M14 | Skip the propagation check | Killed | Killed |
| M15 | Skip the Allow check | Killed | Killed |
| M16 | Skip the owner check | Killed | Killed |
| M17 | Replace durable flush with nondurable flush | Killed | Killed |
| M18 | Skip the private-root check | Killed | Killed |
| M19 | Never match a reserved device name | Killed | Killed |
| M20 | Admit a trailing dot | Killed | Killed |
| M21 | Match reserved device names with case | Killed | Killed |
| M22 | Skip the root's name check | Killed | Killed |
| M23 | Admission skips the path, link and checkout checks | Killed | Killed |
| M24 | Admission skips the canonical-spelling check | Killed | Killed |
| M25 | Admission skips the ACL predicate | Killed | Killed |
| M26 | File admission admits a path outside the folder | Killed | Killed |
| M27 | File admission compares the folder with case | Killed | Killed |
| M28 | File admission admits a path in a subfolder | Killed | Killed |
| M29 | File admission skips the name rules | Killed | Killed |
| M30 | File admission admits a reparse point at the name | Killed | Killed |
| M31 | File admission skips the folder's admission | Killed | Killed |
| M32 | Check only the folder itself, not its ancestors, for links and .git (creation and admission) | Killed | Killed |

D00 adds only a comment; it runs the same normal suite and must exit zero.
The red-first copy is a stub that skips installing the ACL. It must fail the normal suite on both shells.
The positive directory checks independently inspect the actual ACL, rather than trusting only the predicate.
No non-Windows runtime was available for an actual cross-OS execution; the OS refusal branch is included in the suite.

## Admission (L1-F4)

Pre-go lane 1, finding 4 (report `58f8d5a7`): the reviewer's private folder fixture had a `.git` marker on an ancestor,
and the rehearsal admitted it (`Assert-VLiteS8RehearsalFolder`), while creation refuses the same path as `checkout`.
Creation checks ancestry, but a folder supplied at admission need not have gone through creation, and the rehearsal's
check is the ACL predicate of the folder alone. `Assert-VLiteS8EvidenceFolderAdmitted` and
`Assert-VLiteS8EvidenceFileAdmitted` (API above) are the admission predicates. The CI child wires the callers. Their
trust assumption is creation's: a trusted parent, and no concurrent change to the ancestry.

**Tests.** Ten checks. Each fixture that the pre-change predicate admits (`Test-VLiteS8EvidenceDirectory`) is first shown
admitted by it.
- **Pass:** a created run folder, the private root, and files directly in a run folder, existing or not, named with
  the folder in another letter case.
- **root:**
  - an empty, relative, drive-relative or rooted path;
  - a UNC path, or one with a device prefix;
  - a run folder spelled with a trailing separator, a forward slash, a `\.` or `..` segment, a trailing dot or a
    trailing space;
  - an absent path, a file, and a non-canonical folder given to file admission.
- **link:** a private folder created through its real path and named through a junction to its root, the junction
  itself, and a file in that folder.
- **checkout:** a private folder that a later `.git` puts in a checkout, as a directory or a file on an ancestor, or
  as a directory in the folder itself. Folder and file admission refuse it.
- **private:** an ordinary folder, and a run folder with an added Everyone rule.
- **outside:** an empty or relative path, the folder itself with or without a separator, a subfolder's file, a
  forward slash, a sibling whose name extends the folder's, and files in the root or the scratch folder.
- **name:** `.hidden`, `a b`, `NUL`, `com1.json`, a trailing dot, an alternate data stream `x.json:stream` and a
  129-character name.
- **link (at the name):** a junction at the file's name.

**Red.** Admission is new, so its red is a stub. With `-Mutants`, the suite also runs a copy whose folder admission is
the pre-change rehearsal check, the ACL predicate alone. It must fail the normal suite, and on both shells it fails:
- the non-canonical spellings;
- the junction;
- the three later `.git` markers.

Run against the pre-change module, the ten new checks fail for want of the functions, while each pre-change predicate
assertion inside them passes.

**Mutants M23-M32** (table above). The checks that kill each, on pwsh:

| Id | Killed by |
| --- | --- |
| M23 | the non-canonical and non-local paths (a UNC path then refuses private), the junction, and the three later .git markers |
| M24 | the non-canonical spellings |
| M25 | the folders without the owner-only ACL |
| M26 | the files not directly in the folder |
| M27 | the file named with the folder in upper case |
| M28 | the files not directly in the folder (a subfolder's file then refuses name) |
| M29 | the names evidence files cannot have |
| M30 | the junction at the file's name |
| M31 | the non-canonical paths, the junction, the three later .git markers and the folders without the ACL, through file admission |
| M32 | creation's ancestor .git and junction checks, and admission's junction and ancestor .git markers |

M03's anchor is now Resolve-VLiteS8EvidenceParent's link refusal with its indentation, since file admission has a
link refusal of its own and the bare text is no longer unique.
