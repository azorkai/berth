<#
.SYNOPSIS
  Measure the memory and CPU of berth, or of any other process by name (for example the
  Docker Desktop window processes) on the same machine.

.EXAMPLE
  # berth: starts the release build with the built-in demo data in an off-screen,
  # never-activated window and measures it.
  ./scripts/measure.ps1

.EXAMPLE
  # berth against the real engine that is already running:
  ./scripts/measure.ps1 -Live

.EXAMPLE
  # Docker Desktop: open its dashboard window on the Containers page, leave it idle,
  # then sum every process whose name matches.
  ./scripts/measure.ps1 -Process "Docker Desktop"

.NOTES
  CPU is reported as "% of one core" (100 = one core fully busy) and as % of the whole machine.
  Memory is the working set (what Task Manager shows) and private bytes, summed over all
  matching processes.
#>
param(
    [string]$Process,
    [switch]$Live,
    [int]$Warmup = 15,
    [int]$Window = 30,
    [string]$Exe = "$PSScriptRoot\..\target\release\berth.exe"
)

$ErrorActionPreference = "Stop"
$cores = [Environment]::ProcessorCount

function Get-Procs {
    if ($Process) { Get-Process -Name $Process -ErrorAction SilentlyContinue }
    else { Get-Process -Name berth -ErrorAction SilentlyContinue }
}

$child = $null
if (-not $Process) {
    $secs = $Warmup + $Window + 10
    $argList = @("--measure", "--seconds", "$secs")
    if (-not $Live) { $argList += "--demo" }
    $child = Start-Process -FilePath $Exe -ArgumentList $argList -PassThru
    Write-Host "berth started (pid $($child.Id)), warming up $Warmup s..."
} else {
    Write-Host "measuring '$Process' processes, warming up $Warmup s..."
}
Start-Sleep -Seconds $Warmup

$p0 = Get-Procs
if (-not $p0) { throw "no matching process" }
$cpu0 = ($p0 | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$t0 = Get-Date
$peakWs = 0
$samples = @()
while (((Get-Date) - $t0).TotalSeconds -lt $Window) {
    Start-Sleep -Seconds 2
    $ps = Get-Procs
    $ws = ($ps | Measure-Object -Property WorkingSet64 -Sum).Sum
    $samples += $ws
    if ($ws -gt $peakWs) { $peakWs = $ws }
}
$p1 = Get-Procs
$cpu1 = ($p1 | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$elapsed = ((Get-Date) - $t0).TotalSeconds
$ws1 = ($p1 | Measure-Object -Property WorkingSet64 -Sum).Sum
$priv1 = ($p1 | Measure-Object -Property PrivateMemorySize64 -Sum).Sum
$avgWs = ($samples | Measure-Object -Average).Average

$oneCore = 100.0 * ($cpu1 - $cpu0) / $elapsed
"{0,-28} {1}" -f "processes", ($p1 | Measure-Object).Count
"{0,-28} {1:N0} MB (avg {2:N0}, peak {3:N0})" -f "working set", ($ws1 / 1MB), ($avgWs / 1MB), ($peakWs / 1MB)
"{0,-28} {1:N0} MB" -f "private bytes", ($priv1 / 1MB)
"{0,-28} {1:N1} % of one core ({2:N2} % of {3} logical cores)" -f "CPU (avg over $Window s)", $oneCore, ($oneCore / $cores), $cores

if ($child -and -not $child.HasExited) { Stop-Process -Id $child.Id -ErrorAction SilentlyContinue }
