# Builds Flick for Windows and packs it with libmpv and the disc menu
# libraries into a per-user Inno Setup 6.3+ installer
# (Flick-<version>-windows-x86_64-setup.exe) containing:
#   flick.exe, libmpv-2.dll, libdvdnav-4.dll,
#   libbluray-4.dll and the DLLs they import, libbluray's Java classes
#   for BD-J menus (libbluray-j2se-VERSION.jar and its awt jar),
#   licenses\, LICENSE.txt, NOTICE.txt
#
# libmpv comes from shinchiro's mpv-winbuild-cmake release below, pinned by
# SHA-256; it is one DLL with FFmpeg and its other libraries built in.
# libdvdnav and libbluray come from MSYS2 packages pinned by SHA-256 in
# fetch-windows-disc-libraries.ps1. Flick finds them all beside flick.exe.
# libbluray looks for its Java classes beside its DLL; MSYS2 ships none, so
# build-libbluray-jar.ps1 builds them from libbluray's source with a JDK,
# unless -BdjClasses names a folder that holds them. Java isn't included.
#
# Usage: scripts/package-windows.ps1 [-OutputDir out] [-SmokeVideo clip.mp4]
#                                    [-BdjClasses folder] [-IsccPath ISCC.exe]
# With -SmokeVideo, the packed flick.exe plays the video headless with only
# the packed libmpv, as the macOS package check does.
param(
    [string]$OutputDir = "target/package-windows",
    [string]$SmokeVideo = "",
    [string]$BdjClasses = $env:FLICK_BDJ_CLASSES,
    [string]$IsccPath = ""
)
$ErrorActionPreference = 'Stop'

function Resolve-Iscc {
    param([string]$ExplicitPath)
    if ($ExplicitPath) {
        if (-not (Test-Path $ExplicitPath)) {
            throw "Specified -IsccPath does not exist: $ExplicitPath"
        }
        return (Resolve-Path $ExplicitPath).Path
    }
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
    )
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path $candidate)) { return $candidate }
    }
    throw 'Inno Setup 6.3+ compiler (ISCC.exe) was not found. Install Inno Setup 6.3+ or pass -IsccPath.'
}

$MpvRelease = '20261111'
$MpvArchive = 'mpv-dev-x86_64-20261111-git-bcde6b93cc.7z'
$MpvSha256 = '273c079b11ea5575822f972756f4c9a71149a5c10130353abeb8586738938452'
$MpvUrl = "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/$MpvRelease/$MpvArchive"

$root = Resolve-Path (Join-Path $PSScriptRoot '..')
Set-Location $root
$version = (Select-String -Path 'Cargo.toml' -Pattern '^version = "(.+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw 'Could not read the version from Cargo.toml' }

$iscc = Resolve-Iscc -ExplicitPath $IsccPath

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = Resolve-Path $OutputDir
$work = Join-Path $OutputDir 'work'
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $work | Out-Null

Write-Host "Downloading libmpv $MpvRelease"
$archive = Join-Path $work $MpvArchive
Invoke-WebRequest -Uri $MpvUrl -OutFile $archive
$hash = (Get-FileHash -Algorithm SHA256 $archive).Hash.ToLowerInvariant()
if ($hash -ne $MpvSha256) { throw "libmpv archive checksum mismatch: $hash" }
& 7z e $archive 'libmpv-2.dll' "-o$work" -y | Out-Null
if ($LASTEXITCODE -ne 0) { throw '7z could not extract libmpv-2.dll' }

Write-Host 'Building flick.exe'
cargo build --locked --release -p flick
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

$stage = Join-Path $work 'Flick'
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item 'target/release/flick.exe' $stage
Copy-Item (Join-Path $work 'libmpv-2.dll') $stage
Copy-Item 'LICENSE' (Join-Path $stage 'LICENSE.txt')

Write-Host 'Adding the DVD and Blu-ray menu libraries'
$discPackages = & (Join-Path $PSScriptRoot 'fetch-windows-disc-libraries.ps1') `
    -Destination $stage -Work (Join-Path $work 'disc-libraries')
$discList = ($discPackages | ForEach-Object { "  $_" }) -join "`r`n"

Write-Host "Adding libbluray's Java classes for BD-J menus"
# The name libbluray loads, with its version in it.
$libbluray = [IO.File]::ReadAllBytes((Join-Path $stage 'libbluray-4.dll'))
$jarMatch = [regex]::Match([Text.Encoding]::ASCII.GetString($libbluray), 'libbluray-j2se-[0-9][0-9.]*[0-9]\.jar')
if (-not $jarMatch.Success) { throw 'libbluray-4.dll was built without BD-J' }
$jar = $jarMatch.Value
if (-not $BdjClasses) {
    $BdjClasses = Join-Path $work 'bdj'
    & (Join-Path $PSScriptRoot 'build-libbluray-jar.ps1') -Destination $BdjClasses
}
foreach ($name in $jar, ($jar -replace '^libbluray-', 'libbluray-awt-')) {
    $source = Join-Path $BdjClasses $name
    if (-not (Test-Path $source)) { throw "$BdjClasses has no $name, the version libbluray-4.dll loads" }
    Copy-Item $source $stage
}
@"
Flick $version for Windows

flick.exe is Flick, under the MIT license in LICENSE.txt.

libmpv-2.dll is mpv's library with FFmpeg and the libraries it needs built
in, from shinchiro's mpv-winbuild-cmake release $MpvRelease
($MpvArchive, SHA-256 $MpvSha256):
  https://github.com/shinchiro/mpv-winbuild-cmake/releases/tag/$MpvRelease
mpv and FFmpeg are under the GPL version 2 or later and the LGPL; their
source code is at https://github.com/mpv-player/mpv and https://ffmpeg.org,
and the exact versions and build recipe are in the release above.

The other DLLs are DVD and Blu-ray menu support: libdvdnav, libdvdread,
libdvdcss and libbluray with the libraries they load, unmodified from
these MSYS2 UCRT64 packages (https://packages.msys2.org):
$discList
Each package's license is in licenses\<package>. libdvdnav, libdvdread
and libdvdcss are under the GPL version 2 or later, libbluray under the
LGPL version 2.1 or later. Their source code, with MSYS2's build recipes,
is at https://repo.msys2.org/mingw/sources/ as mingw-w64-NAME-VERSION
(libgcc and libstdc++ from gcc, gettext-runtime from gettext, and
libwinpthread from winpthreads), and at
https://github.com/msys2/MINGW-packages.

$jar and its awt jar are libbluray's Java classes, which run
Blu-ray BD-J menus when a Java runtime is installed. They were built from
libbluray's release source with scripts/build-libbluray-jar.ps1, are under
libbluray's license (LGPL version 2.1 or later), and their source code is
at https://download.videolan.org/pub/videolan/libbluray/. Java itself is
not included.
"@ | Set-Content -Encoding utf8 (Join-Path $stage 'NOTICE.txt')

if ($SmokeVideo) {
    Write-Host 'Playing the test video with the packed libmpv'
    $env:FLICK_AUDIO = 'null'
    Remove-Item Env:FLICK_MPV_LIBRARY -ErrorAction SilentlyContinue
    $process = Start-Process -FilePath (Join-Path $stage 'flick.exe') `
        -ArgumentList @('--smoke-test', (Resolve-Path $SmokeVideo)) `
        -Wait -PassThru -NoNewWindow
    if ($process.ExitCode -ne 0) { throw "The packed Flick could not play the video ($($process.ExitCode))" }
}

$baseName = "Flick-$version-windows-x86_64-setup"
$installer = Join-Path $OutputDir "$baseName.exe"
Remove-Item -Force $installer -ErrorAction SilentlyContinue
$iss = Join-Path $root 'packaging\windows\flick.iss'
Write-Host "Building installer with $iscc"
& $iscc /Qp "/DAppVersion=$version" "/DSourceDir=$stage" "/DOutputDir=$OutputDir" "/DOutputBaseFilename=$baseName" $iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup compilation failed ($LASTEXITCODE)" }
if (-not (Test-Path $installer)) { throw "Expected installer was not created: $installer" }
Write-Host "Built $installer"
