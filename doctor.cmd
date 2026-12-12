@echo off
set "TABBIT_EXECUTABLE=%LOCALAPPDATA%\Tabbit Browser\Application\Tabbit Browser.exe"
set "TABBIT_USER_DATA_DIR=%LOCALAPPDATA%\Tabbit Browser\User Data"
set "TABBIT_WEB_ORIGIN=https://web.tabbit.com"
if not defined TABBIT_API_KEY set "TABBIT_API_KEY=sk-tabbit-local"
cd /d "%~dp0"
node src\cli.js doctor %*
