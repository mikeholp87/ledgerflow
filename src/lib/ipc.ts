import { invoke } from '@tauri-apps/api/core'
import type * as T from './types'

export class IpcError extends Error {
  constructor(public code: string, message: string) {
    super(message)
    this.name = 'IpcError'
  }
}

async function call<R>(cmd: string, args?: Record<string, unknown>): Promise<R> {
  try {
    return await invoke<R>(cmd, args)
  } catch (e) {
    if (e && typeof e === 'object' && 'code' in e && 'message' in e) {
      const x = e as { code: string; message: string }
      throw new IpcError(x.code, x.message)
    }
    throw new IpcError('internal', typeof e === 'string' ? e : 'Unexpected error')
  }
}

export interface CreateVaultArgs {
  path: string; passphrase: string; name: string; reporting_currency: string; country: string
  date_format: string; fiscal_year_start_month: number; budgeting_method: string; profile: string
  first_account: T.NewAccount | null
}

/** One typed wrapper per backend command. The webview has no other way to reach data. */
export const api = {
  appInfo: () => call<T.AppInfo>('app_info'),
  touch: () => call<void>('touch_activity'),
  chooseFile: (kind: T.FileKind) => call<string | null>('choose_file', { kind }),
  recentVaults: () => call<string[]>('recent_vaults'),
  vaultCreate: (args: CreateVaultArgs) => call<T.Unlocked>('vault_create', { args }),
  vaultOpen: (path: string, passphrase: string) => call<T.Unlocked>('vault_open', { path, passphrase }),
  demoOpen: () => call<T.Unlocked>('demo_open'),
  vaultLock: () => call<void>('vault_lock'),
  changePassphrase: (current: string, next: string) => call<void>('vault_change_passphrase', { current, new: next }),
  integrityCheck: () => call<string[]>('vault_integrity_check'),
  settingsGet: () => call<Record<string, string>>('settings_get'),
  settingsSet: (key: string, value: string) => call<void>('settings_set', { key, value }),
  accountsOverview: (includeArchived = false) => call<T.AccountsOverview>('accounts_overview', { includeArchived }),
  accountCreate: (account: T.NewAccount) => call<number>('account_create', { account }),
  accountUpdate: (id: number, patch: Record<string, unknown>) => call<void>('account_update', { id, patch }),
  accountSetArchived: (id: number, archived: boolean) => call<void>('account_set_archived', { id, archived }),
  categories: (includeArchived = false) => call<T.Account[]>('categories_list', { includeArchived }),
  categoryCreate: (name: string, kind: 'income' | 'expense', parentId: number | null) =>
    call<number>('category_create', { name, kind, parentId }),
  categoryMerge: (from: number, into: number) => call<number>('category_merge', { from, into }),
  payees: () => call<T.Payee[]>('payees_list'),
  payeeMerge: (from: number, into: number) => call<number>('payee_merge', { from, into }),
  tags: () => call<string[]>('tags_list'),
  txExpense: (req: T.CategorizedTx) => call<number>('tx_expense', { req }),
  txIncome: (req: T.CategorizedTx) => call<number>('tx_income', { req }),
  txRefund: (req: T.CategorizedTx) => call<number>('tx_refund', { req }),
  txTransfer: (req: T.TransferTx) => call<number>('tx_transfer', { req }),
  txFxTransfer: (req: T.FxTransferTx) => call<number>('tx_fx_transfer', { req }),
  txLoanPayment: (req: T.LoanPaymentTx) => call<number>('tx_loan_payment', { req }),
  txUpdateCategorized: (id: number, kind: T.EntryKind, req: T.CategorizedTx, reason: string) =>
    call<void>('tx_update_categorized', { id, kind, req, reason }),
  txUpdateTransfer: (id: number, req: T.TransferTx, reason: string) => call<void>('tx_update_transfer', { id, req, reason }),
  txGet: (id: number) => call<T.EntryDetail>('tx_get', { id }),
  txVoid: (id: number, reason: string) => call<number>('tx_void', { id, reason }),
  postingSetStatus: (postingId: number, status: T.Status) => call<void>('posting_set_status', { postingId, status }),
  register: (query: T.RegisterQuery) => call<T.RegisterPage>('register_page', { query }),
  dashboard: (from: string, to: string) => call<T.Dashboard>('dashboard', { from, to }),
  currencies: () => call<T.CurrencyInfo[]>('currencies_list'),
  rateSet: (base: string, quote: string, rate: string, date: string) => call<void>('rate_set', { base, quote, rate, date }),
  // budgets
  budgets: (includeArchived = false) => call<T.Budget[]>('budgets_list', { includeArchived }),
  budgetCreate: (budget: T.NewBudget) => call<number>('budget_create', { budget }),
  budgetUpdate: (id: number, patch: Record<string, unknown>) => call<void>('budget_update', { id, patch }),
  planner: (budgetId: number, periodKey: string, today: string) => call<T.Planner>('budget_planner', { budgetId, periodKey, today }),
  setAllocation: (budgetId: number, categoryId: number, periodKey: string, planned: T.Money, percent: string | null, today: string) =>
    call<void>('budget_set_allocation', { budgetId, categoryId, periodKey, planned, percent, today }),
  budgetTransfer: (budgetId: number, periodKey: string, from: number, to: number, amount: T.Money) =>
    call<void>('budget_transfer', { budgetId, periodKey, from, to, amount }),
  copyPeriod: (budgetId: number, fromKey: string, toKey: string, overwrite: boolean, today: string) =>
    call<number>('budget_copy_period', { budgetId, fromKey, toKey, overwrite, today }),
  suggest: (budgetId: number, periodKey: string, lookback: number) => call<T.Suggestion[]>('budget_suggest', { budgetId, periodKey, lookback }),
  setBucket: (categoryId: number, bucket: string | null) => call<void>('category_bucket_set', { categoryId, bucket }),
  // bills
  bills: (from: string, to: string, today: string) => call<T.Occurrence[]>('bills_overview', { from, to, today }),
  schedules: (includeCancelled = false) => call<T.Schedule[]>('schedules_list', { includeCancelled }),
  scheduleCreate: (schedule: T.NewSchedule) => call<number>('schedule_create', { schedule }),
  scheduleUpdate: (id: number, patch: Record<string, unknown>) => call<void>('schedule_update', { id, patch }),
  scheduleStatus: (id: number, status: string, today: string) => call<void>('schedule_set_status', { id, status, today }),
  schedulePrice: (id: number, effectiveDate: string, amount: T.Money) => call<void>('schedule_price_change', { id, effectiveDate, amount }),
  occConfirm: (id: number, date: string | null, amount: T.Money | null) => call<number>('occurrence_confirm', { id, date, amount }),
  occSkip: (id: number) => call<void>('occurrence_skip', { id }),
  occSnooze: (id: number, until: string) => call<void>('occurrence_snooze', { id, until }),
  subscriptions: (today: string) => call<T.SubscriptionSummary>('subscriptions_summary', { today }),
  detectRecurring: (today: string) => call<T.RecurringCandidate[]>('recurring_detect', { today }),
  // goals
  goals: (today: string) => call<T.GoalProgress[]>('goals_list', { today }),
  goalCreate: (goal: Record<string, unknown>) => call<number>('goal_create', { goal }),
  goalUpdate: (id: number, patch: Record<string, unknown>) => call<void>('goal_update', { id, patch }),
  goalAllocate: (goalId: number, accountId: number, amount: T.Money, date: string, note: string) =>
    call<void>('goal_allocate', { goalId, accountId, amount, date, note }),
  goalEvents: (goalId: number) => call<T.GoalEvent[]>('goal_events', { goalId }),
  goalProject: (target: T.Money, current: T.Money, monthly: T.Money, annualRatePct: string, months: number) =>
    call<T.Projection>('goal_project', { target, current, monthly, annualRatePct, months }),
  // reconciliation
  reconStart: (accountId: number, statementDate: string, opening: T.Money, closing: T.Money) =>
    call<number>('recon_start', { accountId, statementDate, opening, closing }),
  reconView: (id: number) => call<T.ReconView>('recon_view', { id }),
  reconSelect: (id: number, postingIds: number[], selected: boolean) => call<void>('recon_select', { id, postingIds, selected }),
  reconComplete: (id: number, adjustmentNote: string | null) => call<void>('recon_complete', { id, adjustmentNote }),
  reconReopen: (id: number, reason: string) => call<void>('recon_reopen', { id, reason }),
  reconCancel: (id: number) => call<void>('recon_cancel', { id }),
  reconHistory: (accountId: number) => call<T.Reconciliation[]>('recon_history', { accountId }),
  reconOpenSession: (accountId: number) => call<number | null>('recon_open_session', { accountId }),
  reconStatus: (today: string, staleDays = 45) => call<T.ReconStatus[]>('recon_status', { today, staleDays }),
  // reports
  reportKinds: () => call<{ key: string; title: string }[]>('report_kinds'),
  reportRun: (request: T.ReportRequest) => call<T.Report>('report_run', { request }),
  reportDrill: (request: T.ReportRequest, drill: T.Drill) => call<T.DrillRow[]>('report_drill', { request, drill }),
  reportSaved: () => call<T.SavedReport[]>('report_saved_list'),
  reportSave: (name: string, request: T.ReportRequest) => call<number>('report_save', { name, request }),
  reportSavedDelete: (id: number) => call<void>('report_saved_delete', { id }),
  reportExport: (request: T.ReportRequest, format: 'csv' | 'html' | 'xlsx') => call<string | null>('report_export', { request, format }),
  backupCreate: (dest: string | null) => call<T.BackupDone>('backup_create', { dest }),
  backupPreview: (path: string, passphrase: string) => call<T.BackupPreview>('backup_preview', { path, passphrase }),
  backupRestore: (path: string, passphrase: string, dest: string, replaceExisting: boolean) =>
    call<void>('backup_restore', { path, passphrase, dest, replaceExisting }),
  // imports
  importInspect: (path: string, options: T.TextOptions | null = null) => call<T.InspectResult>('import_inspect', { path, options }),
  importPreviewCsv: (path: string, mapping: T.CsvMapping, currency: string) => call<T.StatementSummary>('import_preview_csv', { path, mapping, currency }),
  importStage: (request: T.StageRequest) => call<T.StageOut>('import_stage', { request }),
  importBatches: () => call<T.BatchInfo[]>('import_batches'),
  importBatch: (batchId: number) => call<T.BatchInfo>('import_batch_get', { batchId }),
  importRows: (batchId: number, status: string | null, offset: number, limit: number) => call<T.ImportRow[]>('import_rows', { batchId, status, offset, limit }),
  importSetDecision: (batchId: number, rowIds: number[], decision: T.Decision) => call<number>('import_set_decision', { batchId, rowIds, decision }),
  importSetRow: (batchId: number, rowId: number, fields: T.RowFields) => call<void>('import_set_row', { batchId, rowId, fields }),
  importSetCategory: (batchId: number, rowIds: number[], categoryId: number | null) => call<number>('import_set_category', { batchId, rowIds, categoryId }),
  importCommit: (batchId: number) => call<T.CommitResult>('import_commit', { batchId }),
  importDiscard: (batchId: number) => call<void>('import_discard', { batchId }),
  importRollback: (batchId: number, reason: string) => call<T.RollbackResult>('import_rollback', { batchId, reason }),
  importProfiles: () => call<T.ImportProfile[]>('import_profiles'),
  importProfileSave: (name: string, mapping: T.CsvMapping) => call<number>('import_profile_save', { name, mapping }),
  importProfileDelete: (id: number) => call<void>('import_profile_delete', { id }),
  // rules
  rules: () => call<T.Rule[]>('rules_list'),
  ruleCreate: (input: T.RuleInput) => call<number>('rule_create', { input }),
  ruleUpdate: (id: number, input: T.RuleInput) => call<void>('rule_update', { id, input }),
  ruleDelete: (id: number) => call<void>('rule_delete', { id }),
  ruleTest: (payee: string, memo: string, amount: T.Money, accountId: number) => call<T.RuleApplied>('rule_test', { payee, memo, amount, accountId }),
  // debt and loans
  loanTerms: (accountId: number) => call<T.LoanTerms | null>('loan_terms_get', { accountId }),
  loanTermsSet: (terms: T.LoanTerms) => call<void>('loan_terms_set', { terms }),
  loanTermsDelete: (accountId: number) => call<void>('loan_terms_delete', { accountId }),
  loanProject: (accountId: number, today: string, extra: T.Money | null) => call<T.LoanProjection>('loan_project', { accountId, today, extra }),
  loanNextPayment: (accountId: number) => call<T.PaymentSplit>('loan_next_payment', { accountId }),
  loanQuote: (request: T.QuoteRequest) => call<T.Amortization>('loan_quote', { request }),
  debtsOverview: () => call<T.DebtRow[]>('debts_overview'),
  debtPlan: (request: T.PlanRequest) => call<T.PlanComparison>('debt_plan', { request }),
  // valuations and net worth history
  assetsOverview: () => call<T.AssetRow[]>('assets_overview'),
  valuations: (accountId: number) => call<T.Valuation[]>('valuations_list', { accountId }),
  valuationRecord: (accountId: number, date: string, value: T.Money, note: string) => call<T.Valuation>('valuation_record', { accountId, date, value, note }),
  valuationVoid: (valuationId: number, reason: string) => call<void>('valuation_void', { valuationId, reason }),
  netWorthHistory: (endDate: string, months: number) => call<T.NetWorthHistory>('net_worth_history', { endDate, months }),
  // forecast
  forecast: (request: T.ForecastRequest) => call<T.Forecast>('forecast_run', { request }),
  // investments
  securities: () => call<T.Security[]>('securities_list'),
  securityCreate: (symbol: string, name: string, currency: string, kind: T.SecurityKind) => call<number>('security_create', { symbol, name, currency, kind }),
  priceSet: (securityId: number, date: string, price: string) => call<void>('price_set', { securityId, date, price }),
  prices: (securityId: number) => call<T.PricePoint[]>('prices_list', { securityId }),
  investBuy: (request: T.TradeRequest) => call<T.TradeResult>('invest_buy', { request }),
  investSell: (request: T.TradeRequest) => call<T.TradeResult>('invest_sell', { request }),
  investVoid: (txnId: number, reason: string) => call<void>('invest_void', { txnId, reason }),
  portfolio: (asOf: string) => call<T.Portfolio>('portfolio', { asOf }),
  investTrades: (holdingId: number | null) => call<T.Trade[]>('invest_trades', { holdingId }),
  investMark: (asOf: string) => call<T.MarkResult[]>('invest_mark', { asOf }),
  // retirement
  retirementRun: (scenario: T.RetirementScenario) => call<T.RetirementAnalysis>('retirement_run', { scenario }),
  retirementDefaults: (today: string) => call<{ suggested_savings: T.Money; missing_rates: string[] }>('retirement_defaults', { today }),
  retirementSaved: () => call<T.SavedRetirement[]>('retirement_saved_list'),
  retirementSave: (name: string, scenario: T.RetirementScenario) => call<number>('retirement_save', { name, scenario }),
  retirementDelete: (id: number) => call<void>('retirement_delete', { id }),
  // business
  businessProfile: () => call<T.BusinessProfile>('business_profile_get'),
  businessProfileSet: (profile: T.BusinessProfile) => call<void>('business_profile_set', { profile }),
  clients: (includeArchived = false) => call<T.Client[]>('clients_list', { includeArchived }),
  clientCreate: (input: T.ClientInput) => call<number>('client_create', { input }),
  clientUpdate: (id: number, input: T.ClientInput) => call<void>('client_update', { id, input }),
  clientArchive: (id: number, archived: boolean) => call<void>('client_archive', { id, archived }),
  taxRates: (includeArchived = false) => call<T.TaxRate[]>('tax_rates_list', { includeArchived }),
  taxRateCreate: (name: string, rate: string) => call<number>('tax_rate_create', { name, rate }),
  taxRateArchive: (id: number, archived: boolean) => call<void>('tax_rate_archive', { id, archived }),
  invoices: (filter: T.InvoiceFilter, today: string) => call<T.InvoiceRow[]>('invoices_list', { filter, today }),
  invoice: (id: number, today: string) => call<T.InvoiceDetail>('invoice_get', { id, today }),
  invoiceTotals: (currency: string, lines: T.InvoiceLineInput[]) => call<T.InvoiceTotals>('invoice_preview_totals', { currency, lines }),
  invoiceDraftCreate: (input: T.DraftInput) => call<number>('invoice_draft_create', { input }),
  invoiceDraftUpdate: (id: number, input: T.DraftInput) => call<void>('invoice_draft_update', { id, input }),
  invoiceDraftDelete: (id: number) => call<void>('invoice_draft_delete', { id }),
  invoiceIssue: (id: number, today: string) => call<T.InvoiceDetail>('invoice_issue', { id, today }),
  invoicePayment: (input: T.InvoicePaymentInput, today: string) => call<T.InvoiceDetail>('invoice_payment', { input, today }),
  invoicePaymentVoid: (paymentId: number, reason: string, today: string) => call<T.InvoiceDetail>('invoice_payment_void', { paymentId, reason, today }),
  invoiceVoid: (id: number, reason: string, today: string) => call<T.InvoiceDetail>('invoice_void', { id, reason, today }),
  invoiceExportHtml: (id: number, today: string) => call<string | null>('invoice_export_html', { id, today }),
  businessPnl: (from: string, to: string) => call<T.Pnl>('business_pnl', { from, to }),
  businessAging: (today: string) => call<T.Aging>('business_aging', { today }),
  businessSalesTax: (from: string, to: string, today: string) => call<T.SalesTaxSummary>('business_sales_tax', { from, to, today }),
  businessTaxSummary: (from: string, to: string) => call<T.TaxSummary>('business_tax_summary', { from, to }),
  businessTaxLabels: () => call<T.TaxLabelRow[]>('business_tax_labels'),
  businessTaxLabelSet: (categoryId: number, label: string | null) => call<void>('business_tax_label_set', { categoryId, label }),
  businessOverview: (today: string) => call<T.BusinessOverview>('business_overview', { today }),
  businessFiscalYear: (date: string) => call<T.FiscalYear>('business_fiscal_year', { date }),
  accountantExportXlsx: (from: string, to: string, today: string) => call<string | null>('accountant_export_xlsx', { from, to, today }),
  accountantExportCsv: (from: string, to: string) => call<string | null>('accountant_export_csv', { from, to }),
}
