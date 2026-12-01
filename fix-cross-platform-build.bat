@echo off
chcp 65001 >nul
set "LOG=%~dp0fix-cross-platform-build-log.txt"
echo START %DATE% %TIME% > "%LOG%"
cd /d "%~dp0" >> "%LOG%" 2>&1
set "GIT=C:\Users\Administrator\AppData\Local\GitHubDesktop\app-3.7.1\resources\app\git\cmd\git.exe"
echo [1/8] Git status >> "%LOG%"
"%GIT%" status --short >> "%LOG%" 2>&1
"%GIT%" config user.name "moecao" >> "%LOG%" 2>&1
"%GIT%" config user.email "12372732+moecao@users.noreply.github.com" >> "%LOG%" 2>&1
echo [2/8] Stage shared shell fixes + Cargo.lock + catalog >> "%LOG%"
"%GIT%" add Cargo.lock SiyecaoTV-Cross/src-tauri/src/lib.rs build-win/SiyecaoTV-Rust/src-tauri/src/lib.rs crates/core/assets/douban_catalog.json >> "%LOG%" 2>&1
"%GIT%" diff --cached --stat >> "%LOG%" 2>&1
echo [3/8] Commit >> "%LOG%"
"%GIT%" commit -m "fix: cross-platform compile + lock deps for reproducible CI" >> "%LOG%" 2>&1
echo [4/8] Push main >> "%LOG%"
"%GIT%" push origin main >> "%LOG%" 2>&1
echo [5/8] Delete old release tag >> "%LOG%"
"%GIT%" push origin --delete v6.1.4 >> "%LOG%" 2>&1
"%GIT%" tag -d v6.1.4 >> "%LOG%" 2>&1
echo [6/8] Recreate v6.1.4 on fixed main >> "%LOG%"
"%GIT%" tag v6.1.4 >> "%LOG%" 2>&1
"%GIT%" show-ref --tags >> "%LOG%" 2>&1
echo [7/8] Push tag to start all platform builds >> "%LOG%"
"%GIT%" push origin v6.1.4 >> "%LOG%" 2>&1
echo [8/8] Final status >> "%LOG%"
"%GIT%" log -1 --oneline >> "%LOG%" 2>&1
"%GIT%" status --short >> "%LOG%" 2>&1
echo END %DATE% %TIME% >> "%LOG%"
type "%LOG%"
echo.
echo Log saved to fix-cross-platform-build-log.txt. Send it back if any command failed.
pause
