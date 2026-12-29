$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$env:TABBIT_EXECUTABLE = Join-Path $env:LOCALAPPDATA "Tabbit Browser\Application\Tabbit Browser.exe"
$env:TABBIT_USER_DATA_DIR = Join-Path $env:LOCALAPPDATA "Tabbit Browser\User Data"
$env:TABBIT_WEB_ORIGIN = "https://web.tabbit.com"
$env:TABBIT_ALLOWED_MODELS = "Default,GLM-5.3-Flash,MiniMax-M4,DeepSeek-V4.1-Flash-1214,Kimi-K3.2-Flash"
$env:TABBIT_LEAN_PROMPT = "0"
$env:TABBIT_PROMPT_TARGET_CHARS = "20000"
$env:TABBIT_PROMPT_MAX_CHARS = "20000"
$env:TABBIT_CONTEXT_SECTION_CHARS = "6000"
$env:TABBIT_RECENT_MESSAGE_COUNT = "12"
$env:TABBIT_TOOL_RESULT_CHARS = "0"
$env:TABBIT_TOOL_DESCRIPTION_CHARS = "200"
$env:TABBIT_TOOL_SCHEMA_DESCRIPTION_CHARS = "120"
$env:TABBIT_ROOM_REUSE = "1"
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
Start-Process -FilePath "node" `
  -ArgumentList @("src\cli.js", "start", "--host", "127.0.0.1", "--port", "50124") `
  -WorkingDirectory $root `
  -WindowStyle Hidden `
  -RedirectStandardOutput (Join-Path $root "gateway.log") `
  -RedirectStandardError (Join-Path $root "gateway.err.log")

Write-Output "Tabbit2API Rust (Node gateway, no front door) started in background (headless). Logs: gateway.log, gateway.err.log"
