# Measures the running app: RAM, CPU, network connections and loaded network DLLs.
# The samples go to target\measure\<start time>.csv. They contain no window titles.
#
# Usage:
#   ./scripts/measure.ps1                 # measure until Ctrl+C, then show the summary
#   ./scripts/measure.ps1 -Hours 12       # stop by itself after 12 hours
#   ./scripts/measure.ps1 -Summary        # only show the summary of the newest measurement
#   ./scripts/measure.ps1 -Summary -Csv x.csv
#
# The exit code is 0 if all goals are met and 1 if not.
param(
    [switch]$Summary,
    [string]$Csv,
    [ValidateRange(1, 20)][int]$Seconds = 10,
    [double]$Hours = 0
)

# The goals for the tray app, which runs all day. The window only runs while it is open.
# About 9 MB of it are DLLs that Windows loads into the app with the first notification.
$MaxMedianMB = 30
$MaxCpuPercent = 1
# Two samples further apart than this had a sleep or a pause of the measurement between them.
$MaxGapSeconds = 60
# Without one of these in the process, Windows offers no usual way to open a connection.
$NetworkDllPattern = '^(ws2_32|wsock32|mswsock|winhttp|wininet|webio|dnsapi|urlmon|msquic)\.dll$'

function Get-Median([long[]]$Values) {
    $sorted = @($Values | Sort-Object)
    $middle = [math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2 -eq 1) { return $sorted[$middle] }
    ($sorted[$middle - 1] + $sorted[$middle]) / 2
}

# The different entries of a column whose cells are lists like "a;b".
function Get-Listed($Rows, [string]$Column) {
    @($Rows | ForEach-Object { $_.$Column -split ';' } | Where-Object { $_ } | Sort-Object -Unique) -join ', '
}

# One result for the tray app and one for the window, for each build that was running.
function Get-MeasureSummary($Rows) {
    foreach ($group in @($Rows | Group-Object role, build)) {
        $cpuMs = 0
        $measured = 0
        foreach ($run in @($group.Group | Group-Object pid, started)) {
            $previous = $null
            foreach ($row in @($run.Group | Sort-Object { [long]$_.time })) {
                if ($previous) {
                    $gap = [long]$row.time - [long]$previous.time
                    if ($gap -le $MaxGapSeconds) {
                        $measured += $gap
                        $cpuMs += [long]$row.cpu_ms - [long]$previous.cpu_ms
                    }
                }
                $previous = $row
            }
        }

        $ram = @($group.Group | ForEach-Object { [long]$_.ws_kb })
        $median = Get-Median $ram
        $cpu = if ($measured -gt 0) { $cpuMs / 10 / $measured } else { 0 }
        $connections = Get-Listed $group.Group 'connections'
        $role = $group.Group[0].role
        $light = $role -ne 'tray' -or ($median -le $MaxMedianMB * 1024 -and $cpu -lt $MaxCpuPercent)

        [pscustomobject]@{
            Role            = $role
            Build           = $group.Group[0].build
            Samples         = $group.Count
            Seconds         = $measured
            MedianMB        = [math]::Round($median / 1024, 1)
            HighestMB       = [math]::Round(($ram | Measure-Object -Maximum).Maximum / 1024, 1)
            MedianPrivateMB = [math]::Round((Get-Median @($group.Group | ForEach-Object { [long]$_.private_kb })) / 1024, 1)
            CpuPercent      = [math]::Round($cpu, 3)
            Connections     = $connections
            NetworkDlls     = Get-Listed $group.Group 'network_dlls'
            Passed          = $light -and -not $connections
        }
    }
}

# The connections of one process, from the output of `netstat -ano`.
function Get-Connections([string[]]$Lines, [int]$ProcessId) {
    foreach ($line in $Lines) {
        # The columns are: protocol, local address, remote address, state (only TCP), process.
        $cells = -split $line
        if ($cells.Count -ge 4 -and $cells[0] -in 'TCP', 'UDP' -and $cells[-1] -eq "$ProcessId") {
            "$($cells[0]) $($cells[1]) to $($cells[2])"
        }
    }
}

# Whether a process is the tray app or the window. Starting the app again while the tray app runs opens the
# window in the new process, so there the command line alone doesn't tell.
function Get-Role([string]$CommandLine, [bool]$TrayRuns) {
    if ($CommandLine -match '\s--probe\b') { 'probe' }
    elseif ($TrayRuns -or $CommandLine -match '\s--ui\b') { 'window' }
    else { 'tray' }
}

# The role of each process seen so far. Looking it up is slow, and it never changes.
$script:roles = @{}

# One line of the file for each running process of the app.
function Get-Sample {
    # The oldest first: only one tray app can run, and it was there before a second start.
    $processes = @(Get-Process -Name lifescheduler -ErrorAction SilentlyContinue | Sort-Object StartTime)
    if (-not $processes) { return }
    # Windows itself always has open ports, so an empty list is an error and must not look like "none".
    $netstat = @(netstat -ano)
    if ($LASTEXITCODE -ne 0 -or -not ($netstat -match '^\s*TCP\s')) { throw 'netstat gave no list' }

    $trayRuns = $false
    foreach ($process in $processes) {
        $key = "$($process.Id) $($process.StartTime.Ticks)"
        if (-not $script:roles.ContainsKey($key)) {
            $command = (Get-CimInstance Win32_Process -Filter "ProcessId=$($process.Id)" -ErrorAction Stop).CommandLine
            if (-not $command) { throw 'the command line could not be read' }
            $script:roles[$key] = Get-Role $command $trayRuns
        }
        $role = $script:roles[$key]
        if ($role -eq 'tray') { $trayRuns = $true }

        $modules = @($process.Modules | ForEach-Object { $_.ModuleName })
        $dlls = if ($modules) { @($modules -match $NetworkDllPattern) } else { @('(could not be read)') }
        @(
            [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
            $process.Id
            ([DateTimeOffset]$process.StartTime).ToUnixTimeSeconds()
            $role
            (Split-Path (Split-Path $process.Path) -Leaf) -replace ',', ' '
            [long]($process.WorkingSet64 / 1KB)
            [long]($process.PrivateMemorySize64 / 1KB)
            [long]$process.TotalProcessorTime.TotalMilliseconds
            @(Get-Connections $netstat $process.Id) -join ';'
            $dlls -join ';'
        ) -join ','
    }
}

# Shows the results and returns whether all goals are met.
function Show-Summary([string]$Path) {
    $results = @(Get-MeasureSummary @(Import-Csv $Path))
    Write-Host "Summary of $Path"
    foreach ($result in $results) {
        $color = if ($result.Passed) { 'Green' } else { 'Red' }
        $verdict = if ($result.Passed) { 'PASSED' } else { 'FAILED' }
        $goal = if ($result.Role -eq 'tray') { @(" (goal: $MaxMedianMB or less)", " (goal: under $MaxCpuPercent %)") } else { @('', '') }
        Write-Host "`n$($result.Role), $($result.Build) build: $verdict" -ForegroundColor $color
        Write-Host "  measured time    $([math]::Round($result.Seconds / 3600, 2)) h, $($result.Samples) samples"
        Write-Host "  RAM, median      $($result.MedianMB) MB$($goal[0])"
        Write-Host "  RAM, highest     $($result.HighestMB) MB"
        Write-Host "  RAM, private     $($result.MedianPrivateMB) MB (median)"
        Write-Host "  CPU, average     $($result.CpuPercent) % of one core$($goal[1])"
        Write-Host "  connections      $(if ($result.Connections) { $result.Connections } else { 'none' })"
        Write-Host "  network DLLs     $(if ($result.NetworkDlls) { "$($result.NetworkDlls) (a very short connection could have been missed)" } else { 'none' })"
    }
    if (-not ($results | Where-Object Role -eq 'tray')) {
        Write-Host "`nThe tray app was not running during the measurement." -ForegroundColor Red
        return $false
    }
    -not ($results | Where-Object { -not $_.Passed })
}

# The tests load this file only for its functions.
if ($MyInvocation.InvocationName -eq '.') { return }

$ErrorActionPreference = 'Stop'
$folder = Join-Path (Split-Path $PSScriptRoot -Parent) 'target\measure'

if ($Summary) {
    if (-not $Csv) {
        $newest = Get-ChildItem $folder -Filter *.csv -ErrorAction SilentlyContinue | Sort-Object Name | Select-Object -Last 1
        if (-not $newest) {
            Write-Host 'Nothing has been measured yet. Run ./scripts/measure.ps1 first.' -ForegroundColor Red
            exit 1
        }
        $Csv = $newest.FullName
    }
    if (Show-Summary $Csv) { exit 0 } else { exit 1 }
}

if (-not $Csv) {
    New-Item -ItemType Directory -Force $folder | Out-Null
    $Csv = Join-Path $folder "$(Get-Date -Format 'yyyy-MM-dd_HHmmss').csv"
}
'time,pid,started,role,build,ws_kb,private_kb,cpu_ms,connections,network_dlls' | Out-File $Csv -Encoding ascii
Write-Host "Measuring every $Seconds s into $Csv"
Write-Host 'Use the PC as usual. Press Ctrl+C to stop and see the summary.'

$end = if ($Hours -gt 0) { (Get-Date).AddHours($Hours) } else { [DateTime]::MaxValue }
$passed = $false
try {
    while ((Get-Date) -lt $end) {
        # A process that ends while it is being read must not end a measurement of a whole day.
        try {
            Get-Sample | Out-File $Csv -Append -Encoding ascii
        } catch {
            Write-Host "$(Get-Date -Format 'HH:mm:ss') sample skipped: $_" -ForegroundColor Yellow
        }
        Start-Sleep -Seconds $Seconds
    }
} finally {
    $passed = Show-Summary $Csv
}
if ($passed) { exit 0 } else { exit 1 }
