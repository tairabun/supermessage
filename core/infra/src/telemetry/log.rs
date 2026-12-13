use std::{backtrace::Backtrace, io::ErrorKind, panic};

use tracing::Level;
use tracing_appender::{
    non_blocking::WorkerGuard,
    rolling::{RollingFileAppender, Rotation},
};
use tracing_subscriber::{
    filter::{LevelFilter, Targets},
    layer::SubscriberExt,
    util::SubscriberInitExt,
};

use crate::{InfraError, Paths};

/// Flushes buffered log lines when dropped; hold it until exit.
pub struct LogGuard {
    _worker: WorkerGuard,
}

/// `verbose` adds the app's own `debug` lines; every other crate stays at `info`, but Tauri's asset
/// protocol, which names the path of each file it refuses or cannot find: a staged file's holds
/// its name.
fn levels(verbose: bool) -> Targets {
    let own = if verbose { Level::DEBUG } else { Level::INFO };
    Targets::new()
        .with_default(Level::INFO)
        .with_target("sm_", own)
        .with_target("tauri::protocol::asset", LevelFilter::OFF)
}

pub fn init_logging(paths: &Paths, verbose: bool) -> Result<LogGuard, InfraError> {
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("supermessage")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&paths.logs)
        .map_err(|_| InfraError::Io(ErrorKind::Other))?;
    let (writer, worker) = tracing_appender::non_blocking(appender);
    // A registry, so an exporter added as one more layer receives exactly what the file does.
    tracing_subscriber::registry()
        .with(levels(verbose))
        .with(
            tracing_subscriber::fmt::layer()
                .json()
                .with_current_span(false)
                .with_span_list(false)
                .with_ansi(false)
                .with_writer(writer),
        )
        .try_init()
        .map_err(|_| InfraError::Io(ErrorKind::AlreadyExists))?;
    log_panics();
    Ok(LogGuard { _worker: worker })
}

/// Logs where each panic happened and its backtrace, then runs the hook already installed. A
/// panic's message can quote content, so it is never logged.
fn log_panics() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |panic| {
        let location = panic.location().map(ToString::to_string);
        tracing::error!(location, backtrace = %Backtrace::force_capture(), "panic");
        previous(panic);
    }));
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// The subscriber and the panic hook are process-wide, so other tests' panics may add lines.
    #[test]
    fn writes_json_lines_at_info_and_above_and_panics_without_their_message() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::resolve_in(home.path(), "app.test").unwrap();
        let guard = init_logging(&paths, false).unwrap();
        tracing::debug!(rows = 1, "skipped");
        tracing::info_span!("import", chat = "span-field")
            .in_scope(|| tracing::info!(rows = 2, "imported"));
        log::error!(target: "tauri::protocol::asset", "File does not exist at path: /staged/receipt.pdf");
        log::error!(target: "tauri::other", "bridged");
        let _ = panic::catch_unwind(|| panic!("text +1 (415) 555-0134 about dinner"));
        drop(guard);
        let files: Vec<_> = fs::read_dir(&paths.logs)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1);
        let name = files[0].file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with("supermessage.") && name.ends_with(".log"),
            "{name}"
        );
        let log = fs::read_to_string(&files[0]).unwrap();
        assert!(log.lines().all(|line| line.starts_with('{')), "{log}");
        assert_eq!(log.matches(r#""rows":2"#).count(), 1, "{log}");
        assert_eq!(log.matches("bridged").count(), 1, "{log}");
        for absent in ["skipped", "span-field", "555-0134", "dinner", "receipt"] {
            assert!(!log.contains(absent), "{log}");
        }
        let panic = log
            .lines()
            .find(|line| line.contains(concat!(r#""location":""#, file!())))
            .expect(&log);
        assert!(
            panic.contains(r#""level":"ERROR""#) && panic.contains(r#""backtrace":""#),
            "{panic}"
        );
    }

    #[test]
    fn verbose_adds_only_the_apps_own_debug_lines() {
        let enabled = |verbose, target| levels(verbose).would_enable(target, &Level::DEBUG);
        assert!(enabled(true, "sm_sending::service"));
        assert!(!enabled(true, "hyper::client"));
        assert!(!enabled(false, "sm_sending::service"));
        assert!(levels(false).would_enable("hyper::client", &Level::INFO));
    }
}
