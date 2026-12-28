//! What the window adds to its environment does not reach the programs it starts.

use std::process::Command;

use dovetail_platform::window;

/// Runs itself twice, as only a new process can have another environment: as the user's shell that
/// starts the window, then as the window that starts a program.
#[test]
fn a_program_gets_what_the_user_set_and_not_what_the_window_added() {
    let again = |step| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.arg("--nocapture").env("STEP", step);
        command
    };
    match std::env::var("STEP").as_deref() {
        Err(_) => {
            let out = again("shell")
                .env("GDK_GL", "the-users")
                .env_remove("__EGL_VENDOR_LIBRARY_FILENAMES")
                .env_remove("WEBKIT_DISABLE_COMPOSITING_MODE")
                .env_remove("WEBKIT_DISABLE_DMABUF_RENDERER")
                .output()
                .unwrap();
            let seen = String::from_utf8_lossy(&out.stdout);
            assert!(
                seen.contains("window has __EGL_VENDOR_LIBRARY_FILENAMES"),
                "{seen}"
            );
            let program = seen.split("program:").nth(1).expect(&seen);
            assert!(program.contains("GDK_GL=the-users"), "{seen}");
            for name in ["__EGL_VENDOR", "WEBKIT_DISABLE", "DOVETAIL_WINDOW_ENV"] {
                assert!(!program.contains(name), "{name} got through: {seen}");
            }
        }
        Ok("shell") => {
            let mut command = again("window");
            window::without_driver(&mut command);
            assert!(command.status().unwrap().success());
        }
        Ok(_) => {
            if std::env::var_os("__EGL_VENDOR_LIBRARY_FILENAMES").is_some() {
                println!("window has __EGL_VENDOR_LIBRARY_FILENAMES");
            }
            println!("program:");
            let mut program = Command::new("env");
            window::keep_from(&mut program);
            assert!(program.status().unwrap().success());
        }
    }
}
