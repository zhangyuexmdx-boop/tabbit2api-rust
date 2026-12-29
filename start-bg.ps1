$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$env:TABBIT_EXECUTABLE = Join-Path $env:LOCALAPPDATA "Tabbit Browser\Application\Tabbit Browser.exe"
$env:TABBIT_USER_DATA_DIR = Join-Path $env:LOCALAPPDATA "Tabbit Browser\User Data"
$env:TABBIT_WEB_ORIGIN = "https://web.tabbit.com"
$env:TABBIT_ALLOWED_MODELS = "Default,GLM-5.3-Flash,MiniMax-M4,DeepSeek-V4.1-Flash-1214,Kimi-K3.2-Flash"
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
$env:TABBIT_CANARY_MS = "1800000"
$env:TABBIT_RATE_LIMIT_RETRIES = "3"
$env:TABBIT_ROUTE_FALLBACK = "0"
$env:TABBIT_DIRECT_API = "1"
$env:TABBIT_AGENT_PLAN = "0"
$env:TABBIT_STRICT_MODELS = "0"
$env:TABBIT_HEADLESS = "1"
$env:TABBIT_DEFAULT_THINKING = "low"
if (Test-Path (Join-Path $root "tabbit.secrets.ps1")) { . (Join-Path $root "tabbit.secrets.ps1") } else { $env:TABBIT_API_KEY = "sk-tabbit-local" }

Set-Location $root
# The Rust front door serves 127.0.0.1:50124 and starts this Node gateway as its child on a
# loopback port for the sessions it has not ported. Point the state dir at the same place the
# Node gateway used, so room reuse persists across restarts instead of being wiped.
$env:TABBIT_STATE_DIR = Join-Path $env:LOCALAPPDATA "tabbit2api"
$env:PORT = "50124"
$exe = Join-Path $root "bin\tabbit2api-rust.exe"
if (-not (Test-Path -LiteralPath $exe)) {
  $exe = Join-Path $root "rust\app\target\release\tabbit2api-rust.exe"
}
Start-Process -FilePath $exe `
  -WorkingDirectory $root `
  -WindowStyle Hidden `
  -RedirectStandardOutput (Join-Path $root "gateway.log") `
  -RedirectStandardError (Join-Path $root "gateway.err.log")

Write-Output "Tabbit2API Rust (front door) started on 127.0.0.1:50124. Logs: gateway.log, gateway.err.log"
Write-Output "To run the previous Node gateway instead: start-bg.node.ps1"
