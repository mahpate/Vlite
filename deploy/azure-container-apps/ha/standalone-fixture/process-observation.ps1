# Test-only: the mapping must point to a separate, empty receipt share.
function Assert-VLiteObservationStorage($Config, $Name) {
    if ($Name -isnot [string] -or $Name -cnotmatch '\A[a-z0-9](?:[a-z0-9]|-(?!-)){0,26}-obs\z' -or
        -not [string]::Equals($Name, "$($Config.DeploymentId)-obs", [StringComparison]::Ordinal) -or
        [string]::Equals($Name, $Config.WriterStorageName, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Observation storage must be a distinct <DeploymentId>-obs mapping.'
    }
}

function Add-VLiteProcessObservation($Template, $Name) {
    $container = $Template.containers[0]
    $container.command = @('/usr/bin/python3', '-I', '-B', '/usr/local/bin/observe_process.py')
    $Template.volumes += @{ name = 'cutover-receipts'; storageType = 'NfsAzureFile'; storageName = $Name }
    $container.volumeMounts += @{ volumeName = 'cutover-receipts'; mountPath = '/measurement/cutover' }
}
