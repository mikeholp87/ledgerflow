# LedgerFlow research notes

Status: Phase 0 complete for what Phase 1 needs; provider/FX/market-data research is deferred to Phase 6. Only facts verified in-session are listed. Dated 2026-12-06/07.

## Environment (verified)
Debian forky/sid x86_64, rustc/cargo 1.99.1, Node 24.16, pnpm 12.26, gcc 16.2,
webkit2gtk-4.1 2.52.6, openssl 3.6.5, librsvg 2.63, libsoup3 3.8.1.
`cargo-audit`, `cargo-deny`, `shellcheck`, `shfmt`, `hyperfine` installed. `rpm` NOT installed
(RPM bundle cannot be built locally). Windows build/test not possible on this host.

## Dependency versions (crates.io / npm registry, queried 2026-12-06)
| Package | Latest stable | Note |
|---|---|---|
| tauri (crate) | 2.13.0 | 3.0.0-alpha exists; **stay on 2.x** (alpha is not stable) |
| tauri-build | 2.8.0 | |
| tauri-plugin-dialog | 2.9.0 | |
| @tauri-apps/cli, @tauri-apps/api | 2.13.0 | `next` tag is 3.0 alpha; use `latest` |
| rusqlite | 0.43.0 | features `bundled-sqlcipher`, `bundled-sqlcipher-vendored-openssl` exist |
| rust_decimal | 1.43.0 | |
| proptest | 1.12.0 | |
| thiserror | 2.0.21 | |
| serde / serde_json | 1.0.229 / 1.0.154 | |
| uuid / time / zeroize / tracing | 1.29.3 / 0.3.55 / 1.9.2 / 0.1.44 | |
| sha2 | 0.11.3 | |
| react | 19.3.1 | |
| vite | 8.4.1 | |
| tailwindcss | 4.3.5 | |
| @tanstack/react-query / react-table / react-virtual | 5.108.6 / 9.3.1 (**using 8.21.3**, v9 is a rewrite) / 3.14.32 | |
| zustand | 5.1.0 | |
| echarts | 6.1.0 | |
| vitest | 5.1.2 | |
| @playwright/test | 1.65.2 | |
| typescript | 7.0.2 latest; **using 5.9.3** | `typescript-eslint` supports `<6.1.0`; revisit when it supports 7 |
| lucide-react | 1.88.0 | |

## Licences and advisories (checked 2026-12-07)
- `cargo audit`: 0 vulnerabilities; 1 warning — `chrono` 0.4.45 *unmaintained* (RUSTSEC-2026-0543), transitive via Tauri.
- `cargo deny check licenses advisories bans sources`: pass (`deny.toml`). SQLCipher vendored crate (`sqlcipher-src`) declares `MIT AND BSD-3-Clause AND blessing AND WTFPL`; all permissive.
- `pnpm audit --prod`: no known vulnerabilities.
- SQLCipher 4.20.0 community (SQLite 3.54.1) verified at runtime via `PRAGMA cipher_version`; `VACUUM INTO` verified to keep encryption with the same key (probe, 2026-12-06).

## Decisions so far
- SQLCipher via `rusqlite` feature `bundled-sqlcipher-vendored-openssl` (no system SQLCipher needed, same on Windows).
- Tauri 2.x stable, not 3.0 alpha.
- Quicken `.qdf` files: no legally usable, verified importer known; **not supported**. QIF/QFX/CSV only.
- Bank sync, FX rate APIs, market data, AI: external services, all optional; none enabled in Phase 1.

## Behaviours worth knowing
- Tauri documents that non-async commands run on the main thread (not re-verified here) → all commands are `async` + `spawn_blocking`.
- `File::try_lock` (stable since Rust 1.89; compiled and tested here) is used for single-instance locking; MSRV set to 1.89.
- WebKitGTK rendered native `<select>` with a white background in dark mode until `color-scheme: dark` was set (observed in a screenshot of the native app).

## Limitations of this research
The official documentation sites listed in the project brief were **not read in full** during this session (no document fetch was performed). Versions, licences and advisories above come from registry queries and tools; security-relevant behaviour (encryption, backup, locking) was verified by tests/probes rather than by documentation review.

## Still to research
Official docs review (Tauri security/capabilities, SQLite backup, SQLCipher, OWASP), provider terms/coverage
(Plaid, SimpleFIN, GoCardless, Wise), exchange-rate source licensing.
