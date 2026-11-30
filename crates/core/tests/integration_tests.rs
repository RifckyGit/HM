use std::fs;

use duitku_core::db::{now_epoch_ms, MS_PER_DAY};
use duitku_core::{dispatch, CoreInstance};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tempfile::TempDir;

fn call(core: &mut CoreInstance, cmd: &str, payload: Value) -> Value {
    let req = json!({
        "cmd": cmd,
        "payload": payload,
    })
    .to_string();
    let resp_str = core.dispatch(&req);
    serde_json::from_str(&resp_str).expect("valid JSON response")
}

fn setup_core() -> (TempDir, CoreInstance) {
    let dir = TempDir::new().expect("tempdir");
    let mut core = CoreInstance::new();
    let res = call(
        &mut core,
        "init",
        json!({ "data_dir": dir.path().to_string_lossy() }),
    );
    assert_eq!(res["ok"], true, "init failed: {res}");
    (dir, core)
}

fn find_category_id(core: &mut CoreInstance, kind: &str, name: &str) -> String {
    let res = call(
        core,
        "list_categories",
        json!({ "kind": kind, "include_archived": true }),
    );
    assert_eq!(res["ok"], true);
    res["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("category {kind}:{name} not found"))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn test_init_and_seed_defaults() {
    let (dir, mut core) = setup_core();
    let db_file = dir.path().join("duitku.db");
    assert!(db_file.exists());

    // Verify default settings
    let settings = call(&mut core, "get_settings", json!({}));
    assert_eq!(settings["ok"], true);
    assert_eq!(settings["data"]["theme"], "system");
    assert_eq!(settings["data"]["currency"], "IDR");
    assert_eq!(settings["data"]["locale"], "id-ID");
    assert_eq!(settings["data"]["first_run_done"], "false");
    assert_eq!(settings["data"]["reminder_enabled"], "false");

    // Verify seeded expense & income categories and system flags
    let exp_cats = call(
        &mut core,
        "list_categories",
        json!({ "kind": "expense", "include_archived": false }),
    );
    let exp_arr = exp_cats["data"].as_array().unwrap();
    assert_eq!(exp_arr.len(), 5);

    for expected_sys in ["Makan", "Jajan", "Barang", "Darurat"] {
        let item = exp_arr
            .iter()
            .find(|c| c["name"] == expected_sys)
            .unwrap();
        assert_eq!(item["is_system"], 1);
    }
    let lainnya_exp = exp_arr.iter().find(|c| c["name"] == "Lainnya").unwrap();
    assert_eq!(lainnya_exp["is_system"], 0);

    let inc_cats = call(
        &mut core,
        "list_categories",
        json!({ "kind": "income", "include_archived": false }),
    );
    let inc_arr = inc_cats["data"].as_array().unwrap();
    assert_eq!(inc_arr.len(), 4);
    let gaji = inc_arr.iter().find(|c| c["name"] == "Gaji").unwrap();
    assert_eq!(gaji["is_system"], 1);
    let bonus = inc_arr.iter().find(|c| c["name"] == "Bonus").unwrap();
    assert_eq!(bonus["is_system"], 0);
}

#[test]
fn test_category_kind_mismatch_and_duplicate_validation() {
    let (_dir, mut core) = setup_core();
    let gaji_id = find_category_id(&mut core, "income", "Gaji");

    // Expense transaction with income category -> CATEGORY_KIND_MISMATCH
    let mismatch = call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 50_000,
            "category_id": gaji_id,
            "occurred_on": "2026-11-26",
            "note": "Salah kategori"
        }),
    );
    assert_eq!(mismatch["ok"], false);
    assert_eq!(mismatch["error"]["code"], "CATEGORY_KIND_MISMATCH");

    // Duplicate category name (case-insensitive) within same kind -> DUPLICATE_CATEGORY_NAME
    let dup = call(
        &mut core,
        "upsert_category",
        json!({
            "id": null,
            "name": "makan",
            "kind": "expense",
            "icon": "utensils",
            "color_hex": "#22C55E"
        }),
    );
    assert_eq!(dup["ok"], false);
    assert_eq!(dup["error"]["code"], "DUPLICATE_CATEGORY_NAME");

    // Same name "Gaji" under different kind ("expense") is allowed
    let cross_kind = call(
        &mut core,
        "upsert_category",
        json!({
            "id": null,
            "name": "Gaji",
            "kind": "expense",
            "icon": "wallet",
            "color_hex": "#22C55E"
        }),
    );
    assert_eq!(cross_kind["ok"], true);
}

#[test]
fn test_transaction_lifecycle_and_summary_consistency() {
    let (_dir, mut core) = setup_core();
    let makan_id = find_category_id(&mut core, "expense", "Makan");
    let jajan_id = find_category_id(&mut core, "expense", "Jajan");
    let gaji_id = find_category_id(&mut core, "income", "Gaji");

    // Previous month expense for delta_pct check
    let prev_tx = call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 100_000,
            "category_id": makan_id,
            "occurred_on": "2026-10-15",
            "note": "Bulan lalu"
        }),
    );
    assert_eq!(prev_tx["ok"], true);

    // Add income + two expenses on two distinct days in Nov 2026
    let inc = call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "income",
            "amount": 5_000_000,
            "category_id": gaji_id,
            "occurred_on": "2026-11-01",
            "note": "Gaji November"
        }),
    );
    assert_eq!(inc["ok"], true);

    let exp1 = call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 60_000,
            "category_id": makan_id,
            "occurred_on": "2026-11-05",
            "note": "Nasi padang"
        }),
    );
    assert_eq!(exp1["ok"], true);
    let exp1_id = exp1["data"]["id"].as_str().unwrap().to_string();
    let exp1_created_at = exp1["data"]["created_at"].as_i64().unwrap();

    let exp2 = call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 40_000,
            "category_id": jajan_id,
            "occurred_on": "2026-11-10",
            "note": "Kopi susu"
        }),
    );
    assert_eq!(exp2["ok"], true);
    let exp2_id = exp2["data"]["id"].as_str().unwrap().to_string();

    // Update exp1 from 60_000 -> 160_000
    let upd = call(
        &mut core,
        "update_transaction",
        json!({
            "id": exp1_id,
            "amount": 160_000,
            "category_id": makan_id,
            "occurred_on": "2026-11-05",
            "note": "Traktir makan siang"
        }),
    );
    assert_eq!(upd["ok"], true);
    assert!(upd["data"]["updated_at"].as_i64().unwrap() > exp1_created_at);

    // Summary on 2026-11-10: income=5_000_000, expense=200_000, balance=4_800_000, active_days=2
    let sum1 = call(
        &mut core,
        "get_summary",
        json!({
            "period": { "kind": "month", "key": "2026-11" },
            "today": "2026-11-10"
        }),
    );
    assert_eq!(sum1["ok"], true);
    let d1 = &sum1["data"];
    assert_eq!(d1["income_total"], 5_000_000);
    assert_eq!(d1["expense_total"], 200_000);
    assert_eq!(d1["balance"], 4_800_000);
    assert_eq!(d1["tx_count"], 3);
    assert_eq!(d1["active_days"], 2);
    assert_eq!(d1["days_in_period"], 30);
    assert_eq!(d1["days_elapsed"], 10);
    assert_eq!(d1["avg_per_day"], 20_000);
    assert_eq!(d1["projected_expense"], 600_000);
    // remaining days inclusive = 30 - 10 + 1 = 21; 4_800_000 / 21 = 228_571
    assert_eq!(d1["safe_to_spend_per_day"], 4_800_000_i64 / 21);
    assert_eq!(d1["biggest_expense"]["id"], exp1_id);
    assert_eq!(d1["has_income"], true);
    // delta_pct vs Oct (100_000 -> 200_000 = +100%)
    assert!((d1["prev_period"]["delta_pct"].as_f64().unwrap() - 100.0).abs() < 1e-6);

    // Makan share = 160_000 / 200_000 = 0.80
    let cats_breakdown = d1["categories"].as_array().unwrap();
    assert_eq!(cats_breakdown.len(), 2);
    assert_eq!(cats_breakdown[0]["name"], "Makan");
    assert!((cats_breakdown[0]["share"].as_f64().unwrap() - 0.80).abs() < 1e-6);

    // Soft-delete exp2 (40_000) -> summary must immediately exclude it
    let del = call(&mut core, "delete_transaction", json!({ "id": exp2_id }));
    assert_eq!(del["ok"], true);

    let sum_after_del = call(
        &mut core,
        "get_summary",
        json!({
            "period": { "kind": "month", "key": "2026-11" },
            "today": "2026-11-10"
        }),
    );
    assert_eq!(sum_after_del["data"]["expense_total"], 160_000);
    assert_eq!(sum_after_del["data"]["balance"], 4_840_000);
    assert_eq!(sum_after_del["data"]["active_days"], 1);

    // Restore exp2 (Undo) -> summary must immediately include it again
    let rest = call(&mut core, "restore_transaction", json!({ "id": exp2_id }));
    assert_eq!(rest["ok"], true);
    assert!(rest["data"]["deleted_at"].is_null());

    let sum_after_rest = call(
        &mut core,
        "get_summary",
        json!({
            "period": { "kind": "month", "key": "2026-11" },
            "today": "2026-11-10"
        }),
    );
    assert_eq!(sum_after_rest["data"]["expense_total"], 200_000);
    assert_eq!(sum_after_rest["data"]["active_days"], 2);
}

#[test]
fn test_list_transactions_filters_and_paging() {
    let (_dir, mut core) = setup_core();
    let makan_id = find_category_id(&mut core, "expense", "Makan");
    let jajan_id = find_category_id(&mut core, "expense", "Jajan");
    let gaji_id = find_category_id(&mut core, "income", "Gaji");

    call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "income",
            "amount": 4_000_000,
            "category_id": gaji_id,
            "occurred_on": "2026-11-01",
            "note": "Gaji bulanan"
        }),
    );
    call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 25_000,
            "category_id": makan_id,
            "occurred_on": "2026-11-15",
            "note": "Soto Ayam"
        }),
    );
    call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 18_000,
            "category_id": jajan_id,
            "occurred_on": "2026-11-15",
            "note": "Es Teh"
        }),
    );

    // Search case-insensitive by note
    let by_q_note = call(
        &mut core,
        "list_transactions",
        json!({ "q": "soto", "limit": 50, "offset": 0 }),
    );
    assert_eq!(by_q_note["data"]["total_count"], 1);
    assert_eq!(by_q_note["data"]["items"][0]["note"], "Soto Ayam");

    // Search case-insensitive by category name
    let by_q_cat = call(
        &mut core,
        "list_transactions",
        json!({ "q": "JAJAN", "limit": 50, "offset": 0 }),
    );
    assert_eq!(by_q_cat["data"]["total_count"], 1);
    assert_eq!(by_q_cat["data"]["items"][0]["category_name"], "Jajan");

    // Filter by date + kind + check daily_totals SQL aggregation
    let nov15 = call(
        &mut core,
        "list_transactions",
        json!({
            "from": "2026-11-15",
            "to": "2026-11-15",
            "kind": "expense",
            "limit": 1,
            "offset": 0
        }),
    );
    assert_eq!(nov15["data"]["total_count"], 2);
    assert_eq!(nov15["data"]["has_more"], true);
    // Even with limit=1 on page, daily_totals from SQL reflects full matching day total (25k + 18k = 43k)
    assert_eq!(nov15["data"]["daily_totals"][0]["expense_total"], 43_000);
}

#[test]
fn test_category_upsert_archive_and_delete_invariants() {
    let (_dir, mut core) = setup_core();
    let makan_id = find_category_id(&mut core, "expense", "Makan");

    // System category cannot be hard deleted
    let del_sys = call(
        &mut core,
        "archive_category",
        json!({ "id": makan_id, "hard_delete": true }),
    );
    assert_eq!(del_sys["ok"], false);
    assert_eq!(del_sys["error"]["code"], "SYSTEM_CATEGORY_PROTECTED");

    // System category CAN be renamed and recolored
    let ren_sys = call(
        &mut core,
        "upsert_category",
        json!({
            "id": makan_id,
            "name": "Konsumsi",
            "kind": "expense",
            "icon": "custom-ignored",
            "color_hex": "#D97706"
        }),
    );
    assert_eq!(ren_sys["ok"], true);
    assert_eq!(ren_sys["data"]["name"], "Konsumsi");
    assert_eq!(ren_sys["data"]["icon"], "utensils"); // system icon preserved

    // Create custom category without tx -> can hard delete
    let transport = call(
        &mut core,
        "upsert_category",
        json!({
            "id": null,
            "name": "Transport",
            "kind": "expense",
            "icon": "bus",
            "color_hex": "#22C55E"
        }),
    );
    let transport_id = transport["data"]["id"].as_str().unwrap().to_string();

    let del_custom = call(
        &mut core,
        "archive_category",
        json!({ "id": transport_id, "hard_delete": true }),
    );
    assert_eq!(del_custom["ok"], true);

    // Create custom category WITH tx -> cannot hard delete, can archive, still visible in history
    let parkir = call(
        &mut core,
        "upsert_category",
        json!({
            "id": null,
            "name": "Parkir",
            "kind": "expense",
            "icon": "car",
            "color_hex": "#06B6D4"
        }),
    );
    let parkir_id = parkir["data"]["id"].as_str().unwrap().to_string();

    call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 5_000,
            "category_id": parkir_id,
            "occurred_on": "2026-11-20",
            "note": "Parkir motor"
        }),
    );

    let fail_del = call(
        &mut core,
        "archive_category",
        json!({ "id": parkir_id, "hard_delete": true }),
    );
    assert_eq!(fail_del["ok"], false);
    assert_eq!(fail_del["error"]["code"], "CATEGORY_HAS_TRANSACTIONS");

    let arch = call(&mut core, "archive_category", json!({ "id": parkir_id }));
    assert_eq!(arch["ok"], true);
    assert_eq!(arch["data"]["is_archived"], 1);

    // Hidden from active list_categories
    let active_cats = call(
        &mut core,
        "list_categories",
        json!({ "kind": "expense", "include_archived": false }),
    );
    assert!(!active_cats["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == parkir_id));

    // Still present in history!
    let hist = call(&mut core, "list_transactions", json!({ "q": "Parkir" }));
    assert_eq!(hist["data"]["total_count"], 1);
    assert_eq!(hist["data"]["items"][0]["category_name"], "Parkir");
}

#[test]
fn test_export_json_csv_and_import_merge_replace_and_wipe() {
    let (dir1, mut core1) = setup_core();
    let makan_id = find_category_id(&mut core1, "expense", "Makan");

    let tx1 = call(
        &mut core1,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 35_000,
            "category_id": makan_id,
            "occurred_on": "2026-11-22",
            "note": "Ayam bakar"
        }),
    );
    let tx1_id = tx1["data"]["id"].as_str().unwrap().to_string();

    let json_path = dir1.path().join("backup.json");
    let csv_path = dir1.path().join("tx.csv");

    let exp_json = call(
        &mut core1,
        "export_json",
        json!({ "to_path": json_path.to_string_lossy(), "from": null, "to": null }),
    );
    assert_eq!(exp_json["ok"], true);

    let raw_backup: Value =
        serde_json::from_str(&fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(raw_backup["app"], "duitku");
    assert_eq!(raw_backup["schema_version"], 1);
    assert!(raw_backup["categories"].is_array());
    assert_eq!(raw_backup["transactions"].as_array().unwrap().len(), 1);

    let exp_csv = call(
        &mut core1,
        "export_csv",
        json!({ "to_path": csv_path.to_string_lossy(), "from": null, "to": null }),
    );
    assert_eq!(exp_csv["ok"], true);
    let csv_text = fs::read_to_string(&csv_path).unwrap();
    assert!(csv_text.starts_with(
        "schema_version,exported_at,id,kind,amount,category_id,category_name,occurred_on,note,created_at,updated_at,deleted_at"
    ));
    assert!(csv_text.contains(",35000,"));
    assert!(csv_text.contains(",Makan,"));

    // Create second DB to test MERGE (including fallback to Lainnya + updated_at conflict rule)
    let (dir2, mut core2) = setup_core();
    let custom_merge_path = dir2.path().join("merge_input.json");
    let orphan_tx_id = "11111111-1111-4111-8111-111111111111";

    // Craft backup containing:
    // 1) tx1 with newer updated_at (9_999_999_999_999) and category matched by name "Makan" (different cat id)
    // 2) orphan tx whose category_id doesn't exist anywhere -> must fallback to "Lainnya"
    let merge_doc = json!({
        "app": "duitku",
        "schema_version": 1,
        "exported_at": 1764140000000_i64,
        "settings": { "theme": "dark" },
        "categories": [
            {
                "id": "cat-external-makan",
                "name": "MAKAN",
                "kind": "expense",
                "icon": "utensils",
                "color_hex": "#F59E0B",
                "sort_order": 1,
                "is_system": 1,
                "is_archived": 0,
                "created_at": 1764000000000_i64
            }
        ],
        "transactions": [
            {
                "id": tx1_id,
                "kind": "expense",
                "amount": 50_000,
                "category_id": "cat-external-makan",
                "occurred_on": "2026-11-22",
                "note": "Ayam bakar porsi besar",
                "created_at": 1764000000000_i64,
                "updated_at": 1764200000000_i64,
                "deleted_at": null
            },
            {
                "id": orphan_tx_id,
                "kind": "expense",
                "amount": 12_000,
                "category_id": "unknown-category-uuid",
                "occurred_on": "2026-11-23",
                "note": "Parkir darurat",
                "created_at": 1764000000000_i64,
                "updated_at": 1764000000000_i64,
                "deleted_at": null
            }
        ]
    });
    fs::write(&custom_merge_path, serde_json::to_string(&merge_doc).unwrap()).unwrap();

    let m1 = call(
        &mut core2,
        "import_json",
        json!({ "from_path": custom_merge_path.to_string_lossy(), "mode": "merge" }),
    );
    assert_eq!(m1["ok"], true, "merge failed: {m1}");
    assert_eq!(m1["data"]["transactions_inserted"], 2);

    // Re-importing same file must NOT duplicate and must skip since updated_at is equal
    let m2 = call(
        &mut core2,
        "import_json",
        json!({ "from_path": custom_merge_path.to_string_lossy(), "mode": "merge" }),
    );
    assert_eq!(m2["ok"], true);
    assert_eq!(m2["data"]["transactions_inserted"], 0);
    assert_eq!(m2["data"]["transactions_updated"], 0);
    assert_eq!(m2["data"]["transactions_skipped"], 2);

    // Verify orphan_tx mapped to "Lainnya"
    let list2 = call(&mut core2, "list_transactions", json!({ "q": "Parkir darurat" }));
    assert_eq!(list2["data"]["items"][0]["category_name"], "Lainnya");

    // Verify corrupt replace rolls back atomically leaving core2 data intact
    let bad_replace_path = dir2.path().join("bad_replace.json");
    let bad_doc = json!({
        "app": "duitku",
        "schema_version": 1,
        "exported_at": 1764140000000_i64,
        "settings": {},
        "categories": [],
        "transactions": [
            {
                "id": "bad-tx",
                "kind": "expense",
                "amount": 10_000,
                "category_id": "missing-cat-in-replace",
                "occurred_on": "2026-11-22",
                "note": "Broken",
                "created_at": 1764000000000_i64,
                "updated_at": 1764000000000_i64,
                "deleted_at": null
            }
        ]
    });
    fs::write(&bad_replace_path, serde_json::to_string(&bad_doc).unwrap()).unwrap();

    let bad_rep = call(
        &mut core2,
        "import_json",
        json!({ "from_path": bad_replace_path.to_string_lossy(), "mode": "replace" }),
    );
    assert_eq!(bad_rep["ok"], false);

    // Existing 2 transactions in core2 must still be intact after rollback!
    let still_intact = call(&mut core2, "list_transactions", json!({}));
    assert_eq!(still_intact["data"]["total_count"], 2);

    // Valid replace from core1's backup replaces core2 with core1's 1 transaction (35_000)
    let good_rep = call(
        &mut core2,
        "import_json",
        json!({ "from_path": json_path.to_string_lossy(), "mode": "replace" }),
    );
    assert_eq!(good_rep["ok"], true);
    let after_rep = call(&mut core2, "list_transactions", json!({}));
    assert_eq!(after_rep["data"]["total_count"], 1);
    assert_eq!(after_rep["data"]["items"][0]["amount"], 35_000);

    // Wipe data requires confirm=true and resets first_run_done="false" + seeds defaults
    let wipe_no_confirm = call(&mut core2, "wipe_data", json!({ "confirm": false }));
    assert_eq!(wipe_no_confirm["ok"], false);
    assert_eq!(wipe_no_confirm["error"]["code"], "CONFIRMATION_REQUIRED");

    let wipe_ok = call(&mut core2, "wipe_data", json!({ "confirm": true }));
    assert_eq!(wipe_ok["ok"], true);
    assert_eq!(wipe_ok["data"]["settings"]["first_run_done"], "false");

    let after_wipe = call(&mut core2, "list_transactions", json!({}));
    assert_eq!(after_wipe["data"]["total_count"], 0);
}

#[test]
fn test_purge_soft_deleted_older_than_30_days_on_init() {
    let dir = TempDir::new().unwrap();
    let mut core = CoreInstance::new();
    call(
        &mut core,
        "init",
        json!({ "data_dir": dir.path().to_string_lossy() }),
    );
    let makan_id = find_category_id(&mut core, "expense", "Makan");

    let old_tx = call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 15_000,
            "category_id": makan_id,
            "occurred_on": "2026-10-01",
            "note": "Hapus lama"
        }),
    );
    let old_id = old_tx["data"]["id"].as_str().unwrap().to_string();

    let recent_tx = call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 20_000,
            "category_id": makan_id,
            "occurred_on": "2026-11-20",
            "note": "Hapus baru"
        }),
    );
    let recent_id = recent_tx["data"]["id"].as_str().unwrap().to_string();

    drop(core);

    // Set deleted_at directly in SQLite: old_id = 31 days ago, recent_id = 5 days ago
    let conn = Connection::open(dir.path().join("duitku.db")).unwrap();
    let now = now_epoch_ms();
    conn.execute(
        "UPDATE transactions SET deleted_at = ?2 WHERE id = ?1",
        params![old_id, now - 31 * MS_PER_DAY],
    )
    .unwrap();
    conn.execute(
        "UPDATE transactions SET deleted_at = ?2 WHERE id = ?1",
        params![recent_id, now - 5 * MS_PER_DAY],
    )
    .unwrap();
    drop(conn);

    // Re-init triggers purge > 30 days
    let mut core2 = CoreInstance::new();
    let init_res = call(
        &mut core2,
        "init",
        json!({ "data_dir": dir.path().to_string_lossy() }),
    );
    assert_eq!(init_res["ok"], true);
    assert_eq!(init_res["data"]["purged_deleted_count"], 1);

    // old_id cannot be restored (purged), whereas recent_id CAN be restored!
    let rest_old = call(&mut core2, "restore_transaction", json!({ "id": old_id }));
    assert_eq!(rest_old["ok"], false);
    assert_eq!(rest_old["error"]["code"], "NOT_FOUND");

    let rest_recent = call(&mut core2, "restore_transaction", json!({ "id": recent_id }));
    assert_eq!(rest_recent["ok"], true);
}

#[test]
fn test_global_dispatch_entry_point() {
    let dir = TempDir::new().unwrap();
    let init_resp: Value = serde_json::from_str(&dispatch(
        &json!({
            "cmd": "init",
            "payload": { "data_dir": dir.path().to_string_lossy() }
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(init_resp["ok"], true);

    let set_resp: Value = serde_json::from_str(&dispatch(
        &json!({
            "cmd": "set_setting",
            "payload": { "key": "theme", "value": "dark" }
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(set_resp["ok"], true);
    assert_eq!(set_resp["data"]["theme"], "dark");
}


#[test]
fn test_day_and_year_summaries_and_empty_zero_safety() {
    let (_dir, mut core) = setup_core();

    // Empty summary must not crash and must return 0s, share=0, biggest_expense=null
    let empty_day = call(
        &mut core,
        "get_summary",
        json!({
            "period": { "kind": "day", "key": "2026-11-26" },
            "today": "2026-11-26"
        }),
    );
    assert_eq!(empty_day["ok"], true);
    assert_eq!(empty_day["data"]["expense_total"], 0);
    assert_eq!(empty_day["data"]["income_total"], 0);
    assert_eq!(empty_day["data"]["balance"], 0);
    assert_eq!(empty_day["data"]["avg_per_day"], 0);
    assert!(empty_day["data"]["biggest_expense"].is_null());
    assert_eq!(empty_day["data"]["series"].as_array().unwrap().len(), 30);

    let makan_id = find_category_id(&mut core, "expense", "Makan");
    call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 120_000,
            "category_id": makan_id,
            "occurred_on": "2025-06-10",
            "note": "Tahun lalu"
        }),
    );
    call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 240_000,
            "category_id": makan_id,
            "occurred_on": "2026-11-26",
            "note": "Hari ini"
        }),
    );

    let day_sum = call(
        &mut core,
        "get_summary",
        json!({
            "period": { "kind": "day", "key": "2026-11-26" },
            "today": "2026-11-26"
        }),
    );
    assert_eq!(day_sum["ok"], true);
    assert_eq!(day_sum["data"]["expense_total"], 240_000);
    // 26 days elapsed in Nov 2026: 240_000 / 26 = 9230.76 -> rounds to 9231
    assert_eq!(day_sum["data"]["month_avg_per_day"], 9_231);
    assert_eq!(day_sum["data"]["period"]["can_next"], false);

    let year_sum = call(
        &mut core,
        "get_summary",
        json!({
            "period": { "kind": "year", "key": "2026" },
            "today": "2026-11-26"
        }),
    );
    assert_eq!(year_sum["ok"], true);
    assert_eq!(year_sum["data"]["expense_total"], 240_000);
    // Yearly series contains the 2 years with data (2025 and 2026)
    let yr_series = year_sum["data"]["series"].as_array().unwrap();
    assert_eq!(yr_series.len(), 2);
    assert_eq!(yr_series[0]["key"], "2025");
    assert_eq!(yr_series[1]["key"], "2026");
    assert_eq!(
        year_sum["data"]["year_months_series"].as_array().unwrap().len(),
        12
    );
}

#[test]
fn test_last_active_category_and_edge_validations() {
    // Calling command before init -> NOT_INITIALIZED
    let mut uninit = CoreInstance::new();
    let pre = call(&mut uninit, "get_settings", json!({}));
    assert_eq!(pre["ok"], false);
    assert_eq!(pre["error"]["code"], "NOT_INITIALIZED");

    let (dir, mut core) = setup_core();

    // Archive 3 out of 4 default income categories -> allowed; archiving the 4th -> LAST_ACTIVE_CATEGORY
    let inc_cats = call(
        &mut core,
        "list_categories",
        json!({ "kind": "income", "include_archived": false }),
    );
    let ids: Vec<String> = inc_cats["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 4);

    for id in &ids[0..3] {
        let r = call(&mut core, "archive_category", json!({ "id": id }));
        assert_eq!(r["ok"], true);
    }
    let last_attempt = call(&mut core, "archive_category", json!({ "id": ids[3] }));
    assert_eq!(last_attempt["ok"], false);
    assert_eq!(last_attempt["error"]["code"], "LAST_ACTIVE_CATEGORY");

    // Note > 140 chars -> NOTE_TOO_LONG
    let makan_id = find_category_id(&mut core, "expense", "Makan");
    let too_long_note = "a".repeat(141);
    let note_err = call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 10_000,
            "category_id": makan_id,
            "occurred_on": "2026-11-26",
            "note": too_long_note
        }),
    );
    assert_eq!(note_err["ok"], false);
    assert_eq!(note_err["error"]["code"], "NOTE_TOO_LONG");

    // Future date is allowed and flagged with is_future=true
    let fut_tx = call(
        &mut core,
        "add_transaction",
        json!({
            "kind": "expense",
            "amount": 10_000,
            "category_id": makan_id,
            "occurred_on": "2099-12-31",
            "note": "Masa depan"
        }),
    );
    assert_eq!(fut_tx["ok"], true);
    assert_eq!(fut_tx["data"]["is_future"], true);

    // Invalid backup validations: wrong app & unsupported schema_version
    let wrong_app_path = dir.path().join("wrong_app.json");
    fs::write(
        &wrong_app_path,
        json!({
            "app": "other",
            "schema_version": 1,
            "categories": [],
            "transactions": []
        })
        .to_string(),
    )
    .unwrap();
    let r_app = call(
        &mut core,
        "import_json",
        json!({ "from_path": wrong_app_path.to_string_lossy(), "mode": "merge" }),
    );
    assert_eq!(r_app["ok"], false);
    assert_eq!(r_app["error"]["code"], "INVALID_BACKUP_APP");

    let future_schema_path = dir.path().join("future_schema.json");
    fs::write(
        &future_schema_path,
        json!({
            "app": "duitku",
            "schema_version": 99,
            "categories": [],
            "transactions": []
        })
        .to_string(),
    )
    .unwrap();
    let r_ver = call(
        &mut core,
        "import_json",
        json!({ "from_path": future_schema_path.to_string_lossy(), "mode": "merge" }),
    );
    assert_eq!(r_ver["ok"], false);
    assert_eq!(r_ver["error"]["code"], "UNSUPPORTED_SCHEMA_VERSION");
}
