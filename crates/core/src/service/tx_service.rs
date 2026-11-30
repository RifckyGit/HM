use chrono::NaiveDate;
use rusqlite::Connection;
use uuid::Uuid;

use crate::db::now_epoch_ms;
use crate::error::DomainError;
use crate::models::{
    AddTransactionPayload, IdPayload, ListTransactionsPayload, ListTransactionsResponse,
    TransactionRecord, TransactionView, UpdateTransactionPayload,
};
use crate::money::validate_amount;
use crate::period::parse_and_validate_date;
use crate::repo::{category_repo, tx_repo};
use crate::service::category_service::validate_kind;

pub const MAX_NOTE_CHARS: usize = 140;

pub fn validate_note(note: &str) -> Result<String, DomainError> {
    let trimmed = note.trim();
    if trimmed.chars().count() > MAX_NOTE_CHARS {
        return Err(DomainError::NoteTooLong);
    }
    Ok(trimmed.to_string())
}

pub fn add_transaction(
    conn: &Connection,
    payload: AddTransactionPayload,
    today: NaiveDate,
) -> Result<TransactionView, DomainError> {
    validate_kind(&payload.kind)?;
    validate_amount(payload.amount)?;
    parse_and_validate_date(&payload.occurred_on)?;
    let note = validate_note(&payload.note)?;

    let cat = category_repo::get_by_id(conn, &payload.category_id)?
        .ok_or(DomainError::CategoryNotFound)?;

    if cat.kind != payload.kind {
        return Err(DomainError::CategoryKindMismatch);
    }
    if cat.is_archived != 0 {
        return Err(DomainError::CategoryArchived);
    }

    let now = now_epoch_ms();
    let rec = TransactionRecord {
        id: Uuid::new_v4().to_string(),
        kind: payload.kind,
        amount: payload.amount,
        category_id: payload.category_id,
        occurred_on: payload.occurred_on,
        note,
        created_at: now,
        updated_at: now,
        deleted_at: None,
    };

    tx_repo::insert(conn, &rec)?;
    tx_repo::get_view_by_id(conn, &rec.id, today)?.ok_or(DomainError::NotFound)
}

pub fn update_transaction(
    conn: &Connection,
    payload: UpdateTransactionPayload,
    today: NaiveDate,
) -> Result<TransactionView, DomainError> {
    let existing =
        tx_repo::get_record_by_id(conn, &payload.id, false)?.ok_or(DomainError::NotFound)?;

    let target_kind = match payload.kind {
        Some(ref k) => {
            validate_kind(k)?;
            k.clone()
        }
        None => existing.kind.clone(),
    };

    validate_amount(payload.amount)?;
    parse_and_validate_date(&payload.occurred_on)?;
    let note = match payload.note {
        Some(ref n) => validate_note(n)?,
        None => existing.note.clone(),
    };

    let cat = category_repo::get_by_id(conn, &payload.category_id)?
        .ok_or(DomainError::CategoryNotFound)?;
    if cat.kind != target_kind {
        return Err(DomainError::CategoryKindMismatch);
    }
    // If changing to a different category, disallow archived category
    if cat.is_archived != 0 && cat.id != existing.category_id {
        return Err(DomainError::CategoryArchived);
    }

    let updated_at = now_epoch_ms().max(existing.updated_at + 1);
    let ok = tx_repo::update(
        conn,
        &existing.id,
        &target_kind,
        payload.amount,
        &payload.category_id,
        &payload.occurred_on,
        &note,
        updated_at,
    )?;
    if !ok {
        return Err(DomainError::NotFound);
    }

    tx_repo::get_view_by_id(conn, &existing.id, today)?.ok_or(DomainError::NotFound)
}

pub fn delete_transaction(
    conn: &Connection,
    payload: IdPayload,
) -> Result<serde_json::Value, DomainError> {
    let existing =
        tx_repo::get_record_by_id(conn, &payload.id, false)?.ok_or(DomainError::NotFound)?;
    let now = now_epoch_ms();
    let updated_at = now.max(existing.updated_at + 1);
    let ok = tx_repo::soft_delete(conn, &existing.id, now, updated_at)?;
    if !ok {
        return Err(DomainError::NotFound);
    }
    Ok(serde_json::json!({
        "id": existing.id,
        "deleted_at": now,
        "updated_at": updated_at
    }))
}

pub fn restore_transaction(
    conn: &Connection,
    payload: IdPayload,
    today: NaiveDate,
) -> Result<TransactionView, DomainError> {
    let existing =
        tx_repo::get_record_by_id(conn, &payload.id, true)?.ok_or(DomainError::NotFound)?;
    if existing.deleted_at.is_none() {
        return tx_repo::get_view_by_id(conn, &existing.id, today)?.ok_or(DomainError::NotFound);
    }

    let updated_at = now_epoch_ms().max(existing.updated_at + 1);
    let ok = tx_repo::restore(conn, &existing.id, updated_at)?;
    if !ok {
        return Err(DomainError::NotFound);
    }
    tx_repo::get_view_by_id(conn, &existing.id, today)?.ok_or(DomainError::NotFound)
}

pub fn list_transactions(
    conn: &Connection,
    payload: ListTransactionsPayload,
    today: NaiveDate,
) -> Result<ListTransactionsResponse, DomainError> {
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
    if let Some(ref k) = payload.kind {
        if !k.is_empty() {
            validate_kind(k)?;
        }
    }

    let limit = payload.limit.unwrap_or(50).clamp(1, 200);
    let offset = payload.offset.unwrap_or(0).max(0);

    let filter = tx_repo::TxFilter {
        from: payload.from.filter(|s| !s.is_empty()),
        to: payload.to.filter(|s| !s.is_empty()),
        kind: payload.kind.filter(|s| !s.is_empty()),
        category_ids: payload.category_ids.unwrap_or_default(),
        q: payload.q.filter(|s| !s.trim().is_empty()),
        limit,
        offset,
    };

    tx_repo::list_filtered(conn, &filter, today)
}
