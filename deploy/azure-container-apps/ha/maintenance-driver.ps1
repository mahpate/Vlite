#Requires -Version 7.2
# Operator driver for offline HA writer maintenance (identity-preserving
# compaction through the authority maintenance handoff). One invocation runs
# one step; nothing is chained implicitly, so an operator (or a qualification
# script) observes every outcome before the next step:
#
#   status      job: print authority + journal state (read epoch/revision here)
#   freeze      job: fence the serving writer at E+1 (needs ExpectedEpoch/Revision)
#   stop-writer deactivate every writer revision and confirm zero replicas
#   run         re-confirm zero writer replicas, then job: compact + install + Ready
#   start-writer re-confirm zero active writer revisions and replicas, then
#               reactivate the latest writer revision; its startup consumes Ready
#               and publishes a fresh base (readers roll over), then wait ready
#   finalize    job: remove the preserved original once the handoff was consumed
#   abort       job (writer stopped): reinstall the original source instead
#   recover-claim  job (writer stopped): recover a sealed claim at ExpectedEpoch/Revision
#   discard     job: drop the handoff (needs AcknowledgeUnarchivedLoss)
#   schedule    apply the Schedule-triggered Job (Config.MaintenanceSchedule cron
#               + MaintenanceWindow); every execution runs `maintenance
#               scheduled`, which freezes, waits for the fenced writer to exit,
#               compacts, waits for the restarted writer to claim and finalizes
#   unschedule  delete the scheduled Job once, then confirm its absence by a read-only list (manual steps refuse to replace it)
#   observe     read-only, even with -Execute: one JSON evidence record of the
#               writer's revisions and per-replica restartCount/ready/state and
#               the latest executions of both maintenance Jobs
#
# Without -Execute it performs no Azure call: it renders and validates the step
# and prints the exact Azure CLI argv it would run. Job steps render a
# per-operation manifest with New-VLiteHaMaintenanceJobTemplate, apply it to the
# dedicated maintenance Job and wait for that execution's terminal status; the
# runtime output is in the Job's console logs. MaintenanceWindow is re-enforced
# by `run` and `maintenance scheduled` themselves.
#
# Encrypted writers (Config.WriterEncrypted = $true): run, abort, recover-claim and schedule
# read the writer's single VLITE_ENCRYPTION_KEY_HEX or VLITE_ENCRYPTION_KEY
# secretRef, copy its value into Job secret encryption-key-g<SecretGeneration>
# and project it as the same variable. The key is never in argv or output;
# other steps get no key. Custody mismatches are refused before any apply.
# Config.PlannedMaintenanceCut = $true (a [bool], only with WriterEncrypted =
# $true) appends `--planned-cut encrypted-v1` to freeze and the scheduled Job;
# freeze then confirms the writer's secretRef key custody without reading it.
[CmdletBinding()]
param(
    [string]$ConfigPath,
    [ValidateSet('status', 'freeze', 'stop-writer', 'run', 'start-writer', 'finalize', 'abort', 'recover-claim', 'discard', 'schedule', 'unschedule', 'observe')]
    [string]$Step,
    [string]$OperationId,
    [string]$ExpectedEpoch,
    [string]$ExpectedRevision,
    [switch]$AcknowledgeUnarchivedLoss,
    [switch]$Execute
)

. (Join-Path $PSScriptRoot 'deploy.ps1')

# Production resources the HA driver must never address.
$script:VLiteHaProtected = @('asendme-rg', 'asendmeops96997023')

function Assert-VLiteHaMaintenanceTarget([hashtable]$Config) {
    Test-VLiteHaParameters -Config $Config | Out-Null
    Test-VLiteHaPlannedMaintenanceCut $Config | Out-Null
    if ($Config.TimeoutSeconds -isnot [int] -or $Config.TimeoutSeconds -lt 60) {
        throw 'Config.TimeoutSeconds (>= 60) bounds every wait and is required.'
    }
    foreach ($key in @('ResourceGroup', 'StorageAccount', 'WriterName', 'MaintenanceJobName')) {
        if ([string]$Config[$key] -cin $script:VLiteHaProtected -or [string]$Config[$key] -cin $script:VLiteHaSingletonNames) {
            throw "Config.$key names a protected production resource; the maintenance driver refuses it."
        }
    }
    if ($Config.ArchiveTarget -is [hashtable] -and [string]$Config.ArchiveTarget.account -cin $script:VLiteHaProtected) {
        throw 'Config.ArchiveTarget names a protected production account; the maintenance driver refuses it.'
    }
}

function Assert-VLiteHaWriterStopped([hashtable]$Config, [switch]$PassThru) {
    $revisions = Get-VLiteHaRevisions $Config $Config.WriterName
    foreach ($revision in $revisions) {
        if ($revision.properties.active) { throw 'A writer revision is active; run stop-writer first. The job was not started.' }
        $replicas = Get-VLiteHaArray @('containerapp', 'replica', 'list', '--name', $Config.WriterName,
            '--subscription', $Config.SubscriptionId, '--resource-group', $Config.ResourceGroup,
            '--revision', $revision.name)
        if ($replicas.Count -ne 0) { throw 'A writer replica is still running; the job was not started.' }
    }
    if ($PassThru) { return ,$revisions }
}

# Point-in-time exclusion recheck before start-writer activates the named latest
# revision: it must be a scalar writer revision name present exactly once in the
# validated --all inventory, with no revision active and no replica anywhere.
# This does not guard against later platform operations.
function Assert-VLiteHaWriterStartable([hashtable]$Config, $App) {
    $latest = $App.properties.latestRevisionName
    if ($latest -isnot [string] -or $latest -cnotmatch '^[a-z0-9][a-z0-9-]{0,62}\z') {
        throw 'The writer has no single well-formed latest revision to activate.'
    }
    $prefix = "$($Config.WriterName)--"
    if ($latest.Length -le $prefix.Length -or -not $latest.StartsWith($prefix, [StringComparison]::Ordinal)) {
        throw "The latest revision $latest does not belong to writer $($Config.WriterName); nothing was activated."
    }
    $revisions = Assert-VLiteHaWriterStopped $Config -PassThru
    $named = @($revisions | Where-Object { [string]::Equals($_.name, $latest, [StringComparison]::Ordinal) })
    if ($named.Count -ne 1) {
        throw "The latest revision $latest is not listed exactly once in the writer's revision inventory; nothing was activated."
    }
    $latest
}

function Wait-VLiteHaJobExecution([hashtable]$Config, [string]$Execution) {
    $deadline = [DateTime]::UtcNow.AddSeconds($Config.TimeoutSeconds)
    do {
        $state = Invoke-VLiteAz @('containerapp', 'job', 'execution', 'show', '--name', $Config.MaintenanceJobName,
            '--subscription', $Config.SubscriptionId, '--resource-group', $Config.ResourceGroup,
            '--job-execution-name', $Execution)
        $status = [string]$state.properties.status
        if ($status -ceq 'Succeeded') { return $status }
        if ($status -cin @('Failed', 'Stopped', 'Degraded')) {
            throw "Maintenance execution $Execution ended $status; read its console log. Rerun the same OperationId to resume (exit 4 means unresolved)."
        }
        if ([DateTime]::UtcNow -ge $deadline) {
            throw "Maintenance execution $Execution did not finish within TimeoutSeconds; its outcome is unknown. Do not start the writer; check status."
        }
        Start-Sleep -Seconds 10
    } while ($true)
}

function Get-VLiteHaMaintenanceJob([hashtable]$Config, [string[]]$Scope, [string]$Name) {
    $existing = Get-VLiteHaArray (@('containerapp', 'job', 'list') + $Scope)
    $matches = @($existing | Where-Object { $_.name -ceq $Name })
    if ($matches.Count -gt 1) { throw "The maintenance Job $Name is duplicated in inventory." }
    if ($matches.Count -eq 0) { return $null }
    Assert-VLiteHaOwned $matches[0] $Config 'maintenance'
    $matches[0]
}

function Test-VLiteHaScheduledJob($Job) {
    $null -ne $Job -and [string]$Job.properties.configuration.triggerType -ceq 'Schedule'
}

# The writer's own key custody: its `vlite` container reads the database key from
# exactly one of VLITE_ENCRYPTION_KEY_HEX or VLITE_ENCRYPTION_KEY, each an ACA
# secretRef (the provisioning installer's contract). Returns $null for a
# plaintext writer, else the variable and secret name; anything else (a key
# file argument, a literal value, several or unknown key variables) is refused.
function Get-VLiteHaWriterKeyReference([hashtable]$Config, [string[]]$Scope) {
    $app = Invoke-VLiteAz (@('containerapp', 'show', '--name', $Config.WriterName) + $Scope)
    Assert-VLiteHaOwned $app $Config 'writer'
    $containers = @($app.properties.template.containers | Where-Object { [string]::Equals([string]$_.name, 'vlite', [StringComparison]::Ordinal) })
    if ($containers.Count -ne 1) { throw 'The writer has no single vlite container; its key custody is unreadable. The Job was not applied.' }
    foreach ($arg in @($containers[0].args) + @($containers[0].command)) {
        if (([string]$arg).StartsWith('--encryption-key-file', [StringComparison]::OrdinalIgnoreCase)) {
            throw 'The writer reads a key file; the maintenance Job mirrors only a secretRef key variable. The Job was not applied.'
        }
    }
    $keyEnv = @($containers[0].env | Where-Object { ([string]$_.name).IndexOf('ENCRYPTION', [StringComparison]::OrdinalIgnoreCase) -ge 0 })
    if ($keyEnv.Count -eq 0) { return $null }
    $entry = $keyEnv[0]
    if ($entry -isnot [System.Collections.IDictionary]) { throw 'The writer key variable is malformed. The Job was not applied.' }
    $variable = [string]$entry.name
    if ($keyEnv.Count -ne 1 -or -not ([string]::Equals($variable, 'VLITE_ENCRYPTION_KEY_HEX', [StringComparison]::Ordinal) -or
            [string]::Equals($variable, 'VLITE_ENCRYPTION_KEY', [StringComparison]::Ordinal))) {
        throw 'The writer must read its key from exactly one of VLITE_ENCRYPTION_KEY_HEX or VLITE_ENCRYPTION_KEY. The Job was not applied.'
    }
    $secretRef = $entry['secretRef']
    if ($entry.ContainsKey('value') -or $secretRef -isnot [string] -or $secretRef -cnotmatch '^[a-z0-9](?:[a-z0-9-]{0,251}[a-z0-9])?\z') {
        throw "The writer's $variable must be a secretRef, never a literal value. The Job was not applied."
    }
    @{ Variable = $variable; SecretRef = $secretRef }
}

function Get-VLiteHaWriterKeyValue([hashtable]$Config, [string[]]$Scope, [hashtable]$Reference) {
    $secret = Invoke-VLiteAz (@('containerapp', 'secret', 'show', '--name', $Config.WriterName,
            '--secret-name', $Reference.SecretRef) + $Scope)
    if ($secret -isnot [System.Collections.IDictionary] -or -not [string]::Equals([string]$secret['name'], $Reference.SecretRef, [StringComparison]::Ordinal) -or
        $secret['value'] -isnot [string]) {
        throw "The writer secret $($Reference.SecretRef) returned no inline value; its contents are withheld. The Job was not applied."
    }
    $secret['value']
}

# Read-only acceptance evidence: each app's revisions and per-replica
# restart/readiness (a fenced writer exits and ACA restarts it; a reader's
# rollover keeps its replica and restartCount), plus the latest executions of
# the manual and scheduled maintenance Jobs.
function Get-VLiteHaAppEvidence([hashtable]$Config, [string[]]$Scope, [string]$Name, [string]$Role) {
    $app = Invoke-VLiteAz (@('containerapp', 'show', '--name', $Name) + $Scope)
    Assert-VLiteHaOwned $app $Config $Role
    $revisions = Get-VLiteHaRevisions $Config $Name
    $revisionEvidence = foreach ($revision in $revisions) {
        $replicas = foreach ($replica in (Get-VLiteHaArray (@('containerapp', 'replica', 'list', '--name', $Name,
                '--revision', $revision.name) + $Scope))) {
            $container = @($replica.properties.containers | Where-Object { $_.name -ceq 'vlite' })
            if ($container.Count -ne 1) { throw 'Malformed replica inventory; no evidence was recorded.' }
            [ordered]@{
                name = [string]$replica.name; created = [string]$replica.properties.createdTime
                restartCount = $container[0].restartCount; ready = $container[0].ready
                started = $container[0].started; runningState = [string]$container[0].runningState
            }
        }
        [ordered]@{
            name = [string]$revision.name; active = $revision.properties.active
            runningState = [string]$revision.properties.runningState; health = [string]$revision.properties.healthState
            replicas = @($replicas)
        }
    }
    [ordered]@{
        name = $Name; latestRevision = [string]$app.properties.latestRevisionName
        latestReadyRevision = [string]$app.properties.latestReadyRevisionName
        runningStatus = [string]$app.properties.runningStatus
        revisions = @($revisionEvidence)
    }
}

function Get-VLiteHaMaintenanceEvidence([hashtable]$Config, [string[]]$Scope, [string]$ManualName, [string]$ScheduledName) {
    $writer = Get-VLiteHaAppEvidence $Config $Scope $Config.WriterName 'writer'
    $reader = $null
    if ($Config.EnableReaders) { $reader = Get-VLiteHaAppEvidence $Config $Scope $Config.ReaderName 'reader' }
    $jobs = foreach ($name in @($ManualName, $ScheduledName)) {
        $job = Get-VLiteHaMaintenanceJob $Config $Scope $name
        if ($null -eq $job) { [ordered]@{ name = $name; exists = $false }; continue }
        $executions = Get-VLiteHaArray (@('containerapp', 'job', 'execution', 'list', '--name', $name) + $Scope)
        $latest = @($executions | Sort-Object { [string]$_.properties.startTime } -Descending | Select-Object -First 5 | ForEach-Object {
                [ordered]@{
                    name = [string]$_.name; status = [string]$_.properties.status
                    start = [string]$_.properties.startTime; end = [string]$_.properties.endTime
                }
            })
        [ordered]@{
            name = $name; exists = $true; trigger = [string]$job.properties.configuration.triggerType
            executions = $latest
        }
    }
    [ordered]@{
        observedAt = [DateTime]::UtcNow.ToString('o')
        writer = $writer
        reader = $reader
        jobs = @($jobs)
    }
}

function Invoke-VLiteHaMaintenanceStep {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][hashtable]$Config,
        [Parameter(Mandatory)][string]$Step,
        [string]$OperationId,
        [string]$ExpectedEpoch,
        [string]$ExpectedRevision,
        [switch]$AcknowledgeUnarchivedLoss,
        [switch]$Execute
    )
    $ErrorActionPreference = 'Stop'
    $Config = $Config.Clone()
    Assert-VLiteHaMaintenanceTarget $Config
    $scope = @('--subscription', $Config.SubscriptionId, '--resource-group', $Config.ResourceGroup)
    $plan = [Collections.Generic.List[string]]::new()
    $manualName = $Config.MaintenanceJobName
    $scheduledName = Get-VLiteHaScheduledMaintenanceJobName $manualName

    if ($Step -ceq 'stop-writer') {
        if (-not $Execute) { return @("deactivate every revision of $($Config.WriterName) and confirm zero replicas") }
        Stop-VLiteRevisions $Config
        Assert-VLiteHaWriterStopped $Config
        return @("writer $($Config.WriterName) stopped: zero active revisions and replicas")
    }
    if ($Step -ceq 'observe') {
        if ($OperationId -or $ExpectedEpoch -or $ExpectedRevision -or $AcknowledgeUnarchivedLoss) {
            throw 'observe takes no OperationId, ExpectedEpoch, ExpectedRevision or AcknowledgeUnarchivedLoss.'
        }
        if (-not $Execute) {
            return @("az containerapp show/revision list/replica list --name $($Config.WriterName) (read-only)",
                "az containerapp job list; job execution list --name $manualName and $scheduledName (read-only)")
        }
        return @(Get-VLiteHaMaintenanceEvidence $Config $scope $manualName $scheduledName | ConvertTo-Json -Depth 8 -Compress)
    }
    if ($Step -ceq 'start-writer') {
        if (-not $Execute) { return @("activate the latest revision of $($Config.WriterName) and wait until ready") }
        $app = Invoke-VLiteAz (@('containerapp', 'show', '--name', $Config.WriterName) + $scope)
        Assert-VLiteHaOwned $app $Config 'writer'
        $revision = Assert-VLiteHaWriterStartable $Config $app
        Invoke-VLiteAz (@('containerapp', 'revision', 'activate', '--name', $Config.WriterName, '--revision', $revision) + $scope) | Out-Null
        Wait-VLiteHaReady $Config $Config.WriterName $revision 1
        return @("writer revision $revision ready")
    }

    if ($Step -cin @('schedule', 'unschedule')) {
        if ($OperationId -or $ExpectedEpoch -or $ExpectedRevision -or $AcknowledgeUnarchivedLoss) {
            throw "$Step takes no OperationId, ExpectedEpoch, ExpectedRevision or AcknowledgeUnarchivedLoss."
        }
    }
    if ($Step -ceq 'unschedule') {
        if (-not $Execute) { return @("az containerapp job delete --name $scheduledName (only if it is the owned scheduled Job)") }
        $deleted = [Collections.Generic.List[string]]::new()
        # The manual name is checked too: older drivers scheduled under MaintenanceJobName itself.
        foreach ($name in @($scheduledName, $manualName)) {
            $job = Get-VLiteHaMaintenanceJob $Config $scope $name
            if ($null -eq $job) { continue }
            if (-not (Test-VLiteHaScheduledJob $job)) {
                if ($name -ceq $scheduledName) { throw "The maintenance Job $name is not scheduled; refusing to delete it." }
                continue
            }
            # One delete, never replayed: a failure or an unconfirmed absence leaves the outcome unknown.
            $unknown = "Deleting scheduled maintenance Job $name has an unknown outcome; it was not retried. Run observe (read-only) before rerunning unschedule."
            try {
                Invoke-VLiteAz (@('containerapp', 'job', 'delete', '--name', $name, '--yes') + $scope) -EmptyDelete | Out-Null
            } catch {
                throw "$unknown Cause: $($_.Exception.Message)"
            }
            try { $after = Get-VLiteHaMaintenanceJob $Config $scope $name } catch {
                throw "$unknown Absence readback failed: $($_.Exception.Message)"
            }
            if ($null -ne $after) { throw "$unknown The Job is still listed after delete." }
            $deleted.Add("scheduled maintenance Job $name deleted (absence confirmed by read-only job list)")
        }
        if ($deleted.Count -eq 0) { return @("no scheduled maintenance Job $scheduledName; nothing to unschedule") }
        return $deleted.ToArray()
    }

    $phaseArgs = @{}
    if ($Step -cin @('freeze', 'recover-claim')) { $phaseArgs.ExpectedEpoch = $ExpectedEpoch; $phaseArgs.ExpectedRevision = $ExpectedRevision }
    elseif ($ExpectedEpoch -or $ExpectedRevision) { throw 'ExpectedEpoch and ExpectedRevision are valid only for freeze or recover-claim.' }
    if ($AcknowledgeUnarchivedLoss) { $phaseArgs.AcknowledgeUnarchivedLoss = $true }
    $secrets = @{ "archive-target-g$([int]$Config.SecretGeneration)" = ($Config.ArchiveTarget | ConvertTo-Json -Compress -Depth 5) }
    $environmentId = "/subscriptions/$($Config.SubscriptionId)/resourceGroups/$($Config.ResourceGroup)/providers/Microsoft.App/managedEnvironments/$($Config.Environment)"
    $scheduled = $Step -ceq 'schedule'
    $needsStop = $Step -cin @('run', 'abort', 'recover-claim')
    $keyed = $needsStop -or $scheduled
    $encrypted = $Config.ContainsKey('WriterEncrypted') -and $Config.WriterEncrypted -is [bool] -and $Config.WriterEncrypted
    $keySecretName = "encryption-key-g$([int]$Config.SecretGeneration)"
    $cutFreeze = $Step -ceq 'freeze' -and (Test-VLiteHaPlannedMaintenanceCut $Config)
    $render = {
        param([hashtable]$Secrets, [hashtable]$KeyArgs)
        if ($scheduled) {
            New-VLiteHaMaintenanceJobTemplate -Config $Config -EnvironmentId $environmentId -Secrets $Secrets -Phase scheduled @KeyArgs
        } else {
            New-VLiteHaMaintenanceJobTemplate -Config $Config -EnvironmentId $environmentId -Secrets $Secrets `
                -OperationId $OperationId -Phase $Step @phaseArgs @KeyArgs
        }
    }
    # The dry run validates the keyed shape with a placeholder that is never applied.
    $placeholder = @{}
    if ($keyed -and $encrypted) {
        $placeholder = @{ EncryptionKeyVariable = 'VLITE_ENCRYPTION_KEY_HEX' }
        $dry = $secrets.Clone(); $dry[$keySecretName] = '0' * 64
        $template = & $render $dry $placeholder
    } else {
        $template = & $render $secrets @{}
    }
    $jobName = $template.name
    if ($jobName -cne $(if ($scheduled) { $scheduledName } else { $manualName })) { throw 'The maintenance template named an unexpected Job.' }
    $argv = $template.properties.template.containers[0].args -join ' '
    if (-not $Execute) {
        $plan.Add("vlite-server $argv")
        $keyLine = if (-not $keyed) { $null } elseif ($encrypted) {
            "read $($Config.WriterName)'s key secretRef (VLITE_ENCRYPTION_KEY_HEX or VLITE_ENCRYPTION_KEY); copy its value into Job secret $keySecretName, projected as the same variable (value withheld, never in argv)"
        } else { "confirm $($Config.WriterName) reads no encryption key (Config.WriterEncrypted is not set)" }
        if ($cutFreeze) { $keyLine = "confirm $($Config.WriterName) reads its key from a secretRef (encrypted-v1 planned cut; the key value is not read and freeze gets no key)" }
        if ($scheduled) {
            $plan.Add("az containerapp job create|update --name $jobName --yaml <manifest> (cron $($Config.MaintenanceSchedule) UTC); no manual start")
            $plan.Add($keyLine)
            return $plan.ToArray()
        }
        if ($needsStop) { $plan.Insert(0, "confirm $($Config.WriterName) has zero active revisions and replicas") }
        $plan.Add("az containerapp job create|update --name $jobName --yaml <manifest>; job start; wait for the execution")
        if ($keyLine) { $plan.Add($keyLine) }
        return $plan.ToArray()
    }
    if ($needsStop) { Assert-VLiteHaWriterStopped $Config }
    $manualJob = Get-VLiteHaMaintenanceJob $Config $scope $manualName
    if (Test-VLiteHaScheduledJob $manualJob) {
        throw "Maintenance Job $manualName was scheduled by an older driver; run unschedule first."
    }
    $scheduledJob = Get-VLiteHaMaintenanceJob $Config $scope $scheduledName
    if ($null -ne $scheduledJob -and -not (Test-VLiteHaScheduledJob $scheduledJob)) {
        throw "Maintenance Job $scheduledName exists but is not scheduled; refusing to replace it."
    }
    if (-not $scheduled -and $null -ne $scheduledJob) {
        throw "Scheduled maintenance Job $scheduledName exists; run unschedule before a manual step so no cron execution races it."
    }
    $job = if ($scheduled) { $scheduledJob } else { $manualJob }
    $verb = if ($null -ne $job) { 'update' } else { 'create' }
    if ($cutFreeze -and $null -eq (Get-VLiteHaWriterKeyReference $Config $scope)) {
        throw "Config.PlannedMaintenanceCut is set but $($Config.WriterName) reads no key; the Job was not applied."
    }
    if ($keyed) {
        # Mirror the writer's own key custody, in both directions, before anything is applied.
        $reference = Get-VLiteHaWriterKeyReference $Config $scope
        if ($encrypted -and $null -eq $reference) {
            throw "Config.WriterEncrypted is set but $($Config.WriterName) reads no key; the Job was not applied."
        }
        if (-not $encrypted -and $null -ne $reference) {
            throw "$($Config.WriterName) reads its database key from $($reference.Variable); set Config.WriterEncrypted = `$true. The Job was not applied."
        }
        if ($encrypted) {
            $keySecrets = $secrets.Clone()
            $keySecrets[$keySecretName] = Get-VLiteHaWriterKeyValue $Config $scope $reference
            $template = & $render $keySecrets @{ EncryptionKeyVariable = $reference.Variable }
            $keySecrets = $null
            if ($template.name -cne $jobName -or ($template.properties.template.containers[0].args -join ' ') -cne $argv) {
                throw 'The keyed maintenance template differs from the planned one; the Job was not applied.'
            }
        }
    }
    $root = Join-Path ([IO.Path]::GetTempPath()) "vlite-maint-$([Guid]::NewGuid().ToString('N'))"
    Set-VLitePrivateDirectory $root
    try {
        $manifest = Join-Path $root 'job.json'
        [IO.File]::WriteAllText($manifest, ($template | ConvertTo-Json -Depth 30), [Text.UTF8Encoding]::new($false))
        Invoke-VLiteAz (@('containerapp', 'job', $verb, '--name', $jobName) + $scope + @('--yaml', $manifest)) | Out-Null
    } finally {
        Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($scheduled) { return @("maintenance Job $jobName scheduled at cron $($Config.MaintenanceSchedule) UTC ($argv)") }
    $started = Invoke-VLiteAz (@('containerapp', 'job', 'start', '--name', $jobName) + $scope)
    $execution = [string]$started.name
    if ($execution -cnotmatch '^[a-z0-9][a-z0-9-]{0,62}\z') { throw 'The job start returned no execution name; its outcome is unknown.' }
    $status = Wait-VLiteHaJobExecution $Config $execution
    @("maintenance $Step execution $execution $status ($argv)")
}

if ($MyInvocation.InvocationName -ne '.') {
    if (-not $ConfigPath -or -not $Step) { throw 'Usage: maintenance-driver.ps1 -ConfigPath <config.psd1> -Step <step> [-OperationId <32 hex>] [-Execute]' }
    $loaded = Import-PowerShellDataFile -LiteralPath $ConfigPath
    $bound = @{}
    foreach ($name in @('OperationId', 'ExpectedEpoch', 'ExpectedRevision')) {
        if ($PSBoundParameters.ContainsKey($name)) { $bound[$name] = $PSBoundParameters[$name] }
    }
    Invoke-VLiteHaMaintenanceStep -Config $loaded -Step $Step @bound `
        -AcknowledgeUnarchivedLoss:$AcknowledgeUnarchivedLoss -Execute:$Execute
}
