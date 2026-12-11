#!/usr/bin/env bash
# Installs every palettecore tool with cargo, on Linux and macOS.
# Commands go to cargo's bin folder (usually ~/.cargo/bin). Arguments are
# passed on to every `cargo install`, e.g. ./install.sh --force
set -euo pipefail

# The packages, by folder; each installs the commands named below
packages=(palettecore shade flow flow/gui prism prism/gui fade fade/gui)

if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo was not found: install Rust from https://rustup.rs first" >&2
    exit 1
fi

# Folders are relative to this script, wherever it is run from
cd "$(dirname "$0")"

for package in "${packages[@]}"; do
    echo "Installing $package"
    # The odd form of "$@" keeps macOS bash 3.2 happy when there are none
    cargo install --locked --path "$package" ${@+"$@"}
done

echo "Installed: pal-check pal-shade pal-flow pal-flow-gui pal-prism pal-prism-gui pal-fade pal-fade-gui"
