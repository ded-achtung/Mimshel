//! The report is built once on arrival. Expanding, searching or filtering
//! only changes the presentation of this run.
mod artwork;
mod layout;
#[cfg(test)]
mod tests;

use super::*;
use crate::model::{Health, HealthCheck};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Target {
    Check,
    Related(&'static str),
    Summary,
    Toggle(usize),
    ExpandAll,
    Issues,
    Offer,
    Cancel,
    Repair,
}

#[derive(Default)]
pub(super) struct State {
    sections: Vec<Section>,
    checked_at: String,
    busy: bool,
    completed: bool,
    returning: bool,
    repairing: bool,
    confirming: bool,
    fixable: bool,
    issues_only: bool,
    focus: Option<usize>,
    reveal: bool,
}

// A category is a display choice. It never changes the parts passed to apply.
const CATEGORIES: &[(&str, &str, &[&str])] = &[
    (
        "health.system",
        "parts",
        &["env", "install", "config", "build"],
    ),
    ("health.service", "health", &["mimshel"]),
    (
        "health.look",
        "wallpaper",
        &["look", "wallpaper", "desktop"],
    ),
    ("health.panel", "dock", &["panel", "notify", "dock"]),
    ("health.apps", "apps", &["menu", "folders"]),
    ("health.lock", "lock", &["greeter", "lock", "power"]),
    ("health.other", "terminal", &[]),
];

struct Section {
    name: &'static str,
    icon: &'static str,
    checks: Vec<HealthCheck>,
    failed: usize,
    expanded: bool,
}

impl Section {
    fn matches(&self, lang: Language, query: &str) -> bool {
        t(lang, self.name).to_lowercase().contains(query)
            || self.checks.iter().any(|c| matches_check(c, query))
    }
}

fn matches_check(c: &HealthCheck, q: &str) -> bool {
    !q.is_empty() && (c.label.to_lowercase().contains(q) || c.hint.to_lowercase().contains(q))
}

fn setting(part: &str) -> Option<(&'static str, &'static str)> {
    Some(match part {
        "look" => ("appearance", "look.appearance"),
        "wallpaper" => ("wallpaper", ""),
        "desktop" => ("parts", "parts.desktop"),
        "dock" => ("dock", "dock.icon_size"),
        "panel" | "menubar" => ("menubar", "menubar.height"),
        "notify" => ("parts", "parts.notify"),
        "folders" => ("parts", "parts.folders"),
        "menu" => ("apps", "apps_panel.columns"),
        "lock" => ("lock", "lock.idle_minutes"),
        "power" => ("devices", ""),
        "keyboard" => ("keyboard", ""),
        "displays" => ("displays", ""),
        _ => return None,
    })
}

impl State {
    fn report(health: Health) -> Self {
        let mut sections: Vec<_> = CATEGORIES
            .iter()
            .map(|&(name, icon, _)| Section {
                name,
                icon,
                checks: Vec::new(),
                failed: 0,
                expanded: false,
            })
            .collect();
        for check in health.checks {
            let category = CATEGORIES
                .iter()
                .position(|(_, _, ids)| ids.contains(&check.part))
                .unwrap_or(CATEGORIES.len() - 1);
            let section = &mut sections[category];
            section.failed += usize::from(!check.ok);
            section.checks.push(check);
        }
        sections.retain(|s| !s.checks.is_empty());
        sections.sort_by_key(|s| s.failed == 0);
        for s in &mut sections {
            s.checks.sort_by_key(|c| c.ok);
            s.expanded = s.failed > 0;
        }
        let issues_only = sections.iter().any(|s| s.failed > 0);
        Self {
            checked_at: health.checked_at,
            completed: true,
            issues_only,
            fixable: health.fixable && issues_only,
            sections,
            ..Self::default()
        }
    }

    fn counts(&self) -> (usize, usize) {
        self.sections.iter().fold((0, 0), |(total, failed), s| {
            (total + s.checks.len(), failed + s.failed)
        })
    }

    pub(super) fn matches(&self, lang: Language, q: &str) -> bool {
        self.sections.iter().any(|s| s.matches(lang, q))
    }

    pub(super) fn leave(&mut self) {
        self.confirming = false;
        self.focus = None;
        self.reveal = false;
    }

    fn visible(&self) -> usize {
        if self.issues_only {
            self.sections.iter().take_while(|s| s.failed != 0).count()
        } else {
            self.sections.len()
        }
    }

    fn all_open(&self) -> bool {
        self.sections[..self.visible()].iter().all(|s| s.expanded)
    }

    pub(super) fn find(&mut self, lang: Language, query: &str) {
        if query.is_empty() || !self.matches(lang, query) {
            return;
        }
        self.issues_only = false;
        for section in &mut self.sections {
            section.expanded = section.matches(lang, query);
        }
        self.focus = self.sections.iter().position(|s| s.expanded);
        self.reveal = true;
    }
}

impl SettingsView {
    pub fn checking_health(&self) -> bool {
        self.diagnostics.busy
    }

    pub fn repairing_health(&self) -> bool {
        self.diagnostics.repairing
    }

    /// Keep the previous rows on screen while the next run is in progress.
    pub fn set_health(&mut self, health: Option<Health>) {
        self.version += 1;
        if self.page_id() == "health" {
            self.scroll = 0.;
            self.hover = None;
        }
        match health {
            Some(data) => {
                let mut next = State::report(data);
                if self.diagnostics.returning {
                    for section in &mut next.sections {
                        if let Some(old) = self
                            .diagnostics
                            .sections
                            .iter()
                            .find(|s| s.name == section.name)
                        {
                            section.expanded = old.expanded;
                        }
                    }
                }
                self.diagnostics = next;
                if self.page_id() == "health" {
                    self.diagnostics
                        .find(self.lang, &self.query.text().trim().to_lowercase());
                }
            }
            None => {
                self.diagnostics.leave();
                self.diagnostics.busy = true;
                self.diagnostics.repairing = false;
            }
        }
    }

    pub(super) fn health_click(&mut self, target: Target) -> Action {
        use Target::*;
        if self.page_id() != "health" || self.diagnostics.busy {
            return Action::Nothing;
        }
        let state = &mut self.diagnostics;
        self.version += 1;
        state.focus = None;
        state.reveal = false;
        match target {
            Related(part) => {
                if let Some((id, key)) = setting(part) {
                    state.returning = true;
                    return self.open_setting(id, key);
                }
            }
            Summary => {
                // Check labels and hints can include private paths. Only
                // copy localized category names, counts and build version.
                let mut lines = vec![format!("Mimshel {}", mimshel_core::VERSION)];
                for s in &state.sections {
                    lines.push(format!(
                        "{}  {}/{} ✓",
                        t(self.lang, s.name),
                        s.checks.len() - s.failed,
                        s.checks.len()
                    ));
                }
                return Action::Copy(lines.join("\n"));
            }
            Check => {
                self.set_health(None);
                return Action::CheckHealth;
            }
            Toggle(i) if i < state.visible() => {
                let s = &mut state.sections[i];
                s.expanded = !s.expanded;
                state.focus = Some(i);
                state.reveal = s.expanded;
            }
            ExpandAll => {
                let expand = !state.all_open();
                let n = state.visible();
                for s in &mut state.sections[..n] {
                    s.expanded = expand;
                }
            }
            Issues if state.counts().1 > 0 => {
                state.issues_only = !state.issues_only;
                for s in &mut state.sections {
                    s.expanded = s.failed > 0;
                }
                self.scroll = 0.;
            }
            Offer if state.fixable => {
                state.confirming = true;
                self.scroll = 0.;
            }
            Cancel => state.confirming = false,
            Repair if state.fixable && state.confirming => {
                state.confirming = false;
                state.busy = true;
                state.repairing = true;
                self.scroll = 0.;
                return Action::FixHealth;
            }
            _ => return Action::Nothing,
        }
        Action::Redraw
    }

    pub(super) fn health_key(&mut self, k: KeyPress) -> Option<Action> {
        if self.page_id() != "health" || self.finding {
            return None;
        }
        if k.ctrl && matches!(k.key, Key::Char(c) if mimshel_core::input::latin(c) == 'r') {
            return Some(self.health_click(Target::Check));
        }
        let state = &mut self.diagnostics;
        if state.confirming && k.key == Key::Escape {
            return Some(self.health_click(Target::Cancel));
        }
        let n = state.visible();
        if n == 0 || state.busy {
            return None;
        }
        let at = state.focus;
        let next = match k.key {
            Key::Tab if k.shift => at.map_or(n - 1, |i| (i + n - 1) % n),
            Key::Tab => at.map_or(0, |i| (i + 1) % n),
            Key::Up => at?.saturating_sub(1),
            Key::Down => (at? + 1).min(n - 1),
            Key::Return | Key::Char(' ') | Key::Left | Key::Right => {
                let i = at?;
                if matches!(k.key, Key::Left | Key::Right)
                    && state.sections[i].expanded == (k.key == Key::Right)
                {
                    return Some(Action::Nothing);
                }
                return Some(self.health_click(Target::Toggle(i)));
            }
            Key::Escape if at.is_some() => {
                state.leave();
                self.version += 1;
                return Some(Action::Redraw);
            }
            _ => return None,
        };
        state.focus = Some(next);
        state.reveal = true;
        self.version += 1;
        Some(Action::Redraw)
    }
}
