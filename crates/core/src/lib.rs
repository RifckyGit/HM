pub mod db;
pub mod error;
pub mod models;
pub mod money;
pub mod period;
pub mod repo;
pub mod service;

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use chrono::Local;
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::error::DomainError;
use crate::models::{
    AddTransactionPayload, ArchiveCategoryPayload, DispatchFailure, DispatchRequest,
    DispatchSuccess, ExportPayload, GetSummaryPayload, IdPayload, ImportJsonPayload, InitPayload,
    InitResponse, ListCategoriesPayload, ListTransactionsPayload, SetSettingPayload,
    UpdateTransactionPayload, UpsertCategoryPayload, WipeDataPayload, CURRENT_SCHEMA_VERSION,
};
use crate::period::parse_and_validate_date;
use crate::service::{
    backup_service, category_service, settings_service, summary_service, tx_service,
};

/// Stateful core instance owning a single SQLite connection.
#[derive(Default)]
pub struct CoreInstance {
    conn: Option<Connection>,
}

impl CoreInstance {
    pub fn new() -> Self {
        Self { conn: None }
    }

    pub fn dispatch(&mut self, request_json: &str) -> String {
        match self.dispatch_inner(request_json) {
            Ok(data) => serialize_success(data),
            Err(err) => serialize_failure(&err),
        }
    }

    fn require_conn(&self) -> Result<&Connection, DomainError> {
        self.conn.as_ref().ok_or(DomainError::NotInitialized)
    }

    fn require_conn_mut(&mut self) -> Result<&mut Connection, DomainError> {
        self.conn.as_mut().ok_or(DomainError::NotInitialized)
    }

    fn dispatch_inner(&mut self, request_json: &str) -> Result<Value, DomainError> {
        let req: DispatchRequest = serde_json::from_str(request_json)
            .map_err(|e| DomainError::InvalidRequestJson(e.to_string()))?;

        let today = Local::now().date_naive();

        match req.cmd.as_str() {
            "init" => {
                let payload: InitPayload = parse_payload(req.payload)?;
                if payload.data_dir.trim().is_empty() {
                    return Err(DomainError::InvalidPayload(
                        "data_dir tidak boleh kosong".to_string(),
                    ));
                }
                let outcome = db::open_and_initialize(Path::new(&payload.data_dir))?;
                let settings = settings_service::get_settings(&outcome.conn)?;
                let db_path = outcome.db_path.to_string_lossy().into_owned();
                self.conn = Some(outcome.conn);
                to_json_value(InitResponse {
                    db_path,
                    schema_version: CURRENT_SCHEMA_VERSION,
                    purged_deleted_count: outcome.purged_count,
                    settings,
                })
            }
            "add_transaction" => {
                let payload: AddTransactionPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                to_json_value(tx_service::add_transaction(conn, payload, today)?)
            }
            "update_transaction" => {
                let payload: UpdateTransactionPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                to_json_value(tx_service::update_transaction(conn, payload, today)?)
            }
            "delete_transaction" => {
                let payload: IdPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                Ok(tx_service::delete_transaction(conn, payload)?)
            }
            "restore_transaction" => {
                let payload: IdPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                to_json_value(tx_service::restore_transaction(conn, payload, today)?)
            }
            "list_transactions" => {
                let payload: ListTransactionsPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                to_json_value(tx_service::list_transactions(conn, payload, today)?)
            }
            "get_summary" => {
                let payload: GetSummaryPayload = parse_payload(req.payload)?;
                let effective_today = match payload.today {
                    Some(ref t_str) if !t_str.is_empty() => parse_and_validate_date(t_str)?,
                    _ => today,
                };
                let conn = self.require_conn()?;
                to_json_value(summary_service::get_summary_at(
                    conn,
                    payload,
                    effective_today,
                )?)
            }
            "list_categories" => {
                let payload: ListCategoriesPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                to_json_value(category_service::list_categories(conn, payload)?)
            }
            "upsert_category" => {
                let payload: UpsertCategoryPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                to_json_value(category_service::upsert_category(conn, payload)?)
            }
            "archive_category" => {
                let payload: ArchiveCategoryPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                Ok(category_service::archive_or_delete_category(conn, payload)?)
            }
            "delete_category" => {
                let payload: IdPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                Ok(category_service::archive_or_delete_category(
                    conn,
                    ArchiveCategoryPayload {
                        id: payload.id,
                        archived: false,
                        hard_delete: true,
                    },
                )?)
            }
            "get_settings" => {
                let conn = self.require_conn()?;
                to_json_value(settings_service::get_settings(conn)?)
            }
            "set_setting" => {
                let payload: SetSettingPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                to_json_value(settings_service::set_setting(conn, payload)?)
            }
            "export_json" => {
                let payload: ExportPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                to_json_value(backup_service::export_json(conn, payload)?)
            }
            "export_csv" => {
                let payload: ExportPayload = parse_payload(req.payload)?;
                let conn = self.require_conn()?;
                to_json_value(backup_service::export_csv(conn, payload)?)
            }
            "import_json" => {
                let payload: ImportJsonPayload = parse_payload(req.payload)?;
                let conn = self.require_conn_mut()?;
                to_json_value(backup_service::import_json(conn, payload)?)
            }
            "wipe_data" => {
                let payload: WipeDataPayload = parse_payload(req.payload)?;
                let conn = self.require_conn_mut()?;
                Ok(backup_service::wipe_data(conn, payload)?)
            }
            unknown => Err(DomainError::UnknownCommand(unknown.to_string())),
        }
    }
}

fn parse_payload<T: DeserializeOwned>(value: Value) -> Result<T, DomainError> {
    serde_json::from_value(value).map_err(|e| DomainError::InvalidPayload(e.to_string()))
}

fn to_json_value<T: Serialize>(data: T) -> Result<Value, DomainError> {
    serde_json::to_value(data).map_err(|e| DomainError::IoError(e.to_string()))
}

fn serialize_success<T: Serialize>(data: T) -> String {
    serde_json::to_string(&DispatchSuccess { ok: true, data }).unwrap_or_else(|e| {
        format!(
            r#"{{"ok":false,"error":{{"code":"SERIALIZATION_ERROR","message":"{}"}}}}"#,
            e
        )
    })
}

fn serialize_failure(err: &DomainError) -> String {
    serde_json::to_string(&DispatchFailure {
        ok: false,
        error: err.to_api_error(),
    })
    .unwrap_or_else(|_| {
        r#"{"ok":false,"error":{"code":"INTERNAL_ERROR","message":"Kesalahan internal"}}"#
            .to_string()
    })
}

static GLOBAL_CORE: OnceLock<Mutex<CoreInstance>> = OnceLock::new();

/// Single-door JSON API entry point for Duitku core.
pub fn dispatch(request_json: &str) -> String {
    let mutex = GLOBAL_CORE.get_or_init(|| Mutex::new(CoreInstance::new()));
    match mutex.lock() {
        Ok(mut guard) => guard.dispatch(request_json),
        Err(poisoned) => {
            log::warn!("Core mutex poisoned; recovering inner instance");
            let mut guard = poisoned.into_inner();
            guard.dispatch(request_json)
        }
    }
}
