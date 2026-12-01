#Requires -Version 7.2
# Shared offline test helper (dot-sourced by the secret-*.test.ps1 files); never used in production.
# A test-only stand-in for `vlite-server tenant-deployment archive-target`: it records its argv and
# prints response.json (or fails) so the PowerShell consumer is exercised without a store.
function New-TestArchiveAuthority([string]$Root) {
    $stubDir = Join-Path $Root ('archive-stub-' + [Guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($stubDir) | Out-Null
    $stub = Join-Path $stubDir 'vlite-server.ps1'
    Set-Content -LiteralPath $stub -Value @'
Add-Content -LiteralPath (Join-Path $PSScriptRoot 'calls.txt') -Value ($args -join ' ')
if ((Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'mode.txt')).Trim() -ceq 'fail') { exit 1 }
Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'response.json')
'@
    Set-Content -LiteralPath (Join-Path $stubDir 'mode.txt') -Value 'ok'
    $binding = [ordered]@{
        deployment_id = 'test-ha'; tenant_id = 'a' * 32; operation_id = 'b' * 32; request_digest = 'c' * 64; generation = 1
        account = 'teststorage'; container = 'test-data'; coordination_container = 'test-coordination'
        prefix = 'test/tenant/'
        writer_identities = @([ordered]@{ client_id = 'test-writer-client'; resource_id = '/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.ManagedIdentity/userAssignedIdentities/test-writer' })
        # The same record's reader control projection: isolated containers, never the archive's.
        control_projection = [ordered]@{
            account = 'teststorage'; container = 'test-reader-control'
            coordination_container = 'test-reader-control-coordination'; prefix = 'test/tenant/'
        }
    }
    $handle = @{
        Dir = $stubDir
        Binding = $binding
        Authority = @{
            ServerPath = $stub; TargetFile = '/run/vlite/control-target.json'
            Object = 'control.json'; AdminDir = (Join-Path $stubDir 'admin')
        }
    }
    Set-TestArchiveResponse $handle $binding
    $handle
}

function Set-TestArchiveResponse($Handle, $Binding) {
    $text = [ordered]@{ archive_target = $Binding } | ConvertTo-Json -Depth 10 -Compress
    Set-Content -LiteralPath (Join-Path $Handle.Dir 'response.json') -Value $text -NoNewline
}

function Get-TestArchiveCalls($Handle) {
    $path = Join-Path $Handle.Dir 'calls.txt'
    if (Test-Path -LiteralPath $path) { @(Get-Content -LiteralPath $path) } else { @() }
}
