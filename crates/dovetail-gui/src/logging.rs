//! The window's log, `dovetail-gui.log.<date>` beside the terminal app's own. The core writes
//! to it too when this window runs it.

use dovetail_core::settings::paths::Paths;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// How many daily files are kept.
const KEEP: usize = 30;

/// Starts logging, panics included. Without a usable folder the window runs without a log.
pub fn init(paths: &Paths) {
    if std::fs::create_dir_all(&paths.state).is_err() {
        return;
    }
    let Ok(writer) = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("dovetail-gui.log")
        .max_log_files(KEEP)
        .build(&paths.state)
    else {
        return;
    };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .with_env_filter(filter)
        .init();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        previous(info);
    }));
}
