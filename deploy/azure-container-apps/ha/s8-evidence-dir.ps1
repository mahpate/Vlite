#Requires -Version 5.1

function Assert-VLiteS8EvidenceWindows {
    if ([int][Environment]::OSVersion.Platform -ne [int][PlatformID]::Win32NT) {
        throw 's8_evidence_dir_refused: os'
    }
}

function Assert-VLiteS8EvidenceName {
    param([string]$Name)
    Assert-VLiteS8EvidenceWindows
    if (-not [regex]::IsMatch($Name, '\A[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}\z',
            [Text.RegularExpressions.RegexOptions]::CultureInvariant)) {
        throw 's8_evidence_dir_refused: name'
    }
    # Windows drops a trailing dot and opens a reserved device name, with any extension, as the device.
    if ($Name.EndsWith('.', [StringComparison]::Ordinal) -or
        [regex]::IsMatch($Name, '\A(?:CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])(?:\.|\z)',
            [Text.RegularExpressions.RegexOptions]::IgnoreCase -bor
            [Text.RegularExpressions.RegexOptions]::CultureInvariant)) {
        throw 's8_evidence_dir_refused: name'
    }
}

function New-VLiteS8EvidenceRoot {
    param([string]$Parent, [string]$Name)
    Assert-VLiteS8EvidenceName $Name
    $fullParent = Resolve-VLiteS8EvidenceParent $Parent
    return (New-VLiteS8EvidencePrivate ([IO.Path]::Combine($fullParent, $Name)))
}

function New-VLiteS8EvidenceDirectory {
    param([string]$Root, [string]$RunId)
    Assert-VLiteS8EvidenceWindows
    if (-not [regex]::IsMatch($RunId, '\A[0-9a-f]{12}\z',
            [Text.RegularExpressions.RegexOptions]::CultureInvariant)) {
        throw 's8_evidence_dir_refused: run'
    }
    $fullRoot = Resolve-VLiteS8EvidenceParent $Root
    # Only the owner can add entries to a private root, so no one reaches the run folder before its ACL.
    if (-not (Test-VLiteS8EvidenceDirectory -Path $fullRoot)) { throw 's8_evidence_dir_refused: private' }
    return (New-VLiteS8EvidencePrivate ([IO.Path]::Combine($fullRoot, $RunId)))
}

function Resolve-VLiteS8EvidenceParent {
    param([string]$Root)
    try {
        if (-not [regex]::IsMatch($Root, '\A[A-Za-z]:[\\/]',
                [Text.RegularExpressions.RegexOptions]::CultureInvariant)) { throw 'root' }
        $fullRoot = [IO.Path]::GetFullPath($Root)
        if (-not [IO.Directory]::Exists($fullRoot)) { throw 'root' }
        $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($fullRoot))
        if ([int]$drive.DriveType -eq [int][IO.DriveType]::Network) { throw 'root' }
        $ancestors = [Collections.Generic.List[IO.DirectoryInfo]]::new()
        $ancestor = [IO.DirectoryInfo]::new($fullRoot)
        while ($null -ne $ancestor) {
            $ancestors.Add($ancestor)
            $ancestor = $ancestor.Parent
        }
    } catch { throw 's8_evidence_dir_refused: root' }
    foreach ($ancestor in $ancestors) {
        if (($ancestor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw 's8_evidence_dir_refused: link'
        }
    }
    foreach ($ancestor in $ancestors) {
        $git = [IO.Path]::Combine($ancestor.FullName, '.git')
        if ([IO.File]::Exists($git) -or [IO.Directory]::Exists($git)) {
            throw 's8_evidence_dir_refused: checkout'
        }
    }
    return $fullRoot
}

function New-VLiteS8EvidencePrivate {
    param([string]$Path)
    if ([IO.File]::Exists($Path) -or [IO.Directory]::Exists($Path)) {
        throw 's8_evidence_dir_refused: exists'
    }
    # The native create is exclusive, including competing runs and dangling reparse entries.
    if ($null -eq ('VLiteS8Evidence.NativeDirectory' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace VLiteS8Evidence {
    public static class NativeDirectory {
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool CreateDirectoryW(string path, IntPtr securityAttributes);
        public static int CreateExclusive(string path) {
            return CreateDirectoryW(path, IntPtr.Zero) ? 0 : Marshal.GetLastWin32Error();
        }
    }
}
'@ -ErrorAction Stop
    }
    $errorCode = [VLiteS8Evidence.NativeDirectory]::CreateExclusive($Path)
    if ($errorCode -ne 0) {
        if ($errorCode -eq 183 -or $errorCode -eq 80) { throw 's8_evidence_dir_refused: exists' }
        throw 's8_evidence_dir_refused: root'
    }
    try {
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
        $acl = [Security.AccessControl.DirectorySecurity]::new()
        $acl.SetOwner($sid)
        $acl.SetAccessRuleProtection($true, $false)
        $inherit = [Security.AccessControl.InheritanceFlags]::ContainerInherit -bor
            [Security.AccessControl.InheritanceFlags]::ObjectInherit
        $rule = [Security.AccessControl.FileSystemAccessRule]::new($sid,
            [Security.AccessControl.FileSystemRights]::FullControl, $inherit,
            [Security.AccessControl.PropagationFlags]::None, [Security.AccessControl.AccessControlType]::Allow)
        $acl.AddAccessRule($rule)
        Set-Acl -LiteralPath $Path -AclObject $acl -ErrorAction Stop
        if (-not (Test-VLiteS8EvidenceDirectory -Path $Path)) { throw 'acl' }
    } catch {
        try { [IO.Directory]::Delete($Path, $false) }
        finally { throw 's8_evidence_dir_refused: acl' }
    }
    return $Path
}

function Test-VLiteS8EvidenceDirectory {
    param([string]$Path)
    Assert-VLiteS8EvidenceWindows
    try {
        if (-not [IO.Directory]::Exists($Path)) { return $false }
        if (([IO.File]::GetAttributes($Path) -band [IO.FileAttributes]::ReparsePoint) -ne 0) { return $false }
        $acl = Get-Acl -LiteralPath $Path -ErrorAction Stop
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
        if (-not $acl.AreAccessRulesProtected) { return $false }
        if (-not [string]::Equals($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value,
                $sid.Value, [StringComparison]::Ordinal)) { return $false }
        $rules = $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])
        if ($rules.Count -ne 1) { return $false }
        $rule = $rules[0]
        $inherit = [Security.AccessControl.InheritanceFlags]::ContainerInherit -bor
            [Security.AccessControl.InheritanceFlags]::ObjectInherit
        return (-not $rule.IsInherited -and
            [string]::Equals($rule.IdentityReference.Value, $sid.Value, [StringComparison]::Ordinal) -and
            [int]$rule.FileSystemRights -eq [int][Security.AccessControl.FileSystemRights]::FullControl -and
            [int]$rule.InheritanceFlags -eq [int]$inherit -and
            [int]$rule.PropagationFlags -eq [int][Security.AccessControl.PropagationFlags]::None -and
            [int]$rule.AccessControlType -eq [int][Security.AccessControl.AccessControlType]::Allow)
    } catch { return $false }
}

function Assert-VLiteS8EvidenceFolderAdmitted {
    # L1-F4 (ruling 11): a folder supplied at admission need not have been created here, so admission checks again what
    # creation checks: a canonical local path, no reparse point and no .git on it or any ancestor (outside every
    # checkout), and the exact owner-only ACL. Path must already be GetFullPath's own spelling, without a trailing
    # separator, so the folder admitted is the one used.
    param([string]$Path)
    Assert-VLiteS8EvidenceWindows
    try {
        $canonical = -not [string]::IsNullOrEmpty($Path) -and -not $Path.EndsWith('\', [StringComparison]::Ordinal) -and
            -not $Path.EndsWith('/', [StringComparison]::Ordinal) -and
            [string]::Equals($Path, [IO.Path]::GetFullPath($Path), [StringComparison]::Ordinal)
    } catch { $canonical = $false }
    if (-not $canonical) { throw 's8_evidence_dir_refused: root' }
    $full = Resolve-VLiteS8EvidenceParent $Path
    if (-not (Test-VLiteS8EvidenceDirectory -Path $full)) { throw 's8_evidence_dir_refused: private' }
    return $full
}

function Assert-VLiteS8EvidenceFileAdmitted {
    # L1-F4: a file path supplied at admission (a manifest, or an output a mode writes) is an entry directly in an
    # admitted run folder: exactly <folder>\<name>, the folder in any letter case, with an evidence file name, and no
    # reparse point at that name.
    param([string]$Folder, [string]$Path)
    $full = Assert-VLiteS8EvidenceFolderAdmitted -Path $Folder
    $prefix = $full + '\'
    if ([string]::IsNullOrEmpty($Path) -or $Path.Length -le $prefix.Length -or
        -not [string]::Equals($Path.Substring(0, $prefix.Length), $prefix, [StringComparison]::OrdinalIgnoreCase) -or
        $Path.Substring($prefix.Length) -cmatch '[\\/]') {
        throw 's8_evidence_dir_refused: outside'
    }
    $name = $Path.Substring($prefix.Length)
    Assert-VLiteS8EvidenceName -Name $name
    $file = [IO.Path]::Combine($full, $name)
    try { $attributes = [IO.File]::GetAttributes($file) } catch { $attributes = $null }
    if ($null -ne $attributes -and ([int]$attributes -band [int][IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw 's8_evidence_dir_refused: link'
    }
    return $file
}

function Write-VLiteS8EvidenceFile {
    param([string]$Directory, [string]$Name, [byte[]]$Bytes)
    Assert-VLiteS8EvidenceWindows
    Assert-VLiteS8EvidenceName -Name $Name
    if (-not (Test-VLiteS8EvidenceDirectory -Path $Directory)) { throw 's8_evidence_dir_refused: directory' }
    $path = [IO.Path]::Combine($Directory, $Name)
    if ([IO.Directory]::Exists($path)) {
        throw 's8_evidence_dir_refused: exists'
    }
    try {
        $stream = [IO.FileStream]::new($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    } catch [IO.IOException] {
        $code = $_.Exception.HResult -band 0xffff
        if ($code -eq 80 -or $code -eq 183) { throw 's8_evidence_dir_refused: exists' }
        throw
    }
    try {
        $stream.Write($Bytes, 0, $Bytes.Length)
        $stream.Flush($true)
    } finally { $stream.Dispose() }
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($sha.ComputeHash($Bytes)).Replace('-', '').ToLowerInvariant() }
    finally { $sha.Dispose() }
}

function Read-VLiteS8EvidenceFile {
    param([string]$Directory, [string]$Name)
    Assert-VLiteS8EvidenceWindows
    Assert-VLiteS8EvidenceName -Name $Name
    if (-not (Test-VLiteS8EvidenceDirectory -Path $Directory)) { throw 's8_evidence_dir_refused: directory' }
    $path = [IO.Path]::Combine($Directory, $Name)
    if (-not [IO.File]::Exists($path)) { throw 's8_evidence_dir_refused: absent' }
    return ,([IO.File]::ReadAllBytes($path))
}
