//! The same media library is reachable from Settings and from the desktop.
use super::*;
use mimshel_core::wallpaper::{label, live, video};
use mimshel_widgets::wallpapers::{Card, preview};

impl SettingsView {
    pub(super) fn show_video_options(&self) -> bool {
        self.video_options
            .unwrap_or_else(|| live(self.value("look.wallpaper")))
    }

    // Update only the status text. Rebuilding the page would close an open menu.
    pub fn set_decoder(&mut self, decoder: String) -> Action {
        if self.value("session.decoder") == decoder {
            return Action::Nothing;
        }
        self.values.insert("session.decoder".into(), decoder);
        self.page_drawn = None;
        Action::Redraw
    }

    pub(super) fn draw_wallpapers(
        &mut self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        list: &[(String, String)],
        playback: &[Row],
        mut y: f32,
        w: f32,
    ) -> (f32, Option<(usize, f32, f32, f32)>) {
        let lang = self.lang;
        let width = w - 2. * PAD;
        let right = w - PAD;
        let current = self.value("look.wallpaper").to_owned();
        let play = self.value("look.wallpaper_play") != "false";
        let battery = self.value("session.battery") == "true";
        let rate = mimshel_core::wallpaper::rate(
            self.value("look.wallpaper_fps").parse().unwrap_or_default(),
            self.value("look.wallpaper_smooth") == "true",
            battery,
        );
        let resolution = self.value("look.wallpaper_resolution");
        let title = style(14., theme().text(), 600);
        let external = self.value("look.wallpaper_external") == "true"
            && self.value("session.external") == "true";
        let status = if external {
            t(lang, "wallpaper.external_active").to_owned()
        } else if !live(&current) {
            t(lang, "wallpaper.static").to_owned()
        } else if !play || battery && self.value("look.wallpaper_battery") == "true" {
            t(lang, "wallpaper.paused").to_owned()
        } else {
            let fps = t(lang, "wallpaper.frames").replace("{n}", &rate.to_string());
            if video(&current) {
                let size = match resolution {
                    "screen" => t(lang, "wallpaper.screen"),
                    "auto" | "" => t(lang, "wallpaper.auto"),
                    _ => resolution,
                };
                let active = match self.value("session.decoder") {
                    "vaapi" => "VA-API",
                    "vaapi-gl" => "VA-API · OpenGL",
                    "nvdec" => "NVDEC",
                    "cpu" => t(lang, "wallpaper.cpu"),
                    _ => "",
                };
                if active.is_empty() {
                    format!("{size} · {fps}")
                } else {
                    format!("{size} · {fps} · {active}")
                }
            } else {
                fps
            }
        };
        let name = label(lang, &current);
        fill(pm, (PAD, y, width, 84.), appearance::card(), 13.);
        preview(
            pm,
            (PAD + 10., y + 10., 100., 64.),
            self.thumbs.get(&current),
        );
        let mut end = right - 10.;
        if live(&current) && !external {
            let text = t(
                lang,
                if play {
                    "wallpaper.pause"
                } else {
                    "wallpaper.play"
                },
            );
            let bw = (self.texts.measure(fonts, text, &text_style()) + 24.).max(78.);
            end -= bw;
            self.button(
                pm,
                fonts,
                (end, y + 26., bw, 32.),
                text,
                Hit::WallOption("look.wallpaper_play"),
                false,
            );
        }
        let x = PAD + 124.;
        fonts.draw(pm, &name, &title, x, y + 21., Some(end - x - 7.));
        fonts.draw(pm, &status, &small_style(), x, y + 45., Some(end - x - 7.));
        y += 94.;
        let unavailable = if self.value("parts.desktop") == "xfce" {
            Some("wallpaper.desktop_needed")
        } else if video(&current) && self.value("session.video") == "false" {
            Some("wallpaper.still_only")
        } else {
            None
        };
        if let Some(key) = unavailable {
            let mut room = width;
            if key == "wallpaper.desktop_needed" {
                let label = t(lang, "settings.parts");
                let bw = self.texts.measure(fonts, label, &text_style()) + 24.;
                room -= bw + 8.;
                self.button(
                    pm,
                    fonts,
                    (right - bw, y, bw, 26.),
                    label,
                    Hit::DesktopSettings,
                    false,
                );
            }
            let lines = self.texts.wrap(fonts, t(lang, key), &small_style(), room);
            for (i, line) in lines.iter().enumerate() {
                fonts.draw(
                    pm,
                    line,
                    &small_style(),
                    PAD,
                    y + 16. * i as f32,
                    Some(room),
                );
            }
            y += (lines.len() as f32 * 16.).max(26.) + 8.;
        }
        let bw = (width - 16.) / 3.;
        for (i, (key, hit)) in [
            ("wallpaper.picture", Hit::Pick),
            ("wallpaper.movie", Hit::PickVideo),
            ("wallpaper.catalog", Hit::Catalog),
        ]
        .into_iter()
        .enumerate()
        {
            self.button(
                pm,
                fonts,
                (PAD + (bw + 8.) * i as f32, y, bw, 30.),
                t(lang, key),
                hit,
                false,
            );
        }
        y += 40.;
        let expanded = self.show_video_options();
        let title_options = format!(
            "{}  {}",
            if expanded { "▾" } else { "▸" },
            t(lang, "settings.video_options")
        );
        self.button(
            pm,
            fonts,
            (PAD, y, width, 28.),
            &title_options,
            Hit::VideoOptions,
            false,
        );
        y += 36.;
        let mut popup = None;
        if expanded {
            let row_height = theme().density(48., 40.);
            fill(
                pm,
                (PAD, y, width, row_height * playback.len() as f32),
                appearance::card(),
                12.,
            );
            for (index, row) in playback.iter().enumerate() {
                if index > 0 {
                    fill(pm, (PAD + 14., y, width - 28., 1.), theme().line(), 0.);
                }
                if self.focus == Some(index) {
                    outline(pm, (PAD, y, width, row_height), theme().accent, 8., 1.5);
                }
                if let Some(pos) = self.draw_row(pm, fonts, row, index, y, w) {
                    popup = Some(pos);
                }
                y += row_height;
            }
            y += 12.;
        }
        for (is_live, key) in [(false, "wallpaper.stills"), (true, "wallpaper.live")] {
            fonts.draw(pm, t(lang, key), &title, PAD, y + 4., Some(width));
            y += 32.;
            let items: Vec<_> = list
                .iter()
                .enumerate()
                .filter(|(_, pair)| live(&pair.0) == is_live)
                .collect();
            let gap = 14.;
            let tw = (width + gap) / items.len().max(1) as f32 - gap;
            let th = (tw * 0.585).clamp(62., 106.);
            for (col, (i, (value, label))) in items.into_iter().enumerate() {
                let x = PAD + (tw + gap) * col as f32;
                let hit = Hit::Wallpaper(i);
                Card {
                    label,
                    thumbnail: self.thumbs.get(value),
                    live: is_live,
                    selected: !external && *value == current,
                    hover: self.hover == Some(hit),
                }
                .draw(pm, fonts, (x, y, tw, th));
                self.hits.push(((SIDEBAR_W + x, y, tw, th + 25.), hit));
            }
            y += th + 34.;
        }
        if !expanded {
            return (y + PAD, popup);
        }
        fonts.draw(
            pm,
            t(lang, "wallpaper.motion"),
            &title,
            PAD,
            y + 4.,
            Some(width),
        );
        y += 30.;
        let rows = [
            ("look.pause_video", "wallpaper.cover", None),
            ("look.wallpaper_battery", "wallpaper.battery", None),
            ("look.wallpaper_lock", "wallpaper.lock", None),
            (
                "look.wallpaper_external",
                "wallpaper.external",
                Some("wallpaper.external_hint"),
            ),
        ];
        let row_height = |hint: Option<&str>| if hint.is_some() { 62. } else { 46. };
        let height = rows.iter().map(|(_, _, hint)| row_height(*hint)).sum();
        fill(pm, (PAD, y, width, height), appearance::card(), 13.);
        for (i, (key, text, hint)) in rows.into_iter().enumerate() {
            let h = row_height(hint);
            let hit = Hit::WallOption(key);
            if i > 0 {
                fill(pm, (PAD + 14., y, width - 28., 1.), theme().line(), 0.);
            }
            if self.hover == Some(hit) {
                fill(
                    pm,
                    (PAD + 3., y + 3., width - 6., h - 6.),
                    theme().hover(),
                    9.,
                );
            }
            let on = self.value(key) == "true";
            let max = width - SWITCH_W - 42.;
            fonts.draw(
                pm,
                t(lang, text),
                &text_style(),
                PAD + 14.,
                y + if hint.is_some() { 10. } else { 14. },
                Some(max),
            );
            if let Some(key) = hint {
                fonts.draw(
                    pm,
                    t(lang, key),
                    &small_style(),
                    PAD + 14.,
                    y + 33.,
                    Some(max),
                );
            }
            let sx = right - SWITCH_W - 14.;
            let sy = y + h * 0.5;
            fill(
                pm,
                (sx, sy - SWITCH_H * 0.5, SWITCH_W, SWITCH_H),
                if on { theme().accent } else { theme().off() },
                11.,
            );
            if let Some(knob) = circle(sx + if on { 27. } else { 11. }, sy, 9.) {
                pm.fill_path(
                    &knob,
                    &paint(KNOB),
                    tiny_skia::FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            self.hits.push(((SIDEBAR_W + PAD, y, width, h), hit));
            y += h;
        }
        y += 10.;
        for line in self
            .texts
            .wrap(fonts, t(lang, "wallpaper.cache"), &small_style(), width)
        {
            fonts.draw(pm, &line, &small_style(), PAD, y, Some(width));
            y += 17.;
        }
        (y + PAD, popup)
    }
}
