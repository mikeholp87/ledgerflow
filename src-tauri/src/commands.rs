//! Typed IPC surface. No generic SQL, shell or filesystem access is exposed.
//! Every command validates its input; all financial rules live in `ledger`.

use crate::error::CmdError;
use crate::state::AppState;
use database::{Passphrase, Vault, WorkspaceInit};
use finance_core::{Currency, Decimal};
use ledger::{accounts, balances, journal, rates, register, tx};
use ledger::{AccountId, AccountKind, EntryId, NewEntry, Status};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, State};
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
}

/// File dialogs are opened from Rust so the webview never needs fs permissions.
#[tauri::command]
pub async fn choose_file(app: AppHandle, kind: FileKind) -> Res<Option<String>> {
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
