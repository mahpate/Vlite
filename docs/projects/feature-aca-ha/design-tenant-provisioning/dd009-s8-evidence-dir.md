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

New-VLiteS8EvidenceDirectory -Root <path> -RunId <run ID> returns the new folder's full path.
The run ID is exactly 12 lowercase hexadecimal characters. Root must already exist.
Root is a fully qualified local drive path, not a relative, drive-relative, UNC, device, or network-drive path.
Root and every ancestor are checked for reparse points, then for a .git file or directory.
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

Write-VLiteS8EvidenceFile -Directory <path> -Name <name> -Bytes <byte array> returns a lowercase SHA-256 string.
Names contain 1 to 128 ASCII letters, digits, dots, underscores, or hyphens and cannot start with a dot.
The directory must pass the exact ACL predicate. FileMode.CreateNew prevents replacement of existing bytes.
The stream is written, durably flushed with Flush(true), and disposed before the hash is returned.
The caller should print the returned hash when recording the phase 2 result, for example with Write-Host.
The hash covers the supplied bytes, without text conversion or newline insertion.

Read-VLiteS8EvidenceFile -Directory <path> -Name <name> returns a byte array, including an empty byte array.
It applies the same name and directory checks and refuses an absent file.
The caller must select a trusted root and avoid concurrent changes to its ancestors or the evidence directory.
These primitives do not lock ancestry against other processes or treat the owner as an adversary.
Unexpected operating-system I/O errors propagate rather than returning a success-shaped result.

## Refusal rules

Every rule refusal has exactly the message s8_evidence_dir_refused: <rule>, without echoing input.
The OS check precedes all other checks.
Creation checks run, root, link, checkout, and exists in that order. ACL failure uses acl.
Writing checks name, directory, and exists. Reading checks name, directory, and absent.
For writes, exists also covers a directory occupying the requested file name.

## Verification

Run deploy\azure-container-apps\ha\s8-evidence-dir.test.ps1 with either shell.
Add -Mutants to run the mutation campaign and its controls in fresh instances of that same shell.
Scratch roots are unique folders beneath IO.Path.GetTempPath(), with its trailing separator trimmed.
The suite removes its scratch folders, including the junction, after execution.
Counts refer to named checks; many checks contain several independent assertions.

Results on Windows, recorded on December 5, 2026:

| Shell | Normal suite | With -Mutants | Mutants killed | D00 | Red-first |
| --- | --- | --- | --- | --- | --- |
| pwsh 7.6.10 | 50 passed | 69 passed | 17 of 17 | Survived | Failed as required |
| powershell.exe 5.1 | 50 passed | 69 passed | 17 of 17 | Survived | Failed as required |

The final mutation runs printed s8-evidence-dir: 69 checks passed and exited zero on both shells.
The suite checks every refusal rule, rule precedence, exact ACL creation, and independent ACL inspection.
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

D00 adds only a comment; it runs the same normal suite and must exit zero.
The red-first copy is a stub that skips installing the ACL. It must fail the normal suite on both shells.
The positive directory checks independently inspect the actual ACL, rather than trusting only the predicate.
No non-Windows runtime was available for an actual cross-OS execution; the OS refusal branch is included in the suite.
