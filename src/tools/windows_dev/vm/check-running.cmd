@echo off
setlocal
cd /d "%~dp0" || exit /b 1
set "BUCKYOS_ROOT=%CD%"
powershell.exe -NoProfile -NonInteractive -Command "$ErrorActionPreference='Stop'; $prefix = (Join-Path $env:BUCKYOS_ROOT 'bin') + '\'; $failed = 0; foreach ($name in 'node_daemon','cyfs_gateway','system_config','scheduler','verify_hub','control_panel','workflow') { $p = Get-Process -Name $name -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) }; if (!$p) { Write-Host Missing $name; $failed=1 } else { Write-Host Running $name $p.Id } }; foreach ($port in 80,3180,3200,3300,4020,4070) { $s=New-Object System.Net.Sockets.TcpClient; try { $s.Connect('127.0.0.1',$port); Write-Host Listening $port } catch { Write-Host Unavailable $port; $failed=1 } finally { $s.Dispose() } }; exit $failed"
exit /b %errorlevel%
