-- LedgerFlow schema v4: loan terms. Planning data only: the schedule is derived
-- and never writes ledger rows; actual payments are ordinary loan-payment entries.
CREATE TABLE loan_terms (
    account_id               INTEGER PRIMARY KEY REFERENCES accounts(id),
    original_principal_minor INTEGER NOT NULL CHECK (original_principal_minor > 0),
    annual_rate              TEXT NOT NULL,           -- percent as a decimal string, e.g. "6.25"
    term_months              INTEGER NOT NULL CHECK (term_months BETWEEN 1 AND 600),
    scheduled_payment_minor  INTEGER CHECK (scheduled_payment_minor IS NULL OR scheduled_payment_minor > 0),
    first_payment_date       TEXT NOT NULL CHECK (first_payment_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    extra_monthly_minor      INTEGER NOT NULL DEFAULT 0 CHECK (extra_monthly_minor >= 0),
    updated_at               TEXT NOT NULL
);
