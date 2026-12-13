$ErrorActionPreference = "SilentlyContinue"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$listening = Get-NetTCPConnection -LocalPort 50124 -State Listen -ErrorAction SilentlyContinue
if ($listening) {
  exit 0
}
$log = Join-Path $root "guard.log"
"$(Get-Date -Format o) 50124 is down; starting" | Add-Content -Path $log -Encoding utf8
& (Join-Path $root "start-bg.ps1") *>> $log
