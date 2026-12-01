@echo off
chcp 65001 >nul
set "LOG=%~dp0tag-and-release-log.txt"
echo START %DATE% %TIME% > "%LOG%"
cd /d "%~dp0" >> "%LOG%" 2>&1
set "GIT=C:\Users\Administrator\AppData\Local\GitHubDesktop\app-3.7.1\resources\app\git\cmd\git.exe"
echo GIT=%GIT% >> "%LOG%" 2>&1
echo. >> "%LOG%"

echo [1/5] SET LOCAL REPO EMAIL TO VERIFIED ADDRESS >> "%LOG%"
"%GIT%" config user.email "wxyd2019@icloud.com" >> "%LOG%" 2>&1
"%GIT%" config user.name "chenhubing1994dev" >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [2/5] VERIFY HEAD (must show verified email) >> "%LOG%"
"%GIT%" log -1 >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [3/5] DELETE OLD LOCAL TAG v6.1.4 >> "%LOG%"
"%GIT%" tag -d v6.1.4 >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [4/5] CREATE ANNOTATED TAG v6.1.4 ON HEAD (verified tagger) >> "%LOG%"
"%GIT%" -c user.email="wxyd2019@icloud.com" -c user.name="chenhubing1994dev" tag -a v6.1.4 -m "release v6.1.4" >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo [5/5] PUSH TAG v6.1.4 (triggers Build ^& Release) >> "%LOG%"
"%GIT%" push origin v6.1.4 >> "%LOG%" 2>&1

echo. >> "%LOG%"
echo DONE - check https://github.com/moecao/dglz/actions >> "%LOG%"
echo END %DATE% %TIME% >> "%LOG%"
type "%LOG%"
echo.
echo ============================================================
echo Output saved to tag-and-release-log.txt next to this script.
echo Success = a line like " * [new tag] v6.1.4 -^> v6.1.4" and no GH007.
echo Send me this log if you see any error.
echo ============================================================
pause
