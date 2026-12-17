#Requires -Version 7.4
# Offline only. Turns the five private manifests that prepare.ps1 -Encrypted
# -ReaderOnlyQualification -CausalWriter -ObservationStorageName
# -LaunchLedgerStorageName renders for the designated generation-1 planned cut
# into their synthetic installed variant, the render that writer-inventory.ps1
# (-ExpectedOperationId/-ExpectedSessionId) checks. Nothing is read from or
# written to disk, Azure or the network.
#
# The caller authenticates the supplied key, seed bundle and installed
# bootstrap, and their cryptographic lineage. This file never interprets their
# contents: it checks only the runtime's shape bounds (64 lowercase hex key
# characters, a 1..64 KiB bundle, a non-blank bootstrap). Every refusal is one
# fixed, value-free error. -HoldAfterWriterExit states that the manifests come
# from prepare.ps1 -HoldAfterWriterExit; the writer command must then carry the
# hold flag, and without it must not. The manifests never select the mode.
# -PinGatewayConfig likewise states prepare.ps1 -PinGatewayConfig: the gateway must
# then carry exactly the pin of its own unchanged gateway-config bytes, and without
# it must not. The pin binds no key, bundle or target and proves no execution.
. (Join-Path $PSScriptRoot 'writer-inventory.ps1')
. (Join-Path $PSScriptRoot 'bootstrap-job.ps1')

$script:VLiteInstalledRenderRoles = @('writer', 'reader', 'gateway', 'boot-init', 'boot-route')
$script:VLiteInstalledRenderRefusal = 'installed_render_refused: invalid, incomplete, or contradictory input; details withheld.'

# One manifest's secrets as a table. Names are unique case-insensitively, so
# no name can shadow another; the exact names are bound by the final rebuild.
function Get-VLiteInstalledRenderSecrets($Manifest) {
    $list = $Manifest.properties.configuration.secrets
    if ($list -isnot [Collections.IList]) { throw 'secrets' }
    $table = @{}
    foreach ($secret in $list) {
        if ($secret -isnot [Collections.IDictionary] -or $secret.PSBase.Count -ne 2 -or $secret.name -isnot [string] -or
            $secret.value -isnot [string] -or $table.ContainsKey($secret.name)) { throw 'secrets' }
        $table[$secret.name] = $secret.value
    }
    return , $table
}

# The installed contract on one validated copy: the session tag everywhere; on
# the three key carriers the prepared key is replaced in place by the supplied
# key under its operation-bound name; on boot-init the bootstrap is the
# installed one; on writer and boot-init only, New-VLiteWriterInventoryExpected's
# seed-install additions (bundle secret, its Secret volume, one init container).
function ConvertTo-VLiteInstalledRenderRole($Manifest, [string]$Role, $Binding, [string]$Key, [string]$Bundle, [string]$Bootstrap) {
    $m = $Manifest
    $configuration = $m.properties.configuration
    $template = $m.properties.template
    $container = $template.containers[0]
    $m.tags['vlite-session'] = $Binding.session
    if ($Role -cin 'writer', 'reader', 'boot-init') {
        $secrets = @($configuration.secrets | Where-Object { $_.name -ceq 'encryption-key-g1' })
        $variables = @($container.env | Where-Object { $_.name -ceq 'VLITE_ENCRYPTION_KEY_HEX' })
        if ($secrets.Count -ne 1 -or $variables.Count -ne 1) { throw 'key custody' }
        $secrets[0].name = $Binding.keyName
        $secrets[0].value = $Key
        $variables[0].secretRef = $Binding.keyName
    }
    if ($Role -ceq 'boot-init') {
        $scripts = @($configuration.secrets | Where-Object { $_.name -ceq 'bootstrap-script' })
        if ($scripts.Count -ne 1) { throw 'bootstrap' }
        $scripts[0].value = $Bootstrap
    }
    if ($Role -cin 'writer', 'boot-init') {
        $data = @($container.volumeMounts | Where-Object { Test-VLiteGatewayInventoryEqual $_.mountPath '/data' })
        if ($data.Count -ne 1 -or -not (Test-VLiteGatewayInventoryEqual $data[0].volumeName 'vlite-data') -or
            $template.Contains('initContainers')) { throw 'installed shape' }
        $configuration.secrets = @($configuration.secrets) + @(@{ name = $Binding.bundleName; value = $Bundle })
        $template.volumes = @($template.volumes) + @(@{
                name = 'seed-install'; storageType = 'Secret'; secrets = @(@{ secretRef = $Binding.bundleName; path = 'bundle.json' })
            })
        $template.initContainers = @(@{
                name = 'seed-install'; image = $container.image; command = @('/usr/local/bin/vlite-server')
                args = @('tenant-deployment', 'seed-install', '--operation', $Binding.operation)
                resources = (ConvertTo-VLiteGatewayInventoryObject $container.resources)
                env = @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = $Binding.keyName })
                volumeMounts = @((ConvertTo-VLiteGatewayInventoryObject $data[0]), @{ volumeName = 'seed-install'; mountPath = '/run/vlite-seed' })
            })
    }
    return , $m
}

function New-VLiteHaInstalledRender {
    [CmdletBinding()]
    param($Config, $Manifests, $SessionId, $OperationId, $EncryptionKeyHex, $BundleJson, $InstalledBootstrap, [switch]$HoldAfterWriterExit,
        [switch]$PinGatewayConfig)
    $ErrorActionPreference = 'Stop'
    try {
        # Supplied values: shape only, never contents.
        $binding = New-VLiteWriterInstalledBinding $OperationId $SessionId
        if ($EncryptionKeyHex -isnot [string] -or $EncryptionKeyHex -cnotmatch '\A[0-9a-f]{64}\z' -or
            $BundleJson -isnot [string] -or $BundleJson.Length -eq 0 -or [Text.Encoding]::UTF8.GetByteCount($BundleJson) -gt 65536 -or
            $InstalledBootstrap -isnot [string] -or [string]::IsNullOrWhiteSpace($InstalledBootstrap)) { throw 'supplied values' }

        # Exactly the five roles, matched ordinally, each copied before any check
        # so that nothing here can change the caller's objects.
        if ($Config -isnot [hashtable] -or $Manifests -isnot [Collections.IDictionary] -or
            $Manifests.PSBase.Count -ne $script:VLiteInstalledRenderRoles.Count) { throw 'inputs' }
        foreach ($name in $Manifests.PSBase.Keys) {
            if ($name -isnot [string] -or [Array]::IndexOf($script:VLiteInstalledRenderRoles, $name) -lt 0) { throw 'roles' }
        }
        $cfg = ConvertTo-VLiteGatewayInventoryObject $Config
        $in = @{}
        foreach ($role in $script:VLiteInstalledRenderRoles) {
            $in[$role] = ConvertTo-VLiteGatewayInventoryObject $Manifests[$role]
            if ($in[$role] -isnot [Collections.IDictionary]) { throw 'manifest' }
        }

        # The designated generation-1, encrypted, planned-cut driver config.
        if (-not (Test-VLiteGatewayInventoryEqual $cfg.SecretGeneration 1) -or
            $cfg.WriterEncrypted -isnot [bool] -or -not $cfg.WriterEncrypted -or
            $cfg.PlannedMaintenanceCut -isnot [bool] -or -not $cfg.PlannedMaintenanceCut) { throw 'config' }
        Test-VLiteHaParameters -Config $cfg | Out-Null
        if (-not (Test-VLiteHaPlannedMaintenanceCut $cfg)) { throw 'config' }
        # prepare.ps1 assigns the same identity to all three roles and their storage targets.
        if (-not (Test-VLiteGatewayInventoryEqual $cfg.ReaderIdentityId $cfg.WriterIdentityId) -or
            -not (Test-VLiteGatewayInventoryEqual $cfg.GatewayIdentityId $cfg.WriterIdentityId) -or
            -not (Test-VLiteGatewayInventoryEqual $cfg.ControlTarget.client_id $cfg.ArchiveTarget.client_id)) { throw 'fixture identity' }
        $observation = "$($cfg.DeploymentId)-obs"
        $ledger = "$($cfg.DeploymentId)-starts"
        Assert-VLiteObservationStorage $cfg $observation
        Assert-VLiteLaunchLedgerStorage $cfg $ledger
        $environmentId = "/subscriptions/$($cfg.SubscriptionId)/resourceGroups/$($cfg.ResourceGroup)/providers/Microsoft.App/managedEnvironments/$($cfg.Environment)"

        # Writer: exactly the writer inventory's prepared (not yet installed) writer.
        $writer = $in.writer
        $suffix = $writer.properties.template.revisionSuffix
        Assert-VLiteWriterCommand $writer.properties.template -HoldAfterWriterExit:$HoldAfterWriterExit
        if (-not (Test-VLiteGatewayInventoryEqual $writer.properties.managedEnvironmentId $environmentId) -or
            $suffix -isnot [string] -or $suffix -cnotmatch '\Ag1-[a-f0-9]{12}\z' -or
            -not (Test-VLiteGatewayInventoryEqual $writer (New-VLiteWriterInventoryExpected $writer $cfg $suffix $observation $ledger $null `
                        -HoldAfterWriterExit:$HoldAfterWriterExit))) {
            throw 'writer'
        }
        $writerSecrets = Get-VLiteInstalledRenderSecrets $writer
        $key = $writerSecrets['encryption-key-g1']
        $readerSecrets = Get-VLiteInstalledRenderSecrets $in.reader
        $gatewaySecrets = Get-VLiteInstalledRenderSecrets $in.gateway
        foreach ($name in 'control-target-g1', 'verify-g1') {
            if (-not (Test-VLiteGatewayInventoryEqual $readerSecrets[$name] $writerSecrets[$name]) -or
                -not (Test-VLiteGatewayInventoryEqual $gatewaySecrets[$name] $writerSecrets[$name])) { throw 'shared projection' }
        }
        foreach ($name in 'archive-target-g1', 'backend-token-g1', 'backend-trust-g1', 'encryption-key-g1') {
            if (-not (Test-VLiteGatewayInventoryEqual $readerSecrets[$name] $writerSecrets[$name])) { throw 'backend projection' }
        }
        foreach ($json in $writerSecrets['control-target-g1'], $writerSecrets['archive-target-g1'],
            $writerSecrets['archive-policy-g1'], $writerSecrets['backend-trust-g1'],
            $readerSecrets['reader-config-g1'], $gatewaySecrets['gateway-config-g1']) {
            $document = [System.Text.Json.JsonDocument]::Parse([string]$json)
            try { Assert-VLiteGatewayInventoryJsonKeys $document.RootElement } finally { $document.Dispose() }
        }
        Assert-VLiteHaConfigDocument $writerSecrets['control-target-g1'] $cfg.ControlTarget 'Control target'

        # Reader: the same revision and prepared key, no observation, no bundle.
        $readerSecrets.Remove('encryption-key-g1')
        $readerConfig = $cfg.Clone()
        $readerConfig.Audience = $cfg.ReaderAudience
        $reader = New-VLiteHaReaderTemplate -Config $readerConfig -EnvironmentId $environmentId -Secrets $readerSecrets -Revision $suffix
        Set-VLiteStandaloneFixtureTags $reader
        Add-VLiteStandaloneEncryptionKey $reader 'encryption-key-g1' $key
        if (-not (Test-VLiteGatewayInventoryEqual $in.reader $reader)) { throw 'reader' }

        # Gateway: strict reader-only qualification over its own complete,
        # duplicate-free configuration document, observed and ledger-gated, no key.
        $gateway = New-VLiteHaGatewayTemplate -Config $cfg -EnvironmentId $environmentId -Secrets $gatewaySecrets -Revision $suffix `
            -ReaderOnlyQualification
        Set-VLiteStandaloneFixtureTags $gateway
        Add-VLiteProcessObservation $gateway.properties.template $observation $ledger
        if ($PinGatewayConfig) { Add-VLiteGatewayConfigPin $gateway.properties.template $gatewaySecrets['gateway-config-g1'] }
        if (-not (Test-VLiteGatewayInventoryEqual $in.gateway $gateway)) { throw 'gateway' }

        # Bootstrap Jobs: one <prefix>-init/<prefix>-route pair sharing the
        # writer's targets, one bootstrap and the environment domain of the route URLs.
        $initName = $in['boot-init'].name
        $nameMatch = [regex]::Match([string]$initName, '\A([a-z](?:[a-z0-9]|-(?!-)){0,25})-init\z')
        if ($initName -isnot [string] -or -not $nameMatch.Success) { throw 'job name' }
        $prefix = $nameMatch.Groups[1].Value
        $writerPrefix = "https://$($cfg.WriterName).internal."
        $writerUrl = $in['boot-route'].properties.template.containers[0].args[2]
        if ($writerUrl -isnot [string] -or -not $writerUrl.StartsWith($writerPrefix, [StringComparison]::Ordinal)) { throw 'route' }
        $domain = $writerUrl.Substring($writerPrefix.Length)
        if ($domain -cnotmatch '\A[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+\z') { throw 'route' }
        # The prepared bootstrap is taken from boot-init and must be the route's too.
        $bootstrap = (Get-VLiteInstalledRenderSecrets $in['boot-init'])['bootstrap-script']
        if ($bootstrap -isnot [string] -or $bootstrap.Length -eq 0) { throw 'bootstrap' }
        foreach ($mode in 'init', 'route') {
            $job = New-VLiteStandaloneBootstrapJob $cfg $prefix $mode $environmentId $writerUrl "https://$($cfg.ReaderName).internal.$domain" `
                $writerSecrets['archive-target-g1'] $writerSecrets['control-target-g1'] $bootstrap
            if ($mode -ceq 'init') { Add-VLiteStandaloneEncryptionKey $job 'encryption-key-g1' $key }
            if (-not (Test-VLiteGatewayInventoryEqual $in["boot-$mode"] $job)) { throw 'job' }
        }

        # Installed: every role from its validated copy, in role order.
        $result = [ordered]@{}
        foreach ($role in $script:VLiteInstalledRenderRoles) {
            $result[$role] = ConvertTo-VLiteInstalledRenderRole $in[$role] $role $binding $EncryptionKeyHex $BundleJson $InstalledBootstrap
        }
        # The installed writer is the writer inventory's own installed expectation.
        $installed = New-VLiteWriterInventoryExpected (ConvertTo-VLiteGatewayInventoryObject $result.writer) $cfg $suffix $observation $ledger $binding `
            -HoldAfterWriterExit:$HoldAfterWriterExit
        if (-not (Test-VLiteGatewayInventoryEqual $result.writer $installed)) { throw 'installed writer' }
        Assert-VLiteWriterCommand $result.writer.properties.template -HoldAfterWriterExit:$HoldAfterWriterExit
        return $result
    } catch {
        throw $script:VLiteInstalledRenderRefusal
    }
}
