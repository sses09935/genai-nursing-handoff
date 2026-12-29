@echo off
setlocal
set "arch=x64"
if /i "%PROCESSOR_ARCHITECTURE%"=="ARM64" set "arch=arm64"
if /i "%PROCESSOR_ARCHITEW6432%"=="ARM64" set "arch=arm64"
set "binPath=%~dp0runtime\win-%arch%\handoff-station.exe"
if exist "%binPath%" goto run
set "binPath=%~dp0target\release\handoff-station.exe"
if exist "%binPath%" goto run
where.exe cargo.exe >nul 2>&1
if not errorlevel 1 goto rustbuild
echo Native Rust runtime handoff-station.exe was not found. Install Rust and run: cargo build --release --bin handoff-station
pause
exit /b 1
:rustbuild
cargo.exe run --locked --release --manifest-path "%~dp0Cargo.toml" --bin handoff-station -- --launch --admin %*
if errorlevel 1 goto failed
exit /b 0
:run
"%binPath%" --launch --admin %*
if errorlevel 1 goto failed
exit /b 0
:failed
pause
exit /b 1
