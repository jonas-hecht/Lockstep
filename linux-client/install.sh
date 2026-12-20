#!/bin/sh
# Builds Lockstep and installs it for the current user (~/.local), incl. autostart.
set -e
cd "$(dirname "$0")"

# Prefer a rustup toolchain over an older distribution package (e.g. Debian's /usr/bin/cargo).
[ -x "$HOME/.cargo/bin/cargo" ] && PATH="$HOME/.cargo/bin:$PATH"
need=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)
have=$(rustc --version 2>/dev/null | cut -d' ' -f2)
if [ -z "$have" ] || [ "$(printf '%s\n%s\n' "$need" "$have" | sort -V | head -1)" != "$need" ]; then
  echo "Lockstep needs Rust >= $need (found: ${have:-none})." >&2
  echo "Install a current toolchain with rustup: https://rustup.rs" >&2
  echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
  echo "or update an existing one: rustup update stable" >&2
  exit 1
fi

cargo build --release
install -Dm755 target/release/lockstep "$HOME/.local/bin/lockstep"
install -Dm644 icons/lockstep.svg "$HOME/.local/share/icons/hicolor/scalable/apps/lockstep.svg"
install -Dm644 icons/lockstep-128.png "$HOME/.local/share/icons/hicolor/128x128/apps/lockstep.png"
install -Dm644 packaging/lockstep.desktop "$HOME/.local/share/applications/lockstep.desktop"
install -Dm644 packaging/lockstep.desktop "$HOME/.config/autostart/lockstep.desktop"
sed -i "s|^Exec=lockstep|Exec=$HOME/.local/bin/lockstep|" \
  "$HOME/.local/share/applications/lockstep.desktop" "$HOME/.config/autostart/lockstep.desktop"
# A running Plasma caches failed icon lookups; without this the taskbar shows a generic icon
# for Lockstep until the next login.
command -v dbus-send >/dev/null &&
  dbus-send --session --type=signal /KIconLoader org.kde.KIconLoader.iconChanged int32:0 2>/dev/null || true
echo "Installed. Start it now with: $HOME/.local/bin/lockstep &"
