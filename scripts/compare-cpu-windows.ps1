# Measures how much CPU Flick and VLC use to play the same video on this
# Windows desktop, one player at a time, silently, in the same 800x500
# window: Flick through libmpv's Direct3D 11 output, Flick drawing in
# software, and VLC with its Direct3D 11 output. Each player warms up for a
# few seconds, then its process CPU time and the Desktop Window Manager's are
# read over -Seconds. On a CI runner Direct3D 11 is WARP, Microsoft's
# software rasterizer, and there is no hardware decoder, so both players
# decode on the CPU and "GPU" work runs on the CPU too: the numbers compare
# total work under the same conditions, not power on real hardware. Writes
# a table to the console, to -OutputDir, and to the job summary.
param(
    [Parameter(Mandatory = $true)]
    [string] $Executable,
    [Parameter(Mandatory = $true)]
    [string] $Vlc,
    [Parameter(Mandatory = $true)]
    [string] $Video,
    [Parameter(Mandatory = $true)]
    [string] $OutputDir,
    [int] $Seconds = 20,
    [int] $WarmUp = 6
)

$ErrorActionPreference = 'Stop'
if (-not [Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) {
    Write-Host '::warning::Skipped the CPU comparison: this runner has no interactive desktop session.'
    exit 0
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class CompareDesktop {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window, int x, int y, int width, int height, bool repaint);
}
'@
[CompareDesktop]::SetProcessDPIAware() | Out-Null
Add-Type -AssemblyName System.Windows.Forms
$remote = [System.Windows.Forms.SystemInformation]::TerminalServerSession

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = (Resolve-Path -LiteralPath $OutputDir).Path
$Video = (Resolve-Path -LiteralPath $Video).Path
# The pointer stays out of the window, so Flick's controls stay hidden.
[CompareDesktop]::SetCursorPos(1000, 740) | Out-Null

function Get-CpuSeconds([int[]] $Ids) {
    $total = 0.0
    foreach ($id in $Ids) {
        $process = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($null -eq $process) { continue }
        try { $total += $process.TotalProcessorTime.TotalSeconds }
        catch { return [double]::NaN }
    }
    $total
}

function Measure-Player([string] $Name, [string] $Path, [string[]] $Arguments, [hashtable] $Environment, [string] $Ready) {
    $saved = @{}
    foreach ($key in $Environment.Keys) {
        $saved[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key, $Environment[$key])
    }
    $process = $null
    try {
        $process = Start-Process -FilePath $Path -ArgumentList $Arguments -PassThru
        $deadline = (Get-Date).AddSeconds(40)
        $window = [IntPtr]::Zero
        while ((Get-Date) -lt $deadline) {
            if ($process.HasExited) { throw "$Name exited with status $($process.ExitCode) before showing a window." }
            $process.Refresh()
            $handle = $process.MainWindowHandle
            if ($handle -ne [IntPtr]::Zero -and [CompareDesktop]::IsWindowVisible($handle)) { $window = $handle; break }
            Start-Sleep -Milliseconds 250
        }
        if ($window -eq [IntPtr]::Zero) { throw "Timed out waiting for the $Name window." }
        [CompareDesktop]::MoveWindow($window, 40, 40, 800, 500, $true) | Out-Null
        if ($Ready) {
            $log = Join-Path $Environment['FLICK_DATA_DIR'] 'logs/flick.log'
            while ((Get-Date) -lt $deadline) {
                if ((Test-Path -LiteralPath $log) -and ([string](Get-Content -LiteralPath $log -Raw)).Contains($Ready)) { break }
                if ($process.HasExited) { throw "$Name exited before its first picture." }
                Start-Sleep -Milliseconds 250
            }
        }
        Start-Sleep -Seconds $WarmUp
        $dwm = @(Get-Process -Name dwm -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
        $playerBefore = Get-CpuSeconds @($process.Id)
        $dwmBefore = Get-CpuSeconds $dwm
        $clock = [Diagnostics.Stopwatch]::StartNew()
        Start-Sleep -Seconds $Seconds
        $playerAfter = Get-CpuSeconds @($process.Id)
        $dwmAfter = Get-CpuSeconds $dwm
        $elapsed = $clock.Elapsed.TotalSeconds
        if ($process.HasExited) { throw "$Name exited while it was measured." }
        $memory = [Math]::Round((Get-Process -Id $process.Id).WorkingSet64 / 1MB)
        Add-Type -AssemblyName System.Drawing
        $bitmap = New-Object System.Drawing.Bitmap 880, 580
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        try { $graphics.CopyFromScreen(0, 0, 0, 0, $bitmap.Size) } finally { $graphics.Dispose() }
        $bitmap.Save((Join-Path $OutputDir "$($Name -replace '[^A-Za-z0-9]+', '-').png"), [System.Drawing.Imaging.ImageFormat]::Png)
        $bitmap.Dispose()
        [pscustomobject]@{
            Player = $Name
            Cpu = [Math]::Round(100 * ($playerAfter - $playerBefore) / $elapsed, 1)
            Dwm = [Math]::Round(100 * ($dwmAfter - $dwmBefore) / $elapsed, 1)
            MemoryMB = $memory
        }
    }
    finally {
        if ($null -ne $process -and -not $process.HasExited) {
            Stop-Process -Id $process.Id -Force
            $process.WaitForExit()
        }
        foreach ($key in $saved.Keys) { [Environment]::SetEnvironmentVariable($key, $saved[$key]) }
        Start-Sleep -Seconds 2
    }
}

function New-FlickProfile([string] $Presentation) {
    $dir = Join-Path ([System.IO.Path]::GetTempPath()) "flick-compare-$([guid]::NewGuid())"
    New-Item -ItemType Directory -Path $dir | Out-Null
    '{"remote":{"setup_done":true},"transfers":{"seed_completed":true},"appearance":{"language":"en"}}' |
        Set-Content -LiteralPath (Join-Path $dir 'settings.json') -Encoding ASCII
    @{
        FLICK_SETTINGS_PATH = Join-Path $dir 'settings.json'
        FLICK_DATA_DIR = Join-Path $dir 'data'
        FLICK_DOWNLOAD_DIR = Join-Path $dir 'downloads'
        FLICK_LOCAL_TRANSFERS = '1'
        FLICK_AUDIO = 'null'
        FLICK_PRESENTATION = $Presentation
    }
}

$quoted = '"{0}"' -f $Video
$flickPath = (Resolve-Path -LiteralPath $Executable).Path
$results = @()
$gpu = New-FlickProfile $(if ($remote) { 'gpu' } else { '' })
$results += Measure-Player 'Flick, Direct3D 11' $flickPath @('--new-instance', '--repeat', $quoted) $gpu 'First video presentation submitted'
$gpuLog = [string](Get-Content -LiteralPath (Join-Path $gpu['FLICK_DATA_DIR'] 'logs/flick.log') -Raw -ErrorAction SilentlyContinue)
if (-not $gpuLog.Contains("Presenting video through libmpv's Direct3D 11 output")) {
    Write-Host '::warning::Flick did not use its Direct3D 11 output in the CPU comparison.'
}
$software = New-FlickProfile 'software'
$results += Measure-Player 'Flick, software' $flickPath @('--new-instance', '--repeat', $quoted) $software 'First video presentation submitted'
# VLC's dummy interface shows only the video window; adummy discards sound.
$vlcArguments = @('--intf=dummy', '--dummy-quiet', '--aout=adummy', '--loop', '--no-video-title-show',
    '--no-snapshot-preview', '--vout=direct3d11', $quoted)
$results += Measure-Player 'VLC 3.0.24, Direct3D 11' (Resolve-Path -LiteralPath $Vlc).Path $vlcArguments @{} ''

$table = @('| Player | Process CPU | Desktop Window Manager | Working set |', '| --- | --- | --- | --- |')
foreach ($row in $results) {
    $table += "| $($row.Player) | $($row.Cpu)% | $($row.Dwm)% | $($row.MemoryMB) MB |"
}
$heading = "CPU while playing $([System.IO.Path]::GetFileName($Video)) on Windows ($Seconds s after $WarmUp s warm-up, % of one core, WARP software rendering)"
$text = @("### $heading", '') + $table
$text | Write-Host
$text | Set-Content -LiteralPath (Join-Path $OutputDir 'cpu.md') -Encoding UTF8
if ($env:GITHUB_STEP_SUMMARY) { $text + '' | Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY -Encoding UTF8 }
