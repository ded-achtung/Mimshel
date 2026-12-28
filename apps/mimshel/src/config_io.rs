//! Serialize daemon edits and reloads off the event thread. Only the most
//! recent reply may replace the state optimistically shown by the panels.
use crate::ui::Msg;
use mimshel_core::config::{self, Config};
use mimshel_setup::config_store::Store;
use std::cell::Cell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};

pub enum Change {
    Reload,
    Pinned(Vec<String>),
    Gpu(String, bool),
    Hidden(String, bool),
}

impl Change {
    fn apply(self, store: &Store) -> io::Result<()> {
        if matches!(self, Self::Reload) {
            return Ok(());
        }
        store.edit(|text| {
            let update = match self {
                Self::Reload => unreachable!(),
                Self::Pinned(list) => config::set_dock_apps(text, &list),
                Self::Gpu(app, prefers) => {
                    let (yes, no) = Config::from_toml(text).toggled_dgpu(&app, prefers);
                    config::set_dgpu_apps(text, &yes, &no)
                }
                Self::Hidden(id, hide) => {
                    let mut hidden = Config::from_toml(text).menubar_hidden;
                    hidden.retain(|item| item != &id);
                    if hide {
                        hidden.push(id);
                    }
                    config::set_menubar_hidden(text, &hidden)
                }
            };
            update.ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "Ошибка в файле настроек")
            })
        })
    }
}

#[derive(Clone)]
pub struct Queue {
    request: Sender<(u64, Change)>,
    latest: Rc<Cell<u64>>,
}

impl Queue {
    pub fn new(store: Option<Store>, events: Sender<Msg>) -> Self {
        let (request, rx) = mpsc::channel::<(u64, Change)>();
        std::thread::spawn(move || {
            while let Ok((id, change)) = rx.recv() {
                let Some(store) = &store else {
                    if !matches!(change, Change::Reload) {
                        crate::desktop_files::error("Не найдена папка настроек");
                    }
                    let _ = events.send(Msg::ConfigLoaded(id, Box::default()));
                    continue;
                };
                if let Err(e) = change.apply(store) {
                    let text = format!(
                        "Не удалось сохранить настройки в {}: {e}",
                        store.path.display()
                    );
                    eprintln!("{text}");
                    crate::desktop_files::error(&text);
                }
                if events
                    .send(Msg::ConfigLoaded(id, Box::new(store.load())))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            request,
            latest: Rc::new(Cell::new(0)),
        }
    }

    pub fn submit(&self, change: Change) {
        let id = self.latest.get() + 1;
        if self.request.send((id, change)).is_ok() {
            self.latest.set(id);
        } else {
            crate::desktop_files::error("Поток сохранения настроек завершился");
        }
    }

    pub fn current(&self, id: u64) -> bool {
        self.latest.get() == id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn queued_edits_wait_off_thread_and_change_only_their_own_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let lock = std::fs::File::create(path.with_extension("toml.lock")).unwrap();
        lock.lock().unwrap();
        let (tx, rx) = mpsc::channel();
        let queue = Queue::new(
            Some(Store {
                path: path.clone(),
                good: None,
            }),
            tx,
        );
        queue.submit(Change::Pinned(vec!["first".into()]));
        queue.submit(Change::Hidden("clock".into(), true));
        queue.submit(Change::Gpu("test".into(), false));
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        std::fs::write(&path, "[look]\nmotion = false\n").unwrap();
        drop(lock);
        for id in 1..=3 {
            let Msg::ConfigLoaded(sent, config) = rx.recv_timeout(Duration::from_secs(5)).unwrap()
            else {
                panic!()
            };
            assert_eq!(sent, id);
            assert_eq!(queue.current(id), id == 3);
            if id == 3 {
                assert!(!config.motion);
                assert_eq!(config.dock_apps, ["first"]);
                assert!(config.menubar_hidden.contains(&"clock".into()));
                assert!(config.dgpu_apps.contains(&"test".into()));
            }
        }
        std::fs::write(&path, "[invalid").unwrap();
        let store = Store {
            path: path.clone(),
            good: None,
        };
        assert!(Change::Pinned(vec![]).apply(&store).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "[invalid");
    }
}
