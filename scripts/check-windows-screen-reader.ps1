# Runs NVDA on a packaged Flick and checks what it says.
#
# NvdaInstaller is NV Access's NVDA launcher, which the workflow downloads
# and checks against its published SHA-256. The script makes a portable copy
# of NVDA from it and runs that with the silence synthesizer, so nothing is
# spoken aloud, and its log at the input/output level, which records every
# utterance as "Speaking [...]". Flick starts on a throwaway profile whose
# library holds Video, titled "Screen reader test". The script then uses
# Flick through the keyboard, as a blind user would, and listens after each
# key:
#
# 1. It brings Flick's window to the front, and NVDA must name it.
# 2. It tabs until NVDA has said the Home and Settings sidebar items as tabs
#    and some button by name and role.
# 3. It moves back to Settings and presses Enter: NVDA must announce the page.
# 4. It goes back to Home the same way, tabs to the video, and presses Enter:
#    NVDA must say "Playing Screen reader test".
# 5. It presses Space: NVDA must say "Paused". It tabs to the play button,
#    which NVDA must read as "Play (Space)", a button, and presses Space on
#    it: NVDA must say "Playing".
#
# OutputDir gets speech.txt (every utterance in order), transcript.txt (each
# key and what followed it), NVDA's logs, Flick's logs, and a screenshot at
# the end. A failure prints the transcript, the end of NVDA's log, and
# Flick's UI Automation tree.
param(
    [Parameter(Mandatory = $true)] [string] $Executable,
    [Parameter(Mandatory = $true)] [string] $NvdaInstaller,
    [Parameter(Mandatory = $true)] [string] $Video,
    [Parameter(Mandatory = $true)] [string] $OutputDir
)

$ErrorActionPreference = 'Stop'
if (-not [Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) {
    Write-Host '::warning::Skipped the NVDA check: this runner has no interactive desktop session.'
    exit 0
}

$title = 'Screen reader test'
# More than the library or the player has controls, so a missing item fails
# after a full cycle rather than never.
$maxTabs = 60

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class FlickKeys {
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint type);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] static extern bool SystemParametersInfo(uint action, uint param, IntPtr value, uint flags);
    const uint KeyUp = 2;

    // NVDA sets the system's screen reader flag while it runs and clears it
    // when it quits, but not if it is killed. Later steps' Flick would then
    // keep its player controls up.
    public static void ClearScreenReaderFlag() {
        // SPI_SETSCREENREADER, off, sending WM_SETTINGCHANGE.
        SystemParametersInfo(0x0047, 0, IntPtr.Zero, 2);
    }

    static void Key(byte vk, bool down) {
        keybd_event(vk, (byte)MapVirtualKey(vk, 0), down ? 0 : KeyUp, UIntPtr.Zero);
    }

    public static void Press(byte vk, bool shift) {
        if (shift) Key(0x10, true);
        Key(vk, true);
        Key(vk, false);
        if (shift) Key(0x10, false);
    }

    // Windows lets a process bring a window to the front after it has sent
    // input, so a background script presses and releases Alt first.
    public static bool Focus(IntPtr window) {
        if (GetForegroundWindow() == window) return true;
        ShowWindow(window, 5);
        Key(0x12, true);
        Key(0x12, false);
        SetForegroundWindow(window);
        return GetForegroundWindow() == window;
    }
}
'@
[FlickKeys]::SetProcessDPIAware() | Out-Null
$automation = [System.Windows.Automation.AutomationElement]

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$work = Join-Path ([System.IO.Path]::GetTempPath()) "flick-nvda-$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $work | Out-Null
$nvdaConfig = Join-Path $work 'nvda-config'
New-Item -ItemType Directory -Path $nvdaConfig | Out-Null
$nvdaLog = Join-Path $OutputDir 'nvda.log'
# The silence synthesizer, no sounds, dialogs, or update checks. Schema 25
# is NVDA 2026.3's, so the file needs no upgrade.
@(
    'schemaVersion = 25',
    '[general]',
    '    language = en',
    '    showWelcomeDialogAtStartup = False',
    '    playStartAndExitSounds = False',
    '    askToExit = False',
    '[speech]',
    '    synth = silence',
    '[update]',
    '    autoCheck = False',
    '    startupNotification = False',
    '    allowUsageStats = False',
    '    askedAllowUsageStats = True',
    '[addonStore]',
    '    automaticUpdates = disabled'
) | Set-Content -LiteralPath (Join-Path $nvdaConfig 'nvda.ini') -Encoding ASCII

$script:offset = 0
$script:partial = ''
$script:heard = New-Object System.Collections.Generic.List[string]
$script:transcript = New-Object System.Collections.Generic.List[string]

function Write-Note([string] $Line) {
    Write-Host $Line
    $script:transcript.Add($Line)
}

# One "Speaking [...]" line of NVDA's log as the text it spoke: the list's
# strings, without speech commands such as LangChangeCommand ('en_US').
function ConvertFrom-SpeechLine([string] $Line) {
    if (-not $Line.StartsWith('Speaking [')) { return $null }
    $body = [regex]::Replace($Line.Substring(9), '\b[A-Z]\w*(?:Command|Speech)\s*\([^)]*\)', '')
    $parts = @(foreach ($match in [regex]::Matches($body, "'((?:[^'\\]|\\.)*)'|""((?:[^""\\]|\\.)*)""")) {
        $text = if ($match.Groups[1].Success) { $match.Groups[1].Value } else { $match.Groups[2].Value }
        try { $text = [regex]::Unescape($text) } catch { }
        $text = $text.Trim()
        if ($text) { $text }
    })
    if ($parts.Count -eq 0) { return $null }
    return ($parts -join ' ')
}

# A file another process still writes, such as NVDA's log, or '' if it
# isn't there yet. [IO.File]::ReadAllText would refuse to share it.
function Read-SharedText([string] $Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return '' }
    $stream = [System.IO.File]::Open($Path, 'Open', 'Read', 'ReadWrite')
    try { return (New-Object System.IO.StreamReader($stream, [System.Text.Encoding]::UTF8)).ReadToEnd() }
    finally { $stream.Dispose() }
}

# New utterances in NVDA's log since the last call.
function Read-Speech {
    $new = @()
    if (-not (Test-Path -LiteralPath $nvdaLog)) { return $new }
    $stream = [System.IO.File]::Open($nvdaLog, 'Open', 'Read', 'ReadWrite')
    try {
        $null = $stream.Seek($script:offset, 'Begin')
        $reader = New-Object System.IO.StreamReader($stream, [System.Text.Encoding]::UTF8)
        $text = $script:partial + $reader.ReadToEnd()
        $script:offset = $stream.Position
    }
    finally { $stream.Dispose() }
    $end = $text.LastIndexOf("`n") + 1
    $script:partial = $text.Substring($end)
    foreach ($line in $text.Substring(0, $end).Split("`n")) {
        $said = ConvertFrom-SpeechLine $line.TrimEnd("`r")
        if ($said) {
            $new += $said
            $script:heard.Add($said)
        }
    }
    return $new
}

# What NVDA says next: waits up to $First seconds for speech, then until it
# has been quiet for $Quiet seconds.
function Wait-Speech([double] $Quiet = 0.8, [double] $First = 3.0) {
    $said = @()
    $start = Get-Date
    $last = $start
    while ($true) {
        $new = @(Read-Speech)
        $now = Get-Date
        if ($new.Count) { $said += $new; $last = $now }
        if ($said.Count -and ($now - $last).TotalSeconds -ge $Quiet) { return $said }
        if (-not $said.Count -and ($now - $start).TotalSeconds -ge $First) { return $said }
        if (($now - $start).TotalSeconds -ge 15) { return $said }
        Start-Sleep -Milliseconds 100
    }
}

function Wait-Utterance([scriptblock] $Test, [double] $Timeout) {
    $deadline = (Get-Date).AddSeconds($Timeout)
    $seen = @()
    while ((Get-Date) -lt $deadline) {
        foreach ($said in @(Read-Speech)) {
            $seen += $said
            if (& $Test $said) { return @{ Found = $said; Seen = $seen } }
        }
        Start-Sleep -Milliseconds 100
    }
    return @{ Found = $null; Seen = $seen }
}

$keys = @{ 'Tab' = 0x09; 'Enter' = 0x0D; 'Space' = 0x20 }

function Send-Key([string] $Key, [double] $Quiet = 0.8, [double] $First = 3.0) {
    if ($script:flick.HasExited) { throw ("Flick exited with status $($script:flick.ExitCode).") }
    if (-not [FlickKeys]::Focus($script:hwnd)) {
        Write-Note "  (Flick's window wasn't in front; the foreground window is $([FlickKeys]::GetForegroundWindow()))"
    }
    $shift = $Key.StartsWith('Shift+')
    $name = $Key -replace '^Shift\+', ''
    [FlickKeys]::Press([byte] $keys[$name], $shift)
    $said = @(Wait-Speech -Quiet $Quiet -First $First)
    $line = if ($said.Count) { $said -join ' | ' } else { '(nothing)' }
    Write-Note "[$Key] $line"
    return $said
}

function Test-Tab([string] $Said, [string] $Name) {
    $Said.StartsWith($Name) -and $Said.Substring($Name.Length) -match '\btab\b'
}

function Test-Button([string] $Said) { $Said -match '\bbutton\b' }

function Test-Exactly([string] $Said, [string] $Text) { $Said.TrimEnd('.') -eq $Text }

# Presses Tab (or Shift+Tab) until NVDA says something that passes $Test.
function Find-ByTab([scriptblock] $Test, [string] $What, [switch] $Back) {
    $key = if ($Back) { 'Shift+Tab' } else { 'Tab' }
    for ($i = 0; $i -lt $maxTabs; $i++) {
        foreach ($said in @(Send-Key $key)) {
            if (& $Test $said) { return $said }
        }
    }
    throw ("NVDA never read $What after $maxTabs presses of $key.")
}

# Fails unless NVDA said, or says within $Timeout seconds, something that
# passes $Test. Flick announces on its next tick, after the video loads for
# "Playing".
function Assert-Said([object[]] $Said, [scriptblock] $Test, [string] $What, [double] $Timeout = 10) {
    foreach ($s in $Said) { if (& $Test $s) { return } }
    $result = Wait-Utterance $Test $Timeout
    if ($result.Seen.Count) { Write-Note ('  then: ' + ($result.Seen -join ' | ')) }
    if ($null -eq $result.Found) { throw ("NVDA didn't say $What.") }
}

function Write-Tree($Element, [int] $Depth = 0) {
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $current = $Element.Current
    $focused = if ($current.HasKeyboardFocus) { ' (focused)' } else { '' }
    Write-Host ('{0}{1} {2}{3}' -f ('  ' * $Depth), $current.ControlType.ProgrammaticName, $current.Name, $focused)
    $child = $walker.GetFirstChild($Element)
    while ($null -ne $child) {
        Write-Tree $child ($Depth + 1)
        $child = $walker.GetNextSibling($child)
    }
}

function Save-Screen([string] $Path) {
    try {
        $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bitmap = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        $graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
        $bitmap.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
        $graphics.Dispose()
        $bitmap.Dispose()
    }
    catch { Write-Host "Could not capture the screen: $_" }
}

$script:flick = $null
$script:hwnd = [IntPtr]::Zero
$nvda = $null
$nvdaExe = Join-Path $work 'nvda\nvda.exe'
$window = $null
$status = 1
try {
    # A portable copy, made by the launcher without starting it. It uses
    # the same configuration, so it is silent too.
    $installLog = Join-Path $OutputDir 'nvda-install.log'
    $launcher = Start-Process -FilePath $NvdaInstaller -PassThru -ArgumentList @(
        '--create-portable-silent', "--portable-path=`"$(Join-Path $work 'nvda')`"",
        "--config-path=`"$nvdaConfig`"", "--log-file=`"$installLog`"", '--minimal')
    if (-not $launcher.WaitForExit(240000)) { throw ('The NVDA launcher took over four minutes.') }
    $deadline = (Get-Date).AddSeconds(120)
    while (-not (Test-Path -LiteralPath $nvdaExe) -or (Get-Process -Name nvda -ErrorAction SilentlyContinue)) {
        if ((Get-Date) -gt $deadline) { throw ("No portable NVDA at $nvdaExe.") }
        Start-Sleep -Milliseconds 500
    }
    Write-Host "Made a portable NVDA at $nvdaExe."

    $nvda = Start-Process -FilePath $nvdaExe -PassThru -ArgumentList @(
        '--minimal', '--log-level=12', "--log-file=`"$nvdaLog`"", "--config-path=`"$nvdaConfig`"")
    $deadline = (Get-Date).AddSeconds(90)
    while (-not ((Read-SharedText $nvdaLog) -match 'NVDA initialized')) {
        if ($nvda.HasExited) { throw ("NVDA exited with status $($nvda.ExitCode).") }
        if ((Get-Date) -gt $deadline) { throw ('NVDA did not start in 90 s.') }
        Start-Sleep -Milliseconds 500
    }
    $null = Read-Speech
    Write-Host 'NVDA is running.'

    $profileDir = Join-Path $work 'flick'
    New-Item -ItemType Directory -Path $profileDir | Out-Null
    $env:FLICK_SETTINGS_PATH = Join-Path $profileDir 'settings.json'
    $env:FLICK_DATA_DIR = Join-Path $profileDir 'data'
    $env:FLICK_DOWNLOAD_DIR = Join-Path $profileDir 'downloads'
    $env:FLICK_LOCAL_TRANSFERS = '1'
    $env:FLICK_AUDIO = 'null'
    $env:RUST_LOG = 'flick=info,flick::a11y=debug,flick::a11y_accesskit=debug,flick::ui=debug'
    # Skip first-run setup and the seeding question so the library shows,
    # with the test video in it.
    @{
        remote = @{ setup_done = $true }
        transfers = @{ seed_completed = $true }
        appearance = @{ language = 'en' }
        library = @(@{ path = (Resolve-Path -LiteralPath $Video).Path; title = $title })
    } | ConvertTo-Json -Depth 5 | ForEach-Object {
        # UTF-8 without the byte order mark Windows PowerShell would write.
        [System.IO.File]::WriteAllText($env:FLICK_SETTINGS_PATH, $_)
    }

    $script:flick = Start-Process -FilePath (Resolve-Path -LiteralPath $Executable).Path -PassThru
    $condition = [System.Windows.Automation.AndCondition]::new(
        [System.Windows.Automation.Condition[]] @(
            [System.Windows.Automation.PropertyCondition]::new($automation::NameProperty, 'Flick'),
            [System.Windows.Automation.PropertyCondition]::new($automation::ProcessIdProperty, [int] $script:flick.Id)))
    $deadline = (Get-Date).AddSeconds(60)
    while ($null -eq $window) {
        if ($script:flick.HasExited) { throw ("Flick exited with status $($script:flick.ExitCode).") }
        if ((Get-Date) -gt $deadline) { throw ('UI Automation did not expose the Flick window.') }
        try { $window = $automation::RootElement.FindFirst([System.Windows.Automation.TreeScope]::Children, $condition) }
        catch { }
        Start-Sleep -Milliseconds 250
    }
    $script:hwnd = [IntPtr] $window.Current.NativeWindowHandle

    # 1. The window, then the sidebar and toolbar: Home and Settings as
    #    tabs, and a button.
    $inFront = [FlickKeys]::Focus($script:hwnd)
    $named = Wait-Utterance { param($s) $s -match '\bFlick\b' } 20
    Write-Note "[bring the window to the front: $inFront] $(if ($named.Seen.Count) { $named.Seen -join ' | ' } else { '(nothing)' })"
    if ($null -eq $named.Found) { throw ("NVDA didn't name Flick's window when it came to the front.") }

    $found = @{ Home = $null; Settings = $null; button = $null }
    for ($i = 0; $i -lt $maxTabs -and -not ($found.Home -and $found.Settings -and $found.button); $i++) {
        foreach ($said in @(Send-Key 'Tab')) {
            foreach ($name in 'Home', 'Settings') {
                if (-not $found[$name] -and (Test-Tab $said $name)) { $found[$name] = $said }
            }
            if (-not $found.button -and (Test-Button $said)) { $found.button = $said }
        }
    }
    $missing = @()
    if (-not $found.Home) { $missing += 'Home as a tab' }
    if (-not $found.Settings) { $missing += 'Settings as a tab' }
    if (-not $found.button) { $missing += 'a button by name and role' }
    if ($missing.Count) { throw ("Tabbing through Flick, NVDA never read $($missing -join ', ').") }
    Write-Note "Heard: Home as '$($found.Home)', Settings as '$($found.Settings)', a button as '$($found.button)'"

    # 2. Settings, by Enter on its sidebar item.
    $null = Find-ByTab { param($s) Test-Tab $s 'Settings' } 'the Settings tab' -Back
    $said = Send-Key 'Enter' -Quiet 1.0 -First 4.0
    Assert-Said $said { param($s) Test-Exactly $s 'Settings' } 'the page change to Settings'

    # 3. Home, then the video.
    $null = Find-ByTab { param($s) Test-Tab $s 'Home' } 'the Home tab' -Back
    $said = Send-Key 'Enter' -Quiet 1.0 -First 4.0
    Assert-Said $said { param($s) Test-Exactly $s 'Home' } 'the page change to Home'
    $null = Find-ByTab { param($s) $s.StartsWith($title) } "the video '$title'"
    $said = Send-Key 'Enter' -Quiet 1.5 -First 8.0
    Assert-Said $said { param($s) $s.Contains("Playing $title") } "'Playing $title'" -Timeout 30

    # 4. Pause with Space, then the play button.
    $said = Send-Key 'Space' -Quiet 1.0 -First 4.0
    Assert-Said $said { param($s) Test-Exactly $s 'Paused' } "'Paused'"
    $button = Find-ByTab { param($s) $s.StartsWith('Play (Space)') -or $s.StartsWith('Pause (Space)') } 'the play button'
    if (-not ($button.StartsWith('Play (Space)') -and (Test-Button $button))) {
        throw ("NVDA read the paused player's play button as '$button', not 'Play (Space)' as a button.")
    }
    $said = Send-Key 'Space' -Quiet 1.0 -First 4.0
    Assert-Said $said { param($s) Test-Exactly $s 'Playing' } "'Playing' after Space on the play button"

    Write-Host "NVDA read Flick's sidebar, toolbar, page changes, video, and playback state."
    $status = 0
}
catch {
    Write-Host "::error::$($_.Exception.Message)"
    if ($null -ne $window) {
        Write-Host "Flick's UI Automation tree:"
        try { Write-Tree $window } catch { Write-Host "(the tree went away: $_)" }
    }
}
finally {
    Save-Screen (Join-Path $OutputDir 'screen.png')
    if ($null -ne $script:flick -and -not $script:flick.HasExited) {
        Stop-Process -Id $script:flick.Id -Force
        $script:flick.WaitForExit()
    }
    if ($null -ne $nvda -and -not $nvda.HasExited) {
        # Asks the running copy to quit, then stops it if it doesn't.
        Start-Process -FilePath $nvdaExe -ArgumentList '-q' -Wait -ErrorAction SilentlyContinue
        if (-not $nvda.WaitForExit(15000)) { Stop-Process -Id $nvda.Id -Force }
    }
    [FlickKeys]::ClearScreenReaderFlag()
    $null = Read-Speech
    $script:transcript | Set-Content -LiteralPath (Join-Path $OutputDir 'transcript.txt') -Encoding UTF8
    $script:heard | Set-Content -LiteralPath (Join-Path $OutputDir 'speech.txt') -Encoding UTF8
    Write-Host '--- Everything NVDA said'
    $script:heard | ForEach-Object { Write-Host $_ }
    if ($status -ne 0 -and (Test-Path -LiteralPath $nvdaLog)) {
        Write-Host "--- end of NVDA's log"
        (Read-SharedText $nvdaLog) -split "`r?`n" | Select-Object -Last 150 | Write-Host
    }
    $logs = Join-Path $work 'flick\data\logs'
    if (Test-Path -LiteralPath $logs) {
        Get-ChildItem -LiteralPath $logs -File | ForEach-Object {
            Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $OutputDir "flick-$($_.Name)")
            if ($status -ne 0) {
                Write-Host "--- end of Flick's $($_.Name)"
                Get-Content -LiteralPath $_.FullName -Tail 120 | Write-Host
            }
        }
    }
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
exit $status
