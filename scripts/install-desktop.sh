#!/usr/bin/env bash
# Install a per-user launcher + icons so the taskbar/title bar show the LedgerFlow icon.
# On Wayland the icon comes from a .desktop file named after the window's app id ("ledgerflow"),
# not from the binary. Usage: scripts/install-desktop.sh [path-to-binary]
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$(realpath "${1:-$ROOT/target/release/ledgerflow}")"
[ -x "$BIN" ] || {
	echo "binary not found: $BIN (build with: pnpm tauri build --no-bundle)" >&2
	exit 2
}
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
for s in 32 64 128 256 512; do
	mkdir -p "$DATA/icons/hicolor/${s}x${s}/apps"
	magick "$ROOT/assets/icon-1024.png" -resize "${s}x${s}" "$DATA/icons/hicolor/${s}x${s}/apps/ledgerflow.png"
done
mkdir -p "$DATA/icons/hicolor/scalable/apps" "$DATA/applications"
cp "$ROOT/assets/icon.svg" "$DATA/icons/hicolor/scalable/apps/ledgerflow.svg"
cat >"$DATA/applications/ledgerflow.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=LedgerFlow
Comment=Offline-first encrypted personal and small-business finance
Exec=$BIN
Icon=ledgerflow
Terminal=false
Categories=Office;Finance;
StartupWMClass=ledgerflow
DESKTOP
gtk-update-icon-cache -f -t "$DATA/icons/hicolor" >/dev/null 2>&1 || true
update-desktop-database "$DATA/applications" >/dev/null 2>&1 || true
kbuildsycoca6 >/dev/null 2>&1 || true
echo "installed: $DATA/applications/ledgerflow.desktop (Exec=$BIN)"
