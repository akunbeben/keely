//! Voice and video calls through the official WhatsApp app on macOS. The bridge cannot place
//! calls, so a call opens the chat in WhatsApp and runs `keely-call` (call/main.swift), which
//! presses the chat's call button through Accessibility and then closes WhatsApp's main window.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

/// One call at a time: a double click must not press twice.
static BUSY: AtomicBool = AtomicBool::new(false);

/// Starts a call with a personal chat (`phone` in digits, `name` as the chat list shows it).
/// Returns false when WhatsApp could not be opened. If the helper cannot press the button (no
/// Accessibility access, or WhatsApp shows another chat), the chat simply stays open there.
pub fn start(phone: &str, name: &str, video: bool) -> bool {
    // `Tx::open_url` refuses app schemes such as whatsapp:, so macOS `open` opens the chat. It
    // fails when no app handles the link.
    let opened = Command::new("/usr/bin/open").arg(format!("whatsapp://send?phone={phone}")).status();
    if !opened.is_ok_and(|s| s.success()) {
        return false;
    }
    if BUSY.swap(true, Ordering::SeqCst) {
        return true;
    }
    let child = Command::new(helper_path()).args([phone, name, if video { "video" } else { "voice" }]).spawn();
    match child {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
                BUSY.store(false, Ordering::SeqCst);
            });
        }
        Err(e) => {
            eprintln!("keely-call: {e}");
            BUSY.store(false, Ordering::SeqCst);
        }
    }
    true
}

fn helper_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("keely-call")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(env!("KEELY_CALL_BUILT")))
}
