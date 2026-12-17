@echo off
setlocal
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-windows.ps1" %*
set "result=%errorlevel%"
if not "%result%"=="0" (
    echo Installation failed. Review the message above.
    pause
)
exit /b %result%
