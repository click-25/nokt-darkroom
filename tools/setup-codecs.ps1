# Run from x64 Developer PowerShell with MSVC and Windows tar (zstd and 7zip).
[CmdletBinding()]
param(
    [ValidateSet('debug','release')][string]$Profile = 'debug',
    [string]$Cache = (Join-Path $PSScriptRoot '../target/codec-downloads')
)
$ErrorActionPreference = 'Stop'
$manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'windows-codecs.json') -Raw | ConvertFrom-Json
$destination = Join-Path $PSScriptRoot "../target/$Profile/codecs"
$stage = Join-Path $Cache ([Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage -Force | Out-Null
Get-Command nmake.exe, cl.exe, tar.exe, curl.exe | Out-Null
foreach ($item in $manifest.PSObject.Properties) {
    $archive = Join-Path $Cache $item.Name
    $package = $item.Value
    if (!(Test-Path -LiteralPath $archive)) {
        curl.exe --fail --location --retry 2 --output $archive $package.url
        if ($LASTEXITCODE) { throw "Download failed for $($item.Name)" }
    }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash -ne $package.sha256) {
        throw "Hash mismatch for $($item.Name)"
    }
    $files = @($package.files)
    tar.exe -xf $archive -C $stage @files
    if ($LASTEXITCODE) { throw "Cannot unpack $archive" }
}
$lib = Get-ChildItem -LiteralPath $stage -Filter 'LibRaw-*' -Directory | Select-Object -First 1
if (!$lib) { throw 'Missing LibRaw source' }
Push-Location -LiteralPath $lib.FullName
try {
    nmake.exe /f Makefile.msvc bin\dcraw_emu.exe
    if ($LASTEXITCODE) { throw 'LibRaw build failed' }
} finally {
    Pop-Location
}
New-Item -ItemType Directory -Path $destination -Force | Out-Null
foreach ($item in $manifest.PSObject.Properties) {
    foreach ($file in $item.Value.files) {
        Copy-Item -LiteralPath (Join-Path $stage $file) -Destination $destination
    }
}
foreach ($file in 'bin/dcraw_emu.exe','bin/libraw.dll','LICENSE.CDDL','LICENSE.LGPL') {
    Copy-Item -LiteralPath (Join-Path $lib.FullName $file) -Destination $destination
}
& (Join-Path $destination 'magick.exe') -version
if ($LASTEXITCODE) { throw 'Cannot start ImageMagick' }
& (Join-Path $destination 'heif-enc.exe') --list-encoders
if ($LASTEXITCODE) { throw 'Cannot start heif-enc' }
