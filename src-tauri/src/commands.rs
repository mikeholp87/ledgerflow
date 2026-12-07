//! Typed IPC surface. No generic SQL, shell or filesystem access is exposed.
//! Every command validates its input; all financial rules live in `ledger`.

use crate::error::CmdError;
use crate::state::AppState;
use database::{Passphrase, Vault, WorkspaceInit};
use finance_core::{Currency, Decimal};
use ledger::{
    accountant, accounts, balances, budget, business, business_reports, forecast, goals, import,
    investments, invoicing, journal, loans, rates, reconcile, recurring, register, reports,
    retirement, rules, tx, valuation, xlsx,
};
use ledger::{AccountId, AccountKind, EntryId, NewEntry, Status};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Runtime, State};
use tauri_plugin_dialog::DialogExt;

type S<'a> = State<'a, Arc<AppState>>;
type Res<T> = Result<T, CmdError>;

const DEMO_PASSPHRASE: &str = "ledgerflow-demo-vault";
const DATE_FORMATS: &[&str] = &["YYYY-MM-DD", "DD/MM/YYYY", "MM/DD/YYYY"];
const BUDGET_METHODS: &[&str] = &[
    "category",
    "zero_based",
    "envelope",
    "percentage",
    "fifty_thirty_twenty",
    "custom",
];
const PROFILES: &[&str] = &[
    "personal",
    "household",
    "freelancer",
    "small_business",
    "expat",
];
/// The only keys the webview may read/write in `application_settings`.
const SETTING_KEYS: &[&str] = &[
    "autolock_minutes",
    "auto_backup",
    "backup_dir",
    "backup_retention",
    "last_backup_at",
    "dashboard_layout",
];

async fn run<T: Send + 'static>(
    state: &S<'_>,
    f: impl FnOnce(&mut Vault) -> Res<T> + Send + 'static,
) -> Res<T> {
    let s = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || s.with_vault(f))
        .await
        .map_err(|e| CmdError::new("internal", e.to_string()))?
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| CmdError::new("internal", e.to_string()))?
}

fn with_ext(path: &str, ext: &str) -> Res<PathBuf> {
    let p = PathBuf::from(path);
    if !p.is_absolute() || p.extension().and_then(|e| e.to_str()) != Some(ext) {
        return Err(CmdError::invalid(format!(
            "expected an absolute path ending in .{ext}"
        )));
    }
    Ok(p)
}

/// Today's date (UTC) for seeding demo data only; user-facing "today" always comes from the UI's local clock.
fn today_utc() -> String {
    let d = time::OffsetDateTime::now_utc().date();
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

fn reporting_currency(v: &Vault) -> Res<Currency> {
    let code: String = v
        .conn()
        .query_row(
            "SELECT reporting_currency FROM workspace WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .map_err(ledger::LedgerError::from)?;
    currency(&code)
}

fn currency(code: &str) -> Res<Currency> {
    Currency::new(code).map_err(Into::into)
}

// ---------------------------------------------------------------- app / files

#[derive(Serialize)]
pub struct AppInfo {
    version: &'static str,
    os: &'static str,
    unlocked: bool,
    autolock_minutes: u64,
}

#[tauri::command]
pub async fn app_info(state: S<'_>) -> Res<AppInfo> {
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
        unlocked: state.is_unlocked(),
        autolock_minutes: state.autolock_minutes(),
    })
}

#[tauri::command]
pub async fn touch_activity(state: S<'_>) -> Res<()> {
    state.touch();
    Ok(())
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    OpenVault,
    NewVault,
    OpenBackup,
    SaveBackup,
    BackupDir,
    SaveReportCsv,
    SaveReportHtml,
    SaveReportXlsx,
    OpenStatement,
    SaveInvoiceHtml,
    SaveAccountantXlsx,
    SaveLedgerCsv,
}

/// File dialogs are opened from Rust so the webview never needs fs permissions.
#[tauri::command]
pub async fn choose_file<R: Runtime>(app: AppHandle<R>, kind: FileKind) -> Res<Option<String>> {
    blocking(move || {
        let d = app.dialog().file();
        let picked = match kind {
            FileKind::OpenVault => d
                .add_filter("LedgerFlow vault", &["lfvault"])
                .blocking_pick_file(),
            FileKind::NewVault => d
                .set_file_name("my-finances.lfvault")
                .add_filter("LedgerFlow vault", &["lfvault"])
                .blocking_save_file(),
            FileKind::OpenBackup => d
                .add_filter("LedgerFlow backup", &["lfbackup"])
                .blocking_pick_file(),
            FileKind::SaveBackup => d
                .set_file_name(database::backup_file_name())
                .add_filter("LedgerFlow backup", &["lfbackup"])
                .blocking_save_file(),
            FileKind::BackupDir => d.blocking_pick_folder(),
            FileKind::SaveReportCsv => d
                .set_file_name("report.csv")
                .add_filter("CSV", &["csv"])
                .blocking_save_file(),
            FileKind::SaveReportHtml => d
                .set_file_name("report.html")
                .add_filter("HTML", &["html"])
                .blocking_save_file(),
            FileKind::SaveReportXlsx => d
                .set_file_name("report.xlsx")
                .add_filter("Excel workbook", &["xlsx"])
                .blocking_save_file(),
            FileKind::OpenStatement => d
                .add_filter("Bank statements", &STATEMENT_EXTS)
                .blocking_pick_file(),
            FileKind::SaveInvoiceHtml => d
                .set_file_name("invoice.html")
                .add_filter("HTML", &["html"])
                .blocking_save_file(),
            FileKind::SaveAccountantXlsx => d
                .set_file_name("accountant-export.xlsx")
                .add_filter("Excel workbook", &["xlsx"])
                .blocking_save_file(),
            FileKind::SaveLedgerCsv => d
                .set_file_name("general-ledger.csv")
                .add_filter("CSV", &["csv"])
                .blocking_save_file(),
        };
        Ok(picked
            .and_then(|p| p.into_path().ok())
            .map(|p| p.display().to_string()))
    })
    .await
}

fn recent_file(state: &AppState) -> PathBuf {
    state.data_dir().join("recent.json")
}

fn read_recent(state: &AppState) -> Vec<String> {
    std::fs::read_to_string(recent_file(state))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn remember(state: &AppState, path: &Path) {
    let mut list = read_recent(state);
    let p = path.display().to_string();
    list.retain(|x| x != &p);
    list.insert(0, p);
    list.truncate(8);
    let _ = std::fs::create_dir_all(state.data_dir());
    if let Ok(s) = serde_json::to_string(&list) {
        let _ = std::fs::write(recent_file(state), s);
    }
}

#[tauri::command]
pub async fn recent_vaults(state: S<'_>) -> Res<Vec<String>> {
    Ok(read_recent(&state)
        .into_iter()
        .filter(|p| Path::new(p).exists())
        .collect())
}

// ------------------------------------------------------------------- vault

#[derive(Serialize)]
pub struct WorkspaceInfo {
    name: String,
    reporting_currency: String,
    country: String,
    date_format: String,
    fiscal_year_start_month: i64,
    budgeting_method: String,
    is_demo: bool,
    path: String,
}

fn workspace_info(v: &Vault) -> Res<WorkspaceInfo> {
    v.conn()
        .query_row(
            "SELECT name, reporting_currency, country, date_format, fiscal_year_start_month, budgeting_method, is_demo FROM workspace WHERE id = 1",
            [],
            |r| {
                Ok(WorkspaceInfo {
                    name: r.get(0)?,
                    reporting_currency: r.get(1)?,
                    country: r.get(2)?,
                    date_format: r.get(3)?,
                    fiscal_year_start_month: r.get(4)?,
                    budgeting_method: r.get(5)?,
                    is_demo: r.get::<_, i64>(6)? != 0,
                    path: v.path().display().to_string(),
                })
            },
        )
        .map_err(|e| ledger::LedgerError::from(e).into())
}

#[derive(Serialize)]
pub struct Unlocked {
    workspace: WorkspaceInfo,
    warnings: Vec<String>,
}

fn setting(conn: &rusqlite::Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM application_settings WHERE key = ?1",
        [key],
        |r| r.get(0),
    )
    .ok()
}

fn put_setting(conn: &rusqlite::Connection, key: &str, value: &str) -> Res<()> {
    conn.execute(
        "INSERT INTO application_settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (key, value),
    )
    .map(|_| ())
    .map_err(|e| ledger::LedgerError::from(e).into())
}

fn default_backup_dir(v: &Vault) -> PathBuf {
    v.path()
        .parent()
        .map(|p| p.join("backups"))
        .unwrap_or_else(|| PathBuf::from("backups"))
}

/// Daily automatic backup, verified by `create_backup`. Failure is reported, never silent.
fn auto_backup(v: &Vault, is_demo: bool) -> Option<String> {
    if is_demo || setting(v.conn(), "auto_backup").as_deref() == Some("off") {
        return None;
    }
    let today = database::now_rfc3339().chars().take(10).collect::<String>();
    if setting(v.conn(), "last_backup_at").is_some_and(|s| s.starts_with(&today)) {
        return None;
    }
    let dir = setting(v.conn(), "backup_dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_backup_dir(v));
    let keep = setting(v.conn(), "backup_retention")
        .and_then(|s| s.parse().ok())
        .unwrap_or(14usize);
    let result = (|| -> Res<()> {
        std::fs::create_dir_all(&dir)?;
        v.create_backup(&dir.join(database::backup_file_name()))?;
        put_setting(v.conn(), "last_backup_at", &database::now_rfc3339())?;
        database::prune_backups(&dir, keep)?;
        Ok(())
    })();
    result
        .err()
        .map(|e| format!("Automatic backup failed: {}", e.message))
}

fn finish_unlock(state: &AppState, v: Vault) -> Res<Unlocked> {
    let ws = workspace_info(&v)?;
    let mins = setting(v.conn(), "autolock_minutes")
        .and_then(|s| s.parse().ok())
        .unwrap_or(15);
    state.set_autolock_minutes(mins);
    let mut warnings = vec![];
    warnings.extend(auto_backup(&v, ws.is_demo));
    if !ws.is_demo {
        remember(state, v.path());
    }
    state.install(v)?;
    Ok(Unlocked {
        workspace: ws,
        warnings,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateVaultArgs {
    path: String,
    passphrase: String,
    name: String,
    reporting_currency: String,
    country: String,
    date_format: String,
    fiscal_year_start_month: u8,
    budgeting_method: String,
    profile: String,
    first_account: Option<accounts::NewAccount>,
}

#[tauri::command]
pub async fn vault_create(state: S<'_>, args: CreateVaultArgs) -> Res<Unlocked> {
    let s = Arc::clone(state.inner());
    blocking(move || {
        s.lock();
        let path = with_ext(&args.path, "lfvault")?;
        let name = args.name.trim().to_string();
        if name.is_empty() || name.chars().count() > 120 {
            return Err(CmdError::invalid("workspace name must be 1-120 characters"));
        }
        if !DATE_FORMATS.contains(&args.date_format.as_str()) {
            return Err(CmdError::invalid("unsupported date format"));
        }
        if !(1..=12).contains(&args.fiscal_year_start_month) {
            return Err(CmdError::invalid("financial year start month must be 1-12"));
        }
        if !BUDGET_METHODS.contains(&args.budgeting_method.as_str())
            || !PROFILES.contains(&args.profile.as_str())
        {
            return Err(CmdError::invalid("unknown budgeting method or profile"));
        }
        let pass = Passphrase::new(args.passphrase)?;
        let mut v = Vault::create(
            &path,
            &pass,
            &WorkspaceInit {
                name,
                reporting_currency: currency(&args.reporting_currency)?,
                country: args.country.chars().take(60).collect(),
                date_format: args.date_format,
                fiscal_year_start_month: args.fiscal_year_start_month,
                budgeting_method: args.budgeting_method,
                is_demo: false,
            },
        )?;
        let setup = (|| -> Res<()> {
            accounts::init_chart(v.conn())?;
            accounts::apply_profile(v.conn(), &args.profile)?;
            if let Some(a) = &args.first_account {
                accounts::create_account(v.conn_mut(), a)?;
            }
            Ok(())
        })();
        if let Err(e) = setup {
            // The file was created a moment ago by this very call; remove the half-built vault.
            drop(v);
            for suffix in ["", "-wal", "-shm", ".lock"] {
                let mut p = path.clone().into_os_string();
                p.push(suffix);
                let _ = std::fs::remove_file(PathBuf::from(p));
            }
            return Err(e);
        }
        finish_unlock(&s, v)
    })
    .await
}

#[tauri::command]
pub async fn vault_open(state: S<'_>, path: String, passphrase: String) -> Res<Unlocked> {
    let s = Arc::clone(state.inner());
    blocking(move || {
        s.lock();
        let path = with_ext(&path, "lfvault")?;
        let v = Vault::open(&path, &Passphrase::unchecked(passphrase))?;
        finish_unlock(&s, v)
    })
    .await
}

/// Opens (creating on first use) the separate synthetic demonstration vault.
#[tauri::command]
pub async fn demo_open(state: S<'_>) -> Res<Unlocked> {
    let s = Arc::clone(state.inner());
    blocking(move || {
        s.lock();
        let dir = s.data_dir().join("demo");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("demo.lfvault");
        let pass = Passphrase::unchecked(DEMO_PASSPHRASE);
        let v = if path.exists() {
            let v = Vault::open(&path, &pass)?;
            if !workspace_info(&v)?.is_demo {
                return Err(CmdError::invalid(
                    "the file at the demo location is not a demo vault; refusing to use it",
                ));
            }
            v
        } else {
            let mut v = Vault::create(
                &path,
                &Passphrase::new(DEMO_PASSPHRASE)?,
                &WorkspaceInit {
                    name: "Demo workspace (synthetic data)".into(),
                    reporting_currency: currency("USD")?,
                    country: "US".into(),
                    date_format: "YYYY-MM-DD".into(),
                    fiscal_year_start_month: 1,
                    budgeting_method: "category".into(),
                    is_demo: true,
                },
            )?;
            accounts::init_chart(v.conn())?;
            ledger::demo::seed_demo(v.conn_mut())?;
            ledger::demo::seed_demo_planning(v.conn_mut(), &today_utc())?;
            v
        };
        finish_unlock(&s, v)
    })
    .await
}

#[tauri::command]
pub async fn vault_lock(state: S<'_>) -> Res<()> {
    state.lock();
    Ok(())
}

#[tauri::command]
pub async fn vault_workspace(state: S<'_>) -> Res<WorkspaceInfo> {
    run(&state, |v| workspace_info(v)).await
}

#[tauri::command]
pub async fn vault_change_passphrase(state: S<'_>, current: String, new: String) -> Res<()> {
    run(&state, move |v| {
        if !v.verify_passphrase(&Passphrase::unchecked(current)) {
            return Err(database::DbError::WrongPassphrase.into());
        }
        v.change_passphrase(&Passphrase::new(new)?)?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn vault_integrity_check(state: S<'_>) -> Res<Vec<String>> {
    run(&state, |v| {
        v.integrity_check()?;
        let mut problems = journal::verify_balanced(v.conn())?;
        problems.extend(
            balances::ledger_trial_balance(v.conn())?
                .into_iter()
                .filter(|(_, s)| *s != 0)
                .map(|(c, s)| format!("{c} ledger sums to {s}")),
        );
        Ok(problems)
    })
    .await
}

// ---------------------------------------------------------------- settings

#[tauri::command]
pub async fn settings_get(state: S<'_>) -> Res<BTreeMap<String, String>> {
    run(&state, |v| {
        let mut stmt = v
            .conn()
            .prepare("SELECT key, value FROM application_settings")
            .map_err(ledger::LedgerError::from)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(ledger::LedgerError::from)?
            .collect::<Result<BTreeMap<_, _>, _>>()
            .map_err(ledger::LedgerError::from)?;
        Ok(rows)
    })
    .await
}

#[tauri::command]
pub async fn settings_set(state: S<'_>, key: String, value: String) -> Res<()> {
    if !SETTING_KEYS.contains(&key.as_str()) || value.len() > 20_000 {
        return Err(CmdError::invalid("unknown setting or value too large"));
    }
    if key == "autolock_minutes" {
        let m: u64 = value
            .parse()
            .map_err(|_| CmdError::invalid("auto-lock must be a number of minutes (0 = never)"))?;
        if m > 24 * 60 {
            return Err(CmdError::invalid("auto-lock must be at most 1440 minutes"));
        }
        state.set_autolock_minutes(m);
    }
    run(&state, move |v| put_setting(v.conn(), &key, &value)).await
}

// ---------------------------------------------------------------- accounts

#[derive(Serialize)]
pub struct AccountsOverview {
    accounts: Vec<ledger::Account>,
    balances: Vec<balances::AccountBalance>,
}

#[tauri::command]
pub async fn accounts_overview(state: S<'_>, include_archived: bool) -> Res<AccountsOverview> {
    run(&state, move |v| {
        Ok(AccountsOverview {
            accounts: accounts::list_accounts(
                v.conn(),
                &[AccountKind::Asset, AccountKind::Liability],
                include_archived,
            )?,
            balances: balances::account_balances(v.conn(), None)?,
        })
    })
    .await
}

#[tauri::command]
pub async fn account_create(state: S<'_>, account: accounts::NewAccount) -> Res<AccountId> {
    run(&state, move |v| {
        Ok(accounts::create_account(v.conn_mut(), &account)?)
    })
    .await
}

#[tauri::command]
pub async fn account_update(state: S<'_>, id: AccountId, patch: accounts::AccountPatch) -> Res<()> {
    run(&state, move |v| {
        Ok(accounts::update_account(v.conn(), id, &patch)?)
    })
    .await
}

#[tauri::command]
pub async fn account_set_archived(state: S<'_>, id: AccountId, archived: bool) -> Res<()> {
    run(&state, move |v| {
        Ok(accounts::set_archived(v.conn(), id, archived)?)
    })
    .await
}

#[tauri::command]
pub async fn categories_list(state: S<'_>, include_archived: bool) -> Res<Vec<ledger::Account>> {
    run(&state, move |v| {
        Ok(accounts::list_accounts(
            v.conn(),
            &[AccountKind::Income, AccountKind::Expense],
            include_archived,
        )?)
    })
    .await
}

#[tauri::command]
pub async fn category_create(
    state: S<'_>,
    name: String,
    kind: AccountKind,
    parent_id: Option<AccountId>,
) -> Res<AccountId> {
    run(&state, move |v| {
        Ok(accounts::create_category(v.conn(), &name, kind, parent_id)?)
    })
    .await
}

#[tauri::command]
pub async fn category_merge(state: S<'_>, from: AccountId, into: AccountId) -> Res<usize> {
    run(&state, move |v| {
        Ok(accounts::merge_categories(v.conn_mut(), from, into)?)
    })
    .await
}

#[tauri::command]
pub async fn payees_list(state: S<'_>) -> Res<Vec<accounts::Payee>> {
    run(&state, |v| Ok(accounts::list_payees(v.conn())?)).await
}

#[tauri::command]
pub async fn payee_merge(state: S<'_>, from: i64, into: i64) -> Res<usize> {
    run(&state, move |v| {
        Ok(accounts::merge_payees(v.conn_mut(), from, into)?)
    })
    .await
}

#[tauri::command]
pub async fn tags_list(state: S<'_>) -> Res<Vec<String>> {
    run(&state, |v| Ok(accounts::list_tags(v.conn())?)).await
}

// ------------------------------------------------------------ transactions

#[tauri::command]
pub async fn tx_expense(state: S<'_>, req: tx::CategorizedTx) -> Res<EntryId> {
    run(&state, move |v| Ok(tx::record_expense(v.conn_mut(), &req)?)).await
}
#[tauri::command]
pub async fn tx_income(state: S<'_>, req: tx::CategorizedTx) -> Res<EntryId> {
    run(&state, move |v| Ok(tx::record_income(v.conn_mut(), &req)?)).await
}
#[tauri::command]
pub async fn tx_refund(state: S<'_>, req: tx::CategorizedTx) -> Res<EntryId> {
    run(&state, move |v| Ok(tx::record_refund(v.conn_mut(), &req)?)).await
}
#[tauri::command]
pub async fn tx_transfer(state: S<'_>, req: tx::TransferTx) -> Res<EntryId> {
    run(&state, move |v| {
        Ok(tx::record_transfer(v.conn_mut(), &req)?)
    })
    .await
}
#[tauri::command]
pub async fn tx_fx_transfer(state: S<'_>, req: tx::FxTransferTx) -> Res<EntryId> {
    run(&state, move |v| {
        Ok(tx::record_fx_transfer(v.conn_mut(), &req)?)
    })
    .await
}
#[tauri::command]
pub async fn tx_loan_payment(state: S<'_>, req: tx::LoanPaymentTx) -> Res<EntryId> {
    run(&state, move |v| {
        Ok(tx::record_loan_payment(v.conn_mut(), &req)?)
    })
    .await
}
#[tauri::command]
pub async fn tx_adjustment(
    state: S<'_>,
    meta: ledger::Meta,
    account_id: AccountId,
    delta: finance_core::Money,
) -> Res<EntryId> {
    run(&state, move |v| {
        Ok(tx::record_adjustment(
            v.conn_mut(),
            &meta,
            account_id,
            delta,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn tx_update_categorized(
    state: S<'_>,
    id: EntryId,
    kind: ledger::EntryKind,
    req: tx::CategorizedTx,
    reason: String,
) -> Res<()> {
    run(&state, move |v| {
        Ok(tx::update_categorized(
            v.conn_mut(),
            id,
            &req,
            kind,
            &reason,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn tx_update_transfer(
    state: S<'_>,
    id: EntryId,
    req: tx::TransferTx,
    reason: String,
) -> Res<()> {
    run(&state, move |v| {
        Ok(tx::update_transfer(v.conn_mut(), id, &req, &reason)?)
    })
    .await
}
#[tauri::command]
pub async fn tx_get(state: S<'_>, id: EntryId) -> Res<journal::EntryDetail> {
    run(&state, move |v| Ok(journal::get_entry(v.conn(), id)?)).await
}
#[tauri::command]
pub async fn tx_replace(state: S<'_>, id: EntryId, entry: NewEntry, reason: String) -> Res<()> {
    run(&state, move |v| {
        Ok(journal::replace_entry(v.conn_mut(), id, &entry, &reason)?)
    })
    .await
}
#[tauri::command]
pub async fn tx_void(state: S<'_>, id: EntryId, reason: String) -> Res<EntryId> {
    run(&state, move |v| {
        Ok(journal::void_entry(v.conn_mut(), id, &reason)?)
    })
    .await
}
#[tauri::command]
pub async fn posting_set_status(state: S<'_>, posting_id: i64, status: Status) -> Res<()> {
    run(&state, move |v| {
        Ok(journal::set_posting_status(v.conn(), posting_id, status)?)
    })
    .await
}
#[tauri::command]
pub async fn register_page(
    state: S<'_>,
    query: register::RegisterQuery,
) -> Res<register::RegisterPage> {
    run(&state, move |v| Ok(register::register(v.conn(), &query)?)).await
}

// --------------------------------------------------------------- dashboard

#[derive(Serialize)]
pub struct Dashboard {
    reporting_currency: String,
    net_worth: balances::NetWorth,
    flow: balances::PeriodFlow,
    series: Vec<balances::MonthPoint>,
    recent: Vec<register::EntrySummary>,
    accounts: Vec<balances::AccountBalance>,
    warnings: Vec<String>,
}

#[tauri::command]
pub async fn dashboard(state: S<'_>, from: String, to: String) -> Res<Dashboard> {
    run(&state, move |v| {
        let reporting: String = v
            .conn()
            .query_row(
                "SELECT reporting_currency FROM workspace WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .map_err(ledger::LedgerError::from)?;
        let cur = currency(&reporting)?;
        let c = v.conn();
        let net_worth = balances::net_worth(c, cur, &to)?;
        let flow = balances::period_flow(c, cur, &from, &to)?;
        let mut warnings: Vec<String> = net_worth
            .missing_rates
            .iter()
            .chain(flow.missing_rates.iter())
            .map(|p| {
                format!("No exchange rate for {p}; affected balances are excluded from totals.")
            })
            .collect();
        warnings.sort();
        warnings.dedup();
        Ok(Dashboard {
            reporting_currency: reporting,
            series: balances::monthly_series(c, cur, &to, 12)?,
            recent: register::recent_entries(c, 8)?,
            accounts: balances::account_balances(c, Some(&to))?,
            net_worth,
            flow,
            warnings,
        })
    })
    .await
}

// ---------------------------------------------------------------- currency

#[derive(Serialize)]
pub struct CurrencyInfo {
    code: String,
    exponent: u32,
}

#[tauri::command]
pub async fn currencies_list() -> Res<Vec<CurrencyInfo>> {
    Ok(Currency::supported()
        .filter_map(|c| Currency::new(c).ok())
        .map(|c| CurrencyInfo {
            code: c.code().into(),
            exponent: c.exponent(),
        })
        .collect())
}

#[tauri::command]
pub async fn rate_set(
    state: S<'_>,
    base: String,
    quote: String,
    rate: String,
    date: String,
) -> Res<()> {
    let rate: Decimal = rate
        .trim()
        .parse()
        .map_err(|_| CmdError::invalid("exchange rate must be a decimal number"))?;
    let (base, quote) = (currency(&base)?, currency(&quote)?);
    run(&state, move |v| {
        Ok(rates::set_rate(
            v.conn(),
            base,
            quote,
            rate,
            &date,
            "manual",
        )?)
    })
    .await
}

// ------------------------------------------------------------------ budgets

#[tauri::command]
pub async fn budgets_list(state: S<'_>, include_archived: bool) -> Res<Vec<budget::Budget>> {
    run(&state, move |v| {
        Ok(budget::list_budgets(v.conn(), include_archived)?)
    })
    .await
}
#[tauri::command]
pub async fn budget_create(state: S<'_>, budget: budget::NewBudget) -> Res<i64> {
    run(&state, move |v| {
        Ok(budget::create_budget(v.conn(), &budget)?)
    })
    .await
}
#[tauri::command]
pub async fn budget_update(state: S<'_>, id: i64, patch: budget::BudgetPatch) -> Res<()> {
    run(&state, move |v| {
        Ok(budget::update_budget(v.conn(), id, &patch)?)
    })
    .await
}
#[tauri::command]
pub async fn budget_planner(
    state: S<'_>,
    budget_id: i64,
    period_key: String,
    today: String,
) -> Res<budget::Planner> {
    run(&state, move |v| {
        Ok(budget::planner(v.conn(), budget_id, &period_key, &today)?)
    })
    .await
}
#[tauri::command]
pub async fn budget_set_allocation(
    state: S<'_>,
    budget_id: i64,
    category_id: i64,
    period_key: String,
    planned: finance_core::Money,
    percent: Option<String>,
    today: String,
) -> Res<()> {
    let percent: Option<Decimal> = percent
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            p.trim()
                .parse()
                .map_err(|_| CmdError::invalid("percent must be a number"))
        })
        .transpose()?;
    run(&state, move |v| {
        Ok(budget::set_allocation(
            v.conn_mut(),
            budget_id,
            category_id,
            &period_key,
            planned,
            percent,
            &today,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn budget_transfer(
    state: S<'_>,
    budget_id: i64,
    period_key: String,
    from: i64,
    to: i64,
    amount: finance_core::Money,
) -> Res<()> {
    run(&state, move |v| {
        Ok(budget::transfer_allocation(
            v.conn_mut(),
            budget_id,
            &period_key,
            from,
            to,
            amount,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn budget_copy_period(
    state: S<'_>,
    budget_id: i64,
    from_key: String,
    to_key: String,
    overwrite: bool,
    today: String,
) -> Res<usize> {
    run(&state, move |v| {
        Ok(budget::copy_period(
            v.conn_mut(),
            budget_id,
            &from_key,
            &to_key,
            overwrite,
            &today,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn budget_suggest(
    state: S<'_>,
    budget_id: i64,
    period_key: String,
    lookback: u32,
) -> Res<Vec<budget::Suggestion>> {
    run(&state, move |v| {
        Ok(budget::suggest(v.conn(), budget_id, &period_key, lookback)?)
    })
    .await
}
#[tauri::command]
pub async fn category_bucket_set(
    state: S<'_>,
    category_id: i64,
    bucket: Option<String>,
) -> Res<()> {
    run(&state, move |v| {
        Ok(budget::set_bucket(
            v.conn(),
            category_id,
            bucket.as_deref(),
        )?)
    })
    .await
}

// ------------------------------------------------------- bills & subscriptions

#[tauri::command]
pub async fn bills_overview(
    state: S<'_>,
    from: String,
    to: String,
    today: String,
) -> Res<Vec<recurring::Occurrence>> {
    run(&state, move |v| {
        Ok(recurring::occurrences(v.conn_mut(), &from, &to, &today)?)
    })
    .await
}
#[tauri::command]
pub async fn schedules_list(
    state: S<'_>,
    include_cancelled: bool,
) -> Res<Vec<recurring::Schedule>> {
    run(&state, move |v| {
        Ok(recurring::list_schedules(v.conn(), include_cancelled)?)
    })
    .await
}
#[tauri::command]
pub async fn schedule_create(state: S<'_>, schedule: recurring::NewSchedule) -> Res<i64> {
    run(&state, move |v| {
        Ok(recurring::create_schedule(v.conn(), &schedule)?)
    })
    .await
}
#[tauri::command]
pub async fn schedule_update(state: S<'_>, id: i64, patch: recurring::SchedulePatch) -> Res<()> {
    run(&state, move |v| {
        Ok(recurring::update_schedule(v.conn(), id, &patch)?)
    })
    .await
}
#[tauri::command]
pub async fn schedule_set_status(state: S<'_>, id: i64, status: String, today: String) -> Res<()> {
    run(&state, move |v| {
        Ok(recurring::set_status(v.conn(), id, &status, &today)?)
    })
    .await
}
#[tauri::command]
pub async fn schedule_price_change(
    state: S<'_>,
    id: i64,
    effective_date: String,
    amount: finance_core::Money,
) -> Res<()> {
    run(&state, move |v| {
        Ok(recurring::add_price_change(
            v.conn(),
            id,
            &effective_date,
            amount,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn occurrence_confirm(
    state: S<'_>,
    id: i64,
    date: Option<String>,
    amount: Option<finance_core::Money>,
) -> Res<i64> {
    run(&state, move |v| {
        Ok(recurring::confirm(
            v.conn_mut(),
            id,
            date.as_deref(),
            amount,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn occurrence_skip(state: S<'_>, id: i64) -> Res<()> {
    run(&state, move |v| Ok(recurring::skip(v.conn(), id)?)).await
}
#[tauri::command]
pub async fn occurrence_snooze(state: S<'_>, id: i64, until: String) -> Res<()> {
    run(&state, move |v| {
        Ok(recurring::snooze(v.conn(), id, &until)?)
    })
    .await
}
#[tauri::command]
pub async fn subscriptions_summary(
    state: S<'_>,
    today: String,
) -> Res<recurring::SubscriptionSummary> {
    run(&state, move |v| {
        let cur = reporting_currency(v)?;
        Ok(recurring::subscriptions(v.conn(), cur, &today)?)
    })
    .await
}
#[tauri::command]
pub async fn recurring_detect(state: S<'_>, today: String) -> Res<Vec<recurring::Candidate>> {
    run(&state, move |v| Ok(recurring::detect(v.conn(), &today)?)).await
}

// ------------------------------------------------------------------- goals

#[tauri::command]
pub async fn goals_list(state: S<'_>, today: String) -> Res<Vec<goals::GoalProgress>> {
    run(&state, move |v| Ok(goals::list_progress(v.conn(), &today)?)).await
}
#[tauri::command]
pub async fn goal_create(state: S<'_>, goal: goals::NewGoal) -> Res<i64> {
    run(&state, move |v| Ok(goals::create_goal(v.conn(), &goal)?)).await
}
#[tauri::command]
pub async fn goal_update(state: S<'_>, id: i64, patch: goals::GoalPatch) -> Res<()> {
    run(&state, move |v| {
        Ok(goals::update_goal(v.conn(), id, &patch)?)
    })
    .await
}
#[tauri::command]
pub async fn goal_allocate(
    state: S<'_>,
    goal_id: i64,
    account_id: i64,
    amount: finance_core::Money,
    date: String,
    note: String,
) -> Res<()> {
    run(&state, move |v| {
        Ok(goals::allocate(
            v.conn_mut(),
            goal_id,
            account_id,
            amount,
            &date,
            &note,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn goal_events(state: S<'_>, goal_id: i64) -> Res<Vec<goals::GoalEvent>> {
    run(&state, move |v| Ok(goals::events(v.conn(), goal_id)?)).await
}
#[tauri::command]
pub async fn goal_project(
    target: finance_core::Money,
    current: finance_core::Money,
    monthly: finance_core::Money,
    annual_rate_pct: String,
    months: u32,
) -> Res<goals::Projection> {
    let rate: Decimal = annual_rate_pct
        .trim()
        .parse()
        .map_err(|_| CmdError::invalid("rate must be a number"))?;
    Ok(goals::project(target, current, monthly, rate, months)?)
}

// ---------------------------------------------------------- reconciliation

#[tauri::command]
pub async fn recon_start(
    state: S<'_>,
    account_id: i64,
    statement_date: String,
    opening: finance_core::Money,
    closing: finance_core::Money,
) -> Res<i64> {
    run(&state, move |v| {
        Ok(reconcile::start(
            v.conn(),
            account_id,
            &statement_date,
            opening,
            closing,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn recon_view(state: S<'_>, id: i64) -> Res<reconcile::View> {
    run(&state, move |v| Ok(reconcile::view(v.conn(), id)?)).await
}
#[tauri::command]
pub async fn recon_select(state: S<'_>, id: i64, posting_ids: Vec<i64>, selected: bool) -> Res<()> {
    run(&state, move |v| {
        Ok(reconcile::set_selected(
            v.conn_mut(),
            id,
            &posting_ids,
            selected,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn recon_complete(state: S<'_>, id: i64, adjustment_note: Option<String>) -> Res<()> {
    run(&state, move |v| {
        Ok(reconcile::complete(
            v.conn_mut(),
            id,
            adjustment_note.as_deref(),
        )?)
    })
    .await
}
#[tauri::command]
pub async fn recon_reopen(state: S<'_>, id: i64, reason: String) -> Res<()> {
    run(&state, move |v| {
        Ok(reconcile::reopen(v.conn_mut(), id, &reason)?)
    })
    .await
}
#[tauri::command]
pub async fn recon_cancel(state: S<'_>, id: i64) -> Res<()> {
    run(&state, move |v| Ok(reconcile::cancel(v.conn_mut(), id)?)).await
}
#[tauri::command]
pub async fn recon_history(state: S<'_>, account_id: i64) -> Res<Vec<reconcile::Reconciliation>> {
    run(&state, move |v| {
        Ok(reconcile::history(v.conn(), account_id)?)
    })
    .await
}
#[tauri::command]
pub async fn recon_open_session(state: S<'_>, account_id: i64) -> Res<Option<i64>> {
    run(&state, move |v| {
        Ok(reconcile::open_session(v.conn(), account_id)?)
    })
    .await
}
#[tauri::command]
pub async fn recon_status(
    state: S<'_>,
    today: String,
    stale_days: i64,
) -> Res<Vec<reconcile::AccountReconStatus>> {
    run(&state, move |v| {
        Ok(reconcile::status_by_account(v.conn(), &today, stale_days)?)
    })
    .await
}

// ----------------------------------------------------------------- reports

#[derive(Serialize)]
pub struct ReportKind {
    key: &'static str,
    title: &'static str,
}

#[tauri::command]
pub async fn report_kinds() -> Res<Vec<ReportKind>> {
    Ok(reports::KINDS
        .iter()
        .map(|(key, title)| ReportKind { key, title })
        .collect())
}
#[tauri::command]
pub async fn report_run(state: S<'_>, request: reports::ReportRequest) -> Res<reports::Report> {
    run(&state, move |v| {
        let cur = reporting_currency(v)?;
        Ok(reports::run(v.conn(), &request, cur)?)
    })
    .await
}
#[tauri::command]
pub async fn report_drill(
    state: S<'_>,
    request: reports::ReportRequest,
    drill: reports::Drill,
) -> Res<Vec<reports::DrillRow>> {
    run(&state, move |v| {
        Ok(reports::drilldown(v.conn(), &request, &drill)?)
    })
    .await
}
#[tauri::command]
pub async fn report_saved_list(state: S<'_>) -> Res<Vec<reports::SavedReport>> {
    run(&state, |v| Ok(reports::list_saved(v.conn())?)).await
}
#[tauri::command]
pub async fn report_save(state: S<'_>, name: String, request: reports::ReportRequest) -> Res<i64> {
    run(&state, move |v| {
        Ok(reports::save_report(v.conn(), &name, &request)?)
    })
    .await
}
#[tauri::command]
pub async fn report_saved_delete(state: S<'_>, id: i64) -> Res<()> {
    run(&state, move |v| Ok(reports::delete_saved(v.conn(), id)?)).await
}

/// Runs the report, asks the user where to save it (dialog opened from Rust, so the webview never
/// supplies a path), and writes CSV or self-contained HTML. Returns the saved path, or None if cancelled.
#[tauri::command]
pub async fn report_export<R: Runtime>(
    app: AppHandle<R>,
    state: S<'_>,
    request: reports::ReportRequest,
    format: String,
) -> Res<Option<String>> {
    let (kind, ext) = match format.as_str() {
        "csv" => (FileKind::SaveReportCsv, "csv"),
        "html" => (FileKind::SaveReportHtml, "html"),
        "xlsx" => (FileKind::SaveReportXlsx, "xlsx"),
        _ => return Err(CmdError::invalid("format must be csv, html or xlsx")),
    };
    let report = run(&state, move |v| {
        let cur = reporting_currency(v)?;
        Ok(reports::run(v.conn(), &request, cur)?)
    })
    .await?;
    let Some(path) = choose_file(app, kind).await? else {
        return Ok(None);
    };
    let mut path = PathBuf::from(path);
    if path.extension().and_then(|e| e.to_str()) != Some(ext) {
        path.set_extension(ext);
    }
    let body: Vec<u8> = match ext {
        "csv" => reports::to_csv(&report).into_bytes(),
        "xlsx" => xlsx::to_xlsx(&report)?,
        _ => reports::to_html(&report).into_bytes(),
    };
    std::fs::write(&path, body)?;
    Ok(Some(path.display().to_string()))
}

// ----------------------------------------------------------------- imports

const STATEMENT_EXTS: [&str; 6] = ["csv", "txt", "tsv", "ofx", "qfx", "qif"];

/// Read a user-chosen statement. The path comes from a Rust-side file dialog, but is
/// re-validated here: absolute, a known statement extension, a regular file, size-capped.
fn read_statement(path: &str) -> Res<(String, Vec<u8>)> {
    let p = PathBuf::from(path);
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !p.is_absolute() || !STATEMENT_EXTS.contains(&ext.as_str()) {
        return Err(CmdError::invalid(
            "expected an absolute path to a .csv, .ofx, .qfx or .qif file",
        ));
    }
    let meta = std::fs::metadata(&p)?;
    if !meta.is_file() {
        return Err(CmdError::invalid("that is not a regular file"));
    }
    if meta.len() > importers::MAX_FILE_BYTES as u64 {
        return Err(CmdError::invalid(format!(
            "file is larger than {} MiB",
            importers::MAX_FILE_BYTES / 1024 / 1024
        )));
    }
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Re-check after reading: the file may have grown since `metadata` (the cap must hold for what we parse).
    let bytes = std::fs::read(&p)?;
    if bytes.len() > importers::MAX_FILE_BYTES {
        return Err(CmdError::invalid(format!(
            "file is larger than {} MiB",
            importers::MAX_FILE_BYTES / 1024 / 1024
        )));
    }
    Ok((name, bytes))
}

#[derive(Serialize)]
pub struct SampleRow {
    date: String,
    amount: finance_core::Money,
    payee: String,
}

#[derive(Serialize)]
pub struct StatementSummary {
    index: usize,
    format: importers::Format,
    account_ref: String,
    bank_id: String,
    account_type: String,
    currency: Option<Currency>,
    transactions: usize,
    errors: Vec<importers::RowError>,
    error_count: usize,
    warnings: Vec<String>,
    ledger_balance: Option<finance_core::Money>,
    balance_date: Option<String>,
    first_date: Option<String>,
    last_date: Option<String>,
    sample: Vec<SampleRow>,
}

fn summarize(index: usize, s: &importers::ParsedStatement) -> StatementSummary {
    let mut dates: Vec<&str> = s.transactions.iter().map(|t| t.date.as_str()).collect();
    dates.sort_unstable();
    StatementSummary {
        index,
        format: s.format,
        account_ref: s.account_ref.clone(),
        bank_id: s.bank_id.clone(),
        account_type: s.account_type.clone(),
        currency: s.currency,
        transactions: s.transactions.len(),
        errors: s.errors.iter().take(20).cloned().collect(),
        error_count: s.errors.len(),
        warnings: s.warnings.clone(),
        ledger_balance: s.ledger_balance,
        balance_date: s.balance_date.clone(),
        first_date: dates.first().map(|d| (*d).to_string()),
        last_date: dates.last().map(|d| (*d).to_string()),
        sample: s
            .transactions
            .iter()
            .take(8)
            .map(|t| SampleRow {
                date: t.date.clone(),
                amount: t.amount,
                payee: t.payee.clone(),
            })
            .collect(),
    }
}

#[derive(Serialize)]
pub struct InspectResult {
    file_name: String,
    format: importers::Format,
    size_bytes: usize,
    csv: Option<importers::CsvPreview>,
    statements: Vec<StatementSummary>,
}

#[derive(Deserialize, Default)]
pub struct TextOptions {
    delimiter: Option<char>,
    date_format: Option<importers::DateFormat>,
    amount_style: Option<importers::AmountStyle>,
    /// Currency to read QIF amounts in (the target account's).
    currency: Option<String>,
}

/// First look at a statement file: its format and, for CSV, a suggested column mapping.
#[tauri::command]
pub async fn import_inspect(path: String, options: Option<TextOptions>) -> Res<InspectResult> {
    blocking(move || {
        let (file_name, bytes) = read_statement(&path)?;
        let o = options.unwrap_or_default();
        let format = importers::detect_format(&file_name, &bytes)?;
        let (mut csv, mut statements) = (None, vec![]);
        match format {
            importers::Format::Csv => csv = Some(importers::csv_inspect(&bytes, o.delimiter)?),
            importers::Format::Ofx | importers::Format::Qfx => {
                for (i, s) in importers::parse_ofx(&bytes, format)?.iter().enumerate() {
                    statements.push(summarize(i, s));
                }
            }
            importers::Format::Qif => {
                let cur = currency(o.currency.as_deref().unwrap_or("USD"))?;
                let s = importers::parse_qif(
                    &bytes,
                    cur,
                    o.date_format.unwrap_or_default(),
                    o.amount_style.unwrap_or_default(),
                )?;
                statements.push(summarize(0, &s));
            }
        }
        Ok(InspectResult {
            file_name,
            format,
            size_bytes: bytes.len(),
            csv,
            statements,
        })
    })
    .await
}

/// Live preview of a CSV column mapping (parses, stages nothing).
#[tauri::command]
pub async fn import_preview_csv(
    path: String,
    mapping: importers::CsvMapping,
    currency: String,
) -> Res<StatementSummary> {
    blocking(move || {
        let (_, bytes) = read_statement(&path)?;
        let s = importers::parse_csv(&bytes, &mapping, self::currency(&currency)?)?;
        Ok(summarize(0, &s))
    })
    .await
}

#[derive(Deserialize)]
pub struct StageRequest {
    path: String,
    account_id: AccountId,
    statement_index: Option<usize>,
    csv_mapping: Option<importers::CsvMapping>,
    date_format: Option<importers::DateFormat>,
    amount_style: Option<importers::AmountStyle>,
}

#[derive(Serialize)]
pub struct StageOut {
    batch_id: i64,
    same_file_committed_at: Option<String>,
    parse_error_count: usize,
}

/// Parse the file and stage it for review. Nothing is posted to the ledger.
#[tauri::command]
pub async fn import_stage(state: S<'_>, request: StageRequest) -> Res<StageOut> {
    run(&state, move |v| {
        let (file_name, bytes) = read_statement(&request.path)?;
        let format = importers::detect_format(&file_name, &bytes)?;
        let acct = accounts::get_account(v.conn(), request.account_id)?;
        let cur = acct
            .currency
            .ok_or_else(|| CmdError::invalid("choose an asset or liability account"))?;
        let parsed = match format {
            importers::Format::Csv => {
                let m = request.csv_mapping.as_ref().ok_or_else(|| {
                    CmdError::invalid("a column mapping is required for CSV files")
                })?;
                importers::parse_csv(&bytes, m, cur)?
            }
            importers::Format::Ofx | importers::Format::Qfx => {
                let mut all = importers::parse_ofx(&bytes, format)?;
                let i = request.statement_index.unwrap_or(0);
                if i >= all.len() {
                    return Err(CmdError::invalid("that statement is not in the file"));
                }
                all.swap_remove(i)
            }
            importers::Format::Qif => importers::parse_qif(
                &bytes,
                cur,
                request.date_format.unwrap_or_default(),
                request.amount_style.unwrap_or_default(),
            )?,
        };
        let parse_error_count = parsed.errors.len();
        let r = ledger::import::stage(
            v.conn_mut(),
            &parsed,
            &ledger::import::StageOptions {
                account_id: request.account_id,
                file_name,
                file_sha256: ledger::import::sha256_hex(&bytes),
            },
        )?;
        Ok(StageOut {
            batch_id: r.batch_id,
            same_file_committed_at: r.same_file_committed_at,
            parse_error_count,
        })
    })
    .await
}

#[tauri::command]
pub async fn import_batches(state: S<'_>) -> Res<Vec<import::BatchInfo>> {
    run(&state, |v| Ok(import::list_batches(v.conn())?)).await
}
#[tauri::command]
pub async fn import_batch_get(state: S<'_>, batch_id: i64) -> Res<import::BatchInfo> {
    run(&state, move |v| Ok(import::get_batch(v.conn(), batch_id)?)).await
}
#[tauri::command]
pub async fn import_rows(
    state: S<'_>,
    batch_id: i64,
    status: Option<String>,
    offset: i64,
    limit: i64,
) -> Res<Vec<import::ImportRow>> {
    run(&state, move |v| {
        Ok(import::list_rows(
            v.conn(),
            batch_id,
            status.as_deref(),
            offset,
            limit,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn import_set_decision(
    state: S<'_>,
    batch_id: i64,
    row_ids: Vec<i64>,
    decision: import::Decision,
) -> Res<usize> {
    run(&state, move |v| {
        Ok(import::set_decision(
            v.conn_mut(),
            batch_id,
            &row_ids,
            decision,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn import_set_row(
    state: S<'_>,
    batch_id: i64,
    row_id: i64,
    fields: import::RowFields,
) -> Res<()> {
    run(&state, move |v| {
        Ok(import::set_row_fields(v.conn(), batch_id, row_id, &fields)?)
    })
    .await
}
#[tauri::command]
pub async fn import_set_category(
    state: S<'_>,
    batch_id: i64,
    row_ids: Vec<i64>,
    category_id: Option<AccountId>,
) -> Res<usize> {
    run(&state, move |v| {
        Ok(import::set_category_bulk(
            v.conn_mut(),
            batch_id,
            &row_ids,
            category_id,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn import_commit(state: S<'_>, batch_id: i64) -> Res<import::CommitResult> {
    run(&state, move |v| Ok(import::commit(v.conn_mut(), batch_id)?)).await
}
#[tauri::command]
pub async fn import_discard(state: S<'_>, batch_id: i64) -> Res<()> {
    run(&state, move |v| {
        Ok(import::discard(v.conn_mut(), batch_id)?)
    })
    .await
}
#[tauri::command]
pub async fn import_rollback(
    state: S<'_>,
    batch_id: i64,
    reason: String,
) -> Res<import::RollbackResult> {
    run(&state, move |v| {
        Ok(import::rollback(v.conn_mut(), batch_id, &reason)?)
    })
    .await
}
#[tauri::command]
pub async fn import_profiles(state: S<'_>) -> Res<Vec<import::Profile>> {
    run(&state, |v| Ok(import::list_profiles(v.conn())?)).await
}
#[tauri::command]
pub async fn import_profile_save(
    state: S<'_>,
    name: String,
    mapping: importers::CsvMapping,
) -> Res<i64> {
    run(&state, move |v| {
        Ok(import::save_profile(v.conn(), &name, &mapping)?)
    })
    .await
}
#[tauri::command]
pub async fn import_profile_delete(state: S<'_>, id: i64) -> Res<()> {
    run(&state, move |v| Ok(import::delete_profile(v.conn(), id)?)).await
}

// ------------------------------------------------------------------- rules

#[tauri::command]
pub async fn rules_list(state: S<'_>) -> Res<Vec<rules::Rule>> {
    run(&state, |v| Ok(rules::list_rules(v.conn())?)).await
}
#[tauri::command]
pub async fn rule_create(state: S<'_>, input: rules::RuleInput) -> Res<i64> {
    run(&state, move |v| Ok(rules::create_rule(v.conn(), &input)?)).await
}
#[tauri::command]
pub async fn rule_update(state: S<'_>, id: i64, input: rules::RuleInput) -> Res<()> {
    run(&state, move |v| {
        Ok(rules::update_rule(v.conn(), id, &input)?)
    })
    .await
}
#[tauri::command]
pub async fn rule_delete(state: S<'_>, id: i64) -> Res<()> {
    run(&state, move |v| Ok(rules::delete_rule(v.conn(), id)?)).await
}
#[tauri::command]
pub async fn rule_test(
    state: S<'_>,
    payee: String,
    memo: String,
    amount: finance_core::Money,
    account_id: AccountId,
) -> Res<rules::Applied> {
    run(&state, move |v| {
        Ok(rules::test_rules(
            v.conn(),
            &payee,
            &memo,
            amount,
            account_id,
        )?)
    })
    .await
}

// ------------------------------------------------------------- debt and loans

#[tauri::command]
pub async fn loan_terms_get(state: S<'_>, account_id: AccountId) -> Res<Option<loans::LoanTerms>> {
    run(&state, move |v| Ok(loans::get_terms(v.conn(), account_id)?)).await
}
#[tauri::command]
pub async fn loan_terms_set(state: S<'_>, terms: loans::LoanTerms) -> Res<()> {
    run(&state, move |v| Ok(loans::set_terms(v.conn(), &terms)?)).await
}
#[tauri::command]
pub async fn loan_terms_delete(state: S<'_>, account_id: AccountId) -> Res<()> {
    run(&state, move |v| {
        Ok(loans::delete_terms(v.conn(), account_id)?)
    })
    .await
}
#[tauri::command]
pub async fn loan_project(
    state: S<'_>,
    account_id: AccountId,
    today: String,
    extra: Option<finance_core::Money>,
) -> Res<loans::LoanProjection> {
    run(&state, move |v| {
        Ok(loans::project(v.conn(), account_id, &today, extra)?)
    })
    .await
}
#[tauri::command]
pub async fn loan_next_payment(state: S<'_>, account_id: AccountId) -> Res<loans::PaymentSplit> {
    run(&state, move |v| {
        Ok(loans::next_payment_split(v.conn(), account_id)?)
    })
    .await
}
/// Pure calculator; touches no data, but still requires an unlocked vault like everything else.
#[tauri::command]
pub async fn loan_quote(state: S<'_>, request: loans::QuoteRequest) -> Res<loans::Amortization> {
    run(&state, move |_| Ok(loans::quote(&request)?)).await
}
#[tauri::command]
pub async fn debts_overview(state: S<'_>) -> Res<Vec<loans::DebtRow>> {
    run(&state, |v| Ok(loans::debts_overview(v.conn())?)).await
}
#[tauri::command]
pub async fn debt_plan(state: S<'_>, request: loans::PlanRequest) -> Res<loans::PlanComparison> {
    run(&state, move |_| Ok(loans::plan(&request)?)).await
}

// ------------------------------------------------- valuations and net worth

#[tauri::command]
pub async fn assets_overview(state: S<'_>) -> Res<Vec<valuation::AssetRow>> {
    run(&state, |v| Ok(valuation::assets_overview(v.conn())?)).await
}
#[tauri::command]
pub async fn valuations_list(
    state: S<'_>,
    account_id: AccountId,
) -> Res<Vec<valuation::Valuation>> {
    run(&state, move |v| Ok(valuation::list(v.conn(), account_id)?)).await
}
#[tauri::command]
pub async fn valuation_record(
    state: S<'_>,
    account_id: AccountId,
    date: String,
    value: finance_core::Money,
    note: String,
) -> Res<valuation::Valuation> {
    run(&state, move |v| {
        Ok(valuation::record(
            v.conn_mut(),
            account_id,
            &date,
            value,
            &note,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn valuation_void(state: S<'_>, valuation_id: i64, reason: String) -> Res<()> {
    run(&state, move |v| {
        Ok(valuation::void_latest(v.conn_mut(), valuation_id, &reason)?)
    })
    .await
}
#[tauri::command]
pub async fn net_worth_history(
    state: S<'_>,
    end_date: String,
    months: u32,
) -> Res<valuation::NetWorthHistory> {
    run(&state, move |v| {
        let cur = reporting_currency(v)?;
        Ok(valuation::net_worth_history(
            v.conn(),
            cur,
            &end_date,
            months,
        )?)
    })
    .await
}

// --------------------------------------------------------------- forecast

#[tauri::command]
pub async fn forecast_run(
    state: S<'_>,
    request: forecast::ForecastRequest,
) -> Res<forecast::Forecast> {
    run(&state, move |v| Ok(forecast::forecast(v.conn(), &request)?)).await
}

// ------------------------------------------------------------- investments

#[tauri::command]
pub async fn securities_list(state: S<'_>) -> Res<Vec<investments::Security>> {
    run(&state, |v| Ok(investments::list_securities(v.conn())?)).await
}
#[tauri::command]
pub async fn security_create(
    state: S<'_>,
    symbol: String,
    name: String,
    currency: String,
    kind: String,
) -> Res<i64> {
    let cur = self::currency(&currency)?;
    run(&state, move |v| {
        Ok(investments::create_security(
            v.conn(),
            &symbol,
            &name,
            cur,
            &kind,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn price_set(state: S<'_>, security_id: i64, date: String, price: String) -> Res<()> {
    run(&state, move |v| {
        Ok(investments::set_price(
            v.conn(),
            security_id,
            &date,
            &price,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn prices_list(state: S<'_>, security_id: i64) -> Res<Vec<investments::PricePoint>> {
    run(&state, move |v| {
        Ok(investments::list_prices(v.conn(), security_id)?)
    })
    .await
}
#[tauri::command]
pub async fn invest_buy(
    state: S<'_>,
    request: investments::TradeRequest,
) -> Res<investments::TradeResult> {
    run(&state, move |v| {
        Ok(investments::buy(v.conn_mut(), &request)?)
    })
    .await
}
#[tauri::command]
pub async fn invest_sell(
    state: S<'_>,
    request: investments::TradeRequest,
) -> Res<investments::TradeResult> {
    run(&state, move |v| {
        Ok(investments::sell(v.conn_mut(), &request)?)
    })
    .await
}
#[tauri::command]
pub async fn invest_void(state: S<'_>, txn_id: i64, reason: String) -> Res<()> {
    run(&state, move |v| {
        Ok(investments::void_last_trade(v.conn_mut(), txn_id, &reason)?)
    })
    .await
}
#[tauri::command]
pub async fn portfolio(state: S<'_>, as_of: String) -> Res<investments::Portfolio> {
    run(&state, move |v| {
        Ok(investments::portfolio(v.conn(), &as_of)?)
    })
    .await
}
#[tauri::command]
pub async fn invest_trades(state: S<'_>, holding_id: Option<i64>) -> Res<Vec<investments::Trade>> {
    run(&state, move |v| {
        Ok(investments::trades(v.conn(), holding_id)?)
    })
    .await
}
#[tauri::command]
pub async fn invest_lots(state: S<'_>, holding_id: i64) -> Res<Vec<investments::LotRow>> {
    run(&state, move |v| {
        Ok(investments::lots(v.conn(), holding_id)?)
    })
    .await
}
#[tauri::command]
pub async fn invest_mark(state: S<'_>, as_of: String) -> Res<Vec<investments::MarkResult>> {
    run(&state, move |v| {
        Ok(investments::mark_to_market(v.conn_mut(), &as_of)?)
    })
    .await
}

// ------------------------------------------------------------- retirement

#[tauri::command]
pub async fn retirement_run(
    state: S<'_>,
    scenario: retirement::Scenario,
) -> Res<retirement::Analysis> {
    run(&state, move |_| Ok(retirement::analyze(&scenario)?)).await
}
#[tauri::command]
pub async fn retirement_defaults(state: S<'_>, today: String) -> Res<retirement::Defaults> {
    run(&state, move |v| {
        let cur = reporting_currency(v)?;
        Ok(retirement::defaults(v.conn(), cur, &today)?)
    })
    .await
}
#[tauri::command]
pub async fn retirement_saved_list(state: S<'_>) -> Res<Vec<retirement::SavedScenario>> {
    run(&state, |v| Ok(retirement::list(v.conn())?)).await
}
#[tauri::command]
pub async fn retirement_save(
    state: S<'_>,
    name: String,
    scenario: retirement::Scenario,
) -> Res<i64> {
    run(&state, move |v| {
        Ok(retirement::save(v.conn(), &name, &scenario)?)
    })
    .await
}
#[tauri::command]
pub async fn retirement_delete(state: S<'_>, id: i64) -> Res<()> {
    run(&state, move |v| Ok(retirement::delete(v.conn(), id)?)).await
}

// ---------------------------------------------------------------- business

#[tauri::command]
pub async fn business_profile_get(state: S<'_>) -> Res<business::BusinessProfile> {
    run(&state, |v| Ok(business::get_profile(v.conn())?)).await
}
#[tauri::command]
pub async fn business_profile_set(state: S<'_>, profile: business::BusinessProfile) -> Res<()> {
    run(&state, move |v| {
        Ok(business::set_profile(v.conn(), &profile)?)
    })
    .await
}
#[tauri::command]
pub async fn clients_list(state: S<'_>, include_archived: bool) -> Res<Vec<business::Client>> {
    run(&state, move |v| {
        Ok(business::list_clients(v.conn(), include_archived)?)
    })
    .await
}
#[tauri::command]
pub async fn client_create(state: S<'_>, input: business::ClientInput) -> Res<i64> {
    run(&state, move |v| {
        Ok(business::create_client(v.conn(), &input)?)
    })
    .await
}
#[tauri::command]
pub async fn client_update(state: S<'_>, id: i64, input: business::ClientInput) -> Res<()> {
    run(&state, move |v| {
        Ok(business::update_client(v.conn(), id, &input)?)
    })
    .await
}
#[tauri::command]
pub async fn client_archive(state: S<'_>, id: i64, archived: bool) -> Res<()> {
    run(&state, move |v| {
        Ok(business::set_client_archived(v.conn(), id, archived)?)
    })
    .await
}
#[tauri::command]
pub async fn tax_rates_list(state: S<'_>, include_archived: bool) -> Res<Vec<business::TaxRate>> {
    run(&state, move |v| {
        Ok(business::list_tax_rates(v.conn(), include_archived)?)
    })
    .await
}
#[tauri::command]
pub async fn tax_rate_create(state: S<'_>, name: String, rate: String) -> Res<i64> {
    run(&state, move |v| {
        Ok(business::create_tax_rate(v.conn(), &name, &rate)?)
    })
    .await
}
#[tauri::command]
pub async fn tax_rate_archive(state: S<'_>, id: i64, archived: bool) -> Res<()> {
    run(&state, move |v| {
        Ok(business::set_tax_rate_archived(v.conn(), id, archived)?)
    })
    .await
}

#[tauri::command]
pub async fn invoices_list(
    state: S<'_>,
    filter: invoicing::ListFilter,
    today: String,
) -> Res<Vec<invoicing::InvoiceRow>> {
    run(&state, move |v| {
        Ok(invoicing::list(v.conn(), &filter, &today)?)
    })
    .await
}
#[tauri::command]
pub async fn invoice_get(state: S<'_>, id: i64, today: String) -> Res<invoicing::InvoiceDetail> {
    run(&state, move |v| Ok(invoicing::get(v.conn(), id, &today)?)).await
}
#[tauri::command]
pub async fn invoice_preview_totals(
    state: S<'_>,
    currency: String,
    lines: Vec<invoicing::LineInput>,
) -> Res<invoicing::Totals> {
    let cur = self::currency(&currency)?;
    run(&state, move |_| Ok(invoicing::compute_totals(cur, &lines)?)).await
}
#[tauri::command]
pub async fn invoice_draft_create(state: S<'_>, input: invoicing::DraftInput) -> Res<i64> {
    run(&state, move |v| {
        Ok(invoicing::create_draft(v.conn_mut(), &input)?)
    })
    .await
}
#[tauri::command]
pub async fn invoice_draft_update(state: S<'_>, id: i64, input: invoicing::DraftInput) -> Res<()> {
    run(&state, move |v| {
        Ok(invoicing::update_draft(v.conn_mut(), id, &input)?)
    })
    .await
}
#[tauri::command]
pub async fn invoice_draft_delete(state: S<'_>, id: i64) -> Res<()> {
    run(&state, move |v| {
        Ok(invoicing::delete_draft(v.conn_mut(), id)?)
    })
    .await
}
#[tauri::command]
pub async fn invoice_issue(state: S<'_>, id: i64, today: String) -> Res<invoicing::InvoiceDetail> {
    run(&state, move |v| {
        Ok(invoicing::issue(v.conn_mut(), id, &today)?)
    })
    .await
}
#[tauri::command]
pub async fn invoice_payment(
    state: S<'_>,
    input: invoicing::PaymentInput,
    today: String,
) -> Res<invoicing::InvoiceDetail> {
    run(&state, move |v| {
        Ok(invoicing::record_payment(v.conn_mut(), &input, &today)?)
    })
    .await
}
#[tauri::command]
pub async fn invoice_payment_void(
    state: S<'_>,
    payment_id: i64,
    reason: String,
    today: String,
) -> Res<invoicing::InvoiceDetail> {
    run(&state, move |v| {
        Ok(invoicing::void_payment(
            v.conn_mut(),
            payment_id,
            &reason,
            &today,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn invoice_void(
    state: S<'_>,
    id: i64,
    reason: String,
    today: String,
) -> Res<invoicing::InvoiceDetail> {
    run(&state, move |v| {
        Ok(invoicing::void_invoice(v.conn_mut(), id, &reason, &today)?)
    })
    .await
}

/// Writes a self-contained printable invoice to a file the user picks (dialog opened from Rust).
#[tauri::command]
pub async fn invoice_export_html<R: Runtime>(
    app: AppHandle<R>,
    state: S<'_>,
    id: i64,
    today: String,
) -> Res<Option<String>> {
    let html = run(&state, move |v| Ok(invoicing::html(v.conn(), id, &today)?)).await?;
    let Some(path) = choose_file(app, FileKind::SaveInvoiceHtml).await? else {
        return Ok(None);
    };
    let mut path = PathBuf::from(path);
    if path.extension().and_then(|e| e.to_str()) != Some("html") {
        path.set_extension("html");
    }
    std::fs::write(&path, html)?;
    Ok(Some(path.display().to_string()))
}

#[tauri::command]
pub async fn business_pnl(state: S<'_>, from: String, to: String) -> Res<business_reports::Pnl> {
    run(&state, move |v| {
        let cur = reporting_currency(v)?;
        Ok(business_reports::profit_and_loss(
            v.conn(),
            cur,
            &from,
            &to,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn business_aging(state: S<'_>, today: String) -> Res<business_reports::Aging> {
    run(&state, move |v| {
        Ok(business_reports::receivables_aging(v.conn(), &today)?)
    })
    .await
}
#[tauri::command]
pub async fn business_sales_tax(
    state: S<'_>,
    from: String,
    to: String,
    today: String,
) -> Res<business_reports::SalesTaxSummary> {
    run(&state, move |v| {
        Ok(business_reports::sales_tax_summary(
            v.conn(),
            &from,
            &to,
            &today,
        )?)
    })
    .await
}
#[tauri::command]
pub async fn business_tax_summary(
    state: S<'_>,
    from: String,
    to: String,
) -> Res<business_reports::TaxSummary> {
    run(&state, move |v| {
        let cur = reporting_currency(v)?;
        Ok(business_reports::tax_summary(v.conn(), cur, &from, &to)?)
    })
    .await
}
#[tauri::command]
pub async fn business_tax_labels(state: S<'_>) -> Res<Vec<business_reports::TaxLabelRow>> {
    run(&state, |v| Ok(business_reports::list_tax_labels(v.conn())?)).await
}
#[tauri::command]
pub async fn business_tax_label_set(
    state: S<'_>,
    category_id: AccountId,
    label: Option<String>,
) -> Res<()> {
    run(&state, move |v| {
        Ok(business_reports::set_tax_label(
            v.conn(),
            category_id,
            label.as_deref(),
        )?)
    })
    .await
}
#[tauri::command]
pub async fn business_overview(state: S<'_>, today: String) -> Res<business_reports::Overview> {
    run(&state, move |v| {
        let cur = reporting_currency(v)?;
        Ok(business_reports::overview(v.conn(), cur, &today)?)
    })
    .await
}
#[tauri::command]
pub async fn business_fiscal_year(state: S<'_>, date: String) -> Res<business_reports::FiscalYear> {
    run(&state, move |v| {
        Ok(business_reports::fiscal_year(v.conn(), &date)?)
    })
    .await
}

/// Accountant workbook (multi-sheet XLSX) for a period; the save dialog is opened from Rust.
#[tauri::command]
pub async fn accountant_export_xlsx<R: Runtime>(
    app: AppHandle<R>,
    state: S<'_>,
    from: String,
    to: String,
    today: String,
) -> Res<Option<String>> {
    let bytes = run(&state, move |v| {
        let cur = reporting_currency(v)?;
        Ok(accountant::workbook(v.conn(), cur, &from, &to, &today)?)
    })
    .await?;
    let Some(path) = choose_file(app, FileKind::SaveAccountantXlsx).await? else {
        return Ok(None);
    };
    let mut path = PathBuf::from(path);
    if path.extension().and_then(|e| e.to_str()) != Some("xlsx") {
        path.set_extension("xlsx");
    }
    std::fs::write(&path, bytes)?;
    Ok(Some(path.display().to_string()))
}
#[tauri::command]
pub async fn accountant_export_csv<R: Runtime>(
    app: AppHandle<R>,
    state: S<'_>,
    from: String,
    to: String,
) -> Res<Option<String>> {
    let csv = run(&state, move |v| {
        Ok(accountant::general_ledger_csv(v.conn(), &from, &to)?)
    })
    .await?;
    let Some(path) = choose_file(app, FileKind::SaveLedgerCsv).await? else {
        return Ok(None);
    };
    let mut path = PathBuf::from(path);
    if path.extension().and_then(|e| e.to_str()) != Some("csv") {
        path.set_extension("csv");
    }
    std::fs::write(&path, csv)?;
    Ok(Some(path.display().to_string()))
}

// ----------------------------------------------------------------- backups

#[derive(Serialize)]
pub struct BackupDone {
    path: String,
    created_at: String,
    size_bytes: u64,
    schema_version: i64,
}

#[tauri::command]
pub async fn backup_create(state: S<'_>, dest: Option<String>) -> Res<BackupDone> {
    run(&state, move |v| {
        let dest = match dest {
            Some(d) => with_ext(&d, "lfbackup")?,
            None => {
                let dir = setting(v.conn(), "backup_dir")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| default_backup_dir(v));
                std::fs::create_dir_all(&dir)?;
                dir.join(database::backup_file_name())
            }
        };
        let info = v.create_backup(&dest)?;
        put_setting(v.conn(), "last_backup_at", &database::now_rfc3339())?;
        let size = std::fs::metadata(&info.path)?.len();
        Ok(BackupDone {
            path: info.path.display().to_string(),
            created_at: info.manifest.created_at,
            size_bytes: size,
            schema_version: info.manifest.schema_version,
        })
    })
    .await
}

/// Works while locked: previews a backup without touching any vault.
#[tauri::command]
pub async fn backup_preview(path: String, passphrase: String) -> Res<database::BackupPreview> {
    blocking(move || {
        Ok(database::preview_backup(
            &with_ext(&path, "lfbackup")?,
            &Passphrase::unchecked(passphrase),
        )?)
    })
    .await
}

/// Restores into a NEW vault file (or, with `replace_existing`, renames the old one aside).
#[tauri::command]
pub async fn backup_restore(
    state: S<'_>,
    path: String,
    passphrase: String,
    dest: String,
    replace_existing: bool,
) -> Res<()> {
    let s = Arc::clone(state.inner());
    blocking(move || {
        let dest = with_ext(&dest, "lfvault")?;
        if replace_existing {
            s.lock(); // never replace a vault that is open
        }
        database::restore_backup(
            &with_ext(&path, "lfbackup")?,
            &Passphrase::unchecked(passphrase),
            &dest,
            replace_existing,
        )?;
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_must_be_absolute_with_the_right_extension() {
        assert!(with_ext("/tmp/a.lfvault", "lfvault").is_ok());
        for bad in [
            "relative.lfvault",
            "/tmp/a.db",
            "/tmp/a.lfvault.exe",
            "/tmp/a",
            "",
            "../x.lfvault",
        ] {
            assert!(with_ext(bad, "lfvault").is_err(), "{bad}");
        }
        assert!(with_ext("/tmp/a.lfvault", "lfbackup").is_err());
    }

    #[test]
    fn only_whitelisted_settings_are_reachable() {
        assert!(SETTING_KEYS.contains(&"autolock_minutes"));
        for forbidden in [
            "passphrase",
            "key",
            "reporting_currency",
            "schema_version",
            "",
        ] {
            assert!(!SETTING_KEYS.contains(&forbidden));
        }
    }

    #[test]
    fn errors_map_to_stable_codes() {
        assert_eq!(
            CmdError::from(database::DbError::WrongPassphrase).code,
            "wrong_passphrase"
        );
        assert_eq!(
            CmdError::from(ledger::LedgerError::Protected("x".into())).code,
            "protected"
        );
        assert_eq!(
            CmdError::from(ledger::LedgerError::Unbalanced {
                currency: "USD".into(),
                diff_minor: 1
            })
            .code,
            "unbalanced"
        );
    }
}
