//! Prepares the window. The page is built by npm, not here, so that Rust checks need no Node: a
//! checkout where it was never built gets a page that says how to build it.

use std::path::Path;
use std::{env, fs};

const STUB: &str = "<!doctype html><!-- not built --><title>Dovetail</title>\
<p>The page is not built. Run <code>npm ci</code> and <code>npm run build</code> in \
<code>crates/dovetail-gui/ui</code>, then build again.</p>";

fn main() {
    println!("cargo::rerun-if-changed=ui/dist");
    let index = Path::new("ui/dist/index.html");
    if !index.exists() {
        fs::create_dir_all("ui/dist").expect("create ui/dist");
        fs::write(index, STUB).expect("write ui/dist/index.html");
    }
    // An installed Dovetail must have the real page.
    let release = env::var("PROFILE").is_ok_and(|p| p == "release");
    if release && fs::read_to_string(index).is_ok_and(|page| page == STUB) {
        panic!("the page is not built: run `npm ci && npm run build` in crates/dovetail-gui/ui");
    }
    tauri_build::build();
}
