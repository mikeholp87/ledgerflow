# Threat model

**Assets:** financial records, passphrase, backups. **Trust boundary:** webview ↔ Rust IPC; app ↔ filesystem.

| Threat | Mitigation | Residual |
|---|---|---|
| Stolen laptop/disk or copied vault/backup | SQLCipher AES-256 + HMAC; strong passphrase required | Weak passphrase; attacker offline brute force (PBKDF2 256k) |
| Wrong/guessed passphrase | Opens fail closed, no file modification | Online guessing is local only; no lockout/backoff yet |
| Malicious/compromised webview content (XSS) | Strict CSP, no remote content, React escaping, no `dangerouslySetInnerHTML`, typed IPC with server-side validation | An XSS could still call allowed commands while unlocked |
| Arbitrary file write via IPC | Absolute path + extension checks; create refuses existing files; restore never deletes | Could create new `.lfvault`/`.lfbackup` files in user-writable dirs |
| SQL injection | Parameterised queries everywhere; the only dynamic SQL is a fixed column list/placeholders built from enums; LIKE wildcards escaped | — |
| Corruption / power loss | WAL + `synchronous=FULL`, transactional writes, integrity check, verified backups, migration rollback | Disk-level faults |
| Concurrent instances | File lock; second open fails with `AlreadyOpen` | Network filesystems may not honour locks |
| Tampered backup | SHA-256 manifest + SQLCipher page MAC; size cap; fixed extraction name | — |
| Unlocked-machine compromise | Auto-lock | Out of scope: keyloggers, memory scraping, malware |
| Supply chain | Audit/deny in CI, lockfiles, vendored crypto source | Unaudited transitive deps |
| Data exfiltration by the app | No network code | — |
| Malicious payee/memo text exported to CSV (formula injection) | Text cells sanitised; HTML export escaped, script-free, CSP | Spreadsheet apps that ignore the apostrophe convention |
| Duplicate/phantom bill payments | Idempotency keys, drafts are not payments, no outbound payments exist | — |
