# Atomic swap of the tabbit2api front door with the staged build.
#
#   powershell -File tools\swap-front-door.ps1            # swap, verify, rollback on failure
#   powershell -File tools\swap-front-door.ps1 -DryRun    # only print what would happen
#
# Downtime is the stop+start window (a couple of seconds). Any request in flight at that
# moment fails; the gateway itself has no other external state. The old exe is kept as
# tabbit2api-rust.exe.bak-<timestamp> and restored automatically if /v1/models does not
# answer within 30 s.
param(
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$current = Join-Path $root 'rust\app\target\release\tabbit2api-rust.exe'
$staged = Join-Path $root 'rust\app\target-staging\release\tabbit2api-rust.exe'
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$backup = "$current.bak-$stamp"

if (-not (Test-Path $staged)) { throw "staged build missing: $staged" }
$key = 'sk-tabbit-local'
$secrets = Join-Path $root 'tabbit.secrets.ps1'
if (Test-Path $secrets) { . $secrets; if ($env:TABBIT_API_KEY) { $key = $env:TABBIT_API_KEY } }

function Healthy {
    param([int]$TimeoutSec = 30)
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        try {
            $res = Invoke-RestMethod -Uri 'http://127.0.0.1:50124/v1/models' -Headers @{ authorization = "Bearer $key" } -TimeoutSec 3
            if ($res -and $res.object -eq 'list') { return $true }
        } catch { Start-Sleep -Milliseconds 500 }
    }
    return $false
}

Write-Output "current=$current"
Write-Output "staged=$staged"
if ($DryRun) { Write-Output "dry run: would stop 50124, back up to $backup, copy staged, run start-bg.ps1, verify /v1/models"; exit 0 }

if (-not (Healthy -TimeoutSec 5)) { Write-Output 'warning: current front door is not healthy before the swap' }

Stop-Process -Id (Get-NetTCPConnection -LocalPort 50124 -State Listen -ErrorAction SilentlyContinue | Select-Object -ExpandProperty OwningProcess -Unique) -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 600
Copy-Item $current $backup -Force
Copy-Item $staged $current -Force
Start-Process powershell -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $root 'start-bg.ps1')) -WindowStyle Hidden

if (Healthy) {
    Write-Output "swap ok; new exe sha256=$((Get-FileHash $current -Algorithm SHA256).Hash.ToLower())"
    exit 0
}

Write-Output 'health check failed, rolling back'
Stop-Process -Id (Get-NetTCPConnection -LocalPort 50124 -State Listen -ErrorAction SilentlyContinue | Select-Object -ExpandProperty OwningProcess -Unique) -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 600
Copy-Item $backup $current -Force
Start-Process powershell -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',(Join-Path $root 'start-bg.ps1')) -WindowStyle Hidden
if (Healthy) { Write-Output 'rollback ok'; exit 2 }
Write-Output 'rollback also unhealthy; inspect gateway.log'
exit 3
