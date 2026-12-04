$ErrorActionPreference = 'Stop'
. (Join-Path (Split-Path -Parent $PSScriptRoot) 'deploy\azure-container-apps\ha\s8-c4-evidence.ps1')
$runId = '5e7a1c0d9b2f'
$candidate = 'c4f1d00dc4f1d00dc4f1d00dc4f1d00dc4f1d00d'
$ids = Get-VLiteS8RunIds $runId
$receipt = [ordered]@{ schema = 'vlite.s8-image-receipt/3'; runId = $runId; candidateSha = $candidate
    registryId = $ids.registry; loginServer = $ids.loginServer; repository = $script:VLiteS8ImageRepository
    tag = $candidate; digest = ('sha256:' + ('d1' * 32)); platform = 'linux/amd64'; dockerfile = 'Dockerfile'
    target = $script:VLiteS8DockerTarget; buildArgs = @(); buildRunId = 'cb1'; builtAt = '2026-12-04T12:00:00.0000000+00:00'
    phase1PlanSha256 = ('a1' * 32); registryOperationId = (Get-VLiteS8OperationId @{ type = 'Microsoft.ContainerRegistry/registries' })
    registryBodySha256 = ('e2' * 32); registryTags = [ordered]@{ vliteMeasurement = $runId; vliteMeasurementOwner = 'ha-harness'; vliteMeasurementExpires = '2026-12-05T12:00:00Z' }
    baselineSha256 = ('f3' * 32); binary_sha256 = ('b7' * 32); binary_run_id = 'cb2' }
$text = ConvertTo-VLiteS8C4Canonical $receipt
$bytes = [Text.Encoding]::ASCII.GetBytes($text)
[IO.File]::WriteAllBytes($args[0], $bytes)
"fields=$(@($receipt.Keys).Count) bytes=$($bytes.Length) sha256=$(Get-VLiteS8Sha256 $bytes)"
"legacy-canonical-equal=$([string]::Equals((ConvertTo-VLiteS8Canonical $receipt), $text, [StringComparison]::Ordinal))"
$text

