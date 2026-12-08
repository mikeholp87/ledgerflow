#!/usr/bin/env bash
# Native smoke test: launch the built binary against an isolated data dir and make sure it
# loads its frontend and stays alive. NOTE: this cannot tell the real UI from the "Could not connect to
# localhost" error page a plain `cargo build --release` binary shows; build with `pnpm tauri build --no-bundle`. Usage: scripts/smoke.sh [path-to-binary]
set -euo pipefail
BIN="${1:-target/debug/ledgerflow}"
[ -x "$BIN" ] || {
	echo "binary not found: $BIN (build with: pnpm tauri build --debug --no-bundle)"; exit 2
}
DATA="$(mktemp -d)"
LOG="$(mktemp)"
trap 'kill "${PID:-0}" 2>/dev/null || true; rm -rf "$DATA" "$LOG"' EXIT
LEDGERFLOW_STARTUP_LOG=1 XDG_DATA_HOME="$DATA" XDG_CONFIG_HOME="$DATA/cfg" "$BIN" >"$LOG" 2>&1 &
PID=$!
for _ in $(seq 1 100); do
	grep -q 'page Finished' "$LOG" && break
	kill -0 "$PID" 2>/dev/null || {
		echo "app exited early"
		cat "$LOG"; exit 1
	}
	sleep 0.1
done
grep -q 'page Finished' "$LOG" || {
	echo "frontend did not finish loading"
	cat "$LOG"; exit 1
}
sleep 2
kill -0 "$PID" 2>/dev/null || {
	echo "app crashed after load"
	cat "$LOG"; exit 1
}
echo "OK: $(grep 'page Finished' "$LOG")"
