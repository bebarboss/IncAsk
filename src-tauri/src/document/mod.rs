//! v2 `.incask` document session: working copy, lock, recovery, ui-state.

pub mod agent;
pub mod analysis;
pub mod lock;
pub mod migrate_v06;
pub mod model;
pub mod report;
pub mod schema;
pub mod session;
pub mod tables;
pub mod ui_state;

pub use lock::{LockInfo, LOCK_TTL_MS};
pub use schema::SCHEMA_VERSION;
pub use session::{FileSessionDto, RecoverableDto, Session};
