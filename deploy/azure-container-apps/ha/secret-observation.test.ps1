# Offline tests for the target-bound, name-only ACA secret observation.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'secret-materialization.ps1')
. (Join-Path $PSScriptRoot 'secret-observation.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Assert-Throws([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    try { & $Action | Out-Null } catch { $failure = $_.Exception.Message }
    Assert ($failure -and $failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
}

$plan = [ordered]@{
    schema = 'vlite.ha-secret-materialization/1'
    binding = [ordered]@{
        deploymentId = 'probe-ha'
        role = 'gateway'
        appName = 'probe-gateway'
        environmentId = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.App/managedEnvironments/probe-env'
        generation = 1
        generationSha256 = 'a' * 64
        deploymentSha256 = 'b' * 64
    }
    entries = @(
        [ordered]@{ secretName = 'verify-g1'; source = 'verify-g1'; path = 'public-keys.json'; sha256 = 'c' * 64 }
        [ordered]@{ secretName = 'control-target-g1'; source = 'control-target-g1'; path = 'control-target.json'; sha256 = 'd' * 64 }
        [ordered]@{ secretName = 'gw-seed-g1'; source = 'gw-seed-g1'; path = 'signing-key'; sha256 = 'e' * 64 }
        [ordered]@{ secretName = 'gateway-config-g1'; source = 'gateway-config-g1'; path = 'gateway.json'; sha256 = 'f' * 64 }
    )
    planSha256 = $null
}
$plan.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $plan
$resourceId = "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.App/containerApps/probe-gateway"

function New-ArmAppBody($Overrides = @{}) {
    $app = @{
        id = $resourceId
        tags = @{ vliteHaDeployment = 'probe-ha'; vliteHaRole = 'gateway' }
        properties = @{
            environmentId = $plan.binding.environmentId
            configuration = @{
                secrets = @(
                    @{ name = 'verify-g1' }
                    @{ name = 'control-target-g1' }
                    @{ name = 'gw-seed-g1' }
                    @{ name = 'gateway-config-g1' }
                )
            }
        }
    }
    foreach ($key in $Overrides.Keys) { $app[$key] = $Overrides[$key] }
    $app | ConvertTo-Json -Depth 20 -Compress
}

$observationUri = Get-VLiteHaSecretObservationUri $resourceId
Assert ($observationUri.Scheme -ceq 'https' -and $observationUri.Host -ceq 'management.azure.com') 'Observation URI must target the ARM host.'
Assert ($observationUri.AbsolutePath -ceq $resourceId) 'Observation URI path must be the exact target resource ID.'
Assert ($observationUri.Query -ceq '?api-version=2026-07-01') 'Observation URI must pin api-version 2026-07-01.'

$observation = ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 200 -Body (New-ArmAppBody) `
    -Plan $plan -ResourceId $resourceId
$expectedKeys = 'appName,complete,deploymentId,environmentId,names,schema,statusCode'
Assert (($observation.Keys | Sort-Object -CaseSensitive) -join ',' -ceq $expectedKeys) 'Observation must contain only the strict name-only envelope.'
Assert ($observation.statusCode -eq 200 -and $observation.complete -ceq $true) 'Successful exact GET must be complete.'
Assert ($observation.names.Count -eq 4 -and $observation.names -ccontains 'gw-seed-g1') 'Observation must contain exact secret names only.'
Assert ((ConvertTo-Json $observation -Depth 5) -notmatch '"value"\s*:') 'Observation must not contain secret value fields.'

Assert-Throws {
    ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 202 -Body (New-ArmAppBody) -Plan $plan -ResourceId $resourceId
} 'HTTP 200'
$absent = ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 404 `
    -Body '{"error":{"code":"ResourceNotFound","message":"The Resource was not found."}}' -Plan $plan -ResourceId $resourceId
Assert (($absent.Keys | Sort-Object -CaseSensitive) -join ',' -ceq $expectedKeys) 'Absence must use the strict name-only envelope.'
Assert ($absent.statusCode -eq 404 -and $absent.complete -ceq $true -and $absent.names.Count -eq 0) 'ResourceNotFound is an exact absence observation.'
Assert ($absent.appName -ceq 'probe-gateway' -and $absent.deploymentId -ceq 'probe-ha') 'Absence must stay bound to the plan.'
foreach ($notAbsent in @(
    '{"error":{"code":"ResourceGroupNotFound","message":"x"}}'
    '{"error":{"code":"resourcenotfound"}}'
    '{"error":{}}'
    '{'
)) {
    Assert-Throws {
        ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 404 -Body $notAbsent -Plan $plan -ResourceId $resourceId
    } 'secret_observation_unavailable'
}
Assert-Throws {
    ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 200 -Body '{' -Plan $plan -ResourceId $resourceId
} 'not valid JSON'
Assert-Throws {
    ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 200 -Body (New-ArmAppBody @{ id = '/wrong' }) -Plan $plan -ResourceId $resourceId
} 'binding_mismatch'
Assert-Throws {
    $wrongRole = New-ArmAppBody @{ tags = @{ vliteHaDeployment = 'probe-ha'; vliteHaRole = 'writer' } }
    ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 200 -Body $wrongRole -Plan $plan -ResourceId $resourceId
} 'binding_mismatch'
Assert-Throws {
    $wrongEnvironment = New-ArmAppBody @{ properties = @{ environmentId = '/wrong'; configuration = @{ secrets = @() } } }
    ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 200 -Body $wrongEnvironment -Plan $plan -ResourceId $resourceId
} 'binding_mismatch'
Assert-Throws {
    $withValue = New-ArmAppBody @{ properties = @{
        environmentId = $plan.binding.environmentId
        configuration = @{ secrets = @(@{ name = 'verify-g1'; Value = 'synthetic-only' }) }
    } }
    ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 200 -Body $withValue -Plan $plan -ResourceId $resourceId
} 'value_field_refused'
Assert-Throws {
    $duplicate = New-ArmAppBody @{ properties = @{
        environmentId = $plan.binding.environmentId
        configuration = @{ secrets = @(@{ name = 'verify-g1' }, @{ name = 'verify-g1' }) }
    } }
    ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 200 -Body $duplicate -Plan $plan -ResourceId $resourceId
} 'duplicated'
Assert-Throws {
    $continued = New-ArmAppBody @{ nextLink = 'https://management.azure.com/next' }
    ConvertFrom-VLiteHaSecretNameArmResponse -StatusCode 200 -Body $continued -Plan $plan -ResourceId $resourceId
} 'continuation link'

Write-Output 'All ACA secret observation tests passed.'
