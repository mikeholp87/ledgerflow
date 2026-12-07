# Development

Prerequisites (Debian): `bash scripts/setup-debian.sh` prints the exact `apt` line; it never runs sudo. Verified on Debian forky: rustc 1.99, Node 24, pnpm 12, `libwebkit2gtk-4.1-dev`, `libssl-dev`, `perl`, `make`. Building vendored SQLCipher needs `perl` + `make` (first build ~1 min).

```
pnpm install
pnpm tauri dev                        # hot-reload app
pnpm build                            # creates ./dist (needed once before plain cargo commands)
pnpm tauri build --debug --no-bundle  # native binary: target/debug/ledgerflow
pnpm tauri build                      # installers (deb/appimage/rpm/msi/nsis per tauri.conf.json; rpm needs `rpm`)
pnpm smoke                            # launches the binary, checks it loads and stays alive
LEDGERFLOW_STARTUP_LOG=1 target/release/ledgerflow   # prints page-load time to stderr
```
App data (recent list, demo vault): the OS app-data dir for `app.ledgerflow.desktop`. Override on Linux with `XDG_DATA_HOME` for isolated runs.

Windows: `scripts/setup-windows.ps1` checks MSVC, WebView2, Node, pnpm. **Untested on Windows.**

Tips: in this repo's agent environment a hook rewrites `cargo`/`npx`; use `rtk proxy cargo …` for raw output and `node node_modules/eslint/bin/eslint.js .` for ESLint.
