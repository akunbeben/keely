//! The user's choices, kept in `settings.json` in the data folder.

use std::path::Path;

use serde_json::{Map, Value};

use crate::simple::Style;

#[derive(Debug, Default, PartialEq)]
pub struct Settings {
    pub style: Style,
    /// The VS Code theme in use, by id; `None` for the app's own colours.
    pub theme: Option<String>,
}

/// A settings file. What is missing or broken is the default.
fn read(src: &str) -> Settings {
    let v: Value = serde_json::from_str(src).unwrap_or_default();
    Settings {
        style: if v["keyboard"] == "simple" { Style::Simple } else { Style::Vim },
        theme: v["theme"].as_str().map(str::to_owned),
    }
}

/// The settings file `src` with these choices. What else it holds stays.
fn with(src: &str, s: &Settings) -> String {
    let mut all: Map<String, Value> = serde_json::from_str(src).unwrap_or_default();
    all.insert("keyboard".into(), if s.style.is_simple() { "simple" } else { "vim" }.into());
    all.insert("theme".into(), s.theme.clone().into());
    format!("{:#}", Value::Object(all))
}

pub fn load(path: &Path) -> Settings {
    read(&std::fs::read_to_string(path).unwrap_or_default())
}

pub fn save(path: &Path, s: &Settings) -> std::io::Result<()> {
    let old = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    replace(path, &with(&old, s))
}

/// Writes a file whole, so a crash can't leave half of it.
pub fn replace(path: &Path, body: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice() -> Settings {
        Settings { style: Style::Simple, theme: Some("a.b/C".into()) }
    }

    #[test]
    fn choices_read_back_and_keep_other_settings() {
        let saved = with(r#"{"other": 1, "keyboard": "vim"}"#, &choice());
        assert_eq!(read(&saved), choice());
        assert!(saved.contains("\"other\": 1"));
        assert_eq!(read(&with(&saved, &Settings::default())), Settings::default());
    }

    #[test]
    fn a_broken_file_is_the_default() {
        for s in ["", "{", "[]", "3", r#"{"keyboard": 3, "theme": {}}"#] {
            assert_eq!(read(s), Settings::default(), "{s:?}");
            assert_eq!(read(&with(s, &choice())), choice(), "{s:?}");
        }
    }

    #[test]
    fn the_file_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("keely-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        assert_eq!(load(&path), Settings::default());
        save(&path, &choice()).unwrap();
        assert_eq!(load(&path), choice());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
