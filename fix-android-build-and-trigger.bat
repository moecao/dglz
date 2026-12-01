@echo off
chcp 65001 >nul
set "LOG=%~dp0fix-android-build-and-trigger-log.txt"
echo START %DATE% %TIME% > "%LOG%"
cd /d "%~dp0" >> "%LOG%" 2>&1
set "GIT=C:\Users\Administrator\AppData\Local\GitHubDesktop\app-3.7.1\resources\app\git\cmd\git.exe"
echo GIT=%GIT% >> "%LOG%" 2>&1
echo. >> "%LOG%"

echo [1/8] SET GIT IDENTITY TO GITHUB NOREPLY (no GH007) >> "%LOG%"
"%GIT%" config user.email "12372732+moecao@users.noreply.github.com" >> "%LOG%" 2>&1
"%GIT%" config user.name "moecao" >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [2/8] STATUS BEFORE >> "%LOG%"
"%GIT%" status --short >> "%LOG%" 2>&1
"%GIT%" log -1 --format=%%H >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [3/8] STAGE ANDROID BUILD FIXES >> "%LOG%"
"%GIT%" add crates/core/assets/douban_catalog.json crates/core/src/lib.rs >> "%LOG%" 2>&1
"%GIT%" diff --cached --stat >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [4/8] COMMIT ANDROID BUILD FIXES (noreply author) >> "%LOG%"
"%GIT%" commit -m "fix: android build - add douban_catalog.json and fix sync::start arg type" >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [5/8] PUSH MAIN >> "%LOG%"
"%GIT%" push origin main >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [6/8] DELETE OLD TAG v6.1.4 (remote + local) >> "%LOG%"
"%GIT%" push origin --delete v6.1.4 >> "%LOG%" 2>&1
"%GIT%" tag -d v6.1.4 >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [7/8] CREATE LIGHTWEIGHT TAG v6.1.4 ON NEW HEAD >> "%LOG%"
"%GIT%" tag v6.1.4 >> "%LOG%" 2>&1
"%GIT%" show-ref --tags >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [8/8] PUSH TAG v6.1.4 (triggers Build ^& Release) >> "%LOG%"
"%GIT%" push origin v6.1.4 >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo DONE - check https://github.com/moecao/dglz/actions >> "%LOG%"
echo END %DATE% %TIME% >> "%LOG%"
type "%LOG%"
echo.
echo ============================================================
echo Output saved to fix-android-build-and-trigger-log.txt next to this script.
echo Success = "main -^> main" ok, old tag deleted, " * [new tag] v6.1.4 -^> v6.1.4" ok, no GH007.
echo Send me this log if you see any error.
echo ============================================================
pause
