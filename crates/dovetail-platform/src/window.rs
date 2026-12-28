//! What the window's environment has that other programs must not get.

/// Keeps the window from loading a graphics driver on Linux (`docs/spikes/gui-tauri.md`). The web
/// engine reads these from the environment, so everything the window starts would inherit them.
pub const NO_DRIVER: [(&str, &str); 4] = [
    ("__EGL_VENDOR_LIBRARY_FILENAMES", "/nonexistent"),
    ("GDK_GL", "disable"),
    ("WEBKIT_DISABLE_COMPOSITING_MODE", "1"),
    ("WEBKIT_DISABLE_DMABUF_RENDERER", "1"),
];

/// The variables to take from whatever Dovetail starts for the user: the names in [`NO_DRIVER`]
/// inside a window that runs without the driver, else none. Someone may set the common ones
/// themselves, so the one that nobody else sets decides.
pub fn not_for_others() -> impl Iterator<Item = &'static str> {
    let (mark, value) = NO_DRIVER[0];
    let ours = std::env::var_os(mark).is_some_and(|set| set == value);
    NO_DRIVER
        .into_iter()
        .filter(move |_| ours)
        .map(|(name, _)| name)
}
