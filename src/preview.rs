//! Quick Look on macOS. Its panel needs AppKit, which this crate reaches only through a helper:
//! `keely-preview` (preview/main.swift) shows one file and exits when the panel closes.

use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::Mutex;

/// The running helper's stdin. Dropping it closes that preview, so there is one at a time and
/// none outlives Keely.
static CURRENT: Mutex<Option<ChildStdin>> = Mutex::new(None);

/// Shows `file` under `title` in place of any earlier preview. Returns false when the file is
/// gone or the helper can't run.
pub fn show(file: &str, title: &str) -> bool {
    if !Path::new(file).is_file() {
        return false;
    }
    let mut child = match Command::new(helper_path()).args([file, title]).stdin(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("keely-preview: {e}");
            return false;
        }
    };
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = child.stdin.take();
    std::thread::spawn(move || child.wait());
    true
}

fn helper_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("keely-preview")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(env!("KEELY_PREVIEW_BUILT")))
}
