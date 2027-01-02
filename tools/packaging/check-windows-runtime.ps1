[CmdletBinding()]
param([Parameter(Mandatory)][string]$BinaryPath)
$ErrorActionPreference = 'Stop'
$tool = Get-Command dumpbin.exe -ErrorAction SilentlyContinue
if ($tool) {
    $dumpbin = $tool.Source
} else {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $dumpbin = & $vswhere -latest -prerelease -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' |
        Select-Object -First 1
}
if (!$dumpbin) { throw 'Install the Visual C++ x64 build tools to check runtime dependencies.' }
$imports = & $dumpbin /nologo /dependents $BinaryPath
if ($LASTEXITCODE -ne 0 -or !($imports -match '^\s*kernel32\.dll\s*$')) {
    throw "Could not inspect dependencies of $BinaryPath"
}
$runtime = $imports -match '^\s*(vcruntime|msvcp|concrt|vcomp|msvcr\d)\S*\.dll\s*$'
if ($runtime) { throw "Unexpected Visual C++ runtime dependency: $runtime" }
Write-Host 'Checked executable imports: no dynamic Visual C++ runtime required.'
