@echo off
setlocal
chcp 65001 >nul
cd /d "%~dp0"

set "RISU_BIN="
if exist "risustand.exe" (
    set "RISU_BIN=risustand.exe"
) else if exist "target\release\risustand.exe" (
    set "RISU_BIN=target\release\risustand.exe"
) else if exist "target\debug\risustand.exe" (
    set "RISU_BIN=target\debug\risustand.exe"
)

if not "%RISU_BIN%"=="" (
    "%RISU_BIN%" stop %*
) else (
    echo [ERROR] risustand.exe not found in %cd%
)
echo.
pause
