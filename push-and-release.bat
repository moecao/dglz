@echo off
chcp 65001 >nul
set "LOG=%~dp0push-log.txt"
echo START %DATE% %TIME% > "%LOG%"
cd /d "%~dp0" >> "%LOG%" 2>&1
set "GIT=C:\Users\Administrator\AppData\Local\GitHubDesktop\app-3.7.1\resources\app\git\cmd\git.exe"
echo GIT=%GIT% >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [1/6] STATUS BEFORE >> "%LOG%"
"%GIT%" status --short >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [2/6] STAGE FIX >> "%LOG%"
"%GIT%" add crates/core/src/immunity_tests.rs >> "%LOG%" 2>&1
"%GIT%" diff --cached --stat >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [3/6] COMMIT FIX >> "%LOG%"
"%GIT%" commit -m "fix: correct broken include_str! paths in immunity_tests.rs" >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [4/6] PUSH MAIN >> "%LOG%"
"%GIT%" push origin main >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [5/6] RECREATE TAG v6.1.4 AND PUSH >> "%LOG%"
"%GIT%" push origin --delete v6.1.4 >> "%LOG%" 2>&1
"%GIT%" tag -d v6.1.4 >> "%LOG%" 2>&1
"%GIT%" tag v6.1.4 >> "%LOG%" 2>&1
"%GIT%" push origin v6.1.4 >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [6/6] DONE - check https://github.com/moecao/dglz/actions >> "%LOG%"
echo END %DATE% %TIME% >> "%LOG%"
type "%LOG%"
echo.
echo ============================================================
echo Output saved to push-log.txt next to this script.
echo Check the log above: any error under a step means that step failed.
echo If push main shows authentication error, a Git Credential window may pop up.
echo ============================================================
pause
