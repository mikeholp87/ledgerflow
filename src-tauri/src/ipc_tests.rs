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

#[test]
fn phase3_import_and_rules_commands_round_trip_with_the_typescript_argument_names() {
    let h = harness();
    h.ok("demo_open", json!({}));
    let acc = h.ok("accounts_overview", json!({"includeArchived": false}));
    let chk = acc["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "Everyday Checking")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let cats = h.ok("categories_list", json!({"includeArchived": false}));
    let food = cats
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "Food and groceries")
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    // a synthetic statement on disk (the webview only ever passes a path chosen in a Rust dialog)
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("stmt.ofx");
    std::fs::write(&f, "OFXHEADER:100\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>USD\n<BANKTRANLIST>\n\
        <STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20240305<TRNAMT>-4.50<FITID>IPC-1<NAME>IPC COFFEE</STMTTRN>\n\
        <STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20240305<TRNAMT>-4.50<FITID>IPC-2<NAME>IPC COFFEE</STMTTRN>\n\
        </BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>\n").unwrap();
    let path = f.display().to_string();

    // path validation
    for bad in ["relative.ofx", "/etc/passwd", "/tmp"] {
        let e = h
            .call("import_inspect", json!({"path": bad, "options": null}))
            .unwrap_err();
        assert_eq!(e["code"], "validation", "{bad}: {e}");
    }
    let ins = h.ok("import_inspect", json!({"path": path, "options": null}));
    assert_eq!(ins["format"], "ofx");
    assert_eq!(ins["statements"][0]["transactions"], 2);
    assert_eq!(ins["statements"][0]["account_ref"], "");

    // a rule that categorises, then stage
    let rule = json!({"name": "Coffee", "priority": 10, "enabled": true,
        "conditions": [{"field": "payee", "op": "contains", "value": "coffee"}],
        "actions": {"set_category": food, "set_payee": "Corner Coffee", "add_tags": ["ipc"], "set_classification": null, "transfer_account": null}});
    let rid = h
        .ok("rule_create", json!({"input": rule}))
        .as_i64()
        .unwrap();
    assert_eq!(h.ok("rules_list", json!({})).as_array().unwrap().len(), 1);
    let hit = h.ok(
        "rule_test",
        json!({"payee": "big coffee", "memo": "", "amount": money(-450), "accountId": chk}),
    );
    assert_eq!(hit["category"], food);
    let mut bad_rule = rule.clone();
    bad_rule["conditions"] = json!([]);
    assert_eq!(
        h.call("rule_create", json!({"input": bad_rule}))
            .unwrap_err()["code"],
        "validation"
    );
    let mut upd = rule.clone();
    upd["enabled"] = json!(true);
    upd["name"] = json!("Coffee v2");
    h.ok("rule_update", json!({"id": rid, "input": upd}));

    let st = h.ok(
        "import_stage",
        json!({"request": {"path": path, "account_id": chk, "statement_index": 0,
        "csv_mapping": null, "date_format": null, "amount_style": null}}),
    );
    let batch = st["batch_id"].as_i64().unwrap();
    let rows = h.ok(
        "import_rows",
        json!({"batchId": batch, "status": null, "offset": 0, "limit": 100}),
    );
    assert_eq!(
        rows.as_array().unwrap().len(),
        2,
        "two identical-looking coffees with different ids are both kept"
    );
    assert_eq!(rows[0]["category_id"], food);
    assert_eq!(rows[0]["final_payee"], "Corner Coffee");
    let row1 = rows[0]["id"].as_i64().unwrap();
    h.ok("import_set_row", json!({"batchId": batch, "rowId": row1, "fields": {"payee": "Edited", "category_id": food, "transfer_account_id": null, "tags": ["x"], "classification": "personal"}}));
    h.ok(
        "import_set_category",
        json!({"batchId": batch, "rowIds": [row1], "categoryId": food}),
    );
    assert_eq!(
        h.ok(
            "import_set_decision",
            json!({"batchId": batch, "rowIds": [row1], "decision": "import"})
        ),
        1
    );
    let info = h.ok("import_batch_get", json!({"batchId": batch}));
    assert_eq!(info["counts"]["new"], 2);
    let done = h.ok("import_commit", json!({"batchId": batch}));
    assert_eq!(done["imported"], 2);
    assert_eq!(
        h.call("import_commit", json!({"batchId": batch}))
            .unwrap_err()["code"],
        "protected"
    );

    // scenario E through the real command layer: the same file again adds nothing
    let st2 = h.ok(
        "import_stage",
        json!({"request": {"path": path, "account_id": chk, "statement_index": 0,
        "csv_mapping": null, "date_format": null, "amount_style": null}}),
    );
    assert!(st2["same_file_committed_at"].is_string());
    let b2 = st2["batch_id"].as_i64().unwrap();
    let dup = h.ok(
        "import_rows",
        json!({"batchId": b2, "status": "duplicate", "offset": 0, "limit": 100}),
    );
    assert_eq!(dup.as_array().unwrap().len(), 2);
    let e = h
        .call(
            "import_set_decision",
            json!({"batchId": b2, "rowIds": [dup[0]["id"]], "decision": "import"}),
        )
        .unwrap_err();
    assert_eq!(e["code"], "validation", "{e}");
    assert_eq!(h.ok("import_commit", json!({"batchId": b2}))["imported"], 0);
    assert_eq!(
        h.ok("import_batches", json!({})).as_array().unwrap().len(),
        2
    );

    // rollback needs a reason, then works once
    let e = h
        .call("import_rollback", json!({"batchId": batch, "reason": " "}))
        .unwrap_err();
    assert_eq!(e["code"], "validation");
    assert_eq!(
        h.ok(
            "import_rollback",
            json!({"batchId": batch, "reason": "test"})
        )["voided"],
        2
    );
    let st3 = h.ok(
        "import_stage",
        json!({"request": {"path": path, "account_id": chk, "statement_index": 0,
        "csv_mapping": null, "date_format": null, "amount_style": null}}),
    );
    h.ok("import_discard", json!({"batchId": st3["batch_id"]}));

    // CSV: suggested mapping -> live preview -> saved profile
    let csv = dir.path().join("bank.csv");
    std::fs::write(
        &csv,
        "Date,Description,Amount\n2024-04-01,Shop,-12.00\n2024-04-02,Pay,500.00\n",
    )
    .unwrap();
    let cp = csv.display().to_string();
    let ins = h.ok("import_inspect", json!({"path": cp, "options": null}));
    let mapping = ins["csv"]["suggested"].clone();
    let prev = h.ok(
        "import_preview_csv",
        json!({"path": cp, "mapping": mapping, "currency": "USD"}),
    );
    assert_eq!(prev["transactions"], 2);
    let pid = h
        .ok(
            "import_profile_save",
            json!({"name": "Bank", "mapping": mapping}),
        )
        .as_i64()
        .unwrap();
    assert_eq!(
        h.ok("import_profiles", json!({})).as_array().unwrap().len(),
        1
    );
    h.ok("import_profile_delete", json!({"id": pid}));
    let e = h
        .call(
            "import_stage",
            json!({"request": {"path": cp, "account_id": chk, "statement_index": null,
        "csv_mapping": null, "date_format": null, "amount_style": null}}),
        )
        .unwrap_err();
    assert_eq!(e["code"], "validation", "CSV needs a mapping");
    h.ok("rule_delete", json!({"id": rid}));
    assert_eq!(h.ok("vault_integrity_check", json!({})), json!([]));
}

#[test]
fn phase4_loan_and_debt_commands_round_trip_with_the_typescript_argument_names() {
    let h = harness();
    h.ok("demo_open", json!({}));
    let t = today();
    let debts = h.ok("debts_overview", json!({}));
    assert!(debts.is_array());

    // a pure calculator: $200k, 6%, 30 years => $1,199.10
    let q = h.ok(
        "loan_quote",
        json!({"request": {"principal": money(20_000_000), "annual_rate": "6", "term_months": 360,
            "payment": null, "extra_monthly": null, "first_payment_date": "2026-02-01"}}),
    );
    assert_eq!(q["regular_payment"]["minor"], "119910");
    assert_eq!(q["months"], 360);
    let e = h.call(
        "loan_quote",
        json!({"request": {"principal": money(0), "annual_rate": "6", "term_months": 360,
            "payment": null, "extra_monthly": null, "first_payment_date": "2026-02-01"}}),
    );
    assert_eq!(e.unwrap_err()["code"], "validation");

    // terms on a real liability account, then projection / next payment / delete
    let acc = h.ok("accounts_overview", json!({"includeArchived": false}));
    let liab = acc["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["kind"] == "liability")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let cur = acc["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == liab)
        .unwrap()["currency"]
        .as_str()
        .unwrap()
        .to_string();
    let m = |minor: i64| json!({"currency": cur, "minor": minor.to_string()});
    assert!(h.ok("loan_terms_get", json!({"accountId": liab})).is_null());
    let terms = json!({"account_id": liab, "original_principal": m(5_000_000), "annual_rate": "5.5", "term_months": 60,
        "scheduled_payment": null, "first_payment_date": t, "extra_monthly": m(0)});
    h.ok("loan_terms_set", json!({"terms": terms}));
    assert_eq!(
        h.ok("loan_terms_get", json!({"accountId": liab}))["term_months"],
        60
    );
    let bad = json!({"account_id": liab, "original_principal": m(5_000_000), "annual_rate": "500", "term_months": 60,
        "scheduled_payment": null, "first_payment_date": t, "extra_monthly": m(0)});
    assert_eq!(
        h.call("loan_terms_set", json!({"terms": bad})).unwrap_err()["code"],
        "validation"
    );
    let p = h.ok(
        "loan_project",
        json!({"accountId": liab, "today": t, "extra": m(10_000)}),
    );
    assert!(p["baseline"]["rows"].as_array().unwrap().len() > 1);
    assert!(p["with_extra"].is_object());
    let split = h.ok("loan_next_payment", json!({"accountId": liab}));
    assert!(split["interest"]["minor"].is_string());
    h.ok("loan_terms_delete", json!({"accountId": liab}));
    assert_eq!(
        h.call("loan_terms_delete", json!({"accountId": liab}))
            .unwrap_err()["code"],
        "not_found"
    );

    // payoff planner
    let debt = |name: &str, bal: i64, rate: &str, min: i64| json!({"name": name, "account_id": null, "balance": money(bal), "annual_rate": rate, "min_payment": money(min)});
    let plan = h.ok(
        "debt_plan",
        json!({"request": {"debts": [debt("Card", 500_000, "24", 10_000), debt("Car", 1_000_000, "6", 20_000)],
            "monthly_budget": money(60_000), "strategy": {"kind": "avalanche"}, "start_date": t}}),
    );
    assert_eq!(plan["chosen"]["never"], false);
    assert!(plan["minimum_only"]["months"].as_i64() > plan["chosen"]["months"].as_i64());
    let custom = h.ok(
        "debt_plan",
        json!({"request": {"debts": [debt("A", 100_000, "10", 5_000), debt("B", 100_000, "5", 5_000)],
            "monthly_budget": money(20_000), "strategy": {"kind": "custom", "order": [1, 0]}, "start_date": t}}),
    );
    assert_eq!(custom["chosen"]["strategy"], "custom");
    let e = h.call(
        "debt_plan",
        json!({"request": {"debts": [debt("A", 100_000, "10", 50_000)], "monthly_budget": money(1_000),
            "strategy": {"kind": "snowball"}, "start_date": t}}),
    );
    assert_eq!(
        e.unwrap_err()["code"],
        "validation",
        "budget below minimums"
    );
    assert_eq!(h.ok("vault_integrity_check", json!({})), json!([]));
}

#[test]
fn phase4_valuation_and_net_worth_history_commands_round_trip() {
    let h = harness();
    h.ok("demo_open", json!({}));
    let t = today();
    let assets = h.ok("assets_overview", json!({}));
    let first = assets
        .as_array()
        .unwrap()
        .first()
        .expect("demo has a non-cash asset");
    let id = first["account_id"].as_i64().unwrap();
    let cur = first["balance"]["currency"].as_str().unwrap().to_string();
    let bal: i64 = first["balance"]["minor"].as_str().unwrap().parse().unwrap();
    let m = |minor: i64| json!({"currency": cur, "minor": minor.to_string()});

    let before = h.ok("net_worth_history", json!({"endDate": t, "months": 6}));
    let nw0 = before["points"].as_array().unwrap().last().unwrap()["net_worth"]["minor"]
        .as_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    assert_eq!(before["groups"].as_array().unwrap().len(), 4);

    let v = h.ok(
        "valuation_record",
        json!({"accountId": id, "date": t, "value": m(bal + 123_400), "note": "appraisal"}),
    );
    assert_eq!(v["delta"]["minor"], "123400");
    let after = h.ok("net_worth_history", json!({"endDate": t, "months": 6}));
    let nw1 = after["points"].as_array().unwrap().last().unwrap()["net_worth"]["minor"]
        .as_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    assert_eq!(nw1, nw0 + 123_400, "history reflects the valuation");
    assert_eq!(
        h.ok("valuations_list", json!({"accountId": id}))
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let e = h
        .call(
            "valuation_record",
            json!({"accountId": id, "date": "2000-01-01", "value": m(bal), "note": ""}),
        )
        .unwrap_err();
    assert_eq!(
        e["code"], "validation",
        "backdating before the latest valuation is refused"
    );
    let e = h
        .call(
            "valuation_void",
            json!({"valuationId": v["id"], "reason": " "}),
        )
        .unwrap_err();
    assert_eq!(e["code"], "validation");
    h.ok(
        "valuation_void",
        json!({"valuationId": v["id"], "reason": "test"}),
    );
    let back = h.ok("net_worth_history", json!({"endDate": t, "months": 6}));
    assert_eq!(
        back["points"].as_array().unwrap().last().unwrap()["net_worth"]["minor"]
            .as_str()
            .unwrap()
            .parse::<i64>()
            .unwrap(),
        nw0
    );
    assert_eq!(h.ok("vault_integrity_check", json!({})), json!([]));
}

#[test]
fn phase4_forecast_command_round_trips() {
    let h = harness();
    let u = h.ok("demo_open", json!({}));
    let cur = u["workspace"]["reporting_currency"]
        .as_str()
        .unwrap()
        .to_string();
    let t = today();
    let m = |minor: i64| json!({"currency": cur, "minor": minor.to_string()});
    let req = |horizon: i64, baseline: Value| {
        json!({"request": {"today": t, "horizon_days": horizon, "currency": cur,
        "accounts": [], "baseline": baseline, "minimum_balance": null, "one_offs": [], "include_loans": true}})
    };

    let f = h.ok(
        "forecast_run",
        req(90, json!({"kind": "average", "lookback_months": 3})),
    );
    assert_eq!(f["days"].as_array().unwrap().len(), 91);
    let n = |v: &Value| v["minor"].as_str().unwrap().parse::<i64>().unwrap();
    assert_eq!(
        n(&f["ending_balance"]),
        n(&f["starting_balance"]) + n(&f["total_in"]) - n(&f["total_out"]),
        "ending = start + in - out"
    );
    assert!(f["assumptions"].as_array().unwrap().len() >= 4);
    assert!(f["lowest"]["date"].is_string());

    let fixed = h.ok(
        "forecast_run",
        req(30, json!({"kind": "fixed", "monthly": m(30_000)})),
    );
    assert_eq!(n(&fixed["baseline_total"]), 360_000 * 30 / 365);
    // one-off items must fall inside the period; bad input is a validation error
    let e = h.call(
        "forecast_run",
        json!({"request": {"today": t, "horizon_days": 30, "currency": cur, "accounts": [],
        "baseline": {"kind": "none"}, "minimum_balance": null, "include_loans": false,
        "one_offs": [{"date": "2999-01-01", "label": "too far", "amount": m(-5)}]}}),
    );
    assert_eq!(e.unwrap_err()["code"], "validation");
    assert_eq!(
        h.call("forecast_run", req(0, json!({"kind": "none"})))
            .unwrap_err()["code"],
        "validation"
    );
    assert_eq!(
        h.call("forecast_run", req(5000, json!({"kind": "none"})))
            .unwrap_err()["code"],
        "validation"
    );
    let ok = h.ok(
        "forecast_run",
        json!({"request": {"today": t, "horizon_days": 30, "currency": cur, "accounts": [],
        "baseline": {"kind": "none"}, "minimum_balance": m(1), "include_loans": false,
        "one_offs": [{"date": ledger_future(&t), "label": "gift", "amount": m(-5_000)}]}}),
    );
    assert!(ok["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["source"] == "one_off"));
    assert_eq!(h.ok("vault_integrity_check", json!({})), json!([]));
}

/// A date a few days after `d` (UTC test helper).
fn ledger_future(d: &str) -> String {
    let date = time::Date::parse(d, time::macros::format_description!("[year]-[month]-[day]"))
        .unwrap()
        + time::Duration::days(5);
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

#[test]
fn phase4_investment_commands_round_trip_with_the_typescript_argument_names() {
    let h = harness();
    let u = h.ok("demo_open", json!({}));
    let cur = u["workspace"]["reporting_currency"]
        .as_str()
        .unwrap()
        .to_string();
    let t = today();
    let m = |minor: i64| json!({"currency": cur, "minor": minor.to_string()});
    let n = |v: &Value| v["minor"].as_str().unwrap().parse::<i64>().unwrap();

    let b = h
        .ok("account_create", json!({"account": {"name": "IPC Brokerage", "kind": "asset", "subtype": "brokerage", "currency": cur,
            "institution": "", "masked_number": "", "credit_limit": null, "interest_rate": null, "notes": "", "icon": "", "color": "",
            "group_name": "", "include_in_budget": false, "include_in_networth": true, "opening_balance": m(1_000_000), "opening_date": "2000-01-01"}}))
        .as_i64()
        .unwrap();
    let sec = h
        .ok(
            "security_create",
            json!({"symbol": "ipc", "name": "IPC Corp", "currency": cur, "kind": "stock"}),
        )
        .as_i64()
        .unwrap();
    assert_eq!(
        h.call(
            "security_create",
            json!({"symbol": "IPC", "name": "", "currency": cur, "kind": "stock"})
        )
        .unwrap_err()["code"],
        "validation"
    );
    assert_eq!(
        h.ok("securities_list", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["symbol"] == "IPC")
            .count(),
        1
    );

    let req = |q: &str, p: &str, date: &str, fee: i64| json!({"request": {"brokerage_account_id": b, "security_id": sec, "date": date, "quantity": q, "price": p, "fee": m(fee), "note": ""}});
    let buy = h.ok("invest_buy", req("10", "100.00", "2020-01-02", 0));
    assert_eq!(n(&buy["cash"]), 100_000);
    h.ok(
        "price_set",
        json!({"securityId": sec, "date": t, "price": "120.00"}),
    );
    assert_eq!(
        h.ok("prices_list", json!({"securityId": sec}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        h.call("invest_buy", req("1e3", "1", "2020-01-03", 0))
            .unwrap_err()["code"],
        "validation",
        "strict number parsing"
    );

    let pf = h.ok("portfolio", json!({"asOf": t}));
    let pos = pf["positions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["symbol"] == "IPC")
        .unwrap()
        .clone();
    assert_eq!(n(&pos["market_value"]), 120_000);
    assert_eq!(pos["unrealized_pct"], "20.0");
    let hid = pos["holding_id"].as_i64().unwrap();
    assert_eq!(
        h.ok("invest_lots", json!({"holdingId": hid}))
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let marks = h.ok("invest_mark", json!({"asOf": t}));
    assert_eq!(marks.as_array().unwrap().len(), 1);
    assert_eq!(
        h.ok("invest_mark", json!({"asOf": t}))
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let sell = h.ok("invest_sell", req("4", "130.00", &t, 100));
    assert_eq!(n(&sell["realized_gain"]), 52_000 - 100 - 40_000);
    let trades = h.ok("invest_trades", json!({"holdingId": hid}));
    assert_eq!(trades.as_array().unwrap().len(), 2);
    let sell_id = sell["txn_id"].as_i64().unwrap();
    assert_eq!(
        h.call("invest_void", json!({"txnId": sell_id, "reason": " "}))
            .unwrap_err()["code"],
        "validation"
    );
    h.ok("invest_void", json!({"txnId": sell_id, "reason": "test"}));
    assert_eq!(
        h.ok("invest_trades", json!({"holdingId": null}))
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["voided"] == true)
            .count(),
        1
    );
    assert_eq!(h.ok("vault_integrity_check", json!({})), json!([]));
}

#[test]
fn phase4_retirement_commands_round_trip_with_the_typescript_argument_names() {
    let h = harness();
    let u = h.ok("demo_open", json!({}));
    let cur = u["workspace"]["reporting_currency"]
        .as_str()
        .unwrap()
        .to_string();
    let m = |minor: i64| json!({"currency": cur, "minor": minor.to_string()});
    let n = |v: &Value| v["minor"].as_str().unwrap().parse::<i64>().unwrap();
    let scenario = json!({"current_age": 60, "retirement_age": 65, "plan_to_age": 85, "current_savings": m(10_000_000),
        "annual_contribution": m(0), "contribution_growth_pct": "0", "return_before_pct": "0", "return_after_pct": "0",
        "inflation_pct": "0", "spending_today": m(1_000_000), "other_income_today": m(0), "other_income_start_age": 67});

    let a = h.ok("retirement_run", json!({"scenario": scenario}));
    assert_eq!(a["projection"]["depleted_age"], 75);
    assert_eq!(a["projection"]["success"], false);
    assert_eq!(n(&a["sustainable_spending_today"]), 10_000_000 / 21);
    assert_eq!(a["sensitivity"].as_array().unwrap().len(), 3);
    assert_eq!(a["projection"]["rows"].as_array().unwrap().len(), 26);

    let mut bad = scenario.clone();
    bad["retirement_age"] = json!(50);
    assert_eq!(
        h.call("retirement_run", json!({"scenario": bad}))
            .unwrap_err()["code"],
        "validation"
    );
    let mut unknown = scenario.clone();
    unknown["surprise"] = json!(1);
    let _ = h.call("retirement_run", json!({"scenario": unknown})); // extra fields are tolerated or rejected, never panic

    let d = h.ok("retirement_defaults", json!({"today": today()}));
    assert!(d["suggested_savings"]["minor"].is_string());
    let id = h
        .ok(
            "retirement_save",
            json!({"name": "Plan A", "scenario": scenario}),
        )
        .as_i64()
        .unwrap();
    let listed = h.ok("retirement_saved_list", json!({}));
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["scenario"]["retirement_age"], 65);
    assert_eq!(
        h.call("retirement_save", json!({"name": "Bad", "scenario": bad}))
            .unwrap_err()["code"],
        "validation"
    );
    h.ok("retirement_delete", json!({"id": id}));
    assert_eq!(
        h.call("retirement_delete", json!({"id": id})).unwrap_err()["code"],
        "not_found"
    );
    assert_eq!(h.ok("vault_integrity_check", json!({})), json!([]));
}

#[test]
fn phase5_business_commands_round_trip_with_the_typescript_argument_names() {
    let h = harness();
    let u = h.ok("demo_open", json!({}));
    let cur = u["workspace"]["reporting_currency"]
        .as_str()
        .unwrap()
        .to_string();
    let t = today();
    let m = |minor: i64| json!({"currency": cur, "minor": minor.to_string()});
    let n = |v: &Value| v["minor"].as_str().unwrap().parse::<i64>().unwrap();

    // profile
    let mut p = h.ok("business_profile_get", json!({}));
    assert_eq!(p["invoice_prefix"], "INV-");
    p["legal_name"] = json!("Test Studio");
    p["invoice_prefix"] = json!("T-");
    h.ok("business_profile_set", json!({"profile": p}));
    p["invoice_prefix"] = json!("bad prefix");
    assert_eq!(
        h.call("business_profile_set", json!({"profile": p}))
            .unwrap_err()["code"],
        "validation"
    );

    // clients and tax rates
    let client = h
        .ok("client_create", json!({"input": {"name": "IPC Client", "email": "a@b.co", "phone": "", "address": "1 Road", "tax_id": "", "currency": null, "terms_days": 14, "notes": ""}}))
        .as_i64()
        .unwrap();
    assert_eq!(h.call("client_create", json!({"input": {"name": "ipc client", "email": "", "phone": "", "address": "", "tax_id": "", "currency": null, "terms_days": null, "notes": ""}})).unwrap_err()["code"], "validation");
    assert_eq!(
        h.ok("clients_list", json!({"includeArchived": false}))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    h.ok("tax_rate_create", json!({"name": "VAT", "rate": "7"}));
    assert_eq!(
        h.call("tax_rate_create", json!({"name": "X", "rate": "1e1"}))
            .unwrap_err()["code"],
        "validation"
    );
    assert_eq!(
        h.ok("tax_rates_list", json!({"includeArchived": false}))
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // draft -> totals -> issue -> pay -> void payment
    let cats = h.ok("categories_list", json!({"includeArchived": false}));
    let consulting = cats
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "Consulting")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let lines = json!([{"description": "Work", "quantity": "10", "unit_price": m(15_000), "tax_rate": "7", "tax_name": "VAT", "category_id": consulting}]);
    let totals = h.ok(
        "invoice_preview_totals",
        json!({"currency": cur, "lines": lines}),
    );
    assert_eq!(n(&totals["total"]), 160_500);
    assert_eq!(n(&totals["tax"]), 10_500);
    assert_eq!(
        h.call(
            "invoice_preview_totals",
            json!({"currency": cur, "lines": []})
        )
        .unwrap_err()["code"],
        "validation"
    );
    let input = json!({"client_id": client, "currency": cur, "issue_date": t, "due_date": null, "notes": "", "lines": lines});
    let id = h
        .ok("invoice_draft_create", json!({"input": input}))
        .as_i64()
        .unwrap();
    h.ok("invoice_draft_update", json!({"id": id, "input": input}));
    assert_eq!(
        h.ok(
            "invoices_list",
            json!({"filter": {"status": "draft"}, "today": t})
        )
        .as_array()
        .unwrap()
        .len(),
        1
    );
    let inv = h.ok("invoice_issue", json!({"id": id, "today": t}));
    assert_eq!(inv["number"], "T-0001");
    assert_eq!(
        h.call("invoice_issue", json!({"id": id, "today": t}))
            .unwrap_err()["code"],
        "protected"
    );
    assert_eq!(
        h.call("invoice_draft_delete", json!({"id": id}))
            .unwrap_err()["code"],
        "protected"
    );

    let acc = h.ok("accounts_overview", json!({"includeArchived": false}));
    let chk = acc["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "Everyday Checking")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let paid = h.ok("invoice_payment", json!({"input": {"invoice_id": id, "date": t, "amount": m(60_500), "account_id": chk, "fee": m(500), "note": ""}, "today": t}));
    assert_eq!(paid["status"], "partial");
    assert_eq!(n(&paid["balance"]), 100_000);
    assert_eq!(h.call("invoice_payment", json!({"input": {"invoice_id": id, "date": t, "amount": m(999_999), "account_id": chk, "fee": null, "note": ""}, "today": t})).unwrap_err()["code"], "validation");
    let pid = paid["payments"][0]["id"].as_i64().unwrap();
    assert_eq!(
        h.call(
            "invoice_payment_void",
            json!({"paymentId": pid, "reason": " ", "today": t})
        )
        .unwrap_err()["code"],
        "validation"
    );
    let re = h.ok(
        "invoice_payment_void",
        json!({"paymentId": pid, "reason": "bounced", "today": t}),
    );
    assert_eq!(re["status"], "unpaid");

    // reports
    let fy = h.ok("business_fiscal_year", json!({"date": t}));
    let from = fy["from"].as_str().unwrap().to_string();
    let to = fy["to"].as_str().unwrap().to_string();
    let pnl = h.ok("business_pnl", json!({"from": from, "to": to}));
    assert_eq!(n(&pnl["income_total"]), 150_000, "income excludes the tax");
    let aging = h.ok("business_aging", json!({"today": t}));
    assert_eq!(n(&aging["totals"][0]["total"]), 160_500);
    let st = h.ok(
        "business_sales_tax",
        json!({"from": from, "to": to, "today": t}),
    );
    assert_eq!(n(&st["rows"][0]["tax"]), 10_500);
    h.ok(
        "business_tax_label_set",
        json!({"categoryId": consulting, "label": "Gross receipts"}),
    );
    let ts = h.ok("business_tax_summary", json!({"from": from, "to": to}));
    assert_eq!(ts["income"][0]["label"], "Gross receipts");
    assert!(
        h.ok("business_tax_labels", json!({}))
            .as_array()
            .unwrap()
            .len()
            > 3
    );
    let ov = h.ok("business_overview", json!({"today": t}));
    assert_eq!(ov["open_count"], 1);
    assert_eq!(n(&ov["ytd_income"]), 150_000);

    // void the invoice
    assert_eq!(
        h.call("invoice_void", json!({"id": id, "reason": " ", "today": t}))
            .unwrap_err()["code"],
        "validation"
    );
    let v = h.ok(
        "invoice_void",
        json!({"id": id, "reason": "test", "today": t}),
    );
    assert_eq!(v["status"], "void");
    assert_eq!(
        n(&h.ok("business_pnl", json!({"from": from, "to": to}))["income_total"]),
        0,
        "a voided invoice nets out of the business P&L"
    );
    h.ok("client_archive", json!({"id": client, "archived": true}));
    assert_eq!(
        h.ok("clients_list", json!({"includeArchived": false}))
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(h.ok("vault_integrity_check", json!({})), json!([]));
}
