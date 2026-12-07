-- LedgerFlow schema v2 (Phase 2): budgets, recurring schedules, savings goals, reconciliation, saved reports.
-- Budgets, schedules and goals are PLANNING records. They never create ledger rows by themselves.

CREATE TABLE budgets (
    id            INTEGER PRIMARY KEY,
    uuid          TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 120),
    method        TEXT NOT NULL CHECK (method IN ('category','zero_based','envelope','percentage','fifty_thirty_twenty','custom')),
    scope         TEXT NOT NULL DEFAULT 'all' CHECK (scope IN ('all','personal','business')),
    period_kind   TEXT NOT NULL DEFAULT 'monthly' CHECK (period_kind IN ('monthly','annual','custom')),
    custom_start  TEXT,
    custom_end    TEXT,
    currency      TEXT NOT NULL REFERENCES currencies(code),
    rollover_mode TEXT NOT NULL DEFAULT 'none' CHECK (rollover_mode IN ('none','unused','all')),
    start_period  TEXT NOT NULL CHECK (start_period GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]'),
    is_archived   INTEGER NOT NULL DEFAULT 0 CHECK (is_archived IN (0, 1)),
    created_at    TEXT NOT NULL,
    CHECK (period_kind <> 'custom' OR (custom_start IS NOT NULL AND custom_end IS NOT NULL AND custom_start <= custom_end))
);

-- period_key: 'YYYY-MM' (monthly), 'YYYY' (annual) or 'custom'.
CREATE TABLE budget_allocations (
    budget_id    INTEGER NOT NULL REFERENCES budgets(id),
    category_id  INTEGER NOT NULL REFERENCES accounts(id),
    period_key   TEXT NOT NULL,
    planned_minor INTEGER NOT NULL DEFAULT 0 CHECK (planned_minor >= 0),
    percent      TEXT,
    PRIMARY KEY (budget_id, category_id, period_key)
) WITHOUT ROWID;

CREATE TABLE category_buckets (
    category_id INTEGER PRIMARY KEY REFERENCES accounts(id),
    bucket      TEXT NOT NULL CHECK (bucket IN ('needs','wants','savings'))
);

CREATE TABLE recurring_schedules (
    id             INTEGER PRIMARY KEY,
    uuid           TEXT NOT NULL UNIQUE,
    name           TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    kind           TEXT NOT NULL CHECK (kind IN ('expense','income','transfer')),
    account_id     INTEGER NOT NULL REFERENCES accounts(id),
    to_account_id  INTEGER REFERENCES accounts(id),
    category_id    INTEGER REFERENCES accounts(id),
    payee          TEXT NOT NULL DEFAULT '',
    amount_minor   INTEGER NOT NULL CHECK (amount_minor > 0),
    currency       TEXT NOT NULL REFERENCES currencies(code),
    variable       INTEGER NOT NULL DEFAULT 0 CHECK (variable IN (0, 1)),
    frequency      TEXT NOT NULL CHECK (frequency IN ('daily','weekly','biweekly','monthly','quarterly','annual','custom')),
    every_n        INTEGER NOT NULL DEFAULT 1 CHECK (every_n BETWEEN 1 AND 366),
    custom_unit    TEXT CHECK (custom_unit IN ('day','week','month','year')),
    anchor_date    TEXT NOT NULL CHECK (anchor_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    end_date       TEXT,
    status         TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','paused','cancelled')),
    auto_post      INTEGER NOT NULL DEFAULT 0 CHECK (auto_post IN (0, 1)),
    reminder_days  INTEGER NOT NULL DEFAULT 3 CHECK (reminder_days BETWEEN 0 AND 60),
    is_subscription INTEGER NOT NULL DEFAULT 0 CHECK (is_subscription IN (0, 1)),
    classification TEXT NOT NULL DEFAULT 'personal' CHECK (classification IN ('personal','business')),
    memo           TEXT NOT NULL DEFAULT '',
    created_at     TEXT NOT NULL,
    CHECK (frequency <> 'custom' OR custom_unit IS NOT NULL),
    CHECK (kind <> 'transfer' OR to_account_id IS NOT NULL),
    CHECK (kind = 'transfer' OR category_id IS NOT NULL)
);

CREATE TABLE schedule_price_changes (
    schedule_id    INTEGER NOT NULL REFERENCES recurring_schedules(id),
    effective_date TEXT NOT NULL,
    amount_minor   INTEGER NOT NULL CHECK (amount_minor > 0),
    PRIMARY KEY (schedule_id, effective_date)
) WITHOUT ROWID;

-- A pending occurrence is a DRAFT: it is not a payment until a real transaction is recorded.
CREATE TABLE scheduled_occurrences (
    id              INTEGER PRIMARY KEY,
    schedule_id     INTEGER NOT NULL REFERENCES recurring_schedules(id),
    due_date        TEXT NOT NULL,
    idempotency_key TEXT NOT NULL UNIQUE,
    status          TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','posted','skipped')),
    amount_minor    INTEGER NOT NULL CHECK (amount_minor > 0),
    entry_id        INTEGER REFERENCES journal_entries(id),
    snoozed_until   TEXT,
    created_at      TEXT NOT NULL,
    UNIQUE (schedule_id, due_date),
    CHECK ((status = 'posted') = (entry_id IS NOT NULL))
);
CREATE INDEX occurrences_due ON scheduled_occurrences (due_date, status);

CREATE TABLE savings_goals (
    id                        INTEGER PRIMARY KEY,
    uuid                      TEXT NOT NULL UNIQUE,
    name                      TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    target_minor              INTEGER NOT NULL CHECK (target_minor > 0),
    currency                  TEXT NOT NULL REFERENCES currencies(code),
    deadline                  TEXT,
    priority                  INTEGER NOT NULL DEFAULT 3 CHECK (priority BETWEEN 1 AND 5),
    status                    TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','achieved','archived')),
    monthly_contribution_minor INTEGER NOT NULL DEFAULT 0 CHECK (monthly_contribution_minor >= 0),
    notes                     TEXT NOT NULL DEFAULT '',
    created_at                TEXT NOT NULL
);
-- Earmarks: virtual money inside an account. Not a transfer; the ledger is unchanged.
CREATE TABLE goal_allocations (
    goal_id      INTEGER NOT NULL REFERENCES savings_goals(id),
    account_id   INTEGER NOT NULL REFERENCES accounts(id),
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),
    PRIMARY KEY (goal_id, account_id)
) WITHOUT ROWID;
CREATE TABLE goal_events (
    id          INTEGER PRIMARY KEY,
    goal_id     INTEGER NOT NULL REFERENCES savings_goals(id),
    event_date  TEXT NOT NULL,
    account_id  INTEGER REFERENCES accounts(id),
    delta_minor INTEGER NOT NULL,
    currency    TEXT NOT NULL,
    note        TEXT NOT NULL DEFAULT ''
);
CREATE INDEX goal_events_goal ON goal_events (goal_id, event_date);

CREATE TABLE reconciliations (
    id                 INTEGER PRIMARY KEY,
    account_id         INTEGER NOT NULL REFERENCES accounts(id),
    statement_date     TEXT NOT NULL,
    opening_minor      INTEGER NOT NULL,   -- signed ledger sign (liabilities negative)
    closing_minor      INTEGER NOT NULL,
    status             TEXT NOT NULL DEFAULT 'in_progress' CHECK (status IN ('in_progress','completed','reopened')),
    adjustment_entry_id INTEGER REFERENCES journal_entries(id),
    note               TEXT NOT NULL DEFAULT '',
    created_at         TEXT NOT NULL,
    completed_at       TEXT,
    reopened_at        TEXT,
    reopen_reason      TEXT
);
CREATE UNIQUE INDEX reconciliations_one_open ON reconciliations (account_id) WHERE status = 'in_progress';
CREATE TABLE reconciliation_items (
    reconciliation_id INTEGER NOT NULL REFERENCES reconciliations(id),
    posting_id        INTEGER NOT NULL REFERENCES postings(id),
    PRIMARY KEY (reconciliation_id, posting_id)
) WITHOUT ROWID;

CREATE TABLE saved_reports (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 120),
    request    TEXT NOT NULL,
    created_at TEXT NOT NULL
);
