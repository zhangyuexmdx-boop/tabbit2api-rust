@echo off
cd /d "%~dp0.."
if "%PORT%"=="" set PORT=50124
set "TABBIT_EXECUTABLE=%LOCALAPPDATA%\Tabbit Browser\Application\Tabbit Browser.exe"
set "TABBIT_USER_DATA_DIR=%LOCALAPPDATA%\Tabbit\User Data"
set "TABBIT_API_KEY=sk-tabbit-local"
set "TABBIT_STATE_DIR=%TEMP%\tabbit2api-record-state"
set "TABBIT_ROOM_REUSE=1"
set "TABBIT_DIRECT_API=1"
set "TABBIT_UI_FALLBACK=0"
set "TABBIT_HEADLESS=1"
set "TABBIT_SEND_TIMEOUT_MS=60000"
set "TABBIT_RATE_LIMIT_RETRIES=3"
set "TABBIT_ROUTE_FALLBACK=0"
set "TABBIT_STRICT_MODELS=0"
set "TABBIT_DEFAULT_THINKING=low"
if not exist "%TABBIT_STATE_DIR%" mkdir "%TABBIT_STATE_DIR%"
del /q "%TABBIT_STATE_DIR%\room-sessions.json" 2>nul
node src\cli.js start --host 127.0.0.1