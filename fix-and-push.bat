@echo off
chcp 65001 >nul
set "LOG=%~dp0fix-and-push-log.txt"
echo START %DATE% %TIME% > "%LOG%"
cd /d "%~dp0" >> "%LOG%" 2>&1
set "GIT=C:\Users\Administrator\AppData\Local\GitHubDesktop\app-3.7.1\resources\app\git\cmd\git.exe"
echo GIT=%GIT% >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [1/5] REWRITE COMMIT AUTHOR AND COMMITTER TO VERIFIED EMAIL >> "%LOG%"
"%GIT%" -c user.name="chenhubing1994dev" -c user.email="wxyd2019@icloud.com" commit --amend --author="chenhubing1994dev <wxyd2019@icloud.com>" --no-edit >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [2/5] VERIFY LAST COMMIT >> "%LOG%"
"%GIT%" log -1 >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [3/5] PUSH MAIN >> "%LOG%"
"%GIT%" push origin main >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [4/5] CREATE TAG v6.1.4 ON HEAD >> "%LOG%"
"%GIT%" tag v6.1.4 >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo [5/5] PUSH TAG v6.1.4 >> "%LOG%"
"%GIT%" push origin v6.1.4 >> "%LOG%" 2>&1
echo. >> "%LOG%"
echo DONE - check https://github.com/moecao/dglz/actions >> "%LOG%"
echo END %DATE% %TIME% >> "%LOG%"
type "%LOG%"
echo.
echo ============================================================
echo Output saved to fix-and-push-log.txt next to this script.
echo If you see "GH007" again, send me this log.
echo ============================================================
pause
