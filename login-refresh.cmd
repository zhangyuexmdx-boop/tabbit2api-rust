@echo off
set "TABBIT_EXECUTABLE=%LOCALAPPDATA%\Tabbit Browser\Application\Tabbit Browser.exe"
set "TABBIT_USER_DATA_DIR=%LOCALAPPDATA%\Tabbit Browser\User Data"
set "TABBIT_WEB_ORIGIN=https://web.tabbit.com"
cd /d "%~dp0"
node login-wait.mjs
if errorlevel 1 pause
