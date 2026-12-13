# Pre-flight the staged front door on an alternate port without touching 50124.
param([int]$Port = 50224)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'rust\app\target-staging\release\tabbit2api-rust.exe'
$state = Join-Path $env:TEMP 'tabbit2api-preflight'
New-Item -ItemType Directory -Force $state | Out-Null

$env:TABBIT_EXECUTABLE = Join-Path $env:LOCALAPPDATA "Tabbit Browser\Application\Tabbit Browser.exe"
$env:TABBIT_USER_DATA_DIR = Join-Path $env:LOCALAPPDATA "Tabbit Browser\User Data"
$env:TABBIT_WEB_ORIGIN = "https://web.tabbit.com"
$env:TABBIT_ALLOWED_MODELS = "Default,GLM-5.3-Flash,MiniMax-M4"
$env:TABBIT_LEAN_PROMPT = "0"
$env:TABBIT_PROMPT_TARGET_CHARS = "20000"
$env:TABBIT_PROMPT_MAX_CHARS = "20000"
$env:TABBIT_ATTACHMENT_PROMPT_TARGET_CHARS = "6000"
$env:TABBIT_ATTACHMENT_PROMPT_MAX_CHARS = "8000"
$env:TABBIT_CONTEXT_SECTION_CHARS = "6000"
$env:TABBIT_RECENT_MESSAGE_COUNT = "12"
$env:TABBIT_TOOL_RESULT_CHARS = "0"
$env:TABBIT_TOOL_DESCRIPTION_CHARS = "200"
$env:TABBIT_TOOL_SCHEMA_DESCRIPTION_CHARS = "120"
$env:TABBIT_ROOM_REUSE = "1"
$env:TABBIT_ROOM_MAX_CHARS = "180000"
$env:TABBIT_EMPTY_RETRIES = "2"
$env:TABBIT_RUN_ID_RETRIES = "2"
$env:TABBIT_SEND_TIMEOUT_MS = "600000"
$env:TABBIT_ADAPTIVE_PACING = "1"
$env:TABBIT_RPM_START = "6"
$env:TABBIT_RPM_MIN = "1"
$env:TABBIT_RPM_MAX = "20"
$env:TABBIT_RPM_BURST = "2"
$env:TABBIT_UI_FALLBACK = "0"
$env:TABBIT_RATE_LIMIT_RETRIES = "3"
$env:TABBIT_ROUTE_FALLBACK = "0"
$env:TABBIT_DIRECT_API = "1"
$env:TABBIT_STRICT_MODELS = "0"
$env:TABBIT_HEADLESS = "1"
$env:TABBIT_DEFAULT_THINKING = "low"
$key = 'sk-tabbit-local'
$secrets = Join-Path $root 'tabbit.secrets.ps1'
if (Test-Path $secrets) { . $secrets; if ($env:TABBIT_API_KEY) { $key = $env:TABBIT_API_KEY } }
$env:TABBIT_STATE_DIR = $state
$env:PORT = "$Port"

$out = Join-Path $env:TEMP 'tabbit-preflight.out.log'
$err = Join-Path $env:TEMP 'tabbit-preflight.err.log'
$proc = Start-Process -FilePath $exe -WorkingDirectory $root -WindowStyle Hidden -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
$ok = $false
$health = $null
$deadline = (Get-Date).AddSeconds(25)
while ((Get-Date) -lt $deadline) {
    try {
        $health = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 3
        if ($health -and $health.status -eq 'ok') { $ok = $true; break }
    } catch { Start-Sleep -Milliseconds 400 }
}
"preflight_port=$Port healthy=$ok pid=$($proc.Id)"
if ($ok) {
    $authOk = $false
    try { Invoke-WebRequest -Uri "http://127.0.0.1:$Port/v1/models" -Headers @{ authorization = 'Bearer wrong' } -TimeoutSec 5 -UseBasicParsing | Out-Null } catch { $authOk = ([int]$_.Exception.Response.StatusCode -eq 401) }
    "auth_probe_401=$authOk mode=$($health.mode)"
}
Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 800
"port_after_stop=" + [bool](Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue)
if (-not $ok) { Get-Content $err -Tail 10 -ErrorAction SilentlyContinue }
