#Requires -Version 7.0
# Supply the Tauri signing key only to this step. No key material is embedded in the client.
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [Parameter(Mandatory)][string]$Directory
)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$version=(Get-Content -LiteralPath (Join-Path $root 'package.json') -Raw | ConvertFrom-Json).version
$cli=Join-Path $root 'node_modules/@tauri-apps/cli/tauri.js'
$setup=Get-Item -LiteralPath (Join-Path $Directory "tunneldesk-v$version-windows-$Architecture-setup.exe")
if (!$env:TAURI_SIGNING_PRIVATE_KEY -and !$env:TAURI_SIGNING_PRIVATE_KEY_PATH) { throw 'Missing update signing key.' }
function New-UpdateSignature([string]$File) {
    & node $cli signer sign $File | Out-Null
    if ($LASTEXITCODE) { throw 'Tauri signing failed.' }
    $sig=(Get-Content -LiteralPath "$File.sig" -Raw).Trim()
    if (!$sig) { throw 'Empty Tauri signature.' }
    return $sig
}
# Tauri 0.1.x clients require a detached signature on the original NSIS file.
$null=New-UpdateSignature $setup.FullName
$metadata=[ordered]@{
    product='tunneldesk-cpui'
    version=$version
    arch=$Architecture
    size=$setup.Length
    sha256=(Get-FileHash -LiteralPath $setup.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
}
$payload=Join-Path $Directory "cpui-windows-$Architecture.payload"
$metadata | ConvertTo-Json -Compress | Set-Content -LiteralPath $payload -Encoding utf8NoBOM -NoNewline
$signature=New-UpdateSignature $payload
$envelope=[ordered]@{
    payload=[Convert]::ToBase64String([IO.File]::ReadAllBytes($payload))
    signature=$signature
}
$envelope | ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $Directory "cpui-windows-$Architecture.json") -Encoding utf8NoBOM
