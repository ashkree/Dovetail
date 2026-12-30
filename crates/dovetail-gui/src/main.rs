#![doc = include_str!("../ARCHITECTURE.md")]

mod act;
mod bridge;
mod colour;
mod connect;
mod direct;
mod format;
mod host;
mod launch;
mod logging;
mod picture;
#[cfg(debug_assertions)]
mod serve;
mod state;
mod view;

use std::sync::Arc;
use std::thread;

use anyhow::{Context, Result};
use clap::Parser;
use dovetail_api::project::ProjectId;
use dovetail_core::settings::paths::Paths;
use tauri::{DragDropEvent, Manager, RunEvent, WindowEvent};

use bridge::Bridge;
use connect::Cores;
use host::Target;
use picture::Pictures;

/// Dovetail in a window of its own.
#[derive(Debug, Parser)]
#[command(name = "dovetail-gui", version)]
struct Cli {
    /// The project to open, by id. Without one the window opens Home.
    #[arg(conflicts_with = "mock")]
    project: Option<String>,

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

    /// Set by the program itself ([`launch`]).
    #[arg(long, hide = true)]
    prepared: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let paths = Paths::from_env();
    if !cli.prepared {
        return Err(launch::again(&paths)).context("starting the window");
    }
    let target = if cli.mock {
        Target::Mock {
            seed: cli.seed,
            speed: cli.speed,
        }
    } else {
        cli.project
            .map_or(Target::Home, |id| Target::Project(ProjectId(id)))
    };
    logging::init(&paths);
    let pictures = Arc::new(Pictures::new(paths.attachments()));
    let bridge = Bridge::start(target, Arc::new(Cores { paths }));
    #[cfg(debug_assertions)]
    if cli.serve {
        return serve::run(bridge, pictures).context("serving the sample data");
    }
    let app = tauri::Builder::default()
        .plugin(stay_on_the_page())
        .manage(bridge)
        .register_asynchronous_uri_scheme_protocol(picture::SCHEME, move |_, request, answer| {
            let pictures = Arc::clone(&pictures);
            // Reading and shrinking take a while, and this is the window's own thread.
            thread::spawn(move || answer.respond(pictures.answer(request.uri())));
        })
        .invoke_handler(tauri::generate_handler![
            bridge::subscribe,
            bridge::chat_slice,
            bridge::act,
            bridge::ask_shown
        ])
        .build(tauri::generate_context!())
        .context("opening the window")?;
    let handle = app.handle().clone();
    app.state::<Bridge>()
        .closes_with(Box::new(move || handle.exit(0)));
    app.run(|app, event| match event {
        // Closing may cut off a turn, so the page can ask first.
        RunEvent::WindowEvent {
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } => {
            api.prevent_close();
            app.state::<Bridge>().act(act::Act::CloseWindow);
        }
        RunEvent::WindowEvent {
            event: WindowEvent::DragDrop(DragDropEvent::Drop { paths, position }),
            ..
        } => app
            .state::<Bridge>()
            // The web engines give the page's own pixels here, whatever the type says.
            .dropped((position.x, position.y), paths),
        RunEvent::Exit => app.state::<Bridge>().close(),
        _ => {}
    });
    Ok(())
}

/// Keeps the window on its own page, whatever a message, a drop or the web engine's menu tries.
/// Links open in the browser, through [`act::Act::OpenLink`].
fn stay_on_the_page() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("stay-on-the-page")
        .on_navigation(|_, url| {
            // Vite's dev server stands in for the page (`build.devUrl`).
            let ours = url.scheme() == "tauri"
                || (tauri::is_dev() && url.as_str().starts_with("http://localhost:47815/"));
            if !ours {
                tracing::warn!("the page tried to leave for {url}");
            }
            ours
        })
        .build()
}
