#Requires -Version 7.0
# This test never runs the client or writes to the product's registry key.
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$id='installer-'+[guid]::NewGuid().ToString('N')
$target=Join-Path $root 'src-tauri/target'
$fixture=Join-Path $target $id
$app=Join-Path $fixture 'app'
$key="HKCU:\Software\TunnelDesk-Installer-Test-$id"
$setup=Join-Path $fixture 'tunneldesk-test.exe'
$installed=Join-Path $app 'tunneldesk.exe'
$uninstall=Join-Path $app 'uninstall.exe'
$menu=Join-Path $fixture 'menu.lnk'
$sentinel=Join-Path $app 'retain-my-file.txt'
$source=Join-Path $fixture 'payload.exe'
$builder=Join-Path $PSScriptRoot 'build-cpui-installer.ps1'
function Invoke-Fixture([string]$Program,[string]$Arguments,[int]$Expected=0) {
    $p=Start-Process -FilePath $Program -WorkingDirectory $fixture -WindowStyle Hidden -ArgumentList $Arguments -PassThru
    if (!$p.WaitForExit(45000)) { throw 'Fixture timed out.' }
    if ($p.ExitCode -ne $Expected) { throw "Expected $Expected, got $($p.ExitCode) from $Program." }
}
function Assert-Installed([string]$Version) {
    if (!(Test-Path -LiteralPath $menu) -or !(Test-Path -LiteralPath $uninstall) -or
        (Get-ItemPropertyValue -LiteralPath $key -Name DisplayVersion) -ne $Version -or
        (Get-FileHash -LiteralPath $source).Hash -ne (Get-FileHash -LiteralPath $installed).Hash) {
        throw "Invalid installation of $Version."
    }
}
New-Item -ItemType Directory -Path $fixture | Out-Null
try {
    $old=Join-Path $fixture 'old.exe'
    Set-Content -LiteralPath $source -Value 'old executable'
    & $builder -Architecture x64 -Version '0.1.24' -Executable $source -Output $old -TestRoot $fixture
    Invoke-Fixture $old '/S'
    Assert-Installed '0.1.24'
    Set-Content -LiteralPath $sentinel -Value 'keep me'
    Set-Content -LiteralPath $source -Value 'CPUI replacement'
    & $builder -Architecture x64 -Version '0.2.0' -Executable $source -Output $setup -TestRoot $fixture
    # Exercise the legacy Tauri flags while the old executable is still locked.
    $handle=[IO.File]::OpenRead($installed)
    try {
        $p=Start-Process -FilePath $setup -ArgumentList '/P /R /UPDATE /ARGS' -WorkingDirectory $fixture -WindowStyle Hidden -PassThru
        Start-Sleep -Milliseconds 800
        if ($p.HasExited) { throw 'Installer failed to wait for a locked application.' }
    } finally { $handle.Dispose() }
    if (!$p.WaitForExit(45000) -or $p.ExitCode) { throw 'Upgrade failed.' }
    Assert-Installed '0.2.0'
    Invoke-Fixture $old '/S' 3
    Assert-Installed '0.2.0'
    Invoke-Fixture $uninstall "/S _?=$app"
    if ((Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $menu) -or (Test-Path -LiteralPath $installed) -or
        (Get-Content -LiteralPath $sentinel) -ne 'keep me') { throw 'Uninstall failed.' }
    Write-Output 'PASS: install, locked Tauri-style upgrade, downgrade rejection, uninstall and file retention'
} finally {
    if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key -Force }
    $resolved=(Resolve-Path -LiteralPath $fixture).Path
    if ($resolved -eq (Join-Path (Resolve-Path -LiteralPath $target).Path $id) -and
        !(Get-Item -LiteralPath $resolved).LinkType) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
