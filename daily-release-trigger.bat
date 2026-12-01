@echo off
set "LOG=%~dp0daily-release-trigger-log.txt"
echo START %date% %time% > "%LOG%"
set "GIT=C:\Users\Administrator\AppData\Local\GitHubDesktop\app-3.7.1\resources\app\git\cmd\git.exe"
pushd "%~dp0" >> "%LOG%" 2>&1
echo === git status === >> "%LOG%" 2>&1
"%GIT%" status --short >> "%LOG%" 2>&1
echo === add workflow === >> "%LOG%" 2>&1
"%GIT%" add .github/workflows/release.yml >> "%LOG%" 2>&1
echo === commit === >> "%LOG%" 2>&1
"%GIT%" -c user.name=moecao -c user.email=12372732+moecao@users.noreply.github.com commit -m "ci: daily scheduled release at 08:00 CST with auto date tag" >> "%LOG%" 2>&1
echo === push main === >> "%LOG%" 2>&1
"%GIT%" push origin main >> "%LOG%" 2>&1
echo === delete old daily tag === >> "%LOG%" 2>&1
"%GIT%" push origin --delete v6.1.4-20261201 >> "%LOG%" 2>&1
"%GIT%" tag -d v6.1.4-20261201 >> "%LOG%" 2>&1
echo === create daily tag === >> "%LOG%" 2>&1
"%GIT%" tag v6.1.4-20261201 >> "%LOG%" 2>&1
echo === push tag to trigger build === >> "%LOG%" 2>&1
"%GIT%" push origin v6.1.4-20261201 >> "%LOG%" 2>&1
echo === done === >> "%LOG%" 2>&1
echo END %date% %time% >> "%LOG%" 2>&1
popd >> "%LOG%" 2>&1
type "%LOG%"
pause
