-- LedgerFlow schema v5: asset valuations. Each valuation that changes a balance
-- is also an ordinary adjustment entry (against the "Valuation Adjustments"
-- equity account), so net worth stays derived from postings.
CREATE TABLE account_valuations (
    id             INTEGER PRIMARY KEY,
    account_id     INTEGER NOT NULL REFERENCES accounts(id),
    valuation_date TEXT NOT NULL CHECK (valuation_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    value_minor    INTEGER NOT NULL CHECK (value_minor >= 0),
    delta_minor    INTEGER NOT NULL,
    note           TEXT NOT NULL DEFAULT '',
    entry_id       INTEGER REFERENCES journal_entries(id),
    voided         INTEGER NOT NULL DEFAULT 0 CHECK (voided IN (0, 1)),
    created_at     TEXT NOT NULL
);
CREATE INDEX account_valuations_account ON account_valuations (account_id, valuation_date, id);
