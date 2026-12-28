#![doc = include_str!("../ARCHITECTURE.md")]

mod act;
mod bridge;
mod format;
mod host;
#[cfg(debug_assertions)]
mod serve;
mod state;
mod view;

use anyhow::{Context, Result};
use clap::Parser;
use tauri::{Manager, RunEvent};

use bridge::Bridge;
use host::Target;

/// Dovetail in a window of its own.
#[derive(Debug, Parser)]
#[command(name = "dovetail-gui", version)]
struct Cli {
    /// Show sample data instead of real sessions.
    #[arg(long)]
    mock: bool,

    /// Which sample data: the same number gives the same.
    #[arg(long, value_name = "N", requires = "mock", default_value_t = 1)]
    seed: u64,

    /// How fast the sample data moves: 2 is twice as fast.
    #[arg(long, value_name = "X", requires = "mock", default_value_t = 1.0)]
    speed: f64,

    /// Open no window: serve the sample data to the page in a browser (`npm run dev`).
    #[cfg(debug_assertions)]
    #[arg(long, requires = "mock")]
    serve: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let target = if cli.mock {
        Target::Mock {
            seed: cli.seed,
            speed: cli.speed,
        }
    } else {
        Target::Home
    };
    let bridge = Bridge::start(target);
    #[cfg(debug_assertions)]
    if cli.serve {
        return serve::run(bridge).context("serving the sample data");
    }
    let app = tauri::Builder::default()
        .manage(bridge)
        .invoke_handler(tauri::generate_handler![
            bridge::subscribe,
            bridge::chat_slice,
            bridge::act
        ])
        .build(tauri::generate_context!())
        .context("opening the window")?;
    app.run(|app, event| {
        if let RunEvent::Exit = event {
            app.state::<Bridge>().close();
        }
    });
    Ok(())
}
