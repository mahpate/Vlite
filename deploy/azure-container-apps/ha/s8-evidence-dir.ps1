#Requires -Version 5.1

function Assert-VLiteS8EvidenceWindows {
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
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
}

function New-VLiteS8EvidenceDirectory {
    param([string]$Root, [string]$RunId)
    Assert-VLiteS8EvidenceWindows
    if (-not [regex]::IsMatch($RunId, '\A[0-9a-f]{12}\z',
            [Text.RegularExpressions.RegexOptions]::CultureInvariant)) {
        throw 's8_evidence_dir_refused: run'
    }
    try {
        if (-not [regex]::IsMatch($Root, '\A[A-Za-z]:[\\/]',
                [Text.RegularExpressions.RegexOptions]::CultureInvariant)) { throw 'root' }
        $fullRoot = [IO.Path]::GetFullPath($Root)
        if (-not [IO.Directory]::Exists($fullRoot)) { throw 'root' }
        $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($fullRoot))
        if ($drive.DriveType -eq [IO.DriveType]::Network) { throw 'root' }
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
    $path = [IO.Path]::Combine($fullRoot, $RunId)
    if ([IO.File]::Exists($path) -or [IO.Directory]::Exists($path)) {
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
    $errorCode = [VLiteS8Evidence.NativeDirectory]::CreateExclusive($path)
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
        Set-Acl -LiteralPath $path -AclObject $acl -ErrorAction Stop
        if (-not (Test-VLiteS8EvidenceDirectory -Path $path)) { throw 'acl' }
    } catch {
        try { [IO.Directory]::Delete($path, $false) }
        finally { throw 's8_evidence_dir_refused: acl' }
    }
    return $path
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
            $rule.FileSystemRights -eq [Security.AccessControl.FileSystemRights]::FullControl -and
            $rule.InheritanceFlags -eq $inherit -and
            $rule.PropagationFlags -eq [Security.AccessControl.PropagationFlags]::None -and
            $rule.AccessControlType -eq [Security.AccessControl.AccessControlType]::Allow)
    } catch { return $false }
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
