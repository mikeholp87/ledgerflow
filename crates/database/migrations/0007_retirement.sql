-- LedgerFlow schema v7: saved retirement scenarios (planning inputs only; never touches the ledger).
CREATE TABLE retirement_scenarios (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 80),
    params_json TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
