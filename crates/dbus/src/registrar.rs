//! Регистратор меню (`com.canonical.AppMenu.Registrar`): программы
//! сообщают, где меню их окна (`RegisterWindow`), а строка меню спрашивает
//! (`GetMenuForWindow`). Пока регистратор есть на шине, модуль
//! appmenu-gtk-module считает, что глобальное меню показывают, и прячет
//! строки меню внутри окон; не стало регистратора (служба остановилась) —
//! программы сами возвращают меню в окна.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zbus::blocking::{Connection, MessageIterator};
use zbus::message::{Header, Type as MessageType};
use zbus::zvariant::{ObjectPath, OwnedObjectPath};
use zbus::{MatchRule, interface};

pub const NAME: &str = "com.canonical.AppMenu.Registrar";
pub const PATH: &str = "/com/canonical/AppMenu/Registrar";

/// Окно X11 → имя программы на шине и путь её меню (DBusMenu).
pub type Windows = Arc<Mutex<HashMap<u32, (String, String)>>>;

pub struct Registrar {
    pub windows: Windows,
}

/// Forget the windows of the program `bus` (its unique name on the bus):
/// it has left. Programs that end without `UnregisterWindow` — most do —
/// left their windows here for ever, and X11 gives the same window number
/// to a later window, which then showed the dead program's menu path.
/// How many windows were forgotten.
pub fn forget_program(windows: &Windows, bus: &str) -> usize {
    let mut windows = windows.lock().unwrap_or_else(|p| p.into_inner());
    let before = windows.len();
    windows.retain(|_, (owner, _)| owner != bus);
    before - windows.len()
}

/// Watch programs leaving the bus and forget their windows. On its own
/// thread, with a subscription to that one signal only.
pub fn watch_leavers(conn: &Connection, windows: Windows) {
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")
        .and_then(|b| b.interface("org.freedesktop.DBus"))
        .and_then(|b| b.member("NameOwnerChanged"))
        .map(|b| b.build());
    let signals = match rule.and_then(|rule| MessageIterator::for_match_rule(rule, conn, Some(256)))
    {
        Ok(signals) => signals,
        Err(e) => {
            eprintln!("Регистратор меню: не слежу за уходом программ с шины: {e}");
            return;
        }
    };
    std::thread::spawn(move || {
        for msg in signals.flatten() {
            let Ok((name, _old, new)) = msg.body().deserialize::<(String, String, String)>() else {
                continue;
            };
            if new.is_empty() {
                forget_program(&windows, &name);
            }
        }
    });
}

#[interface(name = "com.canonical.AppMenu.Registrar")]
impl Registrar {
    fn register_window(
        &self,
        window_id: u32,
        menu_object_path: ObjectPath<'_>,
        #[zbus(header)] header: Header<'_>,
    ) {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        self.windows
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(window_id, (sender, menu_object_path.to_string()));
    }

    /// Only the program that registered the window's menu may take it
    /// away; any other client on the bus could otherwise blank the menu
    /// of every window.
    fn unregister_window(&self, window_id: u32, #[zbus(header)] header: Header<'_>) {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let mut windows = self.windows.lock().unwrap_or_else(|p| p.into_inner());
        if windows
            .get(&window_id)
            .is_some_and(|(bus, _)| *bus == sender)
        {
            windows.remove(&window_id);
        }
    }

    fn get_menu_for_window(&self, window_id: u32) -> (String, OwnedObjectPath) {
        let windows = self.windows.lock().unwrap_or_else(|p| p.into_inner());
        let (bus, path) = windows
            .get(&window_id)
            .cloned()
            .unwrap_or_else(|| (String::new(), "/".into()));
        let path = OwnedObjectPath::try_from(path)
            .unwrap_or_else(|_| OwnedObjectPath::try_from("/").expect("корень — правильный путь"));
        (bus, path)
    }

    fn get_menus(&self) -> Vec<(u32, String, OwnedObjectPath)> {
        let windows = self.windows.lock().unwrap_or_else(|p| p.into_inner());
        windows
            .iter()
            .filter_map(|(w, (bus, path))| {
                Some((
                    *w,
                    bus.clone(),
                    OwnedObjectPath::try_from(path.as_str()).ok()?,
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_left_takes_its_windows_along() {
        let windows: Windows = Default::default();
        {
            let mut map = windows.lock().unwrap();
            map.insert(1, (":1.10".into(), "/menu/1".into()));
            map.insert(2, (":1.10".into(), "/menu/2".into()));
            map.insert(3, (":1.11".into(), "/menu/3".into()));
        }
        assert_eq!(forget_program(&windows, ":1.10"), 2);
        assert_eq!(forget_program(&windows, ":1.10"), 0);
        let map = windows.lock().unwrap();
        assert_eq!(map.len(), 1);
        assert_eq!(map.get(&3).map(|(bus, _)| bus.as_str()), Some(":1.11"));
    }
}
