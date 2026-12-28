//! Program preferences. Only the selected entry has switches in the view.
//! The application index and hardware probe are supplied by the window.
use super::*;
use crate::model::Group;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Programs {
    pub entries: Vec<Program>,
    pub hidden_icons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub id: String,
    pub name: String,
    pub hidden: bool,
    pub gpu: Option<(bool, bool)>, // (desktop file preference, current choice)
}

impl SettingsView {
    pub fn set_programs(&mut self, data: Programs) -> bool {
        if self.programs == data {
            return false;
        }
        self.programs = data;
        self.rebuild();
        true
    }

    pub(super) fn program_rows(&mut self, pages: &mut [Page]) {
        let tr = |key| t(self.lang, key).to_owned();
        if !self.programs.hidden_icons.is_empty()
            && let Some(PageKind::Rows(groups)) = pages
                .iter_mut()
                .find(|p| p.id == "menubar")
                .map(|p| &mut p.kind)
        {
            groups.push(Group {
                title: Some(tr("settings.hidden_icons")),
                rows: self
                    .programs
                    .hidden_icons
                    .iter()
                    .map(|id| Row {
                        key: format!("manage.icon.{id}"),
                        label: id.clone(),
                        hint: None,
                        control: Control::Button(tr("settings.restore_icon")),
                    })
                    .collect(),
            });
        }
        let Some(PageKind::Rows(groups)) = pages
            .iter_mut()
            .find(|p| p.id == "apps")
            .map(|p| &mut p.kind)
        else {
            return;
        };
        if self.programs.entries.is_empty() {
            return;
        }
        let make = |key: &str, label, control| Row {
            key: key.to_owned(),
            label: tr(label),
            hint: None,
            control,
        };
        let toggle = || Control::Switch {
            on: "true".into(),
            off: "false".into(),
        };
        let mut rows = vec![
            make("local.filter", "settings.app_filter", Control::Text),
            make("local.hidden", "settings.only_hidden", toggle()),
        ];
        let query = self.value("local.filter").to_lowercase();
        let hidden = self.value("local.hidden") == "true";
        let entries: Vec<_> = self
            .programs
            .entries
            .iter()
            .filter(|p| {
                (!hidden || p.hidden)
                    && (query.is_empty()
                        || p.name.to_lowercase().contains(&query)
                        || p.id.to_lowercase().contains(&query))
            })
            .collect();
        if let Some(selected) = entries
            .iter()
            .find(|p| p.id == self.value("local.program"))
            .or_else(|| entries.first())
        {
            self.values
                .insert("local.program".into(), selected.id.clone());
            let mut choice = make(
                "local.program",
                "settings.app",
                Control::Choice(
                    entries
                        .iter()
                        .map(|p| (p.id.clone(), p.name.clone()))
                        .collect(),
                ),
            );
            choice.hint = Some(selected.id.clone());
            rows.push(choice);
            let visible = format!("manage.visible.{}", selected.id);
            self.values
                .insert(visible.clone(), (!selected.hidden).to_string());
            rows.push(make(&visible, "settings.app_show", toggle()));
            if let Some((prefers, on)) = selected.gpu {
                let key = format!("manage.gpu.{}.{}", u8::from(prefers), selected.id);
                self.values.insert(key.clone(), on.to_string());
                rows.push(make(&key, "settings.app_gpu", toggle()));
            }
        } else {
            rows.push(make("local.empty", "settings.no_matches", Control::None));
        }
        groups.push(Group {
            title: Some(tr("settings.app")),
            rows,
        });
    }
}
