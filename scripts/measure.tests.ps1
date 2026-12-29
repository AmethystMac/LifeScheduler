# Tests for the summary of measure.ps1, on made-up samples.
# Usage: ./scripts/measure.tests.ps1
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'measure.ps1')

$script:failed = 0

function Assert-Equal($Expected, $Actual, [string]$What) {
    if ("$Expected" -eq "$Actual") {
        Write-Host "ok      $What"
    } else {
        Write-Host "FAILED  $What (expected '$Expected', got '$Actual')" -ForegroundColor Red
        $script:failed++
    }
}

# Samples as they are in the file. RAM is in KB, CPU time in ms.
function Get-Rows([string[]]$Lines) {
    @('time,pid,started,role,build,ws_kb,private_kb,cpu_ms,connections,network_dlls') + $Lines | ConvertFrom-Csv
}

function Get-Group($Summary, [string]$Role, [string]$Build = 'release') {
    $Summary | Where-Object { $_.Role -eq $Role -and $_.Build -eq $Build }
}

$tray = Get-Group (Get-MeasureSummary (Get-Rows @(
    '1000,7,900,tray,release,20480,6144,500,,'
    '1010,7,900,tray,release,30720,8192,510,,'
    '1020,7,900,tray,release,21504,7168,520,,'
))) 'tray'
Assert-Equal 3 $tray.Samples 'every sample counts'
Assert-Equal 21 $tray.MedianMB 'median RAM is the middle sample, not the average'
Assert-Equal 30 $tray.HighestMB 'highest RAM'
Assert-Equal 7 $tray.MedianPrivateMB 'median private RAM'
Assert-Equal 20 $tray.Seconds 'measured time'
Assert-Equal 0.1 $tray.CpuPercent 'average CPU, without what was used before the first sample'
Assert-Equal 'True' $tray.Passed 'light and offline passes'

$tray = Get-Group (Get-MeasureSummary (Get-Rows @(
    '1000,7,900,tray,release,20480,6144,500,,'
    '1010,7,900,tray,release,20480,6144,600,,'
    '1020,8,1015,tray,release,20480,6144,30,,'
    '1030,8,1015,tray,release,20480,6144,130,,'
))) 'tray'
Assert-Equal 20 $tray.Seconds 'the time between two runs is not counted'
Assert-Equal 1 $tray.CpuPercent 'CPU is added up over a restart'
Assert-Equal 'False' $tray.Passed '1 % CPU is too much'

$tray = Get-Group (Get-MeasureSummary (Get-Rows @(
    '1000,7,900,tray,release,20480,6144,500,,'
    '1010,7,900,tray,release,20480,6144,510,,'
    '30000,7,900,tray,release,20480,6144,520,,'
    '30010,7,900,tray,release,20480,6144,530,,'
))) 'tray'
Assert-Equal 20 $tray.Seconds 'sleep is not counted as measured time'
Assert-Equal 0.1 $tray.CpuPercent 'sleep does not lower the average CPU'

$both = Get-MeasureSummary (Get-Rows @(
    '1000,7,900,tray,release,20480,6144,500,,'
    '1000,9,990,window,release,102400,51200,3000,,ws2_32.dll'
    '1010,7,900,tray,release,20480,6144,510,,'
    '1010,9,990,window,release,102400,51200,4000,,ws2_32.dll'
    '1010,5,800,tray,debug,40960,9216,100,,'
))
Assert-Equal 20 (Get-Group $both 'tray').MedianMB 'the window does not count for the tray app'
Assert-Equal 100 (Get-Group $both 'window').MedianMB 'the window has its own numbers'
Assert-Equal 'True' (Get-Group $both 'window').Passed 'the RAM and CPU goals are not for the window'
Assert-Equal 'ws2_32.dll' (Get-Group $both 'window').NetworkDlls 'network DLLs are listed'
Assert-Equal '' (Get-Group $both 'tray').NetworkDlls 'network DLLs of the window are not listed for the tray app'
Assert-Equal 40 (Get-Group $both 'tray' 'debug').MedianMB 'debug and release builds are kept apart'

$both = Get-MeasureSummary (Get-Rows @(
    '1000,7,900,tray,release,20480,6144,500,,'
    '1000,9,990,window,release,20480,6144,500,TCP 192.0.2.1:443,ws2_32.dll'
    '1010,7,900,tray,release,20480,6144,510,TCP 192.0.2.1:443;UDP 0.0.0.0:5353,'
    '1020,7,900,tray,release,20480,6144,520,TCP 192.0.2.1:443,'
))
Assert-Equal 'False' (Get-Group $both 'tray').Passed 'a connection fails'
Assert-Equal 'TCP 192.0.2.1:443, UDP 0.0.0.0:5353' (Get-Group $both 'tray').Connections 'each connection is listed once'
Assert-Equal 'False' (Get-Group $both 'window').Passed 'a connection of the window fails too'

$heavy = Get-MeasureSummary (Get-Rows @(
    '1000,7,900,tray,release,30720,6144,500,,'
    '1000,5,900,tray,debug,30820,6144,500,,'
))
Assert-Equal 'True' (Get-Group $heavy 'tray').Passed 'exactly 30 MB is fine'
Assert-Equal 'False' (Get-Group $heavy 'tray' 'debug').Passed 'more than 30 MB is too much, however little'

Assert-Equal 0 @(Get-MeasureSummary @()).Count 'no samples, no summary'

$netstat = @(
    ''
    'Active Connections'
    ''
    '  Proto  Local Address          Foreign Address        State           PID'
    '  TCP    0.0.0.0:135            0.0.0.0:0              LISTENING       77'
    '  TCP    192.0.2.7:50123        192.0.2.1:443          ESTABLISHED     7'
    '  TCP    [::1]:50124            [::1]:80               SYN_SENT        7'
    '  UDP    0.0.0.0:5353           *:*                                    7'
)
Assert-Equal 'TCP 192.0.2.7:50123 to 192.0.2.1:443, TCP [::1]:50124 to [::1]:80, UDP 0.0.0.0:5353 to *:*' (@(Get-Connections $netstat 7) -join ', ') 'connections of one process are found'
Assert-Equal 1 @(Get-Connections $netstat 77).Count 'a process that only listens counts too'
Assert-Equal 0 @(Get-Connections $netstat 443).Count 'a port is not taken for a process'

Assert-Equal 'tray' (Get-Role '"C:\ui\lifescheduler.exe"' $false) 'the app without arguments is the tray app'
Assert-Equal 'window' (Get-Role '"C:\x\lifescheduler.exe" --ui today' $true) 'the app with --ui is the window'
Assert-Equal 'window' (Get-Role '"C:\x\lifescheduler.exe"' $true) 'starting the app again while it runs opens the window'
Assert-Equal 'probe' (Get-Role '"C:\x\lifescheduler.exe" --probe' $false) 'the diagnostic mode is not the tray app'

if ($script:failed -gt 0) {
    Write-Host "$script:failed failed" -ForegroundColor Red
    exit 1
}
Write-Host 'All script tests passed.' -ForegroundColor Green
exit 0
