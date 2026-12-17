# Shared by prepare.ps1 and the offline installed-render check.
function Add-VLiteStandaloneEncryptionKey([hashtable]$Manifest, [string]$KeySecret, [string]$EncryptionKey) {
    $containers = @($Manifest.properties.template.containers)
    if ($containers.Count -ne 1 -or -not [string]::Equals([string]$containers[0].name, 'vlite', [StringComparison]::Ordinal)) {
        throw "$($Manifest.name) has no single vlite container; its database key was not added."
    }
    $container = $containers[0]
    $configuration = $Manifest.properties.configuration
    if (@($configuration.secrets | Where-Object { [string]::Equals([string]$_.name, $KeySecret, [StringComparison]::OrdinalIgnoreCase) }).Count -or
        @($container.env | Where-Object { ([string]$_.name).IndexOf('ENCRYPTION', [StringComparison]::OrdinalIgnoreCase) -ge 0 }).Count -or
        @(@($container.args) + @($container.command) | Where-Object { ([string]$_).IndexOf('--encryption-key-file', [StringComparison]::OrdinalIgnoreCase) -ge 0 }).Count) {
        throw "$($Manifest.name) already carries database key custody; its key was not added."
    }
    $configuration.secrets = @($configuration.secrets) + @(@{ name = $KeySecret; value = $EncryptionKey })
    $container.env = @($container.env) + @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = $KeySecret })
}

function New-VLiteStandaloneBootstrapJob {
    param($Config, $Prefix, [ValidateSet('init', 'route')]$Mode, $EnvironmentId, $WriterUrl, $ReaderUrl, $Archive, $Control, $Bootstrap)
    $g = "g$($Config.SecretGeneration)"
    $jobArgs = if ($Mode -eq 'init') { @('/run/vlite/bootstrap.sh', 'init') }
        else { @('/run/vlite/bootstrap.sh', 'route', $WriterUrl, $Config.WriterAudience, $ReaderUrl, '1') }
    $configuration = @{
        triggerType = 'Manual'; replicaTimeout = 1800; replicaRetryLimit = 0
        manualTriggerConfig = @{ parallelism = 1; replicaCompletionCount = 1 }
        secrets = @(
            @{ name = "archive-target-$g"; value = $Archive }
            @{ name = "control-target-$g"; value = $Control }
            @{ name = 'bootstrap-script'; value = $Bootstrap }
        )
    }
    Add-VLiteHaImageRegistry $Config $configuration $Config.WriterIdentityId
    $job = @{
        name = "$Prefix-$Mode"; location = $Config.Location
        tags = @{ vliteHaDeployment = $Config.DeploymentId; vliteHaRole = 'bootstrap'; vliteHaProduction = 'false'; vliteHaFixture = 'standalone-aca' }
        identity = @{ type = 'UserAssigned'; userAssignedIdentities = @{ $Config.WriterIdentityId = @{} } }
        properties = @{
            environmentId = $EnvironmentId; workloadProfileName = $Config.WorkloadProfileName
            configuration = $configuration
            template = @{
                volumes = @(
                    @{ name = 'vlite-config'; storageType = 'Secret'; secrets = @(
                        @{ secretRef = "archive-target-$g"; path = 'archive-target.json' }
                        @{ secretRef = "control-target-$g"; path = 'control-target.json' }
                        @{ secretRef = 'bootstrap-script'; path = 'bootstrap.sh' }
                    ) }
                    (New-VLiteHaWriterDataVolume $Config)
                )
                containers = @(@{
                    name = 'vlite'; image = $Config.Image
                    command = @('/bin/bash'); args = $jobArgs
                    env = @(
                        @{ name = 'VLITE_FIXTURE_CONTROL_OBJECT'; value = $Config.ControlObject }
                        @{ name = 'VLITE_FIXTURE_SCOPE'; value = $Config.DeploymentId }
                    )
                    resources = @{ cpu = 0.5; memory = '1Gi' }
                    volumeMounts = @(
                        @{ volumeName = 'vlite-config'; mountPath = '/run/vlite' }
                        @{ volumeName = 'vlite-data'; mountPath = '/data' }
                    )
                })
            }
        }
    }
    if ($Mode -eq 'init' -and $Config.ContainsKey('WriterAuthorityBinding')) {
        $job.properties.template.containers[0].env += @{
            name = 'VLITE_FIXTURE_AUTHORITY_BINDING'; value = $Config.WriterAuthorityBinding
        }
    }
    return $job
}
