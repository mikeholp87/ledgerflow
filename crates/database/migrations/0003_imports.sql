-- LedgerFlow schema v3: statement imports, de-duplication links, rules.
-- Staging rows are NOT ledger rows: nothing here changes a balance until a
-- batch is committed through the ledger write path.

CREATE TABLE import_batches (
    id                      INTEGER PRIMARY KEY,
    uuid                    TEXT NOT NULL UNIQUE,
    source_format           TEXT NOT NULL CHECK (source_format IN ('csv','ofx','qfx','qif')),
    file_name               TEXT NOT NULL,
    file_sha256             TEXT NOT NULL,
    account_id              INTEGER NOT NULL REFERENCES accounts(id),
    currency                TEXT NOT NULL REFERENCES currencies(code),
    status                  TEXT NOT NULL CHECK (status IN ('staged','committed','rolled_back','discarded')),
    statement_balance_minor INTEGER,
    statement_balance_date  TEXT,
    parse_errors_json       TEXT NOT NULL DEFAULT '[]',
    warnings_json           TEXT NOT NULL DEFAULT '[]',
    created_at              TEXT NOT NULL,
    committed_at            TEXT,
    rolled_back_at          TEXT,
    rollback_reason         TEXT NOT NULL DEFAULT ''
);
CREATE INDEX import_batches_hash ON import_batches (file_sha256);
CREATE INDEX import_batches_account ON import_batches (account_id, status);

CREATE TABLE import_rows (
    id                  INTEGER PRIMARY KEY,
    batch_id            INTEGER NOT NULL REFERENCES import_batches(id),
    row_no              INTEGER NOT NULL,
    date                TEXT NOT NULL CHECK (date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    amount_minor        INTEGER NOT NULL CHECK (amount_minor <> 0),
    currency            TEXT NOT NULL REFERENCES currencies(code),
    payee               TEXT NOT NULL DEFAULT '',
    memo                TEXT NOT NULL DEFAULT '',
    external_id         TEXT,
    check_number        TEXT NOT NULL DEFAULT '',
    fingerprint         TEXT NOT NULL,
    status              TEXT NOT NULL CHECK (status IN
                          ('new','duplicate','possible_duplicate','transfer_candidate','conflict','wrong_currency')),
    status_detail       TEXT NOT NULL DEFAULT '',
    match_entry_id      INTEGER REFERENCES journal_entries(id),
    decision            TEXT NOT NULL CHECK (decision IN ('import','skip','match','transfer')),
    final_payee         TEXT NOT NULL DEFAULT '',
    category_id         INTEGER REFERENCES accounts(id),
    transfer_account_id INTEGER REFERENCES accounts(id),
    tags_json           TEXT NOT NULL DEFAULT '[]',
    classification      TEXT NOT NULL DEFAULT 'personal' CHECK (classification IN ('personal','business')),
    splits_json         TEXT NOT NULL DEFAULT '[]',
    rule_id             INTEGER,
    -- filled in at commit
    entry_id            INTEGER REFERENCES journal_entries(id),
    undo_json           TEXT,
    UNIQUE (batch_id, row_no)
);
CREATE INDEX import_rows_batch ON import_rows (batch_id, row_no);

-- One row per statement line that is now represented in the ledger. The
-- partial unique index is the database-level guarantee that the same
-- institution transaction id can never be posted twice for an account
-- (scenario E). Rolling a batch back deactivates its links so a corrected
-- file can be imported again.
CREATE TABLE import_links (
    id           INTEGER PRIMARY KEY,
    account_id   INTEGER NOT NULL REFERENCES accounts(id),
    entry_id     INTEGER NOT NULL REFERENCES journal_entries(id),
    batch_id     INTEGER NOT NULL REFERENCES import_batches(id),
    external_id  TEXT,
    fingerprint  TEXT NOT NULL,
    date         TEXT NOT NULL,
    amount_minor INTEGER NOT NULL,
    active       INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1))
);
CREATE UNIQUE INDEX import_links_external ON import_links (account_id, external_id)
    WHERE external_id IS NOT NULL AND active = 1;
CREATE INDEX import_links_fingerprint ON import_links (account_id, fingerprint) WHERE active = 1;
CREATE INDEX import_links_entry ON import_links (entry_id) WHERE active = 1;
CREATE INDEX import_links_batch ON import_links (batch_id);

-- Saved CSV column mappings, one per institution/export layout.
CREATE TABLE import_profiles (
    id           INTEGER PRIMARY KEY,
    name         TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 80),
    mapping_json TEXT NOT NULL,
    created_at   TEXT NOT NULL
);

-- Categorisation rules. Conditions are ANDed; the first matching rule (by
-- priority) wins each field. Rules only ever set fields on rows being
-- imported; they never touch posted transactions.
CREATE TABLE transaction_rules (
    id              INTEGER PRIMARY KEY,
    name            TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    priority        INTEGER NOT NULL DEFAULT 100,
    enabled         INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    conditions_json TEXT NOT NULL,
    actions_json    TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX transaction_rules_order ON transaction_rules (enabled, priority, id);
