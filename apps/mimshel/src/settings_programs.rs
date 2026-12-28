//! Read the same desktop entries as the launcher. Mutations change one ID
//! under the config lock, preserving unrelated edits and user-defined names.
use mimshel_core::config::{self, Config};
use mimshel_settings::view::programs::{Program, Programs};
use std::io;

pub(super) fn read(config: &Config, programs: bool) -> Programs {
    let mut list = Programs {
        hidden_icons: config.menubar_hidden.clone(),
        ..Default::default()
    };
    if programs {
        let mut settings = crate::ui::app_settings(config);
        settings.hide.clear();
        let gpu = mimshel_apps::gpu::offload_available();
        for app in mimshel_apps::load(&settings) {
            let hidden = config
                .hide_apps
                .iter()
                .any(|id| config::dock_entry_matches(id, &app.id));
            let gpu = gpu.then(|| (app.prefers_dgpu, config.on_dgpu(&app.id, app.prefers_dgpu)));
            list.entries.push(Program {
                id: app.id,
                name: app.name,
                hidden,
                gpu,
            });
        }
    }
    list
}

pub(super) fn apply(key: &str, value: &str) -> Result<(), String> {
    let path = crate::ui::config_path().ok_or("Нет папки настроек")?;
    mimshel_setup::config_store::config_store(path)
        .edit(|text| {
            update(text, key, value).ok_or_else(|| io::Error::other("Не удалось изменить список"))
        })
        .map_err(|e| e.to_string())?;
    crate::ui::ask_daemon_reload();
    Ok(())
}

fn update(text: &str, key: &str, value: &str) -> Option<String> {
    let cfg = Config::from_toml(text);
    if let Some(rule) = key.strip_prefix("manage.swipe.") {
        let (gesture, app) = rule.split_once('.')?;
        let mut rules = cfg.trackpad.rules;
        rules.update(
            app,
            mimshel_core::trackpad::Gesture::from_key(gesture)?,
            value,
        )?;
        return config::set_value(
            text,
            "trackpad",
            "rules",
            toml_edit::Value::Array(rules.strings().iter().map(String::as_str).collect()),
        );
    }
    if let Some(id) = key.strip_prefix("manage.icon.") {
        let mut hidden = cfg.menubar_hidden;
        hidden.retain(|entry| entry != id);
        return config::set_menubar_hidden(text, &hidden);
    }
    let on = value.parse::<bool>().ok()?;
    if let Some(id) = key.strip_prefix("manage.visible.") {
        let mut hidden = cfg.hide_apps;
        hidden.retain(|item| !config::dock_entry_matches(item, id));
        if !on {
            hidden.push(config::dock_entry(id).to_owned());
        }
        let values = hidden.iter().map(String::as_str).collect();
        return config::set_value(text, "apps", "hide", toml_edit::Value::Array(values));
    }
    let (prefers, id) = key.strip_prefix("manage.gpu.")?.split_once('.')?;
    let prefers = prefers == "1";
    if cfg.on_dgpu(id, prefers) == on {
        return Some(text.into());
    }
    let (yes, no) = cfg.toggled_dgpu(id, prefers);
    config::set_dgpu_apps(text, &yes, &no)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swipe_overrides_preserve_both_desktop_gestures() {
        use mimshel_core::trackpad::{Action, Gesture};
        let initial = "[trackpad]\nfour_down='desktop'\nrules=['app1:three_up:next']\n";
        let key = "manage.swipe.four_down.org.example";
        let added = update(initial, key, "search").unwrap();
        let cfg = Config::from_toml(&added).trackpad;
        assert_eq!(
            cfg.action_for(Gesture::FourDown, Some("org.example")),
            Action::Search
        );
        assert_eq!(cfg.binding(Gesture::FourDown), Action::Desktop);
        let reset = update(&added, key, "inherit").unwrap();
        let cfg = Config::from_toml(&reset).trackpad;
        for g in [Gesture::Down, Gesture::FourDown] {
            assert_eq!(cfg.action_for(g, Some("org.example")), Action::Desktop);
        }
        assert_eq!(cfg.action_for(Gesture::Up, Some("app1")), Action::Next);
        assert!(update(initial, "manage.swipe.pinch.app1", "off").is_none());
    }

    #[test]
    fn edit_one_program_without_losing_names_or_other_lists() {
        let source = r#"[apps]
hide = ["other"]
rename = { demo = "Тест" }
[menubar]
hidden = ["clock", "other"]
"#;
        let text = update(source, "manage.visible.demo.desktop", "false").unwrap();
        assert_eq!(Config::from_toml(&text).hide_apps, ["other", "demo"]);
        let text = update(&text, "manage.gpu.0.demo.desktop", "true").unwrap();
        assert_eq!(
            update(&text, "manage.gpu.0.demo.desktop", "true").unwrap(),
            text
        );
        let text = update(&text, "manage.icon.clock", "").unwrap();
        let text = update(&text, "manage.visible.demo.desktop", "true").unwrap();
        let cfg = Config::from_toml(&text);
        assert!(cfg.on_dgpu("demo.desktop", false));
        assert_eq!(cfg.hide_apps, ["other"]);
        assert_eq!(cfg.menubar_hidden, ["other"]);
        assert!(text.contains("Тест"));
    }
}
