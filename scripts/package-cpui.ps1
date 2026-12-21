#Requires -Version 7.0
param(
    [ValidateSet('x64','arm64')][string]$Architecture='x64',
    [switch]$Offline
)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$manifest=Join-Path $root 'src-tauri/Cargo.toml'
$target=if ($Architecture -eq 'x64') {'x86_64-pc-windows-msvc'} else {'aarch64-pc-windows-msvc'}
$targetDir=Join-Path $root 'src-tauri/target'
$version=(Select-String -LiteralPath $manifest -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$base="tunneldesk-v$version-windows-$Architecture"
$output=Join-Path $root "artifacts/cpui/v$version/$Architecture"
$flags=$env:CARGO_ENCODED_RUSTFLAGS
try {
    # Set an explicit target to keep the static CRT flag off build scripts and proc macros.
    $env:CARGO_ENCODED_RUSTFLAGS=(@($flags,'-Ctarget-feature=+crt-static') | Where-Object { $_ }) -join [char]31
    $arguments=@('build','--locked','--release','--no-default-features','--features','cpui-ui','--bin','tunneldesk-cpui','--target',$target,'--target-dir',$targetDir,'--manifest-path',$manifest)
    if ($Offline) { $arguments+='--offline' }
    & cargo @arguments
    if ($LASTEXITCODE) { throw 'CPUI build failed.' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS=$flags
}
$source=Join-Path $targetDir "$target/release/tunneldesk-cpui.exe"
$pe=[IO.File]::ReadAllBytes($source)
$offset=[BitConverter]::ToInt32($pe,60)
$machine=if ($Architecture -eq 'x64') {0x8664} else {0xaa64}
if ([BitConverter]::ToUInt16($pe,$offset+4) -ne $machine) {throw 'Unexpected PE architecture.'}
if ([BitConverter]::ToUInt16($pe,$offset+92) -ne 2) {throw 'Expected a Windows GUI application.'}
$binary=[Text.Encoding]::ASCII.GetString($pe)
if ($binary -notmatch 'requireAdministrator') { throw 'UAC manifest is missing.' }
if ($binary -match '(?i)\x00(?:VCRUNTIME140(?:_1)?|WebView2Loader|coreclr|Microsoft\.UI\.Xaml)\.dll\x00') {throw 'Unexpected runtime dependency.'}
New-Item -ItemType Directory -Path $output -Force | Out-Null
$exe=Join-Path $output 'TunnelDesk.exe'
$zip=Join-Path $output "$base-portable.zip"
$setup=Join-Path $output "$base-setup.exe"
Copy-Item -LiteralPath $source -Destination $exe -Force
Compress-Archive -LiteralPath $exe,(Join-Path $root 'LICENSE'),(Join-Path $root 'docs/cpui.md') -DestinationPath $zip -Force
$archive=[IO.Compression.ZipFile]::OpenRead($zip)
try {
    $stream=$archive.GetEntry('TunnelDesk.exe').Open()
    try { $digest=(Get-FileHash -InputStream $stream -Algorithm SHA256).Hash } finally { $stream.Dispose() }
    if ($digest -ne (Get-FileHash -LiteralPath $source).Hash) { throw 'Archive verification failed.' }
} finally { $archive.Dispose() }
& (Join-Path $PSScriptRoot 'build-cpui-installer.ps1') -Architecture $Architecture -Version $version -Executable $exe -Output $setup
Get-FileHash -LiteralPath $exe,$zip,$setup -Algorithm SHA256 | ForEach-Object {
    "$($_.Hash.ToLowerInvariant())  $(Split-Path $_.Path -Leaf)"
} | Set-Content -LiteralPath (Join-Path $output 'SHA256SUMS.txt') -Encoding ascii
Get-Item -LiteralPath $exe,$zip,$setup | Select-Object FullName,Length
