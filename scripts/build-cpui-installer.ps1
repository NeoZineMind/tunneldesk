#Requires -Version 7.0
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$Output,
    [string]$TestRoot
)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$candidates=@(
    (Join-Path $root '.tools/nsis-3.13/makensis.exe')
    (Get-Command makensis.exe -ErrorAction SilentlyContinue).Source
    (Join-Path ${env:ProgramFiles(x86)} 'NSIS/makensis.exe')
    (Join-Path $env:ProgramFiles 'NSIS/makensis.exe')
)
$compiler=$candidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
if (!$compiler) { throw 'Install NSIS 3 (choco install nsis), or add makensis.exe to PATH.' }
$options=@('/V2','/WX','/INPUTCHARSET','UTF8',"/DVERSION=$Version","/DARCH=$Architecture",
    "/DEXE=$((Resolve-Path -LiteralPath $Executable).Path)","/DOUTPUT=$([IO.Path]::GetFullPath($Output))")
if ($TestRoot) {
    $id=Split-Path -Leaf $TestRoot
    if ($id -notmatch '^installer-[0-9a-f]{32}$') {throw 'Invalid installer fixture ID.'}
    $options+=@("/DTEST_ROOT=$TestRoot","/DTEST_ID=$id")
}
& $compiler @options (Join-Path $root 'src-tauri/windows/cpui.nsi')
if ($LASTEXITCODE -or !(Test-Path -LiteralPath $Output -PathType Leaf)) {throw 'NSIS build failed.'}
