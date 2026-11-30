use std::collections::BTreeMap;

use rusqlite::Connection;

use crate::error::DomainError;
use crate::models::SetSettingPayload;
use crate::repo::settings_repo;

pub fn validate_setting(key: &str, value: &str) -> Result<(), DomainError> {
    if key.trim().is_empty() {
        return Err(DomainError::InvalidPayload(
            "key pengaturan tidak boleh kosong".to_string(),
        ));
    }
    match key {
        "theme" => {
            if !matches!(value, "system" | "light" | "dark") {
                return Err(DomainError::InvalidSettingValue {
                    key: key.to_string(),
                    value: value.to_string(),
                });
            }
        }
        "first_run_done" | "reminder_enabled" => {
            if !matches!(value, "true" | "false") {
                return Err(DomainError::InvalidSettingValue {
                    key: key.to_string(),
                    value: value.to_string(),
                });
            }
        }
        "currency" => {
            if value != "IDR" {
                return Err(DomainError::InvalidSettingValue {
                    key: key.to_string(),
                    value: value.to_string(),
                });
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn get_settings(conn: &Connection) -> Result<BTreeMap<String, String>, DomainError> {
    settings_repo::get_all(conn)
}

pub fn set_setting(
    conn: &Connection,
    payload: SetSettingPayload,
) -> Result<BTreeMap<String, String>, DomainError> {
    validate_setting(&payload.key, &payload.value)?;
    settings_repo::set(conn, &payload.key, &payload.value)?;
    settings_repo::get_all(conn)
}
