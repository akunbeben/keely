//! The login QR code as one vector path: a unit square per dark module.

use std::fmt::Write;
use std::rc::Rc;

pub struct Qr {
    /// Modules per side, without the quiet zone.
    pub width: usize,
    pub path: Rc<str>,
}

impl Qr {
    pub fn encode(data: &str) -> Option<Qr> {
        let code = qrcode::QrCode::with_error_correction_level(data, qrcode::EcLevel::L).ok()?;
        let width = code.width();
        let colors = code.to_colors();
        let mut path = String::with_capacity(colors.len() * 4);
        for (i, c) in colors.iter().enumerate() {
            if *c == qrcode::Color::Dark {
                write!(path, "M{} {}h1v1h-1z", i % width, i / width).ok();
            }
        }
        Some(Qr { width, path: path.into() })
    }
}
