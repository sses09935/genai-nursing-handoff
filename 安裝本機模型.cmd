@echo off
setlocal
cd /d "%~dp0"
"%~dp0runtime\win-x64\handoff-station.exe" --install-model
if errorlevel 1 goto fail
exit /b 0
:fail
pause
exit /b 1
