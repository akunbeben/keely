//! Quick Look on macOS. Its panel needs AppKit, which this crate reaches only through a helper:
//! `keely-preview` (preview/main.swift) shows one file and exits when the panel closes, or draws
//! a file's thumbnail.

use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Mutex, mpsc};

/// The running helper's stdin. Dropping it closes that preview, so there is one at a time and
/// none outlives Keely.
static CURRENT: Mutex<Option<ChildStdin>> = Mutex::new(None);

/// Shows `file` under `title` in place of any earlier preview. Returns false when the file is
/// gone or the helper can't run.
pub fn show(file: &str, title: &str) -> bool {
    if !Path::new(file).is_file() {
        return false;
    }
    let mut child = match Command::new(helper_path()).args(["show", file, title]).stdin(Stdio::piped()).spawn() {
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

/// Draws `file`'s thumbnail off the UI thread, at most `px` pixels a side. Its PNG arrives on the
/// channel, which closes without one when the file has none. `waker` runs either way.
pub fn thumbnail(file: &Path, px: u32, waker: rune::Waker) -> mpsc::Receiver<Vec<u8>> {
    /// One helper at a time, however many files were attached.
    static TURN: Mutex<()> = Mutex::new(());
    let (tx, rx) = mpsc::channel();
    let file = file.to_owned();
    std::thread::spawn(move || {
        let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let out = Command::new(helper_path()).arg("thumbnail").arg(file).arg(px.to_string()).stdin(Stdio::null()).output();
        drop(turn);
        match out {
            Ok(out) if out.status.success() => drop(tx.send(out.stdout)),
            Ok(_) => {}
            Err(e) => eprintln!("keely-preview: {e}"),
        }
        drop(tx);
        waker();
    });
    rx
}

fn helper_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("keely-preview")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(env!("KEELY_PREVIEW_BUILT")))
}
