@echo off
setlocal
chcp 65001 >nul
cd /d "%~dp0"

echo ======================================================
echo   RisuStand Updater
echo   * Close the relay server window before updating.
echo ======================================================

set "RISU_BIN="
if exist "risustand.exe" (
    set "RISU_BIN=risustand.exe"
) else if exist "target\release\risustand.exe" (
    set "RISU_BIN=target\release\risustand.exe"
) else if exist "target\debug\risustand.exe" (
    set "RISU_BIN=target\debug\risustand.exe"
)

if "%RISU_BIN%"=="" (
    echo [ERROR] risustand.exe not found in %cd%
    pause
    exit /b 1
)

"%RISU_BIN%" update --apply %*
echo.
pause
