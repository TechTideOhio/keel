#!/usr/bin/env pwsh
# keel: TideOS Eval Kit Tool 6 runner wrapper

$ErrorActionPreference = "Stop"
$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path

$BinRelease = Join-Path $ScriptDir "target\release\keel.exe"
$BinDebug = Join-Path $ScriptDir "target\debug\keel.exe"

if (Test-Path $BinRelease) {
    & $BinRelease @args
    exit $LASTEXITCODE
}

if (Test-Path $BinDebug) {
    & $BinDebug @args
    exit $LASTEXITCODE
}

Write-Host "keel binary not found. Building release..." -ForegroundColor Yellow
cargo build --manifest-path (Join-Path $ScriptDir "Cargo.toml") --release
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

& $BinRelease @args
exit $LASTEXITCODE
