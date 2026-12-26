@echo off
setlocal
cd /d "%~dp0" || exit /b 1
set "BUCKYOS_ROOT=%CD%"
set "BUCKYOS_SECURITY_ROOT="
set "BUCKYOS_IDENTITY_ROOT="
start "" "%CD%\BuckyOSApp\buckyosapp.exe"
