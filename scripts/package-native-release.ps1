# Assemble a native release zip for Windows.
# Usage: .\scripts\package-native-release.ps1 -Version 0.2.6 -OutDir .\dist
# Expects prior: cargo build -p svg3dx-ffi-c --release, cmake dump_json Release.
param(
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][string]$OutDir
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root "target" }

$Stage = Join-Path $OutDir "stage"
$ZipName = "svg3dx-core-v$Version-windows-x64.zip"
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force -Path (Join-Path $Stage "include"), (Join-Path $Stage "lib"), (Join-Path $Stage "bin") | Out-Null

Copy-Item (Join-Path $Root "cpp\include\svg3dx.h") (Join-Path $Stage "include\")
$Dll = Join-Path $TargetDir "release\svg3dx_core.dll"
$Implib = Join-Path $TargetDir "release\svg3dx_core.dll.lib"
if (-not (Test-Path $Dll)) { throw "Missing $Dll" }
Copy-Item $Dll (Join-Path $Stage "bin\")
if (Test-Path $Implib) {
  Copy-Item $Implib (Join-Path $Stage "lib\svg3dx_core.dll.lib")
} else {
  Write-Warning "Import lib not found: $Implib (DLL-only package)"
}

$DumpCandidates = @(
  (Join-Path $Root "cpp\build\Release\dump_json.exe"),
  (Join-Path $Root "cpp\build\dump_json.exe")
)
$Dump = $DumpCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $Dump) { throw "dump_json.exe not found under cpp/build" }
Copy-Item $Dump (Join-Path $Stage "bin\dump_json.exe")

@"
svg3dx-core v$Version — Windows x64 native C ABI

Contents:
  include/svg3dx.h
  bin/svg3dx_core.dll
  lib/svg3dx_core.dll.lib
  bin/dump_json.exe

Smoke:
  .\bin\dump_json.exe path\to\file.svg3dx --dll .\bin\svg3dx_core.dll

Toolchain: $(if ($env:TOOLCHAIN_NOTE) { $env:TOOLCHAIN_NOTE } else { "unspecified" })

Docs: https://github.com/xiaohunqupo/svg3dx-core
crates.io: https://crates.io/crates/svg3dx-core
"@ | Set-Content -Encoding utf8 (Join-Path $Stage "README.txt")

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$ZipPath = Join-Path $OutDir $ZipName
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path (Join-Path $Stage "*") -DestinationPath $ZipPath
Write-Host "Wrote $ZipPath"
