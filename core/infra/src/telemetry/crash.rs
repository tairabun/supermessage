use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use sentry::{
    ClientInitGuard, ClientOptions,
    integrations::{contexts::ContextIntegration, panic::PanicIntegration},
    protocol::{Context, DeviceContext, Event, Exception, Frame, OsContext, Stacktrace},
};

pub struct CrashReports {
    enabled: Arc<AtomicBool>,
    _client: Option<ClientInitGuard>,
}

impl CrashReports {
    /// Reports nothing when the build has no `SUPERMESSAGE_SENTRY_DSN`.
    pub fn init(enabled: bool, release: &'static str) -> CrashReports {
        let enabled = Arc::new(AtomicBool::new(enabled));
        let client = option_env!("SUPERMESSAGE_SENTRY_DSN")
            .map(|dsn| sentry::init((dsn, options(release, enabled.clone()))));
        CrashReports {
            enabled,
            _client: client,
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    /// Whether the scrubber currently lets events through.
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }
}

fn options(release: &'static str, enabled: Arc<AtomicBool>) -> ClientOptions {
    let mut options = ClientOptions::default();
    options.release = Some(release.into());
    options.send_default_pii = false;
    options.max_breadcrumbs = 0;
    options.default_integrations = false;
    // Panics are the only capture source; contexts supply the OS version and Mac model.
    // The panic hook chains to `init_logging`'s, which logs where the panic happened, then to
    // std's default hook, which prints the message to stderr. We never persist stderr (a
    // Finder-launched app's stderr is discarded), so a panic message reaches neither the log
    // file nor a report.
    options.integrations = vec![
        Arc::new(PanicIntegration::new()),
        Arc::new(ContextIntegration::new()),
    ];
    options.before_send = Some(Arc::new(move |event| {
        enabled.load(Ordering::Relaxed).then(|| scrub(event))
    }));
    options
}

/// Keeps the exception types, their stack frames (function, file name, line), the release,
/// the OS version, and the Mac model, plus the event's id, time, level, and platform.
/// Everything else, including every message and exception value, is dropped.
pub fn scrub(event: Event<'static>) -> Event<'static> {
    Event {
        event_id: event.event_id,
        level: event.level,
        platform: event.platform,
        timestamp: event.timestamp,
        release: event.release,
        exception: event
            .exception
            .values
            .into_iter()
            .map(|exception| Exception {
                ty: exception.ty,
                stacktrace: exception.stacktrace.map(|stacktrace| Stacktrace {
                    frames: stacktrace
                        .frames
                        .into_iter()
                        .map(|frame| Frame {
                            function: frame.function,
                            filename: frame.filename,
                            lineno: frame.lineno,
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .collect::<Vec<_>>()
            .into(),
        contexts: event
            .contexts
            .into_iter()
            .filter_map(|(key, context)| {
                let kept = match context {
                    Context::Os(os) => Context::Os(Box::new(OsContext {
                        name: os.name,
                        version: os.version,
                        build: os.build,
                        ..Default::default()
                    })),
                    Context::Device(device) => Context::Device(Box::new(DeviceContext {
                        model: device.model,
                        ..Default::default()
                    })),
                    _ => return None,
                };
                Some((key, kept))
            })
            .collect(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use std::panic;

    use super::*;

    fn capture_panic(enabled: bool) -> Vec<Event<'static>> {
        sentry::test::with_captured_events_options(
            || {
                let _ = panic::catch_unwind(|| panic!("text +1 (415) 555-0134 about dinner"));
            },
            options("supermessage@test", Arc::new(AtomicBool::new(enabled))),
        )
    }

    #[test]
    fn a_panic_event_keeps_no_string_from_the_panic() {
        let events = capture_panic(true);
        assert_eq!(events.len(), 1);
        let event = &events[0];
        let exception = &event.exception.values[0];
        assert_eq!(exception.ty, "panic");
        assert_eq!(exception.value, None);
        assert_eq!(event.message, None);
        assert_eq!(event.release.as_deref(), Some("supermessage@test"));
        assert_eq!(event.server_name, None);
        assert!(
            event.breadcrumbs.values.is_empty() && event.extra.is_empty() && event.tags.is_empty()
        );
        let frames = &exception.stacktrace.as_ref().unwrap().frames;
        assert!(
            frames
                .iter()
                .any(|frame| frame.function.is_some() && frame.lineno.is_some())
        );
        assert!(
            frames
                .iter()
                .all(|frame| frame.abs_path.is_none() && frame.vars.is_empty())
        );
        assert!(
            matches!(&event.contexts["os"], Context::Os(os) if os.version.is_some() && os.kernel_version.is_none())
        );
        assert!(
            matches!(&event.contexts["device"], Context::Device(device) if device.model.is_some() && device.arch.is_none())
        );
        assert_eq!(event.contexts.len(), 2);
        let dump = format!("{events:?}");
        assert!(
            !dump.contains("(415) 555-0134") && !dump.contains("dinner"),
            "{dump}"
        );
    }

    #[test]
    fn disabled_reports_send_nothing() {
        assert!(capture_panic(false).is_empty());
    }

    #[test]
    fn set_enabled_switches_the_scrubber_at_once() {
        let reports = CrashReports::init(true, "supermessage@test");
        let capture = |reports: &CrashReports| {
            sentry::test::with_captured_events_options(
                || {
                    let _ = panic::catch_unwind(|| panic!("boom"));
                },
                options("supermessage@test", reports.enabled.clone()),
            )
        };
        assert_eq!(capture(&reports).len(), 1);
        reports.set_enabled(false);
        assert!(!reports.is_enabled());
        assert!(capture(&reports).is_empty());
        reports.set_enabled(true);
        assert!(reports.is_enabled());
        assert_eq!(capture(&reports).len(), 1);
    }
}
