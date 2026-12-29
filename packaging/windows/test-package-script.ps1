# Local verification for Windows installer packaging assets:
#   1. PowerShell AST syntax check on scripts/package-windows.ps1 and this script.
#   2. Structural ICO validation on packaging/windows/flick.ico.
#   3. Inno Setup 6.3+ dummy-staging compile of packaging/windows/flick.iss.
#   4. Stale Windows zip reference check on GitHub Actions workflows.
#   5. Inno Setup [Setup] and [InstallDelete] manifest checks against
#      scripts/fetch-windows-disc-libraries.ps1.
param(
    [string]$IsccPath = ""
)
$ErrorActionPreference = 'Stop'

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path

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

# 1. PowerShell AST syntax check
Write-Host 'Checking PowerShell syntax...'
$scriptsToParse = @(
    (Join-Path $root 'scripts\package-windows.ps1'),
    (Join-Path $root 'packaging\windows\test-package-script.ps1')
)
foreach ($scriptPath in $scriptsToParse) {
    $errors = $null
    [System.Management.Automation.Language.Parser]::ParseFile($scriptPath, [ref]$null, [ref]$errors) | Out-Null
    if ($errors -and $errors.Count -gt 0) {
        $details = ($errors | Out-String)
        throw "PowerShell syntax error(s) in ${scriptPath}:`n$details"
    }
}
Write-Host '  PowerShell AST syntax OK.'

# 2. Structural ICO validation
Write-Host 'Validating packaging/windows/flick.ico...'
$icoPath = Join-Path $root 'packaging\windows\flick.ico'
if (-not (Test-Path $icoPath)) {
    throw "Missing icon file: $icoPath"
}
$icoBytes = [System.IO.File]::ReadAllBytes($icoPath)
if ($icoBytes.Length -lt 22) {
    throw "ICO file is too short ($($icoBytes.Length) bytes): $icoPath"
}
$reserved = [BitConverter]::ToUInt16($icoBytes, 0)
$icoType = [BitConverter]::ToUInt16($icoBytes, 2)
$imageCount = [BitConverter]::ToUInt16($icoBytes, 4)
if ($reserved -ne 0 -or $icoType -ne 1 -or $imageCount -lt 1) {
    throw "Invalid ICO header (reserved=$reserved, type=$icoType, count=$imageCount)"
}
$headerEnd = 6 + (16 * $imageCount)
if ($icoBytes.Length -lt $headerEnd) {
    throw "ICO file truncated before end of directory table ($($icoBytes.Length) < $headerEnd)"
}
for ($i = 0; $i -lt $imageCount; $i++) {
    $entryOffset = 6 + (16 * $i)
    $bytesInRes = [BitConverter]::ToUInt32($icoBytes, $entryOffset + 8)
    $imageOffset = [BitConverter]::ToUInt32($icoBytes, $entryOffset + 12)
    if ($bytesInRes -le 0) {
        throw "ICO entry $i has invalid bytesInRes ($bytesInRes)"
    }
    if ($imageOffset -lt $headerEnd -or (([int64]$imageOffset + [int64]$bytesInRes) -gt $icoBytes.Length)) {
        throw "ICO entry $i out of bounds (offset=$imageOffset, size=$bytesInRes, fileLength=$($icoBytes.Length))"
    }
}
Write-Host "  ICO valid ($imageCount images, $($icoBytes.Length) bytes)."

# 3. Dummy staging directory + Inno Setup compile
Write-Host 'Compiling packaging/windows/flick.iss against dummy staging directory...'
$iscc = Resolve-Iscc -ExplicitPath $IsccPath
$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("flick-iss-test-" + [Guid]::NewGuid().ToString('N'))
$stageDir = Join-Path $tempRoot 'stage'
$outDir = Join-Path $tempRoot 'out'
$issPath = Join-Path $root 'packaging\windows\flick.iss'
$baseName = 'Flick-0.0.0-windows-x86_64-setup'

try {
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $stageDir 'licenses\dummy') | Out-Null

    $dummyFiles = @(
        'flick.exe',
        'libmpv-2.dll',
        'libdvdnav-4.dll',
        'libbluray-4.dll',
        'libbluray-j2se-1.5.0.jar',
        'libbluray-awt-j2se-1.5.0.jar',
        'LICENSE.txt',
        'NOTICE.txt',
        'licenses\dummy\LICENSE'
    )
    foreach ($rel in $dummyFiles) {
        Set-Content -Encoding ascii -Path (Join-Path $stageDir $rel) -Value "dummy $rel"
    }

    & $iscc /Qp '/DAppVersion=0.0.0' "/DSourceDir=$stageDir" "/DOutputDir=$outDir" "/DOutputBaseFilename=$baseName" $issPath
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC.exe failed with exit code $LASTEXITCODE"
    }

    $exePath = Join-Path $outDir "$baseName.exe"
    if (-not (Test-Path $exePath)) {
        throw "Compiled installer not found: $exePath"
    }
    $exeInfo = Get-Item $exePath
    if ($exeInfo.Length -le 0) {
        throw "Compiled installer is empty: $exePath"
    }
    Write-Host "  Compiled $baseName.exe ($($exeInfo.Length) bytes)."
}
finally {
    if (Test-Path $tempRoot) {
        Remove-Item -Recurse -Force $tempRoot -ErrorAction SilentlyContinue
    }
}

# 4. Stale Windows zip reference check in GitHub Actions workflows
Write-Host 'Checking GitHub Actions workflows for legacy Windows zip references...'
$legacyPatterns = @(
    ('Flick-Windows-x86_64' + '.zip'),
    ('Flick-*-windows-x86_64' + '.zip')
)
$workflows = @(
    (Join-Path $root '.github\workflows\package-windows-linux.yml'),
    (Join-Path $root '.github\workflows\release.yml')
)
foreach ($wf in $workflows) {
    if (-not (Test-Path $wf)) {
        throw "Workflow file not found: $wf"
    }
    $content = Get-Content -Raw -Path $wf
    foreach ($pattern in $legacyPatterns) {
        if ($content.Contains($pattern)) {
            throw "Legacy Windows zip reference '$pattern' found in $wf"
        }
    }
}
Write-Host '  Workflows clean.'

# 5. Inno Setup [Setup] and [InstallDelete] manifest checks
Write-Host 'Checking packaging/windows/flick.iss [Setup] and [InstallDelete] manifest...'
$fetchScriptPath = Join-Path $root 'scripts\fetch-windows-disc-libraries.ps1'
if (-not (Test-Path $fetchScriptPath)) {
    throw "Disc library manifest script not found: $fetchScriptPath"
}
$fetchErrors = $null
$fetchAst = [System.Management.Automation.Language.Parser]::ParseFile($fetchScriptPath, [ref]$null, [ref]$fetchErrors)
if ($fetchErrors -and $fetchErrors.Count -gt 0) {
    $details = ($fetchErrors | Out-String)
    throw "PowerShell syntax error(s) in ${fetchScriptPath}:`n$details"
}

$packagesAssignment = $fetchAst.Find({
    param($node)
    $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and
    $node.Left -is [System.Management.Automation.Language.VariableExpressionAst] -and
    $node.Left.VariablePath.UserPath -eq 'Packages'
}, $true)
if (-not $packagesAssignment) {
    throw "Could not locate `$Packages assignment in $fetchScriptPath"
}

$packagesArrayExpr = $packagesAssignment.Right.Find({
    param($node)
    $node -is [System.Management.Automation.Language.ArrayExpressionAst]
}, $false)
if (-not $packagesArrayExpr) {
    throw "Expected `@(...) array expression for `$Packages in $fetchScriptPath"
}

$packageEntryNodes = @()
if ($packagesArrayExpr.SubExpression.Statements.Count -eq 1 -and
    $packagesArrayExpr.SubExpression.Statements[0] -is [System.Management.Automation.Language.PipelineAst]) {
    $expr = $packagesArrayExpr.SubExpression.Statements[0].PipelineElements[0].Expression
    if ($expr -is [System.Management.Automation.Language.ArrayLiteralAst]) {
        $packageEntryNodes = @($expr.Elements)
    } elseif ($expr -is [System.Management.Automation.Language.ArrayExpressionAst]) {
        $packageEntryNodes = @($expr)
    }
}

$expectedPackages = New-Object System.Collections.Generic.List[string]
$expectedDlls = New-Object System.Collections.Generic.List[string]
foreach ($entryNode in $packageEntryNodes) {
    if ($entryNode -isnot [System.Management.Automation.Language.ArrayExpressionAst]) {
        throw "Unexpected non-array entry in `$Packages in $fetchScriptPath"
    }
    $entryPipeline = $entryNode.SubExpression.Statements[0]
    $entryLiteral = $entryPipeline.PipelineElements[0].Expression
    if ($entryLiteral -isnot [System.Management.Automation.Language.ArrayLiteralAst] -or $entryLiteral.Elements.Count -ne 4) {
        throw "Expected 4-element tuple in `$Packages entry in $fetchScriptPath"
    }
    $pkgNameNode = $entryLiteral.Elements[0]
    if ($pkgNameNode -isnot [System.Management.Automation.Language.StringConstantExpressionAst] -or [string]::IsNullOrWhiteSpace($pkgNameNode.Value)) {
        throw "Invalid package name element in `$Packages in $fetchScriptPath"
    }
    $expectedPackages.Add($pkgNameNode.Value)

    $dllNodes = $entryLiteral.Elements[3].FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.StringConstantExpressionAst]
    }, $true)
    $entryDllCount = 0
    foreach ($dllNode in $dllNodes) {
        if (-not [string]::IsNullOrWhiteSpace($dllNode.Value)) {
            $expectedDlls.Add($dllNode.Value)
            $entryDllCount++
        }
    }
    if ($entryDllCount -eq 0) {
        throw "No DLLs parsed for package '$($pkgNameNode.Value)' in $fetchScriptPath"
    }
}

if ($expectedPackages.Count -eq 0 -or $expectedDlls.Count -eq 0) {
    throw "Failed to parse packages ($($expectedPackages.Count)) or DLLs ($($expectedDlls.Count)) from $fetchScriptPath"
}

$issSections = @{}
$currentSection = ''
foreach ($rawLine in (Get-Content -Path $issPath)) {
    $trimmed = $rawLine.Trim()
    if ([string]::IsNullOrWhiteSpace($trimmed) -or $trimmed.StartsWith(';')) {
        continue
    }
    if ($trimmed -match '^\[([^\]]+)\]$') {
        $currentSection = $Matches[1]
        if (-not $issSections.ContainsKey($currentSection)) {
            $issSections[$currentSection] = New-Object System.Collections.Generic.List[string]
        }
        continue
    }
    if ($currentSection) {
        $issSections[$currentSection].Add($trimmed)
    }
}

if (-not $issSections.ContainsKey('Setup') -or $issSections['Setup'].Count -eq 0) {
    throw "Missing or empty [Setup] section in $issPath"
}
$changesAssocLines = @($issSections['Setup'] | Where-Object { $_ -match '^\s*ChangesAssociations\s*=' })
if ($changesAssocLines.Count -eq 0) {
    throw "Missing ChangesAssociations setting in [Setup] of $issPath"
}
foreach ($line in $changesAssocLines) {
    if ($line -notmatch '^\s*ChangesAssociations\s*=\s*yes\s*$') {
        throw "Expected 'ChangesAssociations=yes' in [Setup] of $issPath, found: $line"
    }
}

if (-not $issSections.ContainsKey('InstallDelete') -or $issSections['InstallDelete'].Count -eq 0) {
    throw "Missing or empty [InstallDelete] section in $issPath"
}
$installDeleteLines = $issSections['InstallDelete']

foreach ($line in $installDeleteLines) {
    if ($line -match '(?i)\*\.dll') {
        throw "Broad *.dll wildcard is forbidden in [InstallDelete] of ${issPath}: $line"
    }
    if ($line -match '(?i)\{app\}\\libbluray-\*\.jar') {
        throw "Broad {app}\libbluray-*.jar wildcard is forbidden in [InstallDelete] of ${issPath}: $line"
    }
    if ($line -match '(?i)Type:\s*filesandordirs\b' -and $line -match '(?i)Name:\s*"?\{app\}\\licenses(?:\\\*?)?"?(?:\s*;|$)') {
        throw "Recursive filesandordirs directly on {app}\licenses is forbidden in [InstallDelete] of ${issPath}: $line"
    }
}

$requiredEntries = New-Object System.Collections.Generic.List[string]
$requiredEntries.Add('Type: files; Name: "{app}\libmpv-2.dll"; Check: FlickAlreadyInstalled')
foreach ($dll in $expectedDlls) {
    $requiredEntries.Add("Type: files; Name: `"{app}\$dll`"; Check: FlickAlreadyInstalled")
}
$requiredEntries.Add('Type: files; Name: "{app}\libbluray-j2se-*.jar"; Check: FlickAlreadyInstalled')
$requiredEntries.Add('Type: files; Name: "{app}\libbluray-awt-*.jar"; Check: FlickAlreadyInstalled')
foreach ($pkg in $expectedPackages) {
    $requiredEntries.Add("Type: filesandordirs; Name: `"{app}\licenses\$pkg`"; Check: FlickAlreadyInstalled")
}
$requiredEntries.Add('Type: dirifempty; Name: "{app}\licenses"; Check: FlickAlreadyInstalled')

foreach ($entry in $requiredEntries) {
    if (-not $installDeleteLines.Contains($entry)) {
        throw "Missing required [InstallDelete] entry in ${issPath}: $entry"
    }
}

$dirIfEmptyIndex = $installDeleteLines.IndexOf('Type: dirifempty; Name: "{app}\licenses"; Check: FlickAlreadyInstalled')
foreach ($pkg in $expectedPackages) {
    $pkgEntry = "Type: filesandordirs; Name: `"{app}\licenses\$pkg`"; Check: FlickAlreadyInstalled"
    $pkgIndex = $installDeleteLines.IndexOf($pkgEntry)
    if ($pkgIndex -ge $dirIfEmptyIndex) {
        throw "Expected '$pkgEntry' to appear before 'Type: dirifempty; Name: `"{app}\licenses`"; Check: FlickAlreadyInstalled' in $issPath"
    }
}

Write-Host "  flick.iss [Setup] and [InstallDelete] manifest OK ($($expectedDlls.Count) disc DLLs + libmpv-2.dll, $($expectedPackages.Count) license dirs)."

# 6. Inno Setup [Code] flick: protocol ownership guard check
Write-Host 'Checking packaging/windows/flick.iss [Registry] and [Code] flick: protocol ownership guard...'
if (-not $issSections.ContainsKey('Registry') -or $issSections['Registry'].Count -eq 0) {
    throw "Missing or empty [Registry] section in $issPath"
}
$flickProtocolRegistryLines = @($issSections['Registry'] | Where-Object {
    $_ -match '(?i)\bSubkey\s*:\s*"?Software\\Classes\\flick(?:\\[^";]*)?"?(?:\s*;|$)'
})
if ($flickProtocolRegistryLines.Count -eq 0) {
    throw "Missing HKCU\Software\Classes\flick entries in [Registry] of $issPath"
}
foreach ($line in $flickProtocolRegistryLines) {
    if ($line -match '(?i)\b(?:uninsdeletekey|uninsdeletevalue)\b') {
        throw "Unconditional uninstall deletion flag (uninsdeletekey/uninsdeletevalue) is forbidden on Software\Classes\flick in [Registry] of ${issPath}: $line"
    }
}

if (-not $issSections.ContainsKey('Code') -or $issSections['Code'].Count -eq 0) {
    throw "Missing or empty [Code] section in $issPath"
}
$codeText = $issSections['Code'] -join "`n"
$ownerFnMatch = [regex]::Match($codeText, '(?is)function\s+FlickProtocolOwnedByThisInstall\s*:\s*Boolean\s*;.*?(?=\n(?:function|procedure)\s|\z)')
if (-not $ownerFnMatch.Success) {
    throw "Missing FlickProtocolOwnedByThisInstall helper function in [Code] of $issPath"
}
$ownerFnBody = $ownerFnMatch.Value
if ($ownerFnBody -notmatch "(?is)RegQueryStringValue\s*\(\s*HKCU\s*,\s*'Software\\Classes\\flick\\shell\\open\\command'\s*,\s*''") {
    throw "FlickProtocolOwnedByThisInstall in [Code] of $issPath must query HKCU\Software\Classes\flick\shell\open\command"
}
if ($ownerFnBody -notmatch "(?is)ExpandConstant\s*\(\s*'\{app\}\\flick\.exe'\s*\)") {
    throw "FlickProtocolOwnedByThisInstall in [Code] of $issPath must verify ownership against ExpandConstant('{app}\flick.exe')"
}
if ($ownerFnBody -notmatch '(?is)\bCompareText\s*\(') {
    throw "FlickProtocolOwnedByThisInstall in [Code] of $issPath must compare the resolved executable path with CompareText"
}

$deleteFlickPattern = "(?i)RegDeleteKeyIncludingSubkeys\s*\(\s*HKCU\s*,\s*'Software\\Classes\\flick'\s*\)"

$removeAssocMatch = [regex]::Match($codeText, '(?is)procedure\s+RemoveFlickAssociations\s*;.*?(?=\n(?:function|procedure)\s|\z)')
if (-not $removeAssocMatch.Success) {
    throw "Missing RemoveFlickAssociations procedure in [Code] of $issPath"
}
$removeAssocBody = $removeAssocMatch.Value
$removeAssocDeletes = [regex]::Matches($removeAssocBody, $deleteFlickPattern)
if ($removeAssocDeletes.Count -ne 1) {
    throw "Expected exactly one deletion of HKCU\Software\Classes\flick in RemoveFlickAssociations of $issPath, found $($removeAssocDeletes.Count)"
}
if ($removeAssocBody -notmatch "(?is)if\s+\(?\s*FlickProtocolOwnedByThisInstall\s*\)?\s+then\s+(?:begin\s+)?RegDeleteKeyIncludingSubkeys\s*\(\s*HKCU\s*,\s*'Software\\Classes\\flick'\s*\)") {
    throw "RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\flick') in RemoveFlickAssociations of $issPath must be guarded by FlickProtocolOwnedByThisInstall"
}

$uninstallFnMatch = [regex]::Match($codeText, '(?is)procedure\s+CurUninstallStepChanged\s*\(\s*CurUninstallStep\s*:\s*TUninstallStep\s*\)\s*;.*?(?=\n(?:function|procedure)\s|\z)')
if (-not $uninstallFnMatch.Success) {
    throw "Missing CurUninstallStepChanged(CurUninstallStep: TUninstallStep) procedure in [Code] of $issPath"
}
$uninstallFnBody = $uninstallFnMatch.Value
$uninstallDeletes = [regex]::Matches($uninstallFnBody, $deleteFlickPattern)
if ($uninstallDeletes.Count -ne 1) {
    throw "Expected exactly one deletion of HKCU\Software\Classes\flick in CurUninstallStepChanged of $issPath, found $($uninstallDeletes.Count)"
}
if ($uninstallFnBody -notmatch "(?is)if\s+\(?\s*CurUninstallStep\s*=\s*usUninstall\s*\)?\s+and\s+\(?\s*FlickProtocolOwnedByThisInstall\s*\)?\s+then\s+(?:begin\s+)?RegDeleteKeyIncludingSubkeys\s*\(\s*HKCU\s*,\s*'Software\\Classes\\flick'\s*\)") {
    throw "CurUninstallStepChanged in [Code] of $issPath must guard RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\flick') with CurUninstallStep = usUninstall and FlickProtocolOwnedByThisInstall"
}

$deleteFlickMatches = [regex]::Matches($codeText, $deleteFlickPattern)
if ($deleteFlickMatches.Count -ne 2) {
    throw "Expected exactly two guarded deletions of HKCU\Software\Classes\flick in [Code] of $issPath (RemoveFlickAssociations and CurUninstallStepChanged), found $($deleteFlickMatches.Count)"
}
Write-Host '  flick.iss [Registry] and [Code] flick: protocol ownership guard OK.'
Write-Host 'All Windows installer packaging checks passed.'
