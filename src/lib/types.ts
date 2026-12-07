// Mirrors the Rust DTOs (serde output). Money.minor is a decimal string so JS never loses precision.
export interface Money { currency: string; minor: string }
export type AccountKind = 'asset' | 'liability' | 'equity' | 'income' | 'expense'
export type EntryKind = 'income' | 'expense' | 'transfer' | 'opening' | 'adjustment' | 'refund' | 'loan_payment' | 'reversal'
export type Status = 'pending' | 'cleared' | 'reconciled'

export interface Account {
  id: number; uuid: string; kind: AccountKind; subtype: string; name: string; parent_id: number | null
  currency: string | null; institution: string; masked_number: string; credit_limit: Money | null
  interest_rate: string | null; notes: string; icon: string; color: string; group_name: string
  is_system: boolean; is_archived: boolean; include_in_budget: boolean; include_in_networth: boolean
}
export interface AccountBalance {
  account_id: number; kind: AccountKind; subtype: string; currency: string
  ledger: Money; cleared: Money; reconciled: Money; owed: Money | null; include_in_networth: boolean
}
export interface AccountsOverview { accounts: Account[]; balances: AccountBalance[] }

export interface WorkspaceInfo {
  name: string; reporting_currency: string; country: string; date_format: string
  fiscal_year_start_month: number; budgeting_method: string; is_demo: boolean; path: string
}
export interface Unlocked { workspace: WorkspaceInfo; warnings: string[] }
export interface AppInfo { version: string; os: string; unlocked: boolean; autolock_minutes: number }
export interface CurrencyInfo { code: string; exponent: number }

export interface NetWorth {
  as_of: string; net_worth: Money; assets: Money; liabilities_owed: Money; available_cash: Money; missing_rates: string[]
}
export interface CategoryTotal { category_id: number; name: string; amount: Money }
export interface PeriodFlow {
  income: Money; expenses: Money; net_cash_flow: Money; savings_rate_pct: string | null
  by_category: CategoryTotal[]; missing_rates: string[]
}
export interface MonthPoint { month: string; income: Money; expenses: Money; net_worth: Money | null }
export interface EntrySummary {
  entry_id: number; date: string; kind: EntryKind; payee: string | null; memo: string; account_name: string; amount: Money
}
export interface Dashboard {
  reporting_currency: string; net_worth: NetWorth; flow: PeriodFlow; series: MonthPoint[]
  recent: EntrySummary[]; accounts: AccountBalance[]; warnings: string[]
}

export interface Cursor { date: string; entry_id: number; posting_id: number }
export interface RegisterQuery {
  account_id: number; search?: string | null; from?: string | null; to?: string | null; status?: Status | null
  category_id?: number | null; newest_first: boolean; limit?: number; after?: Cursor | null
}
export interface RegisterRow {
  entry_id: number; posting_id: number; date: string; kind: EntryKind; payee: string | null; memo: string
  reference: string; amount: Money; running_balance: Money; status: Status; counter: string; tags: string[]; voided: boolean
}
export interface RegisterPage { rows: RegisterRow[]; next: Cursor | null }

export interface PostingDetail { id: number; account_id: number; account_name: string; amount: Money; memo: string; status: Status }
export interface EntryDetail {
  id: number; date: string; posted_date: string | null; kind: EntryKind; payee: string | null; memo: string
  reference: string; exchange_rate: string | null; classification: string; tags: string[]; revision: number
  voided: boolean; reverses_entry_id: number | null; postings: PostingDetail[]
}

export interface Meta {
  date: string; posted_date?: string | null; payee?: string | null; memo?: string; reference?: string
  tags?: string[]; classification?: 'personal' | 'business'; status?: Status
}
export interface Split { category_id: number; amount: Money; memo?: string }
export interface CategorizedTx { meta: Meta; account_id: number; splits: Split[] }
export interface TransferTx { meta: Meta; from_account: number; to_account: number; amount: Money }
export interface FxTransferTx {
  meta: Meta; from_account: number; to_account: number; sent: Money; received: Money; fee?: Money | null; rate?: string | null
}
export interface LoanPaymentTx {
  meta: Meta; from_account: number; loan_account: number; principal: Money; interest: Money; fees: Money
}
export interface NewAccount {
  name: string; kind: 'asset' | 'liability'; subtype: string; currency: string; institution?: string
  masked_number?: string; credit_limit?: Money | null; interest_rate?: string | null; notes?: string
  include_in_budget?: boolean; include_in_networth?: boolean; opening_balance?: Money | null; opening_date?: string | null
}
export interface Payee { id: number; name: string; default_category_id: number | null }
export interface BackupDone { path: string; created_at: string; size_bytes: number; schema_version: number }
export interface BackupPreview {
  manifest: { format_version: number; schema_version: number; created_at: string; db_sha256: string; db_size: number }
  workspace_name: string; account_count: number; entry_count: number
}
export type FileKind = 'open_vault' | 'new_vault' | 'open_backup' | 'save_backup' | 'backup_dir' | 'open_statement'

// ------------------------------------------------------------------ Phase 2
export type Method = 'category' | 'zero_based' | 'envelope' | 'percentage' | 'fifty_thirty_twenty' | 'custom'
export interface Budget {
  id: number; name: string; method: Method; scope: 'all' | 'personal' | 'business'; period_kind: 'monthly' | 'annual' | 'custom'
  custom_start: string | null; custom_end: string | null; currency: string; rollover_mode: 'none' | 'unused' | 'all'
  start_period: string; is_archived: boolean
}
export interface NewBudget {
  name: string; method: Method; scope: string; period_kind: string; custom_start: string | null; custom_end: string | null
  currency: string; rollover_mode: string; start_period: string
}
export interface PlannerRow {
  category_id: number; name: string; kind: AccountKind; parent_id: number | null; planned: Money; actual: Money; carried_in: Money
  remaining: Money; forecast: Money; pct_used: string | null; status: 'ok' | 'warning' | 'over' | 'unbudgeted'
  prior_year_actual: Money | null; percent: string | null; bucket: string | null
}
export interface Planner {
  budget: Budget; period_key: string; from: string; to: string; rows: PlannerRow[]
  totals: { planned_income: Money; actual_income: Money; planned_expenses: Money; actual_expenses: Money }
  base_income: Money
  zero_based: { planned_income: Money; planned_expenses: Money; unallocated: Money; balanced: boolean } | null
  envelope: { budgetable_cash: Money; assigned_total: Money; unassigned: Money; overspent_envelopes: number } | null
  buckets: { bucket: string; target_pct: number; target: Money; actual: Money; actual_pct: string | null }[] | null
  unbucketed_spending: Money | null; missing_rates: string[]
}
export interface Suggestion { category_id: number; name: string; suggested: Money; current: Money }

export interface Occurrence {
  id: number; schedule_id: number; name: string; kind: 'expense' | 'income' | 'transfer'; due_date: string; amount: Money
  status: 'pending' | 'posted' | 'skipped'; payee: string; account_name: string; to_account_name: string | null
  category_name: string | null; variable: boolean; auto_post: boolean; is_subscription: boolean; snoozed_until: string | null
  entry_id: number | null; overdue: boolean; due_soon: boolean
}
export interface Schedule {
  id: number; uuid: string; name: string; kind: string; account_id: number; to_account_id: number | null; category_id: number | null
  payee: string; amount: Money; variable: boolean; frequency: string; every_n: number; custom_unit: string | null
  anchor_date: string; end_date: string | null; status: 'active' | 'paused' | 'cancelled'; auto_post: boolean
  reminder_days: number; is_subscription: boolean; classification: string; memo: string
}
export interface NewSchedule {
  name: string; kind: string; account_id: number; to_account_id: number | null; category_id: number | null; payee: string
  amount: Money; variable: boolean; frequency: string; every_n: number; custom_unit: string | null; anchor_date: string
  end_date: string | null; auto_post: boolean; reminder_days: number; is_subscription: boolean; classification: string; memo: string
}
export interface SubscriptionRow {
  schedule_id: number; name: string; payee: string; amount: Money; frequency: string; monthly: Money; annual: Money
  next_due: string | null; price_changes: { effective_date: string; amount: Money; previous: Money }[]; latest_increase_pct: string | null
}
export interface SubscriptionSummary {
  rows: SubscriptionRow[]; monthly_total: Money; annual_total: Money; renewals_next_30_days: number
  duplicates: { reason: string; schedule_ids: number[]; names: string[] }[]; missing_rates: string[]
}
export interface RecurringCandidate {
  payee: string; frequency: string; occurrences: number; typical_amount: Money; variable: boolean; last_date: string
  next_due: string; account_id: number; category_id: number
}

export interface Goal {
  id: number; name: string; target: Money; deadline: string | null; priority: number; status: string
  monthly_contribution: Money; notes: string
}
export interface GoalProgress {
  goal: Goal; allocated: Money; allocations: { account_id: number; account_name: string; amount: Money }[]
  percent_funded: string; remaining: Money; funded: boolean; months_left: number | null; overdue: boolean
  required_monthly: Money | null; estimated_completion: string | null; on_track: boolean | null
  shortfall_monthly: Money | null; over_allocated_accounts: string[]; missing_rates: string[]
}
export interface GoalEvent { date: string; account_id: number | null; delta: Money; note: string }
export interface Projection { points: { month: number; balance: Money }[]; months_to_target: number | null }

export interface Reconciliation {
  id: number; account_id: number; account_name: string; liability: boolean; statement_date: string; opening: Money; closing: Money
  status: 'in_progress' | 'completed' | 'reopened'; adjustment_entry_id: number | null; note: string; created_at: string
  completed_at: string | null; reopened_at: string | null; reopen_reason: string | null
}
export interface ReconCandidate {
  posting_id: number; entry_id: number; date: string; payee: string | null; memo: string; amount: Money; status: Status; selected: boolean
}
export interface ReconView {
  reconciliation: Reconciliation; candidates: ReconCandidate[]
  summary: {
    statement_closing: Money; calculated_balance: Money; difference: Money; reconciled_balance: Money; opening_matches: boolean
    outstanding_deposits: Money; outstanding_payments: Money; selected_count: number
  }
}
export interface ReconStatus {
  account_id: number; account_name: string; last_statement_date: string | null; unreconciled_count: number; needs_attention: boolean
}

export interface ReportFilters {
  accounts: number[]; categories: number[]; payees: number[]; tags: string[]; classification: 'personal' | 'business' | null; status: Status | null
}
export interface ReportRequest {
  kind: string; from: string; to: string; filters: ReportFilters; budget_id: number | null; period_key: string | null
}
export type Cell = { t: 'text'; v: string } | { t: 'money'; v: Money } | { t: 'pct'; v: string } | { t: 'int'; v: number } | { t: 'empty' }
export interface Drill { category_id: number | null; payee_id: number | null; month: string | null }
export interface Report {
  meta: {
    kind: string; title: string; from: string; to: string; reporting_currency: string; valuation_date: string; basis: string
    filters: ReportFilters; generated_at: string; missing_data: string[]; budget: string | null
  }
  columns: { key: string; label: string; numeric: boolean }[]
  rows: { cells: Cell[]; drill: Drill | null; emphasis: boolean }[]
}
export interface DrillRow { entry_id: number; date: string; payee: string | null; memo: string; account: string; category: string; amount: Money }
export interface SavedReport { id: number; name: string; request: ReportRequest }
export type FileKindExt = FileKind | 'save_report_csv' | 'save_report_html' | 'save_report_xlsx' | 'save_invoice_html' | 'save_accountant_xlsx' | 'save_ledger_csv'

// ------------------------------------------------------------------ Phase 3
export type DateFormat = 'ymd' | 'mdy' | 'dmy'
export type AmountStyle = 'dot' | 'comma' | 'auto'
export type AmountCols =
  | { mode: 'signed'; col: number }
  | { mode: 'debit_credit'; debit_col: number; credit_col: number }
  | { mode: 'directed'; amount_col: number; direction_col: number; debit_values: string[]; credit_values: string[] }
export interface CsvMapping {
  has_header: boolean; delimiter: string | null; skip_rows: number; date_col: number; date_format: DateFormat
  amount: AmountCols; amount_style: AmountStyle; invert_sign: boolean; payee_col: number | null; memo_cols: number[]
  id_col: number | null; check_col: number | null; currency_col: number | null; category_col: number | null
}
export interface CsvPreview { delimiter: string; headers: string[]; sample: string[][]; total_rows: number; suggested: CsvMapping }
export interface RowError { row_no: number; message: string }
export interface StatementSummary {
  index: number; format: string; account_ref: string; bank_id: string; account_type: string; currency: string | null
  transactions: number; errors: RowError[]; error_count: number; warnings: string[]; ledger_balance: Money | null
  balance_date: string | null; first_date: string | null; last_date: string | null
  sample: { date: string; amount: Money; payee: string }[]
}
export interface InspectResult { file_name: string; format: 'csv' | 'ofx' | 'qfx' | 'qif'; size_bytes: number; csv: CsvPreview | null; statements: StatementSummary[] }
export interface TextOptions { delimiter?: string | null; date_format?: DateFormat | null; amount_style?: AmountStyle | null; currency?: string | null }
export interface StageRequest {
  path: string; account_id: number; statement_index: number | null; csv_mapping: CsvMapping | null
  date_format: DateFormat | null; amount_style: AmountStyle | null
}
export interface StageOut { batch_id: number; same_file_committed_at: string | null; parse_error_count: number }
export type Decision = 'import' | 'skip' | 'match' | 'transfer'
export type RowStatus = 'new' | 'duplicate' | 'possible_duplicate' | 'transfer_candidate' | 'conflict' | 'wrong_currency'
export interface ImportCounts {
  total: number; new: number; duplicate: number; possible_duplicate: number; transfer_candidate: number; conflict: number
  wrong_currency: number; will_import: number; will_skip: number; will_match: number; will_transfer: number
}
export interface BatchInfo {
  id: number; uuid: string; source_format: string; file_name: string; account_id: number; account_name: string; currency: string
  status: 'staged' | 'committed' | 'rolled_back' | 'discarded'; created_at: string; committed_at: string | null
  rolled_back_at: string | null; rollback_reason: string; statement_balance: Money | null; statement_balance_date: string | null
  parse_errors: RowError[]; warnings: string[]; counts: ImportCounts
}
export interface ImportRow {
  id: number; row_no: number; date: string; amount: Money; payee: string; memo: string; external_id: string | null
  check_number: string; status: RowStatus; status_detail: string; decision: Decision; final_payee: string
  category_id: number | null; category_name: string | null; transfer_account_id: number | null; transfer_account_name: string | null
  tags: string[]; classification: string; split_count: number; rule_id: number | null; rule_name: string | null
  matched: { entry_id: number; date: string; payee: string | null; memo: string; kind: string } | null; entry_id: number | null
}
export interface RowFields { payee: string; category_id: number | null; transfer_account_id: number | null; tags: string[]; classification: 'personal' | 'business' }
export interface CommitResult { imported: number; matched: number; transferred: number; skipped: number; unresolved_transfer_candidates: number }
export interface RollbackResult { voided: number; unlinked: number; restored: number }
export interface ImportProfile { id: number; name: string; mapping: CsvMapping }
export type RuleField = 'payee' | 'memo' | 'amount' | 'direction' | 'account'
export type RuleOp = 'contains' | 'equals' | 'starts_with' | 'ends_with' | 'regex' | 'gt' | 'gte' | 'lt' | 'lte' | 'is'
export interface RuleCondition { field: RuleField; op: RuleOp; value: string }
export interface RuleActions { set_category: number | null; set_payee: string | null; add_tags: string[]; set_classification: 'personal' | 'business' | null; transfer_account: number | null }
export interface RuleInput { name: string; priority: number; enabled: boolean; conditions: RuleCondition[]; actions: RuleActions }
export interface Rule extends RuleInput { id: number }
export interface RuleApplied { category: number | null; payee: string | null; tags: string[]; classification: string | null; transfer_account: number | null; rule_ids: number[] }

// ------------------------------------------------------------------ Phase 4: loans and debt
export interface LoanTerms {
  account_id: number; original_principal: Money; annual_rate: string; term_months: number; scheduled_payment: Money | null
  first_payment_date: string; extra_monthly: Money
}
export interface ScheduleRow { n: number; date: string; payment: Money; interest: Money; principal: Money; extra: Money; balance: Money }
export interface Amortization {
  rows: ScheduleRow[]; regular_payment: Money; total_interest: Money; total_paid: Money; months: number
  payoff_date: string | null; never_paid_off: boolean
}
export interface LoanProjection {
  terms: LoanTerms; owed: Money; regular_payment: Money; next_payment_date: string; baseline: Amortization
  with_extra: Amortization | null; interest_saved: Money | null; months_saved: number | null
}
export interface QuoteRequest {
  principal: Money; annual_rate: string; term_months: number; payment: Money | null; extra_monthly: Money | null; first_payment_date: string
}
export interface PaymentSplit { payment: Money; interest: Money; principal: Money }
export interface DebtInput { name: string; account_id: number | null; balance: Money; annual_rate: string; min_payment: Money }
export type DebtStrategy = { kind: 'avalanche' } | { kind: 'snowball' } | { kind: 'custom'; order: number[] }
export interface PlanRequest { debts: DebtInput[]; monthly_budget: Money; strategy: DebtStrategy; start_date: string }
export interface PlanResult {
  strategy: string; months: number; debt_free_date: string | null; total_interest: Money; total_paid: Money
  payoffs: { name: string; month: number; date: string; interest_paid: Money }[]
  timeline: { month: number; date: string; paid: Money; interest: Money; balance_after: Money }[]; never: boolean
}
export interface PlanComparison { chosen: PlanResult; avalanche: PlanResult; snowball: PlanResult; minimum_only: PlanResult }
export interface DebtRow { account_id: number; name: string; subtype: string; owed: Money; annual_rate: string | null; min_payment: Money | null; has_terms: boolean }

// ------------------------------------------------------------------ Phase 4: valuations and net worth history
export interface Valuation { id: number; account_id: number; date: string; value: Money; delta: Money; note: string; entry_id: number | null; voided: boolean }
export interface AssetRow { account_id: number; name: string; subtype: string; balance: Money; last_valuation_date: string | null; last_value: Money | null }
export interface NwPoint { month: string; assets: Money; liabilities_owed: Money; net_worth: Money; groups: Money[] }
export interface NetWorthHistory { groups: string[]; points: NwPoint[]; missing_rates: string[] }

// ------------------------------------------------------------------ Phase 4: forecast
export type ForecastBaseline = { kind: 'none' } | { kind: 'average'; lookback_months: number } | { kind: 'fixed'; monthly: Money }
export interface OneOff { date: string; label: string; amount: Money }
export interface ForecastRequest {
  today: string; horizon_days: number; currency: string; accounts: number[]; baseline: ForecastBaseline
  minimum_balance: Money | null; one_offs: OneOff[]; include_loans: boolean
}
export interface ForecastEvent { date: string; label: string; amount: Money; source: 'recorded' | 'overdue' | 'schedule' | 'loan' | 'one_off'; estimated: boolean }
export interface ForecastMark { date: string; balance: Money }
export interface Forecast {
  currency: string; start_date: string; end_date: string; accounts: number[]; starting_balance: Money; ending_balance: Money
  total_in: Money; total_out: Money; baseline_total: Money; baseline_monthly: Money
  days: { date: string; balance: Money }[]; events: ForecastEvent[]
  months: { month: string; inflow: Money; outflow: Money; ending_balance: Money }[]
  lowest: ForecastMark; first_below_minimum: ForecastMark | null; warnings: string[]; assumptions: string[]
}

// ------------------------------------------------------------------ Phase 4: investments
export type SecurityKind = 'stock' | 'etf' | 'fund' | 'bond' | 'crypto' | 'other'
export interface Security { id: number; symbol: string; name: string; currency: string; kind: SecurityKind }
export interface PricePoint { date: string; price: string }
export interface TradeRequest { brokerage_account_id: number; security_id: number; date: string; quantity: string; price: string; fee: Money | null; note: string }
export interface TradeResult { txn_id: number; entry_id: number; gross: Money; cash: Money; realized_gain: Money | null }
export interface Position {
  holding_id: number; brokerage_account_id: number; brokerage_name: string; holding_account_id: number; security_id: number
  symbol: string; name: string; kind: string; currency: string; quantity: string; cost_basis: Money; price: string | null
  price_date: string | null; market_value: Money | null; unrealized: Money | null; unrealized_pct: string | null
  book_value: Money; needs_refresh: boolean; realized: Money; closed: boolean
}
export interface Portfolio {
  as_of: string; positions: Position[]
  totals: { currency: string; cost_basis: Money; market_value: Money; unrealized: Money; realized: Money; unpriced: number }[]
  allocation: { kind: string; currency: string; value: Money; pct: string }[]
  realized_by_year: { year: string; realized: Money }[]
}
export interface Trade {
  id: number; holding_id: number; symbol: string; brokerage_name: string; kind: 'buy' | 'sell'; date: string; quantity: string
  price: string; fee: Money; gross: Money; entry_id: number; note: string; voided: boolean; realized_gain: Money | null
}
export interface MarkResult { symbol: string; holding_account_id: number; from: Money; to: Money }

// ------------------------------------------------------------------ Phase 4: retirement
export interface RetirementScenario {
  current_age: number; retirement_age: number; plan_to_age: number; current_savings: Money; annual_contribution: Money
  contribution_growth_pct: string; return_before_pct: string; return_after_pct: string; inflation_pct: string
  spending_today: Money; other_income_today: Money; other_income_start_age: number
}
export interface RetirementRow {
  age: number; retired: boolean; start_balance: Money; contribution: Money; need: Money; withdrawal: Money; growth: Money
  end_balance: Money; end_balance_real: Money
}
export interface RetirementProjection {
  rows: RetirementRow[]; balance_at_retirement: Money; balance_at_retirement_real: Money; depleted_age: number | null
  final_balance: Money; final_balance_real: Money; first_year_need: Money; success: boolean
}
export interface RetirementAnalysis {
  projection: RetirementProjection; sustainable_spending_today: Money; additional_annual_contribution_needed: Money | null
  sensitivity: { label: string; return_delta: string; depleted_age: number | null; final_balance_real: Money; success: boolean }[]
}
export interface SavedRetirement { id: number; name: string; scenario: RetirementScenario }

// ------------------------------------------------------------------ Phase 5: business
export interface BusinessProfile {
  legal_name: string; address: string; tax_id: string; email: string; phone: string; invoice_prefix: string
  invoice_next_number: number; default_terms_days: number; payment_instructions: string; footer_note: string
}
export interface Client {
  id: number; name: string; email: string; phone: string; address: string; tax_id: string; currency: string | null
  terms_days: number | null; notes: string; archived: boolean
}
export type ClientInput = Omit<Client, 'id' | 'archived'>
export interface TaxRate { id: number; name: string; rate: string; archived: boolean }
export interface InvoiceLineInput {
  description: string; quantity: string; unit_price: Money; tax_rate: string | null; tax_name: string | null; category_id: number | null
}
export interface DraftInput { client_id: number; currency: string; issue_date: string; due_date: string | null; notes: string; lines: InvoiceLineInput[] }
export interface TaxLine { name: string; rate: string; taxable: Money; tax: Money }
export interface InvoiceTotals { nets: Money[]; subtotal: Money; tax_lines: TaxLine[]; tax: Money; total: Money }
export type InvoiceStatus = 'draft' | 'unpaid' | 'partial' | 'paid' | 'void'
export interface InvoiceRow {
  id: number; number: string | null; status: InvoiceStatus; overdue: boolean; days_overdue: number; client_id: number; client_name: string
  currency: string; issue_date: string; due_date: string; total: Money; paid: Money; balance: Money
}
export interface InvoicePayment {
  id: number; date: string; amount: Money; fee: Money; account_id: number; account_name: string; entry_id: number; note: string; voided: boolean
}
export interface InvoiceDetail {
  id: number; number: string | null; status: InvoiceStatus; overdue: boolean; days_overdue: number; client_id: number; client_name: string
  currency: string; issue_date: string; due_date: string; notes: string
  lines: { position: number; description: string; quantity: string; unit_price: Money; tax_rate: string | null; tax_name: string; category_id: number | null; category_name: string | null; net: Money }[]
  tax_lines: TaxLine[]; subtotal: Money; tax: Money; total: Money; paid: Money; balance: Money; payments: InvoicePayment[]
  entry_id: number | null; void_reason: string
}
export interface InvoicePaymentInput { invoice_id: number; date: string; amount: Money; account_id: number; fee: Money | null; note: string }
export interface InvoiceFilter { status?: string | null; client_id?: number | null; from?: string | null; to?: string | null }
export interface PnlLine { category_id: number; name: string; tax_label: string | null; months: Money[]; total: Money }
export interface Pnl {
  from: string; to: string; currency: string; months: string[]; income: PnlLine[]; expenses: PnlLine[]
  income_by_month: Money[]; expenses_by_month: Money[]; net_by_month: Money[]; income_total: Money; expenses_total: Money; net_total: Money
  missing_rates: string[]; basis: string; generated_at: string
}
export interface AgingRow { client_id: number; client_name: string; currency: string; current: Money; d1_30: Money; d31_60: Money; d61_90: Money; d90_plus: Money; total: Money; invoices: number }
export interface Aging { as_of: string; rows: AgingRow[]; totals: AgingRow[] }
export interface SalesTaxSummary {
  from: string; to: string; payable: Money[]
  rows: { currency: string; name: string; rate: string; taxable: Money; tax: Money; invoices: number }[]
}
export interface TaxGroup { label: string; categories: [string, Money][]; total: Money }
export interface TaxSummary {
  from: string; to: string; currency: string; income: TaxGroup[]; expenses: TaxGroup[]; unlabeled: [number, string, string, Money][]
  income_total: Money; expenses_total: Money; net: Money; missing_rates: string[]; basis: string
}
export interface TaxLabelRow { category_id: number; name: string; kind: string; label: string | null }
export interface FiscalYear { from: string; to: string; label: string }
export interface BusinessOverview {
  fiscal_year: FiscalYear; currency: string; ytd_income: Money; ytd_expenses: Money; ytd_profit: Money
  month_income: Money; month_expenses: Money; month_profit: Money; receivable: Money[]; overdue: Money[]
  overdue_count: number; open_count: number; draft_count: number; sales_tax_payable: Money[]
  top_clients: { client_id: number; name: string; invoiced: Money }[]; missing_rates: string[]
}
