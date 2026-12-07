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
  backupCreate: (dest: string | null) => call<T.BackupDone>('backup_create', { dest }),
  backupPreview: (path: string, passphrase: string) => call<T.BackupPreview>('backup_preview', { path, passphrase }),
  backupRestore: (path: string, passphrase: string, dest: string, replaceExisting: boolean) =>
    call<void>('backup_restore', { path, passphrase, dest, replaceExisting }),
}
