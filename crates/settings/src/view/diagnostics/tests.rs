use super::*;
use mimshel_core::config::Config;

fn fixture(issues: bool) -> Health {
    let checks = [
        ("env", "Session", true),
        ("install", "System font", true),
        ("mimshel", "Service", true),
        ("menu", "Keyboard shortcut", true),
        ("lock", "Background", true),
        ("lock", "Screen lock", !issues),
        ("panel", "Panel", true),
        ("greeter", "Login screen", !issues),
        ("look", "Theme", true),
        ("new-part", "Additional check", !issues),
    ]
    .into_iter()
    .map(|(part, label, ok)| HealthCheck {
        part,
        ok,
        label: label.into(),
        hint: if ok {
            String::new()
        } else {
            "Repair instructions".into()
        },
    })
    .collect();
    Health {
        checks,
        checked_at: "2026-12-12, 12:00".into(),
        fixable: issues,
    }
}

fn view() -> SettingsView {
    let mut v = SettingsView::new(
        Language::En,
        crate::values(&Config::default()),
        Env::default(),
    );
    v.show_page("health");
    v
}

#[test]
fn failing_check_opens_the_setting_and_summary_omits_private_details() {
    let mut v = view();
    v.set_health(Some(fixture(true)));
    v.diagnostics.sections[0].expanded = true;
    v.diagnostics.sections[0].checks[0].hint = "/private/home/example".into();
    let Action::Copy(text) = v.health_click(Target::Summary) else {
        panic!()
    };
    assert!(text.contains("Mimshel") && !text.contains("private"));
    v.health_click(Target::Related("lock"));
    assert_eq!(v.page_id(), "lock");
    assert_eq!(v.focus, Some(0));
    v.show_page("health");
    v.set_health(None);
    v.set_health(Some(fixture(true)));
    assert!(v.diagnostics.sections[0].expanded);
}

#[test]
fn the_summary_counts_every_result_once_and_issues_are_visible_first() {
    let mut v = view();
    v.set_health(Some(fixture(true)));
    let state = &v.diagnostics;
    assert_eq!(state.counts(), (10, 3));
    assert_eq!(state.sections.len(), 7);
    assert_eq!(state.visible(), 2);
    assert_eq!(state.sections[0].name, "health.lock");
    assert_eq!(state.sections[0].failed, 2);
    assert_eq!(state.sections[1].name, "health.other");
    assert!(state.all_open());
    assert_eq!(state.sections[0].checks[0].hint, "Repair instructions");
    v.health_click(Target::Issues);
    assert_eq!(v.diagnostics.visible(), 7);
    v.health_click(Target::ExpandAll);
    assert!(v.diagnostics.all_open());
    v.health_click(Target::ExpandAll);
    assert!(v.diagnostics.sections.iter().all(|s| !s.expanded));
    v.set_health(Some(fixture(false)));
    assert_eq!(v.diagnostics.counts(), (10, 0));
    assert_eq!(v.diagnostics.visible(), 7);
    assert_eq!(v.health_click(Target::Offer), Action::Nothing);
}

#[test]
fn checking_prevents_duplicate_jobs_and_does_not_close_another_page() {
    let mut v = view();
    v.set_health(None);
    assert_eq!(v.health_click(Target::Check), Action::Nothing);
    v.set_health(Some(fixture(false)));
    assert_eq!(
        v.key(KeyPress {
            ctrl: true,
            ..KeyPress::plain(Key::Char('к'))
        }),
        Action::CheckHealth
    );
    assert_eq!(v.health_click(Target::Check), Action::Nothing);
    v.show_page("appearance");
    v.open = Some(0);
    v.set_health(Some(Health::default()));
    assert_eq!(v.open, Some(0));
    assert!(v.diagnostics.completed);
    assert_eq!(v.diagnostics.counts(), (0, 0));
    assert_eq!(v.health_click(Target::Check), Action::Nothing);
}

#[test]
fn search_reveals_a_passing_check_even_in_the_issues_view() {
    let mut v = view();
    v.set_health(Some(fixture(true)));
    v.key(KeyPress {
        ctrl: true,
        ..KeyPress::plain(Key::Char('f'))
    });
    for c in "system font".chars() {
        v.key(KeyPress::plain(Key::Char(c)));
    }
    assert!(v.matches_page(&v.pages[v.page], &v.search_term()));
    v.key(KeyPress::plain(Key::Return));
    assert_eq!(v.page_id(), "health");
    assert!(!v.diagnostics.issues_only);
    let at = v.diagnostics.focus.unwrap();
    assert!(v.diagnostics.sections[at].expanded);
    assert_eq!(v.diagnostics.sections[at].name, "health.system");
    v.key(KeyPress::plain(Key::Left));
    assert!(!v.diagnostics.sections[at].expanded);
    v.key(KeyPress::plain(Key::Right));
    assert!(v.diagnostics.sections[at].expanded);
}

#[test]
fn repairs_need_a_new_confirmation_after_cancel_or_navigation() {
    let mut v = view();
    v.set_health(Some(fixture(true)));
    assert_eq!(v.health_click(Target::Repair), Action::Nothing);
    v.health_click(Target::Offer);
    v.key(KeyPress::plain(Key::Escape));
    assert_eq!(v.health_click(Target::Repair), Action::Nothing);
    v.health_click(Target::Offer);
    v.show_page("appearance");
    v.show_page("health");
    assert_eq!(v.health_click(Target::Repair), Action::Nothing);
    v.health_click(Target::Offer);
    assert_eq!(v.health_click(Target::Repair), Action::FixHealth);
    assert!(v.repairing_health());
    assert_eq!(v.health_click(Target::Repair), Action::Nothing);
    assert_eq!(v.health_click(Target::Check), Action::Nothing);
    v.set_health(None);
    assert!(!v.repairing_health());
    let mut manual = fixture(true);
    manual.fixable = false;
    v.set_health(Some(manual));
    assert_eq!(v.health_click(Target::Offer), Action::Nothing);
}

#[test]
fn small_window_keeps_controls_visible_and_scrolls_past_the_header() {
    let mut v = view();
    v.set_health(Some(fixture(true)));
    let mut fonts = Fonts::new("Inter");
    let mut icons = Icons::new("hicolor");
    let mut click = |v: &mut SettingsView, target| {
        v.render(MIN_SIZE, &mut fonts, &mut icons);
        let &(r, _) = v
            .hits
            .iter()
            .find(|(_, hit)| *hit == Hit::Health(target))
            .expect("visible control");
        assert!(r.0 >= SIDEBAR_W && r.0 + r.2 <= MIN_SIZE.0 as f32);
        assert!(r.1 >= 0. && r.1 + r.3 <= MIN_SIZE.1 as f32 && r.3 > 0.);
        v.press(r.0 + r.2 / 2., r.1 + r.3 / 2.)
    };
    for target in [
        Target::Offer,
        Target::Cancel,
        Target::Issues,
        Target::ExpandAll,
    ] {
        assert_eq!(click(&mut v, target), Action::Redraw);
    }
    v.key(KeyPress::plain(Key::PageDown));
    v.key(KeyPress::plain(Key::PageDown));
    assert!(v.scroll > 0.);
    assert_eq!(click(&mut v, Target::Check), Action::CheckHealth);
    assert_eq!(v.scroll, 0.);
}
