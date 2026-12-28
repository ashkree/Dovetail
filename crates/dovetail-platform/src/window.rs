//! What the window's environment has that other programs must not get.

/// Keeps the window from loading a graphics driver on Linux (`docs/spikes/gui-tauri.md`). The web
/// engine reads these from the environment, so everything the window starts would inherit them.
pub const NO_DRIVER: [(&str, &str); 4] = [
    ("__EGL_VENDOR_LIBRARY_FILENAMES", "/nonexistent"),
    ("GDK_GL", "disable"),
    ("WEBKIT_DISABLE_COMPOSITING_MODE", "1"),
    ("WEBKIT_DISABLE_DMABUF_RENDERER", "1"),
];
