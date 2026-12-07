# Security policy

LedgerFlow stores sensitive financial data locally in a SQLCipher-encrypted vault. It has **not** been independently audited and must not be described as certified or "bank-grade".

## Reporting a vulnerability
Open a private security advisory on the GitHub repository (Security → Report a vulnerability). Please do not file public issues for vulnerabilities, and never attach real financial data.

## Scope and limits
Encryption at rest does not protect an unlocked app on a compromised OS (keyloggers, memory scraping, malicious extensions). A forgotten passphrase cannot be recovered. See [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) and [docs/SECURITY.md](docs/SECURITY.md).
