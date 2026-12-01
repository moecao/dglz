@echo off
chcp 65001 >nul
set "LOG=%~dp0build-windows-installer-fix-log.txt"
if "%~1"=="elevated" goto main
echo START %DATE% %TIME% > "%LOG%"
echo Requesting admin elevation (UAC)... >> "%LOG%"
powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -ArgumentList 'elevated' -Verb RunAs" >> "%LOG%" 2>&1
echo If a UAC prompt appeared, click YES. Build continues in a new admin window. >> "%LOG%"
echo If 360 / Huorong / Tencent PC Manager is running, EXIT it first, then rerun. >> "%LOG%"
type "%LOG%"
echo.
exit /b
:main
echo START(elevated) %DATE% %TIME% > "%LOG%"
net session >nul 2>&1
if errorlevel 1 goto notadmin
echo Running as ADMIN >> "%LOG%"
goto admindone
:notadmin
echo WARNING: NOT admin. Defender exclusions skipped. >> "%LOG%"
goto buildprep
:admindone
powershell -NoProfile -Command "Add-MpPreference -ExclusionPath '%~dp0'" >> "%LOG%" 2>&1
powershell -NoProfile -Command "Add-MpPreference -ExclusionPath '%USERPROFILE%\syc-target'" >> "%LOG%" 2>&1
powershell -NoProfile -Command "Add-MpPreference -ExclusionProcess 'cargo.exe','rustc.exe','build_script_build.exe'" >> "%LOG%" 2>&1
echo Defender exclusions attempted >> "%LOG%"
:buildprep
set "CARGO_TARGET_DIR=%USERPROFILE%\syc-target"
echo CARGO_TARGET_DIR=%CARGO_TARGET_DIR% >> "%LOG%"
pushd "%~dp0SiyecaoTV-Cross" >> "%LOG%" 2>&1
echo Building NSIS with clean ASCII target dir... >> "%LOG%"
cargo tauri build --bundles nsis >> "%LOG%" 2>&1
if errorlevel 1 goto failed
echo BUILD SUCCEEDED >> "%LOG%"
echo Installer candidates: >> "%LOG%"
dir /s /b "%CARGO_TARGET_DIR%\release\bundle\nsis\*.exe" >> "%LOG%" 2>&1
dir /s /b "%~dp0SiyecaoTV-Cross\src-tauri\target\release\bundle\nsis\*.exe" >> "%LOG%" 2>&1
goto finish
:failed
echo BUILD FAILED errorlevel %ERRORLEVEL% >> "%LOG%"
:finish
popd >> "%LOG%" 2>&1
echo END %DATE% %TIME% >> "%LOG%"
type "%LOG%"
echo.
echo Full log: build-windows-installer-fix-log.txt
echo.
pause
