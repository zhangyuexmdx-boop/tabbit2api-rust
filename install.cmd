@echo off
cd /d "%~dp0"
npm ci --omit=dev --replace-registry-host=always --no-audit --no-fund
