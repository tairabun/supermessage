//! The one pipeline for what the app records about itself: every crate's `tracing` events go to
//! the log file through [`init_logging`], and panics go to Sentry through [`CrashReports`].
//! Neither carries content (`specs/ARCHITECTURE.md` §Telemetry).
mod crash;
mod log;

pub use crash::{CrashReports, scrub};
pub use log::{LogGuard, init_logging};
