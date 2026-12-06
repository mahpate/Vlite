#Requires -Version 5.1
param([switch]$Mutants, [string]$ModulePath = (Join-Path $PSScriptRoot 's8-evidence-dir.ps1'))

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
Set-StrictMode -Version Latest
$script:Checks = 0
$script:Failures = 0
function Assert($Value, [string]$Message = 'assertion failed') {
    if (-not $Value) { throw $Message }
}
function Equal($Actual, $Expected) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) `
        "Expected '$Expected', got '$Actual'"
}
function Refuses([scriptblock]$Action, [string]$Rule) {
    $message = ''
    try { $null = & $Action } catch { $message = $_.Exception.Message }
    Equal $message "s8_evidence_dir_refused: $Rule"
}
function Check([string]$Label, [scriptblock]$Action) {
    $script:Checks++
    try { & $Action | Out-Null }
    catch {
        $script:Failures++
        Write-Host "FAIL $Label : $($_.Exception.Message)`n$($_.ScriptStackTrace)"
    }
}
. $ModulePath

if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    foreach ($function in 'Assert-VLiteS8EvidenceWindows', 'Assert-VLiteS8EvidenceName',
        'New-VLiteS8EvidenceRoot', 'New-VLiteS8EvidenceDirectory', 'Test-VLiteS8EvidenceDirectory',
        'Assert-VLiteS8EvidenceFolderAdmitted', 'Assert-VLiteS8EvidenceFileAdmitted',
        'Write-VLiteS8EvidenceFile', 'Read-VLiteS8EvidenceFile') {
        Check "OS refusal $function" { Refuses { & $function } 'os' }
    }
    Exit-VLiteS8AzGuard $azGuard
    Write-Host "s8-evidence-dir: $script:Checks checks passed"
    if ($script:Failures -ne 0) { exit 1 }
    exit 0
}

$temp = [IO.Path]::GetTempPath().TrimEnd([char[]]@('\', '/'))
$scratch = Join-Path $temp ('vlite-s8-evidence-' + [Guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($scratch)
# The private root is created by the first checks; a run folder needs one.
$script:Private = $null
$script:RunNumber = 0
function New-Private {
    $script:RunNumber++
    New-VLiteS8EvidenceDirectory -Root $script:Private -RunId $script:RunNumber.ToString('x12')
}
function Assert-OwnerOnly([string]$Directory) {
    $acl = Get-Acl -LiteralPath $Directory
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
    Equal ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value) $sid.Value
    Assert $acl.AreAccessRulesProtected
    $rules = $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])
    Equal $rules.Count 1
    Equal $rules[0].IdentityReference.Value $sid.Value
    Equal ([int]$rules[0].FileSystemRights) ([int][Security.AccessControl.FileSystemRights]::FullControl)
    Equal ([int]$rules[0].InheritanceFlags) 3
    Equal ([int]$rules[0].PropagationFlags) 0
    Equal ([int]$rules[0].AccessControlType) 0
    Assert (-not $rules[0].IsInherited)
}
function Set-TestAcl([string]$Path, [Security.AccessControl.DirectorySecurity]$Acl) {
    # Persist only modified sections, not the SACL that Set-Acl also attempts on an existing ACL.
    $directory = [IO.DirectoryInfo]::new($Path)
    if ($PSVersionTable.PSVersion.Major -ge 7) {
        [IO.FileSystemAclExtensions]::SetAccessControl($directory, $Acl)
    } else { $directory.SetAccessControl($Acl) }
}
function Add-Rule([string]$Path, [string]$Identity) {
    $acl = Get-Acl -LiteralPath $Path
    $sid = [Security.Principal.SecurityIdentifier]::new($Identity)
    $rule = [Security.AccessControl.FileSystemAccessRule]::new($sid,
        [Security.AccessControl.FileSystemRights]::Read, [Security.AccessControl.AccessControlType]::Allow)
    $acl.AddAccessRule($rule)
    Set-TestAcl $Path $acl
}
function Run-Copy([string]$Path) {
    $exe = (Get-Process -Id $PID).Path
    $output = & $exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -ModulePath $Path 2>&1
    $code = $LASTEXITCODE
    return [pscustomobject]@{ Code = $code; Output = ($output -join "`n") }
}

try {
    Check 'dot sourcing is silent' { Equal @(. $ModulePath).Count 0 }
    Check 'new private root and exact independent ACL' {
        $script:Private = New-VLiteS8EvidenceRoot -Parent $scratch -Name 'private'
        Equal $script:Private ([IO.Path]::Combine([IO.Path]::GetFullPath($scratch), 'private'))
        Assert (Test-VLiteS8EvidenceDirectory $script:Private)
        Assert-OwnerOnly $script:Private
        Equal ([IO.Directory]::GetFileSystemEntries($script:Private).Length) 0
    }
    Check 'new full path and exact independent ACL' {
        $directory = New-Private
        Equal $directory ([IO.Path]::Combine([IO.Path]::GetFullPath($script:Private), $script:RunNumber.ToString('x12')))
        Assert (Test-VLiteS8EvidenceDirectory $directory)
        Assert-OwnerOnly $directory
        Equal ([IO.Directory]::GetFileSystemEntries($directory).Length) 0
    }
    Check 'root must be private; private precedes exists' {
        Refuses { New-VLiteS8EvidenceDirectory $scratch '0123456789ab' } 'private'
        Assert (-not [IO.Directory]::Exists((Join-Path $scratch '0123456789ab')))
        [IO.File]::WriteAllText((Join-Path $scratch 'aaaaaaaaaaaa'), 'kept')
        Refuses { New-VLiteS8EvidenceDirectory $scratch 'aaaaaaaaaaaa' } 'private'
    }
    Check 'a tampered root is not private' {
        $root = New-VLiteS8EvidenceRoot $scratch 'tampered-root'
        Add-Rule $root 'S-1-1-0'
        Refuses { New-VLiteS8EvidenceDirectory $root '0123456789ab' } 'private'
        Assert (-not [IO.Directory]::Exists((Join-Path $root '0123456789ab')))
    }
    foreach ($name in '', '.', '..', '.hidden', 'a b', 'a\b', 'NUL', 'com1.json', 'a.') {
        Check "bad root name $name before parent" { Refuses { New-VLiteS8EvidenceRoot 'relative' $name } 'name' }
    }
    Check 'root name is checked with a valid parent' {
        Refuses { New-VLiteS8EvidenceRoot $scratch '.hidden' } 'name'
        Assert (-not [IO.Directory]::Exists((Join-Path $scratch '.hidden')))
    }
    foreach ($parent in '', 'relative', 'C:relative', '\\localhost\c$\temp', (Join-Path $scratch 'absent')) {
        Check "bad root parent $parent" { Refuses { New-VLiteS8EvidenceRoot $parent 'evidence' } 'root' }
    }
    Check 'existing root' {
        Refuses { New-VLiteS8EvidenceRoot $scratch 'private' } 'exists'
        [IO.File]::WriteAllText((Join-Path $scratch 'root-file-name'), 'kept')
        Refuses { New-VLiteS8EvidenceRoot $scratch 'root-file-name' } 'exists'
    }
    foreach ($run in '', 'abc', '0123456789ab0', '0123456789aB', "0123456789ab`n", ('0123456789ab' + [char]0x200b)) {
        Check "bad run $run" { Refuses { New-VLiteS8EvidenceDirectory -Root 'relative' -RunId $run } 'run' }
    }
    foreach ($root in '', '.', 'relative', '\rooted', 'C:relative', '\\localhost\c$\temp',
        '\\?\C:\temp', (Join-Path $scratch 'absent')) {
        Check "bad root $root" { Refuses { New-VLiteS8EvidenceDirectory $root '0123456789ab' } 'root' }
    }
    Check 'root is a file' {
        $file = Join-Path $scratch 'root-file'
        [IO.File]::WriteAllText($file, '')
        Refuses { New-VLiteS8EvidenceDirectory $file '0123456789ab' } 'root'
    }
    foreach ($kind in 'directory', 'file') {
        Check "checkout $kind on root and ancestor" {
            $root = Join-Path $scratch "checkout-$kind"
            $child = Join-Path $root 'child'
            $null = [IO.Directory]::CreateDirectory($child)
            $git = Join-Path $root '.git'
            if ([string]::Equals($kind, 'file', [StringComparison]::Ordinal)) {
                [IO.File]::WriteAllText($git, 'gitdir: elsewhere')
            } else { $null = [IO.Directory]::CreateDirectory($git) }
            Refuses { New-VLiteS8EvidenceDirectory $root '0123456789ab' } 'checkout'
            Refuses { New-VLiteS8EvidenceDirectory $child '0123456789ab' } 'checkout'
            Refuses { New-VLiteS8EvidenceRoot $root 'evidence' } 'checkout'
            Refuses { New-VLiteS8EvidenceRoot $child 'evidence' } 'checkout'
        }
    }
    Check 'junction root and ancestor; link before checkout' {
        $target = Join-Path $scratch 'junction-target'
        $null = [IO.Directory]::CreateDirectory((Join-Path $target 'child'))
        $null = [IO.Directory]::CreateDirectory((Join-Path $target '.git'))
        $junction = Join-Path $scratch 'junction'
        $null = & $env:ComSpec /c "mklink /J `"$junction`" `"$target`"" 2>&1
        Equal $LASTEXITCODE 0
        try {
            Refuses { New-VLiteS8EvidenceDirectory $junction '0123456789ab' } 'link'
            Refuses { New-VLiteS8EvidenceDirectory (Join-Path $junction 'child') '0123456789ab' } 'link'
            Refuses { New-VLiteS8EvidenceRoot $junction 'evidence' } 'link'
            Assert (-not (Test-VLiteS8EvidenceDirectory $junction))
        } finally { [IO.Directory]::Delete($junction) }
    }
    Check 'existing directory' {
        $directory = New-Private
        Refuses { New-VLiteS8EvidenceDirectory $script:Private ([IO.Path]::GetFileName($directory)) } 'exists'
    }
    Check 'existing file at run path' {
        [IO.File]::WriteAllText((Join-Path $script:Private 'ffffffffffff'), 'kept')
        Refuses { New-VLiteS8EvidenceDirectory $script:Private 'ffffffffffff' } 'exists'
    }
    foreach ($name in '', '.', '..', '.hidden', 'a\b', 'a/b', 'a:b', 'a b', ('a' * 129), "a`n",
        ('a' + [char]0x200b)) {
        Check "bad name $name before directory" {
            Refuses { Write-VLiteS8EvidenceFile 'absent' $name ([byte[]]@(1)) } 'name'
            Refuses { Read-VLiteS8EvidenceFile 'absent' $name } 'name'
        }
    }
    foreach ($name in 'NUL', 'nul', 'Con', 'con.json', 'AUX', 'prn.txt', 'COM1', 'com9.log', 'COM0', 'LPT1',
        'lpt0.json', 'Lpt9', 'a.', 'a..', 'result.json.') {
        Check "reserved device or dot-ending name $name" {
            Refuses { Write-VLiteS8EvidenceFile 'absent' $name ([byte[]]@(1)) } 'name'
            Refuses { Read-VLiteS8EvidenceFile 'absent' $name } 'name'
        }
    }
    Check 'names near reserved ones stay legal' {
        $directory = New-Private
        foreach ($name in 'NULL', 'console.json', 'COM10', 'LPT', 'nul_', 'auxiliary.json', 'a.b') {
            $null = Write-VLiteS8EvidenceFile $directory $name ([byte[]]@(7))
            Equal ([BitConverter]::ToString((Read-VLiteS8EvidenceFile $directory $name))) '07'
        }
    }
    Check 'missing and ordinary directories' {
        foreach ($directory in (Join-Path $scratch 'absent'), $scratch) {
            Assert (-not (Test-VLiteS8EvidenceDirectory $directory))
            Refuses { Write-VLiteS8EvidenceFile $directory 'result.json' ([byte[]]@(1)) } 'directory'
            Refuses { Read-VLiteS8EvidenceFile $directory 'result.json' } 'directory'
        }
    }
    foreach ($tamper in 'everyone', 'inheritance', 'second-user') {
        Check "ACL tamper $tamper" {
            $directory = New-Private
            $acl = Get-Acl -LiteralPath $directory
            if ([string]::Equals($tamper, 'everyone', [StringComparison]::Ordinal)) {
                Add-Rule $directory 'S-1-1-0'
            } elseif ([string]::Equals($tamper, 'second-user', [StringComparison]::Ordinal)) {
                Add-Rule $directory 'S-1-5-18'
            } else {
                $acl.SetAccessRuleProtection($false, $true)
                Set-TestAcl $directory $acl
            }
            Assert (-not (Test-VLiteS8EvidenceDirectory $directory))
            Refuses { Write-VLiteS8EvidenceFile $directory 'result.json' ([byte[]]@(1)) } 'directory'
            Refuses { Read-VLiteS8EvidenceFile $directory 'result.json' } 'directory'
        }
    }
    foreach ($tamper in 'rights', 'inherit-flags', 'propagation', 'deny', 'owner', 'identity', 'protection', 'count') {
        Check "isolated ACL field $tamper" {
            $directory = New-Private
            $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
            $other = [Security.Principal.SecurityIdentifier]::new('S-1-5-18')
            $script:TamperedAcl = [Security.AccessControl.DirectorySecurity]::new()
            $script:TamperedAcl.SetOwner($sid)
            $script:TamperedAcl.SetAccessRuleProtection($true, $false)
            $identity = $sid
            $rights = [Security.AccessControl.FileSystemRights]::FullControl
            $inherit = [Security.AccessControl.InheritanceFlags]3
            $propagation = [Security.AccessControl.PropagationFlags]::None
            $access = [Security.AccessControl.AccessControlType]::Allow
            if ([string]::Equals($tamper, 'rights', [StringComparison]::Ordinal)) {
                $rights = [Security.AccessControl.FileSystemRights]::ReadAndExecute
            } elseif ([string]::Equals($tamper, 'inherit-flags', [StringComparison]::Ordinal)) {
                $inherit = [Security.AccessControl.InheritanceFlags]::None
            } elseif ([string]::Equals($tamper, 'propagation', [StringComparison]::Ordinal)) {
                $propagation = [Security.AccessControl.PropagationFlags]::InheritOnly
            } elseif ([string]::Equals($tamper, 'deny', [StringComparison]::Ordinal)) {
                $access = [Security.AccessControl.AccessControlType]::Deny
            } elseif ([string]::Equals($tamper, 'owner', [StringComparison]::Ordinal)) {
                $script:TamperedAcl.SetOwner($other)
            } elseif ([string]::Equals($tamper, 'identity', [StringComparison]::Ordinal)) {
                $identity = $other
            } elseif ([string]::Equals($tamper, 'protection', [StringComparison]::Ordinal)) {
                $script:TamperedAcl.SetAccessRuleProtection($false, $false)
            }
            $script:TamperedAcl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
                $identity, $rights, $inherit, $propagation, $access))
            if ([string]::Equals($tamper, 'count', [StringComparison]::Ordinal)) {
                $script:DuplicateRule = $script:TamperedAcl.GetAccessRules(
                    $true, $true, [Security.Principal.SecurityIdentifier])[0]
                $script:TamperedAcl = [pscustomobject]@{ AreAccessRulesProtected = $true }
                $script:TamperedAcl | Add-Member ScriptMethod GetOwner {
                    return [Security.Principal.WindowsIdentity]::GetCurrent().User
                }
                $script:TamperedAcl | Add-Member ScriptMethod GetAccessRules {
                    return ,@($script:DuplicateRule, $script:DuplicateRule)
                }
            }
            # Inspect each field in isolation without denying this process cleanup rights.
            function Get-Acl { return $script:TamperedAcl }
            try {
                Assert (-not (Test-VLiteS8EvidenceDirectory $directory))
                Refuses { Write-VLiteS8EvidenceFile $directory 'result.json' ([byte[]]@(1)) } 'directory'
                Refuses { Read-VLiteS8EvidenceFile $directory 'result.json' } 'directory'
            } finally { Remove-Item Function:\Get-Acl }
        }
    }
    Check 'write read hash create-only and first bytes retained' {
        $directory = New-Private
        $bytes = [byte[]]@(0, 1, 127, 128, 255)
        $hash = Write-VLiteS8EvidenceFile $directory 'phase2-result.json' $bytes
        Assert ([regex]::IsMatch($hash, '\A[0-9a-f]{64}\z'))
        Equal $hash ((Get-FileHash -LiteralPath (Join-Path $directory 'phase2-result.json') -Algorithm SHA256).
            Hash.ToLowerInvariant())
        Equal ([BitConverter]::ToString((Read-VLiteS8EvidenceFile $directory 'phase2-result.json'))) '00-01-7F-80-FF'
        Refuses { Write-VLiteS8EvidenceFile $directory 'phase2-result.json' ([byte[]]@(99)) } 'exists'
        Equal ([BitConverter]::ToString([IO.File]::ReadAllBytes((Join-Path $directory 'phase2-result.json')))) `
            '00-01-7F-80-FF'
        Refuses { Read-VLiteS8EvidenceFile $directory 'absent' } 'absent'
    }
    Check 'empty byte array and longest legal name' {
        $directory = New-Private
        $name = 'A' + ('._-09z' * 21) + 'Z'
        Equal $name.Length 128
        $hash = Write-VLiteS8EvidenceFile $directory $name ([byte[]]@())
        Equal $hash 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'
        $bytes = Read-VLiteS8EvidenceFile $directory $name
        Assert ($bytes -is [byte[]])
        Equal $bytes.Length 0
    }
    Check 'existing directory at file name' {
        $directory = New-Private
        $null = [IO.Directory]::CreateDirectory((Join-Path $directory 'result.json'))
        Refuses { Write-VLiteS8EvidenceFile $directory 'result.json' ([byte[]]@(1)) } 'exists'
    }
    Check 'ACL set failure deletes the new directory' {
        function Set-Acl { throw 'injected ACL failure' }
        try {
            Refuses { New-VLiteS8EvidenceDirectory $script:Private 'eeeeeeeeeeee' } 'acl'
            Assert (-not [IO.Directory]::Exists((Join-Path $script:Private 'eeeeeeeeeeee')))
            Refuses { New-VLiteS8EvidenceRoot $scratch 'acl-root' } 'acl'
            Assert (-not [IO.Directory]::Exists((Join-Path $scratch 'acl-root')))
        } finally { Remove-Item Function:\Set-Acl }
    }

    # L1-F4: a folder or file supplied at admission passes again what creation checks. Each fixture the pre-change
    # predicate (Test-VLiteS8EvidenceDirectory, the rehearsal's folder check) admits is shown admitted by it first.
    $scratchFull = [IO.Path]::GetFullPath($scratch)
    Check 'admission of a created run folder and of files directly in it' {
        $directory = New-Private
        Equal (Assert-VLiteS8EvidenceFolderAdmitted $directory) $directory
        Equal (Assert-VLiteS8EvidenceFolderAdmitted $script:Private) $script:Private
        $file = Join-Path $directory 'phase2-result.json'
        Equal (Assert-VLiteS8EvidenceFileAdmitted $directory $file) $file
        $null = Write-VLiteS8EvidenceFile $directory 'phase2-result.json' ([byte[]]@(1))
        Equal (Assert-VLiteS8EvidenceFileAdmitted $directory $file) $file
        Equal (Assert-VLiteS8EvidenceFileAdmitted $directory ($directory.ToUpperInvariant() + '\s8-inputs.json')) `
            (Join-Path $directory 's8-inputs.json')
    }
    Check 'admission refuses a path that is not canonical, local and an existing directory' {
        $directory = New-Private
        $leaf = [IO.Path]::GetFileName($directory)
        Assert (Test-VLiteS8EvidenceDirectory ($directory + '\'))
        foreach ($path in @('', 'relative', 'C:relative', '\rooted', '\\localhost\c$\temp', ('\\?\' + $directory),
                ($directory + '\'), ($directory + '/'), $directory.Replace('\', '/'), ($directory + '\.'), ($directory + '.'),
                ($directory + ' '), [IO.Path]::Combine($script:Private, '..', [IO.Path]::GetFileName($script:Private), $leaf),
                (Join-Path $scratchFull 'absent'))) {
            Refuses { Assert-VLiteS8EvidenceFolderAdmitted $path } 'root'
        }
        $file = Join-Path $directory 'file'
        [IO.File]::WriteAllText($file, '')
        Refuses { Assert-VLiteS8EvidenceFolderAdmitted $file } 'root'
        Refuses { Assert-VLiteS8EvidenceFileAdmitted ($directory + '\') (Join-Path $directory 'result.json') } 'root'
    }
    Check 'admission refuses a private folder reached through a junction' {
        $real = New-VLiteS8EvidenceRoot $scratch 'junction-real-root'
        $null = New-VLiteS8EvidenceDirectory $real '00000000a001'
        $junction = Join-Path $scratchFull 'junction-to-root'
        $null = & $env:ComSpec /c "mklink /J `"$junction`" `"$real`"" 2>&1
        Equal $LASTEXITCODE 0
        try {
            $run = Join-Path $junction '00000000a001'
            Assert (Test-VLiteS8EvidenceDirectory $run)
            Refuses { Assert-VLiteS8EvidenceFolderAdmitted $run } 'link'
            Refuses { Assert-VLiteS8EvidenceFolderAdmitted $junction } 'link'
            Refuses { Assert-VLiteS8EvidenceFileAdmitted $run (Join-Path $run 'result.json') } 'link'
        } finally { [IO.Directory]::Delete($junction) }
    }
    foreach ($place in 'ancestor directory', 'ancestor file', 'folder directory') {
        Check "admission refuses a private folder that a later .git marker puts in a checkout ($place)" {
            $parent = Join-Path $scratchFull ('later-checkout-' + $place.Replace(' ', '-'))
            $null = [IO.Directory]::CreateDirectory($parent)
            $root = New-VLiteS8EvidenceRoot $parent 'evidence'
            $run = New-VLiteS8EvidenceDirectory $root '00000000c001'
            Equal (Assert-VLiteS8EvidenceFolderAdmitted $run) $run
            if ($place.StartsWith('folder', [StringComparison]::Ordinal)) { $null = [IO.Directory]::CreateDirectory((Join-Path $run '.git')) }
            elseif ($place.EndsWith('file', [StringComparison]::Ordinal)) { [IO.File]::WriteAllText((Join-Path $parent '.git'), 'gitdir: elsewhere') }
            else { $null = [IO.Directory]::CreateDirectory((Join-Path $parent '.git')) }
            Assert (Test-VLiteS8EvidenceDirectory $run)
            Refuses { Assert-VLiteS8EvidenceFolderAdmitted $run } 'checkout'
            Refuses { Assert-VLiteS8EvidenceFileAdmitted $run (Join-Path $run 'result.json') } 'checkout'
        }
    }
    Check 'admission refuses a folder without the exact owner-only ACL' {
        Refuses { Assert-VLiteS8EvidenceFolderAdmitted $scratchFull } 'private'
        $directory = New-Private
        Add-Rule $directory 'S-1-1-0'
        Refuses { Assert-VLiteS8EvidenceFolderAdmitted $directory } 'private'
        Refuses { Assert-VLiteS8EvidenceFileAdmitted $directory (Join-Path $directory 'result.json') } 'private'
    }
    Check 'admission of a file refuses one not directly in the folder' {
        $directory = New-Private
        $null = [IO.Directory]::CreateDirectory((Join-Path $directory 'sub'))
        foreach ($path in @('', 'result.json', $directory, ($directory + '\'), (Join-Path $directory 'sub\result.json'),
                ($directory + '/result.json'), ($directory + 'x\result.json'), (Join-Path $script:Private 'result.json'),
                (Join-Path $scratchFull 'result.json'))) {
            Refuses { Assert-VLiteS8EvidenceFileAdmitted $directory $path } 'outside'
        }
    }
    Check 'admission of a file refuses a name evidence files cannot have' {
        $directory = New-Private
        foreach ($name in '.hidden', 'a b', 'NUL', 'com1.json', 'result.json.', 'x.json:stream', ('a' * 129)) {
            Refuses { Assert-VLiteS8EvidenceFileAdmitted $directory (Join-Path $directory $name) } 'name'
        }
    }
    Check 'admission of a file refuses a reparse point at its name' {
        $directory = New-Private
        $target = Join-Path $scratchFull 'file-junction-target'
        $null = [IO.Directory]::CreateDirectory($target)
        $link = Join-Path $directory 'linked.json'
        $null = & $env:ComSpec /c "mklink /J `"$link`" `"$target`"" 2>&1
        Equal $LASTEXITCODE 0
        try { Refuses { Assert-VLiteS8EvidenceFileAdmitted $directory $link } 'link' }
        finally { [IO.Directory]::Delete($link) }
    }

    Check 'durable flush is present' {
        Assert ([IO.File]::ReadAllText($ModulePath).Contains('$stream.Flush($true)'))
    }
    if ($Mutants) {
        $source = [IO.File]::ReadAllText($ModulePath)
        $utf8 = [Text.UTF8Encoding]::new($false)
        $mutations = @(
            @('M01', '\A[0-9a-f]{12}\z', '\A[0-9A-Fa-f]{12}\z'),
            @('M02', '\A[A-Za-z]:[\\/]', '\A'),
            # Resolve-VLiteS8EvidenceParent's link refusal, by its indentation: admission's file check has its own.
            @('M03', "            throw 's8_evidence_dir_refused: link'", "            throw 's8_evidence_dir_refused: checkout'"),
            @('M04', "throw 's8_evidence_dir_refused: checkout'", "throw 's8_evidence_dir_refused: root'"),
            @('M05', '$acl.SetAccessRuleProtection($true, $false)', '$acl.SetAccessRuleProtection($false, $false)'),
            @('M06', 'if ($rules.Count -ne 1)', 'if ($rules.Count -lt 1)'),
            @('M07', 'if (-not $acl.AreAccessRulesProtected)', 'if ($false)'),
            @('M08', '\A[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}\z', '\A[A-Za-z0-9._-]{1,128}\z'),
            @('M09', '[IO.FileMode]::CreateNew', '[IO.FileMode]::Create'),
            @('M10', "throw 's8_evidence_dir_refused: absent'", "throw 's8_evidence_dir_refused: exists'"),
            @('M11', '.ToLowerInvariant()', '.ToUpperInvariant()'),
            @('M12', '[int]$rule.FileSystemRights -eq [int][Security.AccessControl.FileSystemRights]::FullControl',
                '$true'),
            @('M13', '[int]$rule.InheritanceFlags -eq [int]$inherit', '$true'),
            @('M14', '[int]$rule.PropagationFlags -eq [int][Security.AccessControl.PropagationFlags]::None', '$true'),
            @('M15', '[int]$rule.AccessControlType -eq [int][Security.AccessControl.AccessControlType]::Allow', '$true'),
            @('M16', '$sid.Value, [StringComparison]::Ordinal)) { return $false }',
                '$sid.Value, [StringComparison]::Ordinal) -and $false) { return $false }'),
            @('M18', "if (-not (Test-VLiteS8EvidenceDirectory -Path `$fullRoot)) { throw 's8_evidence_dir_refused: private' }",
                ''),
            @('M19', "'\A(?:CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])(?:\.|\z)'", "'\A(?!)'"),
            @('M20', "`$Name.EndsWith('.', [StringComparison]::Ordinal) -or", '$false -or'),
            @('M21', '[Text.RegularExpressions.RegexOptions]::IgnoreCase -bor', ''),
            @('M22', 'Assert-VLiteS8EvidenceName $Name', '$null = $Name'),
            # L1-F4: admission.
            @('M23', '    $full = Resolve-VLiteS8EvidenceParent $Path', '    $full = $Path'),
            @('M24', "    if (-not `$canonical) { throw 's8_evidence_dir_refused: root' }", ''),
            @('M25', "    if (-not (Test-VLiteS8EvidenceDirectory -Path `$full)) { throw 's8_evidence_dir_refused: private' }", ''),
            @('M26', "        throw 's8_evidence_dir_refused: outside'", '        $null = 0'),
            @('M27', '[string]::Equals($Path.Substring(0, $prefix.Length), $prefix, [StringComparison]::OrdinalIgnoreCase)',
                '[string]::Equals($Path.Substring(0, $prefix.Length), $prefix, [StringComparison]::Ordinal)'),
            @('M28', "`$Path.Substring(`$prefix.Length) -cmatch '[\\/]'", '$false'),
            @('M29', '    Assert-VLiteS8EvidenceName -Name $name', ''),
            @('M30', 'if ($null -ne $attributes -and ([int]$attributes -band [int][IO.FileAttributes]::ReparsePoint) -ne 0) {', 'if ($false) {'),
            @('M31', '    $full = Assert-VLiteS8EvidenceFolderAdmitted -Path $Folder', '    $full = $Folder'),
            @('M32', '            $ancestor = $ancestor.Parent', '            $ancestor = $null')
        )
        # A skipped durability call is observable without relying on timing or power loss.
        $mutations += ,@('M17', '$stream.Flush($true)', '$stream.Flush($false)')
        foreach ($mutation in $mutations) {
            Check "mutant $($mutation[0]) killed" {
                Assert ($source.Contains($mutation[1])) "Missing mutation target $($mutation[0])"
                Assert ($source.IndexOf($mutation[1], [StringComparison]::Ordinal) -eq
                    $source.LastIndexOf($mutation[1], [StringComparison]::Ordinal)) "Repeated mutation target $($mutation[0])"
                $copy = Join-Path $scratch ($mutation[0] + '.ps1')
                [IO.File]::WriteAllText($copy, $source.Replace($mutation[1], $mutation[2]), $utf8)
                $result = Run-Copy $copy
                Assert ($result.Code -ne 0) "Surviving mutant $($mutation[0]): $($result.Output)"
                Assert ($result.Output.Contains('checks failed')) "Mutant did not reach suite: $($result.Output)"
            }
        }
        Check 'D00 comment-only control survives' {
            $copy = Join-Path $scratch 'D00.ps1'
            [IO.File]::WriteAllText($copy, $source + "`n# D00 comment-only control`n", $utf8)
            $result = Run-Copy $copy
            Assert ($result.Code -eq 0) $result.Output
        }
        Check 'red-first stub skips ACL and fails' {
            $copy = Join-Path $scratch 'red-first.ps1'
            $stub = $source.Replace('Set-Acl -LiteralPath $Path -AclObject $acl -ErrorAction Stop',
                '# red-first: skip installing ACL')
            Assert (-not [string]::Equals($source, $stub, [StringComparison]::Ordinal))
            [IO.File]::WriteAllText($copy, $stub, $utf8)
            $result = Run-Copy $copy
            Assert ($result.Code -ne 0) 'Red-first stub survived'
        }
        Check 'L1-F4 red-first: admission that is only the pre-change predicate fails' {
            $copy = Join-Path $scratch 'red-first-admission.ps1'
            # The rehearsal's pre-change folder check: the ACL predicate of the folder alone.
            $stub = $source + "`nfunction Assert-VLiteS8EvidenceFolderAdmitted { param([string]`$Path)`n" +
                "    if (-not (Test-VLiteS8EvidenceDirectory -Path `$Path)) { throw 's8_evidence_dir_refused: private' }`n    return `$Path`n}`n"
            [IO.File]::WriteAllText($copy, $stub, $utf8)
            $result = Run-Copy $copy
            Assert ($result.Code -ne 0) 'Admission red-first stub survived'
            Assert ($result.Output.Contains('checks failed')) "Admission red-first stub did not reach suite: $($result.Output)"
        }
    }
} finally {
    [IO.Directory]::Delete($scratch, $true)
}
if ($script:Failures -ne 0) {
    Write-Host "s8-evidence-dir: $script:Failures of $script:Checks checks failed"
    exit 1
}
Exit-VLiteS8AzGuard $azGuard
Write-Host "s8-evidence-dir: $script:Checks checks passed"
exit 0
