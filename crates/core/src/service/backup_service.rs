use std::collections::HashMap;
use std::fs;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use uuid::Uuid;

use crate::db::{now_epoch_ms, seed_defaults_in_tx, DEFAULT_SETTINGS};
use crate::error::DomainError;
use crate::models::{
    BackupCategory, BackupDocument, CsvExportRow, ExportPayload, ExportResponse,
    ImportJsonPayload, ImportJsonResponse, TransactionRecord, WipeDataPayload, APP_IDENTIFIER,
    CURRENT_SCHEMA_VERSION,
};
use crate::money::validate_amount;
use crate::period::parse_and_validate_date;
use crate::repo::{category_repo, settings_repo, tx_repo};
use crate::service::category_service::{
    validate_category_name, validate_color_hex, validate_icon, validate_kind,
};
use crate::service::settings_service::validate_setting;
use crate::service::tx_service::validate_note;

pub fn export_json(
    conn: &Connection,
    payload: ExportPayload,
) -> Result<ExportResponse, DomainError> {
    if let Some(ref f) = payload.from {
        if !f.is_empty() {
            parse_and_validate_date(f)?;
        }
    }
    if let Some(ref t) = payload.to {
        if !t.is_empty() {
            parse_and_validate_date(t)?;
        }
    }

    let exported_at = now_epoch_ms();
    let settings = settings_repo::get_all(conn)?;
    let categories = category_repo::list_all_for_backup(conn)?;
    let tx_pairs = tx_repo::list_for_export(
        conn,
        payload.from.as_deref().filter(|s| !s.is_empty()),
        payload.to.as_deref().filter(|s| !s.is_empty()),
    )?;
    let transactions: Vec<TransactionRecord> = tx_pairs.into_iter().map(|(tx, _)| tx).collect();

    let doc = BackupDocument {
        app: APP_IDENTIFIER.to_string(),
        schema_version: CURRENT_SCHEMA_VERSION,
        exported_at,
        settings,
        categories: categories.clone(),
        transactions: transactions.clone(),
    };

    let target_path = Path::new(&payload.to_path);
    if let Some(parent) = target_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let serialized = serde_json::to_string_pretty(&doc)
        .map_err(|e| DomainError::IoError(e.to_string()))?;
    fs::write(target_path, serialized)?;

    Ok(ExportResponse {
        path: payload.to_path,
        exported_at,
        categories_count: categories.len(),
        transactions_count: transactions.len(),
    })
}

pub fn export_csv(
    conn: &Connection,
    payload: ExportPayload,
) -> Result<ExportResponse, DomainError> {
    if let Some(ref f) = payload.from {
        if !f.is_empty() {
            parse_and_validate_date(f)?;
        }
    }
    if let Some(ref t) = payload.to {
        if !t.is_empty() {
            parse_and_validate_date(t)?;
        }
    }

    let exported_at = now_epoch_ms();
    let categories = category_repo::list_all_for_backup(conn)?;
    let tx_pairs = tx_repo::list_for_export(
        conn,
        payload.from.as_deref().filter(|s| !s.is_empty()),
        payload.to.as_deref().filter(|s| !s.is_empty()),
    )?;

    let target_path = Path::new(&payload.to_path);
    if let Some(parent) = target_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let mut wtr = csv::Writer::from_path(target_path)?;
    // Always write header even when transactions is empty
    if tx_pairs.is_empty() {
        wtr.write_record([
            "schema_version",
            "exported_at",
            "id",
            "kind",
            "amount",
            "category_id",
            "category_name",
            "occurred_on",
            "note",
            "created_at",
            "updated_at",
            "deleted_at",
        ])?;
    } else {
        for (tx, cat_name) in &tx_pairs {
            let row = CsvExportRow {
                schema_version: CURRENT_SCHEMA_VERSION,
                exported_at,
                id: &tx.id,
                kind: &tx.kind,
                amount: tx.amount,
                category_id: &tx.category_id,
                category_name: cat_name,
                occurred_on: &tx.occurred_on,
                note: &tx.note,
                created_at: tx.created_at,
                updated_at: tx.updated_at,
                deleted_at: tx.deleted_at,
            };
            wtr.serialize(row)?;
        }
    }
    wtr.flush()?;

    Ok(ExportResponse {
        path: payload.to_path,
        exported_at,
        categories_count: categories.len(),
        transactions_count: tx_pairs.len(),
    })
}

fn parse_and_validate_backup(raw_content: &str) -> Result<BackupDocument, DomainError> {
    let raw_val: Value = serde_json::from_str(raw_content)
        .map_err(|e| DomainError::InvalidBackupJson(e.to_string()))?;

    let obj = raw_val
        .as_object()
        .ok_or_else(|| DomainError::InvalidBackupJson("root harus berupa objek JSON".to_string()))?;

    let app_str = obj
        .get("app")
        .and_then(|v| v.as_str())
        .ok_or(DomainError::InvalidBackupApp)?;
    if app_str != APP_IDENTIFIER {
        return Err(DomainError::InvalidBackupApp);
    }

    let schema_val = obj
        .get("schema_version")
        .ok_or_else(|| DomainError::MissingBackupFields("schema_version".to_string()))?;
    let schema_ver = schema_val
        .as_i64()
        .ok_or_else(|| DomainError::InvalidBackupJson("schema_version harus integer".to_string()))?;
    if schema_ver < 1 || schema_ver > CURRENT_SCHEMA_VERSION {
        return Err(DomainError::UnsupportedSchemaVersion(schema_ver));
    }

    if !obj.get("categories").is_some_and(|v| v.is_array()) {
        return Err(DomainError::MissingBackupFields("categories".to_string()));
    }
    if !obj.get("transactions").is_some_and(|v| v.is_array()) {
        return Err(DomainError::MissingBackupFields("transactions".to_string()));
    }

    let mut doc: BackupDocument = serde_json::from_value(raw_val)
        .map_err(|e| DomainError::InvalidBackupJson(e.to_string()))?;

    // Validate all categories
    for cat in &mut doc.categories {
        if cat.id.trim().is_empty() {
            return Err(DomainError::InvalidBackupJson(
                "category.id kosong".to_string(),
            ));
        }
        validate_kind(&cat.kind)?;
        cat.name = validate_category_name(&cat.name)?;
        cat.color_hex = validate_color_hex(&cat.color_hex)?;
        cat.icon = validate_icon(&cat.icon)?;
    }

    // Validate all transactions
    for tx in &mut doc.transactions {
        if tx.id.trim().is_empty() {
            return Err(DomainError::InvalidBackupJson(
                "transaction.id kosong".to_string(),
            ));
        }
        validate_kind(&tx.kind)?;
        validate_amount(tx.amount)?;
        parse_and_validate_date(&tx.occurred_on)?;
        tx.note = validate_note(&tx.note)?;
    }

    // Validate known settings values
    for (k, v) in &doc.settings {
        validate_setting(k, v)?;
    }

    Ok(doc)
}

fn ensure_fallback_lainnya_in_tx(
    db_tx: &rusqlite::Transaction<'_>,
    kind: &str,
) -> Result<String, DomainError> {
    // Find existing "Lainnya" (case-insensitive) for this kind
    let mut stmt = db_tx.prepare("SELECT id, name FROM categories WHERE kind = ?1")?;
    let rows = stmt.query_map(params![kind], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for r in rows {
        let (id, name) = r?;
        if name.to_lowercase() == "lainnya" {
            return Ok(id);
        }
    }
    drop(stmt);

    let new_id = Uuid::new_v4().to_string();
    let icon = if kind == "income" { "plus" } else { "dots" };
    let max_order: i64 = db_tx.query_row(
        "SELECT COALESCE(MAX(sort_order), 0) FROM categories WHERE kind = ?1",
        params![kind],
        |r| r.get(0),
    )?;
    db_tx.execute(
        "INSERT INTO categories
            (id, name, kind, icon, color_hex, sort_order, is_system, is_archived, created_at)
         VALUES (?1, 'Lainnya', ?2, ?3, '#64748B', ?4, 0, 0, ?5)",
        params![new_id, kind, icon, max_order + 1, now_epoch_ms()],
    )?;
    Ok(new_id)
}

pub fn import_json(
    conn: &mut Connection,
    payload: ImportJsonPayload,
) -> Result<ImportJsonResponse, DomainError> {
    if !matches!(payload.mode.as_str(), "merge" | "replace") {
        return Err(DomainError::InvalidPayload(
            "mode import harus 'merge' atau 'replace'".to_string(),
        ));
    }

    let raw_content = fs::read_to_string(&payload.from_path)?;
    let doc = parse_and_validate_backup(&raw_content)?;

    let db_tx = conn.transaction()?;
    let mut categories_imported = 0_usize;
    let mut transactions_inserted = 0_usize;
    let mut transactions_updated = 0_usize;
    let mut transactions_skipped = 0_usize;

    if payload.mode == "replace" {
        db_tx.execute("DELETE FROM transactions", [])?;
        db_tx.execute("DELETE FROM categories", [])?;
        db_tx.execute("DELETE FROM settings", [])?;

        let mut inserted_cat_kinds: HashMap<String, String> = HashMap::new();
        for cat in &doc.categories {
            insert_backup_category(&db_tx, cat)?;
            inserted_cat_kinds.insert(cat.id.clone(), cat.kind.clone());
            categories_imported += 1;
        }

        // Ensure at least 1 active category per kind exists
        for req_kind in ["expense", "income"] {
            let active_cnt: i64 = db_tx.query_row(
                "SELECT COUNT(*) FROM categories WHERE kind = ?1 AND is_archived = 0",
                params![req_kind],
                |r| r.get(0),
            )?;
            if active_cnt == 0 {
                let fb_id = ensure_fallback_lainnya_in_tx(&db_tx, req_kind)?;
                db_tx.execute(
                    "UPDATE categories SET is_archived = 0 WHERE id = ?1",
                    params![fb_id],
                )?;
                inserted_cat_kinds.insert(fb_id, req_kind.to_string());
            }
        }

        // Insert transactions strictly atomically; rollback if category_id invalid or kind mismatch
        let mut seen_tx_ids = std::collections::HashSet::new();
        for tx in &doc.transactions {
            if !seen_tx_ids.insert(tx.id.clone()) {
                return Err(DomainError::InvalidBackupJson(format!(
                    "duplikat transaction id di backup: {}",
                    tx.id
                )));
            }
            let cat_kind = inserted_cat_kinds
                .get(&tx.category_id)
                .ok_or(DomainError::CategoryNotFound)?;
            if cat_kind != &tx.kind {
                return Err(DomainError::CategoryKindMismatch);
            }
            insert_tx_in_db_tx(&db_tx, tx, &tx.category_id)?;
            transactions_inserted += 1;
        }

        // Restore settings + defaults
        for (k, v) in DEFAULT_SETTINGS {
            db_tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)",
                params![k, v],
            )?;
        }
        for (k, v) in &doc.settings {
            db_tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, v],
            )?;
        }
        // After a successful backup replace, keep first_run_done="true" unless backup explicitly set otherwise
        if !doc.settings.contains_key("first_run_done") {
            db_tx.execute(
                "UPDATE settings SET value = 'true' WHERE key = 'first_run_done'",
                [],
            )?;
        }
    } else {
        // MERGE MODE
        // Map incoming category ID -> resolved DB category ID
        let mut cat_id_map: HashMap<String, (String, String)> = HashMap::new();

        for cat in &doc.categories {
            // 1) Try matching by ID
            let existing_by_id: Option<(String, String)> = db_tx
                .query_row(
                    "SELECT id, kind FROM categories WHERE id = ?1",
                    params![cat.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;

            if let Some((ref eid, ref ekind)) = existing_by_id {
                if ekind == &cat.kind {
                    cat_id_map.insert(cat.id.clone(), (eid.clone(), ekind.clone()));
                    continue;
                }
            }

            // 2) Fallback: match by kind + case-insensitive name
            let existing_by_name = find_cat_by_kind_and_name_in_tx(&db_tx, &cat.kind, &cat.name)?;
            if let Some(eid) = existing_by_name {
                cat_id_map.insert(cat.id.clone(), (eid, cat.kind.clone()));
                continue;
            }

            // 3) Insert as new category (new UUID only if ID collided with opposite kind)
            let new_id = if existing_by_id.is_some() {
                Uuid::new_v4().to_string()
            } else {
                cat.id.clone()
            };
            let mut to_insert = cat.clone();
            to_insert.id = new_id.clone();
            insert_backup_category(&db_tx, &to_insert)?;
            cat_id_map.insert(cat.id.clone(), (new_id, cat.kind.clone()));
            categories_imported += 1;
        }

        for tx in &doc.transactions {
            // Resolve category_id, falling back to "Lainnya" of same kind if unmappable
            let resolved_cat_id = if let Some((mapped_id, mapped_kind)) =
                cat_id_map.get(&tx.category_id)
            {
                if mapped_kind == &tx.kind {
                    mapped_id.clone()
                } else {
                    ensure_fallback_lainnya_in_tx(&db_tx, &tx.kind)?
                }
            } else {
                let db_cat_kind: Option<String> = db_tx
                    .query_row(
                        "SELECT kind FROM categories WHERE id = ?1",
                        params![tx.category_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                match db_cat_kind {
                    Some(k) if k == tx.kind => tx.category_id.clone(),
                    _ => ensure_fallback_lainnya_in_tx(&db_tx, &tx.kind)?,
                }
            };

            let existing_updated_at: Option<i64> = db_tx
                .query_row(
                    "SELECT updated_at FROM transactions WHERE id = ?1",
                    params![tx.id],
                    |r| r.get(0),
                )
                .optional()?;

            match existing_updated_at {
                None => {
                    insert_tx_in_db_tx(&db_tx, tx, &resolved_cat_id)?;
                    transactions_inserted += 1;
                }
                Some(old_updated_at) => {
                    if tx.updated_at > old_updated_at {
                        db_tx.execute(
                            "UPDATE transactions
                             SET kind = ?2,
                                 amount = ?3,
                                 category_id = ?4,
                                 occurred_on = ?5,
                                 note = ?6,
                                 created_at = ?7,
                                 updated_at = ?8,
                                 deleted_at = ?9
                             WHERE id = ?1",
                            params![
                                tx.id,
                                tx.kind,
                                tx.amount,
                                resolved_cat_id,
                                tx.occurred_on,
                                tx.note,
                                tx.created_at,
                                tx.updated_at,
                                tx.deleted_at
                            ],
                        )?;
                        transactions_updated += 1;
                    } else {
                        transactions_skipped += 1;
                    }
                }
            }
        }
    }

    db_tx.commit()?;

    Ok(ImportJsonResponse {
        mode: payload.mode,
        categories_imported,
        transactions_inserted,
        transactions_updated,
        transactions_skipped,
    })
}

fn find_cat_by_kind_and_name_in_tx(
    db_tx: &rusqlite::Transaction<'_>,
    kind: &str,
    name: &str,
) -> Result<Option<String>, DomainError> {
    let needle = name.to_lowercase();
    let mut stmt = db_tx.prepare("SELECT id, name FROM categories WHERE kind = ?1")?;
    let rows = stmt.query_map(params![kind], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for r in rows {
        let (id, db_name) = r?;
        if db_name.to_lowercase() == needle {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn insert_backup_category(
    db_tx: &rusqlite::Transaction<'_>,
    cat: &BackupCategory,
) -> Result<(), DomainError> {
    if find_cat_by_kind_and_name_in_tx(db_tx, &cat.kind, &cat.name)?.is_some() {
        return Err(DomainError::DuplicateCategoryName(cat.name.clone()));
    }
    db_tx.execute(
        "INSERT INTO categories
            (id, name, kind, icon, color_hex, sort_order, is_system, is_archived, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            cat.id,
            cat.name,
            cat.kind,
            cat.icon,
            cat.color_hex,
            cat.sort_order,
            cat.is_system,
            cat.is_archived,
            cat.created_at
        ],
    )?;
    Ok(())
}

fn insert_tx_in_db_tx(
    db_tx: &rusqlite::Transaction<'_>,
    tx: &TransactionRecord,
    category_id: &str,
) -> Result<(), DomainError> {
    db_tx.execute(
        "INSERT INTO transactions
            (id, kind, amount, category_id, occurred_on, note, created_at, updated_at, deleted_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            tx.id,
            tx.kind,
            tx.amount,
            category_id,
            tx.occurred_on,
            tx.note,
            tx.created_at,
            tx.updated_at,
            tx.deleted_at
        ],
    )?;
    Ok(())
}

pub fn wipe_data(
    conn: &mut Connection,
    payload: WipeDataPayload,
) -> Result<serde_json::Value, DomainError> {
    if !payload.confirm {
        return Err(DomainError::ConfirmationRequired);
    }

    let db_tx = conn.transaction()?;
    db_tx.execute("DELETE FROM transactions", [])?;
    db_tx.execute("DELETE FROM categories", [])?;
    db_tx.execute("DELETE FROM settings", [])?;
    seed_defaults_in_tx(&db_tx, true)?;
    db_tx.commit()?;

    let settings = settings_repo::get_all(conn)?;
    Ok(serde_json::json!({
        "wiped": true,
        "settings": settings
    }))
}
