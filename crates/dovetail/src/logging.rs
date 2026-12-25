//! File logging. Nothing may print while the TUI owns the terminal, so everything, panics
//! included, goes to the state directory (`Paths::state`: `~/.local/state/dovetail/`, or
//! `$XDG_STATE_HOME/dovetail/`, or `$DOVETAIL_STATE_DIR`).

use dovetail_core::settings::paths::Paths;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// How many daily log files are kept.
const KEEP_LOGS: usize = 30;

/// Starts logging to `dovetail.log` in the state directory and records panics there. Logging is
/// best-effort: without a usable directory the app still runs, silently.
///
/// A file per day; the newest [`KEEP_LOGS`] are kept. The appender deletes only files in this
/// folder whose name starts with `dovetail.log`, and no folders.
pub fn init() {
    let dir = Paths::from_env().state;
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(writer) = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("dovetail.log")
        .max_log_files(KEEP_LOGS)
        .build(dir)
    else {
        return;
    };
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,dovetail::stream=debug"));
    // A second init (in tests) is harmless.
    let _ = tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .with_env_filter(filter)
        .try_init();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        previous(info);
    }));
}
