#Requires -Version 7.4
. (Join-Path $PSScriptRoot 'process-observation.ps1')

function Stop-VLiteHaObservationStorage {
    throw 'observation_storage_refused: invalid, incomplete, or contradictory mappings; details withheld.'
}

function ConvertTo-VLiteObservationStorageObject($Value) {
    $result = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $keys = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    if ($Value -is [Collections.IDictionary]) {
        foreach ($entry in $Value.GetEnumerator()) {
            if ($entry.Key -isnot [string] -or $entry.Key -match '\p{Cf}' -or -not $keys.Add($entry.Key)) {
                Stop-VLiteHaObservationStorage
            }
            $result.Add($entry.Key, $entry.Value)
        }
    } elseif ($null -ne $Value -and $Value.GetType() -eq [Management.Automation.PSCustomObject]) {
        foreach ($property in $Value.PSObject.Properties) {
            if ($property.Name -match '\p{Cf}' -or -not $keys.Add($property.Name)) {
                Stop-VLiteHaObservationStorage
            }
            $result.Add($property.Name, $property.Value)
        }
    } else {
        Stop-VLiteHaObservationStorage
    }
    return , $result
}

function Test-VLiteHaObservationStorage {
    <#
    .SYNOPSIS
    Checks correspondence of three caller-supplied ARM NFS storage readbacks offline.
    .DESCRIPTION
    Mappings is an array of exactly the explicitly requested writer, observation,
    and launch-ledger storage children, in any order. Pass the collector's
    separate ReadWrite alias of the launch ledger as -CollectorMapping.
    With -CollectorMapping, -EvidenceMapping and -EvidenceShareName together
    check the collector's own ReadWrite child of a distinct fourth export.
    The summary is not evidence of collection, effective mounts, isolation,
    or qualification.
    #>
    [CmdletBinding()]
    param($EnvironmentId, $DeploymentId, $StorageAccount, $WriterStorageName,
        $WriterShareName, $ObservationShareName, $LedgerShareName, $Mappings, $CollectorMapping,
        $EvidenceMapping, $EvidenceShareName)

    $evidenceMode = $PSBoundParameters.ContainsKey('EvidenceMapping')
    if ($evidenceMode -ne $PSBoundParameters.ContainsKey('EvidenceShareName') -or
        ($evidenceMode -and -not $PSBoundParameters.ContainsKey('CollectorMapping'))) {
        Stop-VLiteHaObservationStorage
    }
    $subscription = '[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}'
    if ($EnvironmentId -isnot [string] -or
        $EnvironmentId -cnotmatch "\A/subscriptions/$subscription/resourceGroups/[a-zA-Z0-9_.()-]{1,90}/providers/Microsoft\.App/managedEnvironments/[a-z0-9-]{2,60}\z" -or
        $DeploymentId -isnot [string] -or
        $StorageAccount -isnot [string] -or $StorageAccount -cnotmatch '\A[a-z0-9]{3,24}\z' -or
        $WriterStorageName -isnot [string] -or $WriterStorageName -cnotmatch '\A[a-z0-9](?:[a-z0-9]|-(?!-)){0,30}[a-z0-9]\z' -or
        $WriterStorageName -ceq 'maintenance-nfs' -or
        $Mappings -isnot [array] -or $Mappings.Rank -ne 1 -or $Mappings.Length -ne 3) {
        Stop-VLiteHaObservationStorage
    }

    $shareNames = @($WriterShareName, $ObservationShareName, $LedgerShareName)
    if ($evidenceMode) { $shareNames += , $EvidenceShareName }
    $shares = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($share in $shareNames) {
        if ($share -isnot [string] -or $share -cnotmatch '\A[a-z0-9](?:[a-z0-9]|-(?!-)){1,61}[a-z0-9]\z' -or
            $share -ceq 'maintenance-qualification' -or -not $shares.Add($share)) {
            Stop-VLiteHaObservationStorage
        }
    }

    $observationName = "$DeploymentId-obs"
    $ledgerName = "$DeploymentId-starts"
    $config = @{ DeploymentId = $DeploymentId; WriterStorageName = $WriterStorageName }
    try {
        Assert-VLiteObservationStorage $config $observationName
        Assert-VLiteLaunchLedgerStorage $config $ledgerName
    } catch [System.Management.Automation.RuntimeException] {
        Stop-VLiteHaObservationStorage
    }

    $remaining = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $remaining.Add($WriterStorageName, @{ share = $WriterShareName; mode = 'ReadWrite' })
    $remaining.Add($observationName, @{ share = $ObservationShareName; mode = 'ReadWrite' })
    $remaining.Add($ledgerName, @{ share = $LedgerShareName; mode = 'ReadOnly' })
    $server = "$StorageAccount.file.core.windows.net"

    if ($PSBoundParameters.ContainsKey('CollectorMapping')) {
        $collectorName = "$DeploymentId-collector"
        $collector = ConvertTo-VLiteObservationStorageObject $CollectorMapping
        if ($collectorName.Length -gt 32 -or $remaining.ContainsKey($collectorName) -or
            $collector['name'] -isnot [string] -or
            -not [string]::Equals($collector['name'], $collectorName, [StringComparison]::Ordinal)) {
            Stop-VLiteHaObservationStorage
        }
        $remaining.Add($collectorName, @{ share = $LedgerShareName; mode = 'ReadWrite' })
        $Mappings = @($Mappings) + , $collector
    }

    if ($evidenceMode) {
        $evidenceName = "$DeploymentId-evidence"
        $evidence = ConvertTo-VLiteObservationStorageObject $EvidenceMapping
        if ($evidenceName.Length -gt 32 -or $remaining.ContainsKey($evidenceName) -or
            $evidence['name'] -isnot [string] -or
            -not [string]::Equals($evidence['name'], $evidenceName, [StringComparison]::Ordinal)) {
            Stop-VLiteHaObservationStorage
        }
        $remaining.Add($evidenceName, @{ share = $EvidenceShareName; mode = 'ReadWrite' })
        $Mappings = @($Mappings) + , $evidence
    }

    foreach ($mapping in $Mappings) {
        $row = ConvertTo-VLiteObservationStorageObject $mapping
        $name = $row['name']
        # ARM returns managedenvironments for the resource type but managedEnvironments in the ID.
        if ($name -isnot [string] -or -not $remaining.ContainsKey($name) -or
            $row['type'] -isnot [string] -or $row['type'] -cnotmatch '\AMicrosoft\.App/managed[Ee]nvironments/storages\z' -or
            $row['id'] -isnot [string] -or
            -not [string]::Equals($row['id'], "$EnvironmentId/storages/$name", [StringComparison]::Ordinal)) {
            Stop-VLiteHaObservationStorage
        }
        $expected = $remaining[$name]
        $properties = ConvertTo-VLiteObservationStorageObject $row['properties']
        if ($properties.PSBase.Count -ne 1 -or -not $properties.ContainsKey('nfsAzureFile')) {
            Stop-VLiteHaObservationStorage
        }
        $nfs = ConvertTo-VLiteObservationStorageObject $properties['nfsAzureFile']
        $fields = @{ server = $server; shareName = "/$StorageAccount/$($expected.share)"; accessMode = $expected.mode }
        if ($nfs.PSBase.Count -ne $fields.Count) { Stop-VLiteHaObservationStorage }
        foreach ($field in $fields.Keys) {
            if ($nfs[$field] -isnot [string] -or -not [string]::Equals($nfs[$field], $fields[$field], [StringComparison]::Ordinal)) {
                Stop-VLiteHaObservationStorage
            }
        }
        [void] $remaining.Remove($name)
    }

    return [ordered]@{ status = 'ObservationStorageMappingsValidated'; mappingCount = $Mappings.Length; qualified = $false }
}
