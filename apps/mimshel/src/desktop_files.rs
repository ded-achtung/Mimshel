//! Desktop file actions, background transfers and directory watching.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use inotify::{Inotify, WatchMask};
use std::collections::{HashMap, HashSet};

use mimshel_apps::entry::DesktopEntry;
use mimshel_desktop::files::{FileId, Item, Kind, MimeDb, free_name, listing, trusted_launcher};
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
            | WatchMask::MOVE_SELF
            | WatchMask::DELETE_SELF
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
    match item.kind {
        Kind::Launcher if trusted_launcher(&item.path) => {
            spawn_path(&["gio", "launch"], &item.path)
        }
        Kind::Launcher => launch_untrusted(item.path.clone()),
        // gio не нашёл программу (бывает, когда список «тип → программа» в
        // ~/.local/share/applications устарел) — пробуем xdg-open.
        _ => {
            if let Err(e) = crate::ui::spawn_detached(open_command(&item.path)) {
                eprintln!("Не открыть {}: {e}", item.path.display());
            }
        }
    }
}

fn open_command(path: &Path) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "gio open \"$1\" || xdg-open \"$1\"", "open"])
        .arg(path);
    cmd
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
        spawn_path(&["gio", "launch"], &path);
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
    trash_worker(trash_batches(paths), HashMap::new());
}

pub(super) fn trash_checked(sources: Vec<(PathBuf, FileId)>) {
    let batches = trash_batches(sources.iter().map(|(p, _)| p.as_path()));
    trash_worker(batches, sources.into_iter().collect());
}

fn trash_worker(batches: Vec<Vec<PathBuf>>, expected: HashMap<PathBuf, FileId>) {
    if batches.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let valid = |path: &PathBuf| {
            expected.is_empty() || expected.get(path).copied() == FileId::read(path)
        };
        if batches.len() > 1 && !batches.iter().flatten().all(valid) {
            error(changed_message());
            return;
        }
        let mut failed = Vec::new();
        for batch in batches {
            if !batch.iter().all(valid) {
                failed.push(changed_message().into());
                break;
            }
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
pub(super) struct PendingRename(PathBuf);
static RENAMING: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

impl PendingRename {
    pub(super) fn start(path: PathBuf) -> Option<Self> {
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
    expected: Option<FileId>,
    done: impl FnOnce(PathBuf, Option<PathBuf>) + Send + 'static,
) -> bool {
    let Some(guard) = PendingRename::start(path) else {
        return false;
    };
    match std::thread::Builder::new()
        .name("file-rename".into())
        .spawn(move || {
            let target = match rename_checked(&guard.0, &name, expected) {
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
#[cfg(test)]
fn rename(path: &Path, new: &str) -> Result<PathBuf, String> {
    rename_checked(path, new, None)
}

pub(super) fn changed_message() -> &'static str {
    mimshel_core::i18n::t(mimshel_core::i18n::language_from_config(), "folder.changed")
}

pub(super) fn rename_checked(
    path: &Path,
    new: &str,
    expected: Option<FileId>,
) -> Result<PathBuf, String> {
    use rustix::fs::{Mode, OFlags, RenameFlags, open, openat, renameat_with};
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
    // Anchor both names to the same parent. A destination created after
    // preview must still be protected by the kernel at the point of rename.
    let old = path.file_name().ok_or_else(changed_message)?;
    let parent = open(
        dir,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| e.to_string())?;
    let entry = openat(
        &parent,
        old,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(std::fs::File::from)
    .map_err(|_| changed_message())?;
    if let Some(id) = expected
        && entry.metadata().ok().as_ref().map(FileId::from) != Some(id)
    {
        return Err(changed_message().into());
    }
    renameat_with(&parent, old, &parent, new, RenameFlags::NOREPLACE).map_err(|err| {
        use mimshel_core::i18n::{language_from_config, t};
        if err == rustix::io::Errno::EXIST {
            t(language_from_config(), "desktop.rename_exists").replace("{new}", new)
        } else {
            t(language_from_config(), "desktop.rename_failed").replace("{e}", &err.to_string())
        }
    })?;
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

// Prefer a failing exit status on a skipped file when cp supports it.
// Older coreutils still need the independent byte check before commit.
fn direct_copy_option() -> &'static str {
    static OPTION: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    OPTION.get_or_init(|| {
        if Command::new("cp")
            .args(["--update=none-fail", "--version"])
            .output()
            .is_ok_and(|o| o.status.success())
        {
            "--update=none-fail"
        } else {
            "--no-clobber"
        }
    })
}

pub(crate) fn copy_error(
    src: &Path,
    dest: &Path,
    err: crate::transfer_job::CopyError,
    lang: mimshel_core::i18n::Language,
) -> String {
    use crate::transfer_job::CopyError;
    use mimshel_core::i18n::t;
    let (key, reason, mut names) = match err {
        CopyError::Published { reason, remaining } => {
            ("desktop.transfer_published", reason, remaining)
        }
        CopyError::Io(reason) => ("desktop.transfer_error", reason, Vec::new()),
    };
    let more = names.len() > 8;
    names.truncate(8);
    let mut list = names
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join(", ");
    if more {
        list.push_str(", …");
    }
    let detail = reason.to_string();
    let detail = match detail.as_str() {
        "source changed before removal"
        | "source changed during transfer"
        | "file changed during verification" => t(lang, "desktop.transfer_changed"),
        "destination content differs"
        | "destination inventory differs"
        | "destination hard links differ"
        | "destination changed during verification" => t(lang, "desktop.transfer_differs"),
        _ => &detail,
    };
    let message = t(lang, key)
        .replace("{src}", &src.to_string_lossy())
        .replace("{dest}", &dest.to_string_lossy())
        .replace("{e}", detail);
    if list.is_empty() {
        message
    } else {
        format!("{message}\n{list}")
    }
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
        let phone = !rename && dest.starts_with(mimshel_folder::gvfs_dir());
        let option = if phone {
            direct_copy_option()
        } else {
            "--no-clobber"
        };
        cmd.args([option, "-T"]);
        if !rename {
            // Phones (MTP over gvfs) do not keep owners and permissions:
            // `cp -a` would copy the file and still report a failure.
            cmd.arg(if phone { "-r" } else { "-a" });
        }
        let ok = if !rename {
            match job
                .as_ref()
                .map(|job| job.copy_item(&mut cmd, src, dest, index, moving))
            {
                Some(Ok(ok)) => ok,
                Some(Err(e)) if !job.as_ref().is_some_and(|j| j.stopped()) => {
                    let lang = mimshel_core::i18n::language_from_config();
                    let partial = phone
                        && matches!(e, crate::transfer_job::CopyError::Io(_))
                        && dest.symlink_metadata().is_ok();
                    let mut msg = copy_error(src, dest, e, lang);
                    if partial {
                        msg.push('\n');
                        msg.push_str(
                            &mimshel_core::i18n::t(lang, "desktop.transfer_partial")
                                .replace("{dest}", &dest.to_string_lossy()),
                        );
                    }
                    errors.push(msg);
                    continue;
                }
                _ => false,
            }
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

// Hex-encode the exact Unix file name bytes, including newlines and invalid UTF-8.
const PLACES_V2: &str = "# mimshel desktop-icons v2";

fn parse_places(text: &str) -> HashMap<OsString, Slot> {
    let v2 = text.lines().next() == Some(PLACES_V2);
    text.lines()
        .filter_map(|line| {
            let (pos, name) = line.split_once('\t')?;
            let (c, r) = pos.split_once(' ')?;
            let name = if v2 {
                if name.is_empty() || !name.len().is_multiple_of(2) {
                    return None;
                }
                let bytes = name
                    .as_bytes()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| {
                        let hi = char::from(pair[0]).to_digit(16)?;
                        let lo = char::from(pair[1]).to_digit(16)?;
                        Some((hi * 16 + lo) as u8)
                    })
                    .collect::<Option<Vec<_>>>()?;
                OsString::from_vec(bytes)
            } else {
                OsString::from(name)
            };
            Some((name, (c.parse().ok()?, r.parse().ok()?)))
        })
        .collect()
}

fn places_text(places: &HashMap<OsString, Slot>) -> String {
    use std::fmt::Write;
    let mut lines: Vec<String> = places
        .iter()
        .map(|(name, (c, r))| {
            let mut line = format!("{c} {r}\t");
            for byte in name.as_bytes() {
                write!(line, "{byte:02x}").unwrap();
            }
            line
        })
        .collect();
    lines.sort();
    format!("{PLACES_V2}\n{}\n", lines.join("\n"))
}

pub fn load_places() -> HashMap<OsString, Slot> {
    parse_places(&std::fs::read_to_string(places_file()).unwrap_or_default())
}

pub fn save_places(places: &HashMap<OsString, Slot>) {
    let path = places_file();
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, places_text(places))?;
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
    spawn_command(args, dir, None);
}

/// Keep the final argument as a Unix path. Lossy display text can name a different file.
pub fn spawn_path(args: &[&str], path: &Path) {
    spawn_command(args, None, Some(path));
}

fn spawn_command(args: &[&str], dir: Option<&Path>, path: Option<&Path>) {
    let Some((program, rest)) = args.split_first() else {
        return;
    };
    let mut cmd = Command::new(program);
    cmd.args(rest);
    if let Some(path) = path {
        cmd.arg(path);
    }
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
    fn icon_positions_roundtrip_filename_bytes_and_read_legacy_rows() {
        let mut places = parse_places("0 1\told\tname\n1 2\tЧертёж\n");
        assert_eq!(places[std::ffi::OsStr::new("old\tname")], (0, 1));
        places.insert("line\n3 4\tother\\file".into(), (1, 3));
        places.insert(OsString::from_vec(vec![0xff]), (0, 4));
        places.insert(OsString::from_vec(vec![0xfe]), (0, 5));
        let encoded = places_text(&places);
        assert_eq!(parse_places(&encoded), places);
        assert_eq!(parse_places(&(encoded + "1 2\txy\n3 4\t123\n")), places);
    }

    #[test]
    fn both_openers_receive_the_original_unix_path() {
        use std::{
            ffi::OsStr,
            fs,
            os::unix::{ffi::OsStrExt, fs::PermissionsExt},
        };
        let tmp = tempfile::tempdir().unwrap();
        let selected = tmp.path().join(OsStr::from_bytes(b"selected-\xff"));
        fs::write(&selected, "chosen").unwrap();
        fs::write(tmp.path().join("selected-�"), "other").unwrap();
        for program in ["gio", "xdg-open"] {
            let script = tmp.path().join(program);
            fs::write(
                &script,
                "#!/bin/sh\nif [ \"$1\" = open ]; then shift; fi\n/bin/cat -- \"$1\"\n",
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
            let output = open_command(&selected)
                .env("PATH", tmp.path())
                .output()
                .unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, b"chosen");
            fs::remove_file(script).unwrap();
        }
    }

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
