#Requires -Version 7.4
# Offline: renders the actual encrypted, reader-only, causal, ledger-gated
# planned-cut fixture with standalone-fixture\prepare.ps1 into a temporary
# private directory and checks New-VLiteHaInstalledRender's synthetic installed
# variant of its five manifests. Every key, bundle and bootstrap is a synthetic
# placeholder. No Azure command, network call or operational file is used.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'standalone-fixture\installed-render.ps1')
. (Join-Path $PSScriptRoot 'standalone-fixture\gateway-snapshot.ps1')
function Assert($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Copy-Recording($Value) { return , (ConvertFrom-Json -AsHashtable -InputObject (ConvertTo-Json -InputObject $Value -Depth 100)) }
function Get-Count([string]$Text, [string]$Value) { [regex]::Matches($Text, [regex]::Escape($Value), 'IgnoreCase').Count }
$refusal = 'installed_render_refused: invalid, incomplete, or contradictory input; details withheld.'

$roles = @('writer', 'reader', 'gateway', 'boot-init', 'boot-route')
# Independent vectors recorded in tenant-installer-profile.test.ps1 and
# standalone-writer-inventory.test.ps1, not this renderer's naming code.
$operation = '4f45fe64ed14eceaad0152bd54e6d216'
$otherOperation = '759f0e134a992c669853206386126dec'
$session = '0f8fad5b-d9cb-469f-a165-70867728950e'
$keyName = 's68757e46f6f4c315-g1'; $bundleName = 'bf89ad9a52ea90908-g1'
$installedKey = 'c3' * 32
$seedBundle = '{"synthetic":"seed-bundle-never-print"}'
$installedBootstrap = "#!/bin/bash`nset -euo pipefail`n# synthetic installed bootstrap placeholder`n"

$prepare = Join-Path $PSScriptRoot 'standalone-fixture\prepare.ps1'
$shipped = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'standalone-fixture\config.psd1'))
$root = Join-Path ([IO.Path]::GetTempPath()) "vlite-installed-render-$([Guid]::NewGuid().ToString('N'))"
$cleanupError = $null
New-Item -ItemType Directory -Path $root | Out-Null
try {
    $signing = Join-Path $root 'sk'; $publicKeys = Join-Path $root 'pk.json'
    [IO.File]::WriteAllText($signing, 'synthetic-signing-seed')
    [IO.File]::WriteAllText($publicKeys, '{"keys":[]}')
    # The designated planned cut: a copy of the shipped generation-1 config with the opt-in.
    $configText = $shipped.Replace('    # Fixture-only keys', "    PlannedMaintenanceCut = `$true`n    # Fixture-only keys")
    Assert ($configText -cne $shipped -and $shipped.Contains('SecretGeneration = 1;')) 'The shipped fixture config changed shape.'
    $configPath = Join-Path $root 'config.psd1'
    [IO.File]::WriteAllText($configPath, $configText)
    $out = Join-Path $root 'render'
    $obs = 'ha-sa-46b476-obs'; $starts = 'ha-sa-46b476-starts'
    & $prepare -Image ('vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('ab' * 32)) -Location 'westus2' `
        -SubnetId '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-delivery-1212-46b476/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet' `
        -EnvironmentDomain 'example.westus2.azurecontainerapps.io' -SigningKeyFile $signing -PublicKeyBundleFile $publicKeys `
        -OutDir $out -NfsShareName 'ha-sa-test-share' -NfsStorageName 'ha-sa-test-nfs' -ConfigPath $configPath `
        -Encrypted -ReaderOnlyQualification -CausalWriter -ObservationStorageName $obs -LaunchLedgerStorageName $starts *>&1 | Out-Null
    $config = Import-PowerShellDataFile -LiteralPath (Join-Path $out 'driver.psd1')
    Assert ($config.PlannedMaintenanceCut -is [bool] -and $config.PlannedMaintenanceCut -and $config.WriterEncrypted -is [bool] -and
        $config.WriterEncrypted -and $config.SecretGeneration -eq 1) 'prepare.ps1 did not render the designated planned cut.'
    $manifests = [ordered]@{}
    foreach ($role in $roles) {
        $manifests[$role] = [IO.File]::ReadAllText((Join-Path $out "$role.json")) | ConvertFrom-Json -AsHashtable
    }
    $prepared = @($manifests.writer.properties.configuration.secrets | Where-Object name -CEQ 'encryption-key-g1')[0].value
    Assert ($prepared -cmatch '\A[0-9a-f]{64}\z' -and $prepared -cne $installedKey) 'The prepare render must carry its own generated key.'
    $preparedBootstrap = @($manifests['boot-init'].properties.configuration.secrets | Where-Object name -CEQ 'bootstrap-script')[0].value
    Assert ($preparedBootstrap -is [string] -and $preparedBootstrap.Length -gt 0) 'The prepare render must carry its bootstrap script.'

    $script:call = @{
        Config = $config; Manifests = $manifests; SessionId = $session; OperationId = $operation
        EncryptionKeyHex = $installedKey; BundleJson = $seedBundle; InstalledBootstrap = $installedBootstrap
    }
    function Get-InputState { ConvertTo-Json -InputObject @($script:call.Config, $script:call.Manifests) -Depth 100 -Compress }
    $inputState = Get-InputState
    function Copy-Call {
        $a = @{} + $script:call
        # Type-preserving copy: a JSON round trip would turn the driver's [int] values into [long].
        $a.Config = ConvertTo-VLiteGatewayInventoryObject $script:call.Config
        $a.Manifests = [ordered]@{}
        foreach ($role in $roles) { $a.Manifests[$role] = Copy-Recording $script:call.Manifests[$role] }
        return $a
    }
    function Assert-Refused([string]$Label, [scriptblock]$Change) {
        $a = Copy-Call
        & $Change $a
        $before = ConvertTo-Json -InputObject $a -Depth 100 -Compress
        $errorText = $null
        try { New-VLiteHaInstalledRender @a | Out-Null } catch { $errorText = $_.Exception.Message }
        Assert ($errorText -ceq $refusal) "Expected the fixed refusal: $Label (received: $errorText)"
        Assert ([string]::Equals($before, (ConvertTo-Json -InputObject $a -Depth 100 -Compress), [StringComparison]::Ordinal)) "A refusal changed the caller's inputs: $Label"
    }

    # The independent expectation: the installed contract applied by hand to the
    # prepared manifests (as standalone-writer-inventory.test.ps1's ConvertTo-InstalledWriter).
    function ConvertTo-ExpectedInstalled($Manifest, [switch]$Seed, $Bootstrap) {
        $m = Copy-Recording $Manifest
        $t = $m.properties.template; $main = $t.containers[0]; $c = $m.properties.configuration
        $m.tags['vlite-session'] = $session
        $keys = @($c.secrets | Where-Object name -CEQ 'encryption-key-g1')
        $vars = @($main.env | Where-Object name -CEQ 'VLITE_ENCRYPTION_KEY_HEX')
        if ($keys.Count) {
            Assert ($keys.Count -eq 1 -and $vars.Count -eq 1) 'Unexpected prepared key custody.'
            $keys[0].name = $keyName; $keys[0].value = $installedKey; $vars[0].secretRef = $keyName
        }
        if ($null -ne $Bootstrap) {
            $scripts = @($c.secrets | Where-Object name -CEQ 'bootstrap-script')
            Assert ($scripts.Count -eq 1) 'Unexpected prepared bootstrap.'
            $scripts[0].value = $Bootstrap
        }
        if ($Seed) {
            $mount = @($main.volumeMounts | Where-Object mountPath -CEQ '/data')
            Assert ($mount.Count -eq 1 -and $mount[0].volumeName -ceq 'vlite-data' -and -not $t.Contains('initContainers')) 'Unexpected prepared seed carrier.'
            $c.secrets += @(@{ name = $bundleName; value = $seedBundle })
            $t.volumes += @(@{ name = 'seed-install'; storageType = 'Secret'; secrets = @(@{ secretRef = $bundleName; path = 'bundle.json' }) })
            $t.initContainers = @(@{ name = 'seed-install'; image = $main.image; command = @('/usr/local/bin/vlite-server')
                    args = @('tenant-deployment', 'seed-install', '--operation', $operation); resources = $main.resources
                    env = @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = $keyName })
                    volumeMounts = @($mount[0], @{ volumeName = 'seed-install'; mountPath = '/run/vlite-seed' }) })
        }
        return , (Copy-Recording $m)
    }

    # Accepted: exactly the five roles, each the installed variant of its input.
    $result = New-VLiteHaInstalledRender @call
    Assert ((Get-InputState) -ceq $inputState) 'The renderer changed its inputs.'
    Assert ($result -is [Collections.IDictionary] -and (@($result.Keys) -join ',') -ceq ($roles -join ',')) 'The result must hold exactly the five roles in order.'
    foreach ($role in $roles) {
        Assert ($result[$role] -is [Collections.IDictionary] -and -not [object]::ReferenceEquals($result[$role], $manifests[$role]) -and
            -not [object]::ReferenceEquals($result[$role].properties, $manifests[$role].properties)) "The $role result shares the caller's manifest."
    }
    $expected = [ordered]@{
        writer = ConvertTo-ExpectedInstalled $manifests.writer -Seed
        reader = ConvertTo-ExpectedInstalled $manifests.reader
        gateway = ConvertTo-ExpectedInstalled $manifests.gateway
        'boot-init' = ConvertTo-ExpectedInstalled $manifests['boot-init'] -Seed -Bootstrap $installedBootstrap
        'boot-route' = ConvertTo-ExpectedInstalled $manifests['boot-route']
    }
    foreach ($role in $roles) {
        Assert (Test-VLiteGatewayInventoryEqual $result[$role] $expected[$role]) "The installed $role differs from the installed contract."
        Assert ($result[$role].tags['vlite-session'] -ceq $session) "The installed $role lacks the session tag."
    }
    # Role isolation and custody, value-free: the prepared key leaves every role,
    # the supplied key reaches only its three carriers, the bundle only two.
    foreach ($role in $roles) {
        $text = ConvertTo-Json $result[$role] -Depth 100
        $carrier = $role -in 'writer', 'reader', 'boot-init'
        $seed = $role -in 'writer', 'boot-init'
        Assert ((Get-Count $text $prepared) -eq 0 -and -not $text.Contains('encryption-key-g1')) "The installed $role keeps the prepared key."
        Assert ((Get-Count $text $installedKey) -eq [int]$carrier -and $text.Contains($keyName) -eq $carrier) "Unexpected key custody on $role."
        Assert ($text.Contains($bundleName) -eq $seed -and $text.Contains('seed-bundle-never-print') -eq $seed -and
            $text.Contains('seed-install') -eq $seed) "Unexpected bundle custody on $role."
        Assert ($text.Contains('synthetic installed bootstrap placeholder') -eq ($role -ceq 'boot-init')) "Unexpected bootstrap on $role."
        $template = $result[$role].properties.template
        Assert (@($template.containers).Count -eq 1 -and
            -not @($template.containers[0].volumeMounts | Where-Object volumeName -CEQ 'seed-install').Count) "The $role main container mounts the bundle."
        if ($seed) {
            Assert (@($template.initContainers).Count -eq 1 -and $template.initContainers[0].image -ceq $config.Image) "The installed $role lacks one pinned seed init."
        } else {
            Assert (-not $template.Contains('initContainers')) "An init container leaked to $role."
        }
    }
    $boot = @($result['boot-init'].properties.configuration.secrets | Where-Object name -CEQ 'bootstrap-script')
    Assert ($boot.Count -eq 1 -and $boot[0].value -ceq $installedBootstrap) 'boot-init does not run the installed bootstrap.'
    $route = @($result['boot-route'].properties.configuration.secrets | Where-Object name -CEQ 'bootstrap-script')
    Assert ($route.Count -eq 1 -and $route[0].value -ceq $preparedBootstrap) 'boot-route bootstrap must stay as prepared.'

    # The installed writer is the writer inventory's own installed expectation.
    $binding = New-VLiteWriterInstalledBinding $operation $session
    Assert ($binding.keyName -ceq $keyName -and $binding.bundleName -ceq $bundleName) 'The inventory naming changed.'
    $suffix = $result.writer.properties.template.revisionSuffix
    $inventory = New-VLiteWriterInventoryExpected (Copy-Recording $result.writer) (ConvertTo-VLiteGatewayInventoryObject $config) $suffix $obs $starts $binding
    Assert (Test-VLiteGatewayInventoryEqual $result.writer $inventory) 'The installed writer differs from New-VLiteWriterInventoryExpected.'
    $plainInventory = New-VLiteWriterInventoryExpected (Copy-Recording $manifests.writer) (ConvertTo-VLiteGatewayInventoryObject $config) $suffix $obs $starts $null
    Assert (Test-VLiteGatewayInventoryEqual $manifests.writer $plainInventory) 'The prepared writer must equal its inventory expectation.'

    # ... and the existing writer inventory accepts a recording of it.
    $render = $result.writer
    $revisionName = "$($config.WriterName)--$suffix"
    $appId = "/subscriptions/$($config.SubscriptionId)/resourceGroups/$($config.ResourceGroup)/providers/Microsoft.App/containerApps/$($config.WriterName)"
    $app = Copy-Recording $render
    $app.id = $appId
    $app.properties.provisioningState = 'Succeeded'
    $app.properties.latestRevisionName = $revisionName
    $app.properties.latestReadyRevisionName = $revisionName
    $app.properties.configuration.ingress.fqdn = "$($config.WriterName).internal.example.westus2.azurecontainerapps.io"
    $app.properties.configuration.ingress.traffic = @(@{ revisionName = $revisionName; weight = 100 })
    $app.properties.configuration.secrets = @($render.properties.configuration.secrets | ForEach-Object { @{ name = $_.name } })
    $revision = @{ id = "$appId/revisions/$revisionName"; name = $revisionName; properties = @{
            active = $true; replicas = 1; healthState = 'Healthy'; runningState = 'Running'
            provisioningState = 'Provisioned'; template = (Copy-Recording $render.properties.template)
        } }
    $replicaName = "$revisionName-sample"
    $replica = @{ name = $replicaName; id = "$($revision.id)/replicas/$replicaName"; properties = @{
            runningState = 'Running'; containers = @(@{ name = 'vlite'; runningState = 'Running'; ready = $true; started = $true; restartCount = 2 })
        } }
    $snapshot = Get-VLiteHaStandaloneGatewaySnapshot -SubscriptionId $config.SubscriptionId -ResourceGroup $config.ResourceGroup `
        -GatewayName $config.WriterName -Get {
            param($url)
            switch (([uri]$url).AbsolutePath) {
                $appId { $app }
                "$appId/revisions" { @{ value = @($revision) } }
                "$($revision.id)/replicas" { @{ value = @($replica) } }
                default { throw 'Unexpected snapshot request' }
            }
        }
    $writerInventory = Test-VLiteHaStandaloneWriterInventory @snapshot -Render $render -Config $config -ExpectedImage $config.Image `
        -ExpectedRevision $revisionName -ObservationStorageName $obs -LaunchLedgerStorageName $starts `
        -ExpectedOperationId $operation -ExpectedSessionId $session
    Assert ($writerInventory.status -ceq 'InstalledWriterSnapshotMatchesRender' -and $writerInventory.installedSeedInit -eq $true -and
        $writerInventory.secretContentsProven -eq $false) 'The writer inventory does not accept the installed render.'

    # ... and the gateway inventory binds the installed gateway's session tag exactly.
    $gw = $result.gateway
    $gwId = "/subscriptions/$($config.SubscriptionId)/resourceGroups/$($config.ResourceGroup)/providers/Microsoft.App/containerApps/$($config.GatewayName)"
    $gwName = "$($config.GatewayName)--$suffix"
    $gwApp = Copy-Recording $gw
    $gwApp.id = $gwId
    $gwApp.properties.provisioningState = 'Succeeded'
    $gwApp.properties.latestRevisionName = $gwName
    $gwApp.properties.latestReadyRevisionName = $gwName
    $gwApp.properties.configuration.ingress.fqdn = 'gateway.example.invalid'
    $gwApp.properties.configuration.secrets = @($gw.properties.configuration.secrets | ForEach-Object { @{ name = $_.name } })
    $gwRevision = Copy-Recording $revision
    $gwRevision.name = $gwName
    $gwRevision.id = "$gwId/revisions/$gwName"
    $gwRevision.properties.template = Copy-Recording $gw.properties.template
    $gwRevision.properties.replicas = 2
    $members = @(foreach ($i in 1, 2) {
            $member = Copy-Recording $replica
            $member.name = "$gwName-sample$i"
            $member.id = "$($gwRevision.id)/replicas/$($member.name)"
            $member
        })
    $gatewayInventory = Test-VLiteHaStandaloneGatewayInventory -App $gwApp -Revisions @{ value = @($gwRevision) } `
        -ReplicaInventories @(@{ revisionName = $gwName; inventory = @{ value = $members } }) -Render $gw -Config $config `
        -ExpectedImage $config.Image -ExpectedRevision $gwName -ExpectedFqdn 'gateway.example.invalid' `
        -ObservationStorageName $obs -LaunchLedgerStorageName $starts -ExpectedSessionId $session
    Assert ($gatewayInventory.sessionTagBound -eq $true -and $gatewayInventory.minimumLaunches.Count -eq 2) 'The gateway inventory does not accept the installed gateway.'

    # Deterministic and bound to its operation.
    Assert (Test-VLiteGatewayInventoryEqual (New-VLiteHaInstalledRender @call) $result) 'The same inputs must render the same manifests.'
    $other = @{} + $call; $other.OperationId = $otherOperation
    $otherResult = New-VLiteHaInstalledRender @other
    $otherBinding = New-VLiteWriterInstalledBinding $otherOperation $session
    Assert (Test-VLiteGatewayInventoryEqual $otherResult.writer (New-VLiteWriterInventoryExpected (Copy-Recording $otherResult.writer) `
                (ConvertTo-VLiteGatewayInventoryObject $config) $suffix $obs $starts $otherBinding)) 'Another operation must give its own installed writer.'
    $otherText = ConvertTo-Json $otherResult -Depth 100
    Assert (-not $otherText.Contains($keyName) -and -not $otherText.Contains($bundleName) -and -not $otherText.Contains($operation) -and
        $otherText.Contains($otherBinding.keyName)) 'Another operation reused this operation''s names.'
    Assert ((Get-InputState) -ceq $inputState) 'Accepted renders changed the inputs.'

    # Refused, with one fixed value-free error, leaving the inputs as they were.
    # The harness's unchanged copies are accepted, so each refusal is its change's.
    $baseline = Copy-Call
    Assert (Test-VLiteGatewayInventoryEqual (New-VLiteHaInstalledRender @baseline) $result) 'The refusal harness copies must be accepted.'
    # Supplied values.
    foreach ($bad in @($null, '', '4F45FE64ED14ECEAAD0152BD54E6D216', '4f45fe64ed14eceaad0152bd54e6d21', ($operation + "`n"), 7)) {
        Assert-Refused 'operation' { param($a) $a.OperationId = $bad }
    }
    foreach ($bad in @($null, '', '0F8FAD5B-D9CB-469F-A165-70867728950E', '{0f8fad5b-d9cb-469f-a165-70867728950e}', '0f8fad5bd9cb469fa16570867728950e')) {
        Assert-Refused 'session' { param($a) $a.SessionId = $bad }
    }
    foreach ($bad in @($null, '', ('C3' * 32), ('c3' * 31), ('c3' * 33), ('g3' * 32), @($installedKey))) {
        Assert-Refused 'key' { param($a) $a.EncryptionKeyHex = $bad }
    }
    foreach ($bad in @($null, '', ('x' * 65537), @($seedBundle), 1)) {
        Assert-Refused 'bundle' { param($a) $a.BundleJson = $bad }
    }
    foreach ($bad in @($null, '', " `n", @($installedBootstrap))) {
        Assert-Refused 'bootstrap' { param($a) $a.InstalledBootstrap = $bad }
    }
    Assert-Refused 'missing manifests' { param($a) $a.Manifests = $null }
    Assert-Refused 'manifest list' { param($a) $a.Manifests = @($a.Manifests.Values) }
    Assert-Refused 'missing role' { param($a) $a.Manifests.Remove('boot-route') }
    Assert-Refused 'extra role' { param($a) $a.Manifests['maintenance'] = Copy-Recording $a.Manifests['boot-route'] }
    Assert-Refused 'case-variant role' {
        param($a)
        $renamed = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
        foreach ($role in $roles) { $renamed[$(if ($role -ceq 'writer') { 'Writer' } else { $role })] = $a.Manifests[$role] }
        $a.Manifests = $renamed
    }
    Assert-Refused 'null role' { param($a) $a.Manifests['reader'] = $null }

    # The designated generation-1 encrypted planned-cut config.
    Assert-Refused 'missing config' { param($a) $a.Config = $null }
    Assert-Refused 'config list' { param($a) $a.Config = @($a.Config) }
    Assert-Refused 'generation 2' { param($a) $a.Config.SecretGeneration = 2 }
    Assert-Refused 'generation string' { param($a) $a.Config.SecretGeneration = '1' }
    Assert-Refused 'no planned cut' { param($a) $a.Config.Remove('PlannedMaintenanceCut') }
    Assert-Refused 'planned cut off' { param($a) $a.Config.PlannedMaintenanceCut = $false }
    Assert-Refused 'planned cut string' { param($a) $a.Config.PlannedMaintenanceCut = 'true' }
    Assert-Refused 'plaintext config' { param($a) $a.Config.Remove('WriterEncrypted') }
    Assert-Refused 'plaintext flag' { param($a) $a.Config.WriterEncrypted = $false }
    Assert-Refused 'other deployment' { param($a) $a.Config.DeploymentId = 'ha-sa-46b477' }
    Assert-Refused 'other writer identity' { param($a) $a.Config.WriterIdentityId = $a.Config.WriterIdentityId + 'x' }
    foreach ($role in 'reader', 'gateway') {
        Assert-Refused "different $role identity with matching manifest" {
            param($a)
            $identity = $a.Config.WriterIdentityId + 'x'
            $a.Config["${role}IdentityId"] = $identity
            $app = $a.Manifests[$role]
            $app.identity.userAssignedIdentities = @{ $identity = @{} }
            $app.properties.configuration.registries[0].identity = $identity
        }
    }
    Assert-Refused 'other image' { param($a) $a.Config.Image = 'vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('cd' * 32) }
    Assert-Refused 'other environment' { param($a) $a.Config.Environment = 'vlite-ha-env-other' }

    # Names and identities.
    Assert-Refused 'renamed writer' { param($a) $a.Manifests.writer.name = 'ha-sa-w-other' }
    Assert-Refused 'swapped roles' { param($a) $w = $a.Manifests.writer; $a.Manifests.writer = $a.Manifests.reader; $a.Manifests.reader = $w }
    Assert-Refused 'writer identity' {
        param($a) $a.Manifests.writer.identity.userAssignedIdentities = @{ ($a.Config.WriterIdentityId + 'x') = @{} }
    }
    Assert-Refused 'reader tag' { param($a) $a.Manifests.reader.tags.vliteHaRole = 'writer' }
    Assert-Refused 'session pre-tagged' { param($a) $a.Manifests.gateway.tags['vlite-session'] = $session }
    Assert-Refused 'production gateway' { param($a) $a.Manifests.gateway.tags.Remove('vliteHaFixture') }
    Assert-Refused 'writer environment case' {
        param($a) $a.Manifests.writer.properties.managedEnvironmentId = $a.Manifests.writer.properties.managedEnvironmentId.ToUpperInvariant()
    }
    Assert-Refused 'mixed revision' { param($a) $a.Manifests.reader.properties.template.revisionSuffix = 'g1-000000000000' }
    Assert-Refused 'renamed init job' { param($a) $a.Manifests['boot-init'].name = 'ha-sa-other-init' }
    Assert-Refused 'route job suffix' { param($a) $a.Manifests['boot-route'].name = 'ha-sa-boot-init' }
    Assert-Refused 'job identity' {
        param($a) $a.Manifests['boot-route'].identity.userAssignedIdentities = @{ ($a.Config.WriterIdentityId + 'x') = @{} }
    }
    Assert-Refused 'job environment' { param($a) $a.Manifests['boot-init'].properties.environmentId += 'x' }
    Assert-Refused 'job tag' { param($a) $a.Manifests['boot-init'].tags.vliteHaRole = 'writer' }
    Assert-Refused 'job retry' { param($a) $a.Manifests['boot-init'].properties.configuration.replicaRetryLimit = 1 }
    Assert-Refused 'route url' {
        param($a) $c = $a.Manifests['boot-route'].properties.template.containers[0]; $c.args[4] = $c.args[4].Replace($a.Config.ReaderName, 'ha-sa-r-other')
    }
    Assert-Refused 'job archive target' {
        param($a) @($a.Manifests['boot-init'].properties.configuration.secrets | Where-Object name -CEQ 'archive-target-g1')[0].value = '{}'
    }
    Assert-Refused 'reader archive target differs' {
        param($a) ($a.Manifests.reader.properties.configuration.secrets | Where-Object name -CEQ 'archive-target-g1').value = '{}'
    }
    Assert-Refused 'gateway control target differs' {
        param($a) ($a.Manifests.gateway.properties.configuration.secrets | Where-Object name -CEQ 'control-target-g1').value = '{}'
    }
    Assert-Refused 'all roles point at a different control target' {
        param($a)
        foreach ($role in $roles) { ($a.Manifests[$role].properties.configuration.secrets | Where-Object name -CEQ 'control-target-g1').value = '{}' }
    }
    Assert-Refused 'gateway verification bundle differs' {
        param($a) ($a.Manifests.gateway.properties.configuration.secrets | Where-Object name -CEQ 'verify-g1').value = '{"other":1}'
    }
    Assert-Refused 'all roles use a foreign revision format' {
        param($a)
        foreach ($role in 'writer', 'gateway', 'reader') { $a.Manifests[$role].properties.template.revisionSuffix = 'g2-other' }
    }
    Assert-Refused 'missing bootstrap' {
        param($a) $c = $a.Manifests['boot-init'].properties.configuration; $c.secrets = @($c.secrets | Where-Object name -CNE 'bootstrap-script')
    }

    # The strict gateway.
    Assert-Refused 'gateway not strict' {
        param($a) $c = $a.Manifests.gateway.properties.template.containers[0]; $c.args = @($c.args | Where-Object { $_ -cne '--require-reader-only-qualification' })
    }
    Assert-Refused 'gateway read policy' {
        param($a)
        $s = @($a.Manifests.gateway.properties.configuration.secrets | Where-Object name -CEQ 'gateway-config-g1')[0]
        $document = ConvertFrom-Json -AsHashtable $s.value; $document.Remove('read_policy')
        $s.value = ConvertTo-Json $document -Depth 10 -Compress
    }
    Assert-Refused 'gateway duplicate policy key' {
        param($a)
        $s = @($a.Manifests.gateway.properties.configuration.secrets | Where-Object name -CEQ 'gateway-config-g1')[0]
        $s.value = $s.value.Substring(0, $s.value.Length - 1) + ',"READ_POLICY":"any"}'
    }

    # Observation and launch-ledger bindings.
    Assert-Refused 'writer observation storage' {
        param($a) @($a.Manifests.writer.properties.template.volumes | Where-Object name -CEQ 'cutover-receipts')[0].storageName = 'ha-sa-foreign-obs'
    }
    Assert-Refused 'gateway ledger storage' {
        param($a) @($a.Manifests.gateway.properties.template.volumes | Where-Object name -CEQ 'cutover-starts')[0].storageName = 'ha-sa-foreign-starts'
    }
    Assert-Refused 'writer ledger removed' {
        param($a)
        $t = $a.Manifests.writer.properties.template; $c = $t.containers[0]
        $t.volumes = @($t.volumes | Where-Object name -CNE 'cutover-starts')
        $c.volumeMounts = @($c.volumeMounts | Where-Object volumeName -CNE 'cutover-starts')
        $c.command = @($c.command | Where-Object { $_ -cne '--require-launch-ledger' })
    }
    Assert-Refused 'writer not causal' {
        param($a) $c = $a.Manifests.writer.properties.template.containers[0]; $c.command = @($c.command | Where-Object { $_ -cne '--causal-writer' })
    }
    Assert-Refused 'reader observed' {
        param($a)
        $t = $a.Manifests.reader.properties.template
        $t.volumes += @(@{ name = 'cutover-receipts'; storageType = 'NfsAzureFile'; storageName = $obs })
    }

    # Key custody and role isolation of the prepared render.
    Assert-Refused 'plaintext writer' {
        param($a)
        $c = $a.Manifests.writer.properties.configuration; $c.secrets = @($c.secrets | Where-Object name -CNE 'encryption-key-g1')
        $m = $a.Manifests.writer.properties.template.containers[0]; $m.env = @($m.env | Where-Object name -CNE 'VLITE_ENCRYPTION_KEY_HEX')
    }
    Assert-Refused 'reader key differs' {
        param($a) @($a.Manifests.reader.properties.configuration.secrets | Where-Object name -CEQ 'encryption-key-g1')[0].value = 'd4' * 32
    }
    Assert-Refused 'init job key differs' {
        param($a) @($a.Manifests['boot-init'].properties.configuration.secrets | Where-Object name -CEQ 'encryption-key-g1')[0].value = 'd4' * 32
    }
    Assert-Refused 'key on gateway' {
        param($a)
        $a.Manifests.gateway.properties.configuration.secrets += @(@{ name = 'encryption-key-g1'; value = $prepared })
        $a.Manifests.gateway.properties.template.containers[0].env += @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = 'encryption-key-g1' })
    }
    Assert-Refused 'key on route job' {
        param($a)
        $a.Manifests['boot-route'].properties.configuration.secrets += @(@{ name = 'encryption-key-g1'; value = $prepared })
        $a.Manifests['boot-route'].properties.template.containers[0].env += @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = 'encryption-key-g1' })
    }
    Assert-Refused 'bundle on reader' { param($a) $a.Manifests.reader.properties.configuration.secrets += @(@{ name = $bundleName; value = $seedBundle }) }
    Assert-Refused 'installed key already present' {
        param($a) @($a.Manifests.writer.properties.configuration.secrets | Where-Object name -CEQ 'encryption-key-g1')[0].name = $keyName
    }
    Assert-Refused 'writer pre-installed init' {
        param($a) $a.Manifests.writer.properties.template.initContainers = @(@{ name = 'seed-install'; image = $a.Config.Image })
    }
    Assert-Refused 'writer empty init list' { param($a) $a.Manifests.writer.properties.template.initContainers = @() }
    Assert-Refused 'init job pre-installed init' {
        param($a) $a.Manifests['boot-init'].properties.template.initContainers = @(@{ name = 'seed-install'; image = $a.Config.Image })
    }
    Assert-Refused 'writer data mount' {
        param($a) @($a.Manifests.writer.properties.template.containers[0].volumeMounts | Where-Object volumeName -CEQ 'vlite-data')[0].mountPath = '/data2'
    }
    Assert-Refused 'init job data mount' {
        param($a) @($a.Manifests['boot-init'].properties.template.containers[0].volumeMounts | Where-Object volumeName -CEQ 'vlite-data')[0].mountPath = '/seed'
    }
    Assert-Refused 'init job image' { param($a) $a.Manifests['boot-init'].properties.template.containers[0].image = 'vlitehaq121346b476.azurecr.io/other@sha256:' + ('ef' * 32) }
    Assert-Refused 'reader secret case variant' {
        param($a) $a.Manifests.reader.properties.configuration.secrets += @(@{ name = 'ENCRYPTION-KEY-G1'; value = $prepared })
    }
    Assert-Refused 'extra secret field' {
        param($a) @($a.Manifests.writer.properties.configuration.secrets | Where-Object name -CEQ 'encryption-key-g1')[0].keyVaultUrl = 'https://example.invalid/'
    }

    # Opt-in synthetic writer hold after exit: selected only by -HoldAfterWriterExit, never
    # inferred from the manifests. The installed writer keeps the flag; no other role changes.
    $hold = '--hold-after-writer-exit'
    $holdOut = Join-Path $root 'hold-render'
    & $prepare -Image ('vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('ab' * 32)) -Location 'westus2' `
        -SubnetId '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-delivery-1212-46b476/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet' `
        -EnvironmentDomain 'example.westus2.azurecontainerapps.io' -SigningKeyFile $signing -PublicKeyBundleFile $publicKeys `
        -OutDir $holdOut -NfsShareName 'ha-sa-test-share' -NfsStorageName 'ha-sa-test-nfs' -ConfigPath $configPath `
        -Encrypted -ReaderOnlyQualification -CausalWriter -ObservationStorageName $obs -LaunchLedgerStorageName $starts -HoldAfterWriterExit *>&1 | Out-Null
    $holdConfig = Import-PowerShellDataFile -LiteralPath (Join-Path $holdOut 'driver.psd1')
    $holdManifests = [ordered]@{}
    foreach ($role in $roles) {
        $holdManifests[$role] = [IO.File]::ReadAllText((Join-Path $holdOut "$role.json")) | ConvertFrom-Json -AsHashtable
    }
    $holdCommand = @($manifests.writer.properties.template.containers[0].command) + $hold
    Assert ((@($holdManifests.writer.properties.template.containers[0].command) -join ' ') -ceq ($holdCommand -join ' ')) 'Unexpected prepared holding writer.'
    $holdCall = @{} + $call
    $holdCall.Config = $holdConfig; $holdCall.Manifests = $holdManifests
    $held = New-VLiteHaInstalledRender @holdCall -HoldAfterWriterExit
    $heldExpected = [ordered]@{
        writer = ConvertTo-ExpectedInstalled $holdManifests.writer -Seed
        reader = ConvertTo-ExpectedInstalled $holdManifests.reader
        gateway = ConvertTo-ExpectedInstalled $holdManifests.gateway
        'boot-init' = ConvertTo-ExpectedInstalled $holdManifests['boot-init'] -Seed -Bootstrap $installedBootstrap
        'boot-route' = ConvertTo-ExpectedInstalled $holdManifests['boot-route']
    }
    Assert ((@($held.Keys) -join ',') -ceq ($roles -join ',')) 'The holding result must hold exactly the five roles in order.'
    foreach ($role in $roles) {
        Assert (Test-VLiteGatewayInventoryEqual $held[$role] $heldExpected[$role]) "The installed holding $role differs from the installed contract."
    }
    Assert ((@($held.writer.properties.template.containers[0].command) -join ' ') -ceq ($holdCommand -join ' ')) 'The installed writer must keep the hold flag.'
    Assert (-not (ConvertTo-Json $result -Depth 100).Contains($hold)) 'The default installed render must not hold.'
    $explicitDefault = @{} + $call
    Assert (-not (ConvertTo-Json (New-VLiteHaInstalledRender @explicitDefault -HoldAfterWriterExit:$false) -Depth 100).Contains($hold)) 'An explicit false switch is the default.'

    function Use-HoldRender($a) {
        $a.Config = ConvertTo-VLiteGatewayInventoryObject $holdConfig
        $a.Manifests = [ordered]@{}
        foreach ($role in $roles) { $a.Manifests[$role] = Copy-Recording $holdManifests[$role] }
    }
    Assert-Refused 'holding manifests without the switch' { param($a) Use-HoldRender $a }
    Assert-Refused 'holding manifests with a false switch' { param($a) Use-HoldRender $a; $a.HoldAfterWriterExit = $false }
    Assert-Refused 'switch on default manifests' { param($a) $a.HoldAfterWriterExit = $true }
    foreach ($bad in @(
            (@($holdCommand[0..4]) + $hold + '--causal-writer'),
            (@($holdCommand[0..4]) + $hold),
            ($holdCommand + $hold),
            (@($holdCommand[0..5]) + '--Hold-After-Writer-Exit'))) {
        Assert-Refused "misplaced holding writer flag $($bad[4..($bad.Count - 1)] -join ' ')" {
            param($a) Use-HoldRender $a; $a.HoldAfterWriterExit = $true; $a.Manifests.writer.properties.template.containers[0].command = $bad
        }
    }
    Assert-Refused 'hold flag on the gateway' {
        param($a) Use-HoldRender $a; $a.HoldAfterWriterExit = $true; $a.Manifests.gateway.properties.template.containers[0].command += $hold
    }
    Assert-Refused 'hold flag in writer arguments' {
        param($a) Use-HoldRender $a; $a.HoldAfterWriterExit = $true; $a.Manifests.writer.properties.template.containers[0].args += $hold
    }

    # ITEM-010 opt-in synthetic gateway configuration pin: selected only by -PinGatewayConfig,
    # never inferred from the manifests. The installed gateway keeps the trailing flag and the
    # plain SHA-256 of its own unchanged gateway-config bytes; no other role changes.
    $pinFlag = '--require-gateway-config-pin'; $pinName = 'VLITE_GATEWAY_CONFIG_SHA256'
    $pinOut = Join-Path $root 'pin-render'
    & $prepare -Image ('vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('ab' * 32)) -Location 'westus2' `
        -SubnetId '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-delivery-1212-46b476/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet' `
        -EnvironmentDomain 'example.westus2.azurecontainerapps.io' -SigningKeyFile $signing -PublicKeyBundleFile $publicKeys `
        -OutDir $pinOut -NfsShareName 'ha-sa-test-share' -NfsStorageName 'ha-sa-test-nfs' -ConfigPath $configPath `
        -Encrypted -ReaderOnlyQualification -CausalWriter -ObservationStorageName $obs -LaunchLedgerStorageName $starts -PinGatewayConfig *>&1 | Out-Null
    $pinConfig = Import-PowerShellDataFile -LiteralPath (Join-Path $pinOut 'driver.psd1')
    $pinManifests = [ordered]@{}
    foreach ($role in $roles) {
        $pinManifests[$role] = [IO.File]::ReadAllText((Join-Path $pinOut "$role.json")) | ConvertFrom-Json -AsHashtable
    }
    $pinDocument = @($pinManifests.gateway.properties.configuration.secrets | Where-Object name -CEQ 'gateway-config-g1')[0].value
    $pinValue = (Get-FileHash -Algorithm SHA256 -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($pinDocument)))).Hash.ToLowerInvariant()
    $pinContainer = $pinManifests.gateway.properties.template.containers[0]
    Assert ((@($pinContainer.args) -join ' ') -ceq ((@($manifests.gateway.properties.template.containers[0].args) + $pinFlag) -join ' ') -and
        $pinContainer.env[-1].Count -eq 2 -and $pinContainer.env[-1].name -ceq $pinName -and $pinContainer.env[-1].value -ceq $pinValue) 'Unexpected prepared pinned gateway.'
    $pinCall = @{} + $call
    $pinCall.Config = $pinConfig; $pinCall.Manifests = $pinManifests
    $pinnedInstalled = New-VLiteHaInstalledRender @pinCall -PinGatewayConfig
    Assert ((@($pinnedInstalled.Keys) -join ',') -ceq ($roles -join ',')) 'The pinned result must hold exactly the five roles in order.'
    foreach ($role in $roles) {
        $seedRole = $role -cin 'writer', 'boot-init'
        $bootstrapArg = @{}
        if ($role -ceq 'boot-init') { $bootstrapArg.Bootstrap = $installedBootstrap }
        $roleExpected = ConvertTo-ExpectedInstalled $pinManifests[$role] -Seed:$seedRole @bootstrapArg
        Assert (Test-VLiteGatewayInventoryEqual $pinnedInstalled[$role] $roleExpected) "The installed pinned $role differs from the installed contract."
        Assert ((ConvertTo-Json $pinnedInstalled[$role] -Depth 100).Contains($pinName) -eq ($role -ceq 'gateway')) "The pin leaked to the installed $role."
    }
    Assert (-not (ConvertTo-Json $result -Depth 100).Contains($pinName)) 'The default installed render must not pin.'
    Assert (-not (ConvertTo-Json (New-VLiteHaInstalledRender @explicitDefault -PinGatewayConfig:$false) -Depth 100).Contains($pinName)) 'An explicit false pin switch is the default.'
    function Use-PinRender($a) {
        $a.Config = ConvertTo-VLiteGatewayInventoryObject $pinConfig
        $a.Manifests = [ordered]@{}
        foreach ($role in $roles) { $a.Manifests[$role] = Copy-Recording $pinManifests[$role] }
    }
    $otherPin = $pinValue.Substring(0, 63) + $(if ($pinValue[63] -ceq '0') { '1' } else { '0' })
    Assert-Refused 'pinned manifests without the switch' { param($a) Use-PinRender $a }
    Assert-Refused 'pinned manifests with a false switch' { param($a) Use-PinRender $a; $a.PinGatewayConfig = $false }
    Assert-Refused 'pin switch on default manifests' { param($a) $a.PinGatewayConfig = $true }
    Assert-Refused 'gateway pin drift' { param($a) Use-PinRender $a; $a.PinGatewayConfig = $true; $a.Manifests.gateway.properties.template.containers[0].env[-1].value = $otherPin }
    Assert-Refused 'gateway pin flag missing' {
        param($a) Use-PinRender $a; $a.PinGatewayConfig = $true; $c = $a.Manifests.gateway.properties.template.containers[0]; $c.args = @($c.args[0..3])
    }
    Assert-Refused 'gateway pin entry missing' {
        param($a) Use-PinRender $a; $a.PinGatewayConfig = $true; $c = $a.Manifests.gateway.properties.template.containers[0]; $c.env = @($c.env[0..($c.env.Count - 2)])
    }
    Assert-Refused 'pin on the writer' {
        param($a) Use-PinRender $a; $a.PinGatewayConfig = $true; $c = $a.Manifests.writer.properties.template.containers[0]
        $c.env += @{ name = $pinName; value = $pinValue }
    }
    # The gateway inventory accepts the installed pinned gateway only when selected.
    $gw = $pinnedInstalled.gateway
    $pinGwName = "$($pinConfig.GatewayName)--$($pinnedInstalled.writer.properties.template.revisionSuffix)"
    $gwApp = Copy-Recording $gw
    $gwId = "/subscriptions/$($pinConfig.SubscriptionId)/resourceGroups/$($pinConfig.ResourceGroup)/providers/Microsoft.App/containerApps/$($pinConfig.GatewayName)"
    $gwApp.id = $gwId
    $gwApp.properties.provisioningState = 'Succeeded'
    $gwApp.properties.latestRevisionName = $pinGwName
    $gwApp.properties.latestReadyRevisionName = $pinGwName
    $gwApp.properties.configuration.ingress.fqdn = 'gateway.example.invalid'
    $gwApp.properties.configuration.secrets = @($gw.properties.configuration.secrets | ForEach-Object { @{ name = $_.name } })
    $gwRevision = Copy-Recording $revision
    $gwRevision.name = $pinGwName
    $gwRevision.id = "$gwId/revisions/$pinGwName"
    $gwRevision.properties.template = Copy-Recording $gw.properties.template
    $gwRevision.properties.replicas = 2
    $members = @(foreach ($i in 1, 2) {
            $member = Copy-Recording $replica
            $member.name = "$pinGwName-sample$i"
            $member.id = "$($gwRevision.id)/replicas/$($member.name)"
            $member
        })
    $pinInventory = @{
        App = $gwApp; Revisions = @{ value = @($gwRevision) }
        ReplicaInventories = @(@{ revisionName = $pinGwName; inventory = @{ value = $members } }); Render = $gw; Config = $pinConfig
        ExpectedImage = $pinConfig.Image; ExpectedRevision = $pinGwName; ExpectedFqdn = 'gateway.example.invalid'
        ObservationStorageName = $obs; LaunchLedgerStorageName = $starts; ExpectedSessionId = $session
    }
    $pinnedGateway = Test-VLiteHaStandaloneGatewayInventory @pinInventory -PinGatewayConfig
    Assert ($pinnedGateway.sessionTagBound -eq $true -and $pinnedGateway.minimumLaunches.Count -eq 2 -and $pinnedGateway.qualified -eq $false -and
        (ConvertTo-Json $pinnedGateway).IndexOf($pinValue, [StringComparison]::OrdinalIgnoreCase) -lt 0) 'The gateway inventory does not accept the installed pinned gateway.'
    $unselected = $null
    try { Test-VLiteHaStandaloneGatewayInventory @pinInventory | Out-Null } catch { $unselected = $_.Exception.Message }
    Assert ($unselected -ceq 'gateway_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.') 'An unselected pin must be refused.'
    Assert ((Get-InputState) -ceq $inputState) 'The refusal cases changed the inputs.'
} finally {
    # Remove exactly this run's directory and prove it is gone: a leftover would hold key material.
    try { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction Stop } catch { $cleanupError = $_.Exception.Message }
    if (Test-Path -LiteralPath $root) {
        $cleanupError = "The test directory $root was not removed: $cleanupError"
        [Console]::Error.WriteLine($cleanupError)
    } else { $cleanupError = $null }
}
if ($cleanupError) { throw $cleanupError }
Write-Output 'standalone installed render tests passed'
