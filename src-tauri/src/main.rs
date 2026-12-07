#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(clippy::expect_used)]

mod commands;
mod error;
mod state;

use state::AppState;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, Manager};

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
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::touch_activity,
            commands::choose_file,
            commands::recent_vaults,
            commands::vault_create,
            commands::vault_open,
            commands::demo_open,
            commands::vault_lock,
            commands::vault_workspace,
            commands::vault_change_passphrase,
            commands::vault_integrity_check,
            commands::settings_get,
            commands::settings_set,
            commands::accounts_overview,
            commands::account_create,
            commands::account_update,
            commands::account_set_archived,
            commands::categories_list,
            commands::category_create,
            commands::category_merge,
            commands::payees_list,
            commands::payee_merge,
            commands::tags_list,
            commands::tx_expense,
            commands::tx_income,
            commands::tx_refund,
            commands::tx_transfer,
            commands::tx_fx_transfer,
            commands::tx_loan_payment,
            commands::tx_adjustment,
            commands::tx_update_categorized,
            commands::tx_update_transfer,
            commands::tx_get,
            commands::tx_replace,
            commands::tx_void,
            commands::posting_set_status,
            commands::register_page,
            commands::dashboard,
            commands::currencies_list,
            commands::rate_set,
            commands::backup_create,
            commands::backup_preview,
            commands::backup_restore,
        ])
        .run(tauri::generate_context!())
        .expect("error while running LedgerFlow");
}
