# Builds libbluray's BD-J Java classes, libbluray-j2se-VERSION.jar and
# libbluray-awt-j2se-VERSION.jar, from libbluray's release source with
# Apache Ant and a JDK, as scripts/build-libbluray-jar.sh does on macOS and
# Linux. MSYS2's libbluray has BD-J compiled in but ships no jar; libbluray
# looks for one beside its DLL, where package-windows.ps1 puts these.
#
# Usage: scripts/build-libbluray-jar.ps1 -Destination DIR
# Needs a JDK 8 to 21 (JAVA_HOME, else javac on the PATH) and 7z for the
# .tar.xz. Uses `ant` from the PATH, or downloads Apache Ant. Both downloads
# are pinned by SHA-512.
param(
    [Parameter(Mandatory = $true)][string]$Destination
)
$ErrorActionPreference = 'Stop'

$LibblurayVersion = '1.5.0'
# VideoLAN's redirector first: single mirrors can stall.
$LibblurayUrls = @(
    "https://get.videolan.org/libbluray/$LibblurayVersion/libbluray-$LibblurayVersion.tar.xz",
    "https://download.videolan.org/pub/videolan/libbluray/$LibblurayVersion/libbluray-$LibblurayVersion.tar.xz"
)
$LibblurayTarSha512 = 'f35d89097ad0c263ffa2102aba0068e7fe9b85afe27b14cf3c34ed6eff5876d1528aa8a62c3941b767353be2e1de4ae765f1402bd44af4544d922ffb69cea354'
$AntVersion = '1.10.18'
$AntUrls = @(
    "https://dlcdn.apache.org/ant/binaries/apache-ant-$AntVersion-bin.zip",
    "https://archive.apache.org/dist/ant/binaries/apache-ant-$AntVersion-bin.zip"
)
$AntZipSha512 = 'f86d7b263bc7c6903a91532943f1c8ecccc17dd999851a796617e79795908d7a666cbe999b9ecf06735cc7e830f50dca9f49b37bb5f6f02a0a3803cd22b558b0'

function Get-Pinned([string[]]$Urls, [string]$File, [string]$Sha512) {
    # A read that stalls for a minute fails, so the next URL gets a turn.
    # VideoLAN's redirector answers browsers with a page, not the file.
    $options = @{ MaximumRetryCount = 2; RetryIntervalSec = 10; UserAgent = 'flick-build-libbluray-jar' }
    if ((Get-Command Invoke-WebRequest).Parameters.ContainsKey('OperationTimeoutSeconds')) {
        $options.OperationTimeoutSeconds = 60
    }
    foreach ($url in $Urls) {
        try {
            Invoke-WebRequest -Uri $url -OutFile $File @options
        } catch {
            Write-Host "Could not download $url"
            continue
        }
        $hash = (Get-FileHash -Algorithm SHA512 $File).Hash.ToLowerInvariant()
        if ($hash -eq $Sha512) { return }
        Write-Host "Checksum mismatch: $url"
    }
    throw "could not download $(Split-Path -Leaf $File) with its expected checksum"
}

New-Item -ItemType Directory -Force -Path $Destination | Out-Null
$Destination = (Resolve-Path $Destination).Path

$javac = if ($env:JAVA_HOME) {
    $path = Join-Path $env:JAVA_HOME 'bin/javac'
    if (Test-Path "$path.exe") { "$path.exe" } else { $path }
} else {
    (Get-Command javac -ErrorAction SilentlyContinue).Source
}
if (-not $javac) { throw 'No JDK: set JAVA_HOME to one, or put javac on the PATH' }
$javacVersion = (& $javac -version 2>&1 | Out-String).Trim()
if ($javacVersion -notmatch '^javac (?:1\.)?(\d+)') { throw "$javac is not a working JDK: $javacVersion" }
$major = [int]$Matches[1]
# The class file versions libbluray's meson.build chooses for each javac.
$javacArg = '-Xlint:-deprecation'
if ($major -ge 18) { $bdj = '1.8'; $asm = '1.8'; $javacArg = '-Xlint:-removal' }
elseif ($major -ge 12) { $bdj = '1.7'; $asm = '1.7' }
elseif ($major -ge 9) { $bdj = '1.6'; $asm = '1.6' }
else { $bdj = '1.4'; $asm = '1.5' }

$work = Join-Path ([IO.Path]::GetTempPath()) ("flick-bdj-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path $work | Out-Null
try {
    $tarball = Join-Path $work "libbluray-$LibblurayVersion.tar.xz"
    Get-Pinned $LibblurayUrls $tarball $LibblurayTarSha512
    & 7z x $tarball "-o$work" -y | Out-Null
    if ($LASTEXITCODE -ne 0) { throw '7z could not decompress the libbluray source' }
    & tar -xf (Join-Path $work "libbluray-$LibblurayVersion.tar") -C $work
    if ($LASTEXITCODE -ne 0) { throw 'tar could not unpack the libbluray source' }
    $source = Join-Path $work "libbluray-$LibblurayVersion"

    # Ant's home: ANT_HOME, else the folder above an `ant` on the PATH that
    # holds lib/ant-launcher.jar (a Chocolatey shim doesn't), else the pinned
    # download.
    $antHome = $null
    $candidates = @()
    if ($env:ANT_HOME) { $candidates += $env:ANT_HOME }
    $antOnPath = (Get-Command ant -ErrorAction SilentlyContinue).Source
    if ($antOnPath) {
        $candidates += Split-Path -Parent (Split-Path -Parent ((Get-Item $antOnPath).FullName))
    }
    foreach ($candidate in $candidates) {
        if (Test-Path (Join-Path $candidate 'lib/ant-launcher.jar')) { $antHome = $candidate; break }
    }
    if (-not $antHome) {
        $antZip = Join-Path $work 'ant.zip'
        Get-Pinned $AntUrls $antZip $AntZipSha512
        Expand-Archive -LiteralPath $antZip -DestinationPath $work
        $antHome = Join-Path $work "apache-ant-$AntVersion"
    }

    # Run Ant's launcher with the JDK's own java, not ant.bat: cmd splits a
    # batch file's arguments at "=", so -Dbootclasspath= lost its empty value
    # and took the next argument as its value, leaving the one after it to
    # be read as a target.
    $antLauncher = Join-Path $antHome 'lib/ant-launcher.jar'
    if (-not (Test-Path $antLauncher)) { throw "No ant-launcher.jar in $antHome" }
    $java = Join-Path (Split-Path -Parent $javac) 'java'
    if (Test-Path "$java.exe") { $java = "$java.exe" }

    Write-Host "Building libbluray $LibblurayVersion Java classes with $javacVersion (Java $bdj classes)"
    $log = Join-Path $work 'ant.log'
    & $java -classpath $antLauncher "-Dant.home=$antHome" org.apache.tools.ant.launch.Launcher `
        -quiet -f (Join-Path $source 'src/libbluray/bdj/build.xml') `
        "-Dbuild=$(Join-Path $work 'classes')" `
        "-Ddist=$(Join-Path $work 'dist')" `
        '-Dbootclasspath=' `
        '-Dsrc_awt=:java-j2se:java-build-support' `
        "-Djavac_path=$javac" `
        "-Djavac_arg=$javacArg" `
        "-Dversion=j2se-$LibblurayVersion" `
        "-Djava_version_asm=$asm" `
        "-Djava_version_bdj=$bdj" *> $log
    if ($LASTEXITCODE -ne 0) {
        Get-Content $log -Tail 40 | Write-Host
        throw 'ant failed'
    }
    foreach ($jar in "libbluray-j2se-$LibblurayVersion.jar", "libbluray-awt-j2se-$LibblurayVersion.jar") {
        $built = Join-Path $work "dist/$jar"
        if (-not (Test-Path $built)) { throw "ant did not write $jar" }
        Copy-Item $built (Join-Path $Destination $jar)
        Write-Host "  $(Join-Path $Destination $jar)"
    }
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
