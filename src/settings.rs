//! The user's choices, kept in `settings.json` in the data folder.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::simple::Style;

/// The keyboard style in a settings file. A missing or broken file means the default.
fn read_style(src: &str) -> Style {
    let v: Value = serde_json::from_str(src).unwrap_or_default();
    match v["keyboard"].as_str() {
        Some("simple") => Style::Simple,
        _ => Style::default(),
    }
}

/// The settings file `src` with the keyboard style changed. Other settings stay.
fn with_style(src: &str, style: Style) -> String {
    let mut all: Map<String, Value> = serde_json::from_str(src).unwrap_or_default();
    all.insert("keyboard".into(), json!(if style.is_simple() { "simple" } else { "vim" }));
    format!("{:#}", Value::Object(all))
}

pub fn load_style(path: &Path) -> Style {
    read_style(&std::fs::read_to_string(path).unwrap_or_default())
}

/// Saves the style. The file is replaced whole, so a crash can't leave half of it.
pub fn save_style(path: &Path, style: Style) -> std::io::Result<()> {
    let old = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, with_style(&old, style))?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_reads_back_and_keeps_other_settings() {
        let saved = with_style(r#"{"other": 1, "keyboard": "vim"}"#, Style::Simple);
        assert_eq!(read_style(&saved), Style::Simple);
        assert!(saved.contains("\"other\": 1"));
        assert_eq!(read_style(&with_style(&saved, Style::Vim)), Style::Vim);
    }

    #[test]
    fn a_broken_file_is_the_default() {
        for s in ["", "{", "[]", "3", r#"{"keyboard": 3}"#] {
            assert_eq!(read_style(s), Style::Vim, "{s:?}");
            assert_eq!(read_style(&with_style(s, Style::Simple)), Style::Simple, "{s:?}");
        }
    }

    #[test]
    fn the_file_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("keely-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        assert_eq!(load_style(&path), Style::Vim);
        save_style(&path, Style::Simple).unwrap();
        assert_eq!(load_style(&path), Style::Simple);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
