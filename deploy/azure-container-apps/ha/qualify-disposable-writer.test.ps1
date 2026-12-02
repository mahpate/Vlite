$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
. (Join-Path $PSScriptRoot 's8-arm-fake.test-helper.ps1')
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Pattern) {
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert ($message -match $Pattern) "Expected $Pattern, got '$message'"
}
function Copy-Doc($Value) { ConvertFrom-VLiteS8Json ($Value | ConvertTo-Json -Depth 50) }
$scratch = Join-Path $env:TEMP ("vlite-s8-inputs-" + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory $scratch
try {
    $sha = (& git rev-parse HEAD).Trim()
    $artifactPath = 'deploy/azure-container-apps/ha/measure-gateway.ps1'
    $utf8 = [Text.UTF8Encoding]::new($false)
    function Write-Record([string]$Name, [string]$Text) {
        $path = Join-Path $scratch $Name
        [IO.File]::WriteAllText($path, $Text, $utf8)
        @{ path = $Name; sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() }
    }
    function Write-JsonRecord([string]$Name, $Value) { Write-Record $Name (ConvertTo-Json -InputObject $Value -Depth 50) }
    function New-Name([string]$Prefix) { "$Prefix-" + [guid]::NewGuid().ToString('N') + '.json' }
    $record = Write-Record 'record.txt' 'offline fixture only'
    $hash = $record.sha256
    $artifactHash = Get-VLiteS8GitHash $sha $artifactPath
    $subscription = '82506e98-9fdb-41f5-ab67-031005041a26'
    $rg = "/subscriptions/$subscription/resourceGroups/vlite-ha-test-20261126"
    $provider = "$rg/providers"
    # Decision 20(e): the coordinator's baseline at 2026-12-02T09:14:46Z.
    $originals = @(foreach ($pair in @(
        @('Microsoft.App/containerApps', 'vlite-ha-test-20261126'),
        @('Microsoft.App/managedEnvironments', 'vlite-ha-qual-env-20261128'),
        @('Microsoft.App/managedEnvironments', 'vlite-ha-test-env-20261126'),
        @('Microsoft.Network/networkSecurityGroups', 'NRMS-b6nepfafdkujkvlitehaqualvnet1128'),
        @('Microsoft.Network/networkSecurityGroups', 'NRMS-zflor2ukn6vm4vlitehaqualvnet1128-aca-infra'),
        @('Microsoft.Network/virtualNetworks', 'vlitehaqualvnet1128'),
        @('Microsoft.OperationalInsights/workspaces', 'workspace-vlitehatest202611267IQS')
    )) { @{ id = "$provider/$($pair[0])/$($pair[1])"; type = $pair[0]; name = $pair[1]; tags = @{} } })
    $managedName = 'ME_vlite-ha-qual-env-20261128_vlite-ha-test-20261126_westus2'
    $managed = "/subscriptions/$subscription/resourceGroups/$managedName"
    $environmentId = $originals[1].id
    $runId = '123456abcdef'
    $login = "vhas8${runId}acr.azurecr.io"
    $digest = "sha256:$('b' * 64)"
    $imageReference = "$login/vlite-s8@$digest"
    $registryId = "$provider/Microsoft.ContainerRegistry/registries/vhas8${runId}acr"
    $accountId = "$provider/Microsoft.Storage/storageAccounts/vhas8$runId"
    $containerIds = @{}
    foreach ($container in 's8-data', 's8-authority', 's8-control', 's8-reader-control') {
        $containerIds[$container] = "$accountId/blobServices/default/containers/$container"
    }
    $identityId = @{}
    $appId = @{}
    foreach ($role in 'w0', 'w1', 'rd', 'gw', 'drv') {
        $identityId[$role] = "$provider/Microsoft.ManagedIdentity/userAssignedIdentities/vha-s8-$runId-id-$role"
    }
    foreach ($role in 'w0', 'w1', 'rd', 'gw') { $appId[$role] = "$provider/Microsoft.App/containerApps/vha-s8-$runId-$role" }
    $jobId = "$provider/Microsoft.App/jobs/vha-s8-$runId-drv"
    function New-TestBody([string]$Role) {
        $assigned = @{}
        $assigned[$identityId[$Role]] = @{}
        $writer = @('--serve-mode', 'writer', '--bind', '0.0.0.0:8080', '--allow-remote', '--gateway-trust-file',
            '/run/vlite/trust.json', '--durability', 'full', '--authority-target-file', '/run/vlite/archive-target.json',
            '--archive-policy-file', '/run/vlite/archive-policy.json')
        $arguments = switch ($Role) {
            'w0' { @('/data/vectors.vlite') + $writer }
            'w1' { @('--writer-profile', 'disposable-v1', '--writer-image-root', '/data/writer-images') + $writer }
            'rd' { @('/data/reader-a/database.vlite', '--serve-mode', 'reader', '--reader-apply-file', '/run/vlite/reader.json') }
            'gw' { @('gateway', '--config', '/run/vlite/gateway.json') }
            'drv' { @('authority', 'show', '--target-file', '/run/vlite/archive-target.json') }
        }
        $container = @{ name = 'vlite'; image = $imageReference; command = @('/usr/local/bin/vlite-server'); args = $arguments
            env = @(@{ name = 'VLITE_HA_PROJECTION_ROLE'; value = $Role }); resources = @{ cpu = 0.5; memory = '1Gi' }
            volumeMounts = @(@{ volumeName = 'vlite-config'; mountPath = '/run/vlite' }, @{ volumeName = 'vlite-data'; mountPath = '/data' }) }
        $template = @{ containers = @($container); volumes = @(
            @{ name = 'vlite-config'; storageType = 'Secret'; secrets = @(@{ secretRef = 'verify-g1'; path = 'public-keys.json' }) },
            @{ name = 'vlite-data'; storageType = 'EmptyDir' }) }
        $configuration = @{ secrets = @(@{ name = 'verify-g1' }) }
        if ($Role -ceq 'drv') {
            $configuration.triggerType = 'Manual'; $configuration.replicaTimeout = 1800; $configuration.replicaRetryLimit = 0
            $configuration.manualTriggerConfig = @{ parallelism = 1; replicaCompletionCount = 1 }
            $properties = @{ environmentId = $environmentId; workloadProfileName = 'Consumption'
                configuration = $configuration; template = $template }
            $name = "vha-s8-$runId-drv"
        } else {
            $configuration.activeRevisionsMode = 'Single'
            $configuration.ingress = @{ external = $false; targetPort = 8080; transport = 'http' }
            $template.scale = @{ minReplicas = 1; maxReplicas = $(if ($Role -ceq 'gw') { 2 } else { 1 }) }
            $properties = @{ managedEnvironmentId = $environmentId; workloadProfileName = 'Consumption'
                configuration = $configuration; template = $template }
            $name = "vha-s8-$runId-$Role"
        }
        @{ name = $name; location = 'westus2'; tags = @{ vliteHaRole = $Role }
            identity = @{ type = 'UserAssigned'; userAssignedIdentities = $assigned }; properties = $properties }
    }
    $helpText = "usage: vlite-server [<db>] [--serve-mode writer|reader] [--gateway-trust-file <json>] [--reader-apply-file <json>]`n" +
        'Writer authority: --authority-target-file <json> [--authority-shared-key-file <path>] (explicit files only); ' +
        '[--archive-policy-file <json>] (enabled backup and archive policy); ' +
        "[--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] (disposable-v1 only)`n"
    $policy = @{ target = @{ account = "vhas8$runId" }; enabled = $true; interval_secs = 3600; retention_enabled = $false
        keep_sets = 3; keep_days = 30; orphan_grace_hours = 24; drill_every = 0; archive = @{ enabled = $true; interval_secs = 300 }
        disposable_writer = @{ max_unarchived_commits = 8; max_unarchived_bytes = 1024 } }
    $readerConfig = @{ target_file = '/run/vlite/archive-target.json'; follower_dir = '/data'; capacity_bytes = 1073741824
        staleness_bound_ms = 60000; poll_interval_ms = 1000; isolated_pins = $true }
    $receipt = @{ schema = 'vlite.s8-image-receipt/1'; runId = $runId; candidateSha = $sha; registryId = $registryId
        loginServer = $login; repository = 'vlite-s8'; tag = $sha; digest = $digest; platform = 'linux/amd64'
        dockerfile = 'Dockerfile'; target = 'api'; buildArgs = @(); buildRunId = 'ca1'
        builtAt = [DateTimeOffset]::UtcNow.AddMinutes(-30).ToString('o'); phase1PlanSha256 = ('c' * 64)
        registryOperationId = 'image-registry'; registryBodySha256 = ('d' * 64)
        registryTags = @{ vliteMeasurement = $runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = '2026-12-03T09:00:00Z' } }
    $manifest = @{
        schema = 's8-inputs'; version = 2; runId = $runId; createdAt = [DateTimeOffset]::UtcNow.ToString('o')
        candidateSha = $sha; harnessSha = $sha
        image = @{ reference = $imageReference; platform = 'linux/amd64'; receipt = (Write-JsonRecord 'receipt.json' $receipt) }
        collector = @{ name = 'fixture'; version = '1'; path = 'record.txt'; sha256 = $hash }
        protocolVersion = 'p/1'
        flags = @('--serve-mode', '--gateway-trust-file', '--authority-target-file', '--archive-policy-file', '--reader-apply-file',
            '--writer-profile', '--writer-image-root')
        slices = @{}; configurations = @{}; bodies = @{}
        identity = @{ deploymentId = 'deployment-1'; tenantId = 'synthetic-1'; incarnationId = 'incarnation-1'
            installationId = 'installation-1'; scopeId = 'scope-1'; lineage = '0123456789abcdef'; writerProfile = 'disposable-v1' }
        infrastructure = @{ subscriptionId = $subscription; resourceGroup = 'vlite-ha-test-20261126'; originals = $originals
            managedGroupId = $managed; environmentId = $environmentId }
        limits = @{ commitBudget = 8; byteBudget = 1024; reserveBytes = 512; maxReplicas = 2
            costUsd = 50; activeSeconds = 28800; cleanupSeconds = 7200 }
        retention = @{ location = 'external-reviewed-store'; durationDays = 30; acl = 'private'; reviewer = 'reviewer-1' }
        approvals = @{ path = 'record.txt'; sha256 = $hash }
    }
    $requiredArtifacts = @{
        S1 = @('property', 'interleavings')
        S2 = @('preparedImage', 'privateRoot', 'bootstrapReceipt', 'cli', 'witnessLog')
        S3 = @('archiveAuthorization', 'dataAdmission', 'budgetAccounting')
        S4 = @('readerEnrollment', 'routing')
        S5 = @('lifecycleHold', 'operationReconciliation', 'regressions', 'profileMarker', 'managedTransfer')
        S6 = @('quarantine')
        S7 = @('twoProcess', 'template', 'integration', 'barrierMatrix')
    }
    foreach ($slice in 1..7) {
        $artifactIds = $requiredArtifacts["S$slice"]
        $manifest.slices["S$slice"] = @{ sha = $sha; artifacts = @(
            foreach ($id in $artifactIds) {
                @{ id = $id; path = $artifactPath; symbol = 'fixture-symbol'; sha = $sha; sha256 = $artifactHash }
            }
        ); tests = @(@{ selector = "slice-$slice"; artifactIds = $artifactIds; expected = 1; passed = 1; ignored = 0
            record = @{ path = 'record.txt'; sha256 = $hash } })
            failingFirst = @{ path = 'record.txt'; sha256 = $hash } }
    }
    foreach ($name in 'writer', 'archiveAuthority', 'trustGateway', 'lifecycleFault', 'capacity') {
        $manifest.configurations[$name] = @{ path = 'record.txt'; sha256 = $hash }
    }
    $manifest.configurations.budget = Write-JsonRecord 'archive-policy.json' $policy
    $manifest.configurations.localImageHelp = Write-Record 'help.txt' $helpText
    foreach ($role in 'w0', 'w1', 'rd', 'gw', 'drv') { $manifest.bodies[$role] = Write-JsonRecord "body-$role.json" (New-TestBody $role) }
    function Set-Body($Manifest, [string]$Role, [scriptblock]$Change) {
        $body = New-TestBody $Role
        & $Change $body | Out-Null
        $Manifest.bodies[$Role] = Write-JsonRecord (New-Name "body-$Role") $body
    }
    function Set-Receipt($Manifest, [scriptblock]$Change) {
        $copy = Copy-Doc $receipt
        & $Change $copy | Out-Null
        $Manifest.image.receipt = Write-JsonRecord (New-Name 'receipt') $copy
    }
    function Set-Policy($Manifest, [scriptblock]$Change) {
        $copy = Copy-Doc $policy
        & $Change $copy | Out-Null
        $Manifest.configurations.budget = Write-JsonRecord (New-Name 'policy') $copy
    }
    function Remove-Artifact($Manifest, [string]$Slice, [string]$Id) {
        $row = $Manifest.slices[$Slice]
        $row.artifacts = @($row.artifacts | Where-Object { $_.id -cne $Id })
        foreach ($test in $row.tests) { $test.artifactIds = @($test.artifactIds | Where-Object { $_ -cne $Id }) }
    }
    $local = @{ head = $sha; dirty = $false }
    $valid = Test-VLiteS8Inputs $manifest $scratch $local
    Assert $valid.Valid ($valid.Reasons -join '; ')
    $roundTrip = Test-VLiteS8Inputs (Copy-Doc $manifest) $scratch $local
    Assert $roundTrip.Valid ("JSON round trip invalid: " + ($roundTrip.Reasons -join '; '))
    foreach ($variant in @(
        @('zero unarchived budgets (decision 20g)', {
            param($m)
            $m.limits.commitBudget = 0; $m.limits.byteBudget = 0
            Set-Policy $m { param($p) $p.disposable_writer.max_unarchived_commits = 0; $p.disposable_writer.max_unarchived_bytes = 0 }
        }),
        @('originals listed in another order', {
            param($m)
            $reversed = @($m.infrastructure.originals)
            [Array]::Reverse($reversed)
            $m.infrastructure.originals = $reversed
        })
    )) {
        $copy = Copy-Doc $manifest
        & $variant[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        Assert $result.Valid "$($variant[0]) refused: $($result.Reasons -join '; ')"
    }
    foreach ($mutation in @(
        @('missing slices', { param($m) $m.Remove('slices') }, 'missing required input: s8-inputs.slices'),
        @('missing S7', { param($m) $m.slices.Remove('S7') }, 'S7'),
        @('version 1 manifest', { param($m) $m.version = 1 }, 'schema/version'),
        @('unknown top-level field', { param($m) $m.testHook = @{ isolated = $true } }, 'unknown input field: s8-inputs\.testHook'),
        @('symbolic candidate', { param($m) $m.candidateSha = 'main' }, 'candidateSha'),
        @('short harness SHA', { param($m) $m.harnessSha = 'abc' }, 'harnessSha'),
        @('tagged image', { param($m) $m.image.reference = 'repo:tag' }, 'repository@sha256'),
        @('URL image', { param($m) $m.image.reference = "https://repo/image@sha256:$('b' * 64)" }, 'repository@sha256'),
        @('empty path component', { param($m) $m.image.reference = "repo//image@sha256:$('b' * 64)" }, 'repository@sha256'),
        @('tag and digest', { param($m) $m.image.reference = "repo:tag@sha256:$('b' * 64)" }, 'repository@sha256'),
        @('uppercase digest', { param($m) $m.image.reference = "repo@sha256:$('B' * 64)" }, 'repository@sha256'),
        @('placeholder collector hash', { param($m) $m.collector.sha256 = 'TODO' }, 'placeholder'),
        @('placeholder tenant', { param($m) $m.identity.tenantId = '<tenant>' }, 'placeholder'),
        @('changed collector bytes', { param($m) $m.collector.sha256 = 'c' * 64 }, 'collector hash mismatch'),
        @('changed configuration bytes', { param($m) $m.configurations.writer.sha256 = 'c' * 64 }, 'configurations\.writer hash mismatch'),
        @('artifact from another commit', { param($m) $m.slices.S2.artifacts[0].sha = 'd' * 40 }, 'source SHA mismatch'),
        @('ignored test', { param($m) $m.slices.S3.tests[0].ignored = 1 }, 'count mismatch'),
        @('S2 artifacts trimmed', { param($m) $m.slices.S2.artifacts = @($m.slices.S2.artifacts[0]) }, 'S2 (test refers to unknown|missing logical)'),
        @('S2 tests trimmed', { param($m) $m.slices.S2.tests[0].artifactIds = @('preparedImage') }, 'S2 missing mapped tests'),
        @('stale createdAt', { param($m) $m.createdAt = [DateTimeOffset]::UtcNow.AddHours(-2).ToString('o') }, 'stale/future'),
        @('future createdAt', { param($m) $m.createdAt = [DateTimeOffset]::UtcNow.AddMinutes(6).ToString('o') }, 'stale/future'),
        @('createdAt without offset', { param($m) $m.createdAt = '2026-12-01T00:00:00' }, 'offset'),
        @('missing byte budget', { param($m) $m.limits.Remove('byteBudget') }, 'limits\.byteBudget'),
        # G1 and decision 20(g): budgets are nonnegative integers bound to the archive policy.
        @('negative budget', { param($m) $m.limits.commitBudget = -1 }, 'nonnegative integer budget required: commitBudget'),
        @('fractional budget', { param($m) $m.limits.byteBudget = 10.5 }, 'nonnegative integer budget required: byteBudget'),
        @('zero replica cap', { param($m) $m.limits.maxReplicas = 0 }, 'positive limit required: maxReplicas'),
        @('budget differs from the policy', { param($m) $m.limits.commitBudget = 7 }, 'commitBudget must equal archive policy'),
        @('byte budget differs from the policy', { param($m) Set-Policy $m { param($p) $p.disposable_writer.max_unarchived_bytes = 1025 } }, 'byteBudget must equal archive policy'),
        @('legacy policy without budgets', { param($m) Set-Policy $m { param($p) $p.Remove('disposable_writer') } }, 'disposable_writer'),
        @('policy with backup drills', { param($m) Set-Policy $m { param($p) $p.drill_every = 24 } }, 'drill_every 0'),
        @('policy with retention', { param($m) Set-Policy $m { param($p) $p.retention_enabled = $true } }, 'retention_enabled false'),
        # G2: the S2 flags and the frozen help line.
        @('missing --writer-profile', { param($m) $m.flags = @($m.flags | Where-Object { $_ -cne '--writer-profile' }) }, 'missing runtime flag: --writer-profile'),
        @('missing --writer-image-root', { param($m) $m.flags = @($m.flags | Where-Object { $_ -cne '--writer-image-root' }) }, 'missing runtime flag: --writer-image-root'),
        @('only the old flag set', { param($m) $m.flags = @('--serve-mode') }, 'missing runtime flag'),
        @('help without the frozen line', { param($m) $m.configurations.localImageHelp = Write-Record (New-Name 'help') ($helpText.Replace('(disposable-v1 only)', '(disposable only)')) }, 'frozen S2 help line'),
        @('flag absent from the help', { param($m) $m.flags += '--writer-budget' }, 'runtime flag absent from image help: --writer-budget'),
        # G3 and decision 20(h): the profile comes from the authority marker.
        @('legacy writer profile', { param($m) $m.identity.writerProfile = 'legacy' }, 'writerProfile must be disposable-v1'),
        @('profile file configuration', { param($m) $m.configurations.profile = @{ path = 'record.txt'; sha256 = $hash } }, 'unknown input field: configurations\.profile'),
        @('profile digest identity', { param($m) $m.identity.profileSha256 = $hash }, 'unknown input field: identity\.profileSha256'),
        @('lineage not 16 hex', { param($m) $m.identity.lineage = 'lineage-1' }, 'identity\.lineage'),
        @('installation ID with a slash', { param($m) $m.identity.installationId = 'a/b' }, 'identity\.installationId'),
        @('S5 without the profile marker', { param($m) Remove-Artifact $m 'S5' 'profileMarker' }, 'S5 missing logical artifact mapping: profileMarker'),
        @('S5 without the managed transfer', { param($m) Remove-Artifact $m 'S5' 'managedTransfer' }, 'S5 missing logical artifact mapping: managedTransfer'),
        @('S2 without the witness log', { param($m) Remove-Artifact $m 'S2' 'witnessLog' }, 'S2 missing logical artifact mapping: witnessLog'),
        @('S7 without the barrier matrix', { param($m) Remove-Artifact $m 'S7' 'barrierMatrix' }, 'S7 missing logical artifact mapping: barrierMatrix'),
        # G13 and decisions 20(e) and (i): the frozen baseline and the reused environment.
        @('six originals', { param($m) $m.infrastructure.originals = @($m.infrastructure.originals[0..5]) }, 'seven'),
        @('renamed original', { param($m) $m.infrastructure.originals[0].name += 'x'; $m.infrastructure.originals[0].id += 'x' }, 'original'),
        @('original name not matching its ID', { param($m) $m.infrastructure.originals[3].name = 'NRMS-other' }, 'original'),
        @('original with another type', { param($m) $m.infrastructure.originals[6].type = 'Microsoft.App/jobs' }, 'original'),
        @('duplicate original', { param($m) $m.infrastructure.originals[2] = $m.infrastructure.originals[1] }, 'original'),
        @('another ME_ group', { param($m) $m.infrastructure.managedGroupId = "/subscriptions/$subscription/resourceGroups/ME_other" }, 'ME_'),
        @('the test environment', { param($m) $m.infrastructure.environmentId = $originals[2].id }, 'qual environment'),
        @('manifest-listed resources', { param($m) $m.infrastructure.resources = @() }, 'unknown input field: infrastructure\.resources'),
        @('manifest-listed grants', { param($m) $m.infrastructure.grants = @() }, 'unknown input field: infrastructure\.grants'),
        # Decision 26 (amends 20f): no reader input at all. A disposable-v1 reader is strict v2,
        # generated in-run from a VerifiedEnrollment; legacy and v1 configs are refused.
        @('legacy reader config', { param($m) $m.configurations.reader = Write-JsonRecord (New-Name 'reader') $readerConfig }, 'configurations\.reader is retired \(decision 26\)'),
        @('strict reader config', { param($m) $copy = Copy-Doc $readerConfig; $copy.enrollment_target = @{ prefix = 'x' }; $m.configurations.reader = Write-JsonRecord (New-Name 'reader') $copy }, 'configurations\.reader is retired \(decision 26\)'),
        @('reader config by reference only', { param($m) $m.configurations.reader = @{ path = 'record.txt'; sha256 = $hash } }, 'configurations\.reader is retired \(decision 26\)'),
        # Decisions 20(b) and (d): the phase-1 receipt of the production build.
        @('image not the receipt digest', { param($m) $m.image.reference = "$login/vlite-s8@sha256:$('e' * 64)" }, 'receipt digest'),
        @('image outside the run ACR', { param($m) $m.image.reference = "example.invalid/vlite@sha256:$('b' * 64)" }, 'receipt digest'),
        @('barrier build target', { param($m) Set-Receipt $m { param($r) $r.target = 'gateway-measure' } }, 'production api build'),
        @('build arguments', { param($m) Set-Receipt $m { param($r) $r.buildArgs = @('VLITE_IMAGE_BINS=all') } }, 'production api build'),
        @('another Dockerfile', { param($m) Set-Receipt $m { param($r) $r.dockerfile = 'bindings/manylinux.Dockerfile' } }, 'production api build'),
        @('receipt for another run', { param($m) Set-Receipt $m { param($r) $r.runId = 'aaaaaaaaaaaa' } }, 'not for this run'),
        @('receipt for another candidate', { param($m) Set-Receipt $m { param($r) $r.candidateSha = 'e' * 40 } }, 'not for this run'),
        @('receipt registry outside the run', { param($m) Set-Receipt $m { param($r) $r.registryId = $registryId.Replace("vhas8${runId}acr", 'foreignacr') } }, 'run-owned ACR'),
        @('receipt with an extra tag', { param($m) Set-Receipt $m { param($r) $r.registryTags.extra = 'x' } }, 'measurement tags'),
        @('receipt for another owner', { param($m) Set-Receipt $m { param($r) $r.registryTags.vliteMeasurementOwner = 'someone' } }, 'measurement tags'),
        @('receipt with an unknown field', { param($m) Set-Receipt $m { param($r) $r.features = 'ha-fault-barriers' } }, 'unknown image receipt field'),
        @('receipt schema', { param($m) Set-Receipt $m { param($r) $r.schema = 'vlite.s8-image-receipt/2' } }, 'image receipt schema'),
        @('receipt without a plan binding', { param($m) Set-Receipt $m { param($r) $r.phase1PlanSha256 = 'x' } }, 'phase1PlanSha256'),
        # Body admission: run apps stay inside the plan and the rulings.
        @('missing gateway body', { param($m) $m.bodies.Remove('gw') }, 'bodies\.gw'),
        @('body in the test environment', { param($m) Set-Body $m 'w1' { param($b) $b.properties.managedEnvironmentId = $originals[2].id } }, 'qual environment'),
        @('body naming both environment fields', { param($m) Set-Body $m 'w1' { param($b) $b.properties.environmentId = $environmentId } }, 'qual environment'),
        @('body with a tag image', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].image = "$login/vlite-s8:latest" } }, 'phase-1 digest'),
        @('body with the S7 hook capability', { param($m) Set-Body $m 'w1' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_HA_CONTROL'; value = '/run/vlite/control' } } }, 'VLITE_HA_CONTROL'),
        @('body with a file share', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[1] = @{ name = 'vlite-data'; storageType = 'AzureFile'; storageName = 'share' } } }, 'no file shares'),
        @('body with a secret value', { param($m) Set-Body $m 'rd' { param($b) $b.properties.configuration.secrets[0].value = 'x' } }, 'names only'),
        @('body with a Key Vault secret', { param($m) Set-Body $m 'rd' { param($b) $b.properties.configuration.secrets[0].keyVaultUrl = 'https://vault.invalid/secrets/x' } }, 'names only'),
        @('volume with an undeclared secret', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.volumes[0].secrets[0].secretRef = 'other-g1' } }, 'undeclared secret'),
        @('body with public ingress', { param($m) Set-Body $m 'gw' { param($b) $b.properties.configuration.ingress.external = $true } }, 'internal'),
        @('disposable writer without its profile', { param($m) Set-Body $m 'w1' { param($b) $a = @($b.properties.template.containers[0].args); $b.properties.template.containers[0].args = @($a[4..($a.Count - 1)]) } }, 'disposable-v1'),
        @('disposable writer with the legacy profile', { param($m) Set-Body $m 'w1' { param($b) $b.properties.template.containers[0].args[1] = 'legacy' } }, 'disposable-v1'),
        @('disposable writer root outside /data', { param($m) Set-Body $m 'w1' { param($b) $b.properties.template.containers[0].args[3] = '/tmp/writer-images' } }, 'disposable-v1'),
        @('env with an undeclared secret', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_TOKEN'; secretRef = 'other-g1' } } }, 'undeclared secret'),
        @('body on another workload profile', { param($m) Set-Body $m 'rd' { param($b) $b.properties.workloadProfileName = 'D4' } }, 'Consumption'),
        @('seed writer with the disposable profile', { param($m) Set-Body $m 'w0' { param($b) $a = @($b.properties.template.containers[0].args); $b.properties.template.containers[0].args = @('--writer-profile', 'disposable-v1', '--writer-image-root', '/data/writer-images') + @($a[1..($a.Count - 1)]) } }, 'legacy'),
        @('reader outside reader mode', { param($m) Set-Body $m 'rd' { param($b) $b.properties.template.containers[0].args = @('--serve-mode', 'writer') } }, 'reader'),
        @('gateway outside gateway mode', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.containers[0].args = @('--serve-mode', 'writer') } }, 'gateway'),
        @('reader with two replicas', { param($m) Set-Body $m 'rd' { param($b) $b.properties.template.scale.maxReplicas = 2 } }, 'maxReplicas'),
        @('gateway above the replica cap', { param($m) Set-Body $m 'gw' { param($b) $b.properties.template.scale.maxReplicas = 3 } }, 'maxReplicas'),
        @('body using another role identity', { param($m) Set-Body $m 'gw' { param($b) $assigned = @{}; $assigned[$identityId.w0] = @{}; $b.identity.userAssignedIdentities = $assigned } }, 'run identity'),
        @('body with its own measurement tag', { param($m) Set-Body $m 'w0' { param($b) $b.tags.vliteMeasurement = $runId } }, 'measurement tags'),
        @('body with its own registry', { param($m) Set-Body $m 'w0' { param($b) $b.properties.configuration.registries = @(@{ server = $login; identity = $identityId.w0 }) } }, 'registries'),
        @('driver job with retries', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.replicaRetryLimit = 1 } }, 'one manual execution'),
        @('driver job with ingress', { param($m) Set-Body $m 'drv' { param($b) $b.properties.configuration.ingress = @{ external = $false } } }, 'one manual execution'),
        @('second container', { param($m) Set-Body $m 'w0' { param($b) $b.properties.template.containers += @{ name = 'sidecar'; image = $imageReference } } }, 'single vlite container'),
        @('body in another region', { param($m) Set-Body $m 'w0' { param($b) $b.location = 'eastus' } }, 'location'),
        @('body for another app name', { param($m) Set-Body $m 'w0' { param($b) $b.name = 'vlite-ha-test-20261126' } }, 'planned resource'),
        @('body with an unknown field', { param($m) Set-Body $m 'w0' { param($b) $b.kind = 'workflowapp' } }, 'unsupported field')
    )) {
        $copy = Copy-Doc $manifest
        & $mutation[1] $copy | Out-Null
        $result = Test-VLiteS8Inputs $copy $scratch $local
        Assert (-not $result.Valid) "Manifest mutation admitted: $($mutation[0])"
        Assert (($result.Reasons -join '; ') -match $mutation[2]) "$($mutation[0]) refused for the wrong reason: $($result.Reasons -join '; ')"
    }
    Assert (-not (Test-VLiteS8Inputs $manifest $scratch @{ head = $sha; dirty = $true }).Valid) 'Dirty checkout admitted'
    Assert (-not (Test-VLiteS8Inputs $manifest $scratch @{ head = ('e' * 40); dirty = $false }).Valid) 'Wrong HEAD admitted'

    # The plan is derived from runId alone (decisions 20(e), (f) and (i)).
    $plan = New-VLiteS8Plan $manifest $scratch
    Assert ((ConvertTo-VLiteS8Canonical $plan) -ceq (ConvertTo-VLiteS8Canonical (New-VLiteS8Plan $manifest $scratch))) 'Plan not deterministic'
    $expectedResources = @($registryId) + @(foreach ($role in 'w0', 'w1', 'rd', 'gw', 'drv') { $identityId[$role] }) + @($accountId) +
        @(foreach ($container in 's8-data', 's8-authority', 's8-control', 's8-reader-control') { $containerIds[$container] }) +
        @(foreach ($role in 'w0', 'w1', 'rd', 'gw') { $appId[$role] }) + @($jobId)
    Assert ((@($plan.resources | ForEach-Object { $_.id }) -join "`n") -ceq ($expectedResources -join "`n")) 'Plan resources are not the fixed run set in creation order'
    Assert ($plan.environmentId -ceq $environmentId -and $plan.managedGroupId -ceq $managed) 'Plan does not reuse the frozen environment and ME_ group'
    Assert ($plan.imports[$registryId].planSha256 -ceq ('c' * 64) -and $plan.imports[$registryId].operationId -ceq 'image-registry' -and
        $plan.imports[$registryId].bodySha256 -ceq ('d' * 64)) 'Registry is not bound to its phase-1 creation'
    $builtIn = @{ '7f951dda-4ed3-4680-a7ca-43fe172d538d' = 'AcrPull'; 'ba92f5b4-2d11-453d-a403-e96b0029c9fe' = 'Contributor'
        '2a2b9908-6ea1-4ae2-8e65-a410df84e7d1' = 'Reader' }
    Assert ($plan.grants.Count -eq 19) 'Grant matrix size changed'
    $grantIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($grant in $plan.grants) {
        $guid = $grant.roleDefinitionId.Substring($grant.roleDefinitionId.LastIndexOf('/') + 1)
        Assert ($builtIn.ContainsKey($guid) -and $grant.roleDefinitionId -ceq
            "/subscriptions/$subscription/providers/Microsoft.Authorization/roleDefinitions/$guid") 'Custom or malformed role (decision 20f)'
        Assert (@($grant.Keys | Where-Object { $_ -like 'condition*' }).Count -eq 0) 'Grant carries a condition'
        Assert ($grantIds.Add($grant.id) -and $grant.id -cmatch ('\A' + [regex]::Escape($grant.scope) +
            '/providers/Microsoft\.Authorization/roleAssignments/[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z')) 'Grant ID not exact or duplicated'
        $scopeType = @($plan.resources | Where-Object { $_.id -ceq $grant.scope })[0].type
        if ($builtIn[$guid] -ceq 'AcrPull') { Assert ($scopeType -ceq 'Microsoft.ContainerRegistry/registries') 'AcrPull outside the run ACR' }
        else { Assert ($scopeType -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers') 'Blob role outside a run container' }
        Assert ($grant.assigneeId -cin @($identityId.Values)) 'Grant to a principal outside the plan'
    }
    foreach ($role in 'w0', 'w1', 'rd', 'gw', 'drv') {
        Assert (@($plan.grants | Where-Object { $_.assigneeId -ceq $identityId[$role] -and $builtIn[$_.roleDefinitionId.Substring($_.roleDefinitionId.LastIndexOf('/') + 1)] -ceq 'AcrPull' }).Count -eq 1) "$role cannot pull the run image"
    }
    $contributor = '/ba92f5b4-2d11-453d-a403-e96b0029c9fe'
    $readerRole = '/2a2b9908-6ea1-4ae2-8e65-a410df84e7d1'
    # Decision 26 Q9: the product keeps reader pins under {prefix}reader-pins/ in the coordination
    # container (s8-authority), so that is the reader's one write grant; there is no pins container.
    $readerWrites = @($plan.grants | Where-Object { $_.assigneeId -ceq $identityId.rd -and $_.roleDefinitionId.EndsWith($contributor) })
    Assert ($readerWrites.Count -eq 1 -and $readerWrites[0].scope -ceq $containerIds['s8-authority']) 'Reader does not write exactly the coordination container (decision 26 Q9)'
    $readerReads = @($plan.grants | Where-Object { $_.assigneeId -ceq $identityId.rd -and $_.roleDefinitionId.EndsWith($readerRole) } | ForEach-Object { $_.scope } | Sort-Object)
    Assert (($readerReads -join "`n") -ceq ((@($containerIds['s8-data'], $containerIds['s8-reader-control']) | Sort-Object) -join "`n")) 'Reader read grants are not the data container and its control projection'
    Assert (@($plan.resources | Where-Object { $_.name -clike '*pins*' }).Count -eq 0) 'Plan creates a pins container the product never uses'
    Assert (@($plan.grants | Where-Object { $_.assigneeId -ceq $identityId.gw -and $_.roleDefinitionId.EndsWith($contributor) }).Count -eq 0) 'Gateway can write Blob data'
    $otherRun = Copy-Doc $manifest
    $otherRun.runId = 'fedcba654321'
    Refuses { New-VLiteS8Plan $otherRun $scratch } 'not for this run'
    # The derived plan is also checked directly, so a future matrix edit cannot widen it.
    foreach ($shape in @(
        { $g = Copy-Doc $plan.grants; $g[0].scope = $rg; $g[0].id = "$rg/providers/Microsoft.Authorization/roleAssignments/$($g[0].name)"; $g },
        { $g = Copy-Doc $plan.grants; $g[0].roleDefinitionId = $g[0].roleDefinitionId.Replace('7f951dda-4ed3-4680-a7ca-43fe172d538d', '8e3af657-a8ff-443c-a75c-2fe8c4bcb635'); $g },
        { $g = Copy-Doc $plan.grants; $g[0].roleName = 'Storage Blob Data Reader'; $g },
        { $g = Copy-Doc $plan.grants; $g[1] = $g[0]; $g },
        { $g = Copy-Doc $plan.grants; $g[0].scope = $accountId; $g[0].id = "$accountId/providers/Microsoft.Authorization/roleAssignments/$($g[0].name)"; $g }
    )) {
        $badGrants = & $shape
        Refuses { Assert-VLiteS8PlanShape $plan.resources $badGrants $originals } 'built-in role|duplicate'
    }
    # A non-AcrPull grant isolates the scope rule from the AcrPull-registry coupling.
    Assert ($plan.grants[5].roleName -cne 'AcrPull') 'Grant matrix order changed: index 5 must not be AcrPull'
    foreach ($wide in $accountId, $rg) {
        $g = Copy-Doc $plan.grants
        $g[5].scope = $wide; $g[5].parentId = $wide
        $g[5].id = "$wide/providers/Microsoft.Authorization/roleAssignments/$($g[5].name)"
        Refuses { Assert-VLiteS8PlanShape $plan.resources $g $originals } 'exact run container or registry scope'
    }
    # An unknown original without a type or name must not compare equal through a missing entry.
    $unknownOriginals = @(Copy-Doc $originals)
    $unknownOriginals[0] = @{ id = "$provider/Microsoft.App/containerApps/not-an-original" }
    Refuses { Assert-VLiteS8Originals $unknownOriginals $managed } 'original ID/type/name'
    $withOriginal = @($plan.resources) + @(@{ id = $originals[0].id; type = $originals[0].type; name = $originals[0].name; parentId = $rg })
    Refuses { Assert-VLiteS8PlanShape $withOriginal $plan.grants $originals } 'original'
    $outside = @($plan.resources) + @(@{ id = "/subscriptions/$subscription/resourceGroups/other/providers/Microsoft.App/jobs/x"; type = 'Microsoft.App/jobs'; name = 'x' })
    Refuses { Assert-VLiteS8PlanShape $outside $plan.grants $originals } 'out-of-group'

    $script:Calls = [Collections.Generic.List[object]]::new()
    $deny = { param($request) $script:Calls.Add($request); throw 'transport forbidden' }
    foreach ($mode in 'ValidateInputs', 'Plan') {
        $result = Invoke-VLiteS8Qualification $mode $manifest $scratch $local $deny
        Assert ($result.azureCalls -eq 0 -and $result.qualification -ceq 'INCOMPLETE') "$mode claimed qualification"
        Assert ($result.status -ceq $(if ($mode -ceq 'Plan') { 'S8_PLAN' } else { 'S8_INPUTS_VALID' })) "$mode refused valid inputs: $($result.reasons -join '; ')"
    }
    Assert ($script:Calls.Count -eq 0) 'Offline mode called transport'
    Refuses { Invoke-VLiteS8Transport ValidateInputs $deny @{ action = 'Inventory' } } 'offline'
    Refuses { Invoke-VLiteS8Transport Plan $deny @{ action = 'Inventory' } } 'offline'
    Assert ($script:Calls.Count -eq 0) 'Offline dispatcher reached injected transport'
    foreach ($mode in 'Run', 'Image') {
        $live = Invoke-VLiteS8Qualification $mode $manifest $scratch $local $deny
        Assert ($live.reasons -contains $script:VLiteS8LiveRefusal) "$mode did not refuse the live campaign"
        Assert ($script:Calls.Count -eq 0 -and $live.azureCalls -eq 0 -and $live.status -ceq 'S8_REFUSED') "$mode touched transport or did not refuse"
    }
    Assert ($script:VLiteS8LiveRefusal -cmatch '\Alive campaign not authorized: it waits for the coordinator go') 'Live refusal wording changed'
    $hostExecutable = (Get-Process -Id $PID).Path
    $entryPoint = Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1'
    # No CLI child can reach Azure: an empty Azure CLI profile has no token to give.
    $savedAzureConfig = $env:AZURE_CONFIG_DIR
    $env:AZURE_CONFIG_DIR = Join-Path $scratch 'no-azure-profile'
    $null = New-Item -ItemType Directory $env:AZURE_CONFIG_DIR
    try {
        foreach ($mode in 'Run', 'Image') {
            $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode $mode)
            Assert ($LASTEXITCODE -eq 1) "CLI $mode refusal did not exit nonzero"
            Assert (($cliLines[0..2] -join "`n") -ceq "S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0") "CLI $mode refusal format changed"
            Assert (($cliLines -join "`n").Contains('live campaign not authorized')) "CLI $mode hid the missing authorization"
        }
        $manifestPath = Join-Path $scratch 'cli-manifest.json'
        [IO.File]::WriteAllText($manifestPath, (ConvertTo-Json -InputObject $manifest -Depth 50), $utf8)
        $cliLines = @(& $hostExecutable -NoProfile -ExecutionPolicy Bypass -File $entryPoint -Mode Postflight -Manifest $manifestPath)
        Assert ($LASTEXITCODE -eq 1) 'CLI Postflight without a ledger did not refuse'
        Assert (($cliLines[0..2] -join "`n") -ceq "S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0") 'CLI Postflight refusal format changed'
        Assert (($cliLines -join "`n").Contains('missing required input: ledger')) 'CLI Postflight hid the missing ledger'
    } finally { $env:AZURE_CONFIG_DIR = $savedAzureConfig }
    $bad = Copy-Doc $manifest; $bad.Remove('candidateSha')
    $refusal = Invoke-VLiteS8Qualification ValidateInputs $bad $scratch $local $deny
    $lines = @(Format-VLiteS8Result $refusal)
    Assert (($lines[0..2] -join "`n") -ceq "S8_REFUSED`nqualification=INCOMPLETE`nazureCalls=0") 'Wrong refusal format'
    Assert ($lines[3] -match '^reasons=\[.*candidateSha.*\]$') 'No explicit refusal reason'

    $script:Inventory = @{ complete = $true; resources = $originals
        groups = @(@{ id = $managed; name = $managedName; tags = @{} }, @{ id = $rg; name = 'vlite-ha-test-20261126'; tags = @{} })
        assignments = @(); routes = @(); safety = @{ environment = 'unchanged' }; sharedReferences = @() }
    $script:Remote = @{}
    $script:DeleteFails = $false
    $transport = {
        param($request)
        $script:Calls.Add($request)
        if ($request.subscriptionId -cne '82506e98-9fdb-41f5-ab67-031005041a26') { throw 'unscoped request' }
        switch ($request.action) {
            Inventory { return (Copy-Doc $script:Inventory) }
            GetExact {
                if ($script:Remote.ContainsKey($request.id)) { return $script:Remote[$request.id] }
                return @{ status = 'Absent'; id = $request.id; settled = $true }
            }
            DeleteExact {
                if ($script:DeleteFails) { throw 'delete failed' }
                $script:Remote.Remove($request.id)
                return @{ status = 'Absent'; id = $request.id; settled = $true }
            }
            default { throw "Unexpected operation $($request.action)" }
        }
    }
    $w0 = $appId.w0
    Refuses { Invoke-VLiteS8Transport Transport $transport @{ action = 'DeleteExact'; id = $originals[0].id } } 'ledger|owned'
    Refuses { Invoke-VLiteS8Transport Transport $transport @{ action = 'DeleteGroup'; id = $rg } } 'broad|unsupported'
    $baseline = Read-VLiteS8Baseline $plan $transport
    Assert ($baseline.resources.Count -eq 7) 'Baseline not retained'
    $cleanInventory = Copy-Doc $script:Inventory
    foreach ($mutation in @(
        { $script:Inventory.resources = @($script:Inventory.resources[0..5]) },
        { $script:Inventory.resources += @{ id = "$provider/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} } },
        { $script:Inventory.resources[0].id += '-foreign'; $script:Inventory.resources[0].name += '-foreign' },
        { $script:Inventory.groups[0].id += '-foreign' },
        { $script:Inventory.resources[0].tags.vliteMeasurement = '' },
        { $script:Inventory.groups[1].tags.vliteMeasurement = 'other' },
        { $script:Inventory.assignments = @(@{ id = "$rg/providers/Microsoft.Authorization/roleAssignments/00000000-0000-0000-0000-000000000001"; scope = $rg }) },
        { $script:Inventory.assignments = @(@{ id = "$($originals[0].id)/providers/Microsoft.Authorization/roleAssignments/00000000-0000-0000-0000-000000000001"; scope = $originals[0].id }) },
        { $script:Inventory.resources[1] = $script:Inventory.resources[0] },
        { $script:Inventory.complete = $false },
        { $script:Inventory.assignments = @(@{ id = "$rg/providers/Microsoft.Authorization/roleAssignments/1"; scope = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26' }) },
        { $script:Inventory.routes = @(@{ name = 'route' }) }
    )) {
        $script:Inventory = Copy-Doc $cleanInventory
        & $mutation
        Refuses { Read-VLiteS8Baseline $plan $transport } 'baseline|inventory|original|tag|grant|duplicate|route|managed'
    }
    # Decision 20(e): only grants at or under the group are in scope; an inherited grant in the
    # inventory means the transport broke that contract.
    foreach ($scope in @("/subscriptions/$subscription", '/', '/providers/Microsoft.Management/managementGroups/mg-fake')) {
        $script:Inventory = Copy-Doc $cleanInventory
        $script:Inventory.assignments = @(@{ scope = $scope
            id = "$($scope.TrimEnd('/'))/providers/Microsoft.Authorization/roleAssignments/$(New-VLiteS8Guid $scope)" })
        Refuses { Read-VLiteS8Baseline $plan $transport } 'inventory grant outside the group \(decision 20e'
    }
    # One canonical spelling on both editions, so hashes and ledger lines never depend on the shell.
    Assert ((ConvertTo-VLiteS8Canonical @{ b = "x<y>'&z"; a = $null; c = @($null, 1, $true); d = "q`"b\s`n`t"; "k<`n" = 1 }) -ceq
        '{"a":null,"b":"x<y>''&z","c":[null,1,true],"d":"q\"b\\s\u000a\u0009","k<\u000a":1}') 'Canonical JSON differs from the edition-independent form'
    Assert ((ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical @{ d = "q`"b\s`n`t<&$([char]0x2028)" })).d -ceq
        "q`"b\s`n`t<&$([char]0x2028)") 'Canonical JSON does not round-trip'
    Assert ((ConvertTo-VLiteS8Canonical $null) -ceq 'null') 'Canonical null is not null'
    $script:Inventory = Copy-Doc $cleanInventory
    $ledger = [Collections.Generic.List[object]]::new()
    $journal = Join-Path $scratch 'ledger.jsonl'
    $persist = New-VLiteS8LedgerWriter $journal
    Refuses { Add-VLiteS8LedgerIntent $plan $ledger $w0 'unflushed' ('f' * 64) $transport } 'flush|persist'
    Assert ($ledger.Count -eq 0) 'Unflushed intent entered ledger'
    $intent = Add-VLiteS8LedgerIntent $plan $ledger $w0 'op-1' ('f' * 64) $transport $persist
    Assert ($intent.result -ceq 'Planned' -and $ledger.Count -eq 1) 'Intent not recorded'
    Assert ((Get-Content -LiteralPath $journal).Length -gt 0) 'Intent not persisted'
    $fields = [string[]]@($intent.Keys)
    [Array]::Sort($fields, [StringComparer]::Ordinal)
    $schemaFields = [string[]]@($script:VLiteS8LedgerFields)
    [Array]::Sort($schemaFields, [StringComparer]::Ordinal)
    Assert (($fields -join ',') -ceq ($schemaFields -join ',')) 'Ledger intent fields and the ledger record schema diverged'
    $script:GuardCalls = [Collections.Generic.List[object]]::new()
    $recordOnly = {
        param($request)
        $script:GuardCalls.Add($request)
        return @{ status = 'Absent'; id = $request.id; settled = $true }
    }
    $baselineIntent = Copy-Doc $intent
    $baselineIntent.result = 'Confirmed'
    $baselineIntent.cleanupState = 'Dispatched'
    $baselineIntent.baseline = $true
    Refuses {
        Invoke-VLiteS8Transport Transport $recordOnly @{ action = 'DeleteExact'; id = $baselineIntent.resourceId } $plan $baselineIntent
    } 'delete is not a dispatched ledger-owned exact ID'
    Assert ($script:GuardCalls.Count -eq 0) 'Baseline intent reached delete transport'
    foreach ($id in @($rg, $managed, '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26',
        '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/foreign/providers/Microsoft.App/jobs/foreign')) {
        foreach ($operation in 'GetExact', 'DeleteExact') {
            Refuses { Invoke-VLiteS8Transport Transport $recordOnly @{ action = $operation; id = $id } $plan $intent } 'exact resource ID required; group/broad operations refused'
            Assert ($script:GuardCalls.Count -eq 0) "$operation reached transport for broad/foreign ID $id"
        }
    }
    Refuses { Add-VLiteS8LedgerIntent $plan $ledger $originals[0].id 'op-2' ('f' * 64) $transport } 'plan|original|owned'
    $intent.result = 'Unknown'
    $script:Remote[$intent.resourceId] = @{ status = 'Unknown'; id = $intent.resourceId; settled = $false }
    $resolved = Resolve-VLiteS8Operation $plan $intent $transport $persist
    Assert ($resolved.result -ceq 'Unknown') 'Unknown create became absent or confirmed'
    $script:Remote.Remove($intent.resourceId)
    $null = Resolve-VLiteS8Operation $plan $intent $transport $persist
    Assert ($intent.result -ceq 'Unknown') '404 after unknown create was treated as settled absence'
    $cleanup = @{ evidenceExported = $true; processesStopped = $true; handlesClosed = $true; pinsSettled = $true
        operationsSettled = $true; evidenceManifestSha256 = $hash; planSha256 = $plan.planSha256 }
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'pending|Unknown|unresolved'
    Assert (@($script:Calls | Where-Object { $_.action -eq 'DeleteExact' }).Count -eq 0) 'Deleted during Unknown'
    $script:Remote[$intent.resourceId] = @{ status = 'Present'; id = $intent.resourceId; settled = $true
        operationId = 'op-1'; planSha256 = $plan.planSha256; bodySha256 = ('f' * 64)
        tags = @{ vliteMeasurement = $plan.runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = $plan.expires } }
    $null = Resolve-VLiteS8Operation $plan $intent $transport $persist
    Assert ($intent.result -ceq 'Confirmed') 'Exact readback not confirmed'
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $null $persist } 'cleanup.*precondition|export'
    foreach ($field in 'evidenceExported', 'processesStopped', 'handlesClosed', 'pinsSettled', 'operationsSettled') {
        $badCleanup = Copy-Doc $cleanup; $badCleanup[$field] = $false
        Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $badCleanup $persist } 'cleanup.*precondition|export'
    }
    $script:Inventory.resources += @{ id = "$provider/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} }
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'foreign'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Inventory.safety.environment = 'changed'
    $beforeDeletes = @($script:Calls | Where-Object { $_.action -ceq 'DeleteExact' }).Count
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'safety|projection'
    Assert (@($script:Calls | Where-Object { $_.action -ceq 'DeleteExact' }).Count -eq $beforeDeletes) 'Deleted through baseline drift'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Inventory.groups += @{ id = "$managed-foreign"; name = "$managedName-foreign"; tags = @{} }
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'managed|group'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:DeleteFails = $true
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'delete failed'
    Assert ($intent.cleanupState -ceq 'Unknown') 'Failed delete was not retained pending'
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'pending|Unknown|unresolved'
    # A separate, known-settled fixture operation is used for successful teardown.
    # No retry of the ambiguous delete above is authorized by a GET alone.
    $intent.cleanupState = 'NotStarted'
    $script:DeleteFails = $false
    $script:Remote[$intent.resourceId].id = $originals[0].id
    Refuses { Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist } 'foreign|identity'
    $script:Remote[$intent.resourceId].id = $intent.resourceId
    Remove-VLiteS8Run $plan $ledger $baseline $transport $cleanup $persist
    Assert ($intent.result -ceq 'Absent') 'Deletion not read-verified'
    $counts = Test-VLiteS8Postflight $plan $baseline $ledger $transport
    Assert ((ConvertTo-VLiteS8Canonical $counts) -ceq '{"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}') 'Postflight did not report 7/0/1/0'
    $unledgered = $w0 + '-unledgered'
    $plan.resources += @{ id = $unledgered; type = 'Microsoft.App/containerApps'; name = 'unledgered'; parentId = $rg }
    $script:Remote[$unledgered] = @{ status = 'Present'; id = $unledgered; settled = $true }
    Refuses { Test-VLiteS8Postflight $plan $baseline $ledger $transport } 'absent|unledgered'
    $plan.resources = @($plan.resources | Where-Object { $_.id -cne $unledgered }); $script:Remote.Remove($unledgered)
    $script:Inventory.safety.environment = 'changed'
    Refuses { Test-VLiteS8Postflight $plan $baseline $ledger $transport } 'safety|projection'
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Inventory.resources += @{ id = "$provider/Microsoft.App/jobs/foreign"; type = 'Microsoft.App/jobs'; name = 'foreign'; tags = @{} }
    Refuses { Test-VLiteS8Postflight $plan $baseline $ledger $transport } 'original|baseline'
    # Planned resources are checked even with an empty ledger (a crash before the first intent).
    $script:Inventory = Copy-Doc $cleanInventory
    $emptyLedger = [Collections.Generic.List[object]]::new()
    $script:Remote[$appId.gw] = @{ status = 'Present'; id = $appId.gw; settled = $true }
    Refuses { Test-VLiteS8Postflight $plan $baseline $emptyLedger $transport } 'planned/unledgered resource or assignment not absent'
    $script:Remote.Remove($appId.gw)
    Assert ((Test-VLiteS8Postflight $plan $baseline $emptyLedger $transport).resources -eq 7) 'Clean postflight with an empty ledger refused'
    foreach ($call in $script:Calls) {
        Assert ($call.action -cin @('Inventory', 'GetExact', 'DeleteExact')) 'Broad operation dispatched'
        if ($call.action -ceq 'DeleteExact') { Assert ($call.id -ceq $w0) 'Broad or foreign delete' }
    }
    $dependentPlan = New-VLiteS8Plan $manifest $scratch
    $dependentLedger = [Collections.Generic.List[object]]::new()
    $dependentCleanup = Copy-Doc $cleanup
    $dependentCleanup.planSha256 = $dependentPlan.planSha256
    $script:Inventory = Copy-Doc $cleanInventory
    $script:Remote = @{}
    $script:DependentCalls = [Collections.Generic.List[object]]::new()
    $script:DependentInnerTransport = $transport
    $dependentTransport = {
        param($request)
        $script:DependentCalls.Add($request)
        & $script:DependentInnerTransport $request
    }
    $containerId = $containerIds['s8-data']
    foreach ($id in $accountId, $containerId) {
        $parentIntent = Add-VLiteS8LedgerIntent $dependentPlan $dependentLedger $id ("dependent-" + $dependentLedger.Count) $hash $dependentTransport $persist
        $script:Remote[$id] = @{ status = 'Present'; id = $id; settled = $true
            operationId = $parentIntent.operationId; planSha256 = $dependentPlan.planSha256
            bodySha256 = $hash; tags = Copy-Doc $parentIntent.tagsExpected }
        $null = Resolve-VLiteS8Operation $dependentPlan $parentIntent $dependentTransport $persist
    }
    $grantId = @($dependentPlan.grants | Where-Object { $_.scope -ceq $containerId })[0].id
    $script:Remote[$grantId] = @{ status = 'Present'; id = $grantId; settled = $true }
    Refuses {
        Remove-VLiteS8Run $dependentPlan $dependentLedger $baseline $dependentTransport $dependentCleanup $persist
    } 'cleanup dependent not confirmed absent; parent retained'
    Assert (@($script:DependentCalls | Where-Object { $_.action -ceq 'GetExact' -and $_.id -ceq $grantId }).Count -gt 0) 'Cleanup did not observe the present dependent grant'
    Assert (@($script:DependentCalls | Where-Object { $_.action -ceq 'DeleteExact' -and $_.id -ceq $containerId }).Count -eq 0) 'Deleted parent container while dependent grant remained present'

    # Postflight mode: read-only over the ARM transport (the fake ARM here), after the input
    # window, with ledger and baseline files bound to the plan.
    $postPlan = New-VLiteS8Plan $manifest $scratch
    $fakeArm = New-VLiteS8FakeArm
    $postOwned = @(foreach ($entry in @($postPlan.resources) + @($postPlan.grants)) { $entry.id })
    $armTransport = New-VLiteS8ArmTransport -Send $fakeArm.Send -OwnedIds $postOwned -RunTokens @($runId) `
        -Sleep { param($Seconds) } -PollSeconds 1 -DeadlineSeconds 5
    $postBaseline = Join-Path $scratch 'post-baseline.json'
    $null = Save-VLiteS8Baseline $postBaseline $postPlan (Read-VLiteS8Baseline $postPlan $armTransport)
    $postLedger = Join-Path $scratch 'post-ledger.jsonl'
    [IO.File]::WriteAllText($postLedger, '', $utf8)
    $clean = Invoke-VLiteS8Qualification Postflight $manifest $scratch $local $armTransport -LedgerPath $postLedger -BaselinePath $postBaseline
    Assert ($clean.status -ceq 'S8_POSTFLIGHT_CLEAN') "Clean postflight refused: $($clean.reasons -join '; ')"
    Assert ($clean.azureCalls -eq $postOwned.Count + 1) "Postflight should read one inventory and GET each planned ID once, made $($clean.azureCalls) calls"
    $postLines = @(Format-VLiteS8Result $clean)
    Assert (($postLines -join "`n") -ceq ("S8_POSTFLIGHT_CLEAN`nqualification=INCOMPLETE`nazureCalls=$($clean.azureCalls)`nreasons=[]`n" +
        'postflight={"managedGroups":1,"resources":7,"roleAssignments":0,"tagged":0}')) "Postflight output wrong: $($postLines -join ' | ')"
    $old = Copy-Doc $manifest
    $old.createdAt = [DateTimeOffset]::UtcNow.AddDays(-2).ToString('o')
    Assert (-not (Test-VLiteS8Inputs $old $scratch $local).Valid) 'A two-day-old manifest passed input validation'
    $oldPlan = New-VLiteS8Plan $old $scratch
    $oldBaseline = Join-Path $scratch 'post-baseline-old.json'
    $null = Save-VLiteS8Baseline $oldBaseline $oldPlan (Read-VLiteS8Baseline $oldPlan $armTransport)
    $late = Invoke-VLiteS8Qualification Postflight $old $scratch $local $armTransport -LedgerPath $postLedger -BaselinePath $oldBaseline
    Assert ($late.status -ceq 'S8_POSTFLIGHT_CLEAN') "Postflight applied the input window: $($late.reasons -join '; ')"
    foreach ($case in @(
        @(@{ BaselinePath = $postBaseline }, 'missing required input: ledger'),
        @(@{ LedgerPath = $postLedger }, 'missing required input: baseline'),
        @(@{ LedgerPath = $postLedger; BaselinePath = $oldBaseline }, 'baseline file is bound to another plan'),
        @(@{ LedgerPath = (Join-Path $scratch 'absent.jsonl'); BaselinePath = $postBaseline }, 'missing ledger file')
    )) {
        $parameters = $case[0]
        $refused = Invoke-VLiteS8Qualification Postflight $manifest $scratch $local $armTransport @parameters
        Assert ($refused.status -ceq 'S8_REFUSED' -and ($refused.reasons -join '; ') -match $case[1] -and $refused.azureCalls -eq 0) "Postflight did not refuse before Azure: $($case[1])"
    }
    $pendingLedger = Join-Path $scratch 'post-pending.jsonl'
    $pendingIntents = [Collections.Generic.List[object]]::new()
    $null = Add-VLiteS8LedgerIntent $postPlan $pendingIntents $appId.w0 'post-op-1' ('f' * 64) $armTransport (New-VLiteS8LedgerWriter $pendingLedger)
    $pending = Invoke-VLiteS8Qualification Postflight $manifest $scratch $local $armTransport -LedgerPath $pendingLedger -BaselinePath $postBaseline
    Assert ($pending.status -ceq 'S8_REFUSED' -and ($pending.reasons -join '; ') -match 'cleanup ledger not confirmed absent') 'An unresolved ledger passed postflight'
    Add-VLiteS8FakeArmItem $fakeArm $appId.gw 'Microsoft.App/containerApps' @{ name = "vha-s8-$runId-gw"; location = 'westus2'; tags = @{}; properties = @{} }
    $leftover = Invoke-VLiteS8Qualification Postflight $manifest $scratch $local $armTransport -LedgerPath $postLedger -BaselinePath $postBaseline
    Assert ($leftover.status -ceq 'S8_REFUSED' -and ($leftover.reasons -join '; ') -match 'not absent' -and $leftover.azureCalls -gt 0) 'A leftover run app passed postflight'
    Assert (@($fakeArm.Requests | Where-Object { $_.method -cne 'GET' }).Count -eq 0) 'Postflight wrote to ARM'
    Write-Output "qualify-disposable-writer: $script:Checks checks passed"
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
