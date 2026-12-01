//! Working-copy session for a `.incask` file (SPEC_v2 §1).

use super::lock::{self, LockHolder, LockInfo};
use super::schema;
use super::ui_state;
use crate::config::{self, RecentFile};
use crate::errors::{AppError, AppResult};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const RECOVERY_EVERY_MS: i64 = 120_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSessionDto {
    /// Null for an untitled file that has not been saved yet.
    pub path: Option<String>,
    pub name: String,
    pub dirty: bool,
    pub read_only: bool,
    pub table_count: i64,
    /// Who holds the lock when this window is read-only. Null when we hold it or the file is untitled.
    pub locked_by: Option<LockHolder>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoverableDto {
    pub id: String,
    pub path: Option<String>,
    pub name: String,
    pub table_count: i64,
    pub modified_at: i64,
}

#[derive(Debug)]
pub struct Session {
    /// Absolute path of the user-facing `.incask`, or None for unsaved new file.
    pub path: Option<PathBuf>,
    pub work_path: PathBuf,
    pub dirty: bool,
    pub read_only: bool,
    pub lock_holder: Option<LockInfo>,
    pub display_name: String,
    pub table_count: i64,
    pub dirty_since: Option<i64>,
    pub last_recovery_ms: Option<i64>,
}

impl Session {
    /// Open another connection to the working copy. The caller must not assume a transaction.
    pub fn connect(&self) -> AppResult<Connection> {
        open_work(&self.work_path)
    }

    pub fn dto(&self) -> FileSessionDto {
        FileSessionDto {
            path: self.path.as_ref().map(|p| display_path(p)),
            name: self.display_name.clone(),
            dirty: self.dirty,
            read_only: self.read_only,
            table_count: self.table_count,
            locked_by: self.lock_holder.as_ref().map(LockHolder::from),
        }
    }

    fn refresh_meta(&mut self) -> AppResult<()> {
        let conn = open_work(&self.work_path)?;
        schema::verify(&conn)?;
        self.table_count = schema::table_count(&conn)?;
        Ok(())
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn path_key(path: &Path) -> String {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let key = normalize_path(&canon);
    let mut h = Sha256::new();
    h.update(key.as_bytes());
    hex::encode(h.finalize())
}

fn normalize_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw.as_ref());
    let owned = if let Some(unc) = raw.strip_prefix(r"UNC\") {
        format!(r"\\{unc}")
    } else {
        raw.to_string()
    };
    #[cfg(windows)]
    {
        owned.replace('/', "\\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        owned
    }
}

fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw.as_ref());
    if let Some(unc) = raw.strip_prefix(r"UNC\") {
        format!(r"\\{unc}")
    } else {
        raw.to_string()
    }
}

fn ensure_incask(path: &Path) -> AppResult<()> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case("incask") {
        Ok(())
    } else {
        Err(AppError::new("bad_path", "ต้องเป็นไฟล์ .incask"))
    }
}

fn assert_container(path: &Path) -> AppResult<()> {
    let mut f = std::fs::File::open(path)?;
    let mut buf = [0u8; 16];
    let n = std::io::Read::read(&mut f, &mut buf)?;
    if n >= 4 && buf.starts_with(b"PK\x03\x04") {
        return Err(AppError::new(
            "old_project",
            "ไฟล์นี้เป็นโปรเจกต์แบบเก่า — ใช้เมนูนำเข้าโปรเจกต์เก่า",
        ));
    }
    if n < 16 || &buf[..16] != b"SQLite format 3\0" {
        return Err(AppError::new("bad_file", "ไม่ใช่ไฟล์ IncAsk"));
    }
    Ok(())
}

fn ensure_no_session(session: &Option<Session>) -> AppResult<()> {
    if session.is_some() {
        Err(AppError::new("session_open", "มีไฟล์เปิดอยู่แล้ว — ปิดไฟล์นี้ก่อน"))
    } else {
        Ok(())
    }
}

fn work_path_for(doc: Option<&Path>) -> PathBuf {
    let key = match doc {
        Some(p) => path_key(p),
        None => format!("new-{}", uuid::Uuid::new_v4().simple()),
    };
    config::work_dir().join(format!("{key}.sqlite"))
}

fn open_work(path: &Path) -> AppResult<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(conn)
}

fn display_name_of(path: Option<&Path>) -> String {
    path.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "ไม่มีชื่อ.incask".into())
}

/// Close any existing session (discarding dirty) before opening another.
pub fn close_internal(session: &mut Option<Session>, save: bool) -> AppResult<()> {
    let Some(mut cur) = session.take() else {
        return Ok(());
    };
    if save {
        if cur.read_only {
            *session = Some(cur);
            return Err(AppError::new("readonly", "ไฟล์เปิดแบบดูอย่างเดียว บันทึกไม่ได้"));
        }
        if cur.path.is_none() {
            *session = Some(cur);
            return Err(AppError::new("need_path", "ยังไม่มีที่เก็บไฟล์ — ใช้บันทึกเป็น…"));
        }
        save_to_path(&cur.work_path, cur.path.as_ref().unwrap())?;
        cur.dirty = false;
        cur.dirty_since = None;
        touch_recent(cur.path.as_ref().unwrap(), cur.table_count)?;
    }
    let recovery_id = session_recovery_id(&cur);
    if let Some(ref p) = cur.path {
        if !cur.read_only {
            let _ = lock::release(p);
        }
    }
    let _ = discard_recovery(&recovery_id);
    let _ = std::fs::remove_file(&cur.work_path);
    // drop sibling wal/shm if any
    let _ = std::fs::remove_file(format!("{}-wal", cur.work_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", cur.work_path.display()));
    Ok(())
}

pub fn new_document(session: &mut Option<Session>) -> AppResult<FileSessionDto> {
    ensure_no_session(session)?;
    std::fs::create_dir_all(config::work_dir())?;
    let work = work_path_for(None);
    schema::create_empty_file(&work, APP_VERSION)?;
    let mut s = Session {
        path: None,
        work_path: work,
        dirty: true,
        read_only: false,
        lock_holder: None,
        display_name: "ไม่มีชื่อ".into(),
        table_count: 0,
        dirty_since: Some(now_ms()),
        last_recovery_ms: None,
    };
    s.refresh_meta()?;
    let dto = s.dto();
    *session = Some(s);
    Ok(dto)
}

pub fn open_document(session: &mut Option<Session>, path: &Path) -> AppResult<FileSessionDto> {
    ensure_no_session(session)?;
    ensure_incask(path)?;
    if !path.is_file() {
        return Err(AppError::new("not_found", "ไม่พบไฟล์"));
    }
    assert_container(path)?;
    if pending_for(path) {
        return Err(AppError::new(
            "recovery_pending",
            "มีงานที่ยังไม่ได้บันทึกของไฟล์นี้ — กู้คืนหรือทิ้งก่อน",
        ));
    }
    std::fs::create_dir_all(config::work_dir())?;
    let work = work_path_for(Some(path));
    let _ = std::fs::remove_file(&work);
    if let Err(e) = std::fs::copy(path, &work) {
        return Err(e.into());
    }

    let lock_holder = lock::try_acquire(path)?;
    let read_only = lock_holder.is_some();
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

    let mut s = Session {
        path: Some(canon),
        work_path: work.clone(),
        dirty: false,
        read_only,
        lock_holder,
        display_name: display_name_of(Some(path)),
        table_count: 0,
        dirty_since: None,
        last_recovery_ms: None,
    };
    if let Err(e) = s.refresh_meta() {
        if !read_only {
            let _ = lock::release(path);
        }
        let _ = std::fs::remove_file(&work);
        return Err(e);
    }
    touch_recent(s.path.as_ref().unwrap(), s.table_count)?;
    let dto = s.dto();
    *session = Some(s);
    Ok(dto)
}

fn save_to_path(work: &Path, dest: &Path) -> AppResult<()> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Ensure work DB is in a consistent single-file state.
    {
        let conn = open_work(work)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    let tmp = dest.with_extension("incask.tmp");
    if tmp.exists() {
        std::fs::remove_file(&tmp)?;
    }
    // VACUUM INTO produces a compact consistent copy. The original is untouched until rename.
    {
        let conn = open_work(work)?;
        vacuum_into(&conn, &tmp)?;
    }
    // Atomic replace. Windows rename does not replace an existing file, so move the
    // original aside first. Drop any WAL/journal that belonged to the old file so
    // SQLite cannot replay it onto the new bytes.
    if dest.exists() {
        let bak = dest.with_extension("incask.bak");
        let _ = std::fs::remove_file(&bak);
        std::fs::rename(dest, &bak)?;
        remove_sidecars(dest);
        match std::fs::rename(&tmp, dest) {
            Ok(()) => {
                let _ = std::fs::remove_file(&bak);
            }
            Err(e) => {
                let _ = std::fs::rename(&bak, dest);
                let _ = std::fs::remove_file(&tmp);
                return Err(e.into());
            }
        }
    } else {
        remove_sidecars(dest);
        std::fs::rename(&tmp, dest)?;
    }
    Ok(())
}

fn vacuum_into(conn: &Connection, dest: &Path) -> AppResult<()> {
    let dest_str = display_path(dest);
    conn.execute("VACUUM INTO ?1", [dest_str])?;
    Ok(())
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn remove_sidecars(path: &Path) {
    for suffix in ["-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(sidecar(path, suffix));
    }
}

pub fn save_document(session: &mut Option<Session>) -> AppResult<FileSessionDto> {
    let s = session
        .as_mut()
        .ok_or_else(|| AppError::new("no_session", "ยังไม่ได้เปิดไฟล์"))?;
    if s.read_only {
        return Err(AppError::new("readonly", "ไฟล์เปิดแบบดูอย่างเดียว บันทึกไม่ได้"));
    }
    let path = s
        .path
        .clone()
        .ok_or_else(|| AppError::new("need_path", "ยังไม่มีที่เก็บไฟล์ — ใช้บันทึกเป็น…"))?;
    save_to_path(&s.work_path, &path)?;
    s.dirty = false;
    s.dirty_since = None;
    s.last_recovery_ms = None;
    s.refresh_meta()?;
    touch_recent(&path, s.table_count)?;
    clear_recovery_for(&path);
    Ok(s.dto())
}

pub fn save_document_as(session: &mut Option<Session>, path: &Path) -> AppResult<FileSessionDto> {
    ensure_incask(path)?;
    let s = session
        .as_mut()
        .ok_or_else(|| AppError::new("no_session", "ยังไม่ได้เปิดไฟล์"))?;
    if s.read_only {
        return Err(AppError::new("readonly", "ไฟล์เปิดแบบดูอย่างเดียว บันทึกไม่ได้"));
    }
    // Release old lock if we held one.
    let old_path = s.path.clone();
    if let Some(ref old) = old_path {
        if !s.read_only {
            let _ = lock::release(old);
        }
        clear_recovery_artifacts(&path_key(old));
    }
    save_to_path(&s.work_path, path)?;
    // Re-key working copy to the new path.
    let new_work = work_path_for(Some(path));
    if new_work != s.work_path {
        let _ = std::fs::remove_file(&new_work);
        std::fs::copy(&s.work_path, &new_work)?;
        let _ = std::fs::remove_file(&s.work_path);
        s.work_path = new_work;
    }
    s.path = Some(std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    s.display_name = display_name_of(Some(path));
    s.dirty = false;
    s.dirty_since = None;
    s.last_recovery_ms = None;
    s.read_only = false;
    s.lock_holder = lock::try_acquire(path)?;
    if s.lock_holder.is_some() {
        // Extremely unlikely right after we wrote the file; treat as read_only.
        s.read_only = true;
    }
    s.refresh_meta()?;
    clear_recovery_artifacts(&path_key(path));
    touch_recent(s.path.as_ref().unwrap(), s.table_count)?;
    Ok(s.dto())
}

pub fn mark_dirty(session: &mut Option<Session>) -> AppResult<FileSessionDto> {
    let s = session
        .as_mut()
        .ok_or_else(|| AppError::new("no_session", "ยังไม่ได้เปิดไฟล์"))?;
    if s.read_only {
        return Err(AppError::new("readonly", "ไฟล์เปิดแบบดูอย่างเดียว"));
    }
    if !s.dirty {
        s.dirty_since = Some(now_ms());
    }
    s.dirty = true;
    write_recovery_meta(s)?;
    Ok(s.dto())
}

/// Read the open working copy. Does not mark the file dirty.
pub fn read_document<T>(
    session: &Option<Session>,
    f: impl FnOnce(&Connection) -> AppResult<T>,
) -> AppResult<T> {
    let s = session
        .as_ref()
        .ok_or_else(|| AppError::new("no_session", "ยังไม่ได้เปิดไฟล์"))?;
    let conn = open_work(&s.work_path)?;
    f(&conn)
}

/// Run `f` in a transaction on the working copy, then mark the session dirty.
pub fn write_document<T>(
    session: &mut Option<Session>,
    f: impl FnOnce(&Connection) -> AppResult<T>,
) -> AppResult<(T, FileSessionDto)> {
    let s = session
        .as_mut()
        .ok_or_else(|| AppError::new("no_session", "ยังไม่ได้เปิดไฟล์"))?;
    if s.read_only {
        return Err(AppError::new("readonly", "ไฟล์เปิดแบบดูอย่างเดียว"));
    }
    let mut conn = open_work(&s.work_path)?;
    let value = {
        let tx = conn.transaction()?;
        let value = f(&tx)?;
        tx.commit()?;
        value
    };
    s.table_count = schema::table_count(&conn)?;
    if !s.dirty {
        s.dirty_since = Some(now_ms());
    }
    s.dirty = true;
    write_recovery_meta(s)?;
    Ok((value, s.dto()))
}

pub fn heartbeat(session: &mut Option<Session>) -> AppResult<Option<FileSessionDto>> {
    let Some(s) = session.as_mut() else {
        return Ok(None);
    };
    if !s.read_only {
        if let Some(p) = s.path.clone() {
            if let Err(e) = lock::heartbeat(&p) {
                if e.code == "locked" {
                    s.read_only = true;
                    s.lock_holder = lock::read(&p)?;
                }
                return Err(e);
            }
        }
    }
    maybe_snapshot(s)?;
    Ok(Some(s.dto()))
}

fn maybe_snapshot(s: &mut Session) -> AppResult<()> {
    if !s.dirty || s.read_only {
        return Ok(());
    }
    let now = now_ms();
    let due = match s.last_recovery_ms {
        Some(t) => now.saturating_sub(t) >= RECOVERY_EVERY_MS,
        None => now.saturating_sub(s.dirty_since.unwrap_or(now)) >= RECOVERY_EVERY_MS,
    };
    if !due {
        return Ok(());
    }
    write_recovery(s)?;
    s.last_recovery_ms = Some(now);
    Ok(())
}

fn touch_recent(path: &Path, table_count: i64) -> AppResult<()> {
    let mut settings = config::Settings::load();
    let entry = RecentFile {
        path: display_path(path),
        name: display_name_of(Some(path)),
        table_count,
        modified_at: now_ms(),
    };
    settings.recent_files.retain(|r| !paths_eq(&r.path, &entry.path));
    settings.recent_files.insert(0, entry);
    settings.recent_files.truncate(20);
    settings.save()?;
    Ok(())
}

fn paths_eq(a: &str, b: &str) -> bool {
    a.replace('/', "\\").eq_ignore_ascii_case(&b.replace('/', "\\"))
}

// ------------------------------------------------------------------ recovery

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecoveryMeta {
    id: String,
    name: String,
    saved_at: i64,
    path_hint: Option<String>,
    #[serde(default)]
    table_count: i64,
}

fn recovery_meta_path(id: &str) -> PathBuf {
    config::recovery_dir().join(format!("{id}.json"))
}

fn recovery_db_path(id: &str) -> PathBuf {
    config::recovery_dir().join(format!("{id}.sqlite"))
}

fn valid_recovery_id(id: &str) -> bool {
    let rest = id.strip_prefix("new-").unwrap_or(id);
    (1..=64).contains(&rest.len()) && rest.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn session_recovery_id(session: &Session) -> String {
    match &session.path {
        Some(p) => path_key(p),
        None => session
            .work_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

fn work_sqlite(id: &str) -> PathBuf {
    config::work_dir().join(format!("{id}.sqlite"))
}

fn pending_for(path: &Path) -> bool {
    let id = path_key(path);
    recovery_meta_path(&id).exists() && (recovery_db_path(&id).exists() || work_sqlite(&id).exists())
}

fn clear_recovery_artifacts(id: &str) {
    let _ = std::fs::remove_file(recovery_meta_path(id));
    let _ = std::fs::remove_file(recovery_db_path(id));
}

fn write_recovery_meta(session: &Session) -> AppResult<()> {
    if session.read_only {
        return Ok(());
    }
    std::fs::create_dir_all(config::recovery_dir())?;
    let id = session_recovery_id(session);
    if !valid_recovery_id(&id) {
        return Ok(());
    }
    let meta = RecoveryMeta {
        id: id.clone(),
        name: session.display_name.clone(),
        saved_at: now_ms(),
        path_hint: session.path.as_ref().map(|p| display_path(p)),
        table_count: session.table_count,
    };
    config::write_json(&recovery_meta_path(&id), &meta)?;
    Ok(())
}

pub fn write_recovery(session: &Session) -> AppResult<()> {
    if !session.dirty || session.read_only {
        return Ok(());
    }
    write_recovery_meta(session)?;
    let id = session_recovery_id(session);
    if !valid_recovery_id(&id) {
        return Ok(());
    }
    {
        let conn = open_work(&session.work_path)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    let db = recovery_db_path(&id);
    if db != session.work_path {
        let _ = std::fs::remove_file(&db);
        std::fs::copy(&session.work_path, &db)?;
    }
    Ok(())
}

pub fn list_recoverable(skip_id: Option<&str>) -> AppResult<Vec<RecoverableDto>> {
    let dir = config::recovery_dir();
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    for ent in std::fs::read_dir(dir)? {
        let ent = ent?;
        let p = ent.path();
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(Some(m)) = config::read_json::<RecoveryMeta>(&p) else {
            continue;
        };
        if skip_id == Some(m.id.as_str()) || !valid_recovery_id(&m.id) {
            continue;
        }
        if recovery_db_path(&m.id).exists() || work_sqlite(&m.id).exists() {
            out.push(RecoverableDto {
                id: m.id,
                path: m.path_hint,
                name: m.name,
                table_count: m.table_count,
                modified_at: m.saved_at,
            });
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.modified_at));
    Ok(out)
}

pub fn recover_file(session: &mut Option<Session>, id: &str) -> AppResult<FileSessionDto> {
    if !valid_recovery_id(id) {
        return Err(AppError::new("bad_id", "รหัสกู้คืนไม่ถูกต้อง"));
    }
    ensure_no_session(session)?;
    let meta: RecoveryMeta = config::read_json(&recovery_meta_path(id))?
        .ok_or_else(|| AppError::new("not_found", "ไม่พบสำเนากู้คืน"))?;
    let snap = recovery_db_path(id);
    let crashed = work_sqlite(id);
    let source = if snap.exists() { snap } else { crashed.clone() };
    if !source.exists() {
        return Err(AppError::new("not_found", "ไม่พบสำเนากู้คืน"));
    }
    std::fs::create_dir_all(config::work_dir())?;
    let dest = if meta.path_hint.is_some() { crashed.clone() } else { work_path_for(None) };
    if source != dest {
        let _ = std::fs::remove_file(&dest);
        std::fs::copy(&source, &dest)?;
    }

    let path = meta.path_hint.as_ref().map(PathBuf::from);
    let mut read_only = false;
    let mut lock_holder = None;
    if let Some(ref p) = path {
        if p.is_file() {
            lock_holder = lock::try_acquire(p)?;
            read_only = lock_holder.is_some();
        }
    }
    let mut s = Session {
        path: path.and_then(|p| {
            if p.is_file() {
                Some(std::fs::canonicalize(&p).unwrap_or(p))
            } else {
                None
            }
        }),
        work_path: dest.clone(),
        dirty: true,
        read_only,
        lock_holder,
        display_name: meta.name,
        table_count: meta.table_count,
        dirty_since: Some(now_ms()),
        last_recovery_ms: None,
    };
    if let Err(e) = s.refresh_meta() {
        if dest != crashed {
            let _ = std::fs::remove_file(&dest);
        }
        return Err(e);
    }
    clear_recovery_artifacts(id);
    if crashed != dest {
        let _ = std::fs::remove_file(&crashed);
        remove_sidecars(&crashed);
    }
    let dto = s.dto();
    *session = Some(s);
    Ok(dto)
}

pub fn discard_recovery(id: &str) -> AppResult<()> {
    if !valid_recovery_id(id) {
        return Err(AppError::new("bad_id", "รหัสกู้คืนไม่ถูกต้อง"));
    }
    clear_recovery_artifacts(id);
    let work = work_sqlite(id);
    let _ = std::fs::remove_file(&work);
    remove_sidecars(&work);
    Ok(())
}

fn clear_recovery_for(path: &Path) {
    clear_recovery_artifacts(&path_key(path));
}

pub fn get_ui_state(path: &Path) -> AppResult<Option<Value>> {
    ui_state::load(path)
}

pub fn set_ui_state(path: &Path, state: &Value) -> AppResult<()> {
    ui_state::save(path, state)
}

/// Exposed for tests: vacuum-into without the final rename.
pub fn vacuum_into_tmp(work: &Path, tmp: &Path) -> AppResult<()> {
    let conn = open_work(work)?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    vacuum_into(&conn, tmp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    struct EnvRestore {
        data: Option<std::ffi::OsString>,
        local: Option<std::ffi::OsString>,
    }

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match self.data.take() {
                Some(v) => std::env::set_var("INCASK_DATA_DIR", v),
                None => std::env::remove_var("INCASK_DATA_DIR"),
            }
            match self.local.take() {
                Some(v) => std::env::set_var("INCASK_LOCAL_DIR", v),
                None => std::env::remove_var("INCASK_LOCAL_DIR"),
            }
        }
    }

    fn with_dirs<F: FnOnce()>(f: F) {
        let _lock = config::env_lock();
        let data = tempdir().unwrap();
        let local = tempdir().unwrap();
        let _restore = EnvRestore {
            data: std::env::var_os("INCASK_DATA_DIR"),
            local: std::env::var_os("INCASK_LOCAL_DIR"),
        };
        std::env::set_var("INCASK_DATA_DIR", data.path());
        std::env::set_var("INCASK_LOCAL_DIR", local.path());
        std::fs::create_dir_all(config::work_dir()).unwrap();
        std::fs::create_dir_all(config::recovery_dir()).unwrap();
        std::fs::create_dir_all(config::ui_state_dir()).unwrap();
        f();
    }

    #[test]
    fn save_then_open_roundtrip() {
        with_dirs(|| {
            let dir = tempdir().unwrap();
            let dest = dir.path().join("demo.incask");
            let mut session = None;
            new_document(&mut session).unwrap();
            {
                let s = session.as_ref().unwrap();
                let c = open_work(&s.work_path).unwrap();
                schema::set_meta(&c, "note", "hello").unwrap();
            }
            mark_dirty(&mut session).unwrap();
            save_document_as(&mut session, &dest).unwrap();
            assert!(!session.as_ref().unwrap().dirty);

            let mut session2 = None;
            open_document(&mut session2, &dest).unwrap();
            let c = open_work(&session2.as_ref().unwrap().work_path).unwrap();
            assert_eq!(schema::get_meta(&c, "note").unwrap().as_deref(), Some("hello"));
            assert_eq!(schema::get_meta(&c, "schema_version").unwrap().as_deref(), Some("1"));
        });
    }

    #[test]
    fn atomic_save_keeps_original_if_tmp_not_renamed() {
        with_dirs(|| {
            let dir = tempdir().unwrap();
            let dest = dir.path().join("keep.incask");
            schema::create_empty_file(&dest, "test").unwrap();
            {
                let c = Connection::open(&dest).unwrap();
                schema::set_meta(&c, "marker", "original").unwrap();
            }
            let original_bytes = std::fs::read(&dest).unwrap();

            // Simulate interrupted save: write a tmp via VACUUM INTO but do not rename over dest.
            let work = work_path_for(Some(&dest));
            std::fs::copy(&dest, &work).unwrap();
            {
                let c = open_work(&work).unwrap();
                schema::set_meta(&c, "marker", "corrupt-attempt").unwrap();
            }
            let tmp = dest.with_extension("incask.tmp");
            vacuum_into_tmp(&work, &tmp).unwrap();
            // crash before rename — dest must still be the original
            assert_eq!(std::fs::read(&dest).unwrap(), original_bytes);
            let c = Connection::open(&dest).unwrap();
            assert_eq!(schema::get_meta(&c, "marker").unwrap().as_deref(), Some("original"));
            let _ = std::fs::remove_file(&tmp);
        });
    }

    #[test]
    fn second_open_does_not_discard_the_current_file() {
        with_dirs(|| {
            let mut session = None;
            new_document(&mut session).unwrap();
            let err = new_document(&mut session).unwrap_err();
            assert_eq!(err.code, "session_open");
            assert!(session.as_ref().unwrap().dirty);
        });
    }

    #[test]
    fn crash_after_dirty_blocks_open_until_recover() {
        with_dirs(|| {
            let dir = tempdir().unwrap();
            let dest = dir.path().join("demo.incask");
            let mut session = None;
            new_document(&mut session).unwrap();
            save_document_as(&mut session, &dest).unwrap();
            {
                let s = session.as_ref().unwrap();
                let c = open_work(&s.work_path).unwrap();
                schema::set_meta(&c, "note", "unsaved").unwrap();
            }
            mark_dirty(&mut session).unwrap();
            let crashed = session.take().unwrap();
            let id = session_recovery_id(&crashed);
            drop(crashed);

            let list = list_recoverable(None).unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].id, id);
            assert!(list[0].path.is_some());

            let mut blocked = None;
            let err = open_document(&mut blocked, &dest).unwrap_err();
            assert_eq!(err.code, "recovery_pending");

            let mut recovered = None;
            let dto = recover_file(&mut recovered, &id).unwrap();
            assert!(dto.dirty);
            let c = open_work(&recovered.as_ref().unwrap().work_path).unwrap();
            assert_eq!(schema::get_meta(&c, "note").unwrap().as_deref(), Some("unsaved"));
            assert!(discard_recovery("../secret").is_err());
        });
    }

    #[test]
    fn expired_lock_is_taken_on_open() {
        with_dirs(|| {
            let dir = tempdir().unwrap();
            let dest = dir.path().join("locked.incask");
            schema::create_empty_file(&dest, "test").unwrap();
            lock::write(
                &dest,
                &lock::LockInfo {
                    user: "other".into(),
                    machine: "OTHERPC".into(),
                    pid: 1,
                    heartbeat_at: now_ms() - lock::LOCK_TTL_MS - 5_000,
                },
            )
            .unwrap();
            let mut session = None;
            let dto = open_document(&mut session, &dest).unwrap();
            assert!(!dto.read_only);
            assert!(dto.locked_by.is_none());
        });
    }
}
