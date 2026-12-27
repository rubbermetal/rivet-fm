#!/bin/sh
# Usage: ./install.sh   builds the program and installs it for this user, with its Start menu entry
set -e
cd "$(dirname "$0")"
cargo build --release -j 4
install -Dm755 target/release/files ~/.local/bin/files
install -Dm644 assets/files.desktop ~/.local/share/applications/files.desktop
install -Dm644 assets/files.svg ~/.local/share/icons/hicolor/scalable/apps/files.svg
