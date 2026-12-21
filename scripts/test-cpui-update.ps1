#Requires -Version 7.0
param([switch]$Offline)
# All test signing materials are temporary. This script never uses release credentials.
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$target=Join-Path $root 'src-tauri/target'
$id='signing-'+[guid]::NewGuid().ToString('N')
$fixture=Join-Path $target $id
$key=Join-Path $fixture 'test.key'
$version=(Get-Content -LiteralPath (Join-Path $root 'package.json') -Raw | ConvertFrom-Json).version
$old=@{}
foreach ($name in 'TAURI_SIGNING_PRIVATE_KEY','TAURI_SIGNING_PRIVATE_KEY_PATH','TAURI_SIGNING_PRIVATE_KEY_PASSWORD','CPUI_TEST_PUBLIC_KEY','CPUI_ARTIFACT_ARCH','CPUI_ARTIFACT_DIR') {
    $old[$name]=[Environment]::GetEnvironmentVariable($name)
}
New-Item -ItemType Directory -Path $fixture | Out-Null
try {
    $env:TAURI_SIGNING_PRIVATE_KEY=$null
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD='disposable-test'
    & node (Join-Path $root 'node_modules/@tauri-apps/cli/tauri.js') signer generate --ci -p disposable-test -w $key | Out-Null
    if ($LASTEXITCODE) { throw 'Failed to generate test key.' }
    $env:TAURI_SIGNING_PRIVATE_KEY_PATH=$key
    $env:CPUI_TEST_PUBLIC_KEY="$key.pub"
    $env:CPUI_ARTIFACT_DIR=$fixture
    $env:CPUI_ARTIFACT_ARCH='x64'
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $fixture "tunneldesk-v$version-windows-x64-setup.exe")
    & (Join-Path $PSScriptRoot 'sign-cpui.ps1') -Directory $fixture -Architecture x64
    $env:TAURI_SIGNING_PRIVATE_KEY_PATH=$null
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD=$null
    $opts=@('test','--locked','--manifest-path',(Join-Path $root 'src-tauri/Cargo.toml'),'--lib')
    if ($Offline) { $opts+='--offline' }
    & cargo @opts verify_signed_windows_artifacts -- --ignored
    if ($LASTEXITCODE) { throw 'Update verification failed.' }
} finally {
    foreach ($entry in $old.GetEnumerator()) { [Environment]::SetEnvironmentVariable($entry.Key,$entry.Value) }
    $resolved=(Resolve-Path -LiteralPath $fixture).Path
    if ($resolved -eq (Join-Path (Resolve-Path -LiteralPath $target).Path $id) -and !(Get-Item -LiteralPath $resolved).LinkType) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
