//! What the settings pages hold: rows with a label and a control, each
//! bound to a `section.key` of the config file, as `mimshel set` takes it.

use std::collections::HashMap;

use mimshel_core::config::Config;
use mimshel_core::i18n::{Language, t};

/// What a row lets you change.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    /// One of a list: `(value as mimshel set takes it, label)`.
    Choice(Vec<(String, String)>),
    /// On or off: the value written for each.
    Switch { on: String, off: String },
    /// A whole number in `min..=max`.
    Slider { min: u32, max: u32 },
    /// Free text, written on Return or when the field is left.
    Text,
    /// A button: a click sets the row's key to "" (it is an action).
    Button(String),
    /// Nothing to change (a layout that is the only one left).
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// `section.key`, as in `mimshel set`; or `display.NAME.WHAT` and
    /// `keyboard.WHAT` for the system pages.
    pub key: String,
    pub label: String,
    /// A line of explanation under the row.
    pub hint: Option<String>,
    pub control: Control,
}

/// Rows shown together in one rounded box, with an optional title above.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub title: Option<String>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PageKind {
    Shortcuts,
    Rows(Vec<Group>),
    /// Wallpaper thumbnails: `(value, label)`, then «Choose a picture…».
    Wallpaper(Vec<(String, String)>),
    /// Settings that live in another program's window: its command.
    Link(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub id: &'static str,
    pub title: String,
    /// Icon name in the theme.
    pub icon: &'static str,
    pub kind: PageKind,
    /// In the sidebar's System group (not Mimshel's own settings).
    pub system: bool,
}

/// A monitor as the Displays page offers it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Monitor {
    pub name: String,
    /// What a person calls it («Ноутбук»).
    pub label: String,
    /// Resolutions (`"1920x1200"`) and the refresh rates of each
    /// (`"165.00"`), in xrandr's order.
    pub modes: Vec<(String, Vec<String>)>,
    /// The monitor's own best resolution.
    pub preferred: Option<String>,
}

/// The result of `mimshel doctor` as the Status page shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Health {
    /// How many checks were made.
    pub checks: usize,
    /// The parts with failed checks and how many failed in each
    /// (`doctor`'s part names: `look`, `lock`, `install`…).
    pub failed: Vec<(String, usize)>,
    /// Mimshel can mend some of it by applying those parts again.
    pub fixable: bool,
    /// Every failed check, in the language of the window: the part it
    /// belongs to, what was checked, and what to do about it (may be empty).
    pub details: Vec<(String, String, String)>,
}

/// What the pages offer that depends on the machine.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub gtk_themes: Vec<String>,
    pub icon_themes: Vec<String>,
    pub cursor_themes: Vec<String>,
    /// Clock formats to offer and how each looks right now.
    pub clocks: Vec<(String, String)>,
    /// The system pages whose program is installed (ids from [`LINKS`]).
    pub links: Vec<&'static str>,
    /// Our own Displays and Keyboard pages instead of Xfce's dialogs.
    pub system: bool,
    /// A native shortcut editor is supported here.
    pub shortcuts: bool,
    pub monitors: Vec<Monitor>,
    /// Keyboard layouts that can be added: `(code, description)`.
    pub layouts: Vec<(String, String)>,
    /// Layout switch options: `(XKB option, label)`.
    pub switches: Vec<(String, String)>,
    /// The checks of the setup; `None` — not made yet (they take a second
    /// or two and run when the Status page is first shown).
    pub health: Option<Health>,
    pub devices: Devices,
}

#[derive(Debug, Clone, Default)]
pub struct Devices {
    pub hardware: Vec<(&'static str, String)>,
    pub choices: Vec<(&'static str, Vec<(String, String)>)>,
    pub values: HashMap<String, String>,
}

/// The ids of the Xfce dialogs our own pages replace (when `Env::system`).
const REPLACED: [&str; 2] = ["displays", "keyboard"];

/// System pages that open another program: id, icon, title key, command.
pub const LINKS: &[(&str, &str, &str, &[&str])] = &[
    (
        "startup",
        "preferences-system-session",
        "settings.startup",
        &["xfce4-session-settings"],
    ),
    (
        "shortcuts",
        "preferences-desktop-keyboard-shortcuts",
        "settings.shortcuts",
        &["xfce4-keyboard-settings"],
    ),
    (
        "displays",
        "preferences-desktop-display",
        "settings.displays",
        &["xfce4-display-settings"],
    ),
    (
        "keyboard",
        "preferences-desktop-keyboard",
        "settings.keyboard",
        &["xfce4-keyboard-settings"],
    ),
    (
        "mouse",
        "preferences-desktop-peripherals",
        "settings.mouse",
        &["xfce4-mouse-settings"],
    ),
    (
        "sound",
        "preferences-desktop-sound",
        "settings.sound",
        &["pavucontrol"],
    ),
    (
        "network",
        "preferences-system-network",
        "settings.network",
        &["nm-connection-editor"],
    ),
    (
        "power",
        "xfce4-power-manager-settings",
        "settings.power",
        &["xfce4-power-manager-settings"],
    ),
    (
        "bluetooth",
        "bluetooth",
        "settings.bluetooth",
        &["blueman-manager"],
    ),
    (
        "xfce",
        "org.xfce.settings.manager",
        "settings.xfce",
        &["xfce4-settings-manager"],
    ),
];

/// Every setting as `mimshel set` takes it (`"dock.icon_size" → "56"`),
/// defaults included: read back from the config written out in full.
pub fn values(config: &Config) -> HashMap<String, String> {
    use toml_edit::Value;
    let doc: toml_edit::DocumentMut = config.to_toml().parse().unwrap_or_default();
    let mut out = HashMap::new();
    for (section, item) in doc.iter() {
        let Some(table) = item.as_table() else {
            continue;
        };
        for (key, item) in table.iter() {
            let Some(value) = item.as_value() else {
                continue;
            };
            let sep = if (section, key) == ("apps", "terminal") {
                " "
            } else {
                ", "
            };
            let text = match value {
                Value::String(s) => s.value().clone(),
                Value::Array(a) => a
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(sep),
                other => other.to_string().trim().to_string(),
            };
            out.insert(format!("{section}.{key}"), text);
        }
    }
    out
}

/// All pages in `lang` for the current `values`.
pub fn pages(lang: Language, values: &HashMap<String, String>, env: &Env) -> Vec<Page> {
    let tr = |key: &str| t(lang, key).to_string();
    let value = |key: &str| values.get(key).map_or("", String::as_str);
    let row = |key: &str, label: &str, control: Control| Row {
        key: key.to_string(),
        label: tr(label),
        hint: None,
        control,
    };
    let choice = |key: &str, label: &str, options: Vec<(String, String)>| {
        row(
            key,
            label,
            Control::Choice(with_current(options, value(key))),
        )
    };
    let names = |list: &[String]| list.iter().map(|n| (n.clone(), n.clone())).collect();
    let minutes = |key: &str, label: &str| {
        let options = [1, 2, 3, 5, 10, 15, 20, 30, 45, 60]
            .iter()
            .map(|n| {
                (
                    n.to_string(),
                    tr("settings.minutes").replace("{n}", &n.to_string()),
                )
            })
            .collect();
        choice(key, label, options)
    };
    let switch = |key: &str, label: &str, on: &str, off: &str| {
        row(
            key,
            label,
            Control::Switch {
                on: on.to_string(),
                off: off.to_string(),
            },
        )
    };
    let group = |rows: Vec<Row>| Group { title: None, rows };

    let languages = vec![
        ("auto".to_string(), tr("settings.language_auto")),
        ("en".to_string(), "English".to_string()),
        ("ru".to_string(), "Русский".to_string()),
        ("zh".to_string(), "简体中文".to_string()),
        ("zh_TW".to_string(), "繁體中文".to_string()),
    ];
    let mut scales = vec![("auto".to_string(), tr("settings.scale_auto"))];
    for s in ["1", "1.25", "1.5", "1.75", "2", "2.5", "3"] {
        let percent = (s.parse::<f32>().unwrap_or(1.0) * 100.0).round();
        scales.push((s.to_string(), format!("{percent} %")));
    }
    let mut png = switch("look.png_icons", "settings.png_icons", "true", "false");
    png.hint = Some(tr("settings.png_icons_hint"));
    let named = |key, label, options: &[&str]| {
        choice(
            key,
            label,
            options
                .iter()
                .map(|name| (name.to_string(), tr(&format!("settings.{name}"))))
                .collect(),
        )
    };
    let section = |label: &str, rows| Group {
        title: Some(tr(label)),
        rows,
    };
    let appearance = vec![
        group(vec![named(
            "look.appearance",
            "settings.appearance_mode",
            &["dark", "light"],
        )]),
        group(vec![
            named(
                "look.accent",
                "settings.accent",
                &["blue", "teal", "violet", "amber"],
            ),
            named("look.density", "settings.density", &["regular", "compact"]),
        ]),
        section(
            "settings.group.locale",
            vec![
                choice("look.language", "settings.language", languages),
                choice("look.scale", "settings.scale", scales),
            ],
        ),
        section(
            "settings.effects",
            vec![
                switch("look.motion", "settings.motion", "true", "false"),
                Row {
                    hint: Some(tr("settings.video_help")),
                    ..switch("look.pause_video", "settings.pause_video", "true", "false")
                },
            ],
        ),
        section(
            "settings.group.programs",
            vec![
                choice(
                    "look.gtk_theme",
                    "settings.gtk_theme",
                    names(&env.gtk_themes),
                ),
                choice(
                    "look.icon_theme",
                    "settings.icon_theme",
                    names(&env.icon_themes),
                ),
                choice(
                    "look.cursor_theme",
                    "settings.cursor_theme",
                    names(&env.cursor_themes),
                ),
                row("look.font", "settings.font", Control::Text),
            ],
        ),
        group(vec![png]),
    ];

    let wallpapers = ["space", "waves", "aurora"]
        .iter()
        .map(|w| (w.to_string(), tr(&format!("settings.wallpaper_{w}"))))
        .collect::<Vec<_>>();
    let mut wallpapers = wallpapers;
    let current = value("look.wallpaper");
    if !current.is_empty() && !wallpapers.iter().any(|(v, _)| v == current) {
        wallpapers.push((current.to_string(), tr("settings.wallpaper_picture")));
    }

    let mut menu_icon = row("menubar.menu_icon", "settings.menu_icon", Control::Text);
    menu_icon.hint = Some(tr("settings.menu_icon_hint"));
    let menubar = vec![group(vec![
        row(
            "menubar.height",
            "settings.menubar_height",
            Control::Slider { min: 20, max: 64 },
        ),
        choice(
            "menubar.clock_format",
            "settings.clock_format",
            env.clocks.clone(),
        ),
        menu_icon,
    ])];

    let zoom = value("dock.zoom");
    let zoom_on = zoom != "false" && !zoom.is_empty();
    let mut magnify = vec![switch(
        "dock.zoom",
        "settings.magnify",
        if zoom_on { zoom } else { "140" },
        "false",
    )];
    if zoom_on {
        magnify.push(row(
            "dock.zoom",
            "settings.magnify_amount",
            Control::Slider { min: 110, max: 300 },
        ));
    }
    let hide = ["never", "smart", "auto", "maximized"]
        .iter()
        .map(|h| (h.to_string(), tr(&format!("settings.hide_{h}"))))
        .collect();
    let dock = vec![
        group(vec![row(
            "dock.icon_size",
            "settings.icon_size",
            Control::Slider { min: 24, max: 128 },
        )]),
        group(magnify),
        group(vec![Row {
            hint: (value("dock.hide") != "never").then(|| tr("settings.dock_hint")),
            ..choice("dock.hide", "settings.dock_hide", hide)
        }]),
    ];

    let lock = vec![
        group(vec![
            minutes("lock.idle_minutes", "settings.lock_after"),
            minutes("lock.screen_off_minutes", "settings.screen_off"),
        ]),
        group(vec![row(
            "lock.placeholder",
            "settings.placeholder",
            Control::Text,
        )]),
    ];

    let apps = vec![Group {
        title: Some(tr("settings.apps_window")),
        rows: vec![
            row(
                "apps_panel.columns",
                "settings.columns",
                Control::Slider { min: 3, max: 12 },
            ),
            row(
                "apps_panel.rows",
                "settings.rows",
                Control::Slider { min: 2, max: 10 },
            ),
            row(
                "apps_panel.icon_size",
                "settings.icon_size",
                Control::Slider { min: 48, max: 192 },
            ),
        ],
    }];

    let terminal = vec![group(vec![
        Row {
            hint: Some(tr("settings.term_hint")),
            ..row("apps.terminal", "settings.terminal_command", Control::Text)
        },
        switch("terminal.osc52", "settings.osc52", "allow", "off"),
    ])];

    let parts = vec![Group {
        title: Some(tr("settings.parts_hint")),
        rows: vec![
            switch("parts.dock", "settings.part_dock", "mimshel", "plank"),
            switch("parts.menubar", "settings.part_menubar", "mimshel", "xfce"),
            switch("parts.notify", "settings.part_notify", "mimshel", "xfce"),
            switch("parts.desktop", "settings.part_desktop", "mimshel", "xfce"),
            switch(
                "parts.folders",
                "settings.part_folders",
                "mimshel",
                "thunar",
            ),
            switch(
                "parts.search_panel",
                "settings.part_search",
                "mimshel",
                "rofi",
            ),
            switch("parts.apps_panel", "settings.part_apps", "mimshel", "rofi"),
        ],
    }];

    let page = |id, icon, title: &str, kind| Page {
        id,
        title: tr(title),
        icon,
        kind,
        system: false,
    };
    let mut out = vec![
        page(
            "appearance",
            "preferences-desktop-theme",
            "settings.appearance",
            PageKind::Rows(appearance),
        ),
        page(
            "wallpaper",
            "preferences-desktop-wallpaper",
            "settings.wallpaper",
            PageKind::Wallpaper(wallpapers),
        ),
        page(
            "menubar",
            "preferences-desktop",
            "settings.menubar",
            PageKind::Rows(menubar),
        ),
        page(
            "dock",
            "preferences-system-windows",
            "settings.dock",
            PageKind::Rows(dock),
        ),
        page(
            "lock",
            "system-lock-screen",
            "settings.lock",
            PageKind::Rows(lock),
        ),
        page(
            "apps",
            "applications-other",
            "settings.apps",
            PageKind::Rows(apps),
        ),
        page(
            "terminal",
            "utilities-terminal",
            "settings.terminal",
            PageKind::Rows(terminal),
        ),
        page(
            "parts",
            "preferences-other",
            "settings.parts",
            PageKind::Rows(parts),
        ),
        page(
            "health",
            "dialog-information",
            "settings.health",
            PageKind::Rows(health(lang, env.health.as_ref())),
        ),
    ];
    // Reserve the page while discovery runs so a direct link works
    // immediately and the rest of the sidebar stays in place.
    {
        let mut groups = Vec::new();
        if !env.devices.choices.is_empty() {
            let mut rows = Vec::new();
            for (id, options) in &env.devices.choices {
                let opts = options
                    .iter()
                    .map(|(value, label)| {
                        let text = if *id == "profile" {
                            tr(&format!("settings.{value}"))
                        } else {
                            label.clone()
                        };
                        (value.clone(), text)
                    })
                    .collect();
                rows.push(choice(
                    &format!("device.{id}"),
                    &format!("settings.{id}"),
                    opts,
                ));
            }
            groups.push(section("settings.group.input", rows));
        }
        let info = env
            .devices
            .hardware
            .iter()
            .map(|(name, value)| Row {
                key: format!("device.{name}"),
                label: tr(&format!("settings.{name}")),
                hint: Some(value.clone()),
                control: Control::None,
            })
            .collect();
        if !env.devices.hardware.is_empty() {
            groups.push(Group {
                title: Some(tr("settings.hardware")),
                rows: info,
            });
        }
        groups.push(group(vec![row(
            "device.refresh",
            "settings.devices",
            Control::Button(tr("settings.refresh_devices")),
        )]));
        out.push(Page {
            system: true,
            ..page(
                "devices",
                "computer",
                "settings.devices",
                PageKind::Rows(groups),
            )
        });
    }
    if env.system {
        let system = |id, icon, title: &str, groups| Page {
            system: true,
            ..page(id, icon, title, PageKind::Rows(groups))
        };
        out.push(system(
            "displays",
            "preferences-desktop-display",
            "settings.displays",
            displays(lang, values, env),
        ));
        out.push(system(
            "keyboard",
            "preferences-desktop-keyboard",
            "settings.keyboard",
            keyboard(lang, values, env),
        ));
    }
    if env.shortcuts {
        out.push(Page {
            system: true,
            ..page(
                "shortcuts",
                "preferences-desktop-keyboard-shortcuts",
                "settings.shortcuts",
                PageKind::Shortcuts,
            )
        });
    }
    for (id, icon, title, command) in LINKS {
        if *id == "shortcuts" && env.shortcuts {
            continue;
        }
        if env.links.contains(id) && !(env.system && REPLACED.contains(id)) {
            let command = command.iter().map(|s| s.to_string()).collect();
            let mut link = page(id, icon, title, PageKind::Link(command));
            link.system = true;
            out.push(link);
        }
    }
    out
}

/// The Status page: what `mimshel doctor` found, by part, with a button to
/// check again and one to mend what `mimshel apply` can mend. The rows are
/// actions (`health.check`, `health.fix`) or plain text; none is a setting.
fn health(lang: Language, health: Option<&Health>) -> Vec<Group> {
    let tr = |key: &str| t(lang, key).to_string();
    let count = |key: &str, n: usize| tr(key).replace("{n}", &n.to_string());
    let Some(health) = health else {
        return vec![Group {
            title: None,
            rows: vec![Row {
                key: "health.checking".to_string(),
                label: tr("settings.health_checking"),
                hint: None,
                control: Control::None,
            }],
        }];
    };
    let failed: usize = health.failed.iter().map(|(_, n)| n).sum();
    let summary = Row {
        key: "health.check".to_string(),
        label: if failed == 0 {
            tr("settings.health_ok")
        } else {
            count("settings.health_failed", failed).replace("{total}", &health.checks.to_string())
        },
        hint: (failed == 0).then(|| count("settings.health_passed", health.checks)),
        control: Control::Button(tr("settings.health_check")),
    };
    let mut groups = vec![Group {
        title: None,
        rows: vec![summary],
    }];
    if failed == 0 {
        return groups;
    }
    // One box per part with its failed checks; a part whose checks did not
    // come along (an older caller) gets one line with their number.
    for (part, n) in &health.failed {
        let (label, advice) = health_part(part);
        let mut rows: Vec<Row> = health
            .details
            .iter()
            .filter(|(of, ..)| of == part)
            .enumerate()
            .map(|(i, (_, what, hint))| Row {
                key: format!("health.check.{part}.{i}"),
                label: what.clone(),
                hint: (!hint.is_empty()).then(|| hint.clone()),
                control: Control::None,
            })
            .collect();
        if rows.is_empty() {
            rows.push(Row {
                key: format!("health.part.{part}"),
                label: count("settings.health_problems", *n),
                hint: advice.map(tr),
                control: Control::None,
            });
        }
        groups.push(Group {
            title: Some(label.map_or_else(|| part.clone(), tr)),
            rows,
        });
    }
    if health.fixable {
        groups.push(Group {
            title: None,
            rows: vec![Row {
                key: "health.fix".to_string(),
                label: tr("settings.health_fix_label"),
                hint: Some(tr("settings.health_fix_hint")),
                control: Control::Button(tr("settings.health_fix")),
            }],
        });
    }
    groups
}

/// A `doctor` part as the Status page names it, and what to do about it
/// when applying again cannot mend it.
fn health_part(part: &str) -> (Option<&'static str>, Option<&'static str>) {
    match part {
        "env" => (Some("settings.health_part_env"), None),
        "install" => (
            Some("settings.health_part_install"),
            Some("settings.health_advice_install"),
        ),
        "look" => (Some("settings.appearance"), None),
        "wallpaper" => (Some("settings.wallpaper"), None),
        "panel" => (Some("settings.menubar"), None),
        "notify" => (Some("settings.health_part_notify"), None),
        "desktop" => (Some("settings.health_part_desktop"), None),
        "folders" => (Some("settings.health_part_folders"), None),
        "menu" => (Some("settings.health_part_menu"), None),
        "lock" => (Some("settings.lock"), None),
        "power" => (Some("settings.power"), None),
        "dock" => (Some("settings.dock"), None),
        "mimshel" => (Some("settings.health_part_service"), None),
        "config" => (
            Some("settings.health_part_config"),
            Some("settings.health_advice_config"),
        ),
        "build" => (
            Some("settings.health_part_build"),
            Some("settings.health_advice_build"),
        ),
        _ => (None, None),
    }
}

/// One box per monitor: resolution, refresh rate, rotation — and with
/// more than one, on/off, the main one and where it stands.
fn displays(lang: Language, values: &HashMap<String, String>, env: &Env) -> Vec<Group> {
    let tr = |key: &str| t(lang, key).to_string();
    let several = env.monitors.len() > 1;
    let mut groups = Vec::new();
    for (i, m) in env.monitors.iter().enumerate() {
        let key = |what: &str| format!("display.{}.{what}", m.name);
        let value = |what: &str| values.get(&key(what)).cloned().unwrap_or_default();
        let row = |what: &str, label: &str, control| Row {
            key: key(what),
            label: tr(label),
            hint: None,
            control,
        };
        let switch = || Control::Switch {
            on: "true".into(),
            off: "false".into(),
        };
        let mut rows = Vec::new();
        let active = value("active") != "false";
        if several {
            rows.push(row("active", "settings.display_on", switch()));
        }
        if active {
            let modes = m
                .modes
                .iter()
                .map(|(mode, _)| {
                    let mut label = mode.replace('x', " × ");
                    if m.preferred.as_deref() == Some(mode) {
                        label = format!("{label} {}", tr("settings.recommended"));
                    }
                    (mode.clone(), label)
                })
                .collect();
            let mode = value("mode");
            let rates = m
                .modes
                .iter()
                .find(|(md, _)| *md == mode)
                .map(|(_, rates)| {
                    rates
                        .iter()
                        .map(|r| (r.clone(), tr("settings.hz").replace("{n}", &hz(r))))
                        .collect()
                })
                .unwrap_or_default();
            let rotations = ["normal", "left", "right", "inverted"]
                .iter()
                .map(|r| (r.to_string(), tr(&format!("settings.rot_{r}"))))
                .collect();
            rows.push(row("mode", "settings.resolution", Control::Choice(modes)));
            rows.push(row("rate", "settings.refresh", Control::Choice(rates)));
            rows.push(row(
                "rotation",
                "settings.rotation",
                Control::Choice(rotations),
            ));
            if several {
                rows.push(row("primary", "settings.display_primary", switch()));
            }
            if several && i > 0 {
                let mut sides = Vec::new();
                for other in env.monitors.iter().filter(|o| o.name != m.name) {
                    for side in ["right", "left", "above", "below", "mirror"] {
                        let label =
                            tr(&format!("settings.side_{side}")).replace("{name}", &other.label);
                        sides.push((format!("{side}:{}", other.name), label));
                    }
                }
                rows.push(row("side", "settings.arrangement", Control::Choice(sides)));
            }
        }
        groups.push(Group {
            title: Some(m.label.clone()),
            rows,
        });
    }
    groups
}

/// A refresh rate as a person reads it: "165.00" → "165", "59.95" stays.
fn hz(rate: &str) -> String {
    rate.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Layouts (each removable while more than one is left, and one to add),
/// the switch, key repeat and Num Lock.
fn keyboard(lang: Language, values: &HashMap<String, String>, env: &Env) -> Vec<Group> {
    let tr = |key: &str| t(lang, key).to_string();
    let value = |key: &str| values.get(key).cloned().unwrap_or_default();
    let row = |key: String, label: String, control| Row {
        key,
        label,
        hint: None,
        control,
    };
    let current: Vec<String> = value("keyboard.layouts")
        .split(',')
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    let describe = |code: &str| {
        env.layouts
            .iter()
            .find(|(c, _)| c == code)
            .map_or(code.to_string(), |(_, d)| d.clone())
    };
    let mut layouts: Vec<Row> = current
        .iter()
        .enumerate()
        .map(|(i, code)| {
            let control = if current.len() > 1 {
                Control::Button(tr("settings.remove"))
            } else {
                Control::None
            };
            row(format!("keyboard.remove.{i}"), describe(code), control)
        })
        .collect();
    let addable = env
        .layouts
        .iter()
        .filter(|(c, _)| !current.contains(c))
        .cloned()
        .collect();
    layouts.push(row(
        "keyboard.add".into(),
        tr("settings.add_layout"),
        Control::Choice(addable),
    ));
    let mut switches = vec![(String::new(), tr("settings.switch_none"))];
    switches.extend(env.switches.iter().cloned());
    let switch = value("keyboard.switch");
    if !switch.is_empty() && !switches.iter().any(|(v, _)| *v == switch) {
        switches.push((switch.clone(), switch));
    }
    layouts.push(row(
        "keyboard.switch".into(),
        tr("settings.layout_switch"),
        Control::Choice(switches),
    ));
    let mut groups = vec![
        Group {
            title: Some(tr("settings.layouts")),
            rows: layouts,
        },
        Group {
            title: None,
            rows: vec![
                row(
                    "keyboard.delay".into(),
                    tr("settings.repeat_delay"),
                    Control::Slider {
                        min: 150,
                        max: 1000,
                    },
                ),
                row(
                    "keyboard.rate".into(),
                    tr("settings.repeat_rate"),
                    Control::Slider { min: 5, max: 60 },
                ),
            ],
        },
        Group {
            title: None,
            rows: vec![row(
                "keyboard.numlock".into(),
                tr("settings.numlock"),
                Control::Switch {
                    on: "true".into(),
                    off: "false".into(),
                },
            )],
        },
        Group {
            title: None,
            rows: vec![
                Row {
                    hint: Some(tr("keys.snap_note")),
                    ..row(
                        "keyboard.snap".into(),
                        tr("settings.snap"),
                        Control::Switch {
                            on: "true".into(),
                            off: "false".into(),
                        },
                    )
                },
                Row {
                    label: tr("settings.shortcuts"),
                    key: "keyboard.shortcuts".into(),
                    control: Control::Button(tr("keys.open")),
                    hint: None,
                },
            ],
        },
    ];
    if !env.shortcuts && !env.links.contains(&"shortcuts") {
        groups
            .last_mut()
            .unwrap()
            .rows
            .retain(|row| row.key != "keyboard.shortcuts");
    }
    groups
}

/// `options` with the current value in it: a value set by hand (a theme
/// that is not installed, scale 1.3) is shown as it is, not as another one.
fn with_current(mut options: Vec<(String, String)>, current: &str) -> Vec<(String, String)> {
    if !current.is_empty() && !options.iter().any(|(v, _)| v == current) {
        options.push((current.to_string(), current.to_string()));
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_hold_every_setting_as_set_takes_it() {
        let v = values(&Config::default());
        assert_eq!(v["dock.icon_size"], Config::default().dock_icon.to_string());
        assert_eq!(v["dock.hide"], "smart");
        assert_eq!(v["look.language"], "en");
        assert_eq!(
            v["parts.dock"],
            if Config::default().dock {
                "mimshel"
            } else {
                "plank"
            }
        );
        assert!(!v["apps.terminal"].contains(','), "{}", v["apps.terminal"]);
        // Every value can be written back by `mimshel set`.
        for (key, _) in mimshel_core::config::SETTINGS {
            let Some(value) = v.get(*key) else {
                continue;
            };
            if value.is_empty() {
                continue;
            }
            assert!(
                mimshel_core::config::setting_value(key, value).is_ok(),
                "{key} = {value}"
            );
        }
    }

    #[test]
    fn every_row_is_a_known_setting() {
        let v = values(&Config::default());
        let env = Env {
            links: LINKS.iter().map(|l| l.0).collect(),
            devices: Devices {
                hardware: vec![
                    ("cpu", "A".into()),
                    ("memory", "16 GiB".into()),
                    ("gpu", "B".into()),
                ],
                choices: ["profile", "input", "output"]
                    .into_iter()
                    .map(|id| (id, Vec::new()))
                    .collect(),
                ..Devices::default()
            },
            ..Env::default()
        };
        let all = pages(Language::Ru, &v, &env);
        for page in &all {
            if let PageKind::Rows(groups) = &page.kind {
                for row in groups.iter().flat_map(|g| &g.rows) {
                    // Device actions and readouts are independent of config.toml.
                    let device = page.id == "devices"
                        && matches!(
                            row.key.as_str(),
                            "device.refresh"
                                | "device.cpu"
                                | "device.memory"
                                | "device.gpu"
                                | "device.input"
                                | "device.output"
                                | "device.profile"
                        );
                    assert!(
                        device
                            || (page.id == "health" && row.key.starts_with("health."))
                            || mimshel_core::config::SETTINGS
                                .iter()
                                .any(|(k, _)| *k == row.key),
                        "{}",
                        row.key
                    );
                    assert!(!row.label.starts_with("settings."), "{}", row.label);
                }
            }
        }
        assert_eq!(all.len(), 10 + LINKS.len());
    }

    /// The rows of the Status page for this result of the checks.
    fn health_rows(health: Option<Health>) -> Vec<Row> {
        let env = Env {
            health,
            ..Env::default()
        };
        let all = pages(Language::En, &values(&Config::default()), &env);
        let page = all.iter().find(|p| p.id == "health").expect("the page");
        let PageKind::Rows(groups) = &page.kind else {
            panic!("the Status page has rows");
        };
        groups.iter().flat_map(|g| g.rows.clone()).collect()
    }

    #[test]
    fn status_page_before_and_after_the_checks() {
        // Not checked yet: one line, nothing to press.
        let rows = health_rows(None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].control, Control::None);

        // All is well: the summary with «Check again», nothing to fix.
        let rows = health_rows(Some(Health {
            checks: 60,
            failed: Vec::new(),
            fixable: false,
            details: Vec::new(),
        }));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, "health.check");
        assert!(matches!(rows[0].control, Control::Button(_)));
        assert_eq!(rows[0].hint.as_deref(), Some("Checks passed: 60"));
    }

    #[test]
    fn status_page_lists_failed_checks_by_part_and_offers_the_fix() {
        let failed = vec![
            ("lock".to_string(), 2),
            ("install".to_string(), 1),
            ("later-part".to_string(), 1),
        ];
        let details = vec![
            (
                "lock".to_string(),
                "the lock command → mimshel lock".to_string(),
                "mimshel apply lock".to_string(),
            ),
            (
                "install".to_string(),
                "package zenity".to_string(),
                "./install.sh in the project folder".to_string(),
            ),
            (
                "lock".to_string(),
                "xss-lock is running".to_string(),
                String::new(),
            ),
        ];
        let env = Env {
            health: Some(Health {
                checks: 60,
                failed: failed.clone(),
                fixable: true,
                details,
            }),
            ..Env::default()
        };
        let all = pages(Language::En, &values(&Config::default()), &env);
        let page = all.iter().find(|p| p.id == "health").expect("the page");
        let PageKind::Rows(groups) = &page.kind else {
            panic!("the Status page has rows");
        };
        assert_eq!(groups[0].rows[0].label, "Needs attention: 4 of 60 checks");
        // A box per part, in the order the parts failed, with its checks.
        type Lines<'a> = Vec<(&'a str, Option<&'a str>)>;
        let boxes: Vec<(Option<&str>, Lines)> = groups[1..groups.len() - 1]
            .iter()
            .map(|g| {
                (
                    g.title.as_deref(),
                    g.rows
                        .iter()
                        .map(|r| (r.label.as_str(), r.hint.as_deref()))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            boxes,
            [
                (
                    Some("Lock Screen"),
                    vec![
                        (
                            "the lock command → mimshel lock",
                            Some("mimshel apply lock")
                        ),
                        ("xss-lock is running", None),
                    ]
                ),
                (
                    Some("Packages, themes and fonts"),
                    vec![("package zenity", Some("./install.sh in the project folder"))]
                ),
                // A part the page has no name for, and no checks came for it.
                (Some("later-part"), vec![("Problems: 1", None)]),
            ]
        );
        let last = groups.last().unwrap();
        assert!(matches!(
            last.rows.last().map(|r| (&*r.key, &r.control)),
            Some(("health.fix", Control::Button(_)))
        ));

        // Nothing `apply` can mend: no «Fix».
        let rows = health_rows(Some(Health {
            checks: 60,
            failed,
            fixable: false,
            details: Vec::new(),
        }));
        assert!(rows.iter().all(|r| r.key != "health.fix"));
    }

    #[test]
    fn current_values_stay_in_choices() {
        let mut v = values(&Config::default());
        v.insert("look.scale".into(), "1.3".into());
        let all = pages(Language::En, &v, &Env::default());
        let PageKind::Rows(groups) = &all[0].kind else {
            panic!("appearance has rows");
        };
        let scale = groups
            .iter()
            .flat_map(|g| &g.rows)
            .find(|r| r.key == "look.scale")
            .expect("scale setting");
        let Control::Choice(options) = &scale.control else {
            panic!("scale is a choice");
        };
        assert!(options.iter().any(|(v, _)| v == "1.3"));
        assert!(options.iter().any(|(v, l)| v == "1.5" && l == "150 %"));
    }

    fn monitor(name: &str, label: &str) -> Monitor {
        Monitor {
            name: name.into(),
            label: label.into(),
            modes: vec![
                ("2560x1600".into(), vec!["165.00".into(), "60.00".into()]),
                ("1920x1200".into(), vec!["165.00".into(), "59.95".into()]),
            ],
            preferred: Some("2560x1600".into()),
        }
    }

    fn system_page(env: &Env, values: &HashMap<String, String>, id: &str) -> Vec<Group> {
        pages(Language::Ru, values, env)
            .into_iter()
            .find(|p| p.id == id)
            .map(|p| match p.kind {
                PageKind::Rows(groups) => groups,
                _ => panic!("{id} has rows"),
            })
            .expect("page is there")
    }

    #[test]
    fn displays_page_rows_per_monitor() {
        let mut env = Env {
            system: true,
            links: LINKS.iter().map(|l| l.0).collect(),
            monitors: vec![monitor("eDP-1", "Ноутбук")],
            ..Env::default()
        };
        let mut v = HashMap::new();
        v.insert("display.eDP-1.mode".to_string(), "1920x1200".to_string());
        let one = system_page(&env, &v, "displays");
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].title.as_deref(), Some("Ноутбук"));
        assert_eq!(one[0].rows.len(), 3, "resolution, rate, rotation");
        let Control::Choice(rates) = &one[0].rows[1].control else {
            panic!("rate is a choice");
        };
        assert_eq!(rates[0], ("165.00".to_string(), "165 Гц".to_string()));
        assert_eq!(rates[1].1, "59.95 Гц");
        let Control::Choice(modes) = &one[0].rows[0].control else {
            panic!("mode is a choice");
        };
        assert_eq!(modes[0].1, "2560 × 1600 (рекомендуется)");
        // Our pages stand in for the Xfce dialogs, in the System group.
        let all = pages(Language::Ru, &v, &env);
        assert_eq!(all.iter().filter(|p| p.id == "displays").count(), 1);
        assert!(
            all.iter()
                .find(|p| p.id == "keyboard")
                .is_some_and(|p| p.system)
        );

        env.monitors.push(monitor("HDMI-1", "Dell"));
        let two = system_page(&env, &v, "displays");
        assert_eq!(two[0].rows.len(), 5, "on, resolution, rate, rotation, main");
        assert_eq!(two[1].rows.len(), 6, "and where it stands");
        let Control::Choice(sides) = &two[1].rows[5].control else {
            panic!("position is a choice");
        };
        assert!(sides.contains(&("right:eDP-1".to_string(), "Справа от «Ноутбук»".to_string())));
        v.insert("display.HDMI-1.active".to_string(), "false".to_string());
        assert_eq!(
            system_page(&env, &v, "displays")[1].rows.len(),
            1,
            "only «on»"
        );
    }

    #[test]
    fn keyboard_page_layouts() {
        let env = Env {
            system: true,
            layouts: vec![
                ("us".into(), "English (US)".into()),
                ("ru".into(), "Russian".into()),
                ("de".into(), "German".into()),
            ],
            switches: vec![("grp:alt_shift_toggle".into(), "Alt+Shift".into())],
            ..Env::default()
        };
        let mut v = HashMap::new();
        v.insert("keyboard.layouts".to_string(), "us,ru".to_string());
        let page = system_page(&env, &v, "keyboard");
        let rows = &page[0].rows;
        assert_eq!(rows[0].label, "English (US)");
        assert_eq!(rows[1].key, "keyboard.remove.1");
        assert!(matches!(rows[1].control, Control::Button(_)));
        let Control::Choice(add) = &rows[2].control else {
            panic!("add is a choice");
        };
        assert_eq!(add, &[("de".to_string(), "German".to_string())]);
        // The last layout cannot be removed.
        v.insert("keyboard.layouts".to_string(), "us".to_string());
        let page = system_page(&env, &v, "keyboard");
        assert_eq!(page[0].rows[0].control, Control::None);
    }

    #[test]
    fn zoom_amount_only_when_zoom_is_on() {
        let mut v = values(&Config::default());
        let dock = |v: &HashMap<String, String>| {
            let all = pages(Language::En, v, &Env::default());
            match &all[3].kind {
                PageKind::Rows(groups) => groups[1].rows.len(),
                _ => 0,
            }
        };
        v.insert("dock.zoom".into(), "180".into());
        assert_eq!(dock(&v), 2);
        v.insert("dock.zoom".into(), "false".into());
        assert_eq!(dock(&v), 1);
    }
}
