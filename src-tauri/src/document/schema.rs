//! v2 `.incask` SQLite schema (SPEC_v2 §2). Row storage `t_<id>` is created by `model`.

use crate::errors::AppResult;
use rusqlite::Connection;

pub const SCHEMA_VERSION: i32 = 1;

const DDL: &str = r#"
CREATE TABLE IF NOT EXISTS meta(
  key TEXT PRIMARY KEY,
  value TEXT
);
CREATE TABLE IF NOT EXISTS tables(
  id TEXT PRIMARY KEY,
  name TEXT UNIQUE NOT NULL,
  kind TEXT NOT NULL,
  key_column TEXT,
  header_signature TEXT,
  box_x REAL,
  box_y REAL,
  collapsed INTEGER DEFAULT 0,
  sort INTEGER
);
CREATE TABLE IF NOT EXISTS columns(
  table_id TEXT NOT NULL,
  name TEXT NOT NULL,
  display_name TEXT,
  type TEXT,
  date_format TEXT,
  sort INTEGER,
  PRIMARY KEY(table_id, name)
);
CREATE TABLE IF NOT EXISTS imports(
  id TEXT PRIMARY KEY,
  table_id TEXT NOT NULL,
  file_name TEXT,
  imported_at TEXT,
  rows_new INTEGER,
  rows_duplicate INTEGER,
  rows_invalid INTEGER
);
CREATE TABLE IF NOT EXISTS relationships(
  id TEXT PRIMARY KEY,
  from_table TEXT NOT NULL,
  from_col TEXT NOT NULL,
  to_table TEXT NOT NULL,
  to_col TEXT NOT NULL,
  cardinality TEXT NOT NULL,
  match_rate REAL,
  active INTEGER DEFAULT 1
);
CREATE TABLE IF NOT EXISTS analyses(
  table_id TEXT PRIMARY KEY,
  def_json TEXT NOT NULL,
  instruction TEXT NOT NULL,
  model TEXT,
  last_run_at TEXT,
  taxonomy_version INTEGER
);
CREATE TABLE IF NOT EXISTS cache(
  key TEXT PRIMARY KEY,
  fields_json TEXT,
  confidence REAL,
  reason TEXT
);
CREATE TABLE IF NOT EXISTS runs(
  id TEXT PRIMARY KEY,
  analysis_id TEXT,
  kind TEXT,
  started_at TEXT,
  finished_at TEXT,
  model TEXT,
  status TEXT,
  rows_total INTEGER,
  rows_done INTEGER,
  rows_cached INTEGER,
  rows_low INTEGER,
  rows_error INTEGER,
  tokens_in INTEGER,
  tokens_out INTEGER,
  cost REAL
);
CREATE TABLE IF NOT EXISTS report_pages(
  id TEXT PRIMARY KEY,
  name TEXT,
  sort INTEGER,
  x REAL, y REAL, w REAL, h REAL
);
CREATE TABLE IF NOT EXISTS visuals(
  id TEXT PRIMARY KEY,
  page_id TEXT NOT NULL,
  type TEXT NOT NULL,
  title TEXT,
  x REAL, y REAL, w REAL, h REAL, z INTEGER,
  fields_json TEXT NOT NULL,
  format_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS chat_messages(
  id TEXT PRIMARY KEY,
  scope TEXT,
  role TEXT,
  content TEXT,
  actions_json TEXT,
  created_at TEXT
);
"#;

pub const FORMAT_V2: &str = "incask-v2";

/// Apply the v2 schema and seed meta on an open connection.
pub fn init(conn: &Connection, app_version: &str) -> AppResult<()> {
    conn.execute_batch(DDL)?;
    set_meta(conn, "format", FORMAT_V2)?;
    set_meta(conn, "schema_version", &SCHEMA_VERSION.to_string())?;
    set_meta(conn, "created_by", &created_by())?;
    set_meta(conn, "app_version", app_version)?;
    Ok(())
}

fn created_by() -> String {
    let name = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "IncAsk".into());
    let name = name.trim();
    let name = if name.is_empty() { "IncAsk" } else { name };
    crate::redact::redact(name).chars().take(60).collect()
}

fn table_exists(conn: &Connection, name: &str) -> AppResult<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// Reject zip/v0.6 project databases and files written by a newer IncAsk.
pub fn verify(conn: &Connection) -> AppResult<()> {
    if !table_exists(conn, "meta")? {
        return Err(crate::errors::AppError::new("bad_file", "ไม่ใช่ไฟล์ IncAsk"));
    }
    let format = get_meta(conn, "format")?;
    if format.as_deref() != Some(FORMAT_V2) {
        if table_exists(conn, "tickets")? || table_exists(conn, "services")? {
            return Err(crate::errors::AppError::new(
                "old_project",
                "ไฟล์นี้เป็นโปรเจกต์แบบเก่า — ใช้เมนูนำเข้าโปรเจกต์เก่า",
            ));
        }
        return Err(crate::errors::AppError::new("bad_file", "ไม่ใช่ไฟล์ IncAsk"));
    }
    let version = get_meta(conn, "schema_version")?
        .and_then(|v| v.parse::<i32>().ok())
        .ok_or_else(|| crate::errors::AppError::new("bad_file", "ไม่ใช่ไฟล์ IncAsk"))?;
    if version > SCHEMA_VERSION {
        return Err(crate::errors::AppError::new(
            "newer_file",
            "ไฟล์นี้มาจาก IncAsk รุ่นใหม่กว่า — อัปเดตโปรแกรมก่อนเปิด",
        ));
    }
    if version != SCHEMA_VERSION || !table_exists(conn, "tables")? {
        return Err(crate::errors::AppError::new("bad_file", "ไม่ใช่ไฟล์ IncAsk"));
    }
    Ok(())
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

pub fn get_meta(conn: &Connection, key: &str) -> AppResult<Option<String>> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

pub fn table_count(conn: &Connection) -> AppResult<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM tables", [], |r| r.get(0))?)
}

/// Create a brand-new empty `.incask` database file.
pub fn create_empty_file(path: &std::path::Path, app_version: &str) -> AppResult<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    init(&conn, app_version)?;
    // Checkpoint so the file is a single complete SQLite DB without leftover WAL dependency.
    conn.execute_batch("PRAGMA journal_mode=DELETE;")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn empty_file_has_schema_version() {
        let dir = tempdir().unwrap();
        let p = dir.path().join("t.incask");
        create_empty_file(&p, "2.0.0-test").unwrap();
        let c = Connection::open(&p).unwrap();
        assert_eq!(get_meta(&c, "schema_version").unwrap().as_deref(), Some("1"));
        assert_eq!(get_meta(&c, "format").unwrap().as_deref(), Some(FORMAT_V2));
        assert_eq!(table_count(&c).unwrap(), 0);
        verify(&c).unwrap();
    }

    #[test]
    fn old_project_sqlite_is_rejected() {
        let dir = tempdir().unwrap();
        let p = dir.path().join("old.incask");
        let c = Connection::open(&p).unwrap();
        c.execute_batch(
            "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE tickets(id TEXT);
             INSERT INTO meta(key, value) VALUES('schema_version', '5');",
        )
        .unwrap();
        drop(c);
        let c = Connection::open(&p).unwrap();
        assert_eq!(verify(&c).unwrap_err().code, "old_project");
    }
}
