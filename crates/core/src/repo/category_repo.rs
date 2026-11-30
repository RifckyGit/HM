use rusqlite::{params, Connection, OptionalExtension};

use crate::error::DomainError;
use crate::models::{BackupCategory, Category};

fn map_category_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Category> {
    Ok(Category {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        icon: row.get(3)?,
        color_hex: row.get(4)?,
        sort_order: row.get(5)?,
        is_system: row.get(6)?,
        is_archived: row.get(7)?,
        created_at: row.get(8)?,
        tx_count: row.get(9)?,
    })
}

pub fn list(
    conn: &Connection,
    kind: Option<&str>,
    include_archived: bool,
) -> Result<Vec<Category>, DomainError> {
    let mut sql = String::from(
        "SELECT
            c.id, c.name, c.kind, c.icon, c.color_hex,
            c.sort_order, c.is_system, c.is_archived, c.created_at,
            (SELECT COUNT(*) FROM transactions t WHERE t.category_id = c.id) AS tx_count
         FROM categories c
         WHERE 1 = 1",
    );

    if kind.is_some() {
        sql.push_str(" AND c.kind = ?1");
    }
    if !include_archived {
        sql.push_str(" AND c.is_archived = 0");
    }
    sql.push_str(" ORDER BY c.is_archived ASC, c.sort_order ASC, c.created_at ASC, c.name ASC");

    let mut stmt = conn.prepare(&sql)?;
    let mut out = Vec::new();
    if let Some(k) = kind {
        let rows = stmt.query_map(params![k], map_category_row)?;
        for r in rows {
            out.push(r?);
        }
    } else {
        let rows = stmt.query_map([], map_category_row)?;
        for r in rows {
            out.push(r?);
        }
    }
    Ok(out)
}

pub fn get_by_id(conn: &Connection, id: &str) -> Result<Option<Category>, DomainError> {
    let cat = conn
        .query_row(
            "SELECT
                c.id, c.name, c.kind, c.icon, c.color_hex,
                c.sort_order, c.is_system, c.is_archived, c.created_at,
                (SELECT COUNT(*) FROM transactions t WHERE t.category_id = c.id) AS tx_count
             FROM categories c
             WHERE c.id = ?1",
            params![id],
            map_category_row,
        )
        .optional()?;
    Ok(cat)
}

pub fn find_by_kind_and_name_ci(
    conn: &Connection,
    kind: &str,
    name: &str,
) -> Result<Option<Category>, DomainError> {
    // SQLite's built-in LOWER() handles ASCII; also scan categories of that kind for full Unicode case-insensitive match.
    let cats = list(conn, Some(kind), true)?;
    let needle = name.to_lowercase();
    Ok(cats.into_iter().find(|c| c.name.to_lowercase() == needle))
}

pub fn count_active_by_kind(conn: &Connection, kind: &str) -> Result<i64, DomainError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM categories WHERE kind = ?1 AND is_archived = 0",
        params![kind],
        |row| row.get(0),
    )?;
    Ok(count)
}

pub fn count_transactions_referencing(
    conn: &Connection,
    category_id: &str,
) -> Result<i64, DomainError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM transactions WHERE category_id = ?1",
        params![category_id],
        |row| row.get(0),
    )?;
    Ok(count)
}

pub fn next_sort_order(conn: &Connection, kind: &str) -> Result<i64, DomainError> {
    let max_order: i64 = conn.query_row(
        "SELECT COALESCE(MAX(sort_order), 0) FROM categories WHERE kind = ?1",
        params![kind],
        |row| row.get(0),
    )?;
    Ok(max_order + 1)
}

pub fn insert(conn: &Connection, cat: &Category) -> Result<(), DomainError> {
    conn.execute(
        "INSERT INTO categories (id, name, kind, icon, color_hex, sort_order, is_system, is_archived, created_at)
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

pub fn update(
    conn: &Connection,
    id: &str,
    name: &str,
    icon: &str,
    color_hex: &str,
) -> Result<(), DomainError> {
    conn.execute(
        "UPDATE categories SET name = ?2, icon = ?3, color_hex = ?4 WHERE id = ?1",
        params![id, name, icon, color_hex],
    )?;
    Ok(())
}

pub fn set_archived(conn: &Connection, id: &str, archived: bool) -> Result<(), DomainError> {
    let flag = if archived { 1_i64 } else { 0_i64 };
    conn.execute(
        "UPDATE categories SET is_archived = ?2 WHERE id = ?1",
        params![id, flag],
    )?;
    Ok(())
}

pub fn hard_delete(conn: &Connection, id: &str) -> Result<(), DomainError> {
    conn.execute("DELETE FROM categories WHERE id = ?1", params![id])?;
    Ok(())
}

pub fn list_all_for_backup(conn: &Connection) -> Result<Vec<BackupCategory>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, kind, icon, color_hex, sort_order, is_system, is_archived, created_at
         FROM categories
         ORDER BY kind ASC, sort_order ASC, created_at ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(BackupCategory {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            icon: row.get(3)?,
            color_hex: row.get(4)?,
            sort_order: row.get(5)?,
            is_system: row.get(6)?,
            is_archived: row.get(7)?,
            created_at: row.get(8)?,
        })
    })?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}
