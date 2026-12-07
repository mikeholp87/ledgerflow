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
export type FileKind = 'open_vault' | 'new_vault' | 'open_backup' | 'save_backup' | 'backup_dir'
