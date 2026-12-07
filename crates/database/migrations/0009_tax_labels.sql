-- LedgerFlow schema v9: user-defined tax labels on categories (an organising aid for the
-- accountant or tax return; the app does not decide what is deductible).
CREATE TABLE category_tax_labels (
    category_id INTEGER PRIMARY KEY REFERENCES accounts(id),
    label       TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 80)
);
