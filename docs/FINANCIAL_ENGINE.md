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
