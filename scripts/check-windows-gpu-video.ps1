# Plays a video in a packaged Flick on the desktop and checks that libmpv
# presents it through its Direct3D 11 output, in a child window beneath
# Flick's interface, and not in software.
#
# Flick starts on a throwaway profile with the video repeating, silently, and
# its window is moved to a known place. The script waits for Flick's log to
# say libmpv's Direct3D 11 output opened and the first picture was shown, and
# fails on the software fallback. It then captures the whole screen twice:
# with the pointer away from Flick once the controls have hidden
# (video.png), and with the pointer over the video, which brings the
# controls over the picture (controls.png). In each, the middle of the video
# area must show many colors, as the test pattern has, and differ from the
# same place on the desktop captured before Flick started (desktop.png): a
# blank area, or the desktop showing through where nothing is drawn, means
# the picture isn't on screen. Logs and captures go to -OutputDir.
param(
    [Parameter(Mandatory = $true)]
    [string] $Executable,
    [Parameter(Mandatory = $true)]
    [string] $Video,
    [Parameter(Mandatory = $true)]
    [string] $OutputDir
)

$ErrorActionPreference = 'Stop'
# Say where a failure happened; the step's own message names only this script.
trap {
    Write-Host "::error::$($_.Exception.Message)"
    Write-Host $_.InvocationInfo.PositionMessage
    Write-Host $_.ScriptStackTrace
    break
}
# A runner without a desktop can't show windows at all; say so instead of
# failing.
if (-not [Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) {
    Write-Host '::warning::Skipped the GPU video check: this runner has no interactive desktop session.'
    exit 0
}

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class FlickDesktop {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window, int x, int y, int width, int height, bool repaint);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT rect);
}
'@
# Captures and window positions in physical pixels.
[FlickDesktop]::SetProcessDPIAware() | Out-Null

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = (Resolve-Path -LiteralPath $OutputDir).Path
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
Write-Host "Primary screen: $($screen.Width)x$($screen.Height)"
if ([System.Windows.Forms.SystemInformation]::TerminalServerSession) {
    # Flick draws in software over remote desktop unless told otherwise; the
    # point here is the Direct3D 11 output, so ask for it.
    Write-Host '::warning::This runner is a remote desktop session; FLICK_PRESENTATION=gpu asks Flick for the GPU anyway.'
    $env:FLICK_PRESENTATION = 'gpu'
}

$profileDir = Join-Path ([System.IO.Path]::GetTempPath()) "flick-gpu-$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $profileDir | Out-Null
$env:FLICK_SETTINGS_PATH = Join-Path $profileDir 'settings.json'
$env:FLICK_DATA_DIR = Join-Path $profileDir 'data'
$env:FLICK_DOWNLOAD_DIR = Join-Path $profileDir 'downloads'
$env:FLICK_LOCAL_TRANSFERS = '1'
$env:FLICK_AUDIO = 'null'
# Skip first-run setup and the seeding question so the player shows.
'{"remote":{"setup_done":true},"transfers":{"seed_completed":true},"appearance":{"language":"en"}}' |
    Set-Content -LiteralPath $env:FLICK_SETTINGS_PATH -Encoding ASCII
$log = Join-Path $env:FLICK_DATA_DIR 'logs/flick.log'
$presenting = "Presenting video through libmpv's Direct3D 11 output"
$software = 'drawing video in software'
$shown = 'First video presentation submitted'

# Windows PowerShell's Get-Content -Raw gives $null for an empty file, which
# Flick's log is until its first line, and a cast inside an `if` still let
# $null through once in CI; interpolating always yields a string. A read
# that races Flick's first write counts as empty, to be read again.
function Read-Log {
    $text = $null
    if (Test-Path -LiteralPath $log) {
        $text = Get-Content -LiteralPath $log -Raw -ErrorAction SilentlyContinue
    }
    return "$text"
}

function Wait-For([scriptblock] $Ready, [string] $Description, [int] $Seconds = 30) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    do {
        if ($process.HasExited) { throw "Flick exited with status $($process.ExitCode) before $Description." }
        if ((Read-Log).Contains($software)) { throw "Flick fell back to drawing video in software." }
        $value = & $Ready
        if ($value) { return $value }
        Start-Sleep -Milliseconds 250
    } while ((Get-Date) -lt $deadline)
    throw "Timed out waiting for $Description."
}

# The colors on a 16 by 16 grid over the middle half of the video area, in
# the window's client area below the title bar.
function Get-Samples([System.Drawing.Bitmap] $Bitmap, $Rect) {
    $left = $Rect.Left + ($Rect.Right - $Rect.Left) / 4
    $top = $Rect.Top + 48 + ($Rect.Bottom - $Rect.Top - 48) / 4
    $width = ($Rect.Right - $Rect.Left) / 2
    $height = ($Rect.Bottom - $Rect.Top - 48) / 2
    for ($row = 0; $row -lt 16; $row++) {
        for ($column = 0; $column -lt 16; $column++) {
            $x = [Math]::Min([Math]::Max([int]($left + $width * $column / 15), 0), $Bitmap.Width - 1)
            $y = [Math]::Min([Math]::Max([int]($top + $height * $row / 15), 0), $Bitmap.Height - 1)
            $Bitmap.GetPixel($x, $y).ToArgb()
        }
    }
}

function Get-Screen {
    $bitmap = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try { $graphics.CopyFromScreen($screen.Left, $screen.Top, 0, 0, $bitmap.Size) }
    finally { $graphics.Dispose() }
    $bitmap
}

function Save-Screen([string] $Name, $Rect) {
    $path = Join-Path $OutputDir $Name
    $bitmap = Get-Screen
    try {
        $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
        $samples = @(Get-Samples $bitmap $Rect)
    }
    finally { $bitmap.Dispose() }
    $before = @(Get-Samples $desktop $Rect)
    $colors = @($samples | Sort-Object -Unique).Count
    $same = 0
    for ($i = 0; $i -lt $samples.Count; $i++) {
        if ($samples[$i] -eq $before[$i]) { $same++ }
    }
    Write-Host "Captured $path; the middle of the video area shows $colors colors, and $same of $($samples.Count) points match the desktop."
    if ($colors -lt 24) {
        throw "The middle of the video area in $Name shows only $colors colors: the picture isn't on screen."
    }
    if ($same -gt $samples.Count / 4) {
        throw "The middle of the video area in $Name matches the desktop at $same of $($samples.Count) points: the desktop shows through, not the picture."
    }
}

# The pointer starts away from where Flick's window goes, and the desktop
# there is what shows through if Flick draws nothing and libmpv's window
# isn't composed.
[FlickDesktop]::SetCursorPos($screen.Width - 2, $screen.Height - 2) | Out-Null
$desktop = Get-Screen
$desktop.Save((Join-Path $OutputDir 'desktop.png'), [System.Drawing.Imaging.ImageFormat]::Png)
$process = $null
try {
    # Windows PowerShell joins arguments without quoting them.
    $arguments = @('--new-instance', '--repeat', ('"{0}"' -f (Resolve-Path -LiteralPath $Video).Path))
    $process = Start-Process -FilePath (Resolve-Path -LiteralPath $Executable).Path -ArgumentList $arguments -PassThru
    $window = Wait-For {
        $process.Refresh()
        $handle = $process.MainWindowHandle
        if ($handle -ne [IntPtr]::Zero -and [FlickDesktop]::IsWindowVisible($handle)) { $handle }
    } 'the Flick window'
    # Flick's smallest window, near the top-left corner, leaving the rest of
    # the screen for the pointer.
    [FlickDesktop]::MoveWindow($window, 40, 40, 800, 500, $true) | Out-Null
    $null = Wait-For { (Read-Log).Contains($presenting) } 'the Direct3D 11 output'
    $null = Wait-For { (Read-Log).Contains($shown) } 'the first picture'
    Write-Host 'Flick presents the video through libmpv''s Direct3D 11 output.'
    $rect = New-Object FlickDesktop+RECT
    [FlickDesktop]::GetWindowRect($window, [ref] $rect) | Out-Null
    Write-Host "Flick's window: ($($rect.Left), $($rect.Top)) to ($($rect.Right), $($rect.Bottom))"

    # The controls hide a few seconds after the pointer last moved.
    Start-Sleep -Seconds 5
    Save-Screen 'video.png' $rect

    # Over the video, the pointer brings the controls back: the move must
    # reach Flick's window through the video window above it.
    $x = [int](($rect.Left + $rect.Right) / 2)
    $y = [int](($rect.Top + $rect.Bottom) / 2)
    [FlickDesktop]::SetCursorPos($x, $y) | Out-Null
    Start-Sleep -Milliseconds 150
    [FlickDesktop]::SetCursorPos($x + 12, $y + 8) | Out-Null
    Start-Sleep -Milliseconds 700
    Save-Screen 'controls.png' $rect
    if ($process.HasExited) { throw "Flick exited with status $($process.ExitCode)." }
    if ((Read-Log).Contains($software)) { throw 'Flick fell back to drawing video in software.' }
}
finally {
    $desktop.Dispose()
    if ($null -ne $process -and -not $process.HasExited) {
        Stop-Process -Id $process.Id -Force
        $process.WaitForExit()
    }
    $logs = Join-Path $env:FLICK_DATA_DIR 'logs'
    if (Test-Path -LiteralPath $logs) {
        Copy-Item -Path (Join-Path $logs '*') -Destination $OutputDir -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath $log) {
            Write-Host '--- flick.log'
            Get-Content -LiteralPath $log | Write-Host
        }
        $mpvLog = Join-Path $logs 'mpv.log'
        if (Test-Path -LiteralPath $mpvLog) {
            Write-Host '--- mpv.log: video output and decoding'
            Select-String -LiteralPath $mpvLog -Pattern 'vo/|VO:|d3d11|hwdec|Using hardware|swapchain|\[e\]|\[f\]|\[w\]' |
                Select-Object -First 120 | ForEach-Object { Write-Host $_.Line }
        }
    }
    Remove-Item -LiteralPath $profileDir -Recurse -Force -ErrorAction SilentlyContinue
}
