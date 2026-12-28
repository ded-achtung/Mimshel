//! Present actions, not raw command lines: arguments can contain private text.
use super::{Binding, Chord, Language, t};
use mimshel_core::shortcuts::PUNCTUATION;

pub(super) fn key_name(lang: Language, key: &str) -> String {
    match key {
        "space" => t(lang, "keys.space").into(),
        "Left" => "←".into(),
        "Right" => "→".into(),
        "Up" => "↑".into(),
        "Down" => "↓".into(),
        "BackSpace" => "⌫".into(),
        "Return" => "Enter".into(),
        "Escape" => "Esc".into(),
        "Page_Up" => "PgUp".into(),
        "Page_Down" => "PgDn".into(),
        "Delete" => "Del".into(),
        "Insert" => "Ins".into(),
        "Print" => "PrtSc".into(),
        "XF86AudioMute" => "Mute".into(),
        "XF86AudioRaiseVolume" => "Vol+".into(),
        "XF86AudioLowerVolume" => "Vol−".into(),
        "XF86MonBrightnessUp" => "☀ +".into(),
        "XF86MonBrightnessDown" => "☀ −".into(),
        "KP_Add" => "Num +".into(),
        "KP_Subtract" => "Num −".into(),
        "KP_Divide" => "Num /".into(),
        "KP_Multiply" => "Num ×".into(),
        "KP_Decimal" => "Num .".into(),
        s if s.starts_with("KP_") => format!("Num {}", &s[3..]),
        s if s.starts_with("XF86") => s[4..].replace("Audio", ""),
        s if s.len() == 1 => s.to_ascii_uppercase(),
        s => PUNCTUATION
            .iter()
            .find(|(name, _, _)| *name == s)
            .map(|(_, ch, _)| ch.to_string())
            .unwrap_or_else(|| s.to_owned()),
    }
}

pub(super) fn display(lang: Language, chord: &Chord) -> String {
    let mut parts: Vec<_> = chord.modifiers().map(str::to_string).collect();
    if !chord.key.is_empty() {
        parts.push(key_name(lang, &chord.key));
    }
    parts.join(" + ")
}

fn direction(action: &str) -> &'static str {
    if action.contains("up_left") {
        "↖"
    } else if action.contains("down_left") {
        "↙"
    } else if action.contains("up_right") {
        "↗"
    } else if action.contains("down_right") {
        "↘"
    } else if action.contains("left") || action.contains("prev") {
        "←"
    } else if action.contains("right") || action.contains("next") {
        "→"
    } else if action.split('_').any(|s| s == "up") {
        "↑"
    } else if action.contains("down") {
        "↓"
    } else {
        ""
    }
}

fn window(lang: Language, action: &str) -> String {
    let tr = |s| t(lang, s);
    let name = action.strip_suffix("_key").unwrap_or(action);
    for (prefix, key) in [
        ("move_window_workspace_", "keys.move_to"),
        ("workspace_", "menubar.workspace"),
    ] {
        if let Some(n) = name.strip_prefix(prefix) {
            return format!("{} {n}", tr(key));
        }
    }
    let kind = match name {
        "close_window" => "term.close_window",
        "hide_window" => "keys.hide",
        "maximize_window" => "keys.maximize",
        "fullscreen" => "keys.fullscreen",
        "cycle_windows" => "keys.cycle",
        "cycle_reverse_windows" => "keys.reverse",
        "switch_window" => "keys.cycle_apps",
        "show_desktop" => "keys.desktop",
        "stick_window" => "keys.stick",
        "above" => "keys.above",
        "move_window" => "keys.move",
        "resize_window" => "keys.resize",
        "popup_menu" => "keys.window_menu",
        "del_workspace" => "keys.remove",
        "add_workspace" => "keys.add",
        s if s.starts_with("tile_") => "keys.tile",
        s if s.starts_with("move_window_") => "keys.move_to",
        s if s.ends_with("_workspace") => "keys.desktop_dir",
        "raise_window" => "keys.raise",
        "lower_window" => "keys.lower",
        _ => return name.replace('_', " "),
    };
    format!("{} {}", tr(kind), direction(name))
        .trim_end()
        .to_owned()
}

fn command(action: &str) -> Option<&'static str> {
    let a = action.trim();
    let arg = a.split_whitespace().next_back()?;
    let exe = a
        .split_whitespace()
        .next()?
        .rsplit('/')
        .next()?
        .trim_matches(['\'', '"']);
    if a.ends_with("mimshel search") || a.ends_with("mimshel' search") {
        return Some("panel.search");
    }
    if a.ends_with("mimshel apps") || a.ends_with("mimshel' apps") {
        return Some("panel.apps");
    }
    if let Some((bin, args)) = a.rsplit_once(" screenshot")
        && bin.trim_end_matches(['\'', '"']).ends_with("mimshel")
    {
        return match args {
            "" => Some("keys.screenshot"),
            " --active" | " --window" => Some("keys.window_shot"),
            " --area" => Some("keys.area"),
            " --full" => Some("shot.screen"),
            _ => None,
        };
    }
    Some(match exe {
        "xflock4" => "apple.lock",
        "xfce4-popup-applicationsmenu" | "xfdesktop" => "keys.menu",
        "xfce4-taskmanager" => "keys.tasks",
        "xfce4-session-logout" => "keys.logout",
        "xfce4-appfinder" if a.contains("--collapsed") || a.contains(" -c") => "keys.run",
        "xfce4-appfinder" => "panel.apps",
        "xfce4-display-settings" => "keys.monitor",
        "xfce4-screenshooter" if a.contains(" -w") => "keys.window_shot",
        "xfce4-screenshooter" if a.contains(" -r") => "keys.area",
        "xfce4-screenshooter" => "keys.screenshot",
        "thunar" | "Thunar" => "keys.files",
        "xfce4-terminal" => "app.terminal",
        _ if a.ends_with("TerminalEmulator") || a.ends_with("mimshel terminal") => "app.terminal",
        _ if a.ends_with("FileManager") || a.ends_with("mimshel folder") => "keys.files",
        _ if a.ends_with("MailReader") => "keys.mail",
        _ if a.ends_with("WebBrowser") => "keys.web",
        _ if a.contains("volume")
            && (a.ends_with('+') || arg.starts_with('+') || arg.ends_with("up")) =>
        {
            "keys.volume_up"
        }
        _ if a.contains("volume")
            && (a.ends_with('-') || arg.starts_with('-') || arg.ends_with("down")) =>
        {
            "keys.volume_down"
        }
        _ if a.contains("mute") => "keys.mute",
        _ => return None,
    })
}

pub(super) fn label(lang: Language, b: &Binding) -> String {
    if b.window {
        return window(lang, &b.action);
    }
    match command(&b.action) {
        Some(k) => t(lang, k).into(),
        None => b
            .action
            .split_whitespace()
            .next()
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim_matches(['\'', '"'])
            .to_owned(),
    }
}

pub(super) fn category(b: &Binding) -> usize {
    if !b.window {
        1
    } else if b.action.contains("workspace")
        || (b.action.starts_with("move_window_") && b.action != "move_window_key")
    {
        3
    } else {
        2
    }
}

pub(super) fn priority(b: &Binding) -> u16 {
    if b.window {
        if let Some(n) = b
            .action
            .strip_prefix("workspace_")
            .and_then(|s| s.strip_suffix("_key"))
            .and_then(|s| s.parse::<u16>().ok())
        {
            return if b.keys.contains("F") { 450 } else { 400 } + n.min(40);
        }
        if b.action.starts_with("tile_") && !b.keys.contains("KP_") {
            return 240;
        }
        return match b.action.as_str() {
            "close_window_key" => 200,
            "hide_window_key" => 201,
            "maximize_window_key" => 202,
            "fullscreen_key" => 203,
            "cycle_windows_key" => 204,
            "cycle_reverse_windows_key" => 205,
            _ if category(b) == 3 => 520,
            _ => 300,
        };
    }
    match command(&b.action) {
        Some("panel.search") => 0,
        Some("panel.apps") if b.action.contains("mimshel") => 1,
        Some("apple.lock") if b.keys.contains("Super") => 2,
        Some("app.terminal") => 3,
        Some("keys.files") => 4,
        Some("keys.screenshot") => 5,
        Some("keys.area" | "keys.window_shot" | "shot.screen") => 6,
        Some("keys.volume_up") => 7,
        Some("keys.volume_down") => 8,
        Some("keys.mute") => 9,
        _ => 80,
    }
}
