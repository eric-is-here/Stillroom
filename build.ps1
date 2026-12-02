param(
    [ValidateSet('build', 'run', 'test', 'check')]
    [string]$Action = 'run'
)

$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $toolchain = Join-Path $env:USERPROFILE '.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin'
    if (-not (Test-Path -LiteralPath (Join-Path $toolchain 'cargo.exe'))) {
        throw 'Install stable Rust from https://rustup.rs and restart PowerShell.'
    }
    $env:Path = "$toolchain;$env:Path"
}

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path -LiteralPath $vswhere)) {
    throw 'Install Visual Studio Build Tools with Desktop development with C++ and the Windows SDK.'
}
$installation = & $vswhere -latest -products '*' -property installationPath
if (-not $installation) {
    throw 'A complete Visual Studio Build Tools installation is required.'
}
$compiler = Get-ChildItem -LiteralPath (Join-Path $installation 'VC\Tools\MSVC') -Directory |
    Sort-Object Name -Descending | Select-Object -First 1
$sdk = Get-ChildItem -LiteralPath (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\Lib') -Directory |
    Sort-Object Name -Descending | Select-Object -First 1
if (-not $compiler -or -not $sdk) {
    throw 'The C++ compiler or Windows SDK is missing. Complete the Build Tools installation.'
}
$linker = Join-Path $compiler.FullName 'bin\Hostx64\x64'
if (-not (Test-Path -LiteralPath (Join-Path $linker 'link.exe'))) {
    $linker = Join-Path $compiler.FullName 'bin\Hostx86\x64'
}
$env:Path = "$linker;$env:Path"
$env:LIB = (Join-Path $compiler.FullName 'lib\x64') + ';' +
    (Join-Path $sdk.FullName 'um\x64') + ';' + (Join-Path $sdk.FullName 'ucrt\x64')
$arguments = @($Action, '--locked')
if ($Action -in @('build', 'run')) { $arguments += '--release' }
& cargo @arguments
exit $LASTEXITCODE
