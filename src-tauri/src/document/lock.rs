//! Sidecar lock: `<path>.incask.lock` (SPEC_v2 §1). Heartbeat every 30s; expires after 2 minutes.

use crate::errors::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const LOCK_TTL_MS: i64 = 120_000;

/// On-disk lock file. Field names stay snake_case: `{user, machine, pid, heartbeat_at}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockInfo {
    pub user: String,
    pub machine: String,
    pub pid: u32,
    pub heartbeat_at: i64,
}

/// Lock holder returned to the frontend (camelCase).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LockHolder {
    pub user: String,
    pub machine: String,
    pub pid: u32,
    pub heartbeat_at: i64,
}

impl From<&LockInfo> for LockHolder {
    fn from(info: &LockInfo) -> Self {
        Self {
            user: info.user.clone(),
            machine: info.machine.clone(),
            pid: info.pid,
            heartbeat_at: info.heartbeat_at,
        }
    }
}

impl LockInfo {
    pub fn mine() -> Self {
        Self {
            user: {
                let name = std::env::var("USERNAME")
                    .or_else(|_| std::env::var("USER"))
                    .unwrap_or_else(|_| "unknown".into());
                crate::redact::redact(name.trim()).chars().take(60).collect()
            },
            machine: hostname(),
            pid: std::process::id(),
            heartbeat_at: now_ms(),
        }
    }

    pub fn is_expired(&self, now: i64) -> bool {
        now.saturating_sub(self.heartbeat_at) >= LOCK_TTL_MS
    }

    pub fn is_mine(&self) -> bool {
        self.pid == std::process::id() && self.machine == hostname()
    }
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "unknown".into())
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn lock_path(doc: &Path) -> PathBuf {
    let mut s = doc.as_os_str().to_owned();
    s.push(".lock");
    PathBuf::from(s)
}

pub fn read(doc: &Path) -> AppResult<Option<LockInfo>> {
    let p = lock_path(doc);
    match std::fs::read(&p) {
        Ok(bytes) => match serde_json::from_slice::<LockInfo>(&bytes) {
            Ok(info) => Ok(Some(info)),
            // A torn or foreign file must not block the document forever.
            Err(_) => Ok(None),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn write(doc: &Path, info: &LockInfo) -> AppResult<()> {
    let p = lock_path(doc);
    if let Some(dir) = p.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    // `file.incask.lock.tmp` — with_extension() would turn `file.incask.lock` into `file.incask.tmp`.
    let mut tmp_name = p.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    std::fs::write(&tmp, serde_json::to_vec_pretty(info)?)?;
    // Windows rename does not replace an existing file.
    if p.exists() {
        std::fs::remove_file(&p)?;
    }
    if let Err(e) = std::fs::rename(&tmp, &p) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

pub fn release(doc: &Path) -> AppResult<()> {
    let Some(info) = read(doc)? else {
        let p = lock_path(doc);
        if p.exists() {
            // corrupt lock: drop it so the next open can take the file
            let _ = std::fs::remove_file(&p);
        }
        return Ok(());
    };
    if !info.is_mine() {
        return Ok(());
    }
    match std::fs::remove_file(lock_path(doc)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Try to take the lock. Returns `Ok(None)` if we own it (or took it), `Ok(Some(holder))` if
/// another live lock forces read-only mode.
pub fn try_acquire(doc: &Path) -> AppResult<Option<LockInfo>> {
    let now = now_ms();
    match read(doc)? {
        None => {
            write(doc, &LockInfo::mine())?;
            Ok(None)
        }
        Some(existing) if existing.is_mine() || existing.is_expired(now) => {
            write(doc, &LockInfo::mine())?;
            Ok(None)
        }
        Some(holder) => Ok(Some(holder)),
    }
}

pub fn heartbeat(doc: &Path) -> AppResult<()> {
    let mut info = LockInfo::mine();
    if let Some(cur) = read(doc)? {
        if !cur.is_mine() && !cur.is_expired(now_ms()) {
            return Err(AppError::new(
                "locked",
                format!("ไฟล์ถูกล็อกโดย {} @ {}", cur.user, cur.machine),
            ));
        }
        info.user = cur.user;
        // keep our pid/machine; refresh heartbeat
    }
    info.heartbeat_at = now_ms();
    write(doc, &info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn expired_lock_can_be_taken() {
        let dir = tempdir().unwrap();
        let doc = dir.path().join("a.incask");
        std::fs::write(&doc, b"x").unwrap();
        let stale = LockInfo {
            user: "other".into(),
            machine: "OTHERPC".into(),
            pid: 1,
            heartbeat_at: now_ms() - LOCK_TTL_MS - 1_000,
        };
        write(&doc, &stale).unwrap();
        assert!(try_acquire(&doc).unwrap().is_none());
        let held = read(&doc).unwrap().unwrap();
        assert!(held.is_mine());
        let raw = std::fs::read_to_string(lock_path(&doc)).unwrap();
        assert!(raw.contains("heartbeat_at"));
        assert!(!raw.contains("heartbeatAt"));
    }

    #[test]
    fn live_foreign_lock_forces_readonly() {
        let dir = tempdir().unwrap();
        let doc = dir.path().join("b.incask");
        std::fs::write(&doc, b"x").unwrap();
        let live = LockInfo {
            user: "other".into(),
            machine: "OTHERPC".into(),
            pid: 42,
            heartbeat_at: now_ms(),
        };
        write(&doc, &live).unwrap();
        let holder = try_acquire(&doc).unwrap().unwrap();
        assert_eq!(holder.user, "other");
    }
}
