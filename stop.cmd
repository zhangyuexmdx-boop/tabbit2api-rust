@echo off
powershell -NoProfile -Command "Get-NetTCPConnection -LocalPort 50124 -State Listen -ErrorAction SilentlyContinue | Select-Object -ExpandProperty OwningProcess -Unique | ForEach-Object { Stop-Process -Id $_ -Force -ErrorAction SilentlyContinue }"
powershell -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and ($_.CommandLine -match 'tabbit2api[\\/]+tabbit-user-data' -or $_.CommandLine -match 'tabbit2api(-rust)?[\\/]+rust[\\/]+record-start\.mjs') } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }"
