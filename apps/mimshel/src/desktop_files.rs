//! Desktop file actions, background transfers and directory watching.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use inotify::{Inotify, WatchMask};
use std::collections::{HashMap, HashSet};

use mimshel_apps::entry::DesktopEntry;
use mimshel_desktop::files::{Item, Kind, MimeDb, free_name, listing, trusted_launcher};
use mimshel_desktop::icon_grid::Slot;

use crate::desktop_ui::DesktopMsg;
use crate::platform;
use crate::ui::Msg;

/// После события в папке — подождать, пока перемены затихнут (копирование
/// пачки файлов), и тогда перечитать.
const QUIET: Duration = Duration::from_millis(200);

/// Start watching before the initial scan so changes during that scan are queued.
pub(crate) struct DirectoryWatch {
    inotify: Inotify,
    buffer: [u8; 4096],
}

impl DirectoryWatch {
    pub(crate) fn new(dir: &Path) -> std::io::Result<Self> {
        let inotify = Inotify::init()?;
        let mask = WatchMask::CREATE
            | WatchMask::DELETE
            | WatchMask::MOVED_FROM
            | WatchMask::MOVED_TO
            | WatchMask::CLOSE_WRITE
            | WatchMask::ATTRIB;
        inotify.watches().add(dir, mask)?;
        Ok(Self {
            inotify,
            buffer: [0; 4096],
        })
    }

    pub(crate) fn changed(&mut self) -> bool {
        self.inotify
            .read_events(&mut self.buffer)
            .is_ok_and(|mut events| events.next().is_some())
    }

    /// Coalesce short bursts but still publish intermediate snapshots on long copies.
    pub(crate) fn settle(&mut self, quiet: Duration) {
        let start = Instant::now();
        loop {
            std::thread::sleep(quiet);
            if !self.changed() || start.elapsed() >= Duration::from_secs(1) {
                return;
            }
        }
    }
}

/// Папка «Рабочий стол» (по `xdg-user-dir DESKTOP`, иначе `~/Desktop`).
pub fn desktop_dir() -> PathBuf {
    Command::new("xdg-user-dir")
        .arg("DESKTOP")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Desktop")
        })
}

/// Следить за папкой: сразу и после каждой перемены присылать список значков.
pub fn watch(dir: PathBuf, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let mime = MimeDb::load();
        let locale = mimshel_apps::Locale::from_env();
        let send = |tx: &Sender<Msg>| {
            // The folder cannot be read just now (its disk is not mounted
            // yet, it is being renamed): keep what is shown. An empty list
            // made the desktop forget where every icon was placed, and the
            // next save made that permanent.
            let scan = listing(&dir, &mime, locale.as_ref(), false);
            if scan.error.is_some() {
                return true;
            }
            let items = scan.items;
            tx.send(Msg::Desktop(Box::new(DesktopMsg::Files(items))))
                .is_ok()
        };
        let _ = std::fs::create_dir_all(&dir);
        let watcher = DirectoryWatch::new(&dir);
        if !send(&tx) {
            return;
        }
        let Ok(mut watcher) = watcher else {
            eprintln!("Стол: не следить за {}", dir.display());
            return;
        };
        loop {
            if watcher
                .inotify
                .read_events_blocking(&mut watcher.buffer)
                .is_err()
            {
                return;
            }
            watcher.settle(QUIET);
            if !send(&tx) {
                return;
            }
        }
    });
}

/// Открыть: ярлык — запустить программу, остальное — программой по умолчанию.
pub fn open(item: &Item) {
    let path = item.path.display().to_string();
    match item.kind {
        Kind::Launcher if trusted_launcher(&item.path) => spawn(&["gio", "launch", &path], None),
        Kind::Launcher => launch_untrusted(item.path.clone()),
        // gio не нашёл программу (бывает, когда список «тип → программа» в
        // ~/.local/share/applications устарел) — пробуем xdg-open.
        _ => spawn(
            &[
                "sh",
                "-c",
                "gio open \"$1\" || xdg-open \"$1\"",
                "open",
                &path,
            ],
            None,
        ),
    }
}

/// Ярлык без права на выполнение: сначала спросить, показав настоящую
/// команду. Согласились — пометить его выполняемым (больше не спросим, как
/// «Пометить исполняемым» в Xfce) и запустить.
fn launch_untrusted(path: PathBuf) {
    std::thread::spawn(move || {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let exec = DesktopEntry::parse(&text)
            .string("Exec")
            .unwrap_or_default();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let lang = mimshel_core::i18n::language_from_config();
        let question = mimshel_core::i18n::t(lang, "desktop.launch_text")
            .replace("{name}", &pango_escape(&name))
            .replace("{exec}", &pango_escape(&exec));
        if !mimshel_setup::actions::confirm(
            mimshel_core::i18n::t(lang, "desktop.launch_title"),
            &question,
            mimshel_core::i18n::t(lang, "desktop.launch_ok"),
            "dialog-warning",
        ) {
            return;
        }
        if let Err(e) = mark_executable(&path) {
            error(
                &mimshel_core::i18n::t(lang, "desktop.launcher_not_executable")
                    .replace("{e}", &e.to_string()),
            );
            return;
        }
        spawn(&["gio", "launch", &path.display().to_string()], None);
    });
}

/// Добавить право на выполнение тем, кому разрешено чтение (`chmod +x`).
fn mark_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)?.permissions().mode();
    let mode = mode | ((mode & 0o444) >> 2);
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// Текст для разметки Pango (окна zenity): `<`, `>`, `&` — не теги.
fn pango_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Whether `path` lies on the same file system as the folder `into` (a
/// move there is a rename). When either cannot be read, assume it does.
pub fn same_device(path: &Path, into: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::symlink_metadata(path), std::fs::metadata(into)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => true,
    }
}

/// Whether files dropped into `into` may be moved there: only when every
/// one of them is on the same disk. From another disk (a USB stick, a
/// phone, a camera) a drop copies, as in Finder — a move would delete the
/// originals from the device.
///
/// Asked on the thread that draws, so with a limit: a disk that does not
/// answer is taken for another disk — a copy never removes the originals.
pub fn drop_moves(paths: &[PathBuf], into: &Path) -> bool {
    let (paths, into) = (paths.to_vec(), into.to_path_buf());
    mimshel_folder::disk::within(mimshel_folder::disk::QUICK, move || {
        paths.iter().all(|p| same_device(p, &into))
    })
    .unwrap_or(false)
}

/// To the trash (the one the dock's Trash shows). One `gio trash` per batch
/// of files, not one process per file: deleting 2000 files started 2000
/// processes at once. In a thread that waits for the answer: where there is
/// no trash (a phone, some network shares) or no permission, Delete used to
/// do nothing and say nothing. The names go as they are on disk, also those
/// that are not valid UTF-8.
pub fn trash<'a>(paths: impl IntoIterator<Item = &'a Path>) {
    let batches = trash_batches(paths);
    if batches.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let mut failed = Vec::new();
        for batch in batches {
            let done = Command::new("gio")
                .args(["trash", "--"])
                .args(&batch)
                .stdin(std::process::Stdio::null())
                .output();
            match done {
                Ok(out) if out.status.success() => {}
                Ok(out) => failed.extend(
                    String::from_utf8_lossy(&out.stderr)
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .map(String::from),
                ),
                Err(e) => failed.push(format!("gio trash: {e}")),
            }
        }
        errors_of(failed);
    });
}

/// Files per `gio trash` call: keeps the command line far below the
/// kernel's limit even with long paths.
const TRASH_BATCH: usize = 200;

fn trash_batches<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Vec<Vec<PathBuf>> {
    let paths: Vec<PathBuf> = paths.into_iter().map(Path::to_path_buf).collect();
    paths.chunks(TRASH_BATCH).map(<[PathBuf]>::to_vec).collect()
}

pub fn create_async(
    dir: PathBuf,
    folder: bool,
    done: impl FnOnce(Option<PathBuf>) + Send + 'static,
) {
    std::thread::spawn(move || {
        let path = if folder {
            new_folder(&dir)
        } else {
            new_text_file(&dir)
        };
        if path.is_none() {
            error(mimshel_core::i18n::t(
                mimshel_core::i18n::language_from_config(),
                "folder.create_failed",
            ));
        }
        done(path)
    });
}

/// Новая папка «Новая папка» (или «Новая папка 2»…). Возвращает путь.
pub fn new_folder(dir: &Path) -> Option<PathBuf> {
    let path = free_name(
        dir,
        mimshel_core::i18n::t(
            mimshel_core::i18n::language_from_config(),
            "folder.new_folder",
        ),
    );
    match std::fs::create_dir(&path) {
        Ok(()) => Some(path),
        Err(e) => {
            eprintln!("Стол: папка не создана: {e}");
            None
        }
    }
}

/// Новый пустой текстовый файл «Новый документ.txt» (или «… 2.txt»).
pub fn new_text_file(dir: &Path) -> Option<PathBuf> {
    let path = free_name(
        dir,
        mimshel_core::i18n::t(
            mimshel_core::i18n::language_from_config(),
            "desktop.new_text_file_name",
        ),
    );
    match std::fs::File::create_new(&path) {
        Ok(_) => Some(path),
        Err(e) => {
            eprintln!("Стол: файл не создан: {e}");
            None
        }
    }
}

/// Only one pending rename of a path, including across windows and the desktop.
/// The guard releases the path on every exit, even if the worker fails to start.
struct PendingRename(PathBuf);
static RENAMING: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

impl PendingRename {
    fn start(path: PathBuf) -> Option<Self> {
        RENAMING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.clone())
            .then(|| Self(path))
    }
}
impl Drop for PendingRename {
    fn drop(&mut self) {
        RENAMING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

pub fn rename_async(
    path: PathBuf,
    name: String,
    done: impl FnOnce(PathBuf, Option<PathBuf>) + Send + 'static,
) -> bool {
    let Some(guard) = PendingRename::start(path) else {
        return false;
    };
    match std::thread::Builder::new()
        .name("file-rename".into())
        .spawn(move || {
            let target = match rename(&guard.0, &name) {
                Ok(target) => Some(target),
                Err(message) => {
                    error(&message);
                    None
                }
            };
            done(guard.0.clone(), target);
        }) {
        Ok(_) => true,
        Err(e) => {
            error(&e.to_string());
            false
        }
    }
}

/// Переименовать файл в той же папке. Ошибка — словами для окна.
pub fn rename(path: &Path, new: &str) -> Result<PathBuf, String> {
    if new.is_empty() || matches!(new, "." | "..") || new.contains('/') {
        return Err(mimshel_core::i18n::t(
            mimshel_core::i18n::language_from_config(),
            "desktop.rename_invalid",
        )
        .into());
    }
    let dir = path.parent().ok_or(mimshel_core::i18n::t(
        mimshel_core::i18n::language_from_config(),
        "desktop.rename_no_dir",
    ))?;
    let target = dir.join(new);
    if target == path {
        return Ok(target);
    }
    // Already on a worker. Wait for the actual result even on a slow share.
    match std::fs::symlink_metadata(&target) {
        Ok(_) => {
            return Err(mimshel_core::i18n::t(
                mimshel_core::i18n::language_from_config(),
                "desktop.rename_exists",
            )
            .replace("{new}", new));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(mimshel_core::i18n::t(
                mimshel_core::i18n::language_from_config(),
                "desktop.rename_check_failed",
            )
            .replace("{e}", &e.to_string()));
        }
    }
    // std::fs::rename может заменить файл, созданный между проверкой и переименованием.
    // GNU mv с none-fail не заменяет назначения даже при гонке.
    let status = Command::new("mv")
        .args(["--no-clobber", "-T", "--"])
        .arg(path)
        .arg(&target)
        .status()
        .map_err(|e| {
            mimshel_core::i18n::t(
                mimshel_core::i18n::language_from_config(),
                "desktop.rename_failed",
            )
            .replace("{e}", &e.to_string())
        })?;
    if !status.success()
        || std::fs::symlink_metadata(path).is_ok()
        || std::fs::symlink_metadata(&target).is_err()
    {
        return Err(mimshel_core::i18n::t(
            mimshel_core::i18n::language_from_config(),
            "desktop.rename_not_done",
        )
        .into());
    }
    Ok(target)
}

/// Переложить файл в папку (перетащили значок на папку). Имя там занято —
/// «имя 2».
pub fn move_into(path: PathBuf, folder: PathBuf) {
    std::thread::spawn(move || {
        let Some(name) = path.file_name() else {
            return;
        };
        let dest = free_name(&folder, name);
        errors_of(transfer(&[(path, dest)], true));
    });
}

/// gvfs may expose one device for multiple phones and does not guarantee
/// renames even within a mount. Moves involving it always use two phases.
fn rename_transfer(src: &Path, dest: &Path) -> bool {
    let gvfs = mimshel_folder::gvfs_dir();
    !src.starts_with(&gvfs)
        && !dest.starts_with(&gvfs)
        && same_device(src, dest.parent().unwrap_or(Path::new(".")))
}

/// Run the group sequentially; callers display the returned errors.
fn transfer(pairs: &[(PathBuf, PathBuf)], moving: bool) -> Vec<String> {
    transfer_tracked(pairs, moving).0
}

fn transfer_tracked(pairs: &[(PathBuf, PathBuf)], moving: bool) -> (Vec<String>, bool) {
    // Renames neither inventory their sources nor register a progress window.
    let tracked = !pairs.is_empty()
        && (!moving || pairs.iter().any(|(src, dest)| !rename_transfer(src, dest)));
    let mut job = tracked.then(|| crate::transfer_job::Job::new(pairs, moving));
    if let Some(job) = &mut job {
        job.count(pairs);
    }
    let mut errors = Vec::new();
    for (index, (src, dest)) in pairs.iter().enumerate() {
        if job.as_ref().is_some_and(|j| j.stopped()) {
            break;
        }
        if let Some(job) = &job {
            job.item(src, dest);
        }
        // Older GNU coreutils lacks --update=none-fail. Check occupied names
        // explicitly and keep --no-clobber to protect against concurrent writes.
        // symlink_metadata includes dangling links. Permission errors do not
        // mean a name is free, and a missing source is never success.
        match std::fs::symlink_metadata(dest) {
            Ok(_) => {
                errors.push(
                    mimshel_core::i18n::t(
                        mimshel_core::i18n::language_from_config(),
                        "desktop.transfer_exists",
                    )
                    .replace("{dest}", &dest.display().to_string()),
                );
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                errors.push(
                    mimshel_core::i18n::t(
                        mimshel_core::i18n::language_from_config(),
                        "desktop.transfer_check_failed",
                    )
                    .replace("{dest}", &dest.display().to_string())
                    .replace("{e}", &e.to_string()),
                );
                continue;
            }
        }
        if let Err(e) = std::fs::symlink_metadata(src) {
            errors.push(
                mimshel_core::i18n::t(
                    mimshel_core::i18n::language_from_config(),
                    "desktop.transfer_read_failed",
                )
                .replace("{src}", &src.display().to_string())
                .replace("{e}", &e.to_string()),
            );
            continue;
        }
        let rename = moving && rename_transfer(src, dest);
        let mut cmd = Command::new(if rename { "mv" } else { "cp" });
        cmd.args(["--no-clobber", "-T"]);
        let phone = !rename && dest.starts_with(mimshel_folder::gvfs_dir());
        if !rename {
            // Phones (MTP over gvfs) do not keep owners and permissions:
            // `cp -a` would copy the file and still report a failure.
            cmd.arg(if phone { "-r" } else { "-a" });
        }
        let ok = if !rename {
            job.as_ref().is_some_and(|job| {
                job.copy_item(&mut cmd, src, dest, index, moving)
                    .unwrap_or(false)
            })
        } else {
            cmd.arg("--")
                .arg(src)
                .arg(dest)
                .status()
                .is_ok_and(|s| s.success())
        };
        if !ok && phone && std::fs::symlink_metadata(dest).is_ok() {
            errors.push(
                mimshel_core::i18n::t(
                    mimshel_core::i18n::language_from_config(),
                    "desktop.transfer_partial",
                )
                .replace("{dest}", &dest.display().to_string()),
            );
            if job.as_ref().is_some_and(|j| j.stopped()) {
                break;
            }
            continue;
        }
        if job.as_ref().is_some_and(|j| j.stopped()) {
            break;
        }
        // GNU cp/mv --no-clobber may return zero after skipping an occupied
        // name. Always check the actual state after the command.
        let actually_done = std::fs::symlink_metadata(dest).is_ok()
            && (!moving || std::fs::symlink_metadata(src).is_err());
        if ok
            && actually_done
            && rename
            && let Some(job) = &job
        {
            job.finished_item(index);
        }
        if !ok || !actually_done {
            eprintln!(
                "Не удалось перенести {} → {} (команда: {ok}, на месте: {actually_done})",
                src.display(),
                dest.display()
            );
            let name = src.file_name().unwrap_or_default().to_string_lossy();
            errors.push(
                mimshel_core::i18n::t(
                    mimshel_core::i18n::language_from_config(),
                    "desktop.transfer_failed",
                )
                .replace("{name}", &name),
            );
        }
    }
    let stopped = job.as_ref().is_some_and(|j| j.stopped());
    (errors, stopped)
}

/// Перенести или скопировать и отправить событие XDND только после операции.
pub fn bring(pairs: Vec<(PathBuf, PathBuf)>, moving: bool, ticket: u64, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let (errors, stopped) = transfer_tracked(&pairs, moving);
        let success = errors.is_empty() && !stopped;
        errors_of(errors);
        let _ = tx.send(Msg::DropFinished { ticket, success });
    });
}

/// Перенести или скопировать в фоне (перетащили внутри окна папки).
pub fn transfer_async(pairs: Vec<(PathBuf, PathBuf)>, moving: bool) {
    if pairs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        errors_of(transfer(&pairs, moving));
    });
}

/// Где запомнены места значков: строки «столбец строка<Tab>имя файла».
fn places_file() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_default();
    mimshel_core::names::dir_in(&state).join("desktop-icons")
}

pub fn load_places() -> HashMap<String, Slot> {
    std::fs::read_to_string(places_file())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (pos, name) = l.split_once('\t')?;
            let (c, r) = pos.split_once(' ')?;
            Some((name.to_string(), (c.parse().ok()?, r.parse().ok()?)))
        })
        .collect()
}

pub fn save_places(places: &HashMap<String, Slot>) {
    let mut lines: Vec<String> = places
        .iter()
        .map(|(name, (c, r))| format!("{c} {r}\t{name}"))
        .collect();
    lines.sort();
    let path = places_file();
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, lines.join("\n") + "\n")?;
        std::fs::rename(&tmp, &path)
    };
    if let Err(e) = write() {
        eprintln!("Стол: места значков не сохранены: {e}");
    }
}

/// Пары «откуда → куда» для переноса в папку `into`: имена не повторяются
/// (занято — «имя 2»), саму папку в себя не кладём, перенос туда, где файл
/// уже лежит, — пропускаем.
pub(super) fn pairs_into(
    paths: impl Iterator<Item = PathBuf>,
    into: &Path,
    moving: bool,
) -> Vec<(PathBuf, PathBuf)> {
    let mut reserved = HashSet::new();
    let mut pairs = Vec::new();
    for src in paths {
        let Some(name) = src.file_name() else {
            continue;
        };
        if src == into || into.starts_with(&src) {
            continue;
        }
        if moving && src.parent() == Some(into) {
            continue;
        }
        let dest = mimshel_desktop::files::free_name_reserved(into, name, &reserved);
        reserved.insert(dest.clone());
        pairs.push((src, dest));
    }
    pairs
}

/// Paste copied or cut files as one transfer, reserving distinct free names.
pub fn paste(dir: PathBuf) {
    std::thread::spawn(move || {
        let Some((cut, files)) = platform::clipboard_files() else {
            return;
        };
        let pairs = pairs_into(files.into_iter(), &dir, cut);
        errors_of(transfer(&pairs, cut));
    });
}

/// Терминал в папке стола.
pub fn terminal(terminal: &[String], dir: &Path) {
    let Some(program) = terminal.first() else {
        return;
    };
    // Уже запущенный xfce4-terminal (и похожие) открывает окно в своей
    // папке, а не в нашей, — папку им передаём явно.
    let name = program.rsplit('/').next().unwrap_or(program);
    // Our own terminal (`mimshel terminal …`) takes the folder as an argument.
    if terminal.get(1).map(String::as_str) == Some("terminal") {
        let dir = dir.display().to_string();
        spawn(&[program, "terminal", &dir], Some(Path::new(&dir)));
        return;
    }
    let flag = match name {
        "xfce4-terminal" | "gnome-terminal" | "mate-terminal" | "lxterminal" => {
            Some(format!("--working-directory={}", dir.display()))
        }
        "konsole" => Some(format!("--workdir={}", dir.display())),
        _ => None,
    };
    match &flag {
        Some(flag) => spawn(&[program, flag], Some(dir)),
        None => spawn(&[program], Some(dir)),
    }
}

/// Сообщение об ошибке (окно zenity).
/// One window for everything that failed in one operation. A window per
/// file meant thousands of them at once when the disk filled up or the
/// stick was pulled out in the middle of a big copy.
pub fn errors_of(messages: Vec<String>) {
    /// Messages shown in full; the rest are only counted.
    const SHOWN: usize = 5;
    if messages.is_empty() {
        return;
    }
    let mut text = messages[..messages.len().min(SHOWN)].join("\n\n");
    if messages.len() > SHOWN {
        let lang = mimshel_core::i18n::language_from_config();
        text.push_str("\n\n");
        text.push_str(
            &mimshel_core::i18n::t(lang, "desktop.errors_more")
                .replace("{n}", &(messages.len() - SHOWN).to_string()),
        );
    }
    error(&text);
}

/// An error window. The text is plain: file names in it may hold `&` or
/// `<`, which zenity would read as markup and show an empty window.
pub fn error(text: &str) {
    let text = &pango_escape(text);
    spawn(
        &[
            "zenity",
            "--error",
            &format!(
                "--title={}",
                mimshel_core::i18n::t(
                    mimshel_core::i18n::language_from_config(),
                    "desktop.error_title"
                )
            ),
            &format!("--text={text}"),
        ],
        None,
    );
}

/// Запустить программу отдельно от службы (в своей группе процессов).
pub fn spawn(args: &[&str], dir: Option<&Path>) {
    let Some((program, rest)) = args.split_first() else {
        return;
    };
    let mut cmd = Command::new(program);
    cmd.args(rest);
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    if let Err(e) = crate::ui::spawn_detached(cmd) {
        eprintln!("Не запустить {program}: {e}");
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::*;

    #[test]
    fn pending_rename_excludes_only_the_same_path() {
        let path = PathBuf::from("/sample/one");
        let guard = PendingRename::start(path.clone()).unwrap();
        assert!(PendingRename::start(path.clone()).is_none());
        assert!(PendingRename::start("/sample/two".into()).is_some());
        drop(guard);
        assert!(PendingRename::start(path).is_some());
    }

    #[test]
    fn moves_involving_gvfs_never_use_plain_rename() {
        let gvfs = mimshel_folder::gvfs_dir();
        let source = gvfs.join("mtp-phone/DCIM");
        let dest = gvfs.join("mtp-phone/Pictures/DCIM");
        assert!(!rename_transfer(&source, &dest));
        assert!(!rename_transfer(&source, Path::new("/local/DCIM")));
        assert!(!rename_transfer(Path::new("/local/DCIM"), &dest));
    }

    #[test]
    fn same_device_for_files_in_one_folder() {
        let dir = std::env::temp_dir().join(format!("mimshel-dev-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("f"), b"x").unwrap();
        assert!(same_device(&dir.join("f"), &dir.join("sub")));
        // /proc is always its own file system.
        assert!(!same_device(&dir.join("f"), Path::new("/proc")));
        assert!(same_device(&dir.join("missing"), &dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn trash_goes_in_batches() {
        let paths: Vec<PathBuf> = (0..450)
            .map(|i| PathBuf::from(format!("/t/f{i}")))
            .collect();
        let calls = trash_batches(paths.iter().map(PathBuf::as_path));
        assert_eq!(
            calls.iter().map(Vec::len).collect::<Vec<_>>(),
            [200, 200, 50]
        );
        assert_eq!(calls[0][0], Path::new("/t/f0"));
        assert_eq!(calls[2][49], Path::new("/t/f449"));
    }

    #[test]
    fn untrusted_launcher_becomes_trusted_after_consent() {
        use std::os::unix::fs::PermissionsExt;
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "mimshel-launcher-{}-{id}.desktop",
            std::process::id()
        ));
        std::fs::write(&path, "[Desktop Entry]\nExec=true\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(!trusted_launcher(&path));
        mark_executable(&path).unwrap();
        // Право на выполнение — только тем, кто может читать.
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o750
        );
        assert!(trusted_launcher(&path));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            pango_escape("sh -c 'a <b> && c'"),
            "sh -c 'a &lt;b&gt; &amp;&amp; c'"
        );
    }

    #[test]
    fn move_and_copy_never_replace_an_existing_file() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("shell-transfer-{}-{id}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.txt");
        let existing = root.join("destination.txt");
        let new = root.join("new.txt");
        std::fs::write(&source, "new").unwrap();
        std::fs::write(&existing, "original").unwrap();

        for moving in [false, true] {
            assert!(!transfer(&[(source.clone(), existing.clone())], moving).is_empty());
            assert_eq!(std::fs::read_to_string(&existing).unwrap(), "original");
            assert_eq!(std::fs::read_to_string(&source).unwrap(), "new");
        }
        assert!(transfer(&[(source.clone(), new.clone())], false).is_empty());
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "new");
        assert!(source.exists());

        // Обычный перенос действительно освобождает источник.
        let moved = root.join("moved.txt");
        assert!(transfer(&[(source.clone(), moved.clone())], true).is_empty());
        assert!(!source.exists());
        assert_eq!(std::fs::read_to_string(&moved).unwrap(), "new");

        // Битая символическая ссылка — тоже занятое имя.
        let dangling = root.join("dangling");
        std::os::unix::fs::symlink(root.join("missing"), &dangling).unwrap();
        assert!(!transfer(&[(moved.clone(), dangling)], false).is_empty());
        assert!(moved.exists());

        // Переименовать файл в себя можно; чужое имя не перезаписывается.
        assert_eq!(rename(&moved, "moved.txt").unwrap(), moved);
        assert!(rename(&moved, "destination.txt").is_err());
        assert_eq!(std::fs::read_to_string(&existing).unwrap(), "original");

        std::fs::remove_dir_all(root).unwrap();
    }
}
