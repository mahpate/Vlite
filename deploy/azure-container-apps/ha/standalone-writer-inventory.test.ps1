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
function Assert-Refused([string]$Label, [scriptblock]$Change) {
    $a = Copy-Recording $script:recording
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
    Write-Host 'standalone-writer-inventory tests passed.'
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
