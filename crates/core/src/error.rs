use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DomainError {
    #[error("Core belum diinisialisasi. Panggil perintah 'init' terlebih dahulu.")]
    NotInitialized,

    #[error("Format JSON permintaan tidak valid: {0}")]
    InvalidRequestJson(String),

    #[error("Perintah tidak dikenal: {0}")]
    UnknownCommand(String),

    #[error("Payload perintah tidak valid: {0}")]
    InvalidPayload(String),

    #[error("Nominal harus antara Rp1 sampai Rp999.999.999.999")]
    InvalidAmount,

    #[error("Format nominal Rupiah tidak valid: {0}")]
    InvalidRupiahFormat(String),

    #[error("Tanggal tidak valid (harus YYYY-MM-DD antara 1970-01-01 dan 2100-12-31): {0}")]
    InvalidDate(String),

    #[error("Periode tidak valid: {0}")]
    InvalidPeriod(String),

    #[error("Jenis transaksi/kategori harus 'expense' atau 'income'")]
    InvalidKind,

    #[error("Catatan maksimal 140 karakter")]
    NoteTooLong,

    #[error("Kategori tidak ditemukan")]
    CategoryNotFound,

    #[error("Jenis kategori tidak sesuai dengan jenis transaksi")]
    CategoryKindMismatch,

    #[error("Kategori sedang diarsipkan dan tidak dapat dipilih untuk transaksi baru")]
    CategoryArchived,

    #[error("Nama kategori harus 1–24 karakter")]
    InvalidCategoryName,

    #[error("Nama kategori '{0}' sudah digunakan untuk jenis ini")]
    DuplicateCategoryName(String),

    #[error("Format warna kategori harus #RRGGBB")]
    InvalidColor,

    #[error("Ikon kategori tidak boleh kosong")]
    InvalidIcon,

    #[error("Kategori sistem tidak boleh dihapus permanen")]
    SystemCategoryProtected,

    #[error("Kategori sudah memiliki transaksi dan hanya dapat diarsipkan")]
    CategoryHasTransactions,

    #[error("Minimal harus ada satu kategori aktif untuk setiap jenis")]
    LastActiveCategory,

    #[error("Data tidak ditemukan")]
    NotFound,

    #[error("Nilai pengaturan tidak valid untuk '{key}': {value}")]
    InvalidSettingValue { key: String, value: String },

    #[error("Konfirmasi wajib diberikan untuk tindakan destruktif")]
    ConfirmationRequired,

    #[error("File backup JSON tidak valid: {0}")]
    InvalidBackupJson(String),

    #[error("File backup bukan milik aplikasi Duitku")]
    InvalidBackupApp,

    #[error("Versi skema backup ({0}) tidak didukung oleh versi aplikasi ini")]
    UnsupportedSchemaVersion(i64),

    #[error("Field wajib dalam backup tidak lengkap: {0}")]
    MissingBackupFields(String),

    #[error("Kesalahan berkas: {0}")]
    IoError(String),

    #[error("Kesalahan database: {0}")]
    DbError(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiErrorBody {
    pub code: &'static str,
    pub message: String,
}

impl DomainError {
    pub fn code(&self) -> &'static str {
        match self {
            DomainError::NotInitialized => "NOT_INITIALIZED",
            DomainError::InvalidRequestJson(_) => "INVALID_REQUEST_JSON",
            DomainError::UnknownCommand(_) => "UNKNOWN_COMMAND",
            DomainError::InvalidPayload(_) => "INVALID_PAYLOAD",
            DomainError::InvalidAmount => "INVALID_AMOUNT",
            DomainError::InvalidRupiahFormat(_) => "INVALID_RUPIAH_FORMAT",
            DomainError::InvalidDate(_) => "INVALID_DATE",
            DomainError::InvalidPeriod(_) => "INVALID_PERIOD",
            DomainError::InvalidKind => "INVALID_KIND",
            DomainError::NoteTooLong => "NOTE_TOO_LONG",
            DomainError::CategoryNotFound => "CATEGORY_NOT_FOUND",
            DomainError::CategoryKindMismatch => "CATEGORY_KIND_MISMATCH",
            DomainError::CategoryArchived => "CATEGORY_ARCHIVED",
            DomainError::InvalidCategoryName => "INVALID_CATEGORY_NAME",
            DomainError::DuplicateCategoryName(_) => "DUPLICATE_CATEGORY_NAME",
            DomainError::InvalidColor => "INVALID_COLOR",
            DomainError::InvalidIcon => "INVALID_ICON",
            DomainError::SystemCategoryProtected => "SYSTEM_CATEGORY_PROTECTED",
            DomainError::CategoryHasTransactions => "CATEGORY_HAS_TRANSACTIONS",
            DomainError::LastActiveCategory => "LAST_ACTIVE_CATEGORY",
            DomainError::NotFound => "NOT_FOUND",
            DomainError::InvalidSettingValue { .. } => "INVALID_SETTING_VALUE",
            DomainError::ConfirmationRequired => "CONFIRMATION_REQUIRED",
            DomainError::InvalidBackupJson(_) => "INVALID_BACKUP_JSON",
            DomainError::InvalidBackupApp => "INVALID_BACKUP_APP",
            DomainError::UnsupportedSchemaVersion(_) => "UNSUPPORTED_SCHEMA_VERSION",
            DomainError::MissingBackupFields(_) => "MISSING_BACKUP_FIELDS",
            DomainError::IoError(_) => "IO_ERROR",
            DomainError::DbError(_) => "DB_ERROR",
        }
    }

    pub fn to_api_error(&self) -> ApiErrorBody {
        ApiErrorBody {
            code: self.code(),
            message: self.to_string(),
        }
    }
}

impl From<rusqlite::Error> for DomainError {
    fn from(err: rusqlite::Error) -> Self {
        DomainError::DbError(err.to_string())
    }
}

impl From<std::io::Error> for DomainError {
    fn from(err: std::io::Error) -> Self {
        DomainError::IoError(err.to_string())
    }
}

impl From<csv::Error> for DomainError {
    fn from(err: csv::Error) -> Self {
        DomainError::IoError(err.to_string())
    }
}
