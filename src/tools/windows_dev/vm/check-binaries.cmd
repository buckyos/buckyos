@echo off
setlocal
cd /d "%~dp0" || exit /b 1
set "BUCKYOS_ROOT=%CD%"
set "DENO_NO_UPDATE_CHECK=1"
bin\node-daemon\node_daemon.exe --version || exit /b 1
bin\node-updater\node_updater.exe --identity || exit /b 1
bin\cyfs-gateway\cyfs_gateway.exe --version || exit /b 1
bin\buckyos-agent-daemon\buckyos_agent_daemon.exe --version || exit /b 1
libexec\buckyos-tool\runtime\deno.exe --version || exit /b 1
echo Windows binary checks passed.
