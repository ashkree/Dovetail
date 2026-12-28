//! The graphics settings of the window's environment (Linux), and keeping them from the programs that
//! Dovetail starts for the user.

use std::process::Command;

/// Keeps the window from loading a graphics driver (`docs/spikes/gui-tauri.md`). The web engine
/// reads these from the environment, so everything the window starts would inherit them.
const NO_DRIVER: [(&str, &str); 4] = [
    ("__EGL_VENDOR_LIBRARY_FILENAMES", "/nonexistent"),
    ("GDK_GL", "disable"),
    ("WEBKIT_DISABLE_COMPOSITING_MODE", "1"),
    ("WEBKIT_DISABLE_DMABUF_RENDERER", "1"),
];

/// Names, with commas between them, the variables that [`without_driver`] added.
const ADDED: &str = "DOVETAIL_WINDOW_ENV";

/// Makes `window` start without a graphics driver. A variable that the user has set stays as it is.
pub fn without_driver(window: &mut Command) {
    let mut added = Vec::new();
    for (name, value) in NO_DRIVER {
        if std::env::var_os(name).is_none() {
            window.env(name, value);
            added.push(name);
        }
    }
    window.env(ADDED, added.join(","));
}

/// Takes from `program` what [`without_driver`] added to this process. Call it for every program
/// that is the user's, before setting variables of its own. Does nothing outside the window.
pub fn keep_from(program: &mut Command) {
    let added = std::env::var(ADDED).unwrap_or_default();
    for (name, _) in NO_DRIVER {
        if added.split(',').any(|a| a == name) {
            program.env_remove(name);
        }
    }
    program.env_remove(ADDED);
}
