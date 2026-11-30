use std::collections::BTreeMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

pub const APP_IDENTIFIER: &str = "duitku";
pub const CURRENT_SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Deserialize)]
pub struct DispatchRequest {
    pub cmd: String,
    #[serde(default = "default_empty_object")]
    pub payload: Value,
}

fn default_empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

#[derive(Debug, Serialize)]
pub struct DispatchSuccess<T: Serialize> {
    pub ok: bool,
    pub data: T,
}

#[derive(Debug, Serialize)]
pub struct DispatchFailure {
    pub ok: bool,
    pub error: crate::error::ApiErrorBody,
}

/// Deserializes SQLite/JSON integer flags (`0`/`1`) while also tolerating booleans (`false`/`true`).
pub fn deserialize_flag<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Value::deserialize(deserializer)?;
    match val {
        Value::Number(n) => {
            let v = n
                .as_i64()
                .ok_or_else(|| serde::de::Error::custom("flag harus berupa integer 0 atau 1"))?;
            Ok(if v != 0 { 1 } else { 0 })
        }
        Value::Bool(b) => Ok(if b { 1 } else { 0 }),
        _ => Err(serde::de::Error::custom("flag harus berupa 0/1 atau boolean")),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub icon: String,
    pub color_hex: String,
    pub sort_order: i64,
    #[serde(deserialize_with = "deserialize_flag")]
    pub is_system: i64,
    #[serde(deserialize_with = "deserialize_flag")]
    pub is_archived: i64,
    pub created_at: i64,
    #[serde(default)]
    pub tx_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupCategory {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub icon: String,
    pub color_hex: String,
    #[serde(default)]
    pub sort_order: i64,
    #[serde(default, deserialize_with = "deserialize_flag")]
    pub is_system: i64,
    #[serde(default, deserialize_with = "deserialize_flag")]
    pub is_archived: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionRecord {
    pub id: String,
    pub kind: String,
    pub amount: i64,
    pub category_id: String,
    pub occurred_on: String,
    #[serde(default)]
    pub note: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionView {
    pub id: String,
    pub kind: String,
    pub amount: i64,
    pub display_amount: String,
    pub formatted_amount: String,
    pub category_id: String,
    pub category_name: String,
    pub category_icon: String,
    pub category_color_hex: String,
    pub occurred_on: String,
    pub occurred_label: String,
    pub is_future: bool,
    pub note: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyGroupSummary {
    pub occurred_on: String,
    pub date_label: String,
    pub income_total: i64,
    pub expense_total: i64,
    pub net_total: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListTransactionsResponse {
    pub items: Vec<TransactionView>,
    pub daily_totals: Vec<DailyGroupSummary>,
    pub total_count: i64,
    pub limit: i64,
    pub offset: i64,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryPeriodInfo {
    pub kind: String,
    pub key: String,
    pub start: String,
    pub end: String,
    pub label: String,
    pub prev_key: Option<String>,
    pub next_key: Option<String>,
    pub can_prev: bool,
    pub can_next: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategorySummaryItem {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color_hex: String,
    pub total: i64,
    pub share: f64,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesItem {
    pub key: String,
    pub label: String,
    pub income_total: i64,
    pub expense_total: i64,
    pub tx_count: i64,
    pub delta_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BiggestExpenseItem {
    pub id: String,
    pub amount: i64,
    pub category_id: String,
    pub category_name: String,
    pub category_icon: String,
    pub category_color_hex: String,
    pub occurred_on: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeakDaySummary {
    pub occurred_on: String,
    pub label: String,
    pub total: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrevPeriodSummary {
    pub key: String,
    pub label: String,
    pub income_total: i64,
    pub expense_total: i64,
    pub balance: i64,
    pub delta_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryResponse {
    pub period: SummaryPeriodInfo,
    pub income_total: i64,
    pub expense_total: i64,
    pub balance: i64,
    pub tx_count: i64,
    pub days_in_period: i64,
    pub days_elapsed: i64,
    pub avg_per_day: i64,
    pub projected_expense: i64,
    pub safe_to_spend_per_day: i64,
    pub active_days: i64,
    pub categories: Vec<CategorySummaryItem>,
    pub series: Vec<SeriesItem>,
    pub biggest_expense: Option<BiggestExpenseItem>,
    pub prev_period: Option<PrevPeriodSummary>,
    pub has_income: bool,
    pub delta_pct: Option<f64>,
    pub is_current_period: bool,
    pub is_future_period: bool,
    pub month_avg_per_day: i64,
    pub peak_day: Option<PeakDaySummary>,
    pub recent_transactions: Vec<TransactionView>,
    pub year_months_series: Vec<SeriesItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupDocument {
    pub app: String,
    pub schema_version: i64,
    pub exported_at: i64,
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    pub categories: Vec<BackupCategory>,
    pub transactions: Vec<TransactionRecord>,
}

#[derive(Debug, Serialize)]
pub struct CsvExportRow<'a> {
    pub schema_version: i64,
    pub exported_at: i64,
    pub id: &'a str,
    pub kind: &'a str,
    pub amount: i64,
    pub category_id: &'a str,
    pub category_name: &'a str,
    pub occurred_on: &'a str,
    pub note: &'a str,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

// Command payloads

#[derive(Debug, Deserialize)]
pub struct InitPayload {
    pub data_dir: String,
}

#[derive(Debug, Serialize)]
pub struct InitResponse {
    pub db_path: String,
    pub schema_version: i64,
    pub purged_deleted_count: usize,
    pub settings: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct AddTransactionPayload {
    pub kind: String,
    pub amount: i64,
    pub category_id: String,
    pub occurred_on: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateTransactionPayload {
    pub id: String,
    #[serde(default)]
    pub kind: Option<String>,
    pub amount: i64,
    pub category_id: String,
    pub occurred_on: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct IdPayload {
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub struct ListTransactionsPayload {
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub category_ids: Option<Vec<String>>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct SummaryPeriodRequest {
    pub kind: String,
    pub key: String,
}

#[derive(Debug, Deserialize)]
pub struct GetSummaryPayload {
    pub period: SummaryPeriodRequest,
    #[serde(default)]
    pub today: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListCategoriesPayload {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub include_archived: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpsertCategoryPayload {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    pub icon: String,
    pub color_hex: String,
}

#[derive(Debug, Deserialize)]
pub struct ArchiveCategoryPayload {
    pub id: String,
    #[serde(default = "default_true")]
    pub archived: bool,
    #[serde(default)]
    pub hard_delete: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct SetSettingPayload {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Deserialize)]
pub struct ExportPayload {
    pub to_path: String,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ExportResponse {
    pub path: String,
    pub exported_at: i64,
    pub categories_count: usize,
    pub transactions_count: usize,
}

#[derive(Debug, Deserialize)]
pub struct ImportJsonPayload {
    pub from_path: String,
    pub mode: String,
}

#[derive(Debug, Serialize)]
pub struct ImportJsonResponse {
    pub mode: String,
    pub categories_imported: usize,
    pub transactions_inserted: usize,
    pub transactions_updated: usize,
    pub transactions_skipped: usize,
}

#[derive(Debug, Deserialize)]
pub struct WipeDataPayload {
    #[serde(default)]
    pub confirm: bool,
}
