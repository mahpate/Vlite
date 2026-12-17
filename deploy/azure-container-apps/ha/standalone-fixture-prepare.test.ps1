#Requires -Version 7.2
# Offline tests of standalone-fixture\prepare.ps1 (TEST-ONLY fixture renderer):
# renders into a temporary directory and makes no Azure call. The default render
# stays plaintext; -Encrypted gives the writer, the reader and the boot-init Job
# one fresh database key, only as ACA secret encryption-key-g<N> read through a
# secretRef VLITE_ENCRYPTION_KEY_HEX, and discloses it nowhere else. Config.PlannedMaintenanceCut
# = $true reaches driver.psd1 only with -Encrypted; other values are refused before any output.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'maintenance-driver.ps1')
# The real az is forbidden: the only call answered is the writer read of the key reference check.
function Invoke-VLiteAz([string[]]$Arguments) {
    if ($Arguments.Count -ge 2 -and $Arguments[0] -ceq 'containerapp' -and $Arguments[1] -ceq 'show') { return $script:writerApp }
    throw "Unexpected az call: $($Arguments -join ' ')"
}
function Assert($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Assert-Throws([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    try { & $Action | Out-Null } catch { $failure = $_.Exception.Message }
    Assert ($failure -and $failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
}
# Occurrences of the hex key in any letter case; failure messages report counts, never the key.
function Get-KeyCount([string]$Text, [string]$Key) { [regex]::Matches($Text, [regex]::Escape($Key), 'IgnoreCase').Count }
function Assert-OwnerOnly([string]$Dir, [string]$Label) {
    if ($IsWindows) {
        $acl = Get-Acl -LiteralPath $Dir
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
        $rules = @($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))
        Assert ($acl.AreAccessRulesProtected -and $rules.Count -eq 1 -and $rules[0].IdentityReference -eq $sid) "The $Label render directory is not owner-only."
    } else {
        Assert ([IO.File]::GetUnixFileMode($Dir) -eq ([IO.UnixFileMode]::UserRead -bor [IO.UnixFileMode]::UserWrite -bor
                [IO.UnixFileMode]::UserExecute)) "The $Label render directory is not owner-only."
    }
}
# Every entry's relative path and content hash, so a same-length rewrite still shows.
function Get-TreeState([string]$Dir) {
    @(Get-ChildItem -LiteralPath $Dir -Recurse -Force | Sort-Object FullName | ForEach-Object {
            $relative = [IO.Path]::GetRelativePath($Dir, $_.FullName)
            if ($_.PSIsContainer) { $relative + '/' } else { $relative + '=' + (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }
        }) -join '|'
}

$prepare = Join-Path $PSScriptRoot 'standalone-fixture\prepare.ps1'
$shipped = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'standalone-fixture\config.psd1'))
$root = Join-Path ([IO.Path]::GetTempPath()) "vlite-fixture-prepare-$([Guid]::NewGuid().ToString('N'))"
$cleanupError = $null
New-Item -ItemType Directory -Path $root | Out-Null
try {
    $signing = Join-Path $root 'sk'; $bundle = Join-Path $root 'pk.json'
    [IO.File]::WriteAllText($signing, 'synthetic-signing-seed')
    [IO.File]::WriteAllText($bundle, '{"keys":[]}')
    # A copy of the shipped config with another SecretGeneration and extra lines.
    function New-FixtureConfig([string]$Name, [int]$Generation, [string]$Extra = '') {
        $text = $shipped.Replace('SecretGeneration = 1;', "SecretGeneration = $Generation;")
        Assert ($Generation -eq 1 -or $text -cne $shipped) 'The shipped config no longer sets SecretGeneration = 1;.'
        if ($Extra) { $text = $text.Replace('    # Fixture-only keys', "    $Extra`n    # Fixture-only keys") }
        $path = Join-Path $root "$Name.psd1"
        [IO.File]::WriteAllText($path, $text)
        $path
    }
    $common = @{
        Image = 'vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('ab' * 32); Location = 'westus2'
        SubnetId = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-delivery-1212-46b476/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet'
        EnvironmentDomain = 'example.westus2.azurecontainerapps.io'
        SigningKeyFile = $signing; PublicKeyBundleFile = $bundle
        NfsShareName = 'ha-sa-test-share'; NfsStorageName = 'ha-sa-test-nfs'
    }
    function Invoke-Prepare([string]$Name, [hashtable]$Extra = @{}) {
        $dir = Join-Path $root $Name
        $output = @(& $prepare @common -OutDir $dir @Extra *>&1 | ForEach-Object { "$_" })
        @{ Dir = $dir; Output = ($output -join "`n") }
    }
    function Read-Manifest([string]$Dir, [string]$Name) {
        [IO.File]::ReadAllText((Join-Path $Dir "$Name.json")) | ConvertFrom-Json -AsHashtable
    }
    function Get-Container($Manifest) { @($Manifest.properties.template.containers)[0] }
    $files = @('boot-init.json', 'boot-route.json', 'driver.psd1', 'fixture.json', 'gateway.json', 'reader.json', 'writer.json')
    $roles = @('writer', 'reader', 'gateway', 'boot-init', 'boot-route')
    $carriers = @('writer', 'reader', 'boot-init')
    $op = '0123456789abcdef0123456789abcdef'
    # The key appears exactly once in each carrier, as its encryption-key-g3 secret that
    # VLITE_ENCRYPTION_KEY_HEX references, and in no other rendered file nor the output.
    function Assert-KeyCustody([hashtable]$Render, [string]$Key, [string]$Label) {
        foreach ($name in $files) {
            $text = [IO.File]::ReadAllText((Join-Path $Render.Dir $name))
            $count = Get-KeyCount $text $Key
            if ($carriers -ccontains [IO.Path]::GetFileNameWithoutExtension($name)) {
                $m = $text | ConvertFrom-Json -AsHashtable
                $secret = @($m.properties.configuration.secrets | Where-Object { $_.name -ceq 'encryption-key-g3' -and $_.value -ceq $Key })
                $ref = @((Get-Container $m).env | Where-Object { $_.name -ceq 'VLITE_ENCRYPTION_KEY_HEX' -and $_.secretRef -ceq 'encryption-key-g3' })
                Assert ($count -eq 1 -and $secret.Count -eq 1 -and $ref.Count -eq 1) "The $Label $name holds the key $count time(s), not once as its referenced secret."
            } else {
                Assert ($count -eq 0) "The $Label $name discloses the key $count time(s)."
            }
        }
        $count = Get-KeyCount $Render.Output $Key
        Assert ($count -eq 0) "The $Label render output discloses the key $count time(s)."
    }

    # Default render: plaintext and unchanged; the writer reads no key and the driver mirrors none.
    $plain = Invoke-Prepare 'plain'
    $names = @(Get-ChildItem -LiteralPath $plain.Dir -File | Sort-Object Name | ForEach-Object Name)
    Assert (($names -join ',') -ceq ($files -join ',')) "The plaintext render wrote other files: $($names -join ',')"
    foreach ($name in $files) {
        $text = [IO.File]::ReadAllText((Join-Path $plain.Dir $name))
        Assert ($text -notmatch 'encryption') "The plaintext $name mentions encryption."
    }
    $plainDriver = Import-PowerShellDataFile -LiteralPath (Join-Path $plain.Dir 'driver.psd1')
    Assert (-not $plainDriver.ContainsKey('WriterEncrypted')) 'The plaintext driver config sets WriterEncrypted.'
    $plainManifests = @{}
    foreach ($role in $roles) { $plainManifests[$role] = Read-Manifest $plain.Dir $role }
    $script:writerApp = $plainManifests['writer']
    Assert ($null -eq (Get-VLiteHaWriterKeyReference $plainDriver @())) 'The plaintext writer reads a key.'
    $plan = Invoke-VLiteHaMaintenanceStep -Config $plainDriver -Step run -OperationId $op
    Assert (($plan -join ' ') -cmatch 'reads no encryption key') "The plaintext dry run differs: $($plan -join ' | ')"
    Assert-OwnerOnly $plain.Dir 'plaintext'

    function Get-GatewayDocument($Manifest) {
        $secret = @($Manifest.properties.configuration.secrets | Where-Object name -CEQ 'gateway-config-g1')
        Assert ($secret.Count -eq 1) 'Expected a single generated gateway configuration.'
        $secret[0].value | ConvertFrom-Json -AsHashtable
    }
    $normal = Get-GatewayDocument $plainManifests.gateway
    Assert (-not $normal.ContainsKey('read_policy')) 'Normal fixture must use the runtime default.'
    Assert (($plainManifests.gateway.properties.template.containers[0].args -join ' ') -ceq 'gateway --config /run/vlite/gateway.json') 'Normal gateway launch changed.'
    $strict = Invoke-Prepare 'reader-only' @{ ReaderOnlyQualification = $true; Encrypted = $true }
    $strictGateway = Read-Manifest $strict.Dir 'gateway'
    $strictDocument = Get-GatewayDocument $strictGateway
    Assert ($strictDocument.read_policy -ceq 'reader_only_qualification') 'Synthetic gateway did not require reader responses.'
    Assert (($strictGateway.properties.template.containers[0].args -join ' ') -ceq 'gateway --config /run/vlite/gateway.json --require-reader-only-qualification') 'Strict policy must be required by immutable arguments.'
    $strictDocument.Remove('read_policy')
    Assert-VLiteHaConfigDocument -Json ($strictDocument | ConvertTo-Json -Depth 10) -Expected $normal -Label 'Other gateway fields'
    foreach ($role in 'boot-init', 'boot-route', 'writer', 'reader') {
        Assert (-not [IO.File]::ReadAllText((Join-Path $strict.Dir "$role.json")).Contains('reader_only_qualification')) "Policy leaked to $role."
        Assert (-not [IO.File]::ReadAllText((Join-Path $strict.Dir "$role.json")).Contains('--require-reader-only-qualification')) "Gateway-only argument leaked to $role."
    }
    $observed = Invoke-Prepare 'observed' @{ ReaderOnlyQualification = $true; Encrypted = $true; ObservationStorageName = 'ha-sa-46b476-obs' }
    foreach ($role in $roles) {
        $manifest = Read-Manifest $observed.Dir $role
        $container = Get-Container $manifest
        $ordinary = Get-Container (Read-Manifest $strict.Dir $role)
        $receipts = @($manifest.properties.template.volumes | Where-Object name -CEQ 'cutover-receipts')
        if ($role -in 'writer', 'gateway') {
            Assert (($container.command -join ' ') -ceq '/usr/bin/python3 -I -B /usr/local/bin/observe_process.py') "$role parent not pinned."
            Assert (($container.args -join ' ') -ceq ($ordinary.args -join ' ')) "$role server arguments changed."
            Assert ($receipts.Count -eq 1 -and $receipts[0].storageType -ceq 'NfsAzureFile' -and
                $receipts[0].storageName -ceq 'ha-sa-46b476-obs') "$role receipt storage is wrong."
            $mounts = @($container.volumeMounts | Where-Object volumeName -CEQ 'cutover-receipts')
            Assert ($mounts.Count -eq 1 -and $mounts[0].mountPath -ceq '/measurement/cutover') "$role does not mount evidence."
        } else {
            Assert ($receipts.Count -eq 0 -and ($container.command -join ' ') -ceq ($ordinary.command -join ' ')) "Parent leaked to $role."
        }
    }
    Assert-Throws { Invoke-Prepare 'no-strict' @{ ObservationStorageName = 'ha-sa-46b476-obs' } } 'requires.*ReaderOnlyQualification'
    Assert-Throws { Invoke-Prepare 'no-witness-store' @{ CausalWriter = $true; ReaderOnlyQualification = $true } } 'requires.*ObservationStorageName'
    $causal = Invoke-Prepare 'causal' @{ ReaderOnlyQualification = $true; Encrypted = $true
        ObservationStorageName = 'ha-sa-46b476-obs'; CausalWriter = $true }
    Assert ((Read-Manifest $causal.Dir 'fixture').causalWriter -eq $true) 'Missing causal writer summary.'
    foreach ($role in $roles) {
        $container = Get-Container (Read-Manifest $causal.Dir $role)
        $ordinary = Get-Container (Read-Manifest $observed.Dir $role)
        $expected = @($ordinary.command)
        if ($role -eq 'writer') { $expected += '--causal-writer' }
        Assert (($container.command -join ' ') -ceq ($expected -join ' ')) "Unexpected causal command for $role."
        Assert (($container.args -join ' ') -ceq ($ordinary.args -join ' ')) "Causal observation changed $role arguments."
    }
    foreach ($invalid in @('ha-sa-test-nfs', 'maintenance-nfs', '', 'ha-sa-foreign-obs')) {
        Assert-Throws { Invoke-Prepare 'foreign' @{ ReaderOnlyQualification = $true; ObservationStorageName = $invalid } } 'observation storage'
        Assert (-not (Test-Path -LiteralPath (Join-Path $root 'foreign'))) 'Invalid observer mapping wrote private files.'
    }
    $ledger = @{ ReaderOnlyQualification = $true; Encrypted = $true; CausalWriter = $true
        ObservationStorageName = 'ha-sa-46b476-obs'; LaunchLedgerStorageName = 'ha-sa-46b476-starts' }
    $gated = Invoke-Prepare 'gated' $ledger
    Assert ((Read-Manifest $gated.Dir 'fixture').launchLedgerStorageName -ceq $ledger.LaunchLedgerStorageName) 'Missing launch ledger mapping.'
    Assert (-not (Read-Manifest $causal.Dir 'fixture').Contains('launchLedgerStorageName')) 'Ordinary observation must not select a ledger.'
    foreach ($role in $roles) {
        $template = (Read-Manifest $gated.Dir $role).properties.template
        $container = $template.containers[0]
        $ordinary = Get-Container (Read-Manifest $observed.Dir $role)
        $expected = @($ordinary.command)
        $starts = @($template.volumes | Where-Object name -CEQ 'cutover-starts')
        $mounts = @($container.volumeMounts | Where-Object volumeName -CEQ 'cutover-starts')
        if ($role -in 'writer', 'gateway') {
            $expected += '--require-launch-ledger'
            if ($role -eq 'writer') { $expected += '--causal-writer' }
            Assert ($starts.Count -eq 1 -and $starts[0].storageName -ceq $ledger.LaunchLedgerStorageName -and
                $starts[0].storageType -ceq 'NfsAzureFile' -and $mounts.Count -eq 1 -and
                $mounts[0].mountPath -ceq '/measurement/starts') "Missing $role launch ledger."
        } else {
            Assert (-not $starts.Count -and -not $mounts.Count) "Launch ledger leaked to $role."
        }
        Assert (($container.command -join ' ') -ceq ($expected -join ' ') -and
            ($container.args -join ' ') -ceq ($ordinary.args -join ' ')) "Incorrect gated $role launch."
    }
    Assert-Throws { Invoke-Prepare 'missing-obs' @{ LaunchLedgerStorageName = $ledger.LaunchLedgerStorageName } } 'requires.*ObservationStorageName'
    foreach ($bad in @('', $null, 'ha-sa-foreign-starts', 'ha-sa-46b476-STARTS', 'ha-sa-46b476-obs', @('ha-sa-46b476-starts'))) {
        $invalid = $ledger.Clone()
        $invalid.LaunchLedgerStorageName = $bad
        Assert-Throws { Invoke-Prepare 'invalid-ledger' $invalid } 'launch ledger storage'
        Assert (-not (Test-Path -LiteralPath (Join-Path $root 'invalid-ledger'))) 'Invalid launch ledger wrote private files.'
    }
    # Opt-in synthetic writer hold after exit: only with every gated causal prerequisite,
    # refused before any output otherwise, and only the writer's parent carries the flag.
    Assert (-not (Read-Manifest $gated.Dir 'fixture').Contains('holdAfterWriterExit')) 'The default gated render must not hold.'
    Assert (-not [IO.File]::ReadAllText((Join-Path $gated.Dir 'writer.json')).Contains('--hold-after-writer-exit')) 'The default gated writer must not hold.'
    foreach ($missing in @('Encrypted', 'ReaderOnlyQualification', 'ObservationStorageName', 'LaunchLedgerStorageName', 'CausalWriter')) {
        $invalid = $ledger.Clone()
        $invalid.Remove($missing)
        $invalid.HoldAfterWriterExit = $true
        Assert-Throws { Invoke-Prepare 'invalid-hold' $invalid } 'Writer hold after exit requires'
        Assert (-not (Test-Path -LiteralPath (Join-Path $root 'invalid-hold'))) "A hold without -$missing wrote private files."
    }
    Assert-Throws { Invoke-Prepare 'invalid-hold' @{ HoldAfterWriterExit = $true } } 'Writer hold after exit requires'
    Assert (-not (Test-Path -LiteralPath (Join-Path $root 'invalid-hold'))) 'A bare hold wrote private files.'
    $holding = Invoke-Prepare 'hold' ($ledger + @{ HoldAfterWriterExit = $true })
    $holdSummary = Read-Manifest $holding.Dir 'fixture'
    Assert ($holdSummary.holdAfterWriterExit -is [bool] -and $holdSummary.holdAfterWriterExit -and
        $holdSummary.causalWriter -eq $true -and $holdSummary.launchLedgerStorageName -ceq $ledger.LaunchLedgerStorageName) 'Missing hold summary.'
    foreach ($role in $roles) {
        $container = Get-Container (Read-Manifest $holding.Dir $role)
        $default = Get-Container (Read-Manifest $gated.Dir $role)
        $expected = @($default.command)
        if ($role -eq 'writer') { $expected += '--hold-after-writer-exit' }
        Assert (($container.command -join ' ') -ceq ($expected -join ' ') -and
            ($container.args -join ' ') -ceq ($default.args -join ' ')) "Incorrect holding $role launch."
    }
    Assert (((Get-Container (Read-Manifest $holding.Dir 'writer')).command -join ' ') -ceq
        '/usr/bin/python3 -I -B /usr/local/bin/observe_process.py --require-launch-ledger --causal-writer --hold-after-writer-exit') 'Unexpected holding writer command.'
    foreach ($role in 'reader', 'gateway', 'boot-init', 'boot-route') {
        Assert (-not [IO.File]::ReadAllText((Join-Path $holding.Dir "$role.json")).Contains('hold-after')) "The writer hold leaked to $role."
    }
    # ITEM-010 opt-in synthetic gateway configuration pin: only with a strict, observed,
    # ledger-gated render, refused before any output otherwise. Only the gateway changes:
    # its arguments end with the flag and its environment gains the plain lowercase SHA-256
    # of the exact UTF-8 bytes of its own, unchanged gateway-config secret. No output,
    # summary or other file holds the digest.
    $pinFlag = '--require-gateway-config-pin'; $pinName = 'VLITE_GATEWAY_CONFIG_SHA256'
    function Format-Env($List) {
        @(foreach ($entry in @($List)) { (@($entry.Keys | Sort-Object -CaseSensitive | ForEach-Object { "$_=$($entry[$_])" }) -join ';') }) -join '|'
    }
    Assert (-not (Read-Manifest $gated.Dir 'fixture').Contains('pinGatewayConfig')) 'The default gated summary must not pin.'
    foreach ($name in $files) {
        $text = [IO.File]::ReadAllText((Join-Path $gated.Dir $name))
        Assert (-not $text.Contains('gateway-config-pin') -and -not $text.Contains($pinName)) "The default gated $name pins."
    }
    foreach ($missing in @('ReaderOnlyQualification', 'ObservationStorageName', 'LaunchLedgerStorageName')) {
        $invalid = $ledger.Clone()
        $invalid.Remove($missing)
        $invalid.PinGatewayConfig = $true
        Assert-Throws { Invoke-Prepare 'invalid-pin' $invalid } 'Gateway configuration pin requires'
        Assert (-not (Test-Path -LiteralPath (Join-Path $root 'invalid-pin'))) "A pin without -$missing wrote private files."
    }
    Assert-Throws { Invoke-Prepare 'invalid-pin' @{ PinGatewayConfig = $true } } 'Gateway configuration pin requires'
    Assert (-not (Test-Path -LiteralPath (Join-Path $root 'invalid-pin'))) 'A bare pin wrote private files.'
    $unpinned = Invoke-Prepare 'pin-false' ($ledger + @{ PinGatewayConfig = $false })
    Assert (-not [IO.File]::ReadAllText((Join-Path $unpinned.Dir 'gateway.json')).Contains($pinName)) 'An explicit false switch is the default.'
    $pinned = Invoke-Prepare 'pinned' ($ledger + @{ PinGatewayConfig = $true })
    $document = @((Read-Manifest $pinned.Dir 'gateway').properties.configuration.secrets | Where-Object name -CEQ 'gateway-config-g1')
    $gatedDocument = @((Read-Manifest $gated.Dir 'gateway').properties.configuration.secrets | Where-Object name -CEQ 'gateway-config-g1')
    Assert ($document.Count -eq 1 -and $document[0].value -is [string] -and $gatedDocument.Count -eq 1 -and
        $document[0].value -ceq $gatedDocument[0].value) 'The pin changed the gateway configuration document.'
    # Independently of the renderer: the projected gateway.json bytes, UTF-8 without a BOM.
    $digest = (Get-FileHash -Algorithm SHA256 -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($document[0].value)))).Hash.ToLowerInvariant()
    $pinSummary = Read-Manifest $pinned.Dir 'fixture'
    Assert ($pinSummary.pinGatewayConfig -is [bool] -and $pinSummary.pinGatewayConfig -and
        $pinSummary.launchLedgerStorageName -ceq $ledger.LaunchLedgerStorageName) 'Missing gateway pin summary.'
    foreach ($role in $roles) {
        $container = Get-Container (Read-Manifest $pinned.Dir $role)
        $default = Get-Container (Read-Manifest $gated.Dir $role)
        $expectedArgs = @($default.args); $expectedEnv = @($default.env)
        if ($role -eq 'gateway') { $expectedArgs += $pinFlag; $expectedEnv += @{ name = $pinName; value = $digest } }
        Assert (($container.command -join ' ') -ceq ($default.command -join ' ') -and ($container.args -join ' ') -ceq ($expectedArgs -join ' ') -and
            (Format-Env $container.env) -ceq (Format-Env $expectedEnv)) "Incorrect pinned $role launch."
    }
    Assert (((Get-Container (Read-Manifest $pinned.Dir 'gateway')).args -join ' ') -ceq
        "gateway --config /run/vlite/gateway.json --require-reader-only-qualification $pinFlag") 'Unexpected pinned gateway arguments.'
    foreach ($name in $files) {
        $text = [IO.File]::ReadAllText((Join-Path $pinned.Dir $name))
        $count = Get-KeyCount $text $digest
        Assert ($count -eq [int]($name -ceq 'gateway.json')) "The pinned $name holds the digest $count time(s)."
        if ($name -cne 'gateway.json') { Assert (-not $text.Contains($pinFlag) -and -not $text.Contains($pinName)) "The pin leaked to $name." }
    }
    Assert ((Get-KeyCount $pinned.Output $digest) -eq 0) 'The pinned render output discloses the digest.'
    # Encryption and causal writer are not prerequisites.
    $minimal = Invoke-Prepare 'pinned-minimal' @{ ReaderOnlyQualification = $true; PinGatewayConfig = $true
        ObservationStorageName = $ledger.ObservationStorageName; LaunchLedgerStorageName = $ledger.LaunchLedgerStorageName }
    Assert (((Get-Container (Read-Manifest $minimal.Dir 'gateway')).args -join ' ') -ceq
        "gateway --config /run/vlite/gateway.json --require-reader-only-qualification $pinFlag") 'A minimal pinned render failed.'

    # Encrypted render with a non-default generation: one key, three carriers, secretRef only.
    $encConfig = New-FixtureConfig 'enc' 3
    $enc = Invoke-Prepare 'enc' @{ Encrypted = $true; ConfigPath = $encConfig }
    Assert-OwnerOnly $enc.Dir 'encrypted'
    $names = @(Get-ChildItem -LiteralPath $enc.Dir -File | Sort-Object Name | ForEach-Object Name)
    Assert (($names -join ',') -ceq ($files -join ',')) "The encrypted render wrote other files: $($names -join ',')"
    $keys = @{}
    $manifests = @{}
    foreach ($role in $roles) { $manifests[$role] = Read-Manifest $enc.Dir $role }
    foreach ($role in $carriers) {
        $m = $manifests[$role]
        $keySecrets = @($m.properties.configuration.secrets | Where-Object { ([string]$_.name).Contains('encryption') })
        Assert ($keySecrets.Count -eq 1 -and $keySecrets[0].name -ceq 'encryption-key-g3') "$role has no single encryption-key-g3 secret."
        Assert ($keySecrets[0].value -cmatch '\A[0-9a-f]{64}\z') "$role's key is not 64 lowercase hex characters."
        $keys[$role] = $keySecrets[0].value
        $keyEnv = @((Get-Container $m).env | Where-Object { ([string]$_.name).IndexOf('ENCRYPTION', [StringComparison]::OrdinalIgnoreCase) -ge 0 })
        Assert ($keyEnv.Count -eq 1 -and $keyEnv[0].Count -eq 2 -and $keyEnv[0].name -ceq 'VLITE_ENCRYPTION_KEY_HEX' -and
            $keyEnv[0].secretRef -ceq 'encryption-key-g3') "$role does not read the key as a secretRef VLITE_ENCRYPTION_KEY_HEX."
        # Same shape as the plaintext render plus exactly the key secret and variable: no argv, file or volume.
        $p = $plainManifests[$role]
        $ps = @($p.properties.configuration.secrets | ForEach-Object name) + 'encryption-key-g1'
        $es = @($m.properties.configuration.secrets | ForEach-Object name)
        Assert ((($ps | Sort-Object) -join ',') -ceq ((($es | Sort-Object) -join ',').Replace('-g3', '-g1'))) "$role's secrets differ from plaintext beyond the key."
        $pe = @((Get-Container $p).env | ForEach-Object name) + 'VLITE_ENCRYPTION_KEY_HEX'
        Assert (($pe -join ',') -ceq ((@((Get-Container $m).env | ForEach-Object name)) -join ',')) "$role's env differs from plaintext beyond the key."
        foreach ($part in @('args', 'command', 'volumeMounts')) {
            Assert ((ConvertTo-Json @((Get-Container $p)[$part]) -Depth 10 -Compress) -ceq
                (ConvertTo-Json @((Get-Container $m)[$part]) -Depth 10 -Compress).Replace('-g3', '-g1')) "$role's $part differ from plaintext."
        }
        Assert ((ConvertTo-Json $p.properties.template.volumes -Depth 10 -Compress) -ceq
            (ConvertTo-Json $m.properties.template.volumes -Depth 10 -Compress).Replace('-g3', '-g1')) "$role's volumes differ from plaintext."
    }
    $key = $keys['writer']
    Assert ($keys['reader'] -ceq $key -and $keys['boot-init'] -ceq $key) 'The writer, reader and boot-init Job do not share one key.'
    Assert-KeyCustody $enc $key 'encrypted'
    foreach ($role in @('gateway', 'boot-route')) {
        Assert (-not ((ConvertTo-Json $manifests[$role] -Depth 30) -match 'encryption')) "$role carries encryption key material."
    }
    $summary = [IO.File]::ReadAllText((Join-Path $enc.Dir 'fixture.json')) | ConvertFrom-Json -AsHashtable
    Assert ($summary.encryption.secret -ceq 'encryption-key-g3' -and $summary.encryption.variable -ceq 'VLITE_ENCRYPTION_KEY_HEX' -and
        (@($summary.encryption.roles) -join ',') -ceq 'writer,reader,boot-init') 'The summary does not record the value-free key custody.'
    $encDriver = Import-PowerShellDataFile -LiteralPath (Join-Path $enc.Dir 'driver.psd1')
    Assert ($encDriver.WriterEncrypted -is [bool] -and $encDriver.WriterEncrypted) 'The encrypted driver config lacks WriterEncrypted = $true.'
    Assert ($encDriver.SecretGeneration -eq 3) 'The encrypted driver config lost its generation.'
    # The maintenance driver accepts the rendered custody as-is: no post-render edit.
    $script:writerApp = $manifests['writer']
    $reference = Get-VLiteHaWriterKeyReference $encDriver @()
    Assert ($reference.Variable -ceq 'VLITE_ENCRYPTION_KEY_HEX' -and $reference.SecretRef -ceq 'encryption-key-g3') 'The driver does not read the rendered key reference.'
    $plan = Invoke-VLiteHaMaintenanceStep -Config $encDriver -Step run -OperationId $op
    # Disclosure first: the shape message below prints the plan.
    $count = Get-KeyCount ($plan -join ' ') $key
    Assert ($count -eq 0) "The encrypted dry run discloses the key $count time(s)."
    Assert (($plan -join ' ') -cmatch 'Job secret encryption-key-g3') "The encrypted dry run differs: $($plan -join ' | ')"

    # Every encrypted render draws a fresh key, with the same custody and none of the earlier key.
    $again = Invoke-Prepare 'enc-again' @{ Encrypted = $true; ConfigPath = $encConfig }
    Assert-OwnerOnly $again.Dir 'second encrypted'
    $secondKey = @((Read-Manifest $again.Dir 'writer').properties.configuration.secrets | Where-Object name -ceq 'encryption-key-g3')[0].value
    Assert ($secondKey -cmatch '\A[0-9a-f]{64}\z' -and $secondKey -cne $key) 'A second encrypted render reused the key.'
    Assert-KeyCustody $again $secondKey 'second encrypted'
    foreach ($name in $files) {
        $count = Get-KeyCount ([IO.File]::ReadAllText((Join-Path $again.Dir $name))) $key
        Assert ($count -eq 0) "The second encrypted $name holds the first render's key $count time(s)."
    }

    $binding = '0123456789abcdeffedcba9876543210'
    $bound = Invoke-Prepare 'bound' @{ Encrypted = $true; ConfigPath = (New-FixtureConfig 'bound' 3 "WriterAuthorityBinding = '$binding'") }
    foreach ($role in $roles) {
        $app = Read-Manifest $bound.Dir $role
        $process = Get-Container $app
        $envBinding = @($process.env | Where-Object name -CEQ 'VLITE_FIXTURE_AUTHORITY_BINDING')
        if ($role -ceq 'boot-init') {
            Assert ($envBinding.Count -eq 1 -and $envBinding[0].value -ceq $binding) 'Authority init is not bound to this writer.'
        } elseif ($role -ceq 'writer') {
            Assert ($envBinding.Count -eq 0 -and ($process.args[-2..-1] -join ' ') -ceq "--authority-binding $binding") 'The writer must use the same binding in its revision arguments.'
        } else {
            Assert (-not (ConvertTo-Json $app -Depth 30).Contains($binding)) "Unexpected binding on $role."
        }
    }

    # Planned encrypted compaction opt-in: Config.PlannedMaintenanceCut = $true with -Encrypted reaches
    # driver.psd1 as a real [bool]; key custody is unchanged and only freeze gains --planned-cut.
    $freezeArgs = @{ OperationId = $op; ExpectedEpoch = 4; ExpectedRevision = ('b' * 32) }
    $cutConfig = New-FixtureConfig 'cut' 3 'PlannedMaintenanceCut = $true'
    $cut = Invoke-Prepare 'cut' @{ Encrypted = $true; ConfigPath = $cutConfig }
    Assert-OwnerOnly $cut.Dir 'planned-cut'
    $names = @(Get-ChildItem -LiteralPath $cut.Dir -File | Sort-Object Name | ForEach-Object Name)
    Assert (($names -join ',') -ceq ($files -join ',')) "The planned-cut render wrote other files: $($names -join ',')"
    $cutManifests = @{}
    foreach ($role in $roles) { $cutManifests[$role] = Read-Manifest $cut.Dir $role }
    $cutKey = @($cutManifests['writer'].properties.configuration.secrets | Where-Object name -ceq 'encryption-key-g3')[0].value
    Assert ($cutKey -cmatch '\A[0-9a-f]{64}\z' -and $cutKey -cne $key -and $cutKey -cne $secondKey) 'The planned-cut render did not draw a fresh key.'
    Assert-KeyCustody $cut $cutKey 'planned-cut'
    foreach ($role in $roles) {
        Assert (-not ((ConvertTo-Json $cutManifests[$role] -Depth 30) -match 'planned')) "The planned-cut $role manifest changed."
    }
    $cutDriver = Import-PowerShellDataFile -LiteralPath (Join-Path $cut.Dir 'driver.psd1')
    Assert ($cutDriver.PlannedMaintenanceCut -is [bool] -and $cutDriver.PlannedMaintenanceCut -and
        $cutDriver.WriterEncrypted -is [bool] -and $cutDriver.WriterEncrypted) 'The planned-cut driver config lacks PlannedMaintenanceCut = $true.'
    $script:writerApp = $cutManifests['writer']
    $plan = Invoke-VLiteHaMaintenanceStep -Config $cutDriver -Step freeze @freezeArgs
    $count = Get-KeyCount ($plan -join ' ') $cutKey
    Assert ($count -eq 0) "The planned-cut freeze dry run discloses the key $count time(s)."
    Assert ($plan[0].EndsWith("--expected-revision $('b' * 32) --planned-cut encrypted-v1") -and
        ($plan -join ' ') -cmatch 'encrypted-v1 planned cut') "The planned-cut freeze dry run differs: $($plan -join ' | ')"
    $plan = Invoke-VLiteHaMaintenanceStep -Config $cutDriver -Step run -OperationId $op
    $count = Get-KeyCount ($plan -join ' ') $cutKey
    Assert ($count -eq 0) "The planned-cut run dry run discloses the key $count time(s)."
    Assert (-not ($plan -join ' ').Contains('--planned-cut') -and ($plan -join ' ') -cmatch 'Job secret encryption-key-g3') "The planned-cut run dry run differs: $($plan -join ' | ')"

    # An explicit $false behaves as absent in either mode and stays a [bool] $false.
    foreach ($case in @(@{ Name = 'cut-false-plain'; Args = @{} }, @{ Name = 'cut-false-enc'; Args = @{ Encrypted = $true } })) {
        $path = New-FixtureConfig $case.Name 1 'PlannedMaintenanceCut = $false'
        $render = Invoke-Prepare $case.Name ($case.Args + @{ ConfigPath = $path })
        $driver = Import-PowerShellDataFile -LiteralPath (Join-Path $render.Dir 'driver.psd1')
        Assert ($driver.PlannedMaintenanceCut -is [bool] -and -not $driver.PlannedMaintenanceCut) "$($case.Name) lost PlannedMaintenanceCut = `$false."
        Assert (($driver.ContainsKey('WriterEncrypted') -and $driver.WriterEncrypted) -eq $case.Args.ContainsKey('Encrypted')) "$($case.Name) changed WriterEncrypted."
        $script:writerApp = Read-Manifest $render.Dir 'writer'
        $plan = Invoke-VLiteHaMaintenanceStep -Config $driver -Step freeze @freezeArgs
        Assert (-not ($plan -join ' ').Contains('--planned-cut') -and -not ($plan -join ' ').Contains('planned cut')) "$($case.Name) freeze gained the planned cut: $($plan -join ' | ')"
        if (-not $case.Args.ContainsKey('Encrypted')) {
            foreach ($name in $files) {
                Assert ([IO.File]::ReadAllText((Join-Path $render.Dir $name)) -notmatch 'encryption') "$($case.Name) $name mentions encryption."
            }
        }
    }
    Assert (-not $plainDriver.ContainsKey('PlannedMaintenanceCut') -and -not $encDriver.ContainsKey('PlannedMaintenanceCut')) 'A render without the opt-in set PlannedMaintenanceCut.'

    # A plaintext $true or any non-[bool] value is refused before anything is written.
    foreach ($case in @(
            @{ Name = 'cut-true-plain'; Extra = 'PlannedMaintenanceCut = $true'; Args = @{} },
            @{ Name = 'cut-true-plain-config'; Extra = "PlannedMaintenanceCut = `$true`n    WriterEncrypted = `$true"; Args = @{} },
            @{ Name = 'cut-string-enc'; Extra = "PlannedMaintenanceCut = 'true'"; Args = @{ Encrypted = $true } },
            @{ Name = 'cut-string-plain'; Extra = "PlannedMaintenanceCut = 'false'"; Args = @{} },
            @{ Name = 'cut-int-enc'; Extra = 'PlannedMaintenanceCut = 1'; Args = @{ Encrypted = $true } },
            @{ Name = 'cut-null-enc'; Extra = 'PlannedMaintenanceCut = $null'; Args = @{ Encrypted = $true } },
            @{ Name = 'cut-array-enc'; Extra = 'PlannedMaintenanceCut = @($true)'; Args = @{ Encrypted = $true } })) {
        $path = New-FixtureConfig $case.Name 1 $case.Extra
        $caseArgs = $case.Args + @{ ConfigPath = $path }
        Assert-Throws { Invoke-Prepare $case.Name $caseArgs } $(if ($case.Name -ceq 'cut-true-plain-config') { 'WriterEncrypted' } else { 'PlannedMaintenanceCut' })
        Assert (-not (Test-Path -LiteralPath (Join-Path $root $case.Name))) "$($case.Name) left a render behind."
    }

    # Config custody that disagrees with the mode is refused before anything is written.
    foreach ($case in @(
            @{ Name = 'false-enc'; Extra = 'WriterEncrypted = $false'; Args = @{ Encrypted = $true } },
            @{ Name = 'true-plain'; Extra = 'WriterEncrypted = $true'; Args = @{} },
            @{ Name = 'string-enc'; Extra = "WriterEncrypted = 'true'"; Args = @{ Encrypted = $true } },
            @{ Name = 'string-plain'; Extra = "WriterEncrypted = 'false'"; Args = @{} })) {
        $path = New-FixtureConfig $case.Name 1 $case.Extra
        $caseArgs = $case.Args + @{ ConfigPath = $path }
        Assert-Throws { Invoke-Prepare $case.Name $caseArgs } 'WriterEncrypted'
        Assert (-not (Test-Path -LiteralPath (Join-Path $root $case.Name))) "$($case.Name) left a render behind."
    }

    # A render never reuses a directory, so modes and generations cannot mix.
    $before = Get-TreeState $again.Dir
    Assert-Throws { Invoke-Prepare 'enc-again' @{ ConfigPath = $encConfig } } 'use a new private directory'
    Assert ((Get-TreeState $again.Dir) -ceq $before) 'A refused render changed an existing render.'
    $null = New-Item -ItemType Directory -Path (Join-Path $root 'existing-empty')
    Assert-Throws { Invoke-Prepare 'existing-empty' @{ Encrypted = $true; ConfigPath = $encConfig } } 'use a new private directory'
    Assert (-not @(Get-ChildItem -LiteralPath (Join-Path $root 'existing-empty') -Force).Count) 'A refused render wrote into an existing directory.'
} finally {
    # Remove exactly this run's directory and prove it is gone: a leftover would hold key material.
    try { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction Stop } catch { $cleanupError = $_.Exception.Message }
    if (Test-Path -LiteralPath $root) {
        $cleanupError = "The test directory $root was not removed: $cleanupError"
        [Console]::Error.WriteLine($cleanupError)
    } else { $cleanupError = $null }
}
if ($cleanupError) { throw $cleanupError }
Write-Output 'standalone-fixture prepare tests passed'
