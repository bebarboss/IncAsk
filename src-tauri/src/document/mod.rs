//! v2 `.incask` document session: working copy, lock, recovery, ui-state.

pub mod lock;
pub mod schema;
pub mod session;
pub mod ui_state;

pub use lock::{LockInfo, LOCK_TTL_MS};
pub use schema::SCHEMA_VERSION;
pub use session::{FileSessionDto, RecoverableDto, Session};
