#Requires -Version 7.0
# Run the unprivileged debug client with an isolated, disabled profile.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = (Resolve-Path -LiteralPath (Join-Path $root 'src-tauri/target/debug/tunneldesk-cpui.exe')).Path
if (Get-Process -Name 'tunneldesk','tunneldesk-cpui' -ErrorAction SilentlyContinue) {
    throw 'An existing TunnelDesk session is active.'
}
$target = (Resolve-Path -LiteralPath (Join-Path $root 'src-tauri/target')).Path
$id = 'cpui-smoke-' + [guid]::NewGuid().ToString('N')
$fixture = Join-Path $target $id
$dir = Join-Path $fixture 'TunnelDesk'
New-Item -ItemType Directory -Path $dir | Out-Null
$settings = @{
    schemaVersion=2; currentProfileId=$id; currentTunnelId=$id
    behavior=@{ closeAction='exit'; autoStartProfile=$false; autoRepairOnStart=$false; cleanupOnExit=$false; startMinimized=$false }
    tunnels=@(@{ id=$id;name='Fixture';enabled=$false;ssh=@{
        host='';port=22;username='';authMethod='agent';identityFile='';passwordCredentialKey=''
        keyPassphraseCredentialKey='';serverAliveInterval=30;serverAliveCountMax=3
    }})
}
$profiles = @{schemaVersion=2;profiles=@(@{id=$id;name='Isolated fixture';enabled=$false;services=@()})}
$settings | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $dir 'settings.json') -Encoding utf8NoBOM
$profiles | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $dir 'profiles.json') -Encoding utf8NoBOM
$before = Get-FileHash -LiteralPath (Join-Path $dir 'settings.json'),(Join-Path $dir 'profiles.json')
$prior = $env:APPDATA
$priorLog = $env:RUST_LOG
$process = $null
try {
    $env:APPDATA = $fixture
    $env:RUST_LOG = 'info'
    $process = Start-Process -FilePath $exe -WorkingDirectory $fixture -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $fixture 'stderr.log')
    $env:APPDATA = $prior
    $env:RUST_LOG = $priorLog
    $deadline = [datetime]::UtcNow.AddSeconds(10)
    do {
        Start-Sleep -Milliseconds 300
        $process.Refresh()
        $log = Get-ChildItem -LiteralPath (Join-Path $dir 'logs') -Filter 'tunneldesk.log*' -ErrorAction SilentlyContinue
        $ready = $log -and (Select-String -LiteralPath $log[0].FullName -Pattern 'Status refresh completed' -Quiet)
    } until ($process.HasExited -or ($ready -and $process.MainWindowHandle) -or [datetime]::UtcNow -ge $deadline)
    if ($process.HasExited -or !$ready -or !$process.MainWindowHandle) { throw 'Window or backend failed to initialize.' }
    Start-Sleep -Milliseconds 1000
    $process.Refresh()
    if (!$process.Responding -or $process.MainWindowTitle -ne 'TunnelDesk') { throw 'Window did not respond.' }
    if ($process.Modules.ModuleName -match '^(coreclr|Microsoft.UI.Xaml|WebView2Loader)\.dll$') { throw 'Unexpected UI runtime.' }
    Write-Output "Window ready, backend ready, PID $($process.Id)"
    if (!$process.CloseMainWindow() -or !$process.WaitForExit(12000) -or $process.ExitCode -ne 0) { throw 'Normal window shutdown failed.' }
    foreach ($file in $before) {
        if ((Get-FileHash -LiteralPath $file.Path).Hash -ne $file.Hash) {throw 'Changed fixture configuration.'}
    }
    Write-Output 'Window closed normally. Both configuration files remained unchanged.'
} catch {
    Write-Output "Exited=$($process.HasExited), code=$($process.ExitCode), handle=$($process.MainWindowHandle), ready=$ready"
    Get-ChildItem -LiteralPath (Join-Path $dir 'logs') -Filter 'tunneldesk.log*' -ErrorAction SilentlyContinue | ForEach-Object { Get-Content -LiteralPath $_.FullName -Tail 8 }
    Get-Content -LiteralPath (Join-Path $fixture 'stderr.log') -Tail 12 -ErrorAction SilentlyContinue
    throw
} finally {
    $env:APPDATA = $prior
    $env:RUST_LOG = $priorLog
    if ($process -and !$process.HasExited -and $process.Path -eq $exe) {
        $process.Kill()
        $process.WaitForExit()
    }
    $absolute = (Resolve-Path -LiteralPath $fixture).ProviderPath
    if ((Split-Path $absolute -Parent) -eq $target -and (Split-Path $absolute -Leaf) -eq $id -and !(Get-Item -LiteralPath $absolute -Force).LinkType -and !(Get-ChildItem -LiteralPath $absolute -Force -Recurse -Attributes ReparsePoint)) {
        Remove-Item -LiteralPath $absolute -Recurse -Force
    }
}
