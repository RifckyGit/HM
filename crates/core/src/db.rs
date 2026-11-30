use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, Transaction};
use uuid::Uuid;

use crate::error::DomainError;
use crate::models::CURRENT_SCHEMA_VERSION;

const MIGRATION_001_INIT: &str = include_str!("../migrations/001_init.sql");
pub const PURGE_SOFT_DELETE_DAYS: i64 = 30;
pub const MS_PER_DAY: i64 = 86_400_000;

pub fn now_epoch_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub struct DefaultCategorySeed {
    pub name: &'static str,
    pub kind: &'static str,
    pub icon: &'static str,
    pub color_hex: &'static str,
    pub sort_order: i64,
    pub is_system: i64,
}

pub const DEFAULT_CATEGORIES: &[DefaultCategorySeed] = &[
    // Expense
    DefaultCategorySeed {
        name: "Makan",
        kind: "expense",
        icon: "utensils",
        color_hex: "#F59E0B",
        sort_order: 1,
        is_system: 1,
    },
    DefaultCategorySeed {
        name: "Jajan",
        kind: "expense",
        icon: "cup-soda",
        color_hex: "#EC4899",
        sort_order: 2,
        is_system: 1,
    },
    DefaultCategorySeed {
        name: "Barang",
        kind: "expense",
        icon: "shopping-bag",
        color_hex: "#6366F1",
        sort_order: 3,
        is_system: 1,
    },
    DefaultCategorySeed {
        name: "Darurat",
        kind: "expense",
        icon: "first-aid",
        color_hex: "#EF4444",
        sort_order: 4,
        is_system: 1,
    },
    DefaultCategorySeed {
        name: "Lainnya",
        kind: "expense",
        icon: "dots",
        color_hex: "#64748B",
        sort_order: 5,
        is_system: 0,
    },
    // Income
    DefaultCategorySeed {
        name: "Gaji",
        kind: "income",
        icon: "wallet",
        color_hex: "#10B981",
        sort_order: 1,
        is_system: 1,
    },
    DefaultCategorySeed {
        name: "Bonus",
        kind: "income",
        icon: "gift",
        color_hex: "#0EA5E9",
        sort_order: 2,
        is_system: 0,
    },
    DefaultCategorySeed {
        name: "Freelance",
        kind: "income",
        icon: "laptop",
        color_hex: "#8B5CF6",
        sort_order: 3,
        is_system: 0,
    },
    DefaultCategorySeed {
        name: "Lainnya",
        kind: "income",
        icon: "plus",
        color_hex: "#64748B",
        sort_order: 4,
        is_system: 0,
    },
];

pub const DEFAULT_SETTINGS: &[(&str, &str)] = &[
    ("theme", "system"),
    ("currency", "IDR"),
    ("locale", "id-ID"),
    ("first_run_done", "false"),
    ("reminder_enabled", "false"),
];

pub struct InitOutcome {
    pub conn: Connection,
    pub db_path: PathBuf,
    pub purged_count: usize,
}

/// Opens `<data_dir>/duitku.db`, configures required SQLite PRAGMAs, runs migrations,
/// seeds first-run categories/settings if empty, and purges soft-deleted rows > 30 days.
pub fn open_and_initialize(data_dir: &Path) -> Result<InitOutcome, DomainError> {
    fs::create_dir_all(data_dir)?;
    let db_path = data_dir.join("duitku.db");
    let mut conn = Connection::open(&db_path)?;

    apply_pragmas(&conn)?;
    run_migrations(&mut conn)?;
    seed_if_needed(&mut conn)?;
    let purged_count = purge_expired_soft_deletes(&conn, now_epoch_ms())?;

    Ok(InitOutcome {
        conn,
        db_path,
        purged_count,
    })
}

pub fn apply_pragmas(conn: &Connection) -> Result<(), DomainError> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_millis(5_000))?;
    Ok(())
}

pub fn run_migrations(conn: &mut Connection) -> Result<(), DomainError> {
    let current_user_version: i64 =
        conn.pragma_query_value(None, "user_version", |row| row.get(0))?;

    if current_user_version < 1 {
        let tx = conn.transaction()?;
        tx.execute_batch(MIGRATION_001_INIT)?;
        let now = now_epoch_ms();
        tx.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            params![1_i64, now],
        )?;
        tx.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
        tx.commit()?;
    }

    Ok(())
}

pub fn seed_if_needed(conn: &mut Connection) -> Result<(), DomainError> {
    let tx = conn.transaction()?;
    seed_defaults_in_tx(&tx, false)?;
    tx.commit()?;
    Ok(())
}

/// Seeds default categories (when categories table is empty or `force_categories` is true)
/// and inserts missing default settings.
pub fn seed_defaults_in_tx(tx: &Transaction<'_>, force_categories: bool) -> Result<(), DomainError> {
    let cat_count: i64 =
        tx.query_row("SELECT COUNT(*) FROM categories", [], |row| row.get(0))?;

    let now = now_epoch_ms();
    if force_categories || cat_count == 0 {
        for seed in DEFAULT_CATEGORIES {
            let id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO categories (id, name, kind, icon, color_hex, sort_order, is_system, is_archived, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)",
                params![
                    id,
                    seed.name,
                    seed.kind,
                    seed.icon,
                    seed.color_hex,
                    seed.sort_order,
                    seed.is_system,
                    now
                ],
            )?;
        }
    }

    for (key, value) in DEFAULT_SETTINGS {
        tx.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
    }

    Ok(())
}

/// Purges soft-deleted transactions whose `deleted_at` is older than 30 days from `now_ms`.
pub fn purge_expired_soft_deletes(conn: &Connection, now_ms: i64) -> Result<usize, DomainError> {
    let cutoff = now_ms - (PURGE_SOFT_DELETE_DAYS * MS_PER_DAY);
    let deleted = conn.execute(
        "DELETE FROM transactions WHERE deleted_at IS NOT NULL AND deleted_at < ?1",
        params![cutoff],
    )?;
    Ok(deleted)
}
