#Requires -Version 7.2
# Offline tests of maintenance-driver.ps1: every Azure CLI call is mocked; the
# real az is forbidden.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'maintenance-driver.ps1')
$script:RealInvokeVLiteAz = ${function:Invoke-VLiteAz}

function Assert($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Assert-Throws([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    try { & $Action | Out-Null } catch { $failure = $_.Exception.Message }
    Assert ($failure -and $failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
}

$groupId = '/subscriptions/test-sub/resourceGroups/test-rg'
$config = @{
    EnableHa = $true; AllowUnqualifiedWriterStorage = $true; EnableReaders = $true
    SubscriptionId = 'test-sub'; ResourceGroup = 'test-rg'; Location = 'test-region'
    DeploymentId = 'test-ha'; Environment = 'test-ha-env'
    SubnetId = '/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet'
    GatewayName = 'test-gateway'; WriterName = 'test-writer'; ReaderName = 'test-reader'
    StorageAccount = 'teststorage'; ShareName = 'test-ha-share'; WriterStorageName = 'test-ha-storage'
    WriterStorageType = 'NfsAzureFile'
    Image = ('example.invalid/vlite@sha256:' + ('a' * 64)); WorkloadProfileName = 'Consumption'
    GatewayMinReplicas = 2; GatewayMaxReplicas = 4; GatewayHttpConcurrency = 5
    ReaderMinReplicas = 1; ReaderMaxReplicas = 3; ReaderHttpConcurrency = 5
    ReaderCapacityBytes = 1048576; ReaderStalenessBoundMs = 10000; ReaderPollIntervalMs = 100
    SCtlMs = 5000; PollIntervalMs = 100; EnvelopeLifetimeMs = 1000; MaxLifetimeMs = 1000
    SkewMs = 100; ReadinessPropagationMs = 1000; DrainTimeoutMs = 1000; SafetyMarginMs = 1000
    GatewayTerminationGracePeriodSeconds = 4; WriterTerminationGracePeriodSeconds = 4
    ReaderTerminationGracePeriodSeconds = 4
    GatewayStartupBudgetSeconds = 100; WriterStartupBudgetSeconds = 100; ReaderStartupBudgetSeconds = 100
    WriterStopBudgetMs = 1000; ReaderStopBudgetMs = 1000
    MaxRequestBytes = 1024; MaxInFlight = 10; UpstreamTimeoutMs = 1000; MaxBuckets = 10
    SecretGeneration = 7; ActiveKid = 'test-key'; WriterAudience = 'test-writer'; ReaderAudience = 'test-reader'
    TimeoutSeconds = 60
    ControlTargetFile = '/run/vlite/control-target.json'; ControlObject = 'control.json'
    SigningKeyFile = '/run/vlite/signing-key'; PublicKeyBundleFile = '/run/vlite/public-keys.json'
    ReaderTargetFile = '/run/vlite/archive-target.json'; FollowerDir = '/data'
    MaintenanceJobName = 'test-maintain'; MaintenanceCpu = 1; MaintenanceMemory = '2Gi'
    MaintenanceWindow = '01:00-03:00'
}
foreach ($role in @('Gateway', 'Writer', 'Reader')) {
    $config["${role}IdentityId"] = "$groupId/providers/Microsoft.ManagedIdentity/userAssignedIdentities/test-$($role.ToLowerInvariant())"
    $config["${role}Cpu"] = 0.25
    $config["${role}Memory"] = '0.5Gi'
}
$config.ControlTarget = @{
    account = 'teststorage'; container = 'test-control'; coordination_container = 'test-control-coordination'
    prefix = 'test/control/'; auth = 'managed_identity'; client_id = 'test-gateway-client'
}
$config.ArchiveTarget = @{
    account = 'teststorage'; container = 'test-data'; coordination_container = 'test-coordination'
    prefix = 'test/tenant/'; auth = 'managed_identity'; client_id = 'test-writer-client'
}
$op = '0123456789abcdef0123456789abcdef'
$tags = @{ vliteHaDeployment = 'test-ha'; vliteHaRole = 'maintenance' }

$script:calls = [Collections.Generic.List[string]]::new()
$script:manifests = [Collections.Generic.List[object]]::new()
$script:world = $null
function New-World {
    $script:calls.Clear(); $script:manifests.Clear()
    $script:world = @{
        Active = $false; Replicas = 0; Jobs = @(); ExecutionStatus = @('Running', 'Succeeded'); Polls = 0
        WriterTags = @{ vliteHaDeployment = 'test-ha'; vliteHaRole = 'writer' }
        ReaderTags = @{ vliteHaDeployment = 'test-ha'; vliteHaRole = 'reader' }
        WriterContainers = @(@{ name = 'vlite'; args = @('serve'); env = @(@{ name = 'VLITE_ADMIN_DIR'; value = '/data/admin' }) })
        WriterSecrets = @{}
    }
}
function Invoke-VLiteAz([string[]]$Arguments, [switch]$EmptyDelete) {
    $line = $Arguments -join ' '
    $script:calls.Add($line)
    $w = $script:world
    Assert ($EmptyDelete -eq ($line -cmatch '^containerapp job delete ')) "EmptyDelete opt-in differs for: $line"
    switch -Regex -CaseSensitive ($line) {
        '^containerapp revision list --name test-reader ' { return ,@(@{ name = 'test-reader--r1'; properties = @{ active = $true } }) }
        '^containerapp replica list --name test-reader ' {
            return ,@(@{ name = 'test-reader--r1-0'; properties = @{ createdTime = '2026-12-11T00:00:00Z'; containers = @(@{ name = 'vlite'; ready = $true; started = $true; restartCount = 0; runningState = 'Running' }) } })
        }
        '^containerapp revision list ' {
            if ($w.ContainsKey('Revisions')) { if ('--all' -cnotin $Arguments) { return ,@() }; return ,@($w.Revisions) }
            if ($w.NoRevisions -or (-not $w.Active -and '--all' -cnotin $Arguments)) { return ,@() }
            return ,@(@{ name = 'test-writer--r1'; properties = @{ active = $w.Active } })
        }
        '^containerapp revision deactivate ' { $w.Active = $false; $w.Replicas = 0; return }
        '^containerapp revision activate ' {
            $w.Active = $true; $w.Replicas = 1; if ($w.ContainsKey('ActivatedReplicas')) { $w.Replicas = $w.ActivatedReplicas }
            return ,@{}
        }
        '^containerapp replica list ' {
            $count = $w.Replicas
            if ($w.ContainsKey('ReplicaMap')) { $rev = $Arguments[[Array]::IndexOf($Arguments, '--revision') + 1]; $count = [int]$w.ReplicaMap[$rev] }
            $r = @(); for ($i = 0; $i -lt $count; $i++) {
                $r += @{ name = "test-writer--r1-$i"; properties = @{ createdTime = '2026-12-12T00:00:00Z'; containers = @(@{ name = 'vlite'; ready = $true; started = $true; restartCount = 3; runningState = 'Running' }) } }
            }
            return ,$r
        }
        '^containerapp job execution list --name (\S+) ' {
            return ,@(@{ name = "$($Matches[1])-old"; properties = @{ status = 'Succeeded'; startTime = '2026-12-12T01:00:00Z'; endTime = '2026-12-12T01:05:00Z' } },
                @{ name = "$($Matches[1])-new"; properties = @{ status = 'Running'; startTime = '2026-12-12T02:00:00Z' } })
        }
        '^containerapp show --name test-reader ' {
            return ,@{ tags = $w.ReaderTags; properties = @{ latestRevisionName = 'test-reader--r1'; latestReadyRevisionName = 'test-reader--r1' } }
        }
        '^containerapp show ' {
            $latest = 'test-writer--r1'; if ($w.ContainsKey('WriterLatest')) { $latest = $w.WriterLatest }
            return ,@{ tags = $w.WriterTags; properties = @{ latestRevisionName = $latest; latestReadyRevisionName = 'test-writer--r1'
                    template = @{ containers = $w.WriterContainers } } }
        }
        '^containerapp secret show --name test-writer --secret-name (\S+) ' {
            $name = $Matches[1]
            Assert ($w.WriterSecrets.ContainsKey($name)) "Unknown writer secret $name"
            return ,@{ name = $name; value = $w.WriterSecrets[$name] }
        }
        '^containerapp job list ' { return ,@($w.Jobs) }
        '^containerapp job (create|update) ' {
            $path = $Arguments[[Array]::IndexOf($Arguments, '--yaml') + 1]
            Assert (Test-Path -LiteralPath $path -PathType Leaf) 'Manifest missing at apply.'
            $script:manifests.Add((Get-Content -Raw -LiteralPath $path | ConvertFrom-Json -AsHashtable))
            return ,@{}
        }
        '^containerapp job start ' { return ,@{ name = 'test-maintain-x1' } }
        '^containerapp job delete --name (\S+) ' { $gone = $Matches[1]; $w.Jobs = @($w.Jobs | Where-Object { $_.name -cne $gone }); return }
        '^containerapp job execution show ' {
            $s = $w.ExecutionStatus[[Math]::Min($w.Polls, $w.ExecutionStatus.Count - 1)]; $w.Polls++
            return ,@{ properties = @{ status = $s } }
        }
    }
    throw "Unexpected Azure operation: $line"
}
function Start-Sleep { }
function az { throw 'Real Azure CLI is forbidden in these tests.' }

# Dry runs never contact Azure and show the exact runtime invocation.
New-World
$plan = Invoke-VLiteHaMaintenanceStep -Config $config -Step run -OperationId $op
Assert ($script:calls.Count -eq 0) 'A dry run contacted Azure.'
Assert ($plan -ccontains "vlite-server maintenance run --target-file /run/vlite/archive-target.json --operation-id $op --database /data/vectors.vlite --writer-stopped confirmed --window 01:00-03:00") "Dry-run plan differs: $($plan -join ' | ')"
$plan = Invoke-VLiteHaMaintenanceStep -Config $config -Step freeze -OperationId $op -ExpectedEpoch 4 -ExpectedRevision ('b' * 32)
Assert ($plan[0] -cmatch "--expected-epoch 4 --expected-revision $('b' * 32)\z") 'Freeze dry run differs.'
foreach ($s in @('stop-writer', 'start-writer')) {
    Invoke-VLiteHaMaintenanceStep -Config $config -Step $s | Out-Null
}
Assert ($script:calls.Count -eq 0) 'Writer step dry runs contacted Azure.'

# Refusals happen before any Azure call.
foreach ($case in @(
        @{ Key = 'ResourceGroup'; Value = 'asendme-rg'; Pattern = 'protected' },
        @{ Key = 'WriterName'; Value = 'vlite-app'; Pattern = 'protected|singleton|vlite-app' },
        @{ Key = 'TimeoutSeconds'; Value = 1; Pattern = 'TimeoutSeconds' })) {
    $c = $config.Clone(); $c[$case.Key] = $case.Value
    New-World
    Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $c -Step status -OperationId $op -Execute } $case.Pattern
    Assert ($script:calls.Count -eq 0) "Azure contacted before refusal of $($case.Key)."
}
$c = $config.Clone(); $c.ArchiveTarget = $config.ArchiveTarget.Clone(); $c.ArchiveTarget.account = 'asendmeops96997023'
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $c -Step status -OperationId $op } 'protected'
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step run -OperationId $op -ExpectedEpoch 1 } 'only for freeze'
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step discard -OperationId $op } 'AcknowledgeUnarchivedLoss'
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step run -OperationId 'ABC' } 'OperationId'

# run refuses while the writer is active, before touching the Job.
New-World; $script:world.Active = $true; $script:world.Replicas = 1
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step run -OperationId $op -Execute } 'stop-writer first'
Assert (-not ($script:calls -match '^containerapp job')) 'The Job was touched while the writer was active.'
# A fresh invocation cannot rely on the preceding stop's in-memory revision names.
foreach ($s in @('run', 'abort')) {
    New-World; $script:world.Replicas = 1
    Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step $s -OperationId $op -Execute } 'still running'
    Assert (-not ($script:calls -match '^containerapp job')) "$s touched the Job during an inactive revision's drain."
}
New-World; $script:world.NoRevisions = $true
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step run -OperationId $op -Execute } 'empty revision inventory'
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step stop-writer -Execute } 'empty revision inventory'
New-World; $script:world.Replicas = 1
$evidence = Invoke-VLiteHaMaintenanceStep -Config $config -Step observe -Execute | ConvertFrom-Json -AsHashtable
Assert ($evidence.writer.revisions.Count -eq 1 -and -not $evidence.writer.revisions[0].active -and
    $evidence.writer.revisions[0].replicas[0].name -ceq 'test-writer--r1-0') 'observe omitted an inactive writer still draining.'
$script:world.Replicas = 0
$evidence = Invoke-VLiteHaMaintenanceStep -Config $config -Step observe -Execute | ConvertFrom-Json -AsHashtable
Assert ($evidence.writer.revisions[0].replicas -is [array] -and $evidence.writer.revisions[0].replicas.Count -eq 0) 'Drained writer must show an empty replica array.'

# Full happy path: status, freeze, stop, run, start, finalize.
New-World; $script:world.Active = $true; $script:world.Replicas = 1
$out = Invoke-VLiteHaMaintenanceStep -Config $config -Step status -OperationId $op -Execute
Assert ($out -cmatch 'status execution test-maintain-x1 Succeeded') 'status result differs.'
Assert (@($script:calls | Where-Object { $_ -cmatch '^containerapp job create --name test-maintain --subscription test-sub --resource-group test-rg --yaml ' }).Count -eq 1) 'First status must create the Job.'
Assert (-not $script:manifests[0].properties.template.volumes.Where({ $_.name -ceq 'vlite-data' })) 'status must not mount the database.'
$script:world.Jobs = @(@{ name = 'test-maintain'; tags = $tags })
$script:world.Polls = 0
Invoke-VLiteHaMaintenanceStep -Config $config -Step freeze -OperationId $op -ExpectedEpoch 4 -ExpectedRevision ('b' * 32) -Execute | Out-Null
Assert ($script:calls[-4] -cmatch '^containerapp job update --name test-maintain ') 'An owned Job must be updated, not recreated.'
Assert (($script:manifests[-1].properties.template.containers[0].args -join ' ') -cmatch '^maintenance freeze .*--expected-epoch 4 ') 'freeze manifest differs.'
Invoke-VLiteHaMaintenanceStep -Config $config -Step stop-writer -Execute | Out-Null
Assert (-not $script:world.Active -and $script:world.Replicas -eq 0) 'stop-writer did not stop the writer.'
$script:world.Polls = 0
Invoke-VLiteHaMaintenanceStep -Config $config -Step run -OperationId $op -Execute | Out-Null
$runManifest = $script:manifests[-1]
Assert ((@($runManifest.properties.template.volumes | Where-Object { $_.name -ceq 'vlite-data' })).Count -eq 1) 'run must mount the database.'
Assert (@($runManifest.properties.configuration.secrets).Count -eq 1) 'run must project only the authority target.'
$out = Invoke-VLiteHaMaintenanceStep -Config $config -Step start-writer -Execute
Assert ($script:world.Active -and $out -cmatch 'ready') 'start-writer did not wait for a ready writer.'
$script:world.Polls = 0
Invoke-VLiteHaMaintenanceStep -Config $config -Step finalize -OperationId $op -Execute | Out-Null
Assert (($script:manifests[-1].properties.template.containers[0].args -join ' ') -cmatch '^maintenance finalize ') 'finalize manifest differs.'

# Temporary manifests are removed; they hold the authority projection.
Assert (-not (Get-ChildItem ([IO.Path]::GetTempPath()) -Directory -Filter 'vlite-maint-*' -ErrorAction SilentlyContinue |
    Where-Object { $_.LastWriteTimeUtc -gt [DateTime]::UtcNow.AddMinutes(-5) })) 'A maintenance manifest directory was left behind.'

# Failed or unknown executions are reported, never treated as success.
New-World; $script:world.Jobs = @(@{ name = 'test-maintain'; tags = $tags }); $script:world.ExecutionStatus = @('Failed')
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step run -OperationId $op -Execute } 'ended Failed'
# Unowned or duplicated Jobs are refused before apply.
New-World; $script:world.Jobs = @(@{ name = 'test-maintain'; tags = @{ vliteHaDeployment = 'other'; vliteHaRole = 'maintenance' } })
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step status -OperationId $op -Execute } 'unowned'
New-World; $script:world.Jobs = @(@{ name = 'test-maintain'; tags = $tags }, @{ name = 'test-maintain'; tags = $tags })
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step status -OperationId $op -Execute } 'duplicated'
Assert ($script:manifests.Count -eq 0) 'A refused Job was applied.'
# schedule applies the cron Job without starting it; manual steps refuse to replace it.
$sc = $config.Clone(); $sc.MaintenanceSchedule = '*/15 * * * *'
New-World
$plan = Invoke-VLiteHaMaintenanceStep -Config $sc -Step schedule
Assert ($script:calls.Count -eq 0 -and $plan[0] -ceq 'vlite-server maintenance scheduled --target-file /run/vlite/archive-target.json --database /data/vectors.vlite --window 01:00-03:00') "schedule dry run differs: $($plan -join ' | ')"
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step schedule -OperationId $op } 'takes no OperationId'
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step schedule } 'MaintenanceSchedule'
$schedTrigger = @{ configuration = @{ triggerType = 'Schedule' } }
$manualTrigger = @{ configuration = @{ triggerType = 'Manual' } }
New-World
$plan = Invoke-VLiteHaMaintenanceStep -Config $sc -Step schedule
Assert ($plan[1] -cmatch '^az containerapp job create\|update --name test-maintain-sched ') "schedule must target the -sched Job: $($plan[1])"
$plan = Invoke-VLiteHaMaintenanceStep -Config $sc -Step status -OperationId $op
Assert ($plan[-1] -cmatch '^az containerapp job create\|update --name test-maintain --yaml ') "manual steps must target MaintenanceJobName: $($plan[-1])"
Invoke-VLiteHaMaintenanceStep -Config $sc -Step schedule -Execute | Out-Null
Assert ($script:manifests.Count -eq 1 -and $script:manifests[0].name -ceq 'test-maintain-sched' -and
    $script:manifests[0].properties.configuration.triggerType -ceq 'Schedule' -and
    $script:manifests[0].properties.configuration.scheduleTriggerConfig.cronExpression -ceq '*/15 * * * *') 'schedule manifest differs.'
Assert ($script:calls -match '^containerapp job create --name test-maintain-sched ') 'schedule must create the -sched Job.'
Assert (-not ($script:calls -match '^containerapp job start') -and -not ($script:calls -match 'revision (de)?activate')) 'schedule must not start the Job or touch the writer.'
# The manual Job's existence never makes schedule replace it, and vice versa.
New-World; $script:world.Jobs = @(@{ name = 'test-maintain'; tags = $tags; properties = $manualTrigger })
Invoke-VLiteHaMaintenanceStep -Config $sc -Step schedule -Execute | Out-Null
Assert (@($script:calls | Where-Object { $_ -cmatch '^containerapp job (create|update) ' }).Count -eq 1 -and
    ($script:calls -match '^containerapp job create --name test-maintain-sched ')) 'schedule touched the manual Job instead of creating the -sched Job.'
New-World; $script:world.Jobs = @(@{ name = 'test-maintain-sched'; tags = $tags; properties = $schedTrigger })
Invoke-VLiteHaMaintenanceStep -Config $sc -Step schedule -Execute | Out-Null
Assert ($script:calls -match '^containerapp job update --name test-maintain-sched ') 'An owned scheduled Job must be updated.'
# Manual steps refuse while the scheduled Job exists, without touching either Job.
New-World; $script:world.Jobs = @(@{ name = 'test-maintain-sched'; tags = $tags; properties = $schedTrigger })
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step status -OperationId $op -Execute } 'run unschedule'
Assert ($script:manifests.Count -eq 0 -and -not ($script:calls -match 'job (start|delete)')) 'A manual step ran beside the scheduled Job.'
Invoke-VLiteHaMaintenanceStep -Config $sc -Step unschedule -Execute | Out-Null
Assert (@($script:calls -match '^containerapp job delete ').Count -eq 1 -and ($script:calls -match '^containerapp job delete --name test-maintain-sched --yes ')) 'unschedule must delete only the owned -sched Job.'
# unschedule leaves the manual Job alone but removes a legacy Job scheduled under MaintenanceJobName.
New-World; $script:world.Jobs = @(@{ name = 'test-maintain'; tags = $tags; properties = $manualTrigger })
$out = Invoke-VLiteHaMaintenanceStep -Config $sc -Step unschedule -Execute
Assert (-not ($script:calls -match 'job delete') -and $out -cmatch 'nothing to unschedule') 'unschedule deleted the manual Job.'
New-World; $script:world.Jobs = @(@{ name = 'test-maintain'; tags = $tags; properties = $schedTrigger })
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step status -OperationId $op -Execute } 'older driver'
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step schedule -Execute } 'older driver'
Assert ($script:manifests.Count -eq 0) 'A legacy scheduled Job was replaced.'
Invoke-VLiteHaMaintenanceStep -Config $sc -Step unschedule -Execute | Out-Null
Assert ($script:calls[-2] -cmatch '^containerapp job delete --name test-maintain --yes ' -and $script:calls[-1] -cmatch '^containerapp job list ') 'unschedule must remove a legacy scheduled Job, then confirm its absence.'
# A non-scheduled Job at the -sched name is never deleted or replaced.
New-World; $script:world.Jobs = @(@{ name = 'test-maintain-sched'; tags = $tags; properties = $manualTrigger })
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step unschedule -Execute } 'not scheduled'
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step schedule -Execute } 'not scheduled'
Assert ($script:manifests.Count -eq 0 -and -not ($script:calls -match 'job delete')) 'A manual -sched Job was replaced or deleted.'
New-World; $script:world.Jobs = @(@{ name = 'test-maintain-sched'; tags = @{ vliteHaDeployment = 'other'; vliteHaRole = 'maintenance' }; properties = $schedTrigger })
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step unschedule -Execute } 'unowned'
Assert (-not ($script:calls -match 'job delete')) 'An unowned Job was deleted.'
# unschedule through the REAL Invoke-VLiteAz: only the az boundary is recorded. ACA's job delete prints nothing on
# success; absence must then be confirmed by a read, and any failure or unconfirmed absence is unknown, never replayed.
$script:mockInvokeVLiteAz = ${function:Invoke-VLiteAz}
$script:az = $null
function az {
    $line = ($args | Where-Object { $_ -cne '--only-show-errors' -and $_ -cne '--output' -and $_ -cne 'json' }) -join ' '
    $script:az.Calls.Add($line)
    $global:LASTEXITCODE = 0
    switch -Regex -CaseSensitive ($line) {
        '^containerapp job list ' {
            if ($script:az.ListFails -and $script:az.Calls.Count -gt 1) { $global:LASTEXITCODE = 1; return }
            return (ConvertTo-Json -Depth 8 -InputObject @($script:az.Jobs))
        }
        '^containerapp job delete --name (\S+) --yes( |$)' {
            if ($script:az.DeleteExit) { $global:LASTEXITCODE = $script:az.DeleteExit; return }
            if (-not $script:az.KeepAfterDelete) { $gone = $Matches[1]; $script:az.Jobs = @($script:az.Jobs | Where-Object { $_.name -cne $gone }) }
            return
        }
        '^containerapp (job (start|create|update|delete)|delete)( |$)' { return }
    }
    throw "Unexpected az call: $line"
}
function New-AzWorld([hashtable]$Knobs = @{}) {
    $script:az = @{ Calls = [Collections.Generic.List[string]]::new()
        Jobs = @(@{ name = 'test-maintain-sched'; tags = $tags; properties = $schedTrigger }) }
    foreach ($k in $Knobs.Keys) { $script:az[$k] = $Knobs[$k] }
}
${function:Invoke-VLiteAz} = $script:RealInvokeVLiteAz
try {
    New-AzWorld
    $out = Invoke-VLiteHaMaintenanceStep -Config $sc -Step unschedule -Execute
    Assert (($out -join ' ') -cmatch 'test-maintain-sched deleted \(absence confirmed') "Real empty delete stdout was not accepted: $out"
    Assert (($script:az.Calls -join '|') -cmatch '\Acontainerapp job list [^|]+\|containerapp job delete --name test-maintain-sched --yes [^|]+\|containerapp job list [^|]+\|containerapp job list [^|]+\z') "unschedule call sequence differs: $($script:az.Calls -join ' | ')"
    foreach ($case in @(
            @{ Knobs = @{ KeepAfterDelete = $true }; Pattern = 'unknown outcome.*still listed' },
            @{ Knobs = @{ DeleteExit = 1 }; Pattern = 'unknown outcome.*Cause: Azure CLI failed' },
            @{ Knobs = @{ ListFails = $true }; Pattern = 'unknown outcome.*Absence readback failed' })) {
        New-AzWorld $case.Knobs
        Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step unschedule -Execute } $case.Pattern
        Assert (@($script:az.Calls -match '^containerapp job delete ').Count -eq 1) "A delete was replayed: $($script:az.Calls -join ' | ')"
    }
    # Empty success output stays refused for every other operation.
    New-AzWorld
    foreach ($argv in @(@('containerapp', 'job', 'start', '--name', 'x'), @('containerapp', 'job', 'create', '--name', 'x'),
            @('containerapp', 'delete', '--name', 'x'), @('containerapp', 'job', 'update', '--name', 'x'))) {
        Assert-Throws { Invoke-VLiteAz $argv } 'returned no JSON'
        Assert-Throws { Invoke-VLiteAz $argv -EmptyDelete } 'returned no JSON'
    }
    # Without the caller's opt-in, or for an asynchronous or unconfirmed delete, empty output stays refused.
    foreach ($argv in @(, @('containerapp', 'job', 'delete', '--name', 'x', '--yes'))) { Assert-Throws { Invoke-VLiteAz $argv } 'returned no JSON' }
    foreach ($argv in @(@('containerapp', 'job', 'delete', '--name', 'x', '--yes', '--no-wait'), @('containerapp', 'job', 'delete', '--name', 'x'))) {
        Assert-Throws { Invoke-VLiteAz $argv -EmptyDelete } 'returned no JSON'
    }
} finally {
    ${function:Invoke-VLiteAz} = $script:mockInvokeVLiteAz
    function az { throw 'Real Azure CLI is forbidden in these tests.' }
}
# observe is read-only even with -Execute and records restart and execution evidence.
New-World
$plan = Invoke-VLiteHaMaintenanceStep -Config $sc -Step observe
Assert ($script:calls.Count -eq 0 -and ($plan -join ' ') -cmatch 'read-only') 'observe dry run contacted Azure.'
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step observe -OperationId $op } 'takes no OperationId'
New-World; $script:world.Active = $true; $script:world.Replicas = 1
$script:world.Jobs = @(@{ name = 'test-maintain-sched'; tags = $tags; properties = $schedTrigger })
$evidence = Invoke-VLiteHaMaintenanceStep -Config $sc -Step observe -Execute | ConvertFrom-Json -AsHashtable
Assert (-not ($script:calls -cnotmatch '^containerapp (show|revision list|replica list|job list|job execution list) ')) "observe made a non-read call: $($script:calls -join ' | ')"
$replica = $evidence.writer.revisions[0].replicas[0]
Assert ($replica.restartCount -eq 3 -and $replica.ready -ceq $true -and $replica.runningState -ceq 'Running') 'observe lost replica restart evidence.'
$readerReplica = $evidence.reader.revisions[0].replicas[0]
Assert ($evidence.reader.name -ceq 'test-reader' -and $readerReplica.name -ceq 'test-reader--r1-0' -and $readerReplica.restartCount -eq 0) 'observe lost reader replica evidence.'
$manualEvidence = @($evidence.jobs | Where-Object { $_.name -ceq 'test-maintain' })[0]
$schedEvidence = @($evidence.jobs | Where-Object { $_.name -ceq 'test-maintain-sched' })[0]
Assert ($manualEvidence.exists -ceq $false -and $schedEvidence.trigger -ceq 'Schedule' -and
    $schedEvidence.executions[0].name -ceq 'test-maintain-sched-new' -and $schedEvidence.executions[0].status -ceq 'Running') 'observe Job evidence differs.'
New-World; $script:world.WriterTags = @{ vliteHaDeployment = 'other'; vliteHaRole = 'writer' }
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step observe -Execute } 'unowned'
New-World; $script:world.ReaderTags = @{ vliteHaDeployment = 'test-ha'; vliteHaRole = 'writer' }
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step observe -Execute } 'role mismatch'
$noReaders = $sc.Clone(); $noReaders.EnableReaders = $false
New-World; $evidence = Invoke-VLiteHaMaintenanceStep -Config $noReaders -Step observe -Execute | ConvertFrom-Json -AsHashtable
Assert ($null -eq $evidence.reader -and -not ($script:calls -match 'test-reader')) 'observe addressed a disabled reader.'

# A private registry is pulled with the role's own identity; omitted, manifests carry no registries.
Assert ($null -eq $runManifest.properties.configuration.registries) 'A registry appeared without ImageRegistryServer.'
$rc = $config.Clone(); $rc.ImageRegistryServer = 'testacr01.azurecr.io'; $rc.Image = 'testacr01.azurecr.io/vlite@sha256:' + ('a' * 64)
$job = New-VLiteHaMaintenanceJobTemplate -Config $rc -EnvironmentId '/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.App/managedEnvironments/test-ha-env' `
    -Secrets @{ 'archive-target-g7' = ($rc.ArchiveTarget | ConvertTo-Json -Compress -Depth 5) } -OperationId $op -Phase status
$registries = @($job.properties.configuration.registries)
Assert ($registries.Count -eq 1 -and $registries[0].server -ceq 'testacr01.azurecr.io' -and $registries[0].identity -ceq $rc.WriterIdentityId -and
    @($job.identity.userAssignedIdentities.Keys).Count -eq 1) 'The maintenance Job must pull with the writer identity only.'
foreach ($bad in @(@{ ImageRegistryServer = 'other01.azurecr.io' }, @{ ImageRegistryServer = 'testacr01.example.com'; Image = 'testacr01.example.com/vlite@sha256:' + ('a' * 64) })) {
    $b = $rc.Clone(); foreach ($k in $bad.Keys) { $b[$k] = $bad[$k] }
    Assert-Throws { Test-VLiteHaParameters -Config $b } 'ImageRegistryServer'
}

# An unowned writer is never activated.
New-World; $script:world.WriterTags = @{ vliteHaDeployment = 'other'; vliteHaRole = 'writer' }
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step start-writer -Execute } 'unowned'
Assert (-not ($script:calls -match 'revision activate')) 'An unowned writer was activated.'
# start-writer rechecks exclusion against the full --all inventory before activating exactly the named latest
# revision; malformed, foreign, missing, ambiguous or competing evidence is refused before any activation.
$inactive = { param($n) @{ name = $n; properties = @{ active = $false } } }
foreach ($case in @(
        @{ Knobs = @{ WriterLatest = $null }; Pattern = 'latest revision' },
        @{ Knobs = @{ WriterLatest = '' }; Pattern = 'latest revision' },
        @{ Knobs = @{ WriterLatest = 7 }; Pattern = 'latest revision' },
        @{ Knobs = @{ WriterLatest = @('test-writer--r1') }; Pattern = 'latest revision' },
        @{ Knobs = @{ WriterLatest = @('test-writer--r1', 'test-writer--r2') }; Pattern = 'latest revision' },
        @{ Knobs = @{ WriterLatest = 'Test-Writer--r1' }; Pattern = 'latest revision' },
        @{ Knobs = @{ WriterLatest = 'test-reader--r1' }; Pattern = 'does not belong' },
        @{ Knobs = @{ WriterLatest = 'test-writer-x--r1' }; Pattern = 'does not belong' },
        @{ Knobs = @{ WriterLatest = 'test-writer--' }; Pattern = 'does not belong' },
        @{ Knobs = @{ WriterLatest = 'test-writer--r9' }; Pattern = 'exactly once' },
        @{ Knobs = @{ Revisions = @((& $inactive 'test-writer--r1'), (& $inactive 'test-writer--r1')) }; Pattern = 'exactly once' },
        @{ Knobs = @{ Revisions = @((& $inactive 'test-writer--r2')) }; Pattern = 'exactly once' },
        @{ Knobs = @{ Revisions = @((& $inactive 'test-writer--r1'), @{ name = 'test-writer--r2'; properties = @{ active = $true } }) }; Pattern = 'stop-writer first' },
        @{ Knobs = @{ Revisions = @((& $inactive 'test-writer--r1'), (& $inactive 'test-writer--r2')); ReplicaMap = @{ 'test-writer--r2' = 1 } }; Pattern = 'still running' },
        @{ Knobs = @{ ReplicaMap = @{ 'test-writer--r1' = 1 } }; Pattern = 'still running' },
        @{ Knobs = @{ Revisions = @((& $inactive 'test-writer--r1'), @{ name = 'test-writer--r2'; properties = @{ active = 'false' } }) }; Pattern = 'Malformed revision inventory' },
        @{ Knobs = @{ NoRevisions = $true }; Pattern = 'empty revision inventory' })) {
    New-World; foreach ($k in $case.Knobs.Keys) { $script:world[$k] = $case.Knobs[$k] }
    Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step start-writer -Execute } $case.Pattern
    Assert (-not ($script:calls -match 'revision activate')) "start-writer activated despite /$($case.Pattern)/: $($script:calls -join ' | ')"
}
# A stopped writer with several inactive revisions starts exactly the latest, after an --all inventory read.
New-World; $script:world.Revisions = @((& $inactive 'test-writer--r0'), (& $inactive 'test-writer--r1'))
$out = Invoke-VLiteHaMaintenanceStep -Config $config -Step start-writer -Execute
$activate = [Array]::FindIndex($script:calls.ToArray(), [Predicate[string]] { $args[0] -cmatch '^containerapp revision activate ' })
Assert ($activate -ge 0 -and $script:calls[$activate] -cmatch '^containerapp revision activate --name test-writer --revision test-writer--r1 ' -and
    @($script:calls[0..($activate - 1)] -cmatch '^containerapp revision list --name test-writer .*--all').Count -eq 1 -and
    @($script:calls[0..($activate - 1)] -cmatch '^containerapp replica list --name test-writer ').Count -eq 2 -and $out -cmatch 'ready') "start-writer sequence differs: $($script:calls -join ' | ')"
# Two writer replicas after activation are a second database owner: refused on the first readiness poll, never ready.
New-World; $script:world.ActivatedReplicas = 2
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $config -Step start-writer -Execute } 'exactly one writer replica of test-writer--r1; found 2'
Assert ($script:calls[-1] -cmatch '^containerapp replica list --subscription test-sub --resource-group test-rg --name test-writer --revision test-writer--r1$' -and
    @($script:calls -cmatch '^containerapp revision (activate|deactivate) ').Count -eq 1) "Two-writer refusal was not immediate and read-only: $($script:calls -join ' | ')"

# An encrypted writer's maintenance Job mirrors the writer's own key custody: run, abort and scheduled carry its
# secretRef variable, copied into encryption-key-g7; argv, plans and output never hold the key; other phases get none.
$ec = $config.Clone(); $ec.WriterEncrypted = $true
$hexKey = '0123456789abcdef' * 4
function Set-EncryptedWriter([string]$Variable = 'VLITE_ENCRYPTION_KEY_HEX', [string]$Value = $hexKey) {
    $script:world.WriterContainers = @(@{ name = 'vlite'; args = @('serve')
            env = @(@{ name = 'VLITE_ADMIN_DIR'; value = '/data/admin' }, @{ name = $Variable; secretRef = 'writer-db-key' }) })
    $script:world.WriterSecrets = @{ 'writer-db-key' = $Value }
}
New-World
$plan = Invoke-VLiteHaMaintenanceStep -Config $ec -Step run -OperationId $op
Assert ($script:calls.Count -eq 0) 'An encrypted dry run contacted Azure.'
Assert ($plan -ccontains "vlite-server maintenance run --target-file /run/vlite/archive-target.json --operation-id $op --database /data/vectors.vlite --writer-stopped confirmed --window 01:00-03:00") 'Encrypted dry-run argv must equal plaintext.'
Assert (($plan -join ' ') -cmatch 'Job secret encryption-key-g7.*value withheld') "Encrypted dry run hides its key step: $($plan -join ' | ')"
Assert (-not (($plan -join ' ') -cmatch '0{64}')) 'The dry-run placeholder key leaked into the plan.'
$sec = $ec.Clone(); $sec.MaintenanceSchedule = '*/15 * * * *'
$plan = Invoke-VLiteHaMaintenanceStep -Config $sec -Step schedule
Assert ($plan[1] -cmatch '^az containerapp job create\|update ' -and $plan[2] -cmatch 'encryption-key-g7') "Encrypted schedule dry run differs: $($plan -join ' | ')"
foreach ($case in @(@{ Step = 'run'; Config = $ec }, @{ Step = 'abort'; Config = $ec }, @{ Step = 'schedule'; Config = $sec })) {
    foreach ($variable in @('VLITE_ENCRYPTION_KEY_HEX', 'VLITE_ENCRYPTION_KEY')) {
        $value = if ($variable -ceq 'VLITE_ENCRYPTION_KEY') { 'correct horse battery staple' } else { $hexKey }
        New-World; Set-EncryptedWriter $variable $value
        $stepArgs = if ($case.Step -ceq 'schedule') { @{} } else { @{ OperationId = $op } }
        $out = Invoke-VLiteHaMaintenanceStep -Config $case.Config -Step $case.Step @stepArgs -Execute
        Assert ($script:manifests.Count -eq 1) "$($case.Step) applied no Job."
        $m = $script:manifests[0]
        $secretsOut = @($m.properties.configuration.secrets)
        $keySecret = @($secretsOut | Where-Object { $_.name -ceq 'encryption-key-g7' })
        Assert ($secretsOut.Count -eq 2 -and $keySecret.Count -eq 1 -and [string]::Equals($keySecret[0].value, $value, [StringComparison]::Ordinal)) "$($case.Step) key secret differs."
        $envOut = @($m.properties.template.containers[0].env)
        Assert ($envOut.Count -eq 1 -and [string]::Equals($envOut[0].name, $variable, [StringComparison]::Ordinal) -and
            [string]::Equals($envOut[0].secretRef, 'encryption-key-g7', [StringComparison]::Ordinal) -and -not $envOut[0].ContainsKey('value')) "$($case.Step) key env differs."
        $joinedArgs = $m.properties.template.containers[0].args -join ' '
        Assert (-not $joinedArgs.Contains($value) -and -not $joinedArgs.Contains('--encryption-key-file')) "$($case.Step) put the key in argv."
        Assert (-not (($out -join ' ').Contains($value)) -and -not (($script:calls -join ' ').Contains($value))) "$($case.Step) leaked the key into output or argv."
        Assert ($script:calls -cmatch '^containerapp secret show --name test-writer --secret-name writer-db-key ') "$($case.Step) did not read the writer's secret."
    }
}
# Keyless phases never read or project the key, even for an encrypted writer.
foreach ($step in @('status', 'finalize', 'discard')) {
    New-World; Set-EncryptedWriter
    $extra = if ($step -ceq 'discard') { @{ AcknowledgeUnarchivedLoss = $true } } else { @{} }
    try { Invoke-VLiteHaMaintenanceStep -Config $ec -Step $step -OperationId $op @extra -Execute | Out-Null } catch {
        if ($_.Exception.Message -cmatch 'key') { throw }
    }
    Assert (-not ($script:calls -match 'secret show') -and -not ($script:calls -match '^containerapp show ')) "$step read the writer key."
    foreach ($m in $script:manifests) {
        Assert (@($m.properties.configuration.secrets).Count -eq 1 -and @($m.properties.template.containers[0].env).Count -eq 0) "$step projected the key."
    }
}
New-World; Set-EncryptedWriter
Invoke-VLiteHaMaintenanceStep -Config $ec -Step freeze -OperationId $op -ExpectedEpoch 4 -ExpectedRevision ('b' * 32) -Execute | Out-Null
Assert (-not ($script:calls -match 'secret show') -and @($script:manifests[0].properties.template.containers[0].env).Count -eq 0) 'freeze projected the key.'
# Custody mismatches and unsupported custody are refused before any Job apply.
$refusals = @(
    @{ Name = 'encrypted config, plaintext writer'; Config = $ec; Setup = {}; Pattern = 'WriterEncrypted is set but' },
    @{ Name = 'plaintext config, encrypted writer'; Config = $config; Setup = { Set-EncryptedWriter }; Pattern = 'set Config.WriterEncrypted' },
    @{ Name = 'literal key value'; Config = $ec; Setup = { $script:world.WriterContainers = @(@{ name = 'vlite'; env = @(@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; value = $hexKey }) }) }; Pattern = 'secretRef, never a literal' },
    @{ Name = 'key file argument'; Config = $ec; Setup = { Set-EncryptedWriter; $script:world.WriterContainers[0].args = @('serve', '--encryption-key-file', '/run/k') }; Pattern = 'key file' },
    @{ Name = 'two key variables'; Config = $ec; Setup = { Set-EncryptedWriter; $script:world.WriterContainers[0].env += @{ name = 'VLITE_ENCRYPTION_KEY'; secretRef = 'other' } }; Pattern = 'exactly one of' },
    @{ Name = 'soft-hyphen variable'; Config = $ec; Setup = { Set-EncryptedWriter "VLITE_ENCRYPTION_KEY_HEX$([char]0x00AD)" }; Pattern = 'exactly one of' },
    @{ Name = 'zero-width-joiner variable'; Config = $ec; Setup = { Set-EncryptedWriter "VLITE_ENCRYPTION$([char]0x200D)_KEY" }; Pattern = 'exactly one of' },
    @{ Name = 'two vlite containers'; Config = $ec; Setup = { Set-EncryptedWriter; $script:world.WriterContainers += @{ name = 'vlite' } }; Pattern = 'single vlite container' },
    @{ Name = 'bad hex value'; Config = $ec; Setup = { Set-EncryptedWriter 'VLITE_ENCRYPTION_KEY_HEX' ($hexKey.Substring(1) + 'g') }; Pattern = '64 hexadecimal' },
    @{ Name = 'unowned writer'; Config = $ec; Setup = { Set-EncryptedWriter; $script:world.WriterTags = @{ vliteHaDeployment = 'other'; vliteHaRole = 'writer' } }; Pattern = 'unowned' })
foreach ($case in $refusals) {
    foreach ($step in @('run', 'abort')) {
        New-World; & $case.Setup
        Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $case.Config -Step $step -OperationId $op -Execute } $case.Pattern
        Assert ($script:manifests.Count -eq 0 -and -not ($script:calls -match '^containerapp job (create|update|start) ')) "$($case.Name): $step applied a Job."
    }
}
New-World; Set-EncryptedWriter
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $sc -Step schedule -Execute } 'set Config.WriterEncrypted'
Assert ($script:manifests.Count -eq 0) 'A plaintext schedule was applied for an encrypted writer.'
$bad = $ec.Clone(); $bad.WriterEncrypted = 'true'
New-World
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $bad -Step run -OperationId $op } 'WriterEncrypted'
# A plaintext writer keeps byte-identical manifests whether WriterEncrypted is absent or false.
New-World
Invoke-VLiteHaMaintenanceStep -Config $config -Step run -OperationId $op -Execute | Out-Null
$plainJson = $script:manifests[0] | ConvertTo-Json -Depth 30
$pf = $config.Clone(); $pf.WriterEncrypted = $false
New-World
Invoke-VLiteHaMaintenanceStep -Config $pf -Step run -OperationId $op -Execute | Out-Null
Assert ([string]::Equals($plainJson, ($script:manifests[0] | ConvertTo-Json -Depth 30), [StringComparison]::Ordinal) -and
    @($script:manifests[0].properties.template.containers[0].env).Count -eq 0) 'WriterEncrypted = $false changed the plaintext manifest.'

# Opt-in encrypted planned maintenance: freeze and schedule append exactly --planned-cut encrypted-v1; freeze confirms
# the writer's secretRef custody without reading the key and receives none; absent or $false is unchanged.
$cut = $ec.Clone(); $cut.PlannedMaintenanceCut = $true
$scut = $sec.Clone(); $scut.PlannedMaintenanceCut = $true
$freezeArgs = @{ OperationId = $op; ExpectedEpoch = 4; ExpectedRevision = ('b' * 32) }
New-World; Set-EncryptedWriter
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $ec -Step recover-claim @freezeArgs -Execute } 'PlannedMaintenanceCut'
Assert ($script:calls.Count -eq 0) 'Claim recovery without planned maintenance reached Azure.'
$script:world.Replicas = 1
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $cut -Step recover-claim @freezeArgs -Execute } 'still running'
Assert (-not ($script:calls -match 'secret show|^containerapp job')) 'Recovery touched the Job or key before exclusion.'
New-World; Set-EncryptedWriter
Invoke-VLiteHaMaintenanceStep -Config $cut -Step recover-claim @freezeArgs -Execute | Out-Null
$m = $script:manifests[0]
Assert (($m.properties.template.containers[0].args -join ' ') -ceq "maintenance recover-claim --target-file /run/vlite/archive-target.json --operation-id $op --database /data/vectors.vlite --writer-stopped confirmed --expected-epoch 4 --expected-revision $('b' * 32)" -and
    @($m.properties.configuration.secrets).Count -eq 2 -and @($m.properties.template.containers[0].env).Count -eq 1 -and
    @($m.properties.template.volumes.Where({ $_.name -ceq 'vlite-data' })).Count -eq 1) 'Claim recovery lacks exact inputs or key projection.'
New-World
$plan = Invoke-VLiteHaMaintenanceStep -Config $cut -Step freeze @freezeArgs
Assert ($script:calls.Count -eq 0 -and $plan[0] -ceq "vlite-server maintenance freeze --target-file /run/vlite/archive-target.json --operation-id $op --expected-epoch 4 --expected-revision $('b' * 32) --planned-cut encrypted-v1" -and
    ($plan -join ' ') -cmatch 'secretRef.*not read') "Planned-cut freeze dry run differs: $($plan -join ' | ')"
$plan = Invoke-VLiteHaMaintenanceStep -Config $scut -Step schedule
Assert ($plan[0] -ceq 'vlite-server maintenance scheduled --target-file /run/vlite/archive-target.json --database /data/vectors.vlite --window 01:00-03:00 --planned-cut encrypted-v1') "Planned-cut schedule dry run differs: $($plan -join ' | ')"
New-World; Set-EncryptedWriter
$out = Invoke-VLiteHaMaintenanceStep -Config $cut -Step freeze @freezeArgs -Execute
$m = $script:manifests[0]
Assert ($script:manifests.Count -eq 1 -and ($m.properties.template.containers[0].args -join ' ').EndsWith('--expected-revision ' + ('b' * 32) + ' --planned-cut encrypted-v1') -and
    @($m.properties.template.containers[0].env).Count -eq 0 -and @($m.properties.configuration.secrets).Count -eq 1) 'Planned-cut freeze manifest differs or carries a key.'
Assert (-not ($script:calls -match 'secret show') -and ($script:calls -cmatch '^containerapp show --name test-writer ') -and
    -not (($out -join ' ') + ($script:calls -join ' ') + ($m | ConvertTo-Json -Depth 30)).Contains($hexKey)) 'Planned-cut freeze read or exposed the key.'
New-World; Set-EncryptedWriter
Invoke-VLiteHaMaintenanceStep -Config $scut -Step schedule -Execute | Out-Null
$m = $script:manifests[0]
Assert (($m.properties.template.containers[0].args -join ' ').EndsWith('--window 01:00-03:00 --planned-cut encrypted-v1') -and
    @($m.properties.configuration.secrets).Count -eq 2 -and -not ($m.properties.template.containers[0].args -join ' ').Contains($hexKey)) 'Planned-cut schedule manifest differs.'
foreach ($step in @('run', 'abort', 'finalize', 'status')) {
    New-World; Set-EncryptedWriter
    Invoke-VLiteHaMaintenanceStep -Config $cut -Step $step -OperationId $op -Execute | Out-Null
    Assert (-not (($script:manifests[0].properties.template.containers[0].args -join ' ').Contains('--planned-cut'))) "$step gained --planned-cut."
}
# Legacy: absent or $false renders the freeze and schedule manifests byte-identically, without the flag.
foreach ($pair in @(@{ Step = 'freeze'; Config = $ec; Args = $freezeArgs }, @{ Step = 'schedule'; Config = $sec; Args = @{} })) {
    $stepArgs = $pair.Args
    New-World; Set-EncryptedWriter
    Invoke-VLiteHaMaintenanceStep -Config $pair.Config -Step $pair.Step @stepArgs -Execute | Out-Null
    $legacyJson = $script:manifests[0] | ConvertTo-Json -Depth 30
    Assert (-not $legacyJson.Contains('--planned-cut')) "Legacy $($pair.Step) carries --planned-cut."
    $off = $pair.Config.Clone(); $off.PlannedMaintenanceCut = $false
    New-World; Set-EncryptedWriter
    Invoke-VLiteHaMaintenanceStep -Config $off -Step $pair.Step @stepArgs -Execute | Out-Null
    Assert ([string]::Equals($legacyJson, ($script:manifests[0] | ConvertTo-Json -Depth 30), [StringComparison]::Ordinal)) "PlannedMaintenanceCut = `$false changed $($pair.Step)."
}
# Refusals happen before any Job apply.
New-World
Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $cut -Step freeze @freezeArgs -Execute } 'PlannedMaintenanceCut is set but'
Assert ($script:manifests.Count -eq 0) 'A planned-cut freeze was applied for a plaintext writer.'
foreach ($flag in @('true', 1, $null, 'encrypted-v1')) {
    $bad = $cut.Clone(); $bad.PlannedMaintenanceCut = $flag
    New-World
    Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $bad -Step stop-writer -Execute } 'PlannedMaintenanceCut must be'
    Assert ($script:calls.Count -eq 0) 'A malformed PlannedMaintenanceCut reached Azure.'
}
foreach ($writerFlag in @('absent', $false, 'true')) {
    $bad = $sc.Clone(); $bad.PlannedMaintenanceCut = $true
    if ($writerFlag -cne 'absent') { $bad.WriterEncrypted = $writerFlag }
    New-World; Set-EncryptedWriter
    Assert-Throws { Invoke-VLiteHaMaintenanceStep -Config $bad -Step schedule -Execute } 'requires Config.WriterEncrypted = \$true'
    Assert ($script:calls.Count -eq 0) 'A planned cut without WriterEncrypted reached Azure.'
}

# Wait-VLiteHaReady (real function) on scripted read-only evidence. The writer is pinned min=max=1, so its requested
# revision must show exactly one replica; readers and gateway keep at-or-above-minimum. Malformed or ambiguous evidence
# refuses on the poll that shows it; ordinary not-yet-ready evidence polls until TimeoutSeconds.
$script:readyPolls = @(); $script:readyPoll = 0; $script:sleeps = 0
function Start-Sleep { $script:sleeps++ }
function Invoke-VLiteAz([string[]]$Arguments, [switch]$EmptyDelete) {
    $line = $Arguments -join ' '
    $script:calls.Add($line)
    Assert ($line -cmatch '^containerapp (show|replica list) ') "Readiness made a non-read call: $line"
    if ($line -cmatch '^containerapp show ') {
        $script:readyPoll++
        $p = $script:readyPolls[[Math]::Min($script:readyPoll, $script:readyPolls.Count) - 1]
        if ($p.ContainsKey('App')) { return ,$p.App }
        return ,@{ properties = @{ latestRevisionName = $p.Latest; latestReadyRevisionName = $p.LatestReady } }
    }
    $p = $script:readyPolls[[Math]::Min($script:readyPoll, $script:readyPolls.Count) - 1]
    return ,$p.Replicas
}
function New-ReadyPoll([object[]]$Replicas, $Latest = 'test-writer--r1', $LatestReady = 'test-writer--r1') {
    @{ Latest = $Latest; LatestReady = $LatestReady; Replicas = $Replicas }
}
function New-ReadyReplica($Ready = $true, $Started = $true) {
    @{ properties = @{ containers = @(@{ name = 'vlite'; ready = $Ready; started = $Started }) } }
}
function Invoke-ReadyCase([object[]]$Polls, [string]$Name = 'test-writer', [string]$Revision = 'test-writer--r1',
    [int]$Minimum = 1, [int]$Timeout = 0) {
    $script:calls.Clear(); $script:readyPolls = $Polls; $script:readyPoll = 0; $script:sleeps = 0
    $c = $config.Clone(); $c.TimeoutSeconds = $Timeout
    Wait-VLiteHaReady $c $Name $Revision $Minimum
}
$one = New-ReadyReplica
Invoke-ReadyCase @((New-ReadyPoll @($one)))
Assert ($script:calls.Count -eq 2 -and $script:sleeps -eq 0) 'One ready writer replica must be ready on the first poll.'
Invoke-ReadyCase @((New-ReadyPoll @($one, $one) 'test-reader--r1' 'test-reader--r1')) 'test-reader' 'test-reader--r1' 1
Invoke-ReadyCase @((New-ReadyPoll @($one, $one, $one) 'test-gateway--r1' 'test-gateway--r1')) 'test-gateway' 'test-gateway--r1' 2
Assert-Throws { Invoke-ReadyCase @((New-ReadyPoll @($one) 'test-gateway--r1' 'test-gateway--r1')) 'test-gateway' 'test-gateway--r1' 2 } 'did not become ready'
# Normal non-ready evidence keeps polling, bounded by TimeoutSeconds.
foreach ($notYet in @((New-ReadyPoll @((New-ReadyReplica $false))), (New-ReadyPoll @((New-ReadyReplica $true $false))),
        (New-ReadyPoll @((New-ReadyReplica $null $null))), (New-ReadyPoll @()), (New-ReadyPoll @($one) 'test-writer--r1' $null),
        (New-ReadyPoll @($one) 'test-writer--r0' 'test-writer--r0'), (New-ReadyPoll @($one) 'TEST-WRITER--r1' 'TEST-WRITER--r1'),
        (New-ReadyPoll @(@{ properties = @{ containers = @() } })), (New-ReadyPoll @(@{ properties = @{} })))) {
    Assert-Throws { Invoke-ReadyCase @($notYet) } 'Exact HA revision replicas did not become ready'
    Invoke-ReadyCase @($notYet, (New-ReadyPoll @($one))) -Timeout 60
    Assert ($script:sleeps -eq 1) 'A not-yet-ready poll must sleep once and then succeed.'
}
# Two writers of the requested revision refuse at once, ready or not, and a later single-replica poll cannot hide it.
foreach ($pair in @(@($one, $one), @($one, (New-ReadyReplica $false)), @($one, $one, $one))) {
    Assert-Throws { Invoke-ReadyCase @((New-ReadyPoll $pair)) } "exactly one writer replica of test-writer--r1; found $($pair.Count)\. Refusing a second database owner"
    Assert-Throws { Invoke-ReadyCase @((New-ReadyPoll $pair), (New-ReadyPoll @($one))) -Timeout 60 } 'exactly one writer replica'
    Assert ($script:sleeps -eq 0 -and $script:calls.Count -eq 2) 'Two writers were not refused on the first poll.'
}
# Malformed or ambiguous evidence refuses; arrays, strings and numbers are not coerced.
$vlite = { param($Ready = $true, $Started = $true, $Name = 'vlite') @{ name = $Name; ready = $Ready; started = $Started } }
foreach ($bad in @(
        (New-ReadyPoll @($one) @('test-writer--r1')),
        (New-ReadyPoll @($one) 'test-writer--r1' @('test-writer--r1')),
        (New-ReadyPoll @($one) 1),
        (New-ReadyPoll @(@{ properties = @{ containers = (& $vlite) } })),
        (New-ReadyPoll @(@{ properties = @{ containers = 'vlite' } })),
        (New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite), (& $vlite $false)) } })),
        (New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite), (& $vlite)) } })),
        (New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite $true $true 'sidecar')) } })),
        (New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite $true $true @('vlite'))) } })),
        (New-ReadyPoll @((New-ReadyReplica @($true)))),
        (New-ReadyPoll @((New-ReadyReplica 'True'))),
        (New-ReadyPoll @((New-ReadyReplica 1))),
        (New-ReadyPoll @((New-ReadyReplica $true @($true)))),
        (New-ReadyPoll @((New-ReadyReplica $true 'True'))),
        (New-ReadyPoll @((New-ReadyReplica $true 1))))) {
    Assert-Throws { Invoke-ReadyCase @($bad) } 'Malformed or ambiguous HA readiness evidence'
    Assert-Throws { Invoke-ReadyCase @($bad, (New-ReadyPoll @($one))) -Timeout 60 } 'Malformed or ambiguous HA readiness evidence'
    Assert ($script:sleeps -eq 0) 'Malformed readiness evidence was hidden by a later poll.'
}
Assert-Throws { Invoke-ReadyCase @((New-ReadyPoll @($one, (New-ReadyReplica 'True')) 'test-reader--r1' 'test-reader--r1')) 'test-reader' 'test-reader--r1' 1 } 'Malformed or ambiguous'
# Names compare ordinally: an ignorable soft hyphen in a revision name is a different revision (not ready), and a
# zero-width joiner in a container name is not vlite.
$softHyphen = "test-writer--r$([char]0x00ad)1"
foreach ($lookalike in @((New-ReadyPoll @($one) 'test-writer--r1' $softHyphen), (New-ReadyPoll @($one) $softHyphen 'test-writer--r1'))) {
    Assert-Throws { Invoke-ReadyCase @($lookalike) } 'Exact HA revision replicas did not become ready'
}
$sidecar = & $vlite $false $null "vl$([char]0x200d)ite"
$readyRow = @{ properties = @{ containers = @((& $vlite), $sidecar) } }
foreach ($bad in @(
        (New-ReadyPoll @(@{ properties = @{ containers = @($sidecar) } })),
        @{ Replicas = @($one); App = @(@{ properties = @{ latestRevisionName = 'test-writer--r1'; latestReadyRevisionName = 'test-writer--r1' } }) },
        @{ Replicas = @($one); App = 'test-writer--r1' },
        @{ Replicas = @($one); App = @{ properties = @(@{ latestRevisionName = 'test-writer--r1'; latestReadyRevisionName = 'test-writer--r1' }) } },
        (New-ReadyPoll @(, @($one))),
        (New-ReadyPoll @('test-writer--r1-0')),
        (New-ReadyPoll @(@{ properties = @(@{ containers = @((& $vlite)) }) })),
        (New-ReadyPoll @(@{ properties = @{ containers = @(, @((& $vlite))) } })),
        # Malformed sidecars beside a valid vlite container.
        (New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite), 'sidecar') } })),
        (New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite), @{ name = 7 }) } })),
        (New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite), @{ ready = $true; started = $true }) } })),
        (New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite), (& $vlite 'True' $true 'sidecar')) } })),
        (New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite), (& $vlite $true @($true) 'sidecar')) } })))) {
    Assert-Throws { Invoke-ReadyCase @($bad) } 'Malformed or ambiguous HA readiness evidence'
}
# A malformed row beside a valid one is not hidden for readers either.
Assert-Throws { Invoke-ReadyCase @((New-ReadyPoll @($one, (, @($one))) 'test-reader--r1' 'test-reader--r1')) 'test-reader' 'test-reader--r1' 1 } 'Malformed or ambiguous'
Assert-Throws { Invoke-ReadyCase @((New-ReadyPoll @($one, 'row') 'test-reader--r1' 'test-reader--r1')) 'test-reader' 'test-reader--r1' 1 } 'Malformed or ambiguous'
# Well-formed sidecars, ready or not, do not block a ready vlite container.
Invoke-ReadyCase @((New-ReadyPoll @($readyRow)))
Invoke-ReadyCase @((New-ReadyPoll @(@{ properties = @{ containers = @((& $vlite $false $false 'sidecar'), (& $vlite)) } })))

# deploy.ps1 never runs maintenance; only this driver does.
$deploySource = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1')
Assert ($deploySource -notmatch 'Maintenance') 'deploy.ps1 must not reference maintenance.'
'maintenance-driver tests passed'
