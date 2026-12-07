-- LedgerFlow schema v1: double-entry core.
-- Conventions: dates are 'YYYY-MM-DD'; timestamps are RFC 3339 UTC; money is
-- integer minor units (signed; debit positive, credit negative); rates and
-- quantities are decimal strings. Balances are NEVER stored; always derived.

CREATE TABLE workspace (
    id                      INTEGER PRIMARY KEY CHECK (id = 1),
    uuid                    TEXT NOT NULL UNIQUE,
    name                    TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    reporting_currency      TEXT NOT NULL CHECK (length(reporting_currency) = 3),
    country                 TEXT NOT NULL DEFAULT '',
    date_format             TEXT NOT NULL DEFAULT 'YYYY-MM-DD',
    fiscal_year_start_month INTEGER NOT NULL DEFAULT 1 CHECK (fiscal_year_start_month BETWEEN 1 AND 12),
    budgeting_method        TEXT NOT NULL DEFAULT 'category',
    is_demo                 INTEGER NOT NULL DEFAULT 0 CHECK (is_demo IN (0, 1)),
    created_at              TEXT NOT NULL
);

CREATE TABLE currencies (
    code     TEXT PRIMARY KEY CHECK (length(code) = 3),
    exponent INTEGER NOT NULL CHECK (exponent IN (0, 2, 3))
);

-- Accounts AND categories share one chart of accounts (income/expense kinds are
-- the user-facing "categories"). currency NULL = usable with any currency.
CREATE TABLE accounts (
    id                 INTEGER PRIMARY KEY,
    uuid               TEXT NOT NULL UNIQUE,
    kind               TEXT NOT NULL CHECK (kind IN ('asset','liability','equity','income','expense')),
    subtype            TEXT NOT NULL,
    name               TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    parent_id          INTEGER REFERENCES accounts(id),
    currency           TEXT REFERENCES currencies(code),
    institution        TEXT NOT NULL DEFAULT '',
    masked_number      TEXT NOT NULL DEFAULT '',
    credit_limit_minor INTEGER,
    interest_rate      TEXT,
    notes              TEXT NOT NULL DEFAULT '',
    icon               TEXT NOT NULL DEFAULT '',
    color              TEXT NOT NULL DEFAULT '',
    group_name         TEXT NOT NULL DEFAULT '',
    is_system          INTEGER NOT NULL DEFAULT 0 CHECK (is_system IN (0, 1)),
    is_archived        INTEGER NOT NULL DEFAULT 0 CHECK (is_archived IN (0, 1)),
    include_in_budget  INTEGER NOT NULL DEFAULT 1 CHECK (include_in_budget IN (0, 1)),
    include_in_networth INTEGER NOT NULL DEFAULT 1 CHECK (include_in_networth IN (0, 1)),
    sort_order         INTEGER NOT NULL DEFAULT 0,
    created_at         TEXT NOT NULL,
    -- real (asset/liability) accounts must have a currency
    CHECK (kind NOT IN ('asset','liability') OR currency IS NOT NULL),
    CHECK (parent_id IS NULL OR parent_id <> id)
);
CREATE UNIQUE INDEX accounts_name_unique ON accounts (kind, COALESCE(parent_id, 0), lower(name));
CREATE INDEX accounts_kind ON accounts (kind, is_archived);

CREATE TABLE payees (
    id                  INTEGER PRIMARY KEY,
    uuid                TEXT NOT NULL UNIQUE,
    name                TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    normalized_name     TEXT NOT NULL UNIQUE,
    default_category_id INTEGER REFERENCES accounts(id),
    merged_into_id      INTEGER REFERENCES payees(id),
    created_at          TEXT NOT NULL
);

CREATE TABLE tags (
    id    INTEGER PRIMARY KEY,
    name  TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 60),
    color TEXT NOT NULL DEFAULT ''
);

CREATE TABLE journal_entries (
    id                  INTEGER PRIMARY KEY,
    uuid                TEXT NOT NULL UNIQUE,
    entry_date          TEXT NOT NULL CHECK (entry_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    posted_date         TEXT CHECK (posted_date IS NULL OR posted_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    kind                TEXT NOT NULL CHECK (kind IN
                          ('income','expense','transfer','opening','adjustment','refund','loan_payment','reversal')),
    payee_id            INTEGER REFERENCES payees(id),
    memo                TEXT NOT NULL DEFAULT '',
    reference           TEXT NOT NULL DEFAULT '',
    exchange_rate       TEXT,
    classification      TEXT NOT NULL DEFAULT 'personal' CHECK (classification IN ('personal','business')),
    revision            INTEGER NOT NULL DEFAULT 1,
    reverses_entry_id   INTEGER REFERENCES journal_entries(id),
    voided_by_entry_id  INTEGER REFERENCES journal_entries(id),
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);
CREATE INDEX journal_entries_date ON journal_entries (entry_date, id);
CREATE INDEX journal_entries_payee ON journal_entries (payee_id);

CREATE TABLE postings (
    id           INTEGER PRIMARY KEY,
    entry_id     INTEGER NOT NULL REFERENCES journal_entries(id),
    account_id   INTEGER NOT NULL REFERENCES accounts(id),
    amount_minor INTEGER NOT NULL CHECK (amount_minor <> 0),
    currency     TEXT NOT NULL REFERENCES currencies(code),
    memo         TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','cleared','reconciled')),
    position     INTEGER NOT NULL DEFAULT 0,
    -- Denormalised copy of journal_entries.entry_date, maintained by the triggers
    -- below purely so the register/reports can use covering indexes. Rebuildable.
    entry_date   TEXT NOT NULL DEFAULT ''
);
CREATE INDEX postings_entry ON postings (entry_id);
-- Covering index: register paging, running balances, account balances.
CREATE INDEX postings_register ON postings (account_id, entry_date, entry_id, id, amount_minor, status);
-- Covering index: period reports (income/expense by date range).
CREATE INDEX postings_by_date ON postings (entry_date, account_id, currency, amount_minor);

CREATE TRIGGER postings_fill_date AFTER INSERT ON postings
BEGIN
    UPDATE postings SET entry_date = (SELECT entry_date FROM journal_entries WHERE id = NEW.entry_id) WHERE id = NEW.id;
END;
CREATE TRIGGER entries_propagate_date AFTER UPDATE OF entry_date ON journal_entries
BEGIN
    UPDATE postings SET entry_date = NEW.entry_date WHERE entry_id = NEW.id;
END;

-- A posting's currency must match its account's currency when the account has one.
CREATE TRIGGER postings_currency_check BEFORE INSERT ON postings
WHEN (SELECT currency FROM accounts WHERE id = NEW.account_id) IS NOT NULL
 AND (SELECT currency FROM accounts WHERE id = NEW.account_id) <> NEW.currency
BEGIN
    SELECT RAISE(ABORT, 'posting currency does not match account currency');
END;

-- Archived accounts cannot receive new postings.
CREATE TRIGGER postings_archived_check BEFORE INSERT ON postings
WHEN (SELECT is_archived FROM accounts WHERE id = NEW.account_id) = 1
BEGIN
    SELECT RAISE(ABORT, 'account is archived');
END;

-- Reconciled postings are protected: no delete, no change of amount/account.
CREATE TRIGGER postings_reconciled_no_delete BEFORE DELETE ON postings
WHEN OLD.status = 'reconciled'
BEGIN
    SELECT RAISE(ABORT, 'posting is reconciled and protected');
END;
CREATE TRIGGER postings_reconciled_no_update BEFORE UPDATE OF amount_minor, account_id, currency, entry_id ON postings
WHEN OLD.status = 'reconciled'
BEGIN
    SELECT RAISE(ABORT, 'posting is reconciled and protected');
END;

CREATE TABLE transaction_tags (
    entry_id INTEGER NOT NULL REFERENCES journal_entries(id),
    tag_id   INTEGER NOT NULL REFERENCES tags(id),
    PRIMARY KEY (entry_id, tag_id)
);
CREATE INDEX transaction_tags_tag ON transaction_tags (tag_id);

-- Full snapshot of an entry (JSON) before each edit/void; append-only.
CREATE TABLE transaction_revisions (
    id         INTEGER PRIMARY KEY,
    entry_id   INTEGER NOT NULL REFERENCES journal_entries(id),
    revision   INTEGER NOT NULL,
    snapshot   TEXT NOT NULL,
    reason     TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    UNIQUE (entry_id, revision)
);
CREATE TRIGGER transaction_revisions_append_only_u BEFORE UPDATE ON transaction_revisions
BEGIN SELECT RAISE(ABORT, 'transaction_revisions is append-only'); END;
CREATE TRIGGER transaction_revisions_append_only_d BEFORE DELETE ON transaction_revisions
BEGIN SELECT RAISE(ABORT, 'transaction_revisions is append-only'); END;

CREATE TABLE exchange_rates (
    id         INTEGER PRIMARY KEY,
    base       TEXT NOT NULL REFERENCES currencies(code),
    quote      TEXT NOT NULL REFERENCES currencies(code),
    rate       TEXT NOT NULL,
    rate_date  TEXT NOT NULL,
    source     TEXT NOT NULL DEFAULT 'manual',
    created_at TEXT NOT NULL,
    UNIQUE (base, quote, rate_date, source),
    CHECK (base <> quote)
);

CREATE TABLE application_settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- Never records secrets or passphrases.
CREATE TABLE audit_events (
    id     INTEGER PRIMARY KEY,
    at     TEXT NOT NULL,
    event  TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT ''
);
