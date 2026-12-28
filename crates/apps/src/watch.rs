//! Слежение за папками с ярлыками: ядро Linux (inotify) само сообщает, когда
//! ярлык появился, изменился или пропал — например, после установки программы
//! через pacman. Тогда список программ пора перечитать.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};

use crate::Settings;

/// Сколько ждать тишины после последнего события: pacman ставит программу
/// пачкой файлов, и перечитывать список после каждого незачем.
const QUIET: Duration = Duration::from_millis(300);
const TICK: Duration = Duration::from_millis(50);

/// Что именно наблюдаем по данному номеру.
enum Watched {
    /// Папка с ярлыками (или вложенная в неё).
    Apps,
    /// Родитель ещё не созданной папки с ярлыками: важно только появление
    /// папки с этим именем (например, `applications` в `~/.local/share`).
    ParentOf(Vec<OsString>),
}

pub struct Watcher {
    inotify: Inotify,
    roots: Vec<PathBuf>,
    watches: HashMap<WatchDescriptor, Watched>,
    buffer: Vec<u8>,
}

impl Watcher {
    /// Начинает следить за всеми папками из настроек.
    pub fn new(settings: &Settings) -> io::Result<Watcher> {
        let mut w = Watcher {
            inotify: Inotify::init()?,
            roots: settings.dirs.clone(),
            watches: HashMap::new(),
            buffer: vec![0; 4096],
        };
        w.rewatch();
        Ok(w)
    }

    /// Wait for launcher changes. Coalesce short bursts, but publish updates
    /// during long installations too.
    pub fn wait(&mut self) -> io::Result<()> {
        while !self.read(true)? {}
        let start = Instant::now();
        let mut quiet = Duration::ZERO;
        while quiet < QUIET && start.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(TICK);
            if self.read(false)? {
                quiet = Duration::ZERO;
            } else {
                quiet += TICK;
            }
        }
        // Могли появиться новые папки — следим и за ними.
        self.rewatch();
        Ok(())
    }

    /// Читает накопившиеся события. `true` — среди них есть важные.
    fn read(&mut self, block: bool) -> io::Result<bool> {
        let events = if block {
            self.inotify.read_events_blocking(&mut self.buffer)
        } else {
            self.inotify.read_events(&mut self.buffer)
        };
        let events = match events {
            Ok(events) => events,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) => return Err(e),
        };
        let mut important = false;
        for e in events {
            important |= is_important(self.watches.get(&e.wd), e.mask, e.name);
        }
        Ok(important)
    }

    /// Ставит наблюдение на все существующие папки с ярлыками, а для
    /// несуществующих — на их родителя. Повторная постановка безвредна.
    fn rewatch(&mut self) {
        let apps_mask = WatchMask::CREATE
            | WatchMask::DELETE
            | WatchMask::CLOSE_WRITE
            | WatchMask::MOVED_FROM
            | WatchMask::MOVED_TO
            | WatchMask::DELETE_SELF
            | WatchMask::MOVE_SELF;
        let old = std::mem::take(&mut self.watches);
        // Use the same mask for all registrations. Inotify returns the same
        // descriptor if a directory is also the ancestor of another root.
        let mask = apps_mask | WatchMask::ONLYDIR;
        for root in self.roots.clone() {
            if root.is_dir() {
                crate::index::walk(&root, |dir, is_dir| {
                    if is_dir && let Ok(wd) = self.inotify.watches().add(dir, mask) {
                        self.watches.insert(wd, Watched::Apps);
                    }
                });
            } else {
                // In a fresh profile even .local/share may not exist yet.
                for child in root.ancestors() {
                    let (Some(parent), Some(name)) = (child.parent(), child.file_name()) else {
                        break;
                    };
                    let Ok(wd) = self.inotify.watches().add(parent, mask) else {
                        continue;
                    };
                    if let Watched::ParentOf(names) = self
                        .watches
                        .entry(wd)
                        .or_insert_with(|| Watched::ParentOf(Vec::new()))
                    {
                        names.push(name.to_owned());
                    }
                    break;
                }
            }
        }
        for wd in old.into_keys() {
            if !self.watches.contains_key(&wd) {
                let _ = self.inotify.watches().remove(wd);
            }
        }
    }
}

fn is_important(watched: Option<&Watched>, mask: EventMask, name: Option<&OsStr>) -> bool {
    if mask.contains(EventMask::Q_OVERFLOW) {
        // Событий было так много, что часть потерялась: перечитать на всякий случай.
        return true;
    }
    match watched {
        Some(Watched::Apps) => {
            mask.intersects(EventMask::ISDIR | EventMask::DELETE_SELF | EventMask::MOVE_SELF)
                || name.is_some_and(|n| Path::new(n).extension() == Some(OsStr::new("desktop")))
        }
        Some(Watched::ParentOf(wanted)) => {
            mask.intersects(EventMask::MOVE_SELF | EventMask::DELETE_SELF)
                || name.is_some_and(|n| wanted.iter().any(|w| w == n))
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;
    use std::sync::mpsc;

    /// Запускает ожидание в отдельном потоке; сообщит, когда оно закончится.
    fn start(dirs: Vec<PathBuf>) -> mpsc::Receiver<()> {
        let settings = Settings {
            dirs,
            locale: None,
            desktops: vec![],
            path: vec![],
            hide: vec![],
            rename: vec![],
        };
        let mut w = Watcher::new(&settings).unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while w.wait().is_ok() {
                if tx.send(()).is_err() {
                    break;
                }
            }
        });
        rx
    }

    const SOON: Duration = Duration::from_secs(3);
    const NOT_YET: Duration = Duration::from_millis(700);

    #[test]
    fn refreshes_during_continuous_changes() {
        let dir = TempDir::new("watch-continuous");
        let rx = start(vec![dir.0.clone()]);
        let start = std::time::Instant::now();
        while start.elapsed() < SOON {
            dir.write("installing.desktop", "[Desktop Entry]\n");
            if rx.recv_timeout(Duration::from_millis(25)).is_ok() {
                return;
            }
        }
        panic!("no refresh during a continuous stream of changes");
    }

    #[test]
    fn watches_missing_ancestors_and_sibling_roots() {
        let base = TempDir::new("watch-deep");
        let rx = start(vec![
            base.0.join("left/share/applications"),
            base.0.join("right/share/applications"),
        ]);
        for name in ["left", "right"] {
            base.write(
                &format!("{name}/share/applications/test.desktop"),
                "[Desktop Entry]\n",
            );
            rx.recv_timeout(SOON).unwrap();
        }
        std::fs::remove_dir_all(base.0.join("left")).unwrap();
        rx.recv_timeout(SOON).unwrap();
        base.write("left/share/applications/again.desktop", "[Desktop Entry]\n");
        rx.recv_timeout(SOON).unwrap();
    }

    #[test]
    fn new_desktop_file() {
        let dir = TempDir::new("watch-new");
        let rx = start(vec![dir.0.clone()]);
        dir.write("app.desktop", "[Desktop Entry]\n");
        assert!(rx.recv_timeout(SOON).is_ok());
    }

    #[test]
    fn other_files_ignored() {
        let dir = TempDir::new("watch-other");
        let rx = start(vec![dir.0.clone()]);
        dir.write("mimeinfo.cache", "x");
        assert!(rx.recv_timeout(NOT_YET).is_err());
    }

    #[test]
    fn subfolder_and_late_folder() {
        let base = TempDir::new("watch-late");
        let apps = base.0.join("applications");
        let rx = start(vec![apps.clone()]);

        // Папки с ярлыками ещё нет — её появление тоже повод перечитать.
        base.write("unrelated.txt", "x");
        assert!(rx.recv_timeout(NOT_YET).is_err());
        std::fs::create_dir(&apps).unwrap();
        assert!(rx.recv_timeout(SOON).is_ok());

        // После этого следим уже за ней самой и за вложенными папками.
        base.write("applications/kde/konsole.desktop", "[Desktop Entry]\n");
        assert!(rx.recv_timeout(SOON).is_ok());
        base.write("applications/kde/more.desktop", "[Desktop Entry]\n");
        assert!(rx.recv_timeout(SOON).is_ok());
    }
}
