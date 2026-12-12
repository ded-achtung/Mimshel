//! Optional xfwm4 bindings for keyboards without a numeric keypad.
//! Keep a record of the previously unassigned keys we populated.
use crate::{
    paths::Paths,
    sys::{output, read, run, write_if_changed, xget, xset},
};
use std::collections::HashSet;
use std::path::PathBuf;

const CHANNEL: &str = "xfce4-keyboard-shortcuts";
const KEYS: &[(&str, &str)] = &[
    ("1", "workspace_1_key"),
    ("2", "workspace_2_key"),
    ("3", "workspace_3_key"),
    ("4", "workspace_4_key"),
    ("Left", "tile_left_key"),
    ("Right", "tile_right_key"),
    ("Up", "tile_up_key"),
    ("Down", "tile_down_key"),
    ("Home", "tile_up_left_key"),
    ("End", "tile_down_left_key"),
    ("Page_Up", "tile_up_right_key"),
    ("Page_Down", "tile_down_right_key"),
];
pub(crate) fn marker() -> PathBuf {
    Paths::new().data.join("window-keys")
}
fn current(key: &str) -> String {
    crate::shortcuts::preferred(&format!("<Super>{key}"))
}

pub(crate) fn original(keys: &str, action: &str) -> Option<String> {
    let saved = read(&marker());
    KEYS.iter()
        .find(|(key, name)| {
            *name == action && saved.lines().any(|k| k == *key) && current(key) == keys
        })
        .map(|(key, _)| format!("<Super>{key}"))
}

fn prop(key: &str) -> String {
    format!("/xfwm4/custom/{}", current(key))
}
fn unassigned(properties: &str, key: &str) -> bool {
    use mimshel_core::shortcuts::Chord;
    let chord = Chord::parse(&current(key));
    !properties
        .lines()
        .filter_map(|line| line.trim().rsplit('/').next().and_then(Chord::parse))
        .any(|other| Some(&other) == chord.as_ref())
}
pub fn active() -> bool {
    !read(&marker()).trim().is_empty()
}

pub fn set(on: bool) -> Result<(), String> {
    let fail = || {
        mimshel_core::i18n::t(
            mimshel_core::i18n::language_from_config(),
            "settings.snap_failed",
        )
        .to_owned()
    };
    let path = marker();
    let saved = read(&path);
    let managed: HashSet<_> = saved.lines().collect();
    if on && !managed.is_empty() {
        return Ok(());
    }
    if !on && managed.is_empty() {
        return Ok(());
    }
    let props = output(&["xfconf-query", "-c", CHANNEL, "-l"]).ok_or_else(fail)?;
    if !on {
        for &(key, action) in KEYS {
            if managed.contains(key)
                && xget(CHANNEL, &prop(key)).as_deref() == Some(action)
                && !run(&["xfconf-query", "-c", CHANNEL, "-p", &prop(key), "-r"])
            {
                return Err(fail());
            }
        }
        return write_if_changed(&path, "")
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    let desktops = xget("xfwm4", "/general/workspace_count")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1);
    let mut keys = Vec::new();
    for &(key, action) in KEYS {
        if key
            .parse::<usize>()
            .is_ok_and(|n| desktops < 2 || n > desktops)
            || !unassigned(&props, key)
        {
            continue;
        }
        if xset(CHANNEL, &prop(key), "string", action) {
            keys.push((key, action))
        }
    }
    if keys.is_empty() {
        return Err(fail());
    }
    let text = keys
        .iter()
        .map(|(key, _)| *key)
        .collect::<Vec<_>>()
        .join("\n");
    if let Err(e) = write_if_changed(&path, &text) {
        for (key, action) in keys {
            if xget(CHANNEL, &prop(key)).as_deref() == Some(action) {
                crate::sys::xreset(CHANNEL, &prop(key));
            }
        }
        return Err(e.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_programs_and_window_manager() {
        let list =
            "/xfwm4/custom/<Super>Left\n/commands/custom/<Super>Right\n/xfwm4/default/<Super>KP_Up";
        assert!(!unassigned(list, "Left"));
        assert!(!unassigned(list, "Right"));
        assert!(unassigned(list, "Up"));
    }
}
