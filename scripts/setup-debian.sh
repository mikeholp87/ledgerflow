#!/usr/bin/env bash
# Checks (and, with --print, shows) what LedgerFlow needs on Debian/Ubuntu.
# This script never runs sudo or installs anything itself.
set -euo pipefail

PKGS=(build-essential pkg-config perl make libwebkit2gtk-4.1-dev libssl-dev librsvg2-dev
	libayatana-appindicator3-dev libxdo-dev libgtk-3-dev libsoup-3.0-dev curl wget file)

missing=()
for p in "${PKGS[@]}"; do
	dpkg -s "$p" >/dev/null 2>&1 || missing+=("$p")
done

echo "== Tooling =="
for t in rustc cargo node pnpm; do
	if command -v "$t" >/dev/null 2>&1; then printf '%-6s %s\n' "$t" "$("$t" --version | head -1)"; else printf '%-6s MISSING\n' "$t"; fi
done

echo "== System packages =="
if [ "${#missing[@]}" -eq 0 ]; then
	echo "All required packages are installed."
else
	echo "Missing: ${missing[*]}"
	echo "Install them yourself with:"
	echo "  sudo apt install ${missing[*]}"
fi

echo "== Next steps =="
echo "  pnpm install && pnpm tauri dev"
echo "Rust: https://rustup.rs   Node LTS: https://nodejs.org   pnpm: https://pnpm.io/installation"
