@echo off
set "LOG=%~dp0install-windows-client-log.txt"
> "%LOG%" echo START %date% %time%
>>"%LOG%" echo ORIG_TEMP=%TEMP%
set "CLEANTEMP=C:\siyecao_temp"
if not exist "%CLEANTEMP%" mkdir "%CLEANTEMP%" >>"%LOG%" 2>&1
if not exist "%CLEANTEMP%" set "CLEANTEMP=%USERPROFILE%\siyecao_temp"
if not exist "%CLEANTEMP%" mkdir "%CLEANTEMP%" >>"%LOG%" 2>&1
set "TEMP=%CLEANTEMP%"
set "TMP=%CLEANTEMP%"
set "TMPDIR=%CLEANTEMP%"
>>"%LOG%" echo NEW_TEMP=%TEMP%
echo test> "%CLEANTEMP%\write_test.tmp"
if exist "%CLEANTEMP%\write_test.tmp" goto TEMPOK
>>"%LOG%" echo TEMP_WRITABLE=NO
goto TEMPDONE
:TEMPOK
>>"%LOG%" echo TEMP_WRITABLE=YES
del "%CLEANTEMP%\write_test.tmp" >>"%LOG%" 2>&1
:TEMPDONE
set "SRCDIR=C:\Users\Administrator\syc-target\release\bundle\nsis"
set "INSTALLER="
for /f "delims=" %%i in ('dir /b "%SRCDIR%\*setup.exe" 2^>nul') do set "INSTALLER=%SRCDIR%\%%i"
>>"%LOG%" echo SRC_INSTALLER=%INSTALLER%
if not defined INSTALLER goto NOINSTALLER
set "ASCII_INSTALLER=C:\siyecao_setup.exe"
copy /y "%INSTALLER%" "%ASCII_INSTALLER%" >>"%LOG%" 2>&1
if not exist "%ASCII_INSTALLER%" set "ASCII_INSTALLER=%INSTALLER%"
>>"%LOG%" echo RUN_INSTALLER=%ASCII_INSTALLER%
>>"%LOG%" echo LAUNCHING
start "" "%ASCII_INSTALLER%"
>>"%LOG%" echo DONE %date% %time%
type "%LOG%"
pause
exit /b 0
:NOINSTALLER
>>"%LOG%" echo ERROR installer not found
type "%LOG%"
pause
exit /b 1
