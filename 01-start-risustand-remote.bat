@echo off
setlocal enabledelayedexpansion
chcp 65001 >nul
cd /d "%~dp0"

echo ======================================================
echo   RisuStand Remote Relay Launcher
echo ======================================================

if not exist "risustand.exe" (
    echo [ERROR] risustand.exe was not found in:
    echo         %cd%
    echo.
    echo Files currently in this folder:
    dir /b
    echo.
    echo Please download the Windows release ZIP and extract risustand.exe here.
    pause
    exit /b 1
)

set "TS_IP="
where tailscale >nul 2>&1
if not errorlevel 1 (
    for /f "usebackq delims=" %%I in (`tailscale ip -4 2^>nul`) do (
        if "!TS_IP!"=="" set "TS_IP=%%I"
    )
)

if not "!TS_IP!"=="" (
    echo   Tailscale IP   : !TS_IP!
)
echo   Keep this window open while using Remote Access.
echo.

"risustand.exe" serve %*
echo.
pause
