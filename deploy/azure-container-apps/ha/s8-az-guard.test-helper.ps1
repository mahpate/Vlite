# T2-2(b) (coordinator, batch 73): every S8 suite runs with an empty Azure CLI profile, so the CLI has no token to give,
# and without CLI telemetry, so it leaves no process behind. The suite's last check is that the profile is still empty.
# The Azure CLI writes its profile files on any run, so an empty profile at the end means no case ran it. That covers a
# case in process, where every live default refuses unless the command line set the live switch (VLiteS8Live,
# qualify-disposable-writer.ps1). It also covers a child process the suite started, where the command line is live.
# qualify-disposable-writer.test.ps1 keeps its own guard, which this one follows.
#
# Guards nest. A suite started by a guarded suite (a mutant's child, for one) inherits its parent's profile and shares
# it while it is still empty, so the CLI running in the child also fails the parent's last check: a killed mutant can't
# hide that it ran the CLI. Only the guard that made a profile removes it. An inherited profile that is not empty, or is
# not a guard's, is never shared; the suite then gets a new one.

function Enter-VLiteS8AzGuard {
    $guard = @{ config = $env:AZURE_CONFIG_DIR; telemetry = $env:AZURE_CORE_COLLECT_TELEMETRY; empty = ''; owned = $true }
    $inherited = [string]$guard.config
    $leaf = [IO.Path]::GetFileName($inherited)
    if ($leaf -cmatch '\Avlite-s8-az-[0-9a-f]{32}\z' -and
        [string]::Equals($inherited, [IO.Path]::Combine([IO.Path]::GetTempPath(), $leaf), [StringComparison]::Ordinal) -and
        [IO.Directory]::Exists($inherited) -and @([IO.Directory]::GetFileSystemEntries($inherited)).Count -eq 0) {
        $guard.empty = $inherited
        $guard.owned = $false
    } else {
        $guard.empty = [IO.Path]::Combine([IO.Path]::GetTempPath(), 'vlite-s8-az-' + [guid]::NewGuid().ToString('N'))
        $null = [IO.Directory]::CreateDirectory($guard.empty)
    }
    $env:AZURE_CONFIG_DIR = $guard.empty
    $env:AZURE_CORE_COLLECT_TELEMETRY = 'false'
    return $guard
}

function Exit-VLiteS8AzGuard($Guard) {
    # Called just before the suite reports success. It restores the caller's profile and telemetry setting in every case.
    # It removes the profile only if it made it and the profile is still empty; otherwise the profile stays, as evidence
    # or for the guard that made it, and a profile that is not empty makes the call refuse with the files the CLI wrote.
    $ran = @(if ([IO.Directory]::Exists($Guard.empty)) { [IO.Directory]::GetFileSystemEntries($Guard.empty, '*', [IO.SearchOption]::AllDirectories) })
    $env:AZURE_CONFIG_DIR = $Guard.config
    $env:AZURE_CORE_COLLECT_TELEMETRY = $Guard.telemetry
    if ($ran.Count -gt 0) { throw "a case ran the Azure CLI: $($ran -join ', ')" }
    if ($Guard.owned -and [IO.Directory]::Exists($Guard.empty)) { [IO.Directory]::Delete($Guard.empty, $false) }
}