# Downloads libdvdnav and libbluray for Windows, with the DLLs they import,
# and copies them and their licenses into a folder for flick.exe:
#   libdvdnav-4.dll, libbluray-4.dll, ..., licenses\<package>\...
#
# The DLLs come from MSYS2's UCRT64 packages, each pinned by SHA-256. UCRT64
# uses the same C runtime as Flick's MSVC build; MSYS2's older MINGW64
# environment no longer lists libdvdnav or libdvdread. The list is the
# closure of the two libraries' DLL imports (llvm-objdump -p), not of the
# packages' declared dependencies: libdvdread links libdvdcss, which reads
# CSS-encrypted discs as VLC does, and libbluray links libxml2 and FreeType,
# which pulls in HarfBuzz and GLib. Flick loads libdvdnav-4.dll and
# libbluray-4.dll from beside flick.exe, and Windows finds their imports
# there too.
#
# Usage: scripts/fetch-windows-disc-libraries.ps1 -Destination dir [-Work dir]
# Requires zstd (the GitHub Windows image has it) and tar.
param(
    [Parameter(Mandatory = $true)][string]$Destination,
    [string]$Work = ''
)
$ErrorActionPreference = 'Stop'

$Repository = 'https://repo.msys2.org/mingw/ucrt64'
# Name, version, SHA-256 of the .pkg.tar.zst, and the DLLs Flick needs.
$Packages = @(
    @('libdvdnav', '7.0.0-2', '73fe3183674ca63187c9f0b2d40c9f181213e88cb48ddaf8dc4e2a1e9cf13e3f', @('libdvdnav-4.dll')),
    @('libdvdread', '7.1.1-1', '416b316f562fcaea29744a559e446ea9bc490f90085bbc925bc9a9e2767cdd41', @('libdvdread-8.dll')),
    @('libdvdcss', '1.6.0-1', '7f1ef10e14db4aa96976689540a6742857f3ca62192d4e7e7748d1ee4629df41', @('libdvdcss-2.dll')),
    @('libbluray', '1.5.0-1', '1713a92076608db29c6d67dab95da04150d671dbdddf010ed9ee90049bd2e2ed', @('libbluray-4.dll')),
    @('libxml2', '2.15.4-3', 'e774c85139c004ce9b4085474d6b3450526c718d2e8c555a87e47adc11f376b1', @('libxml2-16.dll')),
    @('libiconv', '1.19.1-1', '8a45dc317a285a036bddd79e01505d67b79e44ff49fc3f6e7177a5ea98d098cf', @('libiconv-2.dll')),
    @('zlib', '1.4-2', '172541cf5e2391a402f092104988699b0163129d22be1d6b4b201bfb84af6fcf', @('zlib1.dll')),
    @('freetype', '2.15.0-1', 'a9a691f71d1a553099c54ca666e611abfb2b4ff08dae24f2a5af72e22a7e5feb', @('libfreetype-6.dll')),
    @('brotli', '1.2.1-1', 'e3257d4303fc0aca4c64f702d4c8cd766a321351c5e61927631c30bfdf2e7536', @('libbrotlidec.dll', 'libbrotlicommon.dll')),
    @('bzip2', '1.0.8-4', 'f03a2174034ddd2d96cecd34f617c5f8e2ef86c812b8d2bb3b8875257f2c8bfa', @('libbz2-1.dll')),
    @('libpng', '1.6.59-2', '6cc296f5029220e1a226c4bc50294212b20ab8fcabeb00b5a002667f4a882edc', @('libpng16-16.dll')),
    @('harfbuzz', '15.2.0-1', '29ca84c7445d2a485fe46b3c1bae0b1d26edbcb989da637ed5584b757bc6ab01', @('libharfbuzz-0.dll')),
    @('glib2', '2.90.2-1', '51720bfc2261b28e0a1477f679ffdf10fb3791cc06ba6198ab2dcc4bc2d2ff24', @('libglib-2.0-0.dll')),
    @('graphite2', '1.3.15-1', '34ca1f88bff10ef182a6b1c8e5622d5029f13b05748e361af13b552b422ea849', @('libgraphite2.dll')),
    @('pcre2', '10.49-2', '44ca7a873b71f1e6ce2b7b671d60bc067249009bd6c732733caa822153ebc4f9', @('libpcre2-8-0.dll')),
    @('gettext-runtime', '1.0-1', 'ba693dda4ac375af76ce481ff3a6e7481286546cc7dc6d56c7021dae34084157', @('libintl-8.dll')),
    @('libgcc', '16.2.0-7', 'bc0ae31c582e0847964b4c8c4b55bb2404a9b7ddce7ebf0b176b6693b76e0c62', @('libgcc_s_seh-1.dll')),
    @('libstdc++', '16.2.0-7', '4dd4b216b0e92ffa160127dd50620372609e98cb219ff1c5dcb9b3fbfe153253', @('libstdc++-6.dll')),
    @('libwinpthread', '14.0.0.r757.g7dceb7d77-1', '98b2130ef54b1ea4bddabd28e8764ae46f2f60b34997152c21ef88711bc191f4', @('libwinpthread-1.dll'))
)

if (-not (Get-Command zstd -ErrorAction SilentlyContinue)) {
    throw 'zstd is required to unpack MSYS2 packages'
}
# Windows' own bsdtar: Git's GNU tar would read C:\... as a remote host.
$tar = if ($IsWindows -or $env:OS -eq 'Windows_NT') { Join-Path $env:SystemRoot 'System32\tar.exe' } else { 'tar' }

if (-not $Work) { $Work = Join-Path $Destination '../disc-libraries-work' }
New-Item -ItemType Directory -Force -Path $Destination, $Work | Out-Null
$Destination = Resolve-Path $Destination
$Work = Resolve-Path $Work
$licenses = Join-Path $Destination 'licenses'
New-Item -ItemType Directory -Force -Path $licenses | Out-Null

foreach ($package in $Packages) {
    $name, $version, $sha256, $dlls = $package
    $file = "mingw-w64-ucrt-x86_64-$name-$version-any.pkg.tar.zst"
    $archive = Join-Path $Work $file
    Write-Host "Downloading $name $version"
    Invoke-WebRequest -Uri "$Repository/$file" -OutFile $archive -MaximumRetryCount 3 -RetryIntervalSec 10
    $hash = (Get-FileHash -Algorithm SHA256 $archive).Hash.ToLowerInvariant()
    if ($hash -ne $sha256) { throw "$file checksum mismatch: $hash" }

    $unpacked = Join-Path $Work $name
    Remove-Item -Recurse -Force $unpacked -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path $unpacked | Out-Null
    $tarball = Join-Path $Work "$name.tar"
    & zstd -d -q -f $archive -o $tarball
    if ($LASTEXITCODE -ne 0) { throw "zstd could not unpack $file" }
    & $tar -xf $tarball -C $unpacked
    if ($LASTEXITCODE -ne 0) { throw "tar could not unpack $file" }
    Remove-Item -Force $tarball

    foreach ($dll in $dlls) {
        $path = Join-Path $unpacked "ucrt64/bin/$dll"
        if (-not (Test-Path -LiteralPath $path)) { throw "$file has no $dll" }
        Copy-Item -LiteralPath $path $Destination
    }
    $license = Join-Path $unpacked "ucrt64/share/licenses/$name"
    if (-not (Test-Path -LiteralPath $license)) { throw "$file has no license folder" }
    Copy-Item -Recurse -Force -LiteralPath $license (Join-Path $licenses $name)
    Remove-Item -Recurse -Force $unpacked
}

# For the package's notice.
$Packages | ForEach-Object { "$($_[0]) $($_[1])" }
