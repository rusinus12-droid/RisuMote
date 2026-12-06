@echo off
setlocal enabledelayedexpansion
chcp 65001 >nul
cd /d "%~dp0"

echo ======================================================
echo   RisuMote Remote Relay Launcher
echo ======================================================

set "RISU_BIN="
if exist "risumote.exe" (
    set "RISU_BIN=risumote.exe"
) else if exist "target\release\risumote.exe" (
    set "RISU_BIN=target\release\risumote.exe"
) else if exist "target\debug\risumote.exe" (
    set "RISU_BIN=target\debug\risumote.exe"
)

if "%RISU_BIN%"=="" (
    echo [ERROR] risumote.exe was not found in:
    echo         %cd%
    echo.
    echo Files currently in this folder:
    dir /b
    echo.
    echo Please download the Windows release ZIP and extract risumote.exe here.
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

"%RISU_BIN%" serve %*
echo.
pause
