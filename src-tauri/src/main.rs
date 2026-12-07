#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(clippy::expect_used)]

mod commands;
mod error;
mod state;

use state::AppState;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, Manager};

/// The complete IPC surface. A macro (not a fn) so the same list serves the real app and the mock-runtime tests.
macro_rules! handler {
    () => {
        tauri::generate_handler![
            crate::commands::app_info,
            crate::commands::touch_activity,
            crate::commands::choose_file,
            crate::commands::recent_vaults,
            crate::commands::vault_create,
            crate::commands::vault_open,
            crate::commands::demo_open,
            crate::commands::vault_lock,
            crate::commands::vault_workspace,
            crate::commands::vault_change_passphrase,
            crate::commands::vault_integrity_check,
            crate::commands::settings_get,
            crate::commands::settings_set,
            crate::commands::accounts_overview,
            crate::commands::account_create,
            crate::commands::account_update,
            crate::commands::account_set_archived,
            crate::commands::categories_list,
            crate::commands::category_create,
            crate::commands::category_merge,
            crate::commands::payees_list,
            crate::commands::payee_merge,
            crate::commands::tags_list,
            crate::commands::tx_expense,
            crate::commands::tx_income,
            crate::commands::tx_refund,
            crate::commands::tx_transfer,
            crate::commands::tx_fx_transfer,
            crate::commands::tx_loan_payment,
            crate::commands::tx_adjustment,
            crate::commands::tx_update_categorized,
            crate::commands::tx_update_transfer,
            crate::commands::tx_get,
            crate::commands::tx_replace,
            crate::commands::tx_void,
            crate::commands::posting_set_status,
            crate::commands::register_page,
            crate::commands::dashboard,
            crate::commands::currencies_list,
            crate::commands::rate_set,
            crate::commands::budgets_list,
            crate::commands::budget_create,
            crate::commands::budget_update,
            crate::commands::budget_planner,
            crate::commands::budget_set_allocation,
            crate::commands::budget_transfer,
            crate::commands::budget_copy_period,
            crate::commands::budget_suggest,
            crate::commands::category_bucket_set,
            crate::commands::bills_overview,
            crate::commands::schedules_list,
            crate::commands::schedule_create,
            crate::commands::schedule_update,
            crate::commands::schedule_set_status,
            crate::commands::schedule_price_change,
            crate::commands::occurrence_confirm,
            crate::commands::occurrence_skip,
            crate::commands::occurrence_snooze,
            crate::commands::subscriptions_summary,
            crate::commands::recurring_detect,
            crate::commands::goals_list,
            crate::commands::goal_create,
            crate::commands::goal_update,
            crate::commands::goal_allocate,
            crate::commands::goal_events,
            crate::commands::goal_project,
            crate::commands::recon_start,
            crate::commands::recon_view,
            crate::commands::recon_select,
            crate::commands::recon_complete,
            crate::commands::recon_reopen,
            crate::commands::recon_cancel,
            crate::commands::recon_history,
            crate::commands::recon_open_session,
            crate::commands::recon_status,
            crate::commands::report_kinds,
            crate::commands::report_run,
            crate::commands::report_drill,
            crate::commands::report_saved_list,
            crate::commands::report_save,
            crate::commands::report_saved_delete,
            crate::commands::report_export,
            crate::commands::backup_create,
            crate::commands::backup_preview,
            crate::commands::backup_restore,
            crate::commands::import_inspect,
            crate::commands::import_preview_csv,
            crate::commands::import_stage,
            crate::commands::import_batches,
            crate::commands::import_batch_get,
            crate::commands::import_rows,
            crate::commands::import_set_decision,
            crate::commands::import_set_row,
            crate::commands::import_set_category,
            crate::commands::import_commit,
            crate::commands::import_discard,
            crate::commands::import_rollback,
            crate::commands::import_profiles,
            crate::commands::import_profile_save,
            crate::commands::import_profile_delete,
            crate::commands::rules_list,
            crate::commands::rule_create,
            crate::commands::rule_update,
            crate::commands::rule_delete,
            crate::commands::rule_test,
            crate::commands::loan_terms_get,
            crate::commands::loan_terms_set,
            crate::commands::loan_terms_delete,
            crate::commands::loan_project,
            crate::commands::loan_next_payment,
            crate::commands::loan_quote,
            crate::commands::debts_overview,
            crate::commands::debt_plan,
            crate::commands::assets_overview,
            crate::commands::valuations_list,
            crate::commands::valuation_record,
            crate::commands::valuation_void,
            crate::commands::net_worth_history,
            crate::commands::forecast_run,
            crate::commands::securities_list,
            crate::commands::security_create,
            crate::commands::price_set,
            crate::commands::prices_list,
            crate::commands::invest_buy,
            crate::commands::invest_sell,
            crate::commands::invest_void,
            crate::commands::portfolio,
            crate::commands::invest_trades,
            crate::commands::invest_lots,
            crate::commands::invest_mark,
            crate::commands::retirement_run,
            crate::commands::retirement_defaults,
            crate::commands::retirement_saved_list,
            crate::commands::retirement_save,
            crate::commands::retirement_delete,
            crate::commands::business_profile_get,
            crate::commands::business_profile_set,
            crate::commands::clients_list,
            crate::commands::client_create,
            crate::commands::client_update,
            crate::commands::client_archive,
            crate::commands::tax_rates_list,
            crate::commands::tax_rate_create,
            crate::commands::tax_rate_archive,
            crate::commands::invoices_list,
            crate::commands::invoice_get,
            crate::commands::invoice_preview_totals,
            crate::commands::invoice_draft_create,
            crate::commands::invoice_draft_update,
            crate::commands::invoice_draft_delete,
            crate::commands::invoice_issue,
            crate::commands::invoice_payment,
            crate::commands::invoice_payment_void,
            crate::commands::invoice_void,
            crate::commands::invoice_export_html,
            crate::commands::business_pnl,
            crate::commands::business_aging,
            crate::commands::business_sales_tax,
            crate::commands::business_tax_summary,
            crate::commands::business_tax_labels,
            crate::commands::business_tax_label_set,
            crate::commands::business_overview,
            crate::commands::business_fiscal_year,
            crate::commands::accountant_export_xlsx,
            crate::commands::accountant_export_csv,
        ]
    };
}

fn main() {
    let t0 = std::time::Instant::now();
    let state = Arc::new(AppState::new());
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_page_load(move |_, payload| {
            // Opt-in startup measurement: LEDGERFLOW_STARTUP_LOG=1 (prints to stderr only).
            if std::env::var_os("LEDGERFLOW_STARTUP_LOG").is_some() {
                eprintln!(
                    "startup: page {:?} at {} ms",
                    payload.event(),
                    t0.elapsed().as_millis()
                );
            }
        })
        .manage(Arc::clone(&state))
        .setup(move |app| {
            if let Ok(dir) = app.path().app_data_dir() {
                if let Ok(mut d) = state.data_dir.lock() {
                    *d = dir;
                }
            }
            // Inactivity auto-lock: drops the vault (closes DB, zeroizes passphrase).
            let handle = app.handle().clone();
            let s = Arc::clone(&state);
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(5));
                let mins = s.autolock_minutes();
                if mins > 0 && s.is_unlocked() && s.idle_minutes() >= mins && s.lock() {
                    let _ = handle.emit("vault-locked", "inactivity");
                }
            });
            Ok(())
        })
        .invoke_handler(handler!())
        .run(tauri::generate_context!())
        .expect("error while running LedgerFlow");
}

#[cfg(test)]
mod ipc_tests;
