#Requires -Version 7.4
# Offline: renders the actual encrypted, causal, ledger-gated writer with
# standalone-fixture\prepare.ps1 into a temporary private directory and checks
# synthetic app/revision recordings built from it. No Azure command runs.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'standalone-fixture\writer-inventory.ps1')
. (Join-Path $PSScriptRoot 'standalone-fixture\gateway-snapshot.ps1')
function Assert($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Copy-Recording($Value) { return , (ConvertFrom-Json -AsHashtable -InputObject (ConvertTo-Json -InputObject $Value -Depth 100)) }
$refusal = 'writer_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.'
function Assert-Refused([string]$Label, [scriptblock]$Change, $Source = $script:recording) {
    $a = Copy-Recording $Source
    & $Change $a
    $errorText = $null
    try { Test-VLiteHaStandaloneWriterInventory @a | Out-Null } catch { $errorText = $_.Exception.Message }
    Assert ($errorText -ceq $refusal) "Expected safe refusal: $Label"
}

$prepare = Join-Path $PSScriptRoot 'standalone-fixture\prepare.ps1'
$root = Join-Path ([IO.Path]::GetTempPath()) "vlite-writer-inventory-$([Guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $root | Out-Null
try {
    $signing = Join-Path $root 'sk'; $bundle = Join-Path $root 'pk.json'
    [IO.File]::WriteAllText($signing, 'synthetic-signing-seed')
    [IO.File]::WriteAllText($bundle, '{"keys":[]}')
    $out = Join-Path $root 'render'
    $obs = 'ha-sa-46b476-obs'; $starts = 'ha-sa-46b476-starts'
    & $prepare -Image ('vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('ab' * 32)) -Location 'westus2' `
        -SubnetId '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-delivery-1212-46b476/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet' `
        -EnvironmentDomain 'example.westus2.azurecontainerapps.io' -SigningKeyFile $signing -PublicKeyBundleFile $bundle `
        -OutDir $out -NfsShareName 'ha-sa-test-share' -NfsStorageName 'ha-sa-test-nfs' `
        -Encrypted -ReaderOnlyQualification -CausalWriter -ObservationStorageName $obs -LaunchLedgerStorageName $starts *>&1 | Out-Null
    $render = [IO.File]::ReadAllText((Join-Path $out 'writer.json')) | ConvertFrom-Json -AsHashtable
    $config = Import-PowerShellDataFile -LiteralPath (Join-Path $out 'driver.psd1')
    $key = @($render.properties.configuration.secrets | Where-Object name -CEQ 'encryption-key-g1')[0].value
    Assert ($key -cmatch '\A[0-9a-f]{64}\z') 'The prepare render must carry its generated writer key.'
    $command = @($render.properties.template.containers[0].command)
    Assert (($command -join ' ') -ceq '/usr/bin/python3 -I -B /usr/local/bin/observe_process.py --require-launch-ledger --causal-writer') 'Unexpected rendered writer command.'

    $revisionName = "$($config.WriterName)--$($render.properties.template.revisionSuffix)"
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
    $script:recording = $snapshot + @{
        Render = $render; Config = $config
        ExpectedImage = $config.Image; ExpectedRevision = $revisionName
        ObservationStorageName = $obs; LaunchLedgerStorageName = $starts
    }

    # Genuine generated shape, as hashtables and as ConvertFrom-Json objects.
    $result = Test-VLiteHaStandaloneWriterInventory @recording
    Assert ($result.qualified -eq $false -and $result.completeInventoryProven -eq $false -and
        $result.revision -ceq $revisionName -and $result.replicas -eq 1) 'Unexpected summary.'
    Assert ($result.minimumLaunches.Count -eq 1 -and $result.minimumLaunches[$replicaName] -eq 3) 'Include all observed writer restarts.'
    $json = ConvertTo-Json $result -Depth 10
    Assert ($json.IndexOf($key, [StringComparison]::OrdinalIgnoreCase) -lt 0 -and $json -cnotmatch 'synthetic-signing-seed') 'Summary disclosed a secret.'
    $objects = @{} + $recording
    foreach ($name in 'App', 'Revisions', 'Render') { $objects[$name] = ConvertTo-Json $recording[$name] -Depth 100 | ConvertFrom-Json }
    Assert (-not (Test-VLiteHaStandaloneWriterInventory @objects).qualified) 'Object input must validate.'
    $atMax = Copy-Recording $recording; $atMax.Revisions.value[0].properties.runningState = 'RunningAtMaxScale'
    Assert ((Test-VLiteHaStandaloneWriterInventory @atMax).replicas -eq 1) 'One replica at max scale is valid.'
    $arm = Copy-Recording $recording
    $arm.App.identity.userAssignedIdentities[$config.WriterIdentityId] = @{ clientId = 'provider'; principalId = 'provider' }
    $arm.App.properties.environmentId = $arm.App.properties.managedEnvironmentId
    $arm.App.properties.Remove('managedEnvironmentId')
    Assert ((Test-VLiteHaStandaloneWriterInventory @arm).replicas -eq 1) 'ARM identity metadata and environmentId are valid.'

    Assert-Refused 'render and app agree on foreign environment' {
        param($a)
        $a.Render.properties.managedEnvironmentId += '-other'
        $a.App.properties.managedEnvironmentId = $a.Render.properties.managedEnvironmentId
    }
    Assert-Refused 'missing app identity' { param($a) $a.App.Remove('identity') }
    Assert-Refused 'array identity' { param($a) $a.App.identity = @($a.App.identity) }
    Assert-Refused 'empty assignment' { param($a) $a.App.identity.userAssignedIdentities[$config.WriterIdentityId] = $null }
    Assert-Refused 'extra identity' { param($a) $a.App.identity.userAssignedIdentities['other'] = @{} }
    Assert-Refused 'wrong identity' { param($a) $a.App.identity.userAssignedIdentities = @{ other = @{} } }
    Assert-Refused 'identity type' { param($a) $a.App.identity.type = 'SystemAssigned, UserAssigned' }
    Assert-Refused 'pull identity' { param($a) $a.App.properties.configuration.registries[0].identity += '-other' }
    Assert-Refused 'missing registry' { param($a) $a.App.properties.configuration.Remove('registries') }
    Assert-Refused 'registry server' { param($a) $a.App.properties.configuration.registries[0].server = 'other.example.invalid' }
    Assert-Refused 'missing pull identity' { param($a) $a.App.properties.configuration.registries[0].Remove('identity') }
    Assert-Refused 'writer revision suffix' { param($a) $a.Revisions.value[0].properties.template.revisionSuffix = 'other' }
    Assert-Refused 'app revision suffix' { param($a) $a.App.properties.template.revisionSuffix = 'other' }
    $provider = Copy-Recording $recording
    $provider.Revisions.value[0].properties.template.revisionSuffix = $null
    Assert ((Test-VLiteHaStandaloneWriterInventory @provider).revision -ceq $revisionName) 'Explicit null on the pinned revision.'
    Assert-Refused 'missing revision suffix' { param($a) $a.Revisions.value[0].properties.template.Remove('revisionSuffix') } $provider
    Assert-Refused 'wrong-case null suffix' {
        param($a)
        $t = $a.Revisions.value[0].properties.template
        $t.Remove('revisionSuffix')
        $t['RevisionSuffix'] = $null
    } $provider
    Assert-Refused 'missing app suffix with null revision suffix' { param($a) $a.App.properties.template.revisionSuffix = $null } $provider
    Assert-Refused 'foreign id with null revision suffix' { param($a) $a.Revisions.value[0].id += '-other' } $provider
    Assert-Refused 'foreign name with null revision suffix' { param($a) $a.Revisions.value[0].name += '-other' } $provider

    # Pinned revision and image.
    Assert-Refused 'other expected revision' { param($a) $a.ExpectedRevision = "$($config.WriterName)--g1-000000000000" }
    Assert-Refused 'revision name drift' { param($a) $a.Revisions.value[0].name += 'x'; $a.Revisions.value[0].id += 'x' }
    Assert-Refused 'latest revision drift' { param($a) $a.App.properties.latestRevisionName = "$($config.WriterName)--g1-other" }
    Assert-Refused 'latest ready drift' { param($a) $a.App.properties.latestReadyRevisionName = $null }
    Assert-Refused 'other pinned image' { param($a) $a.ExpectedImage = 'vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('cd' * 32) }
    Assert-Refused 'tag image' { param($a) $a.ExpectedImage = 'vlitehaq121346b476.azurecr.io/vlite-s8:latest' }
    Assert-Refused 'revision image drift' { param($a) $a.Revisions.value[0].properties.template.containers[0].image = 'vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('cd' * 32) }
    Assert-Refused 'config image drift' { param($a) $a.Config.Image = 'vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('cd' * 32) }

    # Arrays and scalar types.
    Assert-Refused 'revision array' { param($a) $a.ExpectedRevision = @($a.ExpectedRevision) }
    Assert-Refused 'image array' { param($a) $a.ExpectedImage = @($a.ExpectedImage) }
    Assert-Refused 'storage array' { param($a) $a.LaunchLedgerStorageName = @($a.LaunchLedgerStorageName) }
    Assert-Refused 'incomplete revisions' { param($a) $a.Revisions.nextLink = 'more' }
    Assert-Refused 'replicas array' { param($a) $a.Revisions.value[0].properties.replicas = @(1) }
    Assert-Refused 'replicas string' { param($a) $a.Revisions.value[0].properties.replicas = '1' }
    Assert-Refused 'active string' { param($a) $a.Revisions.value[0].properties.active = 'true' }
    Assert-Refused 'command scalar' { param($a) $a.App.properties.template.containers[0].command = $command -join ' ' }

    # Role and command drift.
    Assert-Refused 'role tag' { param($a) $a.App.tags.vliteHaRole = 'reader' }
    Assert-Refused 'reader args' { param($a) $a.Revisions.value[0].properties.template.containers[0].args[2] = 'reader' }
    Assert-Refused 'plain server' { param($a) $a.App.properties.template.containers[0].command = @('/usr/local/bin/vlite-server') }
    Assert-Refused 'no causal flag' { param($a) $a.Revisions.value[0].properties.template.containers[0].command = $command[0..4] }
    Assert-Refused 'no ledger flag' { param($a) $a.App.properties.template.containers[0].command = @($command[0..3]) + '--causal-writer' }
    Assert-Refused 'reordered flags' { param($a) $a.App.properties.template.containers[0].command = @($command[0..3]) + @('--causal-writer', '--require-launch-ledger') }
    Assert-Refused 'render without causal flag' { param($a) $a.Render.properties.template.containers[0].command = $command[0..4] }
    Assert-Refused 'env drift' { param($a) $a.App.properties.template.containers[0].env[0].value = 'other' }
    Assert-Refused 'single mode' { param($a) $a.App.properties.configuration.activeRevisionsMode = 'Multiple' }
    Assert-Refused 'external ingress' { param($a) $a.App.properties.configuration.ingress.external = $true }

    # Mounts, ledger and encryption key.
    Assert-Refused 'starts path' { param($a) ($a.App.properties.template.containers[0].volumeMounts | Where-Object mountPath -CEQ '/measurement/starts').mountPath = '/data/starts' }
    Assert-Refused 'second starts mount' { param($a) $a.Revisions.value[0].properties.template.containers[0].volumeMounts += @{ volumeName = 'cutover-starts'; mountPath = '/measurement/starts2' } }
    Assert-Refused 'ledger storage' { param($a) ($a.Revisions.value[0].properties.template.volumes | Where-Object name -CEQ 'cutover-starts').storageName = $obs }
    Assert-Refused 'extra volume' { param($a) $a.App.properties.template.volumes += @{ name = 'spare'; storageType = 'EmptyDir' } }
    Assert-Refused 'ledger not selected' { param($a) $a.Remove('LaunchLedgerStorageName') }
    Assert-Refused 'observation not selected' { param($a) $a.Remove('ObservationStorageName') }
    Assert-Refused 'foreign ledger' { param($a) $a.LaunchLedgerStorageName = 'other-starts' }
    Assert-Refused 'key secretRef' { param($a) ($a.App.properties.template.containers[0].env | Where-Object name -CEQ 'VLITE_ENCRYPTION_KEY_HEX').secretRef = 'verify-g1' }
    Assert-Refused 'literal key' { param($a) $e = $a.Render.properties.template.containers[0].env | Where-Object name -CEQ 'VLITE_ENCRYPTION_KEY_HEX'; $e.Remove('secretRef'); $e.value = $key }
    Assert-Refused 'render key missing' { param($a) $a.Render.properties.configuration.secrets = @($a.Render.properties.configuration.secrets | Where-Object name -CNE 'encryption-key-g1') }
    Assert-Refused 'app key secret missing' { param($a) $a.App.properties.configuration.secrets = @($a.App.properties.configuration.secrets | Where-Object name -CNE 'encryption-key-g1') }
    Assert-Refused 'malformed key' { param($a) ($a.Render.properties.configuration.secrets | Where-Object name -CEQ 'encryption-key-g1').value = 'not-a-key' }
    Assert-Refused 'plaintext config' { param($a) $a.Config.WriterEncrypted = $false }

    # Sidecars and replicas.
    Assert-Refused 'app sidecar' { param($a) $a.App.properties.template.containers += @{ name = 'sidecar'; image = $a.ExpectedImage } }
    Assert-Refused 'revision sidecar' { param($a) $a.Revisions.value[0].properties.template.containers += (Copy-Recording $a.Revisions.value[0].properties.template.containers[0]) }
    Assert-Refused 'init container' { param($a) $a.Revisions.value[0].properties.template.initContainers = @(@{ name = 'init'; image = $a.ExpectedImage }) }
    Assert-Refused 'two replicas' { param($a) $a.Revisions.value[0].properties.replicas = 2 }
    Assert-Refused 'no replicas' { param($a) $a.Revisions.value[0].properties.replicas = 0 }
    Assert-Refused 'scale drift' { param($a) $a.App.properties.template.scale.maxReplicas = 2 }
    Assert-Refused 'inactive' { param($a) $a.Revisions.value[0].properties.active = $false }
    Assert-Refused 'unhealthy' { param($a) $a.Revisions.value[0].properties.healthState = 'Unhealthy' }
    Assert-Refused 'not provisioned' { param($a) $a.Revisions.value[0].properties.provisioningState = 'Provisioning' }
    Assert-Refused 'missing replica' { param($a) $a.ReplicaInventories[0].inventory.value = @() }
    Assert-Refused 'partial replicas' { param($a) $a.ReplicaInventories[0].inventory.nextLink = 'more' }
    Assert-Refused 'not ready' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.containers[0].ready = $false }
    Assert-Refused 'missing restart count' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.containers[0].Remove('restartCount') }
    $prior = Copy-Recording $recording
    $priorName = "$($config.WriterName)--g1-prior"
    $prior.Revisions.value += @{ name = $priorName; id = "$appId/revisions/$priorName"; properties = @{ active = $false; replicas = 0 } }
    $prior.ReplicaInventories += @{ revisionName = $priorName; inventory = @{ value = @() } }
    Assert ((Test-VLiteHaStandaloneWriterInventory @prior).replicas -eq 1) 'An empty inactive revision is allowed.'
    Assert-Refused 'second active revision' { param($a) $a.Revisions = $prior.Revisions; $a.ReplicaInventories = $prior.ReplicaInventories; $a.Revisions.value[1].properties.active = $true }
    Assert-Refused 'app failed' { param($a) $a.App.properties.provisioningState = 'Failed' }
    Assert-Refused 'replica init outside explicit mode' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.initContainers = @(@{ name = 'seed-install' }) }

    # Installed seed-init variant, selected only by -ExpectedOperationId and -ExpectedSessionId.
    # The test applies the installed contract (installed-aca-render.ps1, tenant-installer-profile.ps1)
    # to the same prepare.ps1 render: the generic key is renamed to the operation-bound key, a
    # synthetic bundle is projected only into one pinned seed-install init container, and the
    # manifest carries the session tag. The names are the independent vectors recorded in
    # tenant-installer-profile.test.ps1, not this checker's naming code.
    $operation = '4f45fe64ed14eceaad0152bd54e6d216'
    $otherOperation = '759f0e134a992c669853206386126dec'
    $session = '0f8fad5b-d9cb-469f-a165-70867728950e'
    $otherSession = '0f8fad5b-d9cb-469f-a165-70867728950f'
    $keyName = 's68757e46f6f4c315-g1'; $bundleName = 'bf89ad9a52ea90908-g1'
    $seedBundle = '{"synthetic":"seed-bundle-never-print"}'
    function ConvertTo-InstalledWriter($Manifest) {
        $m = Copy-Recording $Manifest
        $t = $m.properties.template; $main = $t.containers[0]; $c = $m.properties.configuration
        $keys = @($c.secrets | Where-Object name -CEQ 'encryption-key-g1')
        $vars = @($main.env | Where-Object name -CEQ 'VLITE_ENCRYPTION_KEY_HEX')
        $mount = @($main.volumeMounts | Where-Object mountPath -CEQ '/data')
        Assert ($keys.Count -eq 1 -and $vars.Count -eq 1 -and $mount.Count -eq 1 -and $mount[0].volumeName -ceq 'vlite-data' -and
            -not $t.Contains('initContainers')) 'Unexpected prepared writer custody.'
        $m.tags['vlite-session'] = $session
        $keys[0].name = $keyName; $vars[0].secretRef = $keyName
        $c.secrets += @(@{ name = $bundleName; value = $seedBundle })
        $t.volumes += @(@{ name = 'seed-install'; storageType = 'Secret'; secrets = @(@{ secretRef = $bundleName; path = 'bundle.json' }) })
        $t.initContainers = @(@{ name = 'seed-install'; image = $main.image; command = @('/usr/local/bin/vlite-server')
            args = @('tenant-deployment', 'seed-install', '--operation', $operation); resources = $main.resources
            env = @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = $keyName })
            volumeMounts = @($mount[0], @{ volumeName = 'seed-install'; mountPath = '/run/vlite-seed' }) })
        return , (Copy-Recording $m)
    }
    function Get-InstalledTemplates($a) { $a.Render.properties.template, $a.App.properties.template, $a.Revisions.value[0].properties.template }
    function Rename-InstalledSecret($a, [string]$From, [string]$To) {
        foreach ($s in @($a.Render.properties.configuration.secrets) + @($a.App.properties.configuration.secrets)) {
            if ($s.name -ceq $From) { $s.name = $To }
        }
        foreach ($t in Get-InstalledTemplates $a) {
            foreach ($c in @($t.containers) + @($t.initContainers)) { foreach ($e in @($c.env)) { if ($e.secretRef -ceq $From) { $e.secretRef = $To } } }
            foreach ($v in @($t.volumes)) { foreach ($p in @($v.secrets)) { if ($p.secretRef -ceq $From) { $p.secretRef = $To } } }
        }
    }
    $installedRender = ConvertTo-InstalledWriter $render
    $installedText = ConvertTo-Json $installedRender -Depth 100
    Assert (-not $installedText.Contains('encryption-key-g1') -and $installedText.Contains($keyName) -and
        $installedText.Contains($bundleName)) 'The installed render must use only operation-bound secret names.'
    $script:installed = Copy-Recording $recording
    $installed.Render = $installedRender
    $installed.App.tags = Copy-Recording $installedRender.tags
    $installed.App.properties.template = Copy-Recording $installedRender.properties.template
    $installed.App.properties.configuration.secrets = @($installedRender.properties.configuration.secrets | ForEach-Object { @{ name = $_.name } })
    $installed.Revisions.value[0].properties.template = Copy-Recording $installedRender.properties.template
    $installed.ExpectedOperationId = $operation
    $installed.ExpectedSessionId = $session

    $seeded = Test-VLiteHaStandaloneWriterInventory @installed
    Assert ($seeded.status -ceq 'InstalledWriterSnapshotMatchesRender' -and $seeded.revision -ceq $revisionName -and
        $seeded.installedSeedInit -is [bool] -and $seeded.installedSeedInit -and
        $seeded.sessionTagBound -is [bool] -and $seeded.sessionTagBound -and
        $seeded.secretContentsProven -is [bool] -and -not $seeded.secretContentsProven -and
        $seeded.seedInstallExecutionProven -is [bool] -and -not $seeded.seedInstallExecutionProven -and
        $seeded.completeInventoryProven -eq $false -and $seeded.qualified -eq $false -and
        $seeded.minimumLaunches.Count -eq 1 -and $seeded.minimumLaunches[$replicaName] -eq 3) 'Unexpected installed summary.'
    $seededJson = ConvertTo-Json $seeded -Depth 10
    Assert ($seededJson.IndexOf($key, [StringComparison]::OrdinalIgnoreCase) -lt 0 -and -not $seededJson.Contains('seed-bundle-never-print') -and
        -not $seededJson.Contains($keyName) -and -not $seededJson.Contains($bundleName)) 'Installed summary disclosed secret material or names.'
    Assert ($result.status -ceq 'WriterSnapshotMatchesRender' -and -not $result.Contains('installedSeedInit')) 'The generic mode must not report an installed binding.'
    # Serde: ConvertFrom-Json objects, and a name-only replica init readback that proves nothing about execution.
    $readback = Copy-Recording $installed
    $readback.Revisions.value[0].properties.template.revisionSuffix = $null
    $readback.ReplicaInventories[0].inventory.value[0].properties.initContainers = @(@{
            name = 'seed-install'; runningState = 'Terminated'; ready = $false; started = $false; restartCount = 0 })
    Assert (-not (Test-VLiteHaStandaloneWriterInventory @readback).seedInstallExecutionProven) 'A replica init entry is not execution evidence.'
    $installedObjects = @{} + $readback
    foreach ($name in 'App', 'Revisions', 'ReplicaInventories', 'Render') {
        $installedObjects[$name] = ConvertFrom-Json -InputObject (ConvertTo-Json -InputObject $readback[$name] -Depth 100) -NoEnumerate
    }
    Assert ((Test-VLiteHaStandaloneWriterInventory @installedObjects).status -ceq 'InstalledWriterSnapshotMatchesRender') 'Installed object input must validate.'
    $maxBundle = Copy-Recording $installed
    ($maxBundle.Render.properties.configuration.secrets | Where-Object name -CEQ $bundleName).value = 'x' * 65536
    Assert ((Test-VLiteHaStandaloneWriterInventory @maxBundle).installedSeedInit) 'A bundle at the 64 KiB runtime bound is valid.'

    # Explicit mode only, with both independently supplied canonical inputs.
    Assert-Refused 'installed snapshot without explicit mode' { param($a) $a.Remove('ExpectedOperationId'); $a.Remove('ExpectedSessionId') } $installed
    Assert-Refused 'operation without session' { param($a) $a.Remove('ExpectedSessionId') } $installed
    Assert-Refused 'session without operation' { param($a) $a.Remove('ExpectedOperationId') } $installed
    Assert-Refused 'generic render in explicit mode' { param($a) $a.ExpectedOperationId = $operation; $a.ExpectedSessionId = $session }
    foreach ($bad in @($null, '', $operation.ToUpperInvariant(), $operation.Substring(1), "${operation}0", "$operation`n",
            @($operation), "$($operation.Substring(1))g", $otherOperation)) {
        Assert-Refused 'invalid or other operation' { param($a) $a.ExpectedOperationId = $bad } $installed
    }
    foreach ($bad in @($null, '', $session.ToUpperInvariant(), "{$session}", $session.Replace('-', ''), "$session`n",
            @($session), [guid]$session, $otherSession)) {
        Assert-Refused 'invalid or other session' { param($a) $a.ExpectedSessionId = $bad } $installed
    }
    Assert-Refused 'installed generation' { param($a) $a.Config.SecretGeneration = 2 } $installed

    # Exact tags: deployment and role, both fixture tags and the session, nothing else.
    Assert-Refused 'app session drift' { param($a) $a.App.tags['vlite-session'] = $otherSession } $installed
    Assert-Refused 'render session missing' { param($a) $a.Render.tags.Remove('vlite-session') } $installed
    Assert-Refused 'consistent other session' { param($a) foreach ($t in $a.Render.tags, $a.App.tags) { $t['vlite-session'] = $otherSession } } $installed
    Assert-Refused 'uppercase session tag' { param($a) foreach ($t in $a.Render.tags, $a.App.tags) { $t['vlite-session'] = $session.ToUpperInvariant() } } $installed
    Assert-Refused 'session tag key case' { param($a) foreach ($t in $a.Render.tags, $a.App.tags) { $t.Remove('vlite-session'); $t['Vlite-Session'] = $session } } $installed
    Assert-Refused 'session tag removed' { param($a) foreach ($t in $a.Render.tags, $a.App.tags) { $t.Remove('vlite-session') } } $installed
    Assert-Refused 'extra app tag' { param($a) $a.App.tags.owner = 'synthetic' } $installed
    Assert-Refused 'extra consistent tag' { param($a) foreach ($t in $a.Render.tags, $a.App.tags) { $t.owner = 'synthetic' } } $installed
    Assert-Refused 'missing fixture tag' { param($a) foreach ($t in $a.Render.tags, $a.App.tags) { $t.Remove('vliteHaFixture') } } $installed
    Assert-Refused 'missing qualification tag' { param($a) foreach ($t in $a.Render.tags, $a.App.tags) { $t.Remove('vliteHaQualification') } } $installed
    Assert-Refused 'installed role tag' { param($a) foreach ($t in $a.Render.tags, $a.App.tags) { $t.vliteHaRole = 'reader' } } $installed

    # Key and bundle custody by operation-bound name.
    Assert-Refused 'generic key name' { param($a) Rename-InstalledSecret $a $keyName 'encryption-key-g1' } $installed
    Assert-Refused 'other operation key name' { param($a) Rename-InstalledSecret $a $keyName 's8d379a1e7816ce6f-g1' } $installed
    Assert-Refused 'other operation bundle name' { param($a) Rename-InstalledSecret $a $bundleName 'b0123456789abcdef-g1' } $installed
    Assert-Refused 'swapped key and bundle' {
        param($a)
        Rename-InstalledSecret $a $keyName 'swap'; Rename-InstalledSecret $a $bundleName $keyName; Rename-InstalledSecret $a 'swap' $bundleName
    } $installed
    Assert-Refused 'extra generic key' {
        param($a)
        $a.Render.properties.configuration.secrets += @{ name = 'encryption-key-g1'; value = $key }
        $a.App.properties.configuration.secrets += @{ name = 'encryption-key-g1' }
    } $installed
    Assert-Refused 'duplicate key name' {
        param($a)
        $a.Render.properties.configuration.secrets += @{ name = $keyName.ToUpperInvariant(); value = $key }
    } $installed
    Assert-Refused 'main key secretRef (app)' { param($a) ($a.App.properties.template.containers[0].env | Where-Object name -CEQ 'VLITE_ENCRYPTION_KEY_HEX').secretRef = $bundleName } $installed
    Assert-Refused 'main key secretRef (revision)' { param($a) ($a.Revisions.value[0].properties.template.containers[0].env | Where-Object name -CEQ 'VLITE_ENCRYPTION_KEY_HEX').secretRef = 'encryption-key-g1' } $installed
    Assert-Refused 'main key secretRef (consistent)' {
        param($a)
        foreach ($t in Get-InstalledTemplates $a) { ($t.containers[0].env | Where-Object name -CEQ 'VLITE_ENCRYPTION_KEY_HEX').secretRef = $bundleName }
    } $installed
    Assert-Refused 'main key removed' {
        param($a)
        foreach ($t in Get-InstalledTemplates $a) { $t.containers[0].env = @($t.containers[0].env | Where-Object name -CNE 'VLITE_ENCRYPTION_KEY_HEX') }
    } $installed
    Assert-Refused 'malformed installed key' { param($a) ($a.Render.properties.configuration.secrets | Where-Object name -CEQ $keyName).value = $key.ToUpperInvariant() } $installed
    Assert-Refused 'render bundle missing' { param($a) $a.Render.properties.configuration.secrets = @($a.Render.properties.configuration.secrets | Where-Object name -CNE $bundleName) } $installed
    foreach ($bad in @('', ('x' * 65537), ([string][char]0xe9 * 32769), 1, $null)) {
        Assert-Refused 'invalid bundle' { param($a) ($a.Render.properties.configuration.secrets | Where-Object name -CEQ $bundleName).value = $bad } $installed
    }
    Assert-Refused 'app bundle secret missing' { param($a) $a.App.properties.configuration.secrets = @($a.App.properties.configuration.secrets | Where-Object name -CNE $bundleName) } $installed
    Assert-Refused 'app key secret missing' { param($a) $a.App.properties.configuration.secrets = @($a.App.properties.configuration.secrets | Where-Object name -CNE $keyName) } $installed

    # One exactly matching pinned seed-install init container, in the app and the active revision.
    $initDrifts = [ordered]@{
        'init operation' = { param($i) $i.args[3] = $otherOperation }
        'init argument order' = { param($i) $i.args = @('tenant-deployment', 'seed-install', $operation, '--operation') }
        'init extra argument' = { param($i) $i.args += '--force' }
        'init command' = { param($i) $i.command = @('/bin/sh') }
        'init image' = { param($i) $i.image = 'vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('cd' * 32) }
        'init tag image' = { param($i) $i.image = 'vlitehaq121346b476.azurecr.io/vlite-s8:latest' }
        'init key reference' = { param($i) $i.env[0].secretRef = $bundleName }
        'init literal key' = { param($i) $i.env[0].Remove('secretRef'); $i.env[0].value = $key }
        'init extra env' = { param($i) $i.env += @{ name = 'VLITE_HA_PROJECTION_ROLE'; value = 'writer' } }
        'init no env' = { param($i) $i.env = @() }
        'init cpu' = { param($i) $i.resources.cpu = 0.5 }
        'init memory' = { param($i) $i.resources.memory = '1Gi' }
        'init ephemeral storage' = { param($i) $i.resources.ephemeralStorage = '1Gi' }
        'init data path' = { param($i) $i.volumeMounts[0].mountPath = '/data/seed' }
        'init data volume' = { param($i) $i.volumeMounts[0].volumeName = 'cutover-starts' }
        'init bundle path' = { param($i) $i.volumeMounts[1].mountPath = '/run/vlite' }
        'init mount order' = { param($i) [array]::Reverse($i.volumeMounts) }
        'init missing data' = { param($i) $i.volumeMounts = @($i.volumeMounts[1]) }
        'init extra mount' = { param($i) $i.volumeMounts += @{ volumeName = 'vlite-config'; mountPath = '/run/vlite' } }
        'init name' = { param($i) $i.name = 'seed' }
        'init extra field' = { param($i) $i.probes = @() }
    }
    foreach ($label in $initDrifts.Keys) {
        $drift = $initDrifts[$label]
        Assert-Refused "$label (app)" { param($a) & $drift $a.App.properties.template.initContainers[0] } $installed
        Assert-Refused "$label (revision)" { param($a) & $drift $a.Revisions.value[0].properties.template.initContainers[0] } $installed
        Assert-Refused "$label (consistent)" { param($a) foreach ($t in Get-InstalledTemplates $a) { & $drift $t.initContainers[0] } } $installed
    }
    Assert-Refused 'two init containers' { param($a) foreach ($t in Get-InstalledTemplates $a) { $t.initContainers += (Copy-Recording $t.initContainers[0]) } } $installed
    Assert-Refused 'revision second init' { param($a) $t = $a.Revisions.value[0].properties.template; $t.initContainers += @{ name = 'init'; image = $a.ExpectedImage } } $installed
    Assert-Refused 'app init missing' { param($a) $a.App.properties.template.Remove('initContainers') } $installed
    Assert-Refused 'revision init empty' { param($a) $a.Revisions.value[0].properties.template.initContainers = @() } $installed
    Assert-Refused 'init scalar' { param($a) $a.App.properties.template.initContainers = $a.App.properties.template.initContainers[0] } $installed
    Assert-Refused 'no init anywhere' { param($a) foreach ($t in Get-InstalledTemplates $a) { $t.Remove('initContainers') } } $installed

    # Bundle projection volume, never mounted by the main container.
    $volumeDrifts = [ordered]@{
        'bundle file' = { param($v) $v.secrets[0].path = 'seed.json' }
        'bundle reference' = { param($v) $v.secrets[0].secretRef = $keyName }
        'bundle storage type' = { param($v) $v.storageType = 'EmptyDir' }
        'extra bundle projection' = { param($v) $v.secrets += @{ secretRef = $keyName; path = 'key' } }
        'bundle volume name' = { param($v) $v.name = 'seed' }
    }
    foreach ($label in $volumeDrifts.Keys) {
        $drift = $volumeDrifts[$label]
        Assert-Refused "$label (app)" { param($a) & $drift ($a.App.properties.template.volumes | Where-Object name -CEQ 'seed-install') } $installed
        Assert-Refused "$label (revision)" { param($a) & $drift ($a.Revisions.value[0].properties.template.volumes | Where-Object name -CEQ 'seed-install') } $installed
        Assert-Refused "$label (consistent)" { param($a) foreach ($t in Get-InstalledTemplates $a) { & $drift ($t.volumes | Where-Object name -CEQ 'seed-install') } } $installed
    }
    Assert-Refused 'bundle volume missing' { param($a) foreach ($t in Get-InstalledTemplates $a) { $t.volumes = @($t.volumes | Where-Object name -CNE 'seed-install') } } $installed
    Assert-Refused 'main mounts bundle (app)' { param($a) $a.App.properties.template.containers[0].volumeMounts += @{ volumeName = 'seed-install'; mountPath = '/run/vlite-seed' } } $installed
    Assert-Refused 'main mounts bundle (consistent)' {
        param($a)
        foreach ($t in Get-InstalledTemplates $a) { $t.containers[0].volumeMounts += @{ volumeName = 'seed-install'; mountPath = '/run/vlite-seed' } }
    } $installed

    # Main resources bind in explicit mode: as rendered, or with ACA's documented ephemeralStorage
    # default (delivery.rs ephemeral_default and init_bound) reported as a pair on the main and the
    # seed-install init container, at the size for their stated cpu, in each template independently.
    function Set-Ephemeral($t, $Main, $Init) {
        $t.containers[0].resources.ephemeralStorage = $Main
        $t.initContainers[0].resources.ephemeralStorage = $Init
    }
    function Set-InstalledCpu($a, [double]$Cpu, [string]$Memory) {
        $a.Config.WriterCpu = $Cpu; $a.Config.WriterMemory = $Memory
        foreach ($t in Get-InstalledTemplates $a) {
            foreach ($c in $t.containers[0], $t.initContainers[0]) { $c.resources.cpu = $Cpu; $c.resources.memory = $Memory }
        }
    }
    function ConvertTo-ObjectForm($a) {
        foreach ($name in 'App', 'Revisions', 'ReplicaInventories', 'Render') {
            $a[$name] = ConvertFrom-Json -InputObject (ConvertTo-Json -InputObject $a[$name] -Depth 100) -NoEnumerate
        }
    }
    function Assert-InstalledAccepted([string]$Label, [scriptblock]$Change, $Source = $script:installed) {
        $a = Copy-Recording $Source
        & $Change $a
        Assert ((Test-VLiteHaStandaloneWriterInventory @a).status -ceq 'InstalledWriterSnapshotMatchesRender') "Expected acceptance: $Label"
        ConvertTo-ObjectForm $a
        Assert ((Test-VLiteHaStandaloneWriterInventory @a).status -ceq 'InstalledWriterSnapshotMatchesRender') "Expected object acceptance: $Label"
    }
    function Assert-RefusedForms([string]$Label, [scriptblock]$Change, $Source = $script:installed) {
        Assert-Refused $Label $Change $Source
        $a = Copy-Recording $Source
        & $Change $a
        ConvertTo-ObjectForm $a
        $errorText = $null
        try { Test-VLiteHaStandaloneWriterInventory @a | Out-Null } catch { $errorText = $_.Exception.Message }
        Assert ($errorText -ceq $refusal) "Expected safe object refusal: $Label"
    }
    Assert-InstalledAccepted 'app ephemeral pair' { param($a) Set-Ephemeral $a.App.properties.template '1Gi' '1Gi' }
    Assert-InstalledAccepted 'revision ephemeral pair' { param($a) Set-Ephemeral $a.Revisions.value[0].properties.template '1Gi' '1Gi' }
    Assert-InstalledAccepted 'app and revision ephemeral pair' {
        param($a)
        foreach ($t in $a.App.properties.template, $a.Revisions.value[0].properties.template) { Set-Ephemeral $t '1Gi' '1Gi' }
    }
    foreach ($pair in @(@(0.5, '1Gi', '2Gi'), @(1.0, '2Gi', '4Gi'), @(1.25, '2.5Gi', '8Gi'), @(2.0, '4Gi', '8Gi'))) {
        $cpu, $memory, $storage = $pair
        Assert-InstalledAccepted "cpu $cpu" { param($a) Set-InstalledCpu $a $cpu $memory }
        Assert-InstalledAccepted "cpu $cpu ephemeral pair" {
            param($a)
            Set-InstalledCpu $a $cpu $memory
            foreach ($t in $a.App.properties.template, $a.Revisions.value[0].properties.template) { Set-Ephemeral $t $storage $storage }
        }
        Assert-Refused "cpu $cpu with the 0.25 vCPU size" {
            param($a)
            Set-InstalledCpu $a $cpu $memory; Set-Ephemeral $a.App.properties.template '1Gi' '1Gi'
        } $installed
        Assert-Refused "cpu $cpu main-only ephemeral" {
            param($a)
            Set-InstalledCpu $a $cpu $memory; $a.App.properties.template.containers[0].resources.ephemeralStorage = $storage
        } $installed
    }
    # 0.75 vCPU has no documented default: only the rendered resources bind.
    Assert-InstalledAccepted 'cpu 0.75' { param($a) Set-InstalledCpu $a 0.75 '1.5Gi' }
    foreach ($storage in '1Gi', '2Gi', '4Gi', '8Gi') {
        Assert-Refused "cpu 0.75 ephemeral pair $storage" { param($a) Set-InstalledCpu $a 0.75 '1.5Gi'; Set-Ephemeral $a.App.properties.template $storage $storage } $installed
    }
    $resourceDrifts = [ordered]@{
        'main-only ephemeral' = { param($t) $t.containers[0].resources.ephemeralStorage = '1Gi' }
        'ephemeral size' = { param($t) Set-Ephemeral $t '2Gi' '2Gi' }
        'ephemeral text case' = { param($t) Set-Ephemeral $t '1gi' '1gi' }
        'ephemeral spacing' = { param($t) Set-Ephemeral $t '1Gi ' '1Gi ' }
        'ephemeral number' = { param($t) Set-Ephemeral $t 1 1 }
        'ephemeral null' = { param($t) Set-Ephemeral $t $null $null }
        'ephemeral list' = { param($t) Set-Ephemeral $t @('1Gi') @('1Gi') }
        'ephemeral main size' = { param($t) Set-Ephemeral $t '2Gi' '1Gi' }
        'ephemeral init size' = { param($t) Set-Ephemeral $t '1Gi' '2Gi' }
        'ephemeral init null' = { param($t) Set-Ephemeral $t '1Gi' $null }
        'ephemeral key case' = { param($t) foreach ($c in $t.containers[0], $t.initContainers[0]) { $c.resources['EphemeralStorage'] = '1Gi' } }
        'main cpu' = { param($t) $t.containers[0].resources.cpu = 0.5 }
        'main cpu with pair' = { param($t) $t.containers[0].resources.cpu = 0.5; Set-Ephemeral $t '2Gi' '1Gi' }
        'cpu with pair' = { param($t) foreach ($c in $t.containers[0], $t.initContainers[0]) { $c.resources.cpu = 0.5 }; Set-Ephemeral $t '2Gi' '2Gi' }
        'main cpu text' = { param($t) $t.containers[0].resources.cpu = '0.25' }
        'main memory' = { param($t) $t.containers[0].resources.memory = '1Gi' }
        'main memory with pair' = { param($t) $t.containers[0].resources.memory = '1Gi'; Set-Ephemeral $t '1Gi' '1Gi' }
        'main memory missing with pair' = { param($t) $t.containers[0].resources.Remove('memory'); Set-Ephemeral $t '1Gi' '1Gi' }
        'main resources missing' = { param($t) $t.containers[0].Remove('resources') }
        'main resources null' = { param($t) $t.containers[0].resources = $null }
        'main resources empty' = { param($t) $t.containers[0].resources = @{} }
        'main resources ephemeral only' = { param($t) $t.containers[0].resources = @{ ephemeralStorage = '1Gi' }; $t.initContainers[0].resources.ephemeralStorage = '1Gi' }
        'main resources key case' = { param($t) $c = $t.containers[0]; $r = $c.resources; $c.Remove('resources'); $c['Resources'] = $r }
        'main resources key case with pair' = { param($t) Set-Ephemeral $t '1Gi' '1Gi'; $c = $t.containers[0]; $r = $c.resources; $c.Remove('resources'); $c['Resources'] = $r }
        'unrelated main default' = { param($t) $t.containers[0].resources.gpu = 0 }
        'unrelated main default with pair' = { param($t) Set-Ephemeral $t '1Gi' '1Gi'; $t.containers[0].resources.gpu = 0 }
        'unrelated init default with pair' = { param($t) Set-Ephemeral $t '1Gi' '1Gi'; $t.initContainers[0].resources.gpu = 0 }
        'pair with init drift' = { param($t) Set-Ephemeral $t '1Gi' '1Gi'; $t.initContainers[0].args[3] = $otherOperation }
        'pair with init extra field' = { param($t) Set-Ephemeral $t '1Gi' '1Gi'; $t.initContainers[0].probes = @() }
        'main ephemeral without init' = { param($t) $t.containers[0].resources.ephemeralStorage = '1Gi'; $t.Remove('initContainers') }
    }
    foreach ($label in $resourceDrifts.Keys) {
        $drift = $resourceDrifts[$label]
        Assert-Refused "$label (app)" { param($a) & $drift $a.App.properties.template } $installed
        Assert-Refused "$label (revision)" { param($a) & $drift $a.Revisions.value[0].properties.template } $installed
        Assert-Refused "$label (consistent)" { param($a) foreach ($t in Get-InstalledTemplates $a) { & $drift $t } } $installed
    }
    Assert-Refused 'render ephemeral pair' { param($a) Set-Ephemeral $a.Render.properties.template '1Gi' '1Gi' } $installed
    Assert-Refused 'render main ephemeral' { param($a) $a.Render.properties.template.containers[0].resources.ephemeralStorage = '1Gi' } $installed
    # Outside explicit mode there is no init container, and the main resources bind alone: as
    # rendered, or with only ACA's documented ephemeralStorage default for the rendered cpu added,
    # in each template independently. Live readback reports it on the app, not the active revision.
    $genericDefault = Copy-Recording $recording
    foreach ($t in $genericDefault.App.properties.template, $genericDefault.Revisions.value[0].properties.template) {
        $t.containers[0].resources.ephemeralStorage = '1Gi'
    }
    Assert ((Test-VLiteHaStandaloneWriterInventory @genericDefault).status -ceq 'WriterSnapshotMatchesRender') 'The generic mode must admit the documented main default.'
    function Assert-WriterAccepted([string]$Label, [scriptblock]$Change, $Source, [string]$Status) {
        $a = Copy-Recording $Source
        & $Change $a
        Assert ((Test-VLiteHaStandaloneWriterInventory @a).status -ceq $Status) "Expected acceptance: $Label"
        ConvertTo-ObjectForm $a
        Assert ((Test-VLiteHaStandaloneWriterInventory @a).status -ceq $Status) "Expected object acceptance: $Label"
    }
    $writerTemplates = [ordered]@{
        app = { param($a) $a.App.properties.template }
        revision = { param($a) $a.Revisions.value[0].properties.template }
        both = { param($a) $a.App.properties.template; $a.Revisions.value[0].properties.template }
    }
    $mainResourceDrifts = [ordered]@{
        'resources missing' = { param($t) $t.containers[0].Remove('resources') }
        'resources null' = { param($t) $t.containers[0].resources = $null }
        'resources empty' = { param($t) $t.containers[0].resources = @{} }
        'resources list' = { param($t) $t.containers[0].resources = @($t.containers[0].resources) }
        'resources key case' = { param($t) $c = $t.containers[0]; $r = $c.resources; $c.Remove('resources'); $c['Resources'] = $r }
        'cpu' = { param($t) $t.containers[0].resources.cpu = 0.5 }
        'cpu with its default' = { param($t) $r = $t.containers[0].resources; $r.cpu = 0.5; $r.ephemeralStorage = '2Gi' }
        'cpu text' = { param($t) $t.containers[0].resources.cpu = '0.25' }
        'cpu missing' = { param($t) $t.containers[0].resources.Remove('cpu') }
        'cpu key case' = { param($t) $r = $t.containers[0].resources; $r.Remove('cpu'); $r['CPU'] = 0.25 }
        'memory' = { param($t) $t.containers[0].resources.memory = '1Gi' }
        'memory text case' = { param($t) $t.containers[0].resources.memory = '0.5gi' }
        'memory missing with default' = { param($t) $r = $t.containers[0].resources; $r.Remove('memory'); $r.ephemeralStorage = '1Gi' }
        'ephemeral size' = { param($t) $t.containers[0].resources.ephemeralStorage = '2Gi' }
        'ephemeral text case' = { param($t) $t.containers[0].resources.ephemeralStorage = '1gi' }
        'ephemeral spacing' = { param($t) $t.containers[0].resources.ephemeralStorage = '1Gi ' }
        'ephemeral empty' = { param($t) $t.containers[0].resources.ephemeralStorage = '' }
        'ephemeral number' = { param($t) $t.containers[0].resources.ephemeralStorage = 1 }
        'ephemeral null' = { param($t) $t.containers[0].resources.ephemeralStorage = $null }
        'ephemeral list' = { param($t) $t.containers[0].resources.ephemeralStorage = @('1Gi') }
        'ephemeral key case' = { param($t) $t.containers[0].resources['EphemeralStorage'] = '1Gi' }
        'ephemeral only' = { param($t) $t.containers[0].resources = @{ ephemeralStorage = '1Gi' } }
        'extra resource' = { param($t) $t.containers[0].resources.gpu = 0 }
        'extra resource with default' = { param($t) $r = $t.containers[0].resources; $r.ephemeralStorage = '1Gi'; $r.gpu = 0 }
    }
    foreach ($where in $writerTemplates.Keys) {
        $select = $writerTemplates[$where]
        Assert-WriterAccepted "generic ephemeral default ($where)" {
            param($a) foreach ($t in & $select $a) { $t.containers[0].resources.ephemeralStorage = '1Gi' }
        } $recording 'WriterSnapshotMatchesRender'
        foreach ($label in $mainResourceDrifts.Keys) {
            $drift = $mainResourceDrifts[$label]
            Assert-RefusedForms "generic $label ($where)" { param($a) foreach ($t in & $select $a) { & $drift $t } } $recording
        }
    }
    Assert-RefusedForms 'generic render ephemeral default' { param($a) $a.Render.properties.template.containers[0].resources.ephemeralStorage = '1Gi' } $recording
    # The default is the size for the stated cpu, and 0.75 vCPU has none.
    function Set-GenericCpu($a, [double]$Cpu, [string]$Memory) {
        $a.Config.WriterCpu = $Cpu; $a.Config.WriterMemory = $Memory
        foreach ($t in Get-InstalledTemplates $a) { $t.containers[0].resources.cpu = $Cpu; $t.containers[0].resources.memory = $Memory }
    }
    Assert-WriterAccepted 'generic cpu 0.5 default' {
        param($a) Set-GenericCpu $a 0.5 '1Gi'; $a.App.properties.template.containers[0].resources.ephemeralStorage = '2Gi'
    } $recording 'WriterSnapshotMatchesRender'
    Assert-RefusedForms 'generic cpu 0.5 with the 0.25 vCPU size' {
        param($a) Set-GenericCpu $a 0.5 '1Gi'; $a.App.properties.template.containers[0].resources.ephemeralStorage = '1Gi'
    } $recording
    Assert-WriterAccepted 'generic cpu 0.75' { param($a) Set-GenericCpu $a 0.75 '1.5Gi' } $recording 'WriterSnapshotMatchesRender'
    foreach ($storage in '1Gi', '2Gi', '4Gi', '8Gi') {
        Assert-RefusedForms "generic cpu 0.75 ephemeral $storage" {
            param($a) Set-GenericCpu $a 0.75 '1.5Gi'; $a.Revisions.value[0].properties.template.containers[0].resources.ephemeralStorage = $storage
        } $recording
    }

    # Scale binds whole in both modes: the replica limits, the rendered empty rule list and no
    # other field. ACA reads that empty list back as an explicit null under the exact key, in the
    # app and the active revision; an omitted, renamed, malformed or non-empty list never passes.
    $writerModes = @(@('generic', $recording, 'WriterSnapshotMatchesRender'), @('installed', $installed, 'InstalledWriterSnapshotMatchesRender'))
    $writerScaleDrifts = [ordered]@{
        'rules missing' = { param($t) $t.scale.Remove('rules') }
        'null rules key case' = { param($t) $t.scale.Remove('rules'); $t.scale['Rules'] = $null }
        'empty rules key case' = { param($t) $t.scale.Remove('rules'); $t.scale['Rules'] = @() }
        'rule' = { param($t) $t.scale.rules = @(@{ name = 'writer-http'; http = @{ metadata = @{ concurrentRequests = '1' } } }) }
        'null rule' = { param($t) $t.scale.rules = @($null) }
        'empty rule' = { param($t) $t.scale.rules = @(@{}) }
        'rules text' = { param($t) $t.scale.rules = '' }
        'rules number' = { param($t) $t.scale.rules = 0 }
        'rules false' = { param($t) $t.scale.rules = $false }
        'rules dictionary' = { param($t) $t.scale.rules = @{} }
        'cooldown' = { param($t) $t.scale.cooldownPeriod = 300 }
        'null rules with cooldown' = { param($t) $t.scale.rules = $null; $t.scale.cooldownPeriod = 300 }
        'null rules with polling' = { param($t) $t.scale.rules = $null; $t.scale.pollingInterval = 30 }
        'null rules with null field' = { param($t) $t.scale.rules = $null; $t.scale.pollingInterval = $null }
        'null rules with maximum' = { param($t) $t.scale.rules = $null; $t.scale.maxReplicas = 2 }
        'null rules with maximum text' = { param($t) $t.scale.rules = $null; $t.scale.maxReplicas = '1' }
        'null rules without maximum' = { param($t) $t.scale.rules = $null; $t.scale.Remove('maxReplicas') }
        'scale null' = { param($t) $t.scale = $null }
        'scale missing' = { param($t) $t.Remove('scale') }
        'scale key case' = { param($t) $s = $t.scale; $t.Remove('scale'); $t['Scale'] = $s }
        'scale list' = { param($t) $t.scale = @($t.scale) }
    }
    foreach ($mode in $writerModes) {
        $name, $source, $status = $mode
        foreach ($where in $writerTemplates.Keys) {
            $select = $writerTemplates[$where]
            Assert-WriterAccepted "null scale rules ($name, $where)" { param($a) foreach ($t in & $select $a) { $t.scale.rules = $null } } $source $status
            foreach ($label in $writerScaleDrifts.Keys) {
                $drift = $writerScaleDrifts[$label]
                Assert-RefusedForms "scale $label ($name, $where)" { param($a) foreach ($t in & $select $a) { & $drift $t } } $source
            }
        }
        Assert-RefusedForms "render null scale rules ($name)" { param($a) $a.Render.properties.template.scale.rules = $null } $source
        Assert-RefusedForms "render and templates null scale rules ($name)" { param($a) foreach ($t in Get-InstalledTemplates $a) { $t.scale.rules = $null } } $source
    }
    # The observed live shape: the main default on the app alone, null rules on the app and revision.
    Assert-WriterAccepted 'generic live readback' {
        param($a)
        $a.App.properties.template.containers[0].resources.ephemeralStorage = '1Gi'
        foreach ($t in $a.App.properties.template, $a.Revisions.value[0].properties.template) { $t.scale.rules = $null }
    } $recording 'WriterSnapshotMatchesRender'
    Assert-WriterAccepted 'installed readback' {
        param($a)
        Set-Ephemeral $a.App.properties.template '1Gi' '1Gi'
        foreach ($t in $a.App.properties.template, $a.Revisions.value[0].properties.template) { $t.scale.rules = $null }
    } $installed 'InstalledWriterSnapshotMatchesRender'
    # Direct PowerShell inputs, with no JSON round trip after the change: an enumerable other than
    # a string, dictionary, PSCustomObject or list is refused, not unrolled, so a one-item or empty
    # Queue cannot stand in for its item or for the explicit null rules. Supported shapes still bind.
    $enumerableDrifts = [ordered]@{
        'null rules queue' = { param($t) $q = [Collections.Generic.Queue[object]]::new(); $q.Enqueue($null); $t.scale.rules = $q }
        'empty rules queue' = { param($t) $t.scale.rules = [Collections.Generic.Queue[object]]::new() }
        'null rules stack' = { param($t) $s = [Collections.Generic.Stack[object]]::new(); $s.Push($null); $t.scale.rules = $s }
        'memory queue' = { param($t) $q = [Collections.Generic.Queue[string]]::new(); $q.Enqueue('0.5Gi'); $t.containers[0].resources.memory = $q }
        'memory set' = { param($t) $t.containers[0].resources.memory = [Collections.Generic.HashSet[string]]::new([string[]]@('0.5Gi')) }
        'cpu queue' = { param($t) $q = [Collections.Generic.Queue[object]]::new(); $q.Enqueue(0.25); $t.containers[0].resources.cpu = $q }
        'resources queue' = { param($t) $q = [Collections.Generic.Queue[object]]::new(); $q.Enqueue($t.containers[0].resources); $t.containers[0].resources = $q }
        'scale queue' = { param($t) $q = [Collections.Generic.Queue[object]]::new(); $q.Enqueue($t.scale); $t.scale = $q }
    }
    $supportedShapes = [ordered]@{
        'empty rules list' = { param($t) $t.scale.rules = [Collections.Generic.List[object]]::new() }
        'empty rules array list' = { param($t) $t.scale.rules = [Collections.ArrayList]::new() }
        'resources object' = { param($t) $r = $t.containers[0].resources; $t.containers[0].resources = [pscustomobject]@{ cpu = $r.cpu; memory = $r.memory } }
        'resources dictionary' = {
            param($t) $d = [Collections.Generic.Dictionary[string, object]]::new()
            foreach ($k in 'cpu', 'memory') { $d[$k] = $t.containers[0].resources[$k] }
            $t.containers[0].resources = $d
        }
    }
    foreach ($mode in $writerModes) {
        $name, $source, $status = $mode
        foreach ($where in $writerTemplates.Keys) {
            $select = $writerTemplates[$where]
            foreach ($label in $enumerableDrifts.Keys) {
                $drift = $enumerableDrifts[$label]
                Assert-Refused "direct $label ($name, $where)" { param($a) foreach ($t in & $select $a) { & $drift $t } } $source
            }
            foreach ($label in $supportedShapes.Keys) {
                $drift = $supportedShapes[$label]
                Assert-WriterAccepted "direct $label ($name, $where)" { param($a) foreach ($t in & $select $a) { & $drift $t } } $source $status
            }
        }
    }
    foreach ($where in $writerTemplates.Keys) {
        $select = $writerTemplates[$where]
        Assert-Refused "direct init memory queue ($where)" {
            param($a) foreach ($t in & $select $a) { $q = [Collections.Generic.Queue[string]]::new(); $q.Enqueue('0.5Gi'); $t.initContainers[0].resources.memory = $q }
        } $installed
    }

    # A live ACA app readback added username and passwordSecretRef, both exactly empty strings, to
    # the one generated managed-identity registry. Only that pair, in the app alone, is admitted.
    function Set-RegistryCredentialPair($c, $User, $Password) {
        $r = $c.registries[0]
        $c.registries = @([ordered]@{ server = $r.server; username = $User; passwordSecretRef = $Password; identity = $r.identity })
    }
    $registryVariants = @(@('generic', $recording, 'WriterSnapshotMatchesRender'), @('installed', $installed, 'InstalledWriterSnapshotMatchesRender'))
    foreach ($variant in $registryVariants) {
        $name, $source, $status = $variant
        $paired = Copy-Recording $source
        Set-RegistryCredentialPair $paired.App.properties.configuration '' ''
        foreach ($form in 'dictionary', 'object') {
            if ($form -ceq 'object') { ConvertTo-ObjectForm $paired }
            $before = ConvertTo-Json $paired -Depth 100
            Assert ((Test-VLiteHaStandaloneWriterInventory @paired).status -ceq $status) "Expected the empty registry pair ($name, $form)."
            Assert ((ConvertTo-Json $paired -Depth 100) -ceq $before) "The registry check altered its inputs ($name, $form)."
        }
    }
    $registryDrifts = [ordered]@{
        'username only' = { param($c) $c.registries[0].username = '' }
        'password only' = { param($c) $c.registries[0].passwordSecretRef = '' }
        'null pair' = { param($c) Set-RegistryCredentialPair $c $null $null }
        'null username' = { param($c) Set-RegistryCredentialPair $c $null '' }
        'null password' = { param($c) Set-RegistryCredentialPair $c '' $null }
        'username value' = { param($c) Set-RegistryCredentialPair $c 'synthetic' '' }
        'password reference' = { param($c) Set-RegistryCredentialPair $c '' 'encryption-key-g1' }
        'credential pair' = { param($c) Set-RegistryCredentialPair $c 'synthetic' 'synthetic' }
        'whitespace username' = { param($c) Set-RegistryCredentialPair $c ' ' '' }
        'whitespace password' = { param($c) Set-RegistryCredentialPair $c '' ' ' }
        'numeric username' = { param($c) Set-RegistryCredentialPair $c 0 '' }
        'boolean password' = { param($c) Set-RegistryCredentialPair $c '' $false }
        'list username' = { param($c) Set-RegistryCredentialPair $c @('') '' }
        'dictionary password' = { param($c) Set-RegistryCredentialPair $c '' @{} }
        'username key case' = { param($c) Set-RegistryCredentialPair $c '' ''; $r = $c.registries[0]; $r.Remove('username'); $r['Username'] = '' }
        'password key case' = { param($c) Set-RegistryCredentialPair $c '' ''; $r = $c.registries[0]; $r.Remove('passwordSecretRef'); $r['PasswordSecretRef'] = '' }
        'extra field' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries[0].owner = '' }
        'extra field without pair' = { param($c) $c.registries[0].owner = '' }
        'extra field hidden by Count' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries[0].owner = ''; $c.registries[0]['Count'] = 4 }
        'pair identity' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries[0].identity += '-other' }
        'pair identity case' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries[0].identity = $c.registries[0].identity.ToUpperInvariant() }
        'pair missing identity' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries[0].Remove('identity') }
        'pair server' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries[0].server = 'other.example.invalid' }
        'pair server case' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries[0].server = $c.registries[0].server.ToUpperInvariant() }
        'pair missing server' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries[0].Remove('server') }
        'two pairs' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries = @($c.registries[0], $c.registries[0]) }
        'pair and generated' = { param($c) $g = $c.registries[0]; Set-RegistryCredentialPair $c '' ''; $c.registries = @($g, $c.registries[0]) }
        'pair scalar' = { param($c) Set-RegistryCredentialPair $c '' ''; $c.registries = $c.registries[0] }
        'no registries' = { param($c) $c.registries = @() }
    }
    foreach ($variant in $registryVariants) {
        $name, $source, $status = $variant
        foreach ($label in $registryDrifts.Keys) {
            $drift = $registryDrifts[$label]
            Assert-RefusedForms "registry $label ($name)" { param($a) & $drift $a.App.properties.configuration } $source
        }
        # The render, and the expectation rebuilt from it, keep the generated registry exactly.
        Assert-RefusedForms "render registry pair ($name)" { param($a) Set-RegistryCredentialPair $a.Render.properties.configuration '' '' } $source
        Assert-RefusedForms "render and app registry pair ($name)" {
            param($a)
            foreach ($c in $a.Render.properties.configuration, $a.App.properties.configuration) { Set-RegistryCredentialPair $c '' '' }
        } $source
    }

    # Dictionary entries named Keys, Count or PSBase never hide an added field, in hashtable or
    # PSCustomObject form, in the render, the app or the active revision.
    $shadows = [ordered]@{
        'Keys' = { param($d) $names = @($d.PSBase.Keys); $d['owner'] = 'synthetic'; $d['Keys'] = $names }
        'Count' = { param($d) $n = $d.PSBase.Count; $d['owner'] = 'synthetic'; $d['Count'] = $n }
        'Keys and Count' = { param($d) $names = @($d.PSBase.Keys); $n = $d.PSBase.Count; $d['owner'] = 'synthetic'; $d['Keys'] = $names; $d['Count'] = $n }
    }
    $shadowTargets = [ordered]@{
        'init container' = { param($t) $t.initContainers[0] }
        'init resources' = { param($t) $t.initContainers[0].resources }
        'init key reference' = { param($t) $t.initContainers[0].env[0] }
        'main resources' = { param($t) $t.containers[0].resources }
        'scale' = { param($t) $t.scale }
        'bundle volume' = { param($t) @($t.volumes | Where-Object name -CEQ 'seed-install')[0] }
        'bundle projection' = { param($t) @($t.volumes | Where-Object name -CEQ 'seed-install')[0].secrets[0] }
    }
    foreach ($shadow in $shadows.PSBase.Keys) {
        $hide = $shadows[$shadow]
        foreach ($target in $shadowTargets.Keys) {
            $select = $shadowTargets[$target]
            Assert-RefusedForms "$target hidden by $shadow (render)" { param($a) & $hide (& $select $a.Render.properties.template) }
            Assert-RefusedForms "$target hidden by $shadow (app)" { param($a) & $hide (& $select $a.App.properties.template) }
            Assert-RefusedForms "$target hidden by $shadow (revision)" { param($a) & $hide (& $select $a.Revisions.value[0].properties.template) }
        }
        Assert-RefusedForms "tags hidden by $shadow (render)" { param($a) & $hide $a.Render.tags }
        Assert-RefusedForms "tags hidden by $shadow (app)" { param($a) & $hide $a.App.tags }
        Assert-RefusedForms "tags hidden by $shadow (consistent)" { param($a) & $hide $a.Render.tags; & $hide $a.App.tags }
        Assert-RefusedForms "generic tags hidden by $shadow" { param($a) & $hide $a.Render.tags; & $hide $a.App.tags } $recording
        foreach ($where in $writerTemplates.Keys) {
            $select = $writerTemplates[$where]
            Assert-RefusedForms "generic main resources hidden by $shadow ($where)" { param($a) foreach ($t in & $select $a) { & $hide $t.containers[0].resources } } $recording
            Assert-RefusedForms "generic scale hidden by $shadow ($where)" { param($a) foreach ($t in & $select $a) { & $hide $t.scale } } $recording
        }
    }
    Assert-RefusedForms 'render key secret with Count' { param($a) @($a.Render.properties.configuration.secrets | Where-Object name -CEQ $keyName)[0]['Count'] = 2 }
    Assert-RefusedForms 'render bundle secret with Count' { param($a) @($a.Render.properties.configuration.secrets | Where-Object name -CEQ $bundleName)[0]['Count'] = 2 }
    Assert-RefusedForms 'generic render key secret with Count' {
        param($a) @($a.Render.properties.configuration.secrets | Where-Object name -CEQ 'encryption-key-g1')[0]['Count'] = 2
    } $recording
    # A render secret named Count cannot pass as the builder's secret count.
    foreach ($n in 0..6) {
        foreach ($source in $installed, $recording) {
            Assert-Refused "secret named Count ($n)" {
                param($a)
                $a.Render.properties.configuration.secrets += @{ name = 'Count'; value = "$n" }
                $a.App.properties.configuration.secrets += @{ name = 'Count' }
            } $source
        }
    }
    Assert-Refused 'generic dictionary tags hidden by Keys and Count' {
        param($a)
        $d = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
        foreach ($k in $a.App.tags.PSBase.Keys) { $d[$k] = $a.App.tags[$k] }
        & $shadows['Keys and Count'] $d
        $a.App.tags = $d
    } $installed
    # ConvertFrom-Json reserves PSBase; a hashtable entry of that name is an ordinary added field.
    Assert-Refused 'init PSBase entry' { param($a) $i = $a.App.properties.template.initContainers[0]; $i['PSBase'] = @{ Count = $i.PSBase.Count } } $installed
    Assert-Refused 'tags PSBase entry' { param($a) foreach ($t in $a.Render.tags, $a.App.tags) { $t['PSBase'] = @{ Count = $t.PSBase.Count } } } $installed
    Assert-Refused 'wrapped tags hidden by Keys and Count' { param($a) & $shadows['Keys and Count'] $a.App.tags; $a.App.tags = [psobject]$a.App.tags } $installed
    Assert-Refused 'wrapped init hidden by Keys and Count' {
        param($a)
        $t = $a.App.properties.template
        & $shadows['Keys and Count'] $t.initContainers[0]
        $t.initContainers = @([psobject]$t.initContainers[0])
    } $installed

    # Custody names compare ordinally: a culture-equal variant (soft hyphen) is never custody.
    $softKey = $keyName.Insert(1, "`u{ad}")
    Assert-Refused 'culture-equal key name' { param($a) Rename-InstalledSecret $a $keyName $softKey } $installed
    Assert-Refused 'culture-equal bundle name' { param($a) Rename-InstalledSecret $a $bundleName $bundleName.Insert(1, "`u{ad}") } $installed
    Assert-Refused 'culture-equal extra key' {
        param($a)
        $a.Render.properties.configuration.secrets += @{ name = $softKey; value = $key }
        $a.App.properties.configuration.secrets += @{ name = $softKey }
    } $installed
    $variant = Copy-Recording $installed.Render
    $variant.properties.configuration.secrets += @{ name = $softKey; value = $key }
    $suffix = $installed.ExpectedRevision.Substring("$($config.WriterName)--".Length)
    $softCustody = $false
    try {
        New-VLiteWriterInventoryExpected (ConvertTo-VLiteGatewayInventoryObject $variant) (ConvertTo-VLiteGatewayInventoryObject $installed.Config) `
            $suffix $obs $starts (New-VLiteWriterInstalledBinding $operation $session) | Out-Null
    } catch { $softCustody = $true }
    Assert $softCustody 'A culture-equal custody name must not be extracted as custody.'

    # Application, revision, replica, role and issuer context stay bound in explicit mode.
    Assert-Refused 'installed identity' { param($a) $a.App.identity.userAssignedIdentities = @{ other = @{} } } $installed
    Assert-Refused 'installed issuer audience' { param($a) $a.Config.WriterAudience = 'other-audience' } $installed
    Assert-Refused 'installed reader args' { param($a) $a.Revisions.value[0].properties.template.containers[0].args[2] = 'reader' } $installed
    Assert-Refused 'installed plain server' { param($a) $a.App.properties.template.containers[0].command = @('/usr/local/bin/vlite-server') } $installed
    Assert-Refused 'installed sidecar' { param($a) $a.App.properties.template.containers += @{ name = 'sidecar'; image = $a.ExpectedImage } } $installed
    Assert-Refused 'installed image pin' { param($a) $a.ExpectedImage = 'vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('cd' * 32) } $installed
    Assert-Refused 'installed second active revision' {
        param($a)
        $a.Revisions.value += @{ name = $priorName; id = "$appId/revisions/$priorName"; properties = @{ active = $true; replicas = 0 } }
        $a.ReplicaInventories += @{ revisionName = $priorName; inventory = @{ value = @() } }
    } $installed
    Assert-Refused 'installed two replicas' { param($a) $a.Revisions.value[0].properties.replicas = 2 } $installed
    Assert-Refused 'installed missing replica' { param($a) $a.ReplicaInventories[0].inventory.value = @() } $installed
    Assert-Refused 'installed restart count' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.containers[0].Remove('restartCount') } $installed
    Assert-Refused 'installed observation not selected' { param($a) $a.Remove('ObservationStorageName') } $installed
    Assert-Refused 'installed ledger not selected' { param($a) $a.Remove('LaunchLedgerStorageName') } $installed
    Assert-Refused 'installed app failed' { param($a) $a.App.properties.provisioningState = 'Failed' } $installed
    Assert-Refused 'installed plaintext config' { param($a) $a.Config.WriterEncrypted = $false } $installed
    Assert-Refused 'replica second init' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.initContainers = @(@{ name = 'seed-install' }, @{ name = 'seed-install' }) } $installed
    Assert-Refused 'replica other init' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.initContainers = @(@{ name = 'other' }) } $installed
    Assert-Refused 'replica init scalar' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.initContainers = @{ name = 'seed-install' } } $installed
    Assert-Refused 'replica init unnamed' { param($a) $a.ReplicaInventories[0].inventory.value[0].properties.initContainers = @(@{ runningState = 'Terminated' }) } $installed

    # Both roles must accept the very same prepare.ps1 run, including its fixture tags.
    $gw = [IO.File]::ReadAllText((Join-Path $out 'gateway.json')) | ConvertFrom-Json -AsHashtable
    $gwApp = Copy-Recording $gw
    $gwApp.id = "$($appId.Substring(0, $appId.LastIndexOf('/')))/$($config.GatewayName)"
    $gwName = "$($config.GatewayName)--$($gw.properties.template.revisionSuffix)"
    $gwApp.properties.provisioningState = 'Succeeded'
    $gwApp.properties.latestRevisionName = $gwName
    $gwApp.properties.latestReadyRevisionName = $gwName
    $gwApp.properties.configuration.ingress.fqdn = 'gateway.example.invalid'
    $gwApp.properties.configuration.secrets = @($gw.properties.configuration.secrets | ForEach-Object { @{ name = $_.name } })
    $gwRevision = Copy-Recording $revision
    $gwRevision.name = $gwName
    $gwRevision.id = "$($gwApp.id)/revisions/$gwName"
    $gwRevision.properties.template = Copy-Recording $gw.properties.template
    $gwRevision.properties.replicas = 2
    $members = @(foreach ($i in 1, 2) {
        $member = Copy-Recording $replica
        $member.name = "$gwName-sample$i"
        $member.id = "$($gwRevision.id)/replicas/$($member.name)"
        $member
    })
    $gateway = @{
        App = $gwApp; Revisions = @{ value = @($gwRevision) }
        ReplicaInventories = @(@{ revisionName = $gwName; inventory = @{ value = $members } })
        Render = $gw; Config = $config; ExpectedImage = $config.Image
        ExpectedRevision = $gwName; ExpectedFqdn = $gwApp.properties.configuration.ingress.fqdn
        ObservationStorageName = $obs; LaunchLedgerStorageName = $starts
    }
    Assert ((Test-VLiteHaStandaloneGatewayInventory @gateway).minimumLaunches.Count -eq 2) 'Prepared gateway must match its snapshot.'
    Assert (-not (Test-VLiteHaStandaloneGatewayInventory @gateway).Contains('sessionTagBound')) 'An untagged gateway must not report a session binding.'

    # The installed gateway carries only the same session tag; -ExpectedSessionId binds it exactly.
    $gatewayRefusal = 'gateway_inventory_refused: invalid, incomplete, or contradictory evidence; details withheld.'
    function Assert-GatewayRefused([string]$Label, [scriptblock]$Change) {
        $a = Copy-Recording $script:sessionGateway
        & $Change $a
        $errorText = $null
        try { Test-VLiteHaStandaloneGatewayInventory @a | Out-Null } catch { $errorText = $_.Exception.Message }
        Assert ($errorText -ceq $gatewayRefusal) "Expected safe gateway refusal: $Label"
    }
    $script:sessionGateway = Copy-Recording $gateway
    foreach ($m in $sessionGateway.Render, $sessionGateway.App) { $m.tags['vlite-session'] = $session }
    $sessionGateway.ExpectedSessionId = $session
    $bound = Test-VLiteHaStandaloneGatewayInventory @sessionGateway
    Assert ($bound.sessionTagBound -is [bool] -and $bound.sessionTagBound -and $bound.qualified -eq $false -and
        $bound.fleetFallbackCounterProven -eq $false -and $bound.minimumLaunches.Count -eq 2) 'The installed gateway must match its session-tagged snapshot.'
    Assert ((Test-VLiteHaStandaloneWriterInventory @installed).installedSeedInit) 'The installed writer from the same session must still validate.'
    Assert-GatewayRefused 'session tag without explicit session' { param($a) $a.Remove('ExpectedSessionId') }
    Assert-GatewayRefused 'explicit session on untagged gateway' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags.Remove('vlite-session') } }
    Assert-GatewayRefused 'other expected session' { param($a) $a.ExpectedSessionId = $otherSession }
    Assert-GatewayRefused 'consistent other session' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags['vlite-session'] = $otherSession } }
    Assert-GatewayRefused 'app session drift' { param($a) $a.App.tags['vlite-session'] = $otherSession }
    Assert-GatewayRefused 'uppercase expected session' { param($a) $a.ExpectedSessionId = $session.ToUpperInvariant() }
    Assert-GatewayRefused 'uppercase session tag' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags['vlite-session'] = $session.ToUpperInvariant() } }
    Assert-GatewayRefused 'null expected session' { param($a) $a.ExpectedSessionId = $null }
    Assert-GatewayRefused 'array expected session' { param($a) $a.ExpectedSessionId = @($session) }
    Assert-GatewayRefused 'extra gateway tag' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags.owner = 'synthetic' } }
    Assert-GatewayRefused 'gateway fixture tag missing' { param($a) foreach ($m in $a.Render, $a.App) { $m.tags.Remove('vliteHaFixture') } }
    Assert-GatewayRefused 'installed writer as gateway' {
        param($a)
        foreach ($n in 'App', 'Revisions', 'ReplicaInventories', 'Render') { $a[$n] = Copy-Recording $installed[$n] }
        $a.ExpectedRevision = $installed.ExpectedRevision; $a.ExpectedFqdn = $installed.App.properties.configuration.ingress.fqdn
    }
    Assert-Refused 'session gateway as installed writer' {
        param($a)
        foreach ($n in 'App', 'Revisions', 'ReplicaInventories', 'Render') { $a[$n] = Copy-Recording $sessionGateway[$n] }
        $a.ExpectedRevision = $sessionGateway.ExpectedRevision
    } $installed

    # Opt-in synthetic writer hold after exit. Only -HoldAfterWriterExit selects it, never the
    # recording: the flag must then be the writer command's last entry, exactly once, in the
    # render, the app and the active revision, and absent from all three otherwise.
    $holdOut = Join-Path $root 'hold-render'
    & $prepare -Image ('vlitehaq121346b476.azurecr.io/vlite-s8@sha256:' + ('ab' * 32)) -Location 'westus2' `
        -SubnetId '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-delivery-1212-46b476/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet' `
        -EnvironmentDomain 'example.westus2.azurecontainerapps.io' -SigningKeyFile $signing -PublicKeyBundleFile $bundle `
        -OutDir $holdOut -NfsShareName 'ha-sa-test-share' -NfsStorageName 'ha-sa-test-nfs' `
        -Encrypted -ReaderOnlyQualification -CausalWriter -ObservationStorageName $obs -LaunchLedgerStorageName $starts -HoldAfterWriterExit *>&1 | Out-Null
    $hold = '--hold-after-writer-exit'
    $holdCommand = @($command) + $hold
    $holdRender = [IO.File]::ReadAllText((Join-Path $holdOut 'writer.json')) | ConvertFrom-Json -AsHashtable
    Assert ((@($holdRender.properties.template.containers[0].command) -join ' ') -ceq ($holdCommand -join ' ')) 'Unexpected rendered holding writer command.'
    function Set-WriterCommand($a, [string[]]$Value, [string[]]$Where = @('Render', 'App', 'Revision')) {
        if ('Render' -cin $Where) { $a.Render.properties.template.containers[0].command = $Value }
        if ('App' -cin $Where) { $a.App.properties.template.containers[0].command = $Value }
        if ('Revision' -cin $Where) { $a.Revisions.value[0].properties.template.containers[0].command = $Value }
    }
    $script:holding = Copy-Recording $recording
    Set-WriterCommand $holding $holdCommand
    $holding.HoldAfterWriterExit = $true
    $held = Test-VLiteHaStandaloneWriterInventory @holding
    Assert ($held.status -ceq 'WriterSnapshotMatchesRender' -and $held.holdAfterWriterExit -is [bool] -and $held.holdAfterWriterExit -and
        $held.causalWriter -and $held.launchLedger -and $held.qualified -eq $false -and $held.completeInventoryProven -eq $false -and
        $held.minimumLaunches[$replicaName] -eq 3) 'Unexpected holding summary.'
    Assert (-not $result.Contains('holdAfterWriterExit') -and -not $seeded.Contains('holdAfterWriterExit')) 'Only the explicit opt-in may report a hold.'
    $explicitDefault = Copy-Recording $recording
    $explicitDefault.HoldAfterWriterExit = $false
    Assert (-not (Test-VLiteHaStandaloneWriterInventory @explicitDefault).Contains('holdAfterWriterExit')) 'An explicit false switch is the default.'
    $holdObjects = @{} + $holding
    foreach ($name in 'App', 'Revisions', 'Render') { $holdObjects[$name] = ConvertTo-Json $holding[$name] -Depth 100 | ConvertFrom-Json }
    Assert ((Test-VLiteHaStandaloneWriterInventory @holdObjects).holdAfterWriterExit) 'Holding object input must validate.'

    # Never inferred from the recording, and the switch never invents the flag.
    Assert-Refused 'consistent hold flag without the switch' { param($a) $a.Remove('HoldAfterWriterExit') } $holding
    Assert-Refused 'consistent hold flag with a false switch' { param($a) $a.HoldAfterWriterExit = $false } $holding
    Assert-Refused 'switch on the default writer' { param($a) $a.HoldAfterWriterExit = $true }
    # Contradictory inventory: every proper subset of the three carriers, with and without the switch.
    foreach ($where in @(@('Render'), @('App'), @('Revision'), @('Render', 'App'), @('Render', 'Revision'), @('App', 'Revision'))) {
        Assert-Refused "hold flag only in $($where -join '+')" { param($a) Set-WriterCommand $a $holdCommand $where }
        Assert-Refused "switch with hold flag only in $($where -join '+')" { param($a) Set-WriterCommand $a $holdCommand $where; $a.HoldAfterWriterExit = $true }
    }
    foreach ($bad in @(
            (@($command[0..4]) + $hold + '--causal-writer'),
            (@($command[0..3]) + $hold + @($command[4..5])),
            (@($command[0..4]) + $hold),
            ($holdCommand + $hold),
            (@($command) + '--Hold-After-Writer-Exit'),
            (@($command) + '--hold-after-writer-exit=1'),
            (@($command) + '--hold'))) {
        Assert-Refused "misplaced hold flag $($bad[4..($bad.Count - 1)] -join ' ')" { param($a) Set-WriterCommand $a $bad } $holding
    }
    Assert-Refused 'hold flag in server arguments' {
        param($a) foreach ($t in Get-InstalledTemplates $a) { $t.containers[0].args = @($t.containers[0].args) + $hold }
    } $holding
    Assert-Refused 'hold switch on other app' { param($a) $a.App.properties.template.containers[0].command = $command } $holding
    Assert-Refused 'hold switch on other revision' { param($a) $a.Revisions.value[0].properties.template.containers[0].command = $command } $holding

    # The installed seed-init variant composes with the explicit hold, under the same rules.
    $installedHolding = Copy-Recording $installed
    Set-WriterCommand $installedHolding $holdCommand
    $installedHolding.HoldAfterWriterExit = $true
    $installedHeld = Test-VLiteHaStandaloneWriterInventory @installedHolding
    Assert ($installedHeld.status -ceq 'InstalledWriterSnapshotMatchesRender' -and $installedHeld.installedSeedInit -and
        $installedHeld.holdAfterWriterExit -is [bool] -and $installedHeld.holdAfterWriterExit) 'Unexpected installed holding summary.'
    Assert-Refused 'installed hold flag without the switch' { param($a) $a.Remove('HoldAfterWriterExit') } $installedHolding
    Assert-Refused 'installed switch without the hold flag' { param($a) $a.HoldAfterWriterExit = $true } $installed
    Assert-Refused 'installed hold flag only in the revision' {
        param($a) $a.Revisions.value[0].properties.template.containers[0].command = $holdCommand
    } $installed
    Assert-Refused 'installed hold flag removed from the app' { param($a) $a.App.properties.template.containers[0].command = $command } $installedHolding
    Write-Host 'standalone-writer-inventory tests passed.'
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
