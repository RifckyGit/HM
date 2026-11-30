use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::error::DomainError;
use crate::models::{
    BiggestExpenseItem, DailyGroupSummary, ListTransactionsResponse, TransactionRecord,
    TransactionView,
};
use crate::money::{format_rupiah, format_signed_rupiah};
use crate::period::{format_date_header_id, format_date_id_long, parse_and_validate_date};

#[derive(Debug, Clone)]
pub struct PeriodTotalsRow {
    pub income_total: i64,
    pub expense_total: i64,
    pub tx_count: i64,
    pub active_days: i64,
}

#[derive(Debug, Clone)]
pub struct RawCategoryExpenseAgg {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color_hex: String,
    pub total: i64,
    pub count: i64,
}

#[derive(Debug, Clone)]
pub struct TxFilter {
    pub from: Option<String>,
    pub to: Option<String>,
    pub kind: Option<String>,
    pub category_ids: Vec<String>,
    pub q: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

fn escape_like_pattern(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '%' => out.push_str("\\%"),
            '_' => out.push_str("\\_"),
            other => out.push(other),
        }
    }
    out
}

fn row_to_tx_view(row: &rusqlite::Row<'_>, today: NaiveDate) -> rusqlite::Result<TransactionView> {
    let id: String = row.get(0)?;
    let kind: String = row.get(1)?;
    let amount: i64 = row.get(2)?;
    let category_id: String = row.get(3)?;
    let category_name: String = row.get(4)?;
    let category_icon: String = row.get(5)?;
    let category_color_hex: String = row.get(6)?;
    let occurred_on: String = row.get(7)?;
    let note: String = row.get(8)?;
    let created_at: i64 = row.get(9)?;
    let updated_at: i64 = row.get(10)?;
    let deleted_at: Option<i64> = row.get(11)?;

    let (occurred_label, is_future) = match parse_and_validate_date(&occurred_on) {
        Ok(d) => (format_date_id_long(d), d > today),
        Err(_) => (occurred_on.clone(), false),
    };

    Ok(TransactionView {
        id,
        display_amount: format_rupiah(amount),
        formatted_amount: format_signed_rupiah(&kind, amount),
        kind,
        amount,
        category_id,
        category_name,
        category_icon,
        category_color_hex,
        occurred_on,
        occurred_label,
        is_future,
        note,
        created_at,
        updated_at,
        deleted_at,
    })
}

pub fn get_record_by_id(
    conn: &Connection,
    id: &str,
    include_deleted: bool,
) -> Result<Option<TransactionRecord>, DomainError> {
    let sql = if include_deleted {
        "SELECT id, kind, amount, category_id, occurred_on, note, created_at, updated_at, deleted_at
         FROM transactions WHERE id = ?1"
    } else {
        "SELECT id, kind, amount, category_id, occurred_on, note, created_at, updated_at, deleted_at
         FROM transactions WHERE id = ?1 AND deleted_at IS NULL"
    };

    let rec = conn
        .query_row(sql, params![id], |row| {
            Ok(TransactionRecord {
                id: row.get(0)?,
                kind: row.get(1)?,
                amount: row.get(2)?,
                category_id: row.get(3)?,
                occurred_on: row.get(4)?,
                note: row.get(5)?,
                created_at: row.get(6)?,
                updated_at: row.get(7)?,
                deleted_at: row.get(8)?,
            })
        })
        .optional()?;
    Ok(rec)
}

pub fn get_view_by_id(
    conn: &Connection,
    id: &str,
    today: NaiveDate,
) -> Result<Option<TransactionView>, DomainError> {
    let view = conn
        .query_row(
            "SELECT
                t.id, t.kind, t.amount, t.category_id,
                c.name, c.icon, c.color_hex,
                t.occurred_on, t.note, t.created_at, t.updated_at, t.deleted_at
             FROM transactions t
             JOIN categories c ON c.id = t.category_id
             WHERE t.id = ?1 AND t.deleted_at IS NULL",
            params![id],
            |row| row_to_tx_view(row, today),
        )
        .optional()?;
    Ok(view)
}

pub fn insert(conn: &Connection, tx: &TransactionRecord) -> Result<(), DomainError> {
    conn.execute(
        "INSERT INTO transactions
            (id, kind, amount, category_id, occurred_on, note, created_at, updated_at, deleted_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            tx.id,
            tx.kind,
            tx.amount,
            tx.category_id,
            tx.occurred_on,
            tx.note,
            tx.created_at,
            tx.updated_at,
            tx.deleted_at
        ],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn update(
    conn: &Connection,
    id: &str,
    kind: &str,
    amount: i64,
    category_id: &str,
    occurred_on: &str,
    note: &str,
    updated_at: i64,
) -> Result<bool, DomainError> {
    let changed = conn.execute(
        "UPDATE transactions
         SET kind = ?2,
             amount = ?3,
             category_id = ?4,
             occurred_on = ?5,
             note = ?6,
             updated_at = ?7
         WHERE id = ?1 AND deleted_at IS NULL",
        params![id, kind, amount, category_id, occurred_on, note, updated_at],
    )?;
    Ok(changed > 0)
}

pub fn soft_delete(
    conn: &Connection,
    id: &str,
    deleted_at: i64,
    updated_at: i64,
) -> Result<bool, DomainError> {
    let changed = conn.execute(
        "UPDATE transactions
         SET deleted_at = ?2, updated_at = ?3
         WHERE id = ?1 AND deleted_at IS NULL",
        params![id, deleted_at, updated_at],
    )?;
    Ok(changed > 0)
}

pub fn restore(conn: &Connection, id: &str, updated_at: i64) -> Result<bool, DomainError> {
    let changed = conn.execute(
        "UPDATE transactions
         SET deleted_at = NULL, updated_at = ?2
         WHERE id = ?1 AND deleted_at IS NOT NULL",
        params![id, updated_at],
    )?;
    Ok(changed > 0)
}

fn build_filter_clause(filter: &TxFilter) -> (String, Vec<SqlValue>) {
    let mut where_sql = String::from(" WHERE t.deleted_at IS NULL");
    let mut bind_vals: Vec<SqlValue> = Vec::new();

    if let Some(ref from) = filter.from {
        where_sql.push_str(" AND t.occurred_on >= ?");
        bind_vals.push(SqlValue::Text(from.clone()));
    }
    if let Some(ref to) = filter.to {
        where_sql.push_str(" AND t.occurred_on <= ?");
        bind_vals.push(SqlValue::Text(to.clone()));
    }
    if let Some(ref kind) = filter.kind {
        where_sql.push_str(" AND t.kind = ?");
        bind_vals.push(SqlValue::Text(kind.clone()));
    }
    if !filter.category_ids.is_empty() {
        let placeholders: Vec<&str> = filter.category_ids.iter().map(|_| "?").collect();
        where_sql.push_str(" AND t.category_id IN (");
        where_sql.push_str(&placeholders.join(","));
        where_sql.push(')');
        for cid in &filter.category_ids {
            bind_vals.push(SqlValue::Text(cid.clone()));
        }
    }
    if let Some(ref q) = filter.q {
        let trimmed = q.trim();
        if !trimmed.is_empty() {
            let escaped = format!("%{}%", escape_like_pattern(&trimmed.to_lowercase()));
            where_sql.push_str(
                " AND (LOWER(t.note) LIKE ? ESCAPE '\\' OR LOWER(c.name) LIKE ? ESCAPE '\\')",
            );
            bind_vals.push(SqlValue::Text(escaped.clone()));
            bind_vals.push(SqlValue::Text(escaped));
        }
    }

    (where_sql, bind_vals)
}

pub fn list_filtered(
    conn: &Connection,
    filter: &TxFilter,
    today: NaiveDate,
) -> Result<ListTransactionsResponse, DomainError> {
    let (where_sql, bind_vals) = build_filter_clause(filter);

    let count_sql = format!(
        "SELECT COUNT(*) FROM transactions t JOIN categories c ON c.id = t.category_id{where_sql}"
    );
    let total_count: i64 =
        conn.query_row(&count_sql, params_from_iter(bind_vals.iter()), |row| {
            row.get(0)
        })?;

    let mut page_binds = bind_vals.clone();
    page_binds.push(SqlValue::Integer(filter.limit));
    page_binds.push(SqlValue::Integer(filter.offset));

    let items_sql = format!(
        "SELECT
            t.id, t.kind, t.amount, t.category_id,
            c.name, c.icon, c.color_hex,
            t.occurred_on, t.note, t.created_at, t.updated_at, t.deleted_at
         FROM transactions t
         JOIN categories c ON c.id = t.category_id
         {where_sql}
         ORDER BY t.occurred_on DESC, t.created_at DESC, t.id DESC
         LIMIT ? OFFSET ?"
    );

    let mut stmt = conn.prepare(&items_sql)?;
    let rows = stmt.query_map(params_from_iter(page_binds.iter()), |row| {
        row_to_tx_view(row, today)
    })?;

    let mut items = Vec::new();
    let mut distinct_dates: Vec<String> = Vec::new();
    for r in rows {
        let view = r?;
        if distinct_dates.last() != Some(&view.occurred_on) {
            distinct_dates.push(view.occurred_on.clone());
        }
        items.push(view);
    }

    // Aggregate daily totals strictly in SQL for all distinct dates visible on this page
    let mut daily_totals = Vec::new();
    if !distinct_dates.is_empty() {
        let placeholders: Vec<&str> = distinct_dates.iter().map(|_| "?").collect();
        let mut group_binds = bind_vals;
        for d in &distinct_dates {
            group_binds.push(SqlValue::Text(d.clone()));
        }

        let group_sql = format!(
            "SELECT
                t.occurred_on,
                COALESCE(SUM(CASE WHEN t.kind = 'income' THEN t.amount ELSE 0 END), 0) AS inc,
                COALESCE(SUM(CASE WHEN t.kind = 'expense' THEN t.amount ELSE 0 END), 0) AS exp
             FROM transactions t
             JOIN categories c ON c.id = t.category_id
             {where_sql}
             AND t.occurred_on IN ({})
             GROUP BY t.occurred_on
             ORDER BY t.occurred_on DESC",
            placeholders.join(",")
        );

        let mut g_stmt = conn.prepare(&group_sql)?;
        let g_rows = g_stmt.query_map(params_from_iter(group_binds.iter()), |row| {
            let occurred_on: String = row.get(0)?;
            let income_total: i64 = row.get(1)?;
            let expense_total: i64 = row.get(2)?;
            let date_label = match parse_and_validate_date(&occurred_on) {
                Ok(d) => format_date_header_id(d, today),
                Err(_) => occurred_on.clone(),
            };
            Ok(DailyGroupSummary {
                occurred_on,
                date_label,
                income_total,
                expense_total,
                net_total: income_total - expense_total,
            })
        })?;

        for gr in g_rows {
            daily_totals.push(gr?);
        }
    }

    let has_more = filter.offset + (items.len() as i64) < total_count;

    Ok(ListTransactionsResponse {
        items,
        daily_totals,
        total_count,
        limit: filter.limit,
        offset: filter.offset,
        has_more,
    })
}

pub fn aggregate_period_totals(
    conn: &Connection,
    start: &str,
    end: &str,
) -> Result<PeriodTotalsRow, DomainError> {
    let row = conn.query_row(
        "SELECT
            COALESCE(SUM(CASE WHEN kind = 'income' THEN amount ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN kind = 'expense' THEN amount ELSE 0 END), 0),
            COUNT(*),
            COUNT(DISTINCT CASE WHEN kind = 'expense' THEN occurred_on END)
         FROM transactions
         WHERE deleted_at IS NULL
           AND occurred_on >= ?1
           AND occurred_on <= ?2",
        params![start, end],
        |r| {
            Ok(PeriodTotalsRow {
                income_total: r.get(0)?,
                expense_total: r.get(1)?,
                tx_count: r.get(2)?,
                active_days: r.get(3)?,
            })
        },
    )?;
    Ok(row)
}

pub fn aggregate_expense_by_category(
    conn: &Connection,
    start: &str,
    end: &str,
) -> Result<Vec<RawCategoryExpenseAgg>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT
            c.id,
            c.name,
            c.icon,
            c.color_hex,
            COALESCE(SUM(t.amount), 0) AS total,
            COUNT(t.id) AS cnt
         FROM transactions t
         JOIN categories c ON c.id = t.category_id
         WHERE t.deleted_at IS NULL
           AND t.kind = 'expense'
           AND t.occurred_on >= ?1
           AND t.occurred_on <= ?2
         GROUP BY c.id, c.name, c.icon, c.color_hex
         ORDER BY total DESC, cnt DESC, c.name ASC",
    )?;
    let rows = stmt.query_map(params![start, end], |r| {
        Ok(RawCategoryExpenseAgg {
            id: r.get(0)?,
            name: r.get(1)?,
            icon: r.get(2)?,
            color_hex: r.get(3)?,
            total: r.get(4)?,
            count: r.get(5)?,
        })
    })?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn find_biggest_expense(
    conn: &Connection,
    start: &str,
    end: &str,
) -> Result<Option<BiggestExpenseItem>, DomainError> {
    let item = conn
        .query_row(
            "SELECT
                t.id, t.amount, t.category_id,
                c.name, c.icon, c.color_hex,
                t.occurred_on, t.note
             FROM transactions t
             JOIN categories c ON c.id = t.category_id
             WHERE t.deleted_at IS NULL
               AND t.kind = 'expense'
               AND t.occurred_on >= ?1
               AND t.occurred_on <= ?2
             ORDER BY t.amount DESC, t.occurred_on DESC, t.created_at DESC
             LIMIT 1",
            params![start, end],
            |r| {
                Ok(BiggestExpenseItem {
                    id: r.get(0)?,
                    amount: r.get(1)?,
                    category_id: r.get(2)?,
                    category_name: r.get(3)?,
                    category_icon: r.get(4)?,
                    category_color_hex: r.get(5)?,
                    occurred_on: r.get(6)?,
                    note: r.get(7)?,
                })
            },
        )
        .optional()?;
    Ok(item)
}

pub fn find_peak_expense_day(
    conn: &Connection,
    start: &str,
    end: &str,
) -> Result<Option<(String, i64)>, DomainError> {
    let item = conn
        .query_row(
            "SELECT occurred_on, SUM(amount) AS day_total
             FROM transactions
             WHERE deleted_at IS NULL
               AND kind = 'expense'
               AND occurred_on >= ?1
               AND occurred_on <= ?2
             GROUP BY occurred_on
             ORDER BY day_total DESC, occurred_on DESC
             LIMIT 1",
            params![start, end],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?;
    Ok(item)
}

pub fn aggregate_daily_series(
    conn: &Connection,
    start: &str,
    end: &str,
) -> Result<BTreeMap<String, (i64, i64, i64)>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT
            occurred_on,
            COALESCE(SUM(CASE WHEN kind = 'income' THEN amount ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN kind = 'expense' THEN amount ELSE 0 END), 0),
            COUNT(*)
         FROM transactions
         WHERE deleted_at IS NULL
           AND occurred_on >= ?1
           AND occurred_on <= ?2
         GROUP BY occurred_on
         ORDER BY occurred_on ASC",
    )?;
    let rows = stmt.query_map(params![start, end], |r| {
        Ok((
            r.get::<_, String>(0)?,
            (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?),
        ))
    })?;

    let mut map = BTreeMap::new();
    for r in rows {
        let (k, v) = r?;
        map.insert(k, v);
    }
    Ok(map)
}

pub fn aggregate_monthly_series(
    conn: &Connection,
    year_start: &str,
    year_end: &str,
) -> Result<BTreeMap<String, (i64, i64, i64)>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT
            SUBSTR(occurred_on, 1, 7) AS ym,
            COALESCE(SUM(CASE WHEN kind = 'income' THEN amount ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN kind = 'expense' THEN amount ELSE 0 END), 0),
            COUNT(*)
         FROM transactions
         WHERE deleted_at IS NULL
           AND occurred_on >= ?1
           AND occurred_on <= ?2
         GROUP BY ym
         ORDER BY ym ASC",
    )?;
    let rows = stmt.query_map(params![year_start, year_end], |r| {
        Ok((
            r.get::<_, String>(0)?,
            (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?),
        ))
    })?;

    let mut map = BTreeMap::new();
    for r in rows {
        let (k, v) = r?;
        map.insert(k, v);
    }
    Ok(map)
}

pub fn aggregate_yearly_series(
    conn: &Connection,
) -> Result<Vec<(String, i64, i64, i64)>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT
            SUBSTR(occurred_on, 1, 4) AS yr,
            COALESCE(SUM(CASE WHEN kind = 'income' THEN amount ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN kind = 'expense' THEN amount ELSE 0 END), 0),
            COUNT(*)
         FROM transactions
         WHERE deleted_at IS NULL
         GROUP BY yr
         ORDER BY yr ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn list_recent_in_period(
    conn: &Connection,
    start: &str,
    end: &str,
    limit: i64,
    today: NaiveDate,
) -> Result<Vec<TransactionView>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT
            t.id, t.kind, t.amount, t.category_id,
            c.name, c.icon, c.color_hex,
            t.occurred_on, t.note, t.created_at, t.updated_at, t.deleted_at
         FROM transactions t
         JOIN categories c ON c.id = t.category_id
         WHERE t.deleted_at IS NULL
           AND t.occurred_on >= ?1
           AND t.occurred_on <= ?2
         ORDER BY t.occurred_on DESC, t.created_at DESC, t.id DESC
         LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![start, end, limit], |r| row_to_tx_view(r, today))?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn list_for_export(
    conn: &Connection,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<Vec<(TransactionRecord, String)>, DomainError> {
    let mut sql = String::from(
        "SELECT
            t.id, t.kind, t.amount, t.category_id,
            t.occurred_on, t.note, t.created_at, t.updated_at, t.deleted_at,
            c.name
         FROM transactions t
         JOIN categories c ON c.id = t.category_id
         WHERE t.deleted_at IS NULL",
    );
    let mut binds: Vec<SqlValue> = Vec::new();
    if let Some(f) = from {
        sql.push_str(" AND t.occurred_on >= ?");
        binds.push(SqlValue::Text(f.to_string()));
    }
    if let Some(t_date) = to {
        sql.push_str(" AND t.occurred_on <= ?");
        binds.push(SqlValue::Text(t_date.to_string()));
    }
    sql.push_str(" ORDER BY t.occurred_on ASC, t.created_at ASC, t.id ASC");

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(binds.iter()), |r| {
        let rec = TransactionRecord {
            id: r.get(0)?,
            kind: r.get(1)?,
            amount: r.get(2)?,
            category_id: r.get(3)?,
            occurred_on: r.get(4)?,
            note: r.get(5)?,
            created_at: r.get(6)?,
            updated_at: r.get(7)?,
            deleted_at: r.get(8)?,
        };
        let cat_name: String = r.get(9)?;
        Ok((rec, cat_name))
    })?;

    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}
