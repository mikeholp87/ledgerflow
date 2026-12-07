# Financial engine

## Conventions
- **Amounts:** `Money { currency, minor: i64 }`. Exponent from the currency table (0: JPY/KRW/VND/CLP/ISK; 3: KWD/BHD/OMR/JOD/TND; else 2). Wire format `{"currency":"USD","minor":"12345"}` (string, so JS keeps precision).
- **Decimals:** rates/quantities use `rust_decimal`, stored as TEXT. Overflow → error. `parse` rejects extra fractional digits instead of rounding.
- **Rounding:** `RoundingPolicy::{HalfEven, HalfAwayFromZero, TowardZero}`, always named at the call site. Valuation uses HalfEven.
- **Debit/credit:** posting amount is signed: **debit +, credit −**. Asset balance = Σ postings (positive = held). Liability balance is normally negative; the API also returns `owed = −ledger` (positive) and the UI labels it "owed". Nothing is silently inverted.
- **Balance rule:** for every journal entry and every currency, Σ amount = 0 (enforced before insert; `verify_balanced` re-checks the whole ledger).

## Transaction shapes
| Kind | Postings |
|---|---|
| income | debit account; credit income category(ies) |
| expense | credit account; debit expense category(ies) (split = several category lines) |
| refund | debit account; credit expense category (reduces spending, not income) |
| transfer | credit from; debit to. Card payment = transfer asset→liability |
| loan payment | credit cash by total; debit liability by **principal**; debit "Interest and fees" by interest and by fees |
| FX transfer | A: credit source `sent`, debit Trading(A); credit Trading(B) `received`, debit dest; per-currency each leg balances. Fee: extra credit on the paying account + debit "Interest and fees" (once). Entry stores effective rate `received/sent` (10 dp) or the quoted rate |
| opening | account vs **Opening Balances** equity (liability entered as amount owed) |
| adjustment | account vs **Balance Adjustments** equity |
| reversal | exact negation of a voided entry |

## Edits, voids, protection
Edit: snapshot (JSON) of the old state → `transaction_revisions` (append-only, triggers) → replace postings → `revision+1`. Void: snapshot, insert reversal entry, link both ways; original stays visible. Reconciled/voided/reversal entries cannot be edited or voided; the error explains why. Merging categories/payees snapshots each affected entry and archives (never deletes) the source.

## Metric definitions (dashboard)
- **Net worth** = Σ assets − Σ liabilities owed, over accounts with `include_in_networth`, as of the end date, valued with the rate in effect on that date. Archived accounts still count.
- **Available cash** = asset accounts of subtype checking, savings, cash, e_wallet, wise, paypal.
- **Income / expenses** = postings on income / expense accounts dated in range (credit-normal income flipped to positive). Transfers, card payments, loan principal and opening balances never touch these accounts. Refunds reduce expenses. Voided pairs net to zero.
- **Net cash flow** = income − expenses. **Savings rate** = net / income × 100 (1 dp); none if income is 0.
- **Valuation:** rate = latest stored on/before the date, direct pair else inverse (1/rate). No triangulation. Flow figures use the rate at the period end (not per-transaction) — a documented simplification. Missing rate → that balance/flow is **excluded and listed** in `missing_rates`; the UI warns. Never 0, never 1:1.
- **Monthly series** = baseline balances before the window + one grouped scan; net worth per month-end uses that month-end's rates.
- Investments and manual asset valuations are not modelled yet (Phase 4); brokerage-type accounts are ordinary asset accounts with ledger balances.

## Known limits
No realized/unrealized FX gain reporting; no per-transaction historical valuation of flows; no budgets/recurring/reconciliation workflow yet (reconciled status is protected but only settable by the future reconciliation feature).

---

# Phase 2 additions

## Budgets (`ledger::budget`)
Budgets are **planning records** (tables `budgets`, `budget_allocations`, `category_buckets`). They never create ledger rows, and switching a budget's method only re-interprets the same stored amounts (tested: ledger snapshot unchanged across all six methods).
- **Periods:** monthly (`YYYY-MM`), annual (`YYYY`, calendar year) or custom (one fixed date range). Scope filters actuals by entry classification: `all`, `personal`, `business`.
- **Actuals:** expense = debit − credit on the category; income = −(debit − credit). Valued in the budget currency at the period's end rate (month-end rate for rollover history); missing rate → excluded and listed in `missing_rates`.
- **Rollover (monthly):** `none` · `unused` (carry only positive leftovers) · `all` (carry overspending too). `available = carried_in + planned − actual`. Carry is computed month by month from `start_period`.
- **Envelope:** envelopes always carry everything; overspending stays a **negative** envelope until covered. `unassigned = budgetable cash − Σ envelope balances`, budgetable cash = on-budget cash-like asset accounts (checking, savings, cash, e-wallet, Wise, PayPal) minus on-budget credit-card debt. Card spending drains its envelope immediately; the card payment is a transfer and changes nothing. **An allocation that would make `unassigned < 0` is rejected and rolled back** (property-tested: unassigned never negative after accepted changes, rejected ones leave the plan untouched).
- **Zero-based:** `unallocated = planned income − planned spending`; balanced only at exactly 0.
- **Percentage:** `planned = percent × base income`; base = planned income if set, else actual income.
- **50/30/20:** categories mapped to needs/wants; savings actual = base income − needs − wants − unbucketed spending; targets 50/30/20 of base income.
- **Row status:** `over` (remaining < 0), `warning` (≥ 85.0% used), `unbudgeted` (spent with nothing planned), else `ok`. **Forecast** = actual × days in period ÷ days elapsed for the current period (never below actual); past periods forecast = actual. Prior-year actuals shown for monthly/annual budgets.
- **Suggestions:** average of the previous N months per expense category, rounded to whole currency units; never auto-applied.

## Recurring schedules (`ledger::recurring`)
- A schedule plans; each due date becomes a **pending occurrence = draft**. Nothing is "paid" until `confirm` posts a real transaction (atomically with marking the occurrence posted). `auto_post` exists only for schedules the user explicitly approved and never for variable-amount ones. The app never initiates payments.
- **Idempotency:** key `"<schedule uuid>:<due date>"` is UNIQUE (+ UNIQUE(schedule, due)); regeneration is safe at any time; posted entries carry the key in `reference`.
- **Month-end policy:** month-based cadences keep the anchor's day and clamp (Jan 31 → Feb 28/29 → Mar 31 → Apr 30); computed from the anchor so there is no drift; Feb 29 yearly → Feb 28 in non-leap years.
- **Dates have no time zone:** a due date is a calendar date; "today" is the UI's local date. Missed items stay pending (overdue); generation looks back at most 60 days.
- Price changes apply from their effective date; earlier drafts keep their old price. Subscription cost normalisation: per-year count = 365/N days or 12/N months; monthly = amount × per-year ÷ 12 (half-even). Duplicate hint = same normalised payee (or name).
- **Detection:** payees paid ≥3 times with all gaps inside weekly/bi-weekly/monthly/quarterly/annual tolerances and no existing schedule → suggestion only. "Varies" = spread > 10% of the median (integer arithmetic).

## Savings goals (`ledger::goals`)
Allocations are **earmarks inside an account** (no ledger movement). Σ earmarks on an account ≤ its balance (enforced on write; later spending that breaks it is flagged `over_allocated_accounts`). Progress converts earmarks to the goal currency at today's rate (missing → flagged). `months_left = ceil(days ÷ 30.4375)`; `required_monthly = ceil(remaining ÷ months_left)`; `estimated completion = today + ceil(remaining ÷ planned monthly)`; shortfall only when a plan exists. Projections compound monthly at an optional yearly rate with half-even rounding each month — illustrations, not predictions.

## Reconciliation (`ledger::reconcile`)
Start (account, statement date, opening, closing as the user sees them; liabilities = amount owed, flipped internally) → select postings dated ≤ the statement date → `difference = closing − (reconciled balance + selected)`. **Completion needs difference = 0**, or a **documented adjustment**: a normal, visible adjustment entry (kind `adjustment`, memo includes the note) dated the statement date. Completion marks postings `reconciled` (protected by triggers/service checks) and verifies the post-condition *reconciled balance == statement balance* inside the transaction. Statement dates must increase; one open session per account. **Reopen** is limited to the latest completed reconciliation, requires a reason, returns postings to `cleared`, and writes an audit event.

## Reports (`ledger::reports`)
Eight reports: income & expenses, spending by category, spending by payee, monthly spending, cash flow, account balances, net worth by month, budget vs actual. Filters: date range, accounts, categories, payees, tags, business/personal, status. Every report returns metadata (range, reporting currency, valuation date, basis "transactions as dated, not a statutory statement", filters, generated-at, known gaps) and is deterministic apart from the timestamp (tested). Totals are tested equal to the dashboard/ledger figures; drill-down rows sum to their report row. Valuation: period-end rate for aggregate reports, month-end rate for month-by-month reports. Exports: CSV (metadata block, text cells neutralised against spreadsheet formula injection, numbers untouched) and self-contained HTML (all text escaped, CSP `default-src 'none'`). XLSX (text always written as strings, never formulas; money as a number only when it survives a double exactly, otherwise as text). **PDF is not implemented** (print the report view).

# Phase 3 additions: imports
- **Sign convention:** a statement line's amount is signed from the target account's point of view (positive = balance increases). It is posted as the account side of the entry; the category side is the opposite. Money out → expense (or transfer), money in → income, or a **refund** when it lands in an expense category. Never income/expense for transfers.
- **Exactness:** statement amounts are parsed exactly; more decimals than the currency allows is a rejected line, never a rounded one. Ambiguous separators (`1,234`) are rejected unless the format is chosen.
- **Currency:** an import targets one account; the statement/line currency must equal the account's. Lines in other currencies are held (status `wrong_currency`), never converted.
- **De-duplication tiers (in order):** (1) institution id already linked to the account → duplicate (same amount and date) or conflict (different); (2) for id-less lines, identical fingerprint (account, date, amount, normalised payee+memo) compared **with multiplicity** (two identical lines in a file are two transactions; a re-import matches both); (3) existing entry on the account with the same amount within ±3 days and not already linked → `possible_duplicate`, default *link* (marks it cleared; changes no amount); (4) uncategorised entry of the exact opposite amount in another real account of the same currency within ±3 days → `transfer_candidate`, default import-as-new, optionally *convert to transfer* in place (a revision is saved).
- **Commit** is a single transaction; rows are re-validated (ids, matched entries) and any stale state aborts everything.
- **Rollback** voids created entries with reversals, restores matched postings' status and converted transfers' prior content, deactivates links; refused for reconciled, edited-since, or depended-on entries; audited.
- **Rules:** conditions ANDed; priority ascending; first rule sets each field; a rule that sets a category must match the line's direction (expense for money out, income for money in) or is ignored with a note.

# Phase 4 additions
- **Loans:** monthly interest = round_half_even(balance × APR / 1200); level payment = P·r / (1 − (1+r)^−n) rounded half-even; the computed payment is trued up in the final term month (an explicit lender payment is not, it simply runs until the balance clears). A payment that does not cover the first month's interest is rejected. Projections start from the balance owed *now* (derived from postings), so real payments shorten the schedule. Zero-rate loans are level principal.
- **Debt planner:** each month interest accrues on every balance, minimums are paid (capped at balance and budget), and the rest of the budget goes to the target by strategy (avalanche: highest rate; snowball: smallest balance; re-evaluated monthly). Freed minimums roll into the pool automatically because the budget is a fixed total. Total paid always equals starting balances plus interest, to the cent (tested). Capped at 100 years; a plan that cannot clear is reported as "never", not looped.
- **Valuations:** value − balance at the date = delta, posted Dr/Cr the asset vs "Valuation Adjustments" (equity). Not income or expense. Date-ordered; only the latest voidable.
- **Net-worth history:** one pass over postings grouped by month/account, valued at each month-end's rate; equals the independent `net_worth(as_of)` for every month (tested); accounts lacking a rate are left out and listed.
- **Forecast:** start = ledger balance of selected cash accounts today; add future-dated entries, overdue bills (day 1), schedule occurrences not already posted/skipped (latest price change applies), saved loan payments (unless a scheduled transfer already pays that loan), one-offs; baseline spending is a per-day rate num/den applied as cumulative floors, so any horizon's total is exact. Income that is not scheduled is not assumed; card spending enters via scheduled card payments.
- **Investments:** buy: Dr holding (qty×price rounded half-even + fee) / Cr cash; sell: Dr cash (net of fee), Dr fee expense, Cr holding for the *carrying value* of the shares sold (full carrying value when selling everything), the remainder to Valuation Adjustments. FIFO lots: cost portion of a partly sold lot = round(cost_remaining × q/qty_remaining), a fully consumed lot takes its exact remaining cost; net proceeds split by quantity with the last piece taking the remainder. Cost is conserved: held + matched = bought (property tested). Market value = qty × latest price on/before the date, half-even.
- **Retirement:** annual steps; contributions at year end (growing by their own rate); retirement-year need = inflation-indexed spending − inflation-indexed other income (never negative), withdrawn at the start of the year, remainder grows. "Money lasts through age N" funds ages retirement..=N. Solvers binary-search the same projection; the answers are exact to one minor unit.

# Phase 5 additions: business
- **Invoice totals:** line net = round_half_even(quantity × unit price in minor units); taxable amounts are summed per rate and the tax is round_half_even(taxable × rate / 100) per rate group; total = subtotal + tax and must be positive. Negative lines act as discounts. Totals are stored with the lines.
- **Issue:** one balanced entry (business): receivable + total, income categories − their net lines, sales tax payable − tax. Income is therefore recognised at issue. **Payment:** receiving account + (amount − fee), fee expense + fee, receivable − amount; the paid amount can never exceed the balance; payments must be in the invoice currency.
- **Void:** reversal entries (never deletes) that keep the original's classification; an invoice with live payments can't be voided; numbers are never reused.
- **Business P&L:** postings in income/expense accounts of entries classified *business*, grouped by month; income natural sign = −sum, expense = +sum; foreign amounts valued at each month-end's rate (capped at the period end), missing rates listed and excluded.
- **Aging:** open invoices' balances bucketed by days past due (not yet due, 1–30, 31–60, 61–90, 90+), per currency; ties to the receivable account balance.
- **Sales tax:** tax charged on issued, non-void invoices in the period by rate; "owed" is the ledger balance of the sales-tax account (remittances are ordinary transfers into it).
- **Fiscal year:** from the workspace start month; label is the year or "FY a–b".
