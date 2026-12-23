@echo off
setlocal EnableExtensions
rem Double-click runner for .lull files.
rem Usage: lull-run.cmd "path\to\file.lull" ["path\to\lull.exe"]
rem The normal CLI (`lull file.lull`) never pauses; only this wrapper does.

set "LULL_FILE=%~1"
set "LULL_EXE=%~2"

if "%LULL_FILE%"=="" (
    echo [lull] No .lull file was given.
    pause
    exit /b 2
)

if "%LULL_EXE%"=="" (
    for %%I in (lull.exe) do set "LULL_EXE=%%~$PATH:I"
)

if "%LULL_EXE%"=="" (
    echo [lull] Could not find lull.exe.
    echo [lull] Run scripts\windows\install-lull-windows.ps1 or pass the lull.exe path as the second argument.
    echo.
    pause
    exit /b 1
)

pushd "%~dp1" >nul 2>nul
if errorlevel 1 (
    echo [lull] Could not switch to the folder of "%LULL_FILE%".
    echo.
    pause
    exit /b 1
)

"%LULL_EXE%" "%LULL_FILE%"
set "LULL_CODE=%ERRORLEVEL%"

popd >nul 2>nul

echo.
if not "%LULL_CODE%"=="0" (
    echo [lull] Program exited with code %LULL_CODE%.
) else (
    echo [lull] Program finished.
)
echo.
pause
exit /b %LULL_CODE%
