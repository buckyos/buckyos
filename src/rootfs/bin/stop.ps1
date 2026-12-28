# BuckyOS stop interface: 1
param(
    [string]$InstallRoot,
    [ValidateSet('none', 'docker', 'wslc')][string]$ContainerRuntime
)

$ErrorActionPreference = 'Stop'

function Get-InstallerUserSid { return [Security.Principal.WindowsIdentity]::GetCurrent().User.Value }
# Task Scheduler takes a SID or a bare name for the computer itself when the user is named
# like the computer (LAPTOP\Laptop) and refuses the task, so name the account COMPUTER\user.
function Get-InstallerTaskUser { param([string]$Sid) return ([Security.Principal.SecurityIdentifier]$Sid).Translate([Security.Principal.NTAccount]).Value }

function Test-InstallerAdministrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    return ([Security.Principal.WindowsPrincipal]::new($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Invoke-ImageCommand {
    param([string]$File, [string[]]$Arguments)
    $p = New-Object Diagnostics.Process
    try {
        # References and IDs have been restricted to shell-free ASCII tokens.
        $p.StartInfo.FileName = $File
        $p.StartInfo.Arguments = $Arguments -join ' '
        $p.StartInfo.UseShellExecute = $false
        $p.StartInfo.CreateNoWindow = $true
        $p.StartInfo.RedirectStandardOutput = $true
        $p.StartInfo.RedirectStandardError = $true
        $p.StartInfo.StandardOutputEncoding = [Text.Encoding]::UTF8
        $p.StartInfo.StandardErrorEncoding = [Text.Encoding]::UTF8
        $p.StartInfo.EnvironmentVariables['WSL_UTF8'] = '1'
        if (-not $p.Start()) { throw "Cannot start $File" }
        $stdout = $p.StandardOutput.ReadToEndAsync()
        $stderr = $p.StandardError.ReadToEndAsync()
        if (-not $p.WaitForExit(30000)) { $p.Kill(); return @{ Code = -1; Output = ''; Error = 'Command timed out after 30 seconds' } }
        $p.WaitForExit()
        return @{ Code = $p.ExitCode; Output = [string]$stdout.GetAwaiter().GetResult(); Error = [string]$stderr.GetAwaiter().GetResult() }
    } catch { return @{ Code = -1; Output = ''; Error = $_.Exception.Message } }
    finally { $p.Dispose() }
}

function ConvertFrom-ImageRuntimeJson {
    param([string]$Text)
    if ([string]::IsNullOrWhiteSpace($Text)) { return }
    # WSLC inspect returns an array; list returns one JSON object per line.
    # Windows PowerShell 5.1 returns a JSON array as one pipeline object.
    try { $rows = $Text | ConvertFrom-Json -ErrorAction Stop }
    catch { $rows = @($Text -split '\r?\n' | Where-Object { $_.Trim() } | ForEach-Object { $_ | ConvertFrom-Json -ErrorAction Stop }) }
    foreach ($row in $rows) {
        if ($row -isnot [pscustomobject]) { throw 'Invalid runtime JSON object' }
        $row
    }
}
function Stop-ImageContainers {
    param([string]$Runtime)
    $isWslc = [IO.Path]::GetFileName($Runtime) -ieq 'wslc.exe'
    $arguments = if ($isWslc) { @('container', 'ls', '-a', '--filter', 'label=buckyos.app_instance_id', '--format', 'json') }
        else { @('ps', '-aq', '--filter', 'label=buckyos.app_instance_id') }
    $containers = Invoke-ImageCommand $Runtime $arguments
    if ($containers.Code -ne 0) { Write-Warning "Container cleanup deferred ($Runtime, exit $($containers.Code)): $($containers.Error)"; return $false }
    try {
        $ids = if ($isWslc) { @(ConvertFrom-ImageRuntimeJson $containers.Output | ForEach-Object { $_.ID }) }
            else { @($containers.Output -split '\s+' | Where-Object { $_ }) }
        foreach ($id in $ids) {
            if ($id -isnot [string] -or $id -cnotmatch '\A[0-9a-f]+\z') { throw 'Invalid labelled container ID' }
        }
        if ($ids.Count) {
            $stopped = Invoke-ImageCommand $Runtime (@('rm', '-f') + $ids)
            if ($stopped.Code -ne 0) { throw "exit $($stopped.Code): $($stopped.Error)" }
        }
    } catch {
        throw "Cannot stop BuckyOS containers ($Runtime): $_"
    }
    return $true
}

function Confirm-InstallerContainersStopped {
    param([string]$Runtime)
    if (-not $Runtime -or -not (Stop-ImageContainers $Runtime)) { throw "Cannot stop all BuckyOS containers ($Runtime)." }
    $isWslc = [IO.Path]::GetFileName($Runtime) -ieq 'wslc.exe'
    $args = if ($isWslc) { @('container','ls','--filter','label=buckyos.app_instance_id','--format','json') }
            else { @('ps','-q','--filter','label=buckyos.app_instance_id') }
    $check = Invoke-ImageCommand $Runtime $args
    if ($check.Code -ne 0) { throw "Cannot verify BuckyOS container state ($Runtime, exit $($check.Code)): $($check.Error)" }
    if ($isWslc) {
        if (@(ConvertFrom-ImageRuntimeJson $check.Output).Count) { throw 'BuckyOS containers are still running.' }
    } elseif ($check.Output.Trim()) { throw 'BuckyOS containers are still running.' }
}

# BEGIN SHARED WSLC DESKTOP TASK
function Invoke-WslcDesktopTask {
    param([string]$Work, [string[]]$Functions, [scriptblock]$Action, [hashtable]$State)
    $sid = Get-InstallerUserSid
    $task = 'BuckyOSWslcCleanup-' + [guid]::NewGuid().ToString('N')
    $directory = Join-Path $Work $task
    $scriptFile = Join-Path $directory 'wslc-cleanup.ps1'
    $stateFile = Join-Path $directory 'wslc-cleanup.json'
    $logFile = Join-Path $directory 'wslc-cleanup.log'
    $timeout = New-TimeSpan -Minutes 5
    $registered = $startRequested = $finished = $false
    $log = $null
    try {
        # Run the cleanup under the desktop user's token.
        $definitions = foreach ($name in @('Get-InstallerUserSid', 'Test-InstallerAdministrator') + $Functions) {
            'function {0} {{ {1} }}' -f $name, (Get-Command $name -CommandType Function).ScriptBlock
        }
        $worker = {
            $ErrorActionPreference = 'Stop'
            $stream = [IO.File]::Open((Join-Path $PSScriptRoot 'wslc-cleanup.log'), 'Open', 'Write', 'ReadWrite')
            $writer = [IO.StreamWriter]::new($stream)
            try {
                $state = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'wslc-cleanup.json') -Raw -Encoding UTF8 | ConvertFrom-Json
                if ((Get-InstallerUserSid) -cne $state.UserSid -or (Test-InstallerAdministrator)) {
                    throw 'WSLC cleanup task requires the same user without elevation.'
                }
                Invoke-WslcWorker $state 3>&1 6>&1 | ForEach-Object {
                    if ($_ -is [Management.Automation.WarningRecord]) { $writer.WriteLine("WARNING: $_") }
                    else { $writer.WriteLine([string]$_) }
                }
                exit 0
            } catch {
                $writer.WriteLine($_.Exception.Message)
                exit 1
            } finally { $writer.Dispose() }
        }
        [void][IO.Directory]::CreateDirectory($directory)
        $actionSource = 'function Invoke-WslcWorker {' + $Action.ToString() + '}'
        [IO.File]::WriteAllText($scriptFile, ((@($definitions) + $actionSource + $worker.ToString()) -join "`r`n"), [Text.UTF8Encoding]::new($true))
        $State.UserSid = $sid
        [IO.File]::WriteAllText($stateFile, (ConvertTo-Json -InputObject $state -Depth 16 -Compress))
        # Keep the original file handle so the elevated process never reopens a user-writable path.
        $log = [IO.File]::Open($logFile, 'CreateNew', 'ReadWrite', 'ReadWrite')
        $powershell = Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
        $taskAction = New-ScheduledTaskAction -Execute $powershell -Argument ('-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "' + $scriptFile + '"')
        $principal = New-ScheduledTaskPrincipal -UserId (Get-InstallerTaskUser $sid) -LogonType Interactive -RunLevel Limited
        $settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit $timeout -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
        Register-ScheduledTask -TaskName $task -Action $taskAction -Principal $principal -Settings $settings | Out-Null
        $registered = $true
        $lastRun = (Get-ScheduledTaskInfo -TaskName $task).LastRunTime
        $startRequested = $true
        Start-ScheduledTask -TaskName $task
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            $info = Get-ScheduledTaskInfo -TaskName $task
            $taskState = (Get-ScheduledTask -TaskName $task).State
            # A new task can still report Ready before its first run starts.
            $finished = $taskState -notin 'Running', 'Queued' -and $info.LastRunTime -ne $lastRun -and $info.LastTaskResult -notin 0x41301, 0x41303
            if ($finished) { break }
            if ($info.LastRunTime -eq $lastRun -and $timer.Elapsed.TotalSeconds -ge 15) {
                throw ('WSLC cleanup task did not start (last result 0x{0:X8}).' -f $info.LastTaskResult)
            }
            if ($timer.Elapsed -ge $timeout) { throw 'WSLC cleanup task timed out.' }
            Start-Sleep -Milliseconds 250
        } while ($true)
        if ($info.LastTaskResult -ne 0) { throw ('WSLC cleanup task returned 0x{0:X8}.' -f $info.LastTaskResult) }
    } finally {
        try {
            if ($startRequested -and -not $finished) {
                Stop-ScheduledTask -TaskName $task -ErrorAction SilentlyContinue
                $timer = [Diagnostics.Stopwatch]::StartNew()
                while ((Get-ScheduledTask -TaskName $task).State -in 'Running', 'Queued') {
                    if ($timer.Elapsed.TotalSeconds -ge 10) { throw 'WSLC cleanup task did not stop. Wait for it to stop before starting BuckyOS.' }
                    Start-Sleep -Milliseconds 250
                }
            }
        } finally {
            if ($registered) { Unregister-ScheduledTask -TaskName $task -Confirm:$false -ErrorAction SilentlyContinue }
            if ($log) {
                try {
                    $reader = [IO.StreamReader]::new($log)
                    $buffer = [char[]]::new(16384)
                    $count = $reader.ReadBlock($buffer, 0, $buffer.Length)
                    if ($count) { Write-Host ([string]::new($buffer, 0, $count).TrimEnd()) }
                } finally { $log.Dispose() }
            }
            if (Test-Path -LiteralPath $directory) {
                # Remove only task files, without walking junctions in the temporary directory.
                foreach ($file in $scriptFile, $stateFile, $logFile) { Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue }
                try { [IO.Directory]::Delete($directory) } catch [IO.IOException] { } catch [UnauthorizedAccessException] { }
            }
        }
    }
}
# END SHARED WSLC DESKTOP TASK

function Stop-BuckyProcesses {
    param([string]$Root)
    $prefix = $Root.TrimEnd('\', '/') + '\'
    $processes = @(Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object {
        $_.ExecutablePath -and $_.ExecutablePath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -and
            $_.ProcessId -ne $PID -and $_.Name -ne 'buckyosapp.exe'
    })
    # Stop the daemon first so it cannot restart a child during shutdown.
    $processes = $processes | Sort-Object { $_.Name -notin 'node_daemon.exe', 'node-daemon.exe' }
    foreach ($entry in $processes) {
        try { $process = [Diagnostics.Process]::GetProcessById($entry.ProcessId) }
        catch [ArgumentException] { continue }
        try {
            if ($process.HasExited -or $process.MainModule.FileName -ine $entry.ExecutablePath) { continue }
            $process.Kill()
            if (-not $process.WaitForExit(10000)) { throw 'Timed out waiting for process exit.' }
        } catch {
            if (-not $process.HasExited) {
                throw "Cannot stop $($entry.Name) (PID $($entry.ProcessId), $($entry.ExecutablePath)): $_"
            }
        } finally { $process.Dispose() }
    }
}

function Find-StopRuntime {
    param([string]$Backend)
    $exe = $Backend + '.exe'
    $command = Get-Command -Name $exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($command) { return $command.Source }
    $paths = if ($Backend -eq 'wslc') { Join-Path $env:ProgramFiles 'WSL/wslc.exe' }
        else {
            Join-Path $env:ProgramFiles 'Docker/Docker/resources/bin/docker.exe'
            if ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA 'Programs/DockerDesktop/resources/bin/docker.exe' }
        }
    return $paths | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
}

function Stop-BuckyContainers {
    param([string]$Root, [string]$Backend)
    if (-not $Backend) {
        $product = Join-Path $Root 'etc/product.json'
        if ((Test-Path -LiteralPath $product) -and
            -not (Get-Content -LiteralPath $product -Raw -Encoding UTF8 | ConvertFrom-Json).capabilities.container) { return }
        $record = Join-Path $Root 'etc/container-runtime'
        $Backend = if (Test-Path -LiteralPath $record -PathType Leaf) { ([string](Get-Content -LiteralPath $record -Raw -Encoding UTF8)).Trim() }
        if (-not $Backend) { $Backend = $env:BUCKYOS_CONTAINER_RUNTIME }
        if (-not $Backend) { $Backend = if (Find-StopRuntime 'wslc') { 'wslc' } else { 'docker' } }
    }
    if ($Backend -eq 'none') { return }
    if ($Backend -notin 'docker', 'wslc') { throw "Unknown BuckyOS container runtime: $Backend" }
    if ($Backend -eq 'wslc' -and (Test-InstallerAdministrator)) {
        Invoke-WslcDesktopTask ([IO.Path]::GetTempPath()) @('Find-StopRuntime', 'Invoke-ImageCommand', 'ConvertFrom-ImageRuntimeJson',
            'Stop-ImageContainers', 'Confirm-InstallerContainersStopped') -State @{} -Action {
            $runtime = Find-StopRuntime 'wslc'
            if (-not $runtime) { throw 'wslc.exe was not found in the desktop user session.' }
            Confirm-InstallerContainersStopped $runtime
        }
    } else {
        $runtime = Find-StopRuntime $Backend
        if (-not $runtime) { throw "$Backend.exe was not found." }
        Confirm-InstallerContainersStopped $runtime
    }
}

function Stop-BuckyProcess {
  param([string]$Name)

  try {
    $processes = Get-Process -Name $Name -ErrorAction SilentlyContinue
    if ($null -eq $processes) {
      Write-Host "$Name not running"
      return
    }

    $processes | Stop-Process -Force -ErrorAction SilentlyContinue
    Write-Host "$Name killed"
  } catch {
    Write-Host "$Name not running"
  }
}

function Stop-LegacyBuckyProcesses {
    $processNames = @(
      "node-daemon",
      "node_daemon",
      "scheduler",
      "verify-hub",
      "verify_hub",
      "system-config",
      "system_config",
      "cyfs-gateway",
      "cyfs_gateway",
      "filebrowser",
      "smb-service",
      "smb_service",
      "nfs-server",
      "nfs_server",
      "aiworkspace",
      "homestation",
      "local_models",
      "repo-service",
      "repo_service",
      "control-panel",
      "control_panel",
      "aicc",
      "task_manager",
      "kmsg",
      "msg_center",
      "opendan",
      "workflow"
    )

    foreach ($name in $processNames) {
      Stop-BuckyProcess -Name $name
    }
}

$strict = $PSBoundParameters.ContainsKey('InstallRoot')
$root = if ($InstallRoot) { $InstallRoot } elseif ($env:BUCKYOS_ROOT) { $env:BUCKYOS_ROOT }
    else { Split-Path $PSScriptRoot -Parent }
try {
    if ($strict -or (Test-Path -LiteralPath (Join-Path $root 'bin/node-daemon'))) { Stop-BuckyProcesses $root }
    else { Stop-LegacyBuckyProcesses }
    Stop-BuckyContainers $root $ContainerRuntime
} catch {
    if ($strict) { throw }
    Write-Warning $_.Exception.Message
}
