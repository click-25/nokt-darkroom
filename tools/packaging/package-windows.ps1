<#
.SYNOPSIS
    Builds and packages Nokt for Windows x64 (portable ZIP + optional Inno Setup installer).

.DESCRIPTION
    Packages the release binary together with Nokt's root licenses and third-party compliance
    notices. External codecs (LibRaw / ImageMagick / libheif / x265) are excluded by default so
    standard distributions do not inadvertently redistribute GPL-2.0 codec binaries; pass
    -IncludeCodecs only when you intend to satisfy all GPL/LGPL obligations in
    THIRD_PARTY_NOTICES.md.

.EXAMPLE
    .\tools\packaging\package-windows.ps1
.EXAMPLE
    .\tools\packaging\package-windows.ps1 -BuildInstaller
.EXAMPLE
    .\tools\packaging\package-windows.ps1 -SkipBuild -IncludeCodecs
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$IncludeCodecs,
    [string]$CodecsDir = '',
    [switch]$BuildInstaller,
    [string]$BinaryPath = '',
    [string]$OutputDir = '',
    [string]$SignCertThumbprint = '',
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $repoRoot 'dist'
} elseif (-not [System.IO.Path]::IsPathRooted($OutputDir)) {
    $OutputDir = Join-Path (Get-Location).Path $OutputDir
}

function Get-WorkspaceVersion {
    param([string]$CargoTomlPath)
    $inSection = $false
    foreach ($line in Get-Content -LiteralPath $CargoTomlPath) {
        if ($line -match '^\s*\[workspace\.package\]\s*$') {
            $inSection = $true
            continue
        }
        if ($inSection -and $line -match '^\s*\[') {
            break
        }
        if ($inSection -and $line -match '^\s*version\s*=\s*"([^"]+)"') {
            return $Matches[1]
        }
    }
    throw "Could not read [workspace.package] version from $CargoTomlPath"
}

function Find-SignTool {
    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $kitsRoot = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    if (Test-Path -LiteralPath $kitsRoot) {
        $found = Get-ChildItem -LiteralPath $kitsRoot -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($found) { return $found.FullName }
    }
    return $null
}

function Invoke-CodeSign {
    param(
        [string]$FilePath,
        [string]$Thumbprint,
        [string]$Timestamp
    )
    if ([string]::IsNullOrWhiteSpace($Thumbprint)) { return }
    $signTool = Find-SignTool
    if (-not $signTool) {
        throw 'signtool.exe not found; install Windows SDK Signing Tools or omit -SignCertThumbprint.'
    }
    Write-Host "Signing $FilePath ..."
    & $signTool sign /fd SHA256 /sha1 $Thumbprint /tr $Timestamp /td SHA256 $FilePath
    if ($LASTEXITCODE -ne 0) {
        throw "signtool failed for $FilePath (exit code $LASTEXITCODE)"
    }
}

function Find-InnoSetupCompiler {
    $cmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $candidates = @(
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
    )
    foreach ($candidate in $candidates) {
        if (-not [string]::IsNullOrWhiteSpace($candidate) -and (Test-Path -LiteralPath $candidate)) {
            return $candidate
        }
    }
    return $null
}

function Write-Sha256File {
    param([string]$ArtifactPath)
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $ArtifactPath).Hash.ToLowerInvariant()
    $name = Split-Path -Leaf $ArtifactPath
    $checksumPath = "$ArtifactPath.sha256"
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($checksumPath, "$hash  $name`n", $utf8NoBom)
    Write-Host "SHA-256 ($name): $hash"
}

$version = Get-WorkspaceVersion -CargoTomlPath (Join-Path $repoRoot 'Cargo.toml')
Write-Host "Packaging Nokt v$version for Windows x64..."

if (-not $SkipBuild) {
    Push-Location -LiteralPath $repoRoot
    try {
        Write-Host 'Building release binary (nokt-app)...'
        & cargo build --config tools/packaging/windows-static.toml --locked --release --target x86_64-pc-windows-msvc -p nokt-app
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed (exit code $LASTEXITCODE)"
        }
    } finally {
        Pop-Location
    }
}

if ([string]::IsNullOrWhiteSpace($BinaryPath)) {
    $BinaryPath = Join-Path $repoRoot 'target\x86_64-pc-windows-msvc\release\nokt-app.exe'
}
if (-not (Test-Path -LiteralPath $BinaryPath)) {
    throw "Release binary not found at $BinaryPath. Run without -SkipBuild or pass -BinaryPath."
}

& (Join-Path $PSScriptRoot 'check-windows-runtime.ps1') -BinaryPath $BinaryPath
New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
$stageName = "Nokt-$version-windows-x64"
$stageDir = Join-Path $OutputDir "stage\$stageName"
if (Test-Path -LiteralPath $stageDir) {
    Remove-Item -LiteralPath $stageDir -Recurse -Force
}
New-Item -ItemType Directory -Path $stageDir -Force | Out-Null

$stagedExe = Join-Path $stageDir 'Nokt.exe'
Copy-Item -LiteralPath $BinaryPath -Destination $stagedExe
Invoke-CodeSign -FilePath $stagedExe -Thumbprint $SignCertThumbprint -Timestamp $TimestampUrl

foreach ($doc in @('README.md', 'LICENSE-MIT', 'LICENSE-APACHE', 'THIRD_PARTY_NOTICES.md')) {
    $src = Join-Path $repoRoot $doc
    if (-not (Test-Path -LiteralPath $src)) {
        throw "Required release file missing: $src"
    }
    Copy-Item -LiteralPath $src -Destination $stageDir
}

$licensesDir = Join-Path $stageDir 'licenses'
New-Item -ItemType Directory -Path $licensesDir -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $repoRoot 'licenses\LGPL-2.1.txt') `
    -Destination (Join-Path $licensesDir 'rawler-LGPL-2.1.txt')
Copy-Item -LiteralPath (Join-Path $repoRoot 'licenses\Slint-Royalty-free-2.0.md') `
    -Destination (Join-Path $licensesDir 'Slint-Royalty-free-2.0.md')
Copy-Item -LiteralPath (Join-Path $repoRoot 'crates\nokt-raw\data\COPYING.CC_BY-SA_3.0') `
    -Destination (Join-Path $licensesDir 'Lensfun-COPYING.CC_BY-SA_3.0')
Copy-Item -LiteralPath (Join-Path $repoRoot 'crates\nokt-raw\data\README.md') `
    -Destination (Join-Path $licensesDir 'Lensfun-README.md')
Copy-Item -LiteralPath (Join-Path $repoRoot 'crates\nokt-app\ui\icons\LICENSE') `
    -Destination (Join-Path $licensesDir 'Lucide-LICENSE')

if ($IncludeCodecs) {
    if ([string]::IsNullOrWhiteSpace($CodecsDir)) {
        $CodecsDir = Join-Path $repoRoot 'target\release\codecs'
    }
    if (-not (Test-Path -LiteralPath $CodecsDir)) {
        throw "Codecs directory not found at $CodecsDir. Run .\tools\setup-codecs.ps1 -Profile release first."
    }
    Write-Warning 'Bundling external codecs (-IncludeCodecs). Ensure GPL-2.0/LGPL compliance (x265, x264, jbigkit, libheif, LibRaw) per THIRD_PARTY_NOTICES.md before redistributing.'
    Copy-Item -LiteralPath $CodecsDir -Destination (Join-Path $stageDir 'codecs') -Recurse
    Copy-Item -LiteralPath (Join-Path $repoRoot 'tools\windows-codecs.json') `
        -Destination (Join-Path $licensesDir 'windows-codecs.json')
}

function Assert-CleanReleaseStage {
    param(
        [string]$RootDir,
        [bool]$AllowCodecs
    )
    $required = @(
        'Nokt.exe',
        'README.md',
        'LICENSE-MIT',
        'LICENSE-APACHE',
        'THIRD_PARTY_NOTICES.md',
        'licenses\rawler-LGPL-2.1.txt',
        'licenses\Slint-Royalty-free-2.0.md',
        'licenses\Lensfun-COPYING.CC_BY-SA_3.0',
        'licenses\Lensfun-README.md',
        'licenses\Lucide-LICENSE'
    )
    foreach ($rel in $required) {
        if (-not (Test-Path -LiteralPath (Join-Path $RootDir $rel))) {
            throw "Release stage compliance check failed: missing required file '$rel'"
        }
    }
    $allItems = @(Get-ChildItem -LiteralPath $RootDir -Recurse -Force)
    foreach ($item in $allItems) {
        $name = $item.Name.ToLowerInvariant()
        if ($item.PSIsContainer -and $name -eq 'models') {
            throw "Release stage compliance check failed: unexpected 'models/' directory in default package ($($item.FullName))"
        }
        if ($name -match '\.(onnx|ort)$' -or $name -like '*.onnx.data' -or $name -like 'onnxruntime*') {
            throw "Release stage compliance check failed: unexpected AI model or ONNX Runtime file ($($item.FullName))"
        }
        if (-not $AllowCodecs) {
            if ($item.PSIsContainer -and $name -eq 'codecs') {
                throw "Release stage compliance check failed: unexpected 'codecs/' directory without -IncludeCodecs"
            }
            if ($name -in @('dcraw_emu.exe', 'magick.exe', 'heif-enc.exe', 'libraw.dll', 'libx265-224.dll', 'libx264-165.dll')) {
                throw "Release stage compliance check failed: unexpected external codec binary '$($item.Name)' without -IncludeCodecs"
            }
        }
    }
}

Assert-CleanReleaseStage -RootDir $stageDir -AllowCodecs ([bool]$IncludeCodecs)

function Add-ZipDirectory {
    param(
        [System.IO.Compression.ZipArchive]$Archive,
        [string]$DirectoryPath,
        [string]$EntryPrefix
    )
    foreach ($item in (Get-ChildItem -LiteralPath $DirectoryPath | Sort-Object Name)) {
        $entryName = "$EntryPrefix/$($item.Name)"
        if ($item.PSIsContainer) {
            Add-ZipDirectory -Archive $Archive -DirectoryPath $item.FullName -EntryPrefix $entryName
            continue
        }
        $entry = $Archive.CreateEntry($entryName, [System.IO.Compression.CompressionLevel]::Optimal)
        $entry.LastWriteTime = $item.LastWriteTimeUtc
        $copied = $false
        for ($attempt = 1; $attempt -le 8; $attempt++) {
            try {
                $inStream = [System.IO.File]::Open(
                    $item.FullName,
                    [System.IO.FileMode]::Open,
                    [System.IO.FileAccess]::Read,
                    ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete)
                )
                try {
                    $outStream = $entry.Open()
                    try {
                        $inStream.CopyTo($outStream)
                    } finally {
                        $outStream.Dispose()
                    }
                } finally {
                    $inStream.Dispose()
                }
                $copied = $true
                break
            } catch [System.IO.IOException] {
                if ($attempt -eq 8) { throw }
                Start-Sleep -Milliseconds 300
            }
        }
        if (-not $copied) {
            throw "Failed to archive $($item.FullName)"
        }
    }
}

function New-PortableZip {
    param(
        [string]$SourceDir,
        [string]$RootFolderName,
        [string]$ZipPath
    )
    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    if (Test-Path -LiteralPath $ZipPath) {
        Remove-Item -LiteralPath $ZipPath -Force
    }
    $archive = [System.IO.Compression.ZipFile]::Open($ZipPath, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        Add-ZipDirectory -Archive $archive -DirectoryPath $SourceDir -EntryPrefix $RootFolderName
    } finally {
        $archive.Dispose()
    }
}

$zipSuffix = if ($IncludeCodecs) { 'windows-x64-portable-with-codecs' } else { 'windows-x64-portable' }
$zipPath = Join-Path $OutputDir "Nokt-$version-$zipSuffix.zip"
Write-Host "Creating portable archive: $zipPath"
New-PortableZip -SourceDir $stageDir -RootFolderName $stageName -ZipPath $zipPath
Write-Sha256File -ArtifactPath $zipPath

if ($BuildInstaller) {
    $iscc = Find-InnoSetupCompiler
    if (-not $iscc) {
        throw 'Inno Setup compiler (ISCC.exe) not found. Install Inno Setup 6 or omit -BuildInstaller.'
    }
    $issPath = Join-Path $PSScriptRoot 'nokt-windows.iss'
    $installerBaseName = if ($IncludeCodecs) {
        "Nokt-$version-windows-x64-setup-with-codecs"
    } else {
        "Nokt-$version-windows-x64-setup"
    }
    Write-Host "Building Inno Setup installer via $iscc ..."
    & $iscc `
        "/DMyAppVersion=$version" `
        "/DStageDir=$stageDir" `
        "/DOutputDir=$OutputDir" `
        "/DOutputBaseName=$installerBaseName" `
        "/DRepoRoot=$repoRoot" `
        $issPath
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC failed (exit code $LASTEXITCODE)"
    }
    $installerPath = Join-Path $OutputDir "$installerBaseName.exe"
    Invoke-CodeSign -FilePath $installerPath -Thumbprint $SignCertThumbprint -Timestamp $TimestampUrl
    Write-Sha256File -ArtifactPath $installerPath
}

Write-Host 'Windows packaging complete.'
