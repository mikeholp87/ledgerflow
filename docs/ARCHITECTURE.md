# Architecture

```
React UI (src/)  --typed invoke-->  src-tauri (commands, state, auto-lock/backup)
                                         |
                       +-----------------+------------------+
                    ledger (domain)   database (vault)   finance-core (Money)
                       \_______ rusqlite + SQLCipher (vendored OpenSSL) _______/
```

| Layer | Location | Responsibility |
|---|---|---|
| Presentation | `src/` | Forms, tables, charts. Parses user input to exact minor units for convenience; the backend re-validates everything. |
| IPC | `src-tauri/src/commands.rs` | One typed command per action. `deny_unknown_fields` on create-vault args; stable error codes; blocking work on `spawn_blocking`. |
| App state | `src-tauri/src/state.rs` | `Mutex<Option<Vault>>`; commands fail closed (`locked`) when no vault; inactivity timer drops the vault. |
| Statement parsers | `crates/importers` | CSV, OFX/QFX, QIF → `ParsedStatement`. Pure: bytes in, typed rows out; no DB, filesystem or network. |
| Domain | `crates/ledger` | All accounting rules and derived figures. Takes `&mut Connection`; one SQL transaction per operation. |
| Persistence | `crates/database` | Open/create/rekey, WAL + `synchronous=FULL` + FKs on every connection, migrations, backup archive. |
| Primitives | `crates/finance-core` | `Currency` (validated ISO 4217 subset), `Money`, rounding. |

Unbuilt from the original structure (created when needed, not before): `budgeting`, `forecasting`, `investments`, `reporting`, `integrations`.

## Data flow example: "record expense"
UI builds `{meta, account_id, splits[]}` → `tx_expense` → `ledger::tx::record_expense` builds a balanced `NewEntry` (credit account, debit categories) → `journal::post_entry` validates (≥2 postings, accounts exist/unarchived, currency matches, balanced **per currency**, no reconciled-on-create) → inserts entry+postings+tags in one transaction → triggers fill the denormalised posting date.

## Process model
One Tauri process; webview is untrusted-ish (strict CSP, no remote content). No local HTTP server, no Electron, no Docker. File dialogs are opened from Rust so the webview needs no fs permissions. Single-instance protection is a `<vault>.lock` file lock (`File::try_lock`).

## Extension points (Phase 2+)
New features add typed commands + ledger functions + (if needed) a new numbered migration. Budgets are *planning records* (own tables), never ledger rows.
