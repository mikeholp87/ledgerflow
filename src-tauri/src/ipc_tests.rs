//! End-to-end IPC tests: real command layer + real encrypted vault, driven through Tauri's mock
//! runtime with the same camelCase argument names the TypeScript client uses (src/lib/ipc.ts).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use crate::state::AppState;
use serde_json::{json, Value};
use std::sync::Arc;
use tauri::test::{get_ipc_response, mock_builder, MockRuntime};
use tauri::webview::InvokeRequest;
use tauri::{
    ipc::{CallbackFn, InvokeBody},
    App, WebviewWindow, WebviewWindowBuilder,
};

struct Harness {
    _app: App<MockRuntime>,
    win: WebviewWindow<MockRuntime>,
    _dir: tempfile::TempDir,
}

fn harness() -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(AppState::new());
    *state.data_dir.lock().unwrap() = dir.path().to_path_buf();
    let app = mock_builder()
        .manage(state)
        .invoke_handler(handler!())
        .build(tauri::generate_context!())
        .unwrap();
    let win = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    Harness {
        _app: app,
        win,
        _dir: dir,
    }
}

impl Harness {
    fn call(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        get_ipc_response(
            &self.win,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<Value>().unwrap_or(Value::Null))
    }
    fn ok(&self, cmd: &str, args: Value) -> Value {
        self.call(cmd, args)
            .unwrap_or_else(|e| panic!("{cmd} failed: {e}"))
    }
}

fn today() -> String {
    let d = time::OffsetDateTime::now_utc().date();
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}
fn money(minor: i64) -> Value {
    json!({"currency": "USD", "minor": minor.to_string()})
}

#[test]
fn locked_vault_fails_closed_and_errors_have_stable_codes() {
    let h = harness();
    let e = h
        .call("budgets_list", json!({"includeArchived": false}))
        .unwrap_err();
    assert_eq!(e["code"], "locked", "{e}");
    let e = h
        .call(
            "vault_open",
            json!({"path": "/nonexistent/x.lfvault", "passphrase": "x"}),
        )
        .unwrap_err();
    assert_eq!(e["code"], "database", "{e}");
    assert!(e["message"].as_str().unwrap().contains("vault not found"));
    let e = h
        .call(
            "vault_open",
            json!({"path": "relative.lfvault", "passphrase": "x"}),
        )
        .unwrap_err();
    assert_eq!(e["code"], "validation", "{e}");
    // unexpected fields are rejected on vault creation
    let e = h
        .call("vault_create", json!({"args": {"path": "/tmp/x.lfvault", "passphrase": "x", "name": "n", "reporting_currency": "USD", "country": "", "date_format": "YYYY-MM-DD",
            "fiscal_year_start_month": 1, "budgeting_method": "category", "profile": "personal", "first_account": null, "sql": "DROP TABLE accounts"}}))
        .unwrap_err();
    assert!(e.to_string().contains("unknown field"), "{e}");
    // whitelisted settings only
    h.ok("demo_open", json!({}));
    let e = h
        .call(
            "settings_set",
            json!({"key": "reporting_currency", "value": "EUR"}),
        )
        .unwrap_err();
    assert_eq!(e["code"], "validation");
    h.ok("vault_lock", json!({}));
    assert_eq!(
        h.call("accounts_overview", json!({"includeArchived": false}))
            .unwrap_err()["code"],
        "locked"
    );
}

#[test]
fn phase2_commands_round_trip_with_the_typescript_argument_names() {
    let h = harness();
    let u = h.ok("demo_open", json!({}));
    assert_eq!(u["workspace"]["is_demo"], true);
    let t = today();

    // budgets
    let budgets = h.ok("budgets_list", json!({"includeArchived": false}));
    let b = budgets[0]["id"].as_i64().unwrap();
    let ym = &t[..7];
    let p = h.ok(
        "budget_planner",
        json!({"budgetId": b, "periodKey": ym, "today": t}),
    );
    let housing = p["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Housing")
        .unwrap()
        .clone();
    let hid = housing["category_id"].as_i64().unwrap();
    h.ok("budget_set_allocation", json!({"budgetId": b, "categoryId": hid, "periodKey": ym, "planned": money(123_456), "percent": null, "today": t}));
    let p = h.ok(
        "budget_planner",
        json!({"budgetId": b, "periodKey": ym, "today": t}),
    );
    let planned = p["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Housing")
        .unwrap()["planned"]["minor"]
        .clone();
    assert_eq!(planned, "123456");
    let e = h.call("budget_set_allocation", json!({"budgetId": b, "categoryId": hid, "periodKey": "2026-13", "planned": money(1), "percent": null, "today": t})).unwrap_err();
    assert_eq!(e["code"], "validation");
    assert!(h
        .ok(
            "budget_suggest",
            json!({"budgetId": b, "periodKey": ym, "lookback": 3})
        )
        .is_array());
    h.ok(
        "budget_update",
        json!({"id": b, "patch": {"method": "envelope"}}),
    );
    assert_eq!(
        h.ok("budgets_list", json!({"includeArchived": false}))[0]["method"],
        "envelope"
    );
    h.ok(
        "budget_update",
        json!({"id": b, "patch": {"method": "category"}}),
    );

    // bills: drafts are not payments; confirm posts once
    let from = "2020-01-01";
    let occ = h.ok(
        "bills_overview",
        json!({"from": from, "to": "2099-01-01", "today": t}),
    );
    let rent = occ
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "Rent" && o["status"] == "pending")
        .unwrap()
        .clone();
    let id = rent["id"].as_i64().unwrap();
    let entry = h.ok(
        "occurrence_confirm",
        json!({"id": id, "date": null, "amount": null}),
    );
    assert!(entry.as_i64().unwrap() > 0);
    assert_eq!(
        h.call(
            "occurrence_confirm",
            json!({"id": id, "date": null, "amount": null})
        )
        .unwrap_err()["code"],
        "validation"
    );
    assert!(
        h.ok("schedules_list", json!({"includeCancelled": false}))
            .as_array()
            .unwrap()
            .len()
            >= 5
    );
    let subs = h.ok("subscriptions_summary", json!({"today": t}));
    assert!(subs["rows"].as_array().unwrap().len() >= 4);
    assert!(h.ok("recurring_detect", json!({"today": t})).is_array());

    // goals
    let goals = h.ok("goals_list", json!({"today": t}));
    assert_eq!(goals.as_array().unwrap().len(), 2);
    let proj = h.ok("goal_project", json!({"target": money(120_000), "current": money(0), "monthly": money(10_000), "annualRatePct": "0", "months": 24}));
    assert_eq!(proj["months_to_target"], 12);
    assert_eq!(h.call("goal_project", json!({"target": money(1), "current": money(0), "monthly": money(1), "annualRatePct": "abc", "months": 1})).unwrap_err()["code"], "validation");

    // reconciliation
    let acc = h.ok("accounts_overview", json!({"includeArchived": false}));
    let chk = acc["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "Everyday Checking")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    assert_eq!(
        h.ok("recon_history", json!({"accountId": chk}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(h
        .ok("recon_open_session", json!({"accountId": chk}))
        .is_null());
    assert!(h
        .ok("recon_status", json!({"today": t, "staleDays": 45}))
        .is_array());
    let err = h.call("recon_start", json!({"accountId": chk, "statementDate": "2000-01-31", "opening": money(0), "closing": money(0)})).unwrap_err();
    assert_eq!(
        err["code"], "validation",
        "date must follow the last reconciled statement: {err}"
    );

    // reports
    let kinds = h.ok("report_kinds", json!({}));
    assert_eq!(kinds.as_array().unwrap().len(), 8);
    let req = json!({"kind": "income_expense", "from": "2025-12-01", "to": t, "filters": {"accounts": [], "categories": [], "payees": [], "tags": [], "classification": null, "status": null}, "budget_id": null, "period_key": null});
    let rep = h.ok("report_run", json!({"request": req}));
    assert_eq!(rep["meta"]["reporting_currency"], "USD");
    let row = rep["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["cells"][0]["v"] == "Housing")
        .unwrap()
        .clone();
    let drill = h.ok(
        "report_drill",
        json!({"request": req, "drill": row["drill"]}),
    );
    assert!(!drill.as_array().unwrap().is_empty());
    let id = h.ok("report_save", json!({"name": "Mine", "request": req}));
    assert!(id.as_i64().unwrap() > 0);
    assert_eq!(
        h.ok("report_saved_list", json!({}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let mut bad = req.clone();
    bad["kind"] = json!("nope");
    assert_eq!(
        h.call("report_run", json!({ "request": bad })).unwrap_err()["code"],
        "validation"
    );

    // integrity check still clean after all of the above
    assert_eq!(h.ok("vault_integrity_check", json!({})), json!([]));
}
