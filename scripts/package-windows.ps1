# Builds Flick for Windows and packs it with libmpv and the disc menu
# libraries as a portable zip:
#   Flick\flick.exe, Flick\libmpv-2.dll, Flick\libdvdnav-4.dll,
#   Flick\libbluray-4.dll and the DLLs they import, Flick\licenses\,
#   Flick\LICENSE.txt, Flick\NOTICE.txt
#
# libmpv comes from shinchiro's mpv-winbuild-cmake release below, pinned by
# SHA-256; it is one DLL with FFmpeg and its other libraries built in.
# libdvdnav and libbluray come from MSYS2 packages pinned by SHA-256 in
# fetch-windows-disc-libraries.ps1. Flick finds them all beside flick.exe.
#
# Usage: scripts/package-windows.ps1 [-OutputDir out] [-SmokeVideo clip.mp4]
# With -SmokeVideo, the packed flick.exe plays the video headless with only
# the packed libmpv, as the macOS package check does.
param(
    [string]$OutputDir = "target/package-windows",
    [string]$SmokeVideo = ""
)
$ErrorActionPreference = 'Stop'

$MpvRelease = '20261111'
$MpvArchive = 'mpv-dev-x86_64-20261111-git-bcde6b93cc.7z'
$MpvSha256 = '273c079b11ea5575822f972756f4c9a71149a5c10130353abeb8586738938452'
$MpvUrl = "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/$MpvRelease/$MpvArchive"

$root = Resolve-Path (Join-Path $PSScriptRoot '..')
Set-Location $root
$version = (Select-String -Path 'Cargo.toml' -Pattern '^version = "(.+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw 'Could not read the version from Cargo.toml' }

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

$zip = Join-Path $OutputDir "Flick-$version-windows-x86_64.zip"
Remove-Item -Force $zip -ErrorAction SilentlyContinue
Compress-Archive -Path $stage -DestinationPath $zip
Write-Host "Packed $zip"
