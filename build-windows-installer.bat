@echo off
chcp 65001 >nul
set "LOG=%~dp0build-windows-installer-log.txt"
echo START %DATE% %TIME% > "%LOG%"
pushd "%~dp0SiyecaoTV-Cross" >> "%LOG%" 2>&1
if errorlevel 1 goto no_project
where cargo >> "%LOG%" 2>&1
if errorlevel 1 goto no_cargo
where cargo-tauri >> "%LOG%" 2>&1
if errorlevel 1 goto install_cli
goto build
:install_cli
echo Installing Tauri CLI v2... >> "%LOG%"
cargo install tauri-cli --version "^2" --locked >> "%LOG%" 2>&1
if errorlevel 1 goto failed
:build
if "%CARGO_TARGET_DIR%"=="" set "CARGO_TARGET_DIR=%TEMP%\siyecao-release-target"
echo Building latest local source as Windows NSIS installer... >> "%LOG%"
cargo tauri build --bundles nsis >> "%LOG%" 2>&1
if errorlevel 1 goto failed
echo BUILD SUCCEEDED >> "%LOG%"
echo Installer output candidates: >> "%LOG%"
dir /s /b "%CARGO_TARGET_DIR%\release\bundle\nsis\*.exe" >> "%LOG%" 2>&1
dir /s /b "%~dp0target\release\bundle\nsis\*.exe" >> "%LOG%" 2>&1
echo Build succeeded. See the installer path in the log. >> "%LOG%"
goto finish
:no_project
echo ERROR: SiyecaoTV-Cross directory not found. >> "%LOG%"
goto failed
:no_cargo
echo ERROR: cargo not found. Install Rust stable, then rerun. >> "%LOG%"
goto failed
:failed
echo BUILD FAILED with errorlevel %ERRORLEVEL% >> "%LOG%"
:finish
popd >> "%LOG%" 2>&1
echo END %DATE% %TIME% >> "%LOG%"
type "%LOG%"
echo.
echo Full log: build-windows-installer-log.txt
echo. 
pause
