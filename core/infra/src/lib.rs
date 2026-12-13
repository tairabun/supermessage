mod bus;
mod db;
mod paths;
mod telemetry;
mod worker;

use std::sync::{Mutex, MutexGuard, PoisonError};

pub use bus::Bus;
pub use db::Db;
pub use paths::Paths;
pub use telemetry::{CrashReports, LogGuard, init_logging, scrub};
pub use worker::{StopToken, Worker, spawn_worker};

pub struct Migration {
    pub number: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/migrations.rs"));

#[derive(Debug, thiserror::Error)]
pub enum InfraError {
    #[error("io")]
    Io(std::io::ErrorKind),
    #[error("sqlite")]
    Sqlite(rusqlite::ErrorCode),
    #[error("newer schema")]
    NewerSchema { found: u32, known: u32 },
    #[error("closed")]
    Closed,
}

impl From<std::io::Error> for InfraError {
    fn from(error: std::io::Error) -> Self {
        InfraError::Io(error.kind())
    }
}

impl From<rusqlite::Error> for InfraError {
    fn from(error: rusqlite::Error) -> Self {
        InfraError::Sqlite(
            error
                .sqlite_error_code()
                .unwrap_or(rusqlite::ErrorCode::Unknown),
        )
    }
}

/// A panic elsewhere never makes shared state unusable.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
