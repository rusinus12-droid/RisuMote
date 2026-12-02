@echo off
chcp 65001 >nul
cd /d "%~dp0"

if exist "risustand.exe" (
    "risustand.exe" stop %*
) else (
    echo [ERROR] risustand.exe not found in %cd%
)
echo.
pause
