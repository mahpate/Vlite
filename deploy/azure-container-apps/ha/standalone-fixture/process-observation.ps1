function Set-VLiteStandaloneFixtureTags($Generated) {
    $Generated.tags.vliteHaQualification = 'nonproduction-unqualified-writer-storage'
    $Generated.tags.vliteHaFixture = 'standalone-aca'
}

# Test-only: the mapping must point to a separate, empty receipt share.
function Assert-VLiteObservationStorage($Config, $Name) {
    if ($Name -isnot [string] -or $Name -cnotmatch '\A[a-z0-9](?:[a-z0-9]|-(?!-)){0,26}-obs\z' -or
        -not [string]::Equals($Name, "$($Config.DeploymentId)-obs", [StringComparison]::Ordinal) -or
        [string]::Equals($Name, $Config.WriterStorageName, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Observation storage must be a distinct <DeploymentId>-obs mapping.'
    }
}

function Assert-VLiteLaunchLedgerStorage($Config, $Name) {
    if ($Name -isnot [string] -or $Name -cnotmatch '\A[a-z0-9](?:[a-z0-9]|-(?!-)){0,24}-starts\z' -or
        -not [string]::Equals($Name, "$($Config.DeploymentId)-starts", [StringComparison]::Ordinal) -or
        [string]::Equals($Name, $Config.WriterStorageName, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Launch ledger storage must be a distinct <DeploymentId>-starts mapping.'
    }
}

function Add-VLiteProcessObservation($Template, $Name, $LedgerName) {
    $container = $Template.containers[0]
    $container.command = @('/usr/bin/python3', '-I', '-B', '/usr/local/bin/observe_process.py')
    $Template.volumes += @{ name = 'cutover-receipts'; storageType = 'NfsAzureFile'; storageName = $Name }
    $container.volumeMounts += @{ volumeName = 'cutover-receipts'; mountPath = '/measurement/cutover' }
    if ($null -ne $LedgerName) {
        $container.command += '--require-launch-ledger'
        $Template.volumes += @{ name = 'cutover-starts'; storageType = 'NfsAzureFile'; storageName = $LedgerName }
        $container.volumeMounts += @{ volumeName = 'cutover-starts'; mountPath = '/measurement/starts' }
    }
}

# ITEM-010, synthetic only: pin the strict gateway to the exact UTF-8 bytes (no BOM,
# never reserialized) of its own rendered gateway-config secret, which ACA projects
# as /run/vlite/gateway.json. Binds no key, bundle or target bytes and proves no
# execution. Refusals are value-free and leave the template unchanged.
function Add-VLiteGatewayConfigPin($Template, $ConfigJson) {
    $pinName = 'VLITE_GATEWAY_CONFIG_SHA256'
    $strict = @('gateway', '--config', '/run/vlite/gateway.json', '--require-reader-only-qualification')
    $container = $Template.containers[0]
    if ($ConfigJson -isnot [string] -or $ConfigJson.Length -eq 0 -or $container -isnot [Collections.IDictionary] -or
        $container.args -isnot [Collections.IList] -or $container.args.Count -ne $strict.Count -or $container.env -isnot [Collections.IList]) {
        throw 'Gateway configuration pin requires the strict gateway and its configuration document.'
    }
    for ($i = 0; $i -lt $strict.Count; $i++) {
        if ($container.args[$i] -isnot [string] -or -not [string]::Equals($container.args[$i], $strict[$i], [StringComparison]::Ordinal)) {
            throw 'Gateway configuration pin requires the strict gateway and its configuration document.'
        }
    }
    foreach ($entry in $container.env) {
        if ($entry -isnot [Collections.IDictionary] -or ($entry.name -is [string] -and [string]::Equals($entry.name, $pinName, [StringComparison]::OrdinalIgnoreCase))) {
            throw 'Gateway configuration pin requires the strict gateway and its configuration document.'
        }
    }
    try { $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($ConfigJson) }
    catch { throw 'Gateway configuration pin requires the strict gateway and its configuration document.' }
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
    $container.args = @($container.args) + '--require-gateway-config-pin'
    $container.env = @($container.env) + @(@{ name = $pinName; value = $digest })
}
