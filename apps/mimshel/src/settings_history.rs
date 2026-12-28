use mimshel_core::config::{self, Config};
use mimshel_settings::view::history::{Change, reversible};
use mimshel_setup::config_store::{Store, config_store};
use std::io;

// Capture the value actually replaced by this edit. Checking the entire
// preview first makes a page reset all-or-nothing on concurrent changes.
fn transaction(store: &Store, changes: &[Change], conditional: bool) -> io::Result<Vec<Change>> {
    let mut undo = Vec::new();
    store.edit(|source| {
        let config = Config::from_toml(source);
        let values = mimshel_settings::values(&config);
        let mut next = source.to_owned();
        for change in changes {
            let key = &change.key;
            let (section, name) = key
                .split_once('.')
                .filter(|_| reversible(key))
                .ok_or_else(|| io::Error::other("Некорректный ключ"))?;
            let old = values
                .get(key)
                .ok_or_else(|| io::Error::other("Нет значения"))?;
            if conditional && old != &change.expected {
                return Err(io::Error::other(mimshel_core::i18n::t(
                    config.language,
                    "settings.stale",
                )));
            }
            let value = config::setting_value(key, &change.value).map_err(io::Error::other)?;
            next = config::set_value(&next, section, name, value)
                .ok_or_else(|| io::Error::other("Невозможно сохранить настройку"))?;
            undo.push(Change {
                key: key.clone(),
                expected: change.value.clone(),
                value: old.clone(),
            });
        }
        if changes.iter().any(|c| c.key.starts_with("dock.")) {
            mimshel_setup::backup::ensure_original()?;
        }
        Ok(next)
    })?;
    Ok(undo)
}

pub(super) fn write(changes: &[Change], conditional: bool) -> Result<Vec<Change>, String> {
    let path = crate::ui::config_path().ok_or("Нет папки настроек")?;
    let undo = transaction(&config_store(path), changes, conditional).map_err(|e| e.to_string())?;
    if let Some(first) = changes.first() {
        crate::setup::apply_setting_checked(&first.key)?;
    }
    Ok(undo)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn undo_and_reset_do_not_overwrite_newer_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store {
            path: tmp.path().join("config.toml"),
            good: None,
        };
        let change = |key: &str, expected: &str, value: &str| Change {
            key: key.into(),
            expected: expected.into(),
            value: value.into(),
        };
        let seed = "[look]\nmotion = true\naccent = \"blue\"\n# keep this\n";
        std::fs::write(&store.path, seed).unwrap();
        let edits = [
            change("look.motion", "true", "false"),
            change("look.accent", "blue", "violet"),
        ];
        let inverse = transaction(&store, &edits, true).unwrap();
        assert_eq!(inverse[0].value, "true");
        transaction(&store, &inverse, true).unwrap();
        assert!(store.preview().motion);
        transaction(&store, &edits, true).unwrap();
        transaction(&store, &[change("look.accent", "violet", "blue")], true).unwrap();
        let before = std::fs::read_to_string(&store.path).unwrap();
        assert!(transaction(&store, &inverse, true).is_err());
        assert_eq!(std::fs::read_to_string(&store.path).unwrap(), before);
        assert!(before.contains("# keep this"));
    }
}
