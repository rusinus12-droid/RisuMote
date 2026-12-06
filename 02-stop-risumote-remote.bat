@echo off
setlocal
chcp 65001 >nul
cd /d "%~dp0"

set "RISU_BIN="
if exist "risumote.exe" (
    set "RISU_BIN=risumote.exe"
) else if exist "target\release\risumote.exe" (
    set "RISU_BIN=target\release\risumote.exe"
) else if exist "target\debug\risumote.exe" (
    set "RISU_BIN=target\debug\risumote.exe"
)

if not "%RISU_BIN%"=="" (
    "%RISU_BIN%" stop %*
) else (
    echo [ERROR] risumote.exe not found in %cd%
)
echo.
pause
