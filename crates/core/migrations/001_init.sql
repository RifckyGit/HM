CREATE TABLE IF NOT EXISTS categories (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  kind        TEXT NOT NULL CHECK (kind IN ('expense','income')),
  icon        TEXT NOT NULL,
  color_hex   TEXT NOT NULL,
  sort_order  INTEGER NOT NULL DEFAULT 0,
  is_system   INTEGER NOT NULL DEFAULT 0,
  is_archived INTEGER NOT NULL DEFAULT 0,
  created_at  INTEGER NOT NULL,
  UNIQUE (kind, name)
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_cat_kind_name_ci
  ON categories(kind, LOWER(name));

CREATE TABLE IF NOT EXISTS transactions (
  id          TEXT PRIMARY KEY,
  kind        TEXT NOT NULL CHECK (kind IN ('expense','income')),
  amount      INTEGER NOT NULL CHECK (amount > 0),
  category_id TEXT NOT NULL REFERENCES categories(id),
  occurred_on TEXT NOT NULL,
  note        TEXT NOT NULL DEFAULT '',
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  deleted_at  INTEGER
);

CREATE INDEX IF NOT EXISTS idx_tx_date
  ON transactions(occurred_on DESC) WHERE deleted_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_tx_kind_date
  ON transactions(kind, occurred_on) WHERE deleted_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_tx_cat
  ON transactions(category_id, occurred_on);

CREATE TABLE IF NOT EXISTS settings (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS schema_migrations (
  version    INTEGER PRIMARY KEY,
  applied_at INTEGER NOT NULL
);
