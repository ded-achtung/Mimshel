use super::*;
use mimshel_core::config::Config;

fn fixture() -> SettingsView {
    let env = Env {
        shortcuts: true,
        system: true,
        links: vec!["shortcuts"],
        ..Env::default()
    };
    let mut v = SettingsView::new(Language::Ru, crate::model::values(&Config::default()), env);
    v.show_page("shortcuts");
    assert_eq!(v.pages.iter().filter(|p| p.id == "shortcuts").count(), 1);
    let list = [
        (
            false,
            "<Super>space",
            "/home/test/.local/bin/mimshel search",
        ),
        (true, "<Alt>F4", "close_window_key"),
        (true, "<Super>1", "workspace_1_key"),
        (true, "Up", "up_key"),
        (
            false,
            "XF86AudioMute",
            "/usr/bin/wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle",
        ),
    ]
    .into_iter()
    .map(|(window, keys, action)| Binding {
        window,
        keys: keys.into(),
        action: action.into(),
        notify: None,
    })
    .collect();
    v.set_shortcuts(Ok(list), None);
    assert_eq!(v.shortcuts.bindings.len(), 4);
    v
}

fn press(v: &mut SettingsView, t: Target) -> Action {
    v.shortcut_click(t)
}

#[test]
fn edit_on_keyboard_rejects_conflict_and_escape_leaves_source_alone() {
    let mut v = fixture();
    press(&mut v, Target::Record);
    let alt_f4 = KeyPress {
        alt: true,
        ..KeyPress::plain(Key::F(4))
    };
    v.record_key(alt_f4, "XK_F4");
    assert!(!v.recording_shortcut());
    assert!(!v.shortcuts.can_save());
    assert_eq!(v.key(KeyPress::plain(Key::Return)), Action::Redraw);
    assert_eq!(v.key(KeyPress::plain(Key::Escape)), Action::Redraw);
    assert!(v.shortcuts.draft.is_none());
    assert_eq!(v.shortcuts.current().unwrap().key, "space");
    press(&mut v, Target::Record);
    v.record_key(
        KeyPress {
            shift: true,
            ctrl: true,
            ..KeyPress::plain(Key::Char('!'))
        },
        "XK_1",
    );
    assert_eq!(
        v.shortcuts.draft.as_ref().unwrap().accelerator(),
        "<Primary><Shift>1"
    );
    let Action::Rebind(old, c) = v.key(KeyPress::plain(Key::Return)) else {
        panic!("save missing")
    };
    assert_eq!(old.keys, "<Super>space");
    assert_eq!(c.key, "1");
    assert!(v.saving_shortcut());
    assert_eq!(press(&mut v, Target::Save), Action::Nothing);
}

#[test]
fn focus_loss_and_timeout_end_capture() {
    let mut v = fixture();
    press(&mut v, Target::Record);
    v.stop_recording(false);
    assert_eq!(
        v.record_key(KeyPress::plain(Key::F2), "XK_F2"),
        Action::Nothing
    );
    assert!(v.shortcuts.draft.is_none());
    press(&mut v, Target::Record);
    for _ in 0..15 {
        v.tick();
    }
    assert!(!v.recording_shortcut());
    assert!(v.shortcuts.draft.is_none());
}

#[test]
fn clicks_change_a_workspace_only_after_save_even_at_minimum_size() {
    let mut v = fixture();
    let mut fonts = Fonts::new("Inter");
    let mut icons = Icons::new("hicolor");
    let mut click = |v: &mut SettingsView, target: Target| {
        v.render(MIN_SIZE, &mut fonts, &mut icons);
        let (r, _) = v
            .hits
            .iter()
            .find(|(_, h)| *h == Hit::Shortcut(target))
            .expect("control visible");
        assert!(r.0 >= SIDEBAR_W && r.0 + r.2 <= MIN_SIZE.0 as f32);
        v.press(r.0 + r.2 / 2., r.1 + r.3 / 2.)
    };
    for target in [
        Target::Category(3),
        Target::Record,
        Target::Key("Ctrl"),
        Target::Key("Alt"),
        Target::Key("k"),
    ] {
        assert_eq!(click(&mut v, target), Action::Redraw);
    }
    let Action::Rebind(old, chord) = click(&mut v, Target::Save) else {
        panic!("save missing")
    };
    assert_eq!(old.action, "workspace_1_key");
    assert_eq!(chord.accelerator(), "<Primary><Alt>k");
    assert_eq!(v.shortcuts.current().unwrap().accelerator(), "<Super>1");
}

#[test]
fn search_and_media_layer_select_the_right_binding() {
    let mut v = fixture();
    let list = v.shortcuts.indices(v.lang, "звук");
    assert_eq!(list.len(), 1);
    press(&mut v, Target::Select(list[0]));
    assert!(v.shortcuts.extra);
    assert_eq!(v.shortcuts.current().unwrap().key, "XF86AudioMute");
    press(&mut v, Target::Extra);
    assert!(!v.shortcuts.extra);
    assert_eq!(v.shortcuts.indices(v.lang, "Alt + F4").len(), 1);
    assert_eq!(v.shortcuts.indices(v.lang, "закрыть окно").len(), 1);
}

#[test]
fn distinguishes_pipewire_actions_and_the_window_menu() {
    let v = fixture();
    let mut b = v.shortcuts.bindings[0].clone();
    for (action, key) in [
        (
            "/usr/bin/wpctl set-volume -l 1.0 @DEFAULT_AUDIO_SINK@ 5%+",
            "keys.volume_up",
        ),
        (
            "/usr/bin/wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-",
            "keys.volume_down",
        ),
        (
            "/usr/bin/wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle",
            "keys.mute",
        ),
    ] {
        b.action = action.into();
        assert_eq!(labels::label(v.lang, &b), t(v.lang, key));
    }
    b.window = true;
    b.action = "popup_menu_key".into();
    assert_eq!(labels::label(v.lang, &b), t(v.lang, "keys.window_menu"));
}
