#Requires -Version 7.4
# Synthetic, offline recordings only; no Azure commands or external state.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'standalone-fixture\observation-storage.ps1')

function Assert($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Assert-Refused([string]$Label, [scriptblock]$Change) {
    $inputArgs = ConvertFrom-Json -AsHashtable -InputObject $script:recordingJson
    & $Change $inputArgs
    $errorText = $null
    $output = @()
    try { Test-VLiteHaObservationStorage @inputArgs | ForEach-Object { $output += , $_ } }
    catch { $errorText = $_.Exception.Message }
    Assert ($output.Count -eq 0 -and
        $errorText -ceq 'observation_storage_refused: invalid, incomplete, or contradictory mappings; details withheld.') "Expected safe refusal: $Label"
}

$environment = '/subscriptions/11111111-2222-3333-4444-555555555555/resourceGroups/synthetic-group/providers/Microsoft.App/managedEnvironments/synthetic-env'
function New-Mapping($Name, $Share, $Mode) {
    @{
        id = "$environment/storages/$Name"
        name = $Name
        type = 'Microsoft.App/managedEnvironments/storages'
        properties = @{ nfsAzureFile = @{
            server = 'syntheticfiles.file.core.windows.net'
            shareName = "/syntheticfiles/$Share"
            accessMode = $Mode
        } }
    }
}
$recording = @{
    EnvironmentId = $environment
    DeploymentId = 'synthetic-ha'
    StorageAccount = 'syntheticfiles'
    WriterStorageName = 'synthetic-writer'
    WriterShareName = 'synthetic-data'
    ObservationShareName = 'synthetic-receipts'
    LedgerShareName = 'synthetic-ledger'
    Mappings = @(
        (New-Mapping 'synthetic-ha-starts' 'synthetic-ledger' 'ReadOnly')
        (New-Mapping 'synthetic-writer' 'synthetic-data' 'ReadWrite')
        (New-Mapping 'synthetic-ha-obs' 'synthetic-receipts' 'ReadWrite')
    )
}
$script:recordingJson = ConvertTo-Json -InputObject $recording -Depth 10

Assert-Refused 'alternate account' {
    param($a)
    $nfs = $a.Mappings[0].properties.nfsAzureFile
    $nfs.server = 'alternatefiles.file.core.windows.net'
    $nfs.shareName = '/alternatefiles/synthetic-ledger'
}
Assert-Refused 'wrong export account with right server' { param($a) $a.Mappings[0].properties.nfsAzureFile.shareName = '/alternatefiles/synthetic-ledger' }
Assert-Refused 'writable ledger' { param($a) $a.Mappings[0].properties.nfsAzureFile.accessMode = 'ReadWrite' }
Assert-Refused 'read-only writer' { param($a) $a.Mappings[1].properties.nfsAzureFile.accessMode = 'ReadOnly' }
Assert-Refused 'read-only receipts' { param($a) $a.Mappings[2].properties.nfsAzureFile.accessMode = 'ReadOnly' }
Assert-Refused 'access mode case' { param($a) $a.Mappings[0].properties.nfsAzureFile.accessMode = 'readonly' }
Assert-Refused 'ID drift' { param($a) $a.Mappings[0].id = $a.Mappings[0].id.Replace('/synthetic-env/', '/other-env/') }
Assert-Refused 'ID case' { param($a) $a.Mappings[0].id = $a.Mappings[0].id.Replace('/storages/', '/Storages/') }
Assert-Refused 'wrong ARM child type' { param($a) $a.Mappings[0].type = 'Microsoft.App/containerApps' }
Assert-Refused 'missing ARM child type' { param($a) $a.Mappings[0].Remove('type') }
Assert-Refused 'unexpected NFS option' { param($a) $a.Mappings[1].properties.nfsAzureFile.extra = 'synthetic-secret-never-print' }
Assert-Refused 'name case' { param($a) $a.Mappings[0].name = 'Synthetic-ha-starts' }
Assert-Refused 'duplicate row' { param($a) $a.Mappings[2] = $a.Mappings[0] }
Assert-Refused 'unknown row instead of receipts' {
    param($a)
    $a.Mappings[2].name = 'other-mapping'
    $a.Mappings[2].id = "$($a.EnvironmentId)/storages/other-mapping"
}
Assert-Refused 'deceptive NFS server' { param($a) $a.Mappings[0].properties.nfsAzureFile.server += "`u{200d}" }
Assert-Refused 'deceptive child ID' { param($a) $a.Mappings[0].id += "`u{00ad}" }
Assert-Refused 'deceptive deployment ID' { param($a) $a.DeploymentId += "`u{200d}" }
Assert-Refused 'missing row' { param($a) $a.Mappings = $a.Mappings[0, 1] }
Assert-Refused 'extra row' { param($a) $a.Mappings += (New-Mapping 'unrelated' 'unrelated-share' 'ReadWrite') }
Assert-Refused 'list envelope' { param($a) $a.Mappings = @{ value = $a.Mappings } }
Assert-Refused 'multidimensional array' { param($a) $a.Mappings = [object[,]]::new(1, 3) }
Assert-Refused 'null row' { param($a) $a.Mappings[1] = $null }
Assert-Refused 'row array' { param($a) $a.Mappings[1] = , $a.Mappings[1] }
Assert-Refused 'properties array' { param($a) $a.Mappings[1].properties = , $a.Mappings[1].properties }
Assert-Refused 'NFS array' { param($a) $a.Mappings[1].properties.nfsAzureFile = , $a.Mappings[1].properties.nfsAzureFile }
Assert-Refused 'missing NFS' { param($a) $a.Mappings[1].properties.Remove('nfsAzureFile') }
Assert-Refused 'competing SMB' { param($a) $a.Mappings[1].properties.azureFile = @{ accountKey = 'synthetic-secret-never-print' } }
Assert-Refused 'missing shareName' { param($a) $a.Mappings[1].properties.nfsAzureFile.Remove('shareName') }
Assert-Refused 'field case' {
    param($a)
    $nfs = $a.Mappings[0].properties.nfsAzureFile
    $server = $nfs.server
    $nfs.Remove('server')
    $nfs['Server'] = $server
}
Assert-Refused 'case-variant duplicate field' { param($a) $a.Mappings[0].Add('Name', $a.Mappings[0].name) }
foreach ($key in 'name', 'id', 'type') {
    Assert-Refused "$key array" { param($a) $a.Mappings[0][$key] = , $a.Mappings[0][$key] }
}
foreach ($key in 'server', 'shareName', 'accessMode') {
    Assert-Refused "$key array" { param($a) $nfs = $a.Mappings[0].properties.nfsAzureFile; $nfs[$key] = , $nfs[$key] }
}
foreach ($key in 'EnvironmentId', 'DeploymentId', 'StorageAccount', 'WriterStorageName', 'WriterShareName', 'ObservationShareName', 'LedgerShareName') {
    Assert-Refused "$key array" { param($a) $a[$key] = , $a[$key] }
}
Assert-Refused 'matching but non-environment IDs' {
    param($a)
    $a.EnvironmentId = $a.EnvironmentId.Replace('/managedEnvironments/', '/containerApps/')
    foreach ($row in $a.Mappings) { $row.id = "$($a.EnvironmentId)/storages/$($row.name)" }
}
Assert-Refused 'share alias even with matching readbacks' {
    param($a)
    $a.LedgerShareName = $a.WriterShareName
    $a.Mappings[0].properties.nfsAzureFile.shareName = $a.Mappings[1].properties.nfsAzureFile.shareName
}
Assert-Refused 'writer and observation name alias' {
    param($a)
    $a.WriterStorageName = $a.Mappings[2].name
    $a.Mappings[1].name = $a.Mappings[2].name
    $a.Mappings[1].id = $a.Mappings[2].id
}
foreach ($name in 'maintenance-nfs', 'a', 'bad--name', 'trailing-', ('a' * 33)) {
    Assert-Refused "non-fixture writer mapping $name" {
        param($a)
        $a.WriterStorageName = $name
        $a.Mappings[1] = New-Mapping $name $a.WriterShareName 'ReadWrite'
    }
}
foreach ($index in 0, 1, 2) {
    Assert-Refused "protected export at index $index" {
        param($a)
        $key = @('LedgerShareName', 'WriterShareName', 'ObservationShareName')[$index]
        $a[$key] = 'maintenance-qualification'
        $a.Mappings[$index].properties.nfsAzureFile.shareName = '/syntheticfiles/maintenance-qualification'
    }
}
Assert-Refused 'explicitly missing collector' { param($a) $a.CollectorMapping = $null }
Assert-Refused 'read-only collector' {
    param($a)
    $a.CollectorMapping = New-Mapping 'synthetic-ha-collector' $a.LedgerShareName 'ReadOnly'
}
Assert-Refused 'collector mapped to writer data' {
    param($a)
    $a.CollectorMapping = New-Mapping 'synthetic-ha-collector' $a.WriterShareName 'ReadWrite'
}
Assert-Refused 'collector alias of writer mapping' {
    param($a)
    $a.WriterStorageName = 'synthetic-ha-collector'
    $a.Mappings[1] = New-Mapping $a.WriterStorageName $a.WriterShareName 'ReadWrite'
    $a.CollectorMapping = New-Mapping $a.WriterStorageName $a.LedgerShareName 'ReadWrite'
}
Assert-Refused 'collector array' {
    param($a)
    $a.CollectorMapping = , (New-Mapping 'synthetic-ha-collector' $a.LedgerShareName 'ReadWrite')
}

function Add-Evidence($a, [switch]$NoCollector) {
    if (-not $NoCollector) { $a.CollectorMapping = New-Mapping 'synthetic-ha-collector' $a.LedgerShareName 'ReadWrite' }
    $a.EvidenceShareName = 'synthetic-evidence'
    $a.EvidenceMapping = New-Mapping 'synthetic-ha-evidence' $a.EvidenceShareName 'ReadWrite'
}
Assert-Refused 'evidence mapping without share name' { param($a) Add-Evidence $a; $a.Remove('EvidenceShareName') }
Assert-Refused 'evidence share name without mapping' { param($a) Add-Evidence $a; $a.Remove('EvidenceMapping') }
Assert-Refused 'evidence without collector' { param($a) Add-Evidence $a -NoCollector }
Assert-Refused 'null evidence mapping' { param($a) Add-Evidence $a; $a.EvidenceMapping = $null }
Assert-Refused 'null evidence share name' { param($a) Add-Evidence $a; $a.EvidenceShareName = $null }
Assert-Refused 'evidence mapping array' { param($a) Add-Evidence $a; $a.EvidenceMapping = , $a.EvidenceMapping }
Assert-Refused 'evidence share name array' { param($a) Add-Evidence $a; $a.EvidenceShareName = , $a.EvidenceShareName }
Assert-Refused 'evidence share name bool' {
    param($a)
    Add-Evidence $a
    $a.EvidenceShareName = $true
    $a.EvidenceMapping.properties.nfsAzureFile.shareName = '/syntheticfiles/True'
}
foreach ($share in 'Synthetic-evidence', 'bad--share', 'e', "synthetic-evidence`u{200b}", 'maintenance-qualification') {
    Assert-Refused "evidence share name $share" {
        param($a)
        Add-Evidence $a
        $a.EvidenceShareName = $share
        $a.EvidenceMapping.properties.nfsAzureFile.shareName = "/syntheticfiles/$share"
    }
}
foreach ($key in 'WriterShareName', 'ObservationShareName', 'LedgerShareName') {
    Assert-Refused "evidence export aliases $key" {
        param($a)
        Add-Evidence $a
        $a.EvidenceShareName = $a[$key]
        $a.EvidenceMapping.properties.nfsAzureFile.shareName = "/syntheticfiles/$($a[$key])"
    }
}
Assert-Refused 'evidence readback of ledger export' {
    param($a)
    Add-Evidence $a
    $a.EvidenceMapping.properties.nfsAzureFile.shareName = "/syntheticfiles/$($a.LedgerShareName)"
}
Assert-Refused 'read-only evidence' { param($a) Add-Evidence $a; $a.EvidenceMapping.properties.nfsAzureFile.accessMode = 'ReadOnly' }
Assert-Refused 'evidence access mode case' { param($a) Add-Evidence $a; $a.EvidenceMapping.properties.nfsAzureFile.accessMode = 'readwrite' }
Assert-Refused 'evidence name case' {
    param($a)
    Add-Evidence $a
    $a.EvidenceMapping = New-Mapping 'synthetic-ha-Evidence' $a.EvidenceShareName 'ReadWrite'
}
Assert-Refused 'evidence name format char' {
    param($a)
    Add-Evidence $a
    $a.EvidenceMapping = New-Mapping "synthetic-ha-evidence`u{200d}" $a.EvidenceShareName 'ReadWrite'
}
Assert-Refused 'evidence uses collector name' {
    param($a)
    Add-Evidence $a
    $a.EvidenceMapping = New-Mapping 'synthetic-ha-collector' $a.EvidenceShareName 'ReadWrite'
}
Assert-Refused 'writer named as evidence' {
    param($a)
    Add-Evidence $a
    $a.WriterStorageName = 'synthetic-ha-evidence'
    $a.Mappings[1] = New-Mapping $a.WriterStorageName $a.WriterShareName 'ReadWrite'
}
Assert-Refused 'evidence ID drift' { param($a) Add-Evidence $a; $a.EvidenceMapping.id = $a.EvidenceMapping.id.Replace('/synthetic-env/', '/other-env/') }
Assert-Refused 'evidence ID format char' { param($a) Add-Evidence $a; $a.EvidenceMapping.id += "`u{00ad}" }
Assert-Refused 'evidence alternate server' { param($a) Add-Evidence $a; $a.EvidenceMapping.properties.nfsAzureFile.server = 'alternatefiles.file.core.windows.net' }
Assert-Refused 'evidence alternate account export' { param($a) Add-Evidence $a; $a.EvidenceMapping.properties.nfsAzureFile.shareName = '/alternatefiles/synthetic-evidence' }
Assert-Refused 'evidence extra NFS option' { param($a) Add-Evidence $a; $a.EvidenceMapping.properties.nfsAzureFile.extra = 'synthetic-secret-never-print' }
Assert-Refused 'evidence extra property' { param($a) Add-Evidence $a; $a.EvidenceMapping.properties.azureFile = @{ accountKey = 'synthetic-secret-never-print' } }
Assert-Refused 'evidence Count key trap' { param($a) Add-Evidence $a; $a.EvidenceMapping.properties['Count'] = 1 }
Assert-Refused 'evidence NFS Count key trap' {
    param($a)
    Add-Evidence $a
    $nfs = $a.EvidenceMapping.properties.nfsAzureFile
    $nfs.Remove('accessMode')
    $nfs['Count'] = 'ReadWrite'
}
Assert-Refused 'evidence case-variant duplicate field' {
    param($a)
    Add-Evidence $a
    $a.EvidenceMapping = ConvertFrom-Json -AsHashtable -InputObject (ConvertTo-Json -InputObject $a.EvidenceMapping -Depth 10)
    $a.EvidenceMapping.Add('Name', $a.EvidenceMapping.name)
}
Assert-Refused 'evidence name array' { param($a) Add-Evidence $a; $a.EvidenceMapping.name = , $a.EvidenceMapping.name }
Assert-Refused 'evidence NFS array' {
    param($a)
    Add-Evidence $a
    $a.EvidenceMapping.properties.nfsAzureFile = , $a.EvidenceMapping.properties.nfsAzureFile
}
Assert-Refused 'evidence as extra array row' {
    param($a)
    Add-Evidence $a
    $a.Mappings += $a.EvidenceMapping
}

$expected = '{"status":"ObservationStorageMappingsValidated","mappingCount":3,"qualified":false}'
$native = Test-VLiteHaObservationStorage @recording
Assert ((ConvertTo-Json -Compress -InputObject $native) -ceq $expected) 'Expected only a nonsecret, unqualified correspondence summary.'
$raw = ConvertFrom-Json -InputObject $script:recordingJson
$recording.Mappings = $raw.Mappings
$recording.Mappings[0].type = 'Microsoft.App/managedenvironments/storages'
$converted = Test-VLiteHaObservationStorage @recording
Assert ((ConvertTo-Json -Compress -InputObject $converted) -ceq $expected) 'Default JSON objects should also be accepted.'
$recording.WriterStorageName = '1-writer'
$recording.Mappings[1] = New-Mapping $recording.WriterStorageName $recording.WriterShareName 'ReadWrite'
$recording.CollectorMapping = New-Mapping 'synthetic-ha-collector' $recording.LedgerShareName 'ReadWrite'
$paired = Test-VLiteHaObservationStorage @recording
Assert ((ConvertTo-Json -Compress -InputObject $paired) -ceq '{"status":"ObservationStorageMappingsValidated","mappingCount":4,"qualified":false}') 'The collector must have its own writable alias of the read-only export.'
$evidenceRecording = ConvertFrom-Json -AsHashtable -InputObject $script:recordingJson
Add-Evidence $evidenceRecording
$evidenceJson = ConvertTo-Json -InputObject $evidenceRecording -Depth 10
$fourth = Test-VLiteHaObservationStorage @evidenceRecording
Assert ((ConvertTo-Json -Compress -InputObject $fourth) -ceq '{"status":"ObservationStorageMappingsValidated","mappingCount":5,"qualified":false}') 'The collector evidence export must be the only additional child.'
$evidenceObjects = ConvertFrom-Json -InputObject $evidenceJson
$objectArgs = @{}
foreach ($property in $evidenceObjects.PSObject.Properties) { $objectArgs[$property.Name] = $property.Value }
$objectArgs.Mappings = @($evidenceObjects.Mappings)
$objectArgs.EvidenceMapping.type = 'Microsoft.App/managedenvironments/storages'
$fourthObjects = Test-VLiteHaObservationStorage @objectArgs
Assert ((ConvertTo-Json -Compress -InputObject $fourthObjects) -ceq '{"status":"ObservationStorageMappingsValidated","mappingCount":5,"qualified":false}') 'Default JSON evidence objects should also be accepted.'
$evidenceRecording.EvidenceShareNme = $evidenceRecording.EvidenceShareName
$evidenceRecording.Remove('EvidenceShareName')
$rejected = $false
try { Test-VLiteHaObservationStorage @evidenceRecording | Out-Null }
catch [System.Management.Automation.ParameterBindingException] { $rejected = $true }
Assert $rejected 'A mistyped evidence share argument must not silently downgrade the check.'
$recording.CollectorMappng = $recording.CollectorMapping
$recording.Remove('CollectorMapping')
$rejected = $false
try { Test-VLiteHaObservationStorage @recording | Out-Null }
catch [System.Management.Automation.ParameterBindingException] { $rejected = $true }
Assert $rejected 'A mistyped collector argument must not silently downgrade the check to three mappings.'
'Standalone observation storage tests passed.'
