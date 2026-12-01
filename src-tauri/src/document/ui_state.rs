//! Per-file UI chrome state under `%APPDATA%\IncAsk\ui-state\` (not part of dirty).

use crate::config;
use crate::errors::{AppError, AppResult};
use serde_json::Value;
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 1024 * 1024;

pub fn path_hash(path: &Path) -> String {
    super::session::path_key(path)
}

fn state_path(doc: &Path) -> PathBuf {
    config::ui_state_dir().join(format!("{}.json", path_hash(doc)))
}

/// `Ok(None)` when this file has no saved chrome yet.
pub fn load(doc: &Path) -> AppResult<Option<Value>> {
    let p = state_path(doc);
    match std::fs::read(&p) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).unwrap_or(Value::Null))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn save(doc: &Path, state: &Value) -> AppResult<()> {
    let bytes = serde_json::to_vec(state)?;
    if bytes.len() > MAX_BYTES {
        return Err(AppError::new("too_large", "สถานะหน้าจอใหญ่เกิน 1 MB"));
    }
    let p = state_path(doc);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, &bytes)?;
    if p.exists() {
        std::fs::remove_file(&p)?;
    }
    std::fs::rename(&tmp, &p)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_ui_state() {
        let _lock = config::env_lock();
        let dir = tempdir().unwrap();
        let prev = std::env::var_os("INCASK_DATA_DIR");
        std::env::set_var("INCASK_DATA_DIR", dir.path());
        let result = std::panic::catch_unwind(|| {
            let doc = Path::new(r"C:\work\demo.incask");
            assert!(load(doc).unwrap().is_none());
            save(doc, &json!({"zoom": 1.25})).unwrap();
            let back = load(doc).unwrap().unwrap();
            assert_eq!(back["zoom"], 1.25);
            let huge = json!({ "pad": "x".repeat(MAX_BYTES) });
            assert_eq!(save(doc, &huge).unwrap_err().code, "too_large");
        });
        match prev {
            Some(v) => std::env::set_var("INCASK_DATA_DIR", v),
            None => std::env::remove_var("INCASK_DATA_DIR"),
        }
        if let Err(payload) = result {
            std::panic::resume_unwind(payload);
        }
    }
}
