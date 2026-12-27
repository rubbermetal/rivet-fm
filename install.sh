#!/bin/sh
# Usage: ./install.sh   builds the program and installs it for this user, with its Start menu entry
set -e
cd "$(dirname "$0")"
cargo build --release -j 4
install -Dm755 target/release/rivet-fm ~/.local/bin/rivet-fm
install -Dm644 assets/rivet-fm.desktop ~/.local/share/applications/rivet-fm.desktop
install -Dm644 assets/rivet-fm.svg ~/.local/share/icons/hicolor/scalable/apps/rivet-fm.svg
