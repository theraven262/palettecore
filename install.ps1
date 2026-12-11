# Installs every palettecore tool with cargo, on Windows.
# Commands go to cargo's bin folder (usually %USERPROFILE%\.cargo\bin).
# Arguments are passed on to every `cargo install`, e.g. .\install.ps1 --force
$ErrorActionPreference = 'Stop'

# The packages, by folder; each installs the commands named below
$packages = @('palettecore', 'shade', 'flow', 'flow/gui', 'prism', 'prism/gui', 'fade', 'fade/gui')

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Error 'cargo was not found: install Rust from https://rustup.rs first'
    exit 1
}

# Folders are relative to this script, wherever it is run from
Set-Location -Path $PSScriptRoot

foreach ($package in $packages) {
    Write-Host "Installing $package"
    cargo install --locked --path $package @args
    if ($LASTEXITCODE -ne 0) {
        Write-Error "Installing $package failed"
        exit $LASTEXITCODE
    }
}

Write-Host 'Installed: pal-check pal-shade pal-flow pal-flow-gui pal-prism pal-prism-gui pal-fade pal-fade-gui'
