#!/bin/sh
# Builds Lockstep and installs it for the current user (~/.local), incl. autostart.
set -e
cd "$(dirname "$0")"
cargo build --release
install -Dm755 target/release/lockstep "$HOME/.local/bin/lockstep"
install -Dm644 icons/lockstep.svg "$HOME/.local/share/icons/hicolor/scalable/apps/lockstep.svg"
install -Dm644 packaging/lockstep.desktop "$HOME/.local/share/applications/lockstep.desktop"
install -Dm644 packaging/lockstep.desktop "$HOME/.config/autostart/lockstep.desktop"
sed -i "s|^Exec=lockstep|Exec=$HOME/.local/bin/lockstep|" \
  "$HOME/.local/share/applications/lockstep.desktop" "$HOME/.config/autostart/lockstep.desktop"
echo "Installed. Start it now with: $HOME/.local/bin/lockstep &"
