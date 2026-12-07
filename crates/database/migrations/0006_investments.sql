-- LedgerFlow schema v6: investments. Positions are derived from lots; the money side
-- of every trade is an ordinary ledger entry (cash account <-> a per-holding asset account).
CREATE TABLE securities (
    id         INTEGER PRIMARY KEY,
    symbol     TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(symbol) BETWEEN 1 AND 20),
    name       TEXT NOT NULL DEFAULT '',
    currency   TEXT NOT NULL REFERENCES currencies(code),
    kind       TEXT NOT NULL CHECK (kind IN ('stock','etf','fund','bond','crypto','other')),
    created_at TEXT NOT NULL
);

CREATE TABLE security_prices (
    security_id INTEGER NOT NULL REFERENCES securities(id),
    price_date  TEXT NOT NULL CHECK (price_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    price       TEXT NOT NULL,           -- decimal string, > 0
    source      TEXT NOT NULL DEFAULT 'manual',
    PRIMARY KEY (security_id, price_date)
) WITHOUT ROWID;

-- One holding = one security in one brokerage account, carried in its own asset account.
CREATE TABLE holdings (
    id                   INTEGER PRIMARY KEY,
    brokerage_account_id INTEGER NOT NULL REFERENCES accounts(id),
    security_id          INTEGER NOT NULL REFERENCES securities(id),
    holding_account_id   INTEGER NOT NULL UNIQUE REFERENCES accounts(id),
    created_at           TEXT NOT NULL,
    UNIQUE (brokerage_account_id, security_id)
);

CREATE TABLE investment_txns (
    id          INTEGER PRIMARY KEY,
    holding_id  INTEGER NOT NULL REFERENCES holdings(id),
    kind        TEXT NOT NULL CHECK (kind IN ('buy','sell')),
    trade_date  TEXT NOT NULL CHECK (trade_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    quantity    TEXT NOT NULL,
    price       TEXT NOT NULL,
    fee_minor   INTEGER NOT NULL DEFAULT 0 CHECK (fee_minor >= 0),
    gross_minor INTEGER NOT NULL CHECK (gross_minor > 0),    -- quantity x price, rounded half-even
    entry_id    INTEGER NOT NULL REFERENCES journal_entries(id),
    note        TEXT NOT NULL DEFAULT '',
    voided      INTEGER NOT NULL DEFAULT 0 CHECK (voided IN (0, 1)),
    created_at  TEXT NOT NULL
);
CREATE INDEX investment_txns_holding ON investment_txns (holding_id, trade_date, id);

CREATE TABLE investment_lots (
    id                   INTEGER PRIMARY KEY,
    holding_id           INTEGER NOT NULL REFERENCES holdings(id),
    buy_txn_id           INTEGER NOT NULL REFERENCES investment_txns(id),
    acquired_date        TEXT NOT NULL,
    quantity             TEXT NOT NULL,
    quantity_remaining   TEXT NOT NULL,
    cost_minor           INTEGER NOT NULL CHECK (cost_minor > 0),      -- price x quantity + fee
    cost_remaining_minor INTEGER NOT NULL CHECK (cost_remaining_minor >= 0),
    is_open              INTEGER NOT NULL DEFAULT 1 CHECK (is_open IN (0, 1))
);
CREATE INDEX investment_lots_open ON investment_lots (holding_id, is_open, acquired_date, id);

CREATE TABLE lot_disposals (
    id             INTEGER PRIMARY KEY,
    lot_id         INTEGER NOT NULL REFERENCES investment_lots(id),
    sell_txn_id    INTEGER NOT NULL REFERENCES investment_txns(id),
    quantity       TEXT NOT NULL,
    cost_minor     INTEGER NOT NULL,
    proceeds_minor INTEGER NOT NULL            -- net of the sale fee, this lot's share
);
CREATE INDEX lot_disposals_sell ON lot_disposals (sell_txn_id);
