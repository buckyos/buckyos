param([string]$At = 'C:\aiws-rehearsal')
$ErrorActionPreference = 'Stop'
foreach ($name in 'codex', 'claude') {
  $found = Get-Command $name -ErrorAction SilentlyContinue
  if ($found -and $found.Source -notlike "$At\*") { throw "$($found.Source) is a real program: use a machine of its own for a rehearsal" }
}
New-Item -ItemType Directory -Force "$At\state" | Out-Null
Copy-Item "$PSScriptRoot\bin\codex" "$At\codex.py" -Force
Copy-Item "$PSScriptRoot\bin\codex" "$At\claude.py" -Force
Copy-Item "$PSScriptRoot\answer" "$At\answer.py" -Force
foreach ($name in 'codex', 'claude', 'answer') { Set-Content -Encoding ascii "$At\$name.cmd" "@set AIWS_REHEARSAL=%~dp0state`r`n@python `"%~dp0$name.py`" %*" }
icacls $At /grant 'Users:(OI)(CI)M' | Out-Null
$path = [Environment]::GetEnvironmentVariable('Path', 'Machine')
if (($path -split ';') -notcontains $At) { [Environment]::SetEnvironmentVariable('Path', "$path;$At", 'Machine') }
Write-Output 'This machine now rehearses Codex and Claude Code. Nothing here counts as acceptance.'
