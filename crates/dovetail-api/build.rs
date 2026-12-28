//! Fingerprints this crate's source into `DOVETAIL_BUILD`, read by `wire::BUILD`.
//!
//! This crate is the messages, so two binaries with the same fingerprint speak the same ones,
//! whatever commit or uncommitted change they were built from. No git needed.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo::rerun-if-changed=src");
    println!("cargo::rerun-if-changed=build.rs");
    let mut files = Vec::new();
    collect(Path::new("src"), &mut files);
    files.sort();
    // FNV-1a: unlike std's hasher it is the same in every Rust version.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |bytes: &[u8]| {
        for byte in bytes {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for file in files {
        add(file.to_string_lossy().as_bytes());
        add(&std::fs::read(&file).expect("reading a source file"));
    }
    println!("cargo::rustc-env=DOVETAIL_BUILD={hash:016x}");
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("listing the source folder") {
        let path = entry.expect("listing the source folder").path();
        if path.is_dir() {
            collect(&path, files);
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
}
