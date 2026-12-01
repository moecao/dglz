@echo off
chcp 65001 >nul
set "LOG=%~dp0trigger-release-log.txt"
echo START %DATE% %TIME% > "%LOG%"
cd /d "%~dp0" >> "%LOG%" 2>&1
set "GIT=C:\Users\Administrator\AppData\Local\GitHubDesktop\app-3.7.1\resources\app\git\cmd\git.exe"
echo GIT=%GIT% >> "%LOG%" 2>&1
echo. >> "%LOG%"

echo [1/6] SET VERIFIED NOREPLY EMAIL (passes GH007) >> "%LOG%"
"%GIT%" config user.email "12372732+moecao@users.noreply.github.com" >> "%LOG%" 2>&1
"%GIT%" config user.name "chenhubing1994dev" >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [2/6] SHOW HEAD >> "%LOG%"
"%GIT%" log -1 --oneline >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [3/6] PUSH MAIN (ensure tag target exists on remote) >> "%LOG%"
"%GIT%" push origin main >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [4/6] DELETE OLD LOCAL TAG v6.1.4 >> "%LOG%"
"%GIT%" tag -d v6.1.4 >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [5/6] CREATE LIGHTWEIGHT TAG v6.1.4 ON HEAD >> "%LOG%"
"%GIT%" tag v6.1.4 >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [6/6] PUSH TAG v6.1.4 (triggers Build ^& Release) >> "%LOG%"
"%GIT%" push origin v6.1.4 >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo DONE - check https://github.com/moecao/dglz/actions >> "%LOG%"
echo END %DATE% %TIME% >> "%LOG%"
type "%LOG%"
echo.
echo ============================================================
echo Output saved to trigger-release-log.txt next to this script.
echo SUCCESS = a line like " * [new tag] v6.1.4 -^> v6.1.4" with no GH007 error.
echo Send me this log if you see any error.
echo ============================================================
pause
