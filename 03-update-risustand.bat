@echo off
chcp 65001 >nul
cd /d "%~dp0"

echo ======================================================
echo   RisuStand Updater
echo   * Close the relay server window before updating.
echo ======================================================

if not exist "risustand.exe" (
    echo [ERROR] risustand.exe not found in %cd%
    pause
    exit /b 1
)

"risustand.exe" update --apply %*
echo.
pause
