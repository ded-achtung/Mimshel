//! Move an existing Xfce binding without executing or editing the command.
//! Only Mimshel's own accelerators need a second record, for apply / doctor.
use crate::paths::{Paths, SHORTCUTS, shortcut_command};
use crate::sys::{output, read, run, write_if_changed, xget, xset};
use mimshel_core::shortcuts::{Binding, Chord};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub(crate) const CHANNEL: &str = "xfce4-keyboard-shortcuts";
const STALE: &str = "keys.stale";
const FAILED: &str = "keys.failed";
pub(crate) fn path() -> PathBuf {
    Paths::new().data.join("shortcut-keys")
}

fn mappings(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let (base, keys) = line.split_once('\t')?;
            let chord = Chord::parse(keys)?;
            (chord.assignable() && chord.accelerator() == keys)
                .then(|| (base.to_owned(), keys.to_owned()))
        })
        .collect()
}

pub fn preferred(default: &str) -> String {
    mappings(&read(&path()))
        .remove(default)
        .unwrap_or_else(|| default.into())
}

fn owned(old: &Binding) -> Option<String> {
    if old.window {
        return crate::window_keys::original(&old.keys, &old.action);
    }
    let paths = Paths::new();
    for s in SHORTCUTS {
        if old.keys == preferred(s.keys)
            && [true, false]
                .into_iter()
                .any(|shell| old.action == shortcut_command(&paths, s, shell))
        {
            return Some(s.keys.into());
        }
    }
    (old.action == crate::lock::LOCK_SHORTCUT_COMMAND
        && old.keys == preferred(crate::lock::LOCK_SHORTCUT))
    .then(|| crate::lock::LOCK_SHORTCUT.into())
}

/// Read both providers together so a window action cannot shadow a program.
/// The /default tree is a template, never a second set of active shortcuts.
fn parse(text: &str) -> Vec<Binding> {
    let mut entries = Vec::new();
    let mut notify = BTreeMap::new();
    for line in text.lines() {
        let Some((path, value)) = line.trim_start().split_once(char::is_whitespace) else {
            continue;
        };
        let value = value.trim();
        let (window, key) = if let Some(key) = path.strip_prefix("/xfwm4/custom/") {
            (true, key)
        } else if let Some(key) = path.strip_prefix("/commands/custom/") {
            (false, key)
        } else {
            continue;
        };
        if let Some(parent) = key.strip_suffix("/startup-notify") {
            if let Ok(v) = value.parse::<bool>() {
                notify.insert((window, parent), v);
            }
        } else if key != "override" && !value.is_empty() && Chord::parse(key).is_some() {
            entries.push(Binding {
                window,
                keys: key.to_owned(),
                action: value.to_owned(),
                notify: None,
            });
        }
    }
    for entry in &mut entries {
        entry.notify = notify.get(&(entry.window, entry.keys.as_str())).copied();
    }
    entries
}

pub fn list() -> Result<Vec<Binding>, &'static str> {
    output(&["xfconf-query", "-c", CHANNEL, "-lv"])
        .map(|text| parse(&text))
        .ok_or("keys.unavailable")
}

fn property(window: bool, keys: &str) -> String {
    let provider = if window { "xfwm4" } else { "commands" };
    format!("/{provider}/custom/{keys}")
}

fn matches(path: &str, action: &str) -> bool {
    xget(CHANNEL, path).as_deref() == Some(action)
}

fn remove(path: &str, action: &str) -> bool {
    matches(path, action) && run(&["xfconf-query", "-c", CHANNEL, "-p", path, "-r", "-R"])
}

fn validate(current: &[Binding], old: &Binding, next: &Chord) -> Result<(), &'static str> {
    if !next.assignable() || !current.contains(old) {
        return Err(STALE);
    }
    if current.iter().any(|e| e.chord().as_ref() == Some(next)) {
        return Err("keys.occupied");
    }
    Ok(())
}

/// Only the currently bound action can be moved. Check again on the worker
/// in case another settings window has edited either provider meanwhile.
pub fn rebind(old: &Binding, next: &Chord) -> Result<(), &'static str> {
    validate(&list()?, old, next)?;
    let keys = next.accelerator();
    let from = property(old.window, &old.keys);
    let to = property(old.window, &keys);
    let notify = format!("{to}/startup-notify");
    let file = path();
    let previous = match std::fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err(FAILED),
    };
    let changed = owned(old).map(|base| {
        let mut prefs = mappings(&previous);
        if base == keys {
            prefs.remove(&base);
        } else {
            prefs.insert(base, keys.clone());
        }
        prefs
            .into_iter()
            .map(|(k, v)| format!("{k}\t{v}\n"))
            .collect::<String>()
    });
    if !matches(&from, &old.action)
        || xget(CHANNEL, &to).is_some()
        || xget(CHANNEL, &notify).is_some()
    {
        return Err(STALE);
    }
    // Create and verify first. On any failure leave the original in place.
    if !xset(CHANNEL, &to, "string", &old.action) {
        return Err(FAILED);
    }
    let result = (|| {
        if let Some(flag) = old.notify
            && !xset(
                CHANNEL,
                &notify,
                "bool",
                if flag { "true" } else { "false" },
            )
        {
            return Err(FAILED);
        }
        let fresh = list()?;
        let wanted = Binding {
            keys: keys.clone(),
            ..old.clone()
        };
        if !fresh.contains(&wanted)
            || !fresh.contains(old)
            || fresh
                .iter()
                .any(|b| b != &wanted && b.chord().as_ref() == Some(next))
        {
            return Err(STALE);
        }
        if let Some(updated) = &changed {
            write_if_changed(&file, updated).map_err(|_| FAILED)?;
        }
        if !remove(&from, &old.action) {
            if changed.is_some() {
                let _ = write_if_changed(&file, &previous);
            }
            return Err(FAILED);
        }
        Ok(())
    })();
    if result.is_err() {
        remove(&to, &old.action);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_notification_flag_and_rejects_conflicts_across_providers() {
        let text = "/commands/default/<Super>r  different\n/commands/custom/override true\n/commands/custom/<Super>space/startup-notify false\n/commands/custom/<Super>space   /path/mimshel search\n/xfwm4/custom/<Primary><Shift>t   close_window_key\n";
        let entries = parse(text);
        assert_eq!(entries.len(), 2);
        let old = &entries[0];
        assert_eq!(old.notify, Some(false));
        assert_eq!(old.action, "/path/mimshel search");
        assert_eq!(
            validate(&entries, old, &Chord::parse("<Shift><Ctrl>T").unwrap()),
            Err("keys.occupied")
        );
        let next = Chord::parse("<Super>r").unwrap();
        assert_eq!(validate(&entries, old, &next), Ok(()));
        assert_eq!(validate(&entries[1..], old, &next), Err(STALE));
    }
    #[test]
    fn rejects_invalid_stored_paths() {
        assert_eq!(mappings("a\t<Super>b\nb\t<Super>q/extra\nc\ta").len(), 1);
    }
}
