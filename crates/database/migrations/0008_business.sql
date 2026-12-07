-- LedgerFlow schema v8: business profile, clients, tax rates and invoices.
-- Drafts are documents only. Issuing an invoice posts one ledger entry (receivable,
-- income, sales tax); payments post another. Issued invoice figures are immutable.
CREATE TABLE business_profile (
    id                   INTEGER PRIMARY KEY CHECK (id = 1),
    legal_name           TEXT NOT NULL DEFAULT '',
    address              TEXT NOT NULL DEFAULT '',
    tax_id               TEXT NOT NULL DEFAULT '',
    email                TEXT NOT NULL DEFAULT '',
    phone                TEXT NOT NULL DEFAULT '',
    invoice_prefix       TEXT NOT NULL DEFAULT 'INV-',
    invoice_next_number  INTEGER NOT NULL DEFAULT 1 CHECK (invoice_next_number >= 1),
    default_terms_days   INTEGER NOT NULL DEFAULT 30 CHECK (default_terms_days BETWEEN 0 AND 365),
    payment_instructions TEXT NOT NULL DEFAULT '',
    footer_note          TEXT NOT NULL DEFAULT '',
    updated_at           TEXT NOT NULL DEFAULT ''
);
INSERT INTO business_profile (id) VALUES (1);

CREATE TABLE clients (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 120),
    email      TEXT NOT NULL DEFAULT '',
    phone      TEXT NOT NULL DEFAULT '',
    address    TEXT NOT NULL DEFAULT '',
    tax_id     TEXT NOT NULL DEFAULT '',
    currency   TEXT REFERENCES currencies(code),
    terms_days INTEGER CHECK (terms_days IS NULL OR terms_days BETWEEN 0 AND 365),
    notes      TEXT NOT NULL DEFAULT '',
    archived   INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    created_at TEXT NOT NULL
);

CREATE TABLE tax_rates (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 60),
    rate     TEXT NOT NULL,             -- percent as a decimal string, 0..100
    archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1))
);

CREATE TABLE invoices (
    id            INTEGER PRIMARY KEY,
    uuid          TEXT NOT NULL UNIQUE,
    client_id     INTEGER NOT NULL REFERENCES clients(id),
    number        TEXT UNIQUE,                       -- assigned when issued, never reused
    status        TEXT NOT NULL CHECK (status IN ('draft','issued','void')),
    currency      TEXT NOT NULL REFERENCES currencies(code),
    issue_date    TEXT NOT NULL CHECK (issue_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    due_date      TEXT NOT NULL CHECK (due_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    notes         TEXT NOT NULL DEFAULT '',
    subtotal_minor INTEGER NOT NULL DEFAULT 0,
    tax_minor     INTEGER NOT NULL DEFAULT 0,
    total_minor   INTEGER NOT NULL DEFAULT 0,
    entry_id      INTEGER REFERENCES journal_entries(id),
    created_at    TEXT NOT NULL,
    issued_at     TEXT,
    voided_at     TEXT,
    void_reason   TEXT NOT NULL DEFAULT '',
    CHECK ((status = 'draft') = (number IS NULL)),
    CHECK ((status = 'draft') = (entry_id IS NULL) OR status = 'void')
);
CREATE INDEX invoices_client ON invoices (client_id, status);
CREATE INDEX invoices_due ON invoices (status, due_date);

CREATE TABLE invoice_lines (
    id               INTEGER PRIMARY KEY,
    invoice_id       INTEGER NOT NULL REFERENCES invoices(id),
    position         INTEGER NOT NULL,
    description      TEXT NOT NULL CHECK (length(description) BETWEEN 1 AND 500),
    quantity         TEXT NOT NULL,
    unit_price_minor INTEGER NOT NULL,
    tax_rate         TEXT,                           -- percent, NULL = no tax
    tax_name         TEXT NOT NULL DEFAULT '',
    category_id      INTEGER REFERENCES accounts(id),
    net_minor        INTEGER NOT NULL                -- quantity x unit price, rounded half-even
);
CREATE INDEX invoice_lines_invoice ON invoice_lines (invoice_id, position);

CREATE TABLE invoice_payments (
    id          INTEGER PRIMARY KEY,
    invoice_id  INTEGER NOT NULL REFERENCES invoices(id),
    pay_date    TEXT NOT NULL CHECK (pay_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    amount_minor INTEGER NOT NULL CHECK (amount_minor > 0),   -- applied to the invoice
    fee_minor   INTEGER NOT NULL DEFAULT 0 CHECK (fee_minor >= 0),
    account_id  INTEGER NOT NULL REFERENCES accounts(id),
    entry_id    INTEGER NOT NULL REFERENCES journal_entries(id),
    note        TEXT NOT NULL DEFAULT '',
    voided      INTEGER NOT NULL DEFAULT 0 CHECK (voided IN (0, 1)),
    created_at  TEXT NOT NULL
);
CREATE INDEX invoice_payments_invoice ON invoice_payments (invoice_id, voided);
