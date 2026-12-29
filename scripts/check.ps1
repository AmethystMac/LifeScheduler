# Runs every check that must pass before a change is done: format, lint, tests, script tests.
# Usage: ./scripts/check.ps1   (from the repository root)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

$steps = @(
    @('fmt', '--all', '--check'),
    @('clippy', '--workspace', '--all-targets', '--', '-D', 'warnings'),
    @('test', '--workspace')
)

foreach ($step in $steps) {
    Write-Host "==> cargo $($step -join ' ')" -ForegroundColor Cyan
    & cargo @step
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAILED: cargo $($step -join ' ')" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

Write-Host '==> scripts/measure.tests.ps1' -ForegroundColor Cyan
& (Join-Path $PSScriptRoot 'measure.tests.ps1')
if ($LASTEXITCODE -ne 0) {
    Write-Host 'FAILED: scripts/measure.tests.ps1' -ForegroundColor Red
    exit $LASTEXITCODE
}

Write-Host 'All checks passed.' -ForegroundColor Green
