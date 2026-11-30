use rusqlite::Connection;
use uuid::Uuid;

use crate::db::now_epoch_ms;
use crate::error::DomainError;
use crate::models::{
    ArchiveCategoryPayload, Category, ListCategoriesPayload, UpsertCategoryPayload,
};
use crate::repo::category_repo;

pub fn validate_kind(kind: &str) -> Result<&str, DomainError> {
    match kind {
        "expense" | "income" => Ok(kind),
        _ => Err(DomainError::InvalidKind),
    }
}

pub fn validate_category_name(name: &str) -> Result<String, DomainError> {
    let trimmed = name.trim();
    let char_count = trimmed.chars().count();
    if !(1..=24).contains(&char_count) {
        return Err(DomainError::InvalidCategoryName);
    }
    Ok(trimmed.to_string())
}

pub fn validate_color_hex(color: &str) -> Result<String, DomainError> {
    let trimmed = color.trim();
    if trimmed.len() != 7 || !trimmed.starts_with('#') {
        return Err(DomainError::InvalidColor);
    }
    if !trimmed[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(DomainError::InvalidColor);
    }
    Ok(trimmed.to_uppercase())
}

pub fn validate_icon(icon: &str) -> Result<String, DomainError> {
    let trimmed = icon.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 32 {
        return Err(DomainError::InvalidIcon);
    }
    Ok(trimmed.to_string())
}

pub fn list_categories(
    conn: &Connection,
    payload: ListCategoriesPayload,
) -> Result<Vec<Category>, DomainError> {
    if let Some(ref k) = payload.kind {
        validate_kind(k)?;
    }
    category_repo::list(conn, payload.kind.as_deref(), payload.include_archived)
}

pub fn upsert_category(
    conn: &Connection,
    payload: UpsertCategoryPayload,
) -> Result<Category, DomainError> {
    validate_kind(&payload.kind)?;
    let name = validate_category_name(&payload.name)?;
    let color_hex = validate_color_hex(&payload.color_hex)?;
    let icon = validate_icon(&payload.icon)?;

    match payload.id {
        None => {
            // Ensure case-insensitive unique name per kind
            if category_repo::find_by_kind_and_name_ci(conn, &payload.kind, &name)?.is_some() {
                return Err(DomainError::DuplicateCategoryName(name));
            }
            let sort_order = category_repo::next_sort_order(conn, &payload.kind)?;
            let cat = Category {
                id: Uuid::new_v4().to_string(),
                name,
                kind: payload.kind,
                icon,
                color_hex,
                sort_order,
                is_system: 0,
                is_archived: 0,
                created_at: now_epoch_ms(),
                tx_count: 0,
            };
            category_repo::insert(conn, &cat)?;
            Ok(cat)
        }
        Some(id) => {
            let existing = category_repo::get_by_id(conn, &id)?
                .ok_or(DomainError::CategoryNotFound)?;

            if existing.kind != payload.kind {
                return Err(DomainError::CategoryKindMismatch);
            }

            if let Some(dup) = category_repo::find_by_kind_and_name_ci(conn, &existing.kind, &name)?
            {
                if dup.id != existing.id {
                    return Err(DomainError::DuplicateCategoryName(name));
                }
            }

            // System categories can rename and change color; preserve system icon
            let effective_icon = if existing.is_system != 0 {
                existing.icon.clone()
            } else {
                icon
            };

            category_repo::update(conn, &existing.id, &name, &effective_icon, &color_hex)?;
            category_repo::get_by_id(conn, &existing.id)?.ok_or(DomainError::CategoryNotFound)
        }
    }
}

pub fn archive_or_delete_category(
    conn: &Connection,
    payload: ArchiveCategoryPayload,
) -> Result<serde_json::Value, DomainError> {
    let existing = category_repo::get_by_id(conn, &payload.id)?
        .ok_or(DomainError::CategoryNotFound)?;

    if payload.hard_delete {
        if existing.is_system != 0 {
            return Err(DomainError::SystemCategoryProtected);
        }
        let tx_count = category_repo::count_transactions_referencing(conn, &existing.id)?;
        if tx_count > 0 {
            return Err(DomainError::CategoryHasTransactions);
        }
        if existing.is_archived == 0 {
            let active_count = category_repo::count_active_by_kind(conn, &existing.kind)?;
            if active_count <= 1 {
                return Err(DomainError::LastActiveCategory);
            }
        }
        category_repo::hard_delete(conn, &existing.id)?;
        return Ok(serde_json::json!({
            "id": existing.id,
            "deleted": true
        }));
    }

    if payload.archived && existing.is_archived == 0 {
        let active_count = category_repo::count_active_by_kind(conn, &existing.kind)?;
        if active_count <= 1 {
            return Err(DomainError::LastActiveCategory);
        }
    }

    category_repo::set_archived(conn, &existing.id, payload.archived)?;
    let updated =
        category_repo::get_by_id(conn, &existing.id)?.ok_or(DomainError::CategoryNotFound)?;
    Ok(serde_json::to_value(updated).unwrap_or(serde_json::Value::Null))
}
