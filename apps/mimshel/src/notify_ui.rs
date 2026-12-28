//! Уведомления на экране: служба `org.freedesktop.Notifications` (вместо
//! xfce4-notifyd), баннеры справа сверху под строкой меню, щелчки и время
//! исчезновения; центр уведомлений (щелчок по колокольчику) — история.

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use mimshel_apps::App;
use mimshel_core::config::dock_entry_matches;
use mimshel_dbus::notify::{self, NotifyEvent, NotifyServer};
use mimshel_icons::Icons;
use mimshel_notify::{Banner, Banners, Center, CenterHit, CloseReason, Hit, Notification, WIDTH};
use mimshel_text::Fonts;
use tiny_skia::{IntSize, Pixmap};

use crate::platform::{Display, Event, Key, Popup, Result};
use crate::ui::Msg;

/// Сколько уведомлений помнить в истории.
const HISTORY: usize = 50;
/// Отступ баннеров от правого края и от строки меню.
const MARGIN: u32 = 10;
/// Столько снизу оставить под док, открывая центр уведомлений.
const DOCK_ROOM: u32 = 90;

pub struct NotifyUi {
    server: NotifyServer,
    banners: Banners,
    popup: Popup,
    shown: bool,
    appeared: Option<Instant>,
    next_frame: Option<Instant>,
    dirty: bool,
    /// Прошедшие уведомления (с иконками и временем прихода), новые — первыми.
    history: Vec<Banner>,
    /// Центр уведомлений и его окно.
    center: Option<Center>,
    center_popup: Popup,
    /// Перерисовать центр; `center_stale` — история поменялась, собрать заново.
    center_dirty: bool,
    center_stale: bool,
    apps: Vec<App>,
    dnd: bool,
    top: u32,
    language: mimshel_core::i18n::Language,
    pointer: Option<(f32, f32)>,
}

impl NotifyUi {
    pub fn new(
        d: &Display,
        apps: Vec<App>,
        top: u32,
        dnd: bool,
        tx: Sender<Msg>,
    ) -> Result<NotifyUi> {
        let events = tx;
        let server = notify::start(move |e| {
            let _ = events.send(Msg::Notify(e));
        })?;
        Ok(NotifyUi {
            server,
            banners: Banners::default(),
            popup: d.create_popup("notifications")?,
            shown: false,
            appeared: None,
            next_frame: None,
            dirty: false,
            history: Vec::new(),
            center: None,
            center_popup: d.create_popup("notification-center")?,
            center_dirty: false,
            center_stale: false,
            apps,
            dnd,
            top,
            language: mimshel_core::i18n::Language::Auto,
            pointer: None,
        })
    }

    pub fn set_language(&mut self, lang: mimshel_core::i18n::Language) {
        self.language = lang;
        self.banners.language = lang;
        self.dirty = true;
        self.center_dirty = true;
        if let Some(center) = &mut self.center {
            center.language = lang;
            center.list.language = lang;
        }
    }

    pub fn set_apps(&mut self, apps: Vec<App>) {
        self.apps = apps;
    }

    /// «Не беспокоить»: новые уведомления — сразу в историю, без баннеров.
    pub fn set_dnd(&mut self, on: bool) {
        self.dnd = on;
    }

    pub fn center_open(&self) -> bool {
        self.center.is_some()
    }

    pub fn wants(&self, ev: &Event) -> bool {
        match *ev {
            Event::Button { window, .. }
            | Event::Motion { window, .. }
            | Event::Enter { window, .. }
            | Event::Leave { window }
            | Event::Expose { window } => {
                window == self.popup.id() || window == self.center_popup.id()
            }
            Event::Key(_) => self.center.is_some(),
            _ => false,
        }
    }

    /// Xfce присылает уровень экрана как обычное уведомление. Когда его
    /// показывает индикатор оболочки, второй баннер и запись в истории не нужны.
    pub fn take_brightness(&self, event: &NotifyEvent) -> Option<u32> {
        let NotifyEvent::Show(n) = event else {
            return None;
        };
        if n.app_name != "xfce4-power-manager"
            || !matches!(
                n.app_icon.as_str(),
                "display-brightness" | "display-brightness-symbolic"
            )
        {
            return None;
        }
        let percent = n.gauge?;
        self.server.closed(n.id, CloseReason::Expired);
        Some(percent)
    }

    pub fn notify_event(&mut self, icons: &mut Icons, e: NotifyEvent) {
        match e {
            NotifyEvent::Show(mut n) => {
                let icon = self.icon(&n, icons);
                // Only the converted icon is used for painting and history.
                n.image = None;
                // Replacements supersede both the live and archived copy, even
                // when the new version is transient or is silenced.
                self.history.retain(|b| b.n.id != n.id);
                if self.dnd && n.urgency < 2 {
                    self.dirty |= self.banners.remove(n.id).is_some();
                    self.remember(Banner {
                        n,
                        icon,
                        shown_at: Instant::now(),
                    });
                    self.refresh_center();
                    return;
                }
                for gone in self.banners.show(n, icon, Instant::now()) {
                    self.remember(gone);
                }
                self.dirty = true;
            }
            NotifyEvent::Close(id) => {
                if let Some(b) = self.banners.remove(id) {
                    self.remember(b);
                    self.dirty = true;
                }
                self.server.closed(id, CloseReason::Closed);
            }
        }
        self.refresh_center();
    }

    pub fn event(&mut self, d: &Display, fonts: &mut Fonts, ev: Event) -> Result<()> {
        let center = self.center_popup.id();
        match ev {
            // Центр уведомлений.
            Event::Motion { window, x, y } | Event::Enter { window, x, y } if window == center => {
                if let Some(c) = &mut self.center
                    && c.motion(fonts, f32::from(x), f32::from(y))
                {
                    self.center_dirty = true;
                }
            }
            Event::Button { window, x, y, .. } if window == center => {
                let hit = match &self.center {
                    Some(c) => c.hit(fonts, f32::from(x), f32::from(y)),
                    None => return Ok(()),
                };
                let (w, h) = self.center.as_ref().map_or((0, 0), |c| c.size(fonts));
                let inside = x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h;
                match hit {
                    Some(CenterHit::Clear) => self.history.clear(),
                    Some(CenterHit::Remove(id)) => self.history.retain(|b| b.n.id != id),
                    Some(CenterHit::Action(id, key)) => {
                        self.server.action(id, &key);
                        self.history.retain(|b| b.n.id != id);
                    }
                    None if inside => return Ok(()),
                    // Щелчок мимо — закрыть, как на Mac.
                    None => return self.close_center(d),
                }
                self.center_stale = true;
            }
            Event::Key(k) => {
                if k.key == Key::Escape {
                    self.close_center(d)?;
                }
            }
            Event::Expose { window } if window == center => self.center_dirty = true,
            Event::Leave { window } if window == center => {}
            // Баннеры.
            Event::Motion { x, y, .. } | Event::Enter { x, y, .. } => {
                let point = (f32::from(x), f32::from(y));
                self.pointer = Some(point);
                if self.banners.motion(fonts, point.0, point.1) {
                    self.dirty = true;
                }
            }
            Event::Leave { .. } => {
                self.pointer = None;
                if self.banners.leave() {
                    self.dirty = true;
                }
            }
            Event::Button { x, y, button, .. } => {
                let Some(hit) = self.banners.hit(fonts, f32::from(x), f32::from(y)) else {
                    return Ok(());
                };
                let id = match hit {
                    // Правая кнопка — просто убрать, как на Mac.
                    Hit::Body(id) | Hit::Action(id, _) | Hit::Close(id) if button == 3 => id,
                    Hit::Body(id) => {
                        if let Some(b) = self.banners.items.iter().find(|b| b.n.id == id)
                            && b.n.actions.iter().any(|(k, _)| k == "default")
                        {
                            self.server.action(id, "default");
                        }
                        id
                    }
                    Hit::Action(id, key) => {
                        self.server.action(id, &key);
                        id
                    }
                    Hit::Close(id) => id,
                };
                if let Some(b) = self.banners.remove(id) {
                    self.remember(b);
                }
                self.server.closed(id, CloseReason::Dismissed);
                self.dirty = true;
                self.refresh_center();
            }
            Event::Expose { .. } => self.dirty = true,
            _ => {}
        }
        Ok(())
    }

    pub fn deadline(&self) -> Option<Instant> {
        // The main loop re-evaluates this after every show, close and input.
        self.next_frame
            .into_iter()
            .chain(self.banners.next_expiry())
            .min()
    }

    /// Animate only while the first banner enters or the last one expires.
    /// The main event loop owns the deadline. No animation thread or idle timer.
    fn opacity(&mut self, now: Instant) -> f32 {
        self.next_frame = None;
        let fade = Duration::from_millis(120);
        if !mimshel_core::theme::current().motion || self.banners.hover.is_some() {
            return 1.0;
        }
        let mut opacity = 1.0_f32;
        if let Some(start) = self.appeared {
            let age = now.saturating_duration_since(start);
            if age < fade {
                opacity = 0.25 + 0.75 * (age.as_secs_f32() / fade.as_secs_f32());
            }
        }
        if self.banners.items.len() == 1
            && let Some(expire) = self.banners.next_expiry()
        {
            let left = expire.saturating_duration_since(now);
            if left <= fade {
                opacity = opacity.min((left.as_secs_f32() / fade.as_secs_f32()).max(0.12))
            } else {
                self.next_frame = expire.checked_sub(fade)
            }
        }
        if opacity < 1.0 {
            self.next_frame = Some(now + Duration::from_millis(16))
        }
        opacity
    }

    /// Время вышло — убрать баннеры.
    pub fn tick(&mut self) {
        let now = Instant::now();
        let gone = self.banners.expire(now);
        if gone.is_empty() {
            return;
        }
        for b in gone {
            self.server.closed(b.n.id, CloseReason::Expired);
            self.remember(b);
        }
        self.dirty = true;
        self.refresh_center();
    }

    fn remember(&mut self, b: Banner) {
        if b.n.transient {
            return;
        }
        self.history.retain(|h| h.n.id != b.n.id);
        self.history.push(b);
        // По времени прихода, а не ухода с экрана: новые — первыми.
        self.history
            .sort_by(|a, b| b.shown_at.cmp(&a.shown_at).then(b.n.id.cmp(&a.n.id)));
        self.history.truncate(HISTORY);
    }

    /// Окно уведомлений (баннеры или центр).
    pub fn owns(&self, window: u32) -> bool {
        window == self.popup.id() || window == self.center_popup.id()
    }

    /// Top-right corner for banners and the centre: on the primary
    /// monitor, under the menu bar.
    fn corner(&self, d: &Display) -> (i16, i16) {
        let (ax, ay, aw, _) = d.primary_area();
        (
            (ax + aw as i32 - WIDTH as i32 - MARGIN as i32) as i16,
            (ay + (self.top + MARGIN) as i32) as i16,
        )
    }

    /// Открыть центр уведомлений или закрыть, если открыт.
    pub fn toggle_center(&mut self, d: &Display, fonts: &mut Fonts) -> Result<()> {
        if self.center.is_some() {
            return self.close_center(d);
        }
        self.rebuild_center(fonts, d);
        let Some(c) = &self.center else {
            return Ok(());
        };
        let (w, h) = c.size(fonts);
        let (x, y) = self.corner(d);
        self.center_popup.show(d, x, y, w as u16, h as u16)?;
        self.center_dirty = true;
        Ok(())
    }

    /// Закрыть центр уведомлений (если открыт).
    pub fn close_center(&mut self, d: &Display) -> Result<()> {
        if self.center.take().is_some() {
            self.center_popup.hide(d)?;
        }
        Ok(())
    }

    /// История поменялась — открытый центр собрать заново (при выводе:
    /// для раскладки нужны шрифты).
    fn refresh_center(&mut self) {
        if self.center.is_some() {
            self.center_stale = true;
        }
    }

    /// Собрать центр заново по истории (размер окна — по содержимому).
    fn rebuild_center(&mut self, fonts: &mut Fonts, d: &Display) {
        let (_, _, _, area_h) = d.primary_area();
        let max_h = area_h.saturating_sub(self.top + 2 * MARGIN + DOCK_ROOM) as f32;
        let mut center = Center::new(fonts, self.history.iter().cloned(), max_h);
        // Both: the list inside draws the «5 min ago» labels, and it kept
        // its Russian default whatever the interface language was.
        center.language = self.language;
        center.list.language = self.language;
        self.center = Some(center);
        self.center_dirty = true;
    }

    /// Картинка уведомления, иначе иконка: присланная, ярлыка программы,
    /// программы с таким названием; иначе — «информация».
    fn icon(&self, n: &Notification, icons: &mut Icons) -> Option<Pixmap> {
        if let Some(img) = &n.image {
            let mut rgba = Vec::with_capacity(img.rgba.len());
            for px in img.rgba.as_chunks::<4>().0 {
                let [r, g, b, a] = *px;
                let m = |c: u8| (u16::from(c) * u16::from(a) / 255) as u8;
                rgba.extend_from_slice(&[m(r), m(g), m(b), a]);
            }
            if let Some(pm) =
                IntSize::from_wh(img.width, img.height).and_then(|s| Pixmap::from_vec(rgba, s))
            {
                return Some(pm);
            }
        }
        let by_app = |pred: &dyn Fn(&App) -> bool| {
            self.apps
                .iter()
                .find(|a| pred(a))
                .and_then(|a| a.icon.clone())
        };
        let candidates = [
            Some(n.app_icon.trim_start_matches("file://").to_string()).filter(|s| !s.is_empty()),
            n.desktop_entry
                .as_ref()
                .and_then(|e| by_app(&|a: &App| dock_entry_matches(e, &a.id))),
            by_app(&|a: &App| {
                a.name.eq_ignore_ascii_case(&n.app_name)
                    || a.name_untranslated.eq_ignore_ascii_case(&n.app_name)
            }),
            Some("dialog-information".to_string()),
        ];
        candidates
            .into_iter()
            .flatten()
            .find_map(|name| icons.get(&name, 64).cloned())
    }

    /// Показать, сдвинуть или спрятать окна баннеров и центра.
    pub fn flush(&mut self, d: &Display, fonts: &mut Fonts) -> Result<()> {
        // A busy event channel may deliver input instead of a timeout.
        if self
            .banners
            .next_expiry()
            .is_some_and(|at| at <= Instant::now())
        {
            self.tick();
        }
        if self.center_stale && self.center.is_some() {
            // Карточек стало меньше или больше — собрать заново, подогнать окно.
            self.center_stale = false;
            self.rebuild_center(fonts, d);
            if let Some(c) = &self.center {
                let (w, h) = c.size(fonts);
                let (x, y) = self.corner(d);
                self.center_popup
                    .set_geometry(d, x, y, w as u16, h as u16)?;
            }
        }
        if self.center_dirty {
            self.center_dirty = false;
            if let Some(c) = &self.center {
                self.center_popup.present(d, &c.render(fonts))?;
            }
        }
        let now = Instant::now();
        if !self.dirty && self.next_frame.is_none_or(|at| at > now) {
            return Ok(());
        }
        let reposition = std::mem::take(&mut self.dirty);
        if self.banners.items.is_empty() {
            self.next_frame = None;
            self.appeared = None;
            self.pointer = None;
            self.banners.leave();
            if self.shown {
                self.popup.hide_passive(d)?;
                self.shown = false;
            }
            return Ok(());
        }
        if reposition && let Some((x, y)) = self.pointer {
            self.banners.motion(fonts, x, y);
        }
        let (w, h) = self.banners.size(fonts);
        let (x, y) = self.corner(d);
        if !self.shown {
            self.appeared = Some(now);
        }
        if reposition || !self.shown {
            self.popup.show_passive(d, x, y, w as u16, h as u16)?;
        }
        self.shown = true;
        let opacity = self.opacity(now);
        let mut frame = self.banners.render(fonts);
        if opacity < 1.0 {
            let alpha = (opacity * 255.0) as u16;
            for byte in frame.pixmap_mut().data_mut() {
                *byte = ((u16::from(*byte) * alpha + 127) / 255) as u8;
            }
        }
        self.popup.present(d, &frame)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn show(id: u32, title: &str, ms: i32) -> NotifyEvent {
        NotifyEvent::Show(Notification {
            id,
            app_name: "App".into(),
            app_icon: String::new(),
            summary: title.into(),
            body: "Body".into(),
            actions: vec![],
            image: None,
            desktop_entry: None,
            urgency: 1,
            expire_timeout: ms,
            transient: false,
            gauge: None,
        })
    }

    #[test]
    #[ignore = "requires a private Xvfb display and dbus-run-session"]
    fn idle_banners() {
        let home = std::env::var("MIMSHEL_TEST_HOME").unwrap();
        assert_eq!(std::env::var("HOME").unwrap(), home);
        assert!(
            std::env::var("DBUS_SESSION_BUS_ADDRESS")
                .unwrap()
                .contains("/tmp/")
        );
        let d = Display::connect().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut u = NotifyUi::new(&d, vec![], 0, false, tx).unwrap();
        let mut icons = Icons::new("hicolor");
        let mut fonts = Fonts::new("DejaVu Sans");
        // Exactly the notification part of the idle event loop. There are no dock or desktop frames here.
        for replace in [false, true] {
            u.notify_event(&mut icons, show(1, "A", 300));
            u.notify_event(&mut icons, show(2, "B", 680));
            if replace {
                u.notify_event(&mut icons, show(1, "A2", 830));
            }
            let end = Instant::now() + Duration::from_millis(1050);
            loop {
                u.flush(&d, &mut fonts).unwrap();
                let now = Instant::now();
                if now >= end {
                    break;
                }
                let until = u.deadline().unwrap_or(end).min(end);
                match rx.recv_timeout(until.saturating_duration_since(now)) {
                    Ok(Msg::Tick) => u.tick(),
                    Ok(_) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if until < end => u.tick(),
                    Err(_) => break,
                }
            }
            assert!(
                u.banners.items.is_empty(),
                "expired banners left without a wakeup"
            );
            assert!(u.deadline().is_none());
        }
        u.notify_event(&mut icons, show(7, "old", 0));
        u.set_dnd(true);
        u.notify_event(&mut icons, show(7, "updated", 0));
        assert!(u.banners.items.is_empty());
        u.notify_event(&mut icons, NotifyEvent::Close(7));
        assert_eq!(
            u.history
                .iter()
                .filter(|b| b.n.id == 7)
                .map(|b| b.n.summary.as_str())
                .collect::<Vec<_>>(),
            ["updated"]
        );
        let NotifyEvent::Show(mut n) = show(7, "temporary", 0) else {
            unreachable!()
        };
        n.transient = true;
        u.notify_event(&mut icons, NotifyEvent::Show(n.clone()));
        assert!(u.history.iter().all(|b| b.n.id != 7));
        n.urgency = 2;
        u.notify_event(&mut icons, NotifyEvent::Show(n));
        assert_eq!(u.banners.items.len(), 1);
        assert!(u.deadline().is_none());
    }
}
