@echo off
chcp 65001 >nul
cd /d "%~dp0"

if not exist "risustand.exe" (
    echo [ERROR] risustand.exe not found in %cd%
    pause
    exit /b 1
)

"risustand.exe" admin token %*
echo.
pause
