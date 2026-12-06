@echo off
setlocal
chcp 65001 >nul
cd /d "%~dp0"

echo ======================================================
echo   RisuMote Updater
echo   * Close the relay server window before updating.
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
    echo [ERROR] risumote.exe not found in %cd%
    pause
    exit /b 1
)

"%RISU_BIN%" update --apply %*
echo.
pause
