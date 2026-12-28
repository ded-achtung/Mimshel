//! Background transfer tracking and cancellation. No X11 calls live here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc::Sender};
use std::time::{Duration, Instant, SystemTime};

use mimshel_folder::transfer::{Amount, Phase, Row};

use crate::ui::Msg;

static SENDER: OnceLock<Sender<Msg>> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn connect(tx: Sender<Msg>) {
    let _ = SENDER.set(tx);
}

struct State {
    row: Row,
    stop: bool,
    active: Option<PathBuf>,
    finished: Amount,
    copying: Option<Instant>,
}

#[derive(Clone)]
pub struct Handle {
    started: Instant,
    state: Arc<Mutex<State>>,
}

impl Handle {
    pub fn snapshot(&self) -> Row {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let mut row = state.row.clone();
        row.elapsed = self.started.elapsed();
        row.copying_for = state.copying.map_or(Duration::ZERO, |t| t.elapsed());
        row
    }

    pub fn stop(&self) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.row.stoppable() {
            state.stop = true;
            state.row.phase = Phase::Stopping;
        }
    }

    fn stopped(&self) -> bool {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).stop
    }

    /// The same lock serializes the last Stop request with committing an item.
    fn commit(&self, moving: bool) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.stop {
            return false;
        }
        state.row.phase = if moving {
            Phase::Removing
        } else {
            Phase::Finishing
        };
        true
    }
}

pub struct Job {
    pub handle: Handle,
    manifests: Vec<Option<Manifest>>,
    /// Destination folders already cleared of dead transfers' leftovers:
    /// once per folder, not a listing of the folder for every file.
    cleaned: Mutex<BTreeSet<PathBuf>>,
}

#[derive(Debug)]
pub(crate) enum CopyError {
    Io(io::Error),
    Published {
        reason: io::Error,
        remaining: Vec<PathBuf>,
    },
}

impl From<io::Error> for CopyError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Job {
    #[cfg(test)]
    pub fn preview(row: Row) -> Self {
        let mut job = Self::new(&[], row.moving);
        job.handle.started = Instant::now() - row.elapsed;
        {
            let mut state = job.handle.state.lock().unwrap_or_else(|p| p.into_inner());
            state.copying = Some(Instant::now() - row.copying_for);
            state.row = row;
        }
        job
    }

    pub fn new(pairs: &[(PathBuf, PathBuf)], moving: bool) -> Self {
        let handle = Handle {
            started: Instant::now(),
            state: Arc::new(Mutex::new(State {
                row: Row {
                    is_dir: pairs.first().is_some_and(|p| p.0.is_dir()),
                    name: pairs
                        .first()
                        .and_then(|p| p.0.file_name())
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into(),
                    folder: pairs
                        .first()
                        .and_then(|p| p.1.parent())
                        .and_then(Path::file_name)
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into(),
                    moving,
                    phase: Phase::Counting,
                    total: None,
                    arrived: Amount::default(),
                    elapsed: Duration::ZERO,
                    copying_for: Duration::ZERO,
                },
                stop: false,
                active: None,
                finished: Amount::default(),
                copying: None,
            })),
        };
        if let Some(tx) = SENDER.get() {
            let _ = tx.send(Msg::TransferStarted(handle.clone()));
        }
        if let Some(tx) = SENDER.get().cloned() {
            let ticker = handle.clone();
            std::thread::spawn(move || {
                loop {
                    if tx.send(Msg::TransferTick).is_err() || ticker.snapshot().phase == Phase::Done
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
        }
        let observer = handle.clone();
        std::thread::spawn(move || {
            loop {
                let (phase, active, finished) = {
                    let state = observer.state.lock().unwrap_or_else(|p| p.into_inner());
                    (state.row.phase, state.active.clone(), state.finished)
                };
                if phase == Phase::Done {
                    break;
                }
                if let Some(path) = active {
                    let arrived = measure(&path, &|| {
                        observer
                            .state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .row
                            .phase
                            == Phase::Done
                    });
                    let mut state = observer.state.lock().unwrap_or_else(|p| p.into_inner());
                    if state.active.as_ref() == Some(&path) {
                        state.row.arrived = finished.plus(arrived);
                        if state.copying.is_none() && (arrived.bytes > 0 || arrived.files > 0) {
                            state.copying = Some(Instant::now());
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        });
        Self {
            handle,
            manifests: Vec::new(),
            cleaned: Mutex::new(BTreeSet::new()),
        }
    }

    pub fn count(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        let mut total = Some(Amount::default());
        for (src, _) in pairs {
            let manifest = manifest(src, &|| self.handle.stopped()).ok();
            total = total
                .zip(manifest.as_ref())
                .map(|(sum, m)| sum.plus(m.amount()));
            self.manifests.push(manifest);
            if self.handle.stopped() {
                break;
            }
        }
        let mut state = self.handle.state.lock().unwrap_or_else(|p| p.into_inner());
        state.row.total = total;
        if !state.stop {
            state.row.phase = Phase::Copying;
        }
    }

    pub fn stopped(&self) -> bool {
        self.handle.stopped()
    }

    pub fn item(&self, src: &Path, dest: &Path) {
        // Metadata on a remote filesystem may block. Do not hold the UI lock.
        let is_dir = src.is_dir();
        let mut state = self.handle.state.lock().unwrap_or_else(|p| p.into_inner());
        state.row.name = src.file_name().unwrap_or_default().to_string_lossy().into();
        state.row.is_dir = is_dir;
        state.row.folder = dest
            .parent()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy()
            .into();
        if !state.stop {
            state.row.phase = Phase::Copying;
        }
    }

    /// Stage local copies privately; gvfs destinations receive a direct copy
    /// because MTP cannot reliably move objects between directories.
    pub fn copy_item(
        &self,
        cmd: &mut Command,
        src: &Path,
        dest: &Path,
        index: usize,
        moving: bool,
    ) -> Result<bool, CopyError> {
        self.copy_item_mode(
            cmd,
            src,
            dest,
            index,
            moving,
            dest.starts_with(mimshel_folder::gvfs_dir()),
        )
    }

    fn copy_item_mode(
        &self,
        cmd: &mut Command,
        src: &Path,
        dest: &Path,
        index: usize,
        moving: bool,
        direct: bool,
    ) -> Result<bool, CopyError> {
        if self.stopped() {
            return Ok(false);
        }
        let _reservation = if direct {
            Some(DirectCopy::new(dest)?)
        } else {
            None
        };
        let staging = if direct {
            None
        } else {
            if let Some(parent) = dest.parent()
                && self
                    .cleaned
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(parent.to_path_buf())
            {
                cleanup_stale(parent);
            }
            Some(Staging::new(dest)?)
        };
        let partial = staging
            .as_ref()
            .map_or_else(|| dest.to_path_buf(), |s| s.path.join("item"));
        self.handle
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active = Some(partial.clone());
        cmd.arg("--").arg(src).arg(&partial);
        let mut copy = dying_with_us(cmd);
        if let Some(staging) = &staging {
            // The copy holds the staging folder's lock for as long as it
            // runs, also after this process is gone (see `Staging`).
            copy.stdin(staging.lock.try_clone()?);
        }
        if !run_child(&mut copy, &self.handle)? || fs::symlink_metadata(&partial).is_err() {
            return Ok(false);
        }
        let expected = self.manifests.get(index).and_then(Option::as_ref);
        if moving || direct {
            let expected =
                expected.ok_or_else(|| io::Error::other("source inventory unavailable"))?;
            verify(src, &partial, expected, direct, &|| self.stopped())?;
        }
        if !self.handle.commit(moving) {
            return Ok(false);
        }
        {
            let mut state = self.handle.state.lock().unwrap_or_else(|p| p.into_inner());
            state.active = None;
            state.row.arrived = state
                .finished
                .plus(expected.map_or(Amount::default(), Manifest::amount));
        }
        if staging.is_some() && !publish(&partial, dest)? {
            return Ok(false);
        }
        if moving {
            // Stop is disabled before publishing and throughout source removal.
            remove_originals(
                src,
                expected.ok_or_else(|| io::Error::other("source inventory unavailable"))?,
            )?;
        }
        self.finished_item(index);
        Ok(true)
    }
    pub fn finished_item(&self, index: usize) {
        let mut state = self.handle.state.lock().unwrap_or_else(|p| p.into_inner());
        let amount = self
            .manifests
            .get(index)
            .and_then(Option::as_ref)
            .map_or(Amount::default(), Manifest::amount);
        state.finished = state.finished.plus(amount);
        state.row.arrived = state.finished;
        state.active = None;
        state.row.phase = Phase::Copying;
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let mut state = self.handle.state.lock().unwrap_or_else(|p| p.into_inner());
        state.active = None;
        state.row.phase = Phase::Done;
    }
}

/// Whether `setpriv --pdeathsig` works here (util-linux 2.33 and later).
fn has_pdeathsig() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        Command::new("setpriv")
            .args(["--pdeathsig", "KILL", "--", "true"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

/// The same command, started so that the kernel kills it when this process
/// dies. The service restarts on every `mimshel apply`, and a copy left
/// running then wrote on into a folder nobody would ever publish. The
/// signal follows the thread that starts the child: that thread waits for
/// the child, so it outlives it. Without `setpriv` the command runs as it is.
fn dying_with_us(cmd: &Command) -> Command {
    let mut out = if has_pdeathsig() {
        let mut out = Command::new("setpriv");
        out.args(["--pdeathsig", "KILL", "--"])
            .arg(cmd.get_program());
        out
    } else {
        Command::new(cmd.get_program())
    };
    out.args(cmd.get_args());
    for (key, value) in cmd.get_envs() {
        match value {
            Some(value) => out.env(key, value),
            None => out.env_remove(key),
        };
    }
    if let Some(dir) = cmd.get_current_dir() {
        out.current_dir(dir);
    }
    out
}

/// Keep the final name protected even if another transfer wins the race.
fn publish(partial: &Path, dest: &Path) -> io::Result<bool> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;
    match renameat_with(CWD, partial, CWD, dest, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(true),
        Err(Errno::EXIST) => Ok(false),
        Err(Errno::NOSYS | Errno::INVAL | Errno::OPNOTSUPP) => {
            // Some filesystems lack RENAME_NOREPLACE. GNU mv can skip a
            // collision with status zero, so verify that the source is gone.
            let status = Command::new("mv")
                .args(["--no-clobber", "-T", "--"])
                .arg(partial)
                .arg(dest)
                .status()?;
            Ok(status.success()
                && fs::symlink_metadata(partial)
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                && fs::symlink_metadata(dest).is_ok())
        }
        Err(e) => Err(e.into()),
    }
}

fn run_child(cmd: &mut Command, control: &Handle) -> io::Result<bool> {
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::process::{Pid, PidfdFlags, pidfd_open};
    let mut child = cmd.spawn()?;
    let pidfd = pidfd_open(Pid::from_child(&child), PidfdFlags::empty()).ok();
    let mut delay = 1;
    loop {
        if control.stopped() {
            // Reap before cleanup: the child must never write into a removed tree.
            let since = Instant::now();
            let _ = child.kill();
            child.wait()?;
            eprintln!(
                "Копирование остановлено: процесс {} завершился за {:?}",
                child.id(),
                since.elapsed()
            );
            return Ok(false);
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
        // Wake immediately on exit. The timeout only bounds Stop latency.
        if let Some(fd) = &pidfd
            && poll(&mut [PollFd::new(fd, PollFlags::IN)], 30).is_ok()
        {
            continue;
        }
        // Older kernels or sandbox policies can prevent opening a pidfd.
        std::thread::sleep(Duration::from_millis(delay));
        delay = (delay * 2).min(30);
    }
}

/// The destinations direct copies are writing to right now. Two drops of
/// the same name into one folder both found the name free; the one that
/// failed or was stopped then removed the tree the other one was writing.
static DIRECT: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct DirectCopy {
    path: PathBuf,
}

impl DirectCopy {
    fn new(dest: &Path) -> io::Result<Self> {
        match fs::symlink_metadata(dest) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "destination exists",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        // Reserve the name among our jobs. Other clients on a GVfs mount
        // can still write there, so the reservation never owns its contents.
        if !DIRECT
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(dest.to_path_buf())
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "another copy is writing to the destination",
            ));
        }
        Ok(Self {
            path: dest.to_path_buf(),
        })
    }
}

impl Drop for DirectCopy {
    fn drop(&mut self) {
        DIRECT
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.path);
    }
}

fn staging_pid(name: &str) -> Option<u32> {
    let (pid, number) = name.strip_prefix(".mimshel-transfer-")?.split_once('-')?;
    let pid: u32 = canonical_number(pid)?.try_into().ok()?;
    canonical_number(number)?;
    (pid > 0).then_some(pid)
}

fn canonical_number(number: &str) -> Option<u64> {
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: u64 = number.parse().ok()?;
    (value > 0 && value.to_string() == number).then_some(value)
}

const MARKER: &str = ".mimshel-operation";

// A look-alike name, owner and dead PID do not prove ownership. An operation
// has a random local journal entry and the matching ID inside its wrapper.
fn journal_dir(_path: &Path) -> io::Result<PathBuf> {
    #[cfg(test)]
    let dir = _path.parent().unwrap().join(".test-journal");
    #[cfg(not(test))]
    let dir = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .ok_or_else(|| io::Error::other("no transfer state directory"))?
        .join(mimshel_core::names::APP)
        .join("transfers");
    Ok(dir)
}

fn private_journal(dir: &Path, uid: u32) -> bool {
    dir.symlink_metadata()
        .is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
}

fn record(path: &Path, meta: &fs::Metadata) -> io::Result<String> {
    let parent = fs::metadata(
        path.parent()
            .ok_or_else(|| io::Error::other("missing parent"))?,
    )?;
    Ok(format!(
        "{} {} {} {} {}",
        parent.dev(),
        parent.ino(),
        meta.dev(),
        meta.ino(),
        path.file_name().unwrap_or_default().to_string_lossy()
    ))
}

fn register(path: &Path, meta: &fs::Metadata) -> io::Result<PathBuf> {
    use std::io::Write;
    let dir = journal_dir(path)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    if !private_journal(&dir, meta.uid()) {
        return Err(io::Error::other("transfer journal is not private"));
    }
    let mut entry = tempfile::Builder::new()
        .prefix("")
        .rand_bytes(24)
        .tempfile_in(dir)?;
    entry.write_all(record(path, meta)?.as_bytes())?;
    let id = entry.path().file_name().unwrap().as_encoded_bytes();
    fs::File::create_new(path.join(MARKER))?.write_all(id)?;
    Ok(entry.keep()?.1)
}

fn registered(path: &Path, meta: &fs::Metadata) -> Option<PathBuf> {
    let dir = journal_dir(path).ok()?;
    if !private_journal(&dir, meta.uid()) {
        return None;
    }
    let read = |file: &Path| {
        let m = file.symlink_metadata().ok()?;
        if !m.is_file() || m.uid() != meta.uid() || m.nlink() != 1 || m.len() > 256 {
            return None;
        }
        fs::read_to_string(file).ok()
    };
    let id = read(&path.join(MARKER))?;
    if id.len() != 24 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let entry = dir.join(id);
    (read(&entry)? == record(path, meta).ok()?).then_some(entry)
}

fn known_contents(path: &Path) -> bool {
    fs::read_dir(path).is_ok_and(|mut entries| {
        entries.all(|entry| entry.is_ok_and(|e| e.file_name() == MARKER || e.file_name() == "item"))
    })
}

fn cleanup_stale(parent: &Path) {
    // Read the effective user's proc directory ownership without unsafe or a
    // fallback to uid 0. If identity cannot be established, leave leftovers alone.
    if let Ok(meta) = fs::metadata("/proc/self") {
        cleanup_stale_owned(parent, meta.uid());
    }
}

fn cleanup_stale_owned(parent: &Path, uid: u32) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(staging_pid) else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() || meta.uid() != uid {
            continue;
        }
        // Permission errors or PID reuse are not evidence that the process died.
        if !fs::metadata(format!("/proc/{pid}")).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            continue;
        }
        // The process that made the folder is gone, but the copy it started
        // may still be writing here: that copy holds the folder's lock.
        let Ok(lock) = fs::File::open(&path) else {
            continue;
        };
        if lock.try_lock().is_err()
            || !lock
                .metadata()
                .is_ok_and(|m| (m.dev(), m.ino()) == (meta.dev(), meta.ino()))
        {
            continue;
        }
        let Some(journal) = registered(&path, &meta) else {
            eprintln!(
                "Оставлена неподтверждённая папка переноса {}",
                path.display()
            );
            continue;
        };
        let stale = Staging {
            journal: Some(journal),
            path,
            identity: (meta.dev(), meta.ino()),
            lock,
        };
        drop(stale);
    }
}

/// A private folder next to the destination that one item is copied into
/// before it is published by a rename. The folder is locked while in use:
/// the copy command gets the lock as its standard input, so the lock holds
/// for as long as that command runs — also after this process has died,
/// when the process number in the folder's name says nothing any more.
struct Staging {
    journal: Option<PathBuf>,
    path: PathBuf,
    identity: (u64, u64),
    lock: fs::File,
}

impl Staging {
    fn new(dest: &Path) -> io::Result<Self> {
        let parent = dest
            .parent()
            .ok_or_else(|| io::Error::other("no destination parent"))?;
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".mimshel-transfer-{}-{id}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => {
                    let meta = fs::symlink_metadata(&path)?;
                    let lock = fs::File::open(&path)?;
                    lock.try_lock()
                        .map_err(|_| io::Error::other("the new staging folder is locked"))?;
                    // On a read-only state directory live copies still work.
                    // Recovery will leave an unregistered wrapper alone.
                    let journal = register(&path, &meta)
                        .inspect_err(|e| {
                            eprintln!("Не записать журнал переноса {}: {e}", path.display());
                        })
                        .ok();
                    return Ok(Self {
                        journal,
                        path,
                        identity: (meta.dev(), meta.ino()),
                        lock,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // Never clean a replacement at the staging path. The parent is private,
        // created atomically with mode 0700, and contains only this item's copy.
        let Ok(meta) = self.path.symlink_metadata() else {
            return;
        };
        if (meta.dev(), meta.ino()) != self.identity
            || !meta.is_dir()
            || !known_contents(&self.path)
            || (self.journal.is_some() && registered(&self.path, &meta) != self.journal)
        {
            eprintln!(
                "Папка переноса изменилась, оставлена для проверки {}",
                self.path.display()
            );
            return;
        }
        // Never recursively remove the wrapper. A new sibling of item must
        // survive even if it appeared after the directory listing above.
        let cleanup = || -> io::Result<()> {
            let item = self.path.join("item");
            if item.is_symlink() || item.try_exists()? {
                cleanup_private(&item)?;
            }
            if let Some(journal) = &self.journal {
                fs::remove_file(self.path.join(MARKER))?;
                fs::remove_file(journal)?;
            }
            fs::remove_dir(&self.path)
        };
        if let Err(e) = cleanup() {
            eprintln!("Не удалить временную копию {}: {e}", self.path.display());
        }
    }
}

fn cleanup_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return fs::remove_file(path);
    }
    // cp -a may have copied read-only directories. Only change permissions
    // inside our private destination tree, never on source files or symlinks.
    fs::set_permissions(
        path,
        fs::Permissions::from_mode(meta.permissions().mode() | 0o700),
    )?;
    for entry in fs::read_dir(path)? {
        cleanup_private(&entry?.path())?;
    }
    fs::remove_dir(path)
}

fn remove_originals(root: &Path, expected: &Manifest) -> Result<(), CopyError> {
    remove_verified(root, expected).map_err(|reason| {
        // A bounded preview keeps even a huge tree usable in the error dialog.
        let remaining = manifest(root, &|| false)
            .map(|manifest| {
                manifest
                    .0
                    .into_keys()
                    .filter(|p| !p.as_os_str().is_empty())
                    .take(9)
                    .collect()
            })
            .unwrap_or_default();
        CopyError::Published { reason, remaining }
    })
}

fn remove_verified(root: &Path, expected: &Manifest) -> io::Result<()> {
    // Publishing may have taken time. Check the entire source before the
    // first unlink, then keep checking individual objects during removal.
    if manifest(root, &|| false)? != *expected {
        return Err(io::Error::other("source changed before removal"));
    }
    let mut unlinked = BTreeSet::new();
    // Children sort after their parent. Remove only inventoried entries and use
    // rmdir for directories, so a newly added file is never recursively deleted.
    for (relative, entry) in expected.0.iter().rev() {
        let path = if relative.as_os_str().is_empty() {
            root.to_path_buf()
        } else {
            root.join(relative)
        };
        let meta = fs::symlink_metadata(&path)?;
        let same = (meta.dev(), meta.ino()) == entry.identity;
        if !same
            || (entry.kind != 0
                && (meta.modified().ok() != entry.modified
                    || (entry.kind == 1 && meta.len() != entry.size)
                    // Unlinking another name for the same inode updates ctime.
                    || (!unlinked.contains(&entry.identity) && (meta.ctime(),meta.ctime_nsec()) != entry.changed)))
        {
            return Err(io::Error::other("source changed before removal"));
        }
        if entry.kind == 0 {
            fs::remove_dir(path)?;
        } else {
            fs::remove_file(path)?;
            if meta.nlink() > 1 {
                unlinked.insert(entry.identity);
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    identity: (u64, u64),
    kind: u8,
    size: u64,
    modified: Option<SystemTime>,
    changed: (i64, i64),
    links: u64,
    link: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
struct Manifest(BTreeMap<PathBuf, Entry>);

impl Manifest {
    fn amount(&self) -> Amount {
        self.0.values().fold(Amount::default(), |sum, entry| {
            sum.plus(Amount {
                bytes: if entry.kind == 1 { entry.size } else { 0 },
                files: u64::from(entry.kind != 0),
            })
        })
    }
}

fn cancelled(stop: &impl Fn() -> bool) -> io::Result<()> {
    if stop() {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "transfer stopped",
        ))
    } else {
        Ok(())
    }
}

fn manifest(root: &Path, stop: &impl Fn() -> bool) -> io::Result<Manifest> {
    let mut entries = BTreeMap::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        cancelled(stop)?;
        let path = if relative.as_os_str().is_empty() {
            root.to_path_buf()
        } else {
            root.join(&relative)
        };
        let meta = fs::symlink_metadata(&path)?;
        let kind = if meta.is_dir() {
            0
        } else if meta.is_file() {
            1
        } else if meta.is_symlink() {
            2
        } else {
            3
        };
        if kind == 0 {
            for entry in fs::read_dir(&path)? {
                cancelled(stop)?;
                pending.push(relative.join(entry?.file_name()));
            }
        }
        let link = if kind == 2 {
            Some(fs::read_link(&path)?)
        } else {
            None
        };
        entries.insert(
            relative,
            Entry {
                identity: (meta.dev(), meta.ino()),
                kind,
                size: if kind == 1 { meta.len() } else { 0 },
                modified: meta.modified().ok(),
                changed: (meta.ctime(), meta.ctime_nsec()),
                links: meta.nlink(),
                link,
            },
        );
    }
    Ok(Manifest(entries))
}

fn verify(
    src: &Path,
    dest: &Path,
    expected: &Manifest,
    direct: bool,
    stop: &impl Fn() -> bool,
) -> io::Result<()> {
    let actual = manifest(dest, stop)?;
    if actual.0.len() != expected.0.len()
        || !expected.0.iter().all(|(path, entry)| {
            actual.0.get(path).is_some_and(|a| {
                a.kind == entry.kind && a.size == entry.size && a.link == entry.link
            })
        })
    {
        return Err(io::Error::other("destination inventory differs"));
    }
    // A writer can keep both size and mtime. Compare the bytes for every
    // two-phase move and for direct copies (cp -n can silently skip a file).
    if !direct {
        // Local cp -a must preserve aliases. Devices need not support them.
        let mut links = BTreeMap::new();
        for (path, file) in &expected.0 {
            if file.kind == 1 && file.links > 1 {
                let copied = actual.0[path].identity;
                if *links.entry(file.identity).or_insert(copied) != copied {
                    return Err(io::Error::other("destination hard links differ"));
                }
            }
        }
    }
    verify_contents(src, dest, expected, &actual, stop)?;
    if manifest(dest, stop)? != actual {
        return Err(io::Error::other("destination changed during verification"));
    }
    if manifest(src, stop)? != *expected {
        return Err(io::Error::other("source changed during transfer"));
    }
    Ok(())
}

fn verify_contents(
    src: &Path,
    dest: &Path,
    expected: &Manifest,
    actual: &Manifest,
    stop: &impl Fn() -> bool,
) -> io::Result<()> {
    use std::io::Read;
    let mut compared = BTreeSet::new();
    let mut left = vec![0; 64 * 1024];
    let mut right = vec![0; left.len()];
    for (relative, entry) in &expected.0 {
        cancelled(stop)?;
        match entry.kind {
            0 | 2 => continue, // Directories and link targets already checked.
            1 => {}
            _ => return Err(io::Error::other("cannot verify special file on device")),
        }
        if entry.links > 1
            && actual.0[relative].links > 1
            && !compared.insert((entry.identity, actual.0[relative].identity))
        {
            continue;
        }
        let open = |root: &Path| {
            if relative.as_os_str().is_empty() {
                fs::File::open(root)
            } else {
                fs::File::open(root.join(relative))
            }
        };
        let (mut original, mut copied) = (open(src)?, open(dest)?);
        let unchanged = |file: &fs::File, entry: &Entry| -> io::Result<()> {
            let m = file.metadata()?;
            if !m.is_file()
                || (m.dev(), m.ino()) != entry.identity
                || m.len() != entry.size
                || m.modified().ok() != entry.modified
                || (m.ctime(), m.ctime_nsec()) != entry.changed
            {
                return Err(io::Error::other("file changed during verification"));
            }
            Ok(())
        };
        unchanged(&original, entry)?;
        unchanged(&copied, &actual.0[relative])?;
        let mut remaining = entry.size;
        while remaining != 0 {
            cancelled(stop)?;
            let n = remaining.min(left.len() as u64) as usize;
            original.read_exact(&mut left[..n])?;
            copied.read_exact(&mut right[..n])?;
            if left[..n] != right[..n] {
                return Err(io::Error::other("destination content differs"));
            }
            remaining -= n as u64;
        }
        unchanged(&original, entry)?;
        unchanged(&copied, &actual.0[relative])?;
    }
    Ok(())
}

fn measure(root: &Path, stop: &impl Fn() -> bool) -> Amount {
    let mut total = Amount::default();
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        if stop() {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    if stop() {
                        return total;
                    }
                    pending.push(entry.path());
                }
            }
        } else {
            total = total.plus(Amount {
                bytes: if meta.is_file() { meta.len() } else { 0 },
                files: 1,
            });
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("mimshel-progress-{}-{id}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn join(&self, path: &str) -> PathBuf {
            self.0.join(path)
        }
        fn staging(&self) -> Vec<PathBuf> {
            fs::read_dir(&self.0)
                .unwrap()
                .filter_map(|e| {
                    let path = e.unwrap().path();
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".mimshel-transfer-")
                        .then_some(path)
                })
                .collect()
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            cleanup_private(&self.0).unwrap();
        }
    }

    fn copy() -> Command {
        let mut cmd = Command::new("cp");
        cmd.args(["--no-clobber", "-T", "-a"]);
        cmd
    }

    #[test]
    fn separate_small_files_keep_contents_and_do_not_overwrite() {
        let temp = Temp::new();
        let pairs: Vec<_> = (0..12)
            .map(|i| {
                let file = temp.join(&format!("source-{i}"));
                fs::write(&file, [i; 500]).unwrap();
                (file, temp.join(&format!("copy-{i}")))
            })
            .collect();
        let mut job = Job::new(&pairs, false);
        job.count(&pairs);
        for (i, (src, dest)) in pairs.iter().enumerate() {
            job.item(src, dest);
            assert!(job.copy_item(&mut copy(), src, dest, i, false).unwrap());
            assert_eq!(fs::read(dest).unwrap(), fs::read(src).unwrap());
        }
        assert!(!publish(&pairs[1].0, &pairs[0].1).unwrap());
        assert_eq!(fs::read(&pairs[0].1).unwrap(), [0; 500]);
        assert!(pairs[1].0.exists());
        assert!(temp.staging().is_empty());
    }

    fn stopped_transfer(moving: bool, direct: bool) {
        let temp = Temp::new();
        let src = temp.join("DCIM");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("one"), "original one").unwrap();
        fs::write(src.join("sub/two"), "original two").unwrap();
        let before = manifest(&src, &|| false).unwrap();
        let dest = temp.join("destination");
        let existing = temp.join("existing");
        fs::write(&existing, "do not touch").unwrap();
        let finished = temp.join("finished");
        let first_src = temp.join("first");
        fs::write(&first_src, "finished item").unwrap();
        let pairs = vec![
            (first_src.clone(), finished.clone()),
            (src.clone(), dest.clone()),
        ];
        let mut job = Job::new(&pairs, moving);
        job.count(&pairs);
        assert!(
            job.copy_item(&mut copy(), &first_src, &finished, 0, moving)
                .unwrap()
        );
        let handle = job.handle.clone();
        let worker = std::thread::spawn(move || {
            let mut slow = Command::new("sh");
            // Shell builtins keep the fake child alive without descendants.
            slow.args([
                "-c",
                "mkdir -- \"$2\"; printf partial > \"$2/incomplete\"; while :; do :; done",
            ]);
            let result = job
                .copy_item_mode(&mut slow, &src, &dest, 1, moving, direct)
                .unwrap();
            assert!(job.stopped());
            result
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if temp.join("destination/incomplete").exists()
                || temp
                    .staging()
                    .iter()
                    .any(|p| p.join("item/incomplete").exists())
            {
                break;
            }
            assert!(Instant::now() < deadline, "fake copy did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        if direct {
            assert!(temp.staging().is_empty());
            assert_eq!(
                handle.state.lock().unwrap().active.as_ref(),
                Some(&temp.join("destination"))
            );
            while handle.snapshot().arrived.files < 2 {
                assert!(Instant::now() < deadline, "direct copy was not measured");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        handle.stop();
        assert!(!worker.join().unwrap());
        assert_eq!(manifest(&temp.join("DCIM"), &|| false).unwrap(), before);
        assert_eq!(fs::read_to_string(existing).unwrap(), "do not touch");
        assert_eq!(fs::read_to_string(finished).unwrap(), "finished item");
        assert_eq!(temp.join("destination/incomplete").exists(), direct);
        assert_eq!(temp.join("destination").exists(), direct);
        assert!(temp.staging().is_empty());
        assert_eq!(first_src.exists(), !moving);
    }

    #[test]
    fn stop_removes_only_current_private_copy() {
        stopped_transfer(false, false);
    }

    #[test]
    fn stopped_two_phase_move_preserves_all_current_sources() {
        // Force the cross-device path directly; both paths may be on one device.
        stopped_transfer(true, false);
    }

    #[test]
    fn successful_two_phase_move_verifies_and_removes_sources() {
        let temp = Temp::new();
        let src = temp.join("source");
        fs::create_dir_all(src.join("empty")).unwrap();
        fs::write(src.join("file"), "contents").unwrap();
        std::os::unix::fs::symlink("file", src.join("link")).unwrap();
        fs::hard_link(src.join("file"), src.join("alias")).unwrap();
        let dest = temp.join("destination");
        let pairs = vec![(src.clone(), dest.clone())];
        let mut job = Job::new(&pairs, true);
        job.count(&pairs);
        assert!(job.copy_item(&mut copy(), &src, &dest, 0, true).unwrap());
        assert!(!src.exists());
        assert_eq!(fs::read_to_string(dest.join("file")).unwrap(), "contents");
        assert_eq!(
            fs::read_link(dest.join("link")).unwrap(),
            PathBuf::from("file")
        );
        assert!(dest.join("empty").is_dir());
        assert_eq!(
            fs::metadata(dest.join("alias")).unwrap().ino(),
            fs::metadata(dest.join("file")).unwrap().ino()
        );
        assert!(temp.staging().is_empty());
    }

    #[test]
    fn failed_copy_keeps_source_and_cleans_partial() {
        let temp = Temp::new();
        let src = temp.join("source");
        let dest = temp.join("destination");
        fs::write(&src, "original").unwrap();
        let pairs = vec![(src.clone(), dest.clone())];
        let mut job = Job::new(&pairs, true);
        job.count(&pairs);
        let mut failure = Command::new("sh");
        failure.args(["-c", "printf partial > \"$2\"; exit 1"]);
        assert!(!job.copy_item(&mut failure, &src, &dest, 0, true).unwrap());
        assert_eq!(fs::read_to_string(src).unwrap(), "original");
        assert!(!dest.exists());
        assert!(temp.staging().is_empty());
    }

    #[test]
    fn verification_failure_never_removes_source() {
        let temp = Temp::new();
        let src = temp.join("source");
        let dest = temp.join("destination");
        fs::write(&src, "original").unwrap();
        let pairs = vec![(src.clone(), dest.clone())];
        let mut job = Job::new(&pairs, true);
        job.count(&pairs);
        let mut short = Command::new("sh");
        short.args(["-c", "printf x > \"$2\""]);
        assert!(job.copy_item(&mut short, &src, &dest, 0, true).is_err());
        assert_eq!(fs::read_to_string(src).unwrap(), "original");
        assert!(!dest.exists());
        assert!(temp.staging().is_empty());
    }

    #[test]
    fn concurrent_destination_is_preserved() {
        let temp = Temp::new();
        let src = temp.join("source");
        let dest = temp.join("destination");
        fs::write(&src, "original").unwrap();
        let pairs = vec![(src.clone(), dest.clone())];
        let mut job = Job::new(&pairs, true);
        job.count(&pairs);
        let mut racing = Command::new("sh");
        racing
            .args([
                "-c",
                "cp -a -- \"$1\" \"$2\"; printf rival > \"$RACE_DEST\"",
            ])
            .env("RACE_DEST", &dest);
        assert!(!job.copy_item(&mut racing, &src, &dest, 0, true).unwrap());
        assert_eq!(fs::read_to_string(src).unwrap(), "original");
        assert_eq!(fs::read_to_string(dest).unwrap(), "rival");
        assert!(temp.staging().is_empty());
    }

    #[test]
    fn removal_and_stop_are_serialized() {
        let temp = Temp::new();
        let pairs = vec![(temp.join("source"), temp.join("dest"))];
        let job = Job::new(&pairs, true);
        assert!(job.handle.commit(true));
        job.handle.stop();
        assert!(!job.stopped());
        assert_eq!(job.handle.snapshot().phase, Phase::Removing);
        let other = Job::new(&pairs, true);
        other.handle.stop();
        assert!(!other.handle.commit(true));
        assert_eq!(other.handle.snapshot().phase, Phase::Stopping);
    }

    #[test]
    fn counting_stops_and_symlinks_are_not_followed() {
        let temp = Temp::new();
        let src = temp.join("source");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("file"), "abc").unwrap();
        fs::create_dir(src.join("empty")).unwrap();
        std::os::unix::fs::symlink(".", src.join("loop")).unwrap();
        let inventory = manifest(&src, &|| false).unwrap();
        assert_eq!(inventory.amount(), Amount { bytes: 3, files: 2 });
        assert_eq!(
            manifest(&src, &|| true).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        let pairs = vec![(src.clone(), temp.join("dest"))];
        let mut job = Job::new(&pairs, false);
        job.handle.stop();
        job.count(&pairs);
        assert!(job.stopped());
        assert_eq!(job.handle.snapshot().phase, Phase::Stopping);
        assert!(temp.staging().is_empty());
    }
    #[test]
    fn cleanup_handles_readonly_directories_without_following_symlinks() {
        use std::os::unix::fs::PermissionsExt;
        let temp = Temp::new();
        let existing = temp.join("existing");
        fs::create_dir(&existing).unwrap();
        fs::write(existing.join("keep"), "untouched").unwrap();
        let mode = fs::metadata(&existing).unwrap().permissions().mode();
        let staging = Staging::new(&temp.join("destination")).unwrap();
        fs::create_dir(staging.path.join("item")).unwrap();
        fs::write(staging.path.join("item/partial"), "partial").unwrap();
        std::os::unix::fs::symlink(&existing, staging.path.join("item/external")).unwrap();
        fs::set_permissions(staging.path.join("item"), fs::Permissions::from_mode(0o500)).unwrap();
        drop(staging);
        assert!(temp.staging().is_empty());
        assert_eq!(
            fs::read_to_string(existing.join("keep")).unwrap(),
            "untouched"
        );
        assert_eq!(fs::metadata(existing).unwrap().permissions().mode(), mode);
    }

    #[test]
    fn source_changes_prevent_source_removal() {
        let temp = Temp::new();
        let src = temp.join("source");
        let dest = temp.join("destination");
        fs::write(&src, "original").unwrap();
        let pairs = vec![(src.clone(), dest.clone())];
        let mut job = Job::new(&pairs, true);
        job.count(&pairs);
        let mut changing = Command::new("sh");
        changing.args([
            "-c",
            "cp -a -- \"$1\" \"$2\"; printf changed-and-longer > \"$1\"",
        ]);
        assert!(job.copy_item(&mut changing, &src, &dest, 0, true).is_err());
        assert_eq!(fs::read_to_string(src).unwrap(), "changed-and-longer");
        assert!(!dest.exists());
        assert!(temp.staging().is_empty());
    }
    #[test]
    #[ignore = "manual timing, writes two temporary 128 MiB files"]
    fn measure_move_verification() {
        use std::io::Write;
        let temp = Temp::new();
        let src = temp.join("source");
        let dest = temp.join("destination");
        let mut file = fs::File::create(&src).unwrap();
        let chunk = vec![0x5a; 1024 * 1024];
        for _ in 0..128 {
            file.write_all(&chunk).unwrap();
        }
        drop(file);
        fs::copy(&src, &dest).unwrap();
        let source = manifest(&src, &|| false).unwrap();
        for _ in 0..3 {
            let start = Instant::now();
            verify(&src, &dest, &source, false, &|| false).unwrap();
            eprintln!("128 MiB, cached, comparison {:?}", start.elapsed());
        }
    }

    #[test]
    fn same_length_edit_with_restored_mtime_never_loses_the_source() {
        for direct in [true, false] {
            let temp = Temp::new();
            let src = temp.join("source");
            let dest = temp.join("destination");
            fs::write(&src, "aaaa").unwrap();
            let pairs = [(src.clone(), dest.clone())];
            let mut job = Job::new(&pairs, true);
            job.count(&pairs);
            let mut cmd = Command::new("sh");
            cmd.args([
                "-c",
                r#"set -e
                cp -a -- "$1" "$2"
                printf bbbb > "$1"
                touch -r "$2" "$1""#,
            ]);
            assert!(
                job.copy_item_mode(&mut cmd, &src, &dest, 0, true, direct)
                    .is_err()
            );
            assert_eq!(fs::read(&src).unwrap(), b"bbbb");
            assert_eq!(dest.exists(), direct);
        }
    }

    #[test]
    fn removal_keeps_files_added_after_verification() {
        let temp = Temp::new();
        let src = temp.join("source");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("copied"), "copied").unwrap();
        let inventory = manifest(&src, &|| false).unwrap();
        fs::write(src.join("new"), "not copied").unwrap();
        assert!(remove_originals(&src, &inventory).is_err());
        assert_eq!(fs::read_to_string(src.join("new")).unwrap(), "not copied");
        assert_eq!(fs::read(src.join("copied")).unwrap(), b"copied");
    }
    #[test]
    fn changed_after_publish_reports_both_versions_and_remaining_files() {
        let temp = Temp::new();
        let src = temp.join("source");
        let dest = temp.join("destination");
        fs::create_dir(&src).unwrap();
        for name in ["a", "z"] {
            fs::write(src.join(name), name).unwrap();
        }
        let inventory = manifest(&src, &|| false).unwrap();
        let stage = Staging::new(&dest).unwrap();
        let item = stage.path.join("item");
        assert!(
            copy()
                .arg("--")
                .arg(&src)
                .arg(&item)
                .status()
                .unwrap()
                .success()
        );
        verify(&src, &item, &inventory, false, &|| false).unwrap();
        assert!(publish(&item, &dest).unwrap());
        fs::write(src.join("a"), "latest").unwrap();
        let err = remove_originals(&src, &inventory).unwrap_err();
        let message =
            crate::desktop_files::copy_error(&src, &dest, err, mimshel_core::i18n::Language::Ru);
        for needle in ["source", "destination", "измен", "a, z"] {
            assert!(message.contains(needle), "{message}");
        }
        assert_eq!(fs::read(src.join("z")).unwrap(), b"z");
        assert_eq!(fs::read(src.join("a")).unwrap(), b"latest");
        assert_eq!(fs::read(dest.join("a")).unwrap(), b"a");
    }

    #[test]
    fn direct_copy_stop_leaves_the_partial_item_for_review() {
        stopped_transfer(false, true);
    }

    #[test]
    fn direct_move_stop_keeps_sources() {
        stopped_transfer(true, true);
    }

    #[test]
    fn direct_copy_and_move_need_no_staging_or_rename() {
        for moving in [false, true] {
            let temp = Temp::new();
            let src = temp.join("source");
            fs::create_dir(&src).unwrap();
            fs::write(src.join("photo"), "image data").unwrap();
            let dest = temp.join("destination");
            let pairs = vec![(src.clone(), dest.clone())];
            let mut job = Job::new(&pairs, moving);
            job.count(&pairs);
            let mut phone_copy = Command::new("sh");
            // Reject a staging path before executing the same cp -r command.
            phone_copy.args(["-c", "test \"$2\" = \"$EXPECTED_DEST\" || exit 1; exec cp --no-clobber -T -r -- \"$1\" \"$2\""])
                .env("EXPECTED_DEST", &dest);
            assert!(
                job.copy_item_mode(&mut phone_copy, &src, &dest, 0, moving, true)
                    .unwrap()
            );
            assert_eq!(
                fs::read_to_string(dest.join("photo")).unwrap(),
                "image data"
            );
            assert_eq!(src.exists(), !moving);
            assert!(temp.staging().is_empty());
        }
    }

    #[test]
    fn direct_copy_failure_and_failed_verification_keep_sources() {
        for succeeds in [false, true] {
            let temp = Temp::new();
            let src = temp.join("source");
            let dest = temp.join("destination");
            fs::write(&src, "original").unwrap();
            let pairs = vec![(src.clone(), dest.clone())];
            let mut job = Job::new(&pairs, true);
            job.count(&pairs);
            let mut command = Command::new("sh");
            command.args([
                "-c",
                if succeeds {
                    "printf x > \"$2\""
                } else {
                    "printf x > \"$2\"; exit 1"
                },
            ]);
            let result = job.copy_item_mode(&mut command, &src, &dest, 0, true, true);
            if succeeds {
                assert!(result.is_err());
            } else {
                assert!(!result.unwrap());
            }
            assert_eq!(fs::read_to_string(src).unwrap(), "original");
            assert_eq!(fs::read(dest).unwrap(), b"x");
            assert!(temp.staging().is_empty());
        }
    }

    #[test]
    fn a_skipped_same_size_file_never_commits_a_direct_transfer() {
        for dir in [false, true] {
            for moving in [false, true] {
                let temp = Temp::new();
                let src = temp.join("source");
                let dest = temp.join("destination");
                let mut cmd = Command::new("sh");
                let (from, to) = if dir {
                    fs::create_dir(&src).unwrap();
                    fs::write(src.join("other"), b"keep me").unwrap();
                    cmd.args(["-c", r#"mkdir "$2" && printf BBBB > "$2/file" && exec cp --no-clobber -T -r -- "$1" "$2""#]);
                    (src.join("file"), dest.join("file"))
                } else {
                    cmd.args([
                        "-c",
                        r#"printf BBBB > "$2" && exec cp --no-clobber -T -r -- "$1" "$2""#,
                    ]);
                    (src.clone(), dest.clone())
                };
                fs::write(&from, b"AAAA").unwrap();
                let pairs = [(src.clone(), dest.clone())];
                let mut job = Job::new(&pairs, moving);
                job.count(&pairs);
                assert!(
                    !job.copy_item_mode(&mut cmd, &src, &dest, 0, moving, true)
                        .unwrap_or(false)
                );
                assert_eq!(fs::read(from).unwrap(), b"AAAA");
                assert_eq!(fs::read(to).unwrap(), b"BBBB");
                if dir {
                    assert_eq!(fs::read(src.join("other")).unwrap(), b"keep me");
                }
            }
        }
    }

    #[test]
    fn direct_copy_rejects_existing_destination() {
        let temp = Temp::new();
        let src = temp.join("source");
        let dest = temp.join("destination");
        fs::write(&src, "source").unwrap();
        fs::write(&dest, "existing").unwrap();
        let pairs = vec![(src.clone(), dest.clone())];
        let mut job = Job::new(&pairs, true);
        job.count(&pairs);
        assert!(
            matches!(job.copy_item_mode(&mut copy(), &src, &dest, 0, true, true),
            Err(CopyError::Io(e)) if e.kind()==io::ErrorKind::AlreadyExists)
        );
        assert_eq!(fs::read_to_string(src).unwrap(), "source");
        assert_eq!(fs::read_to_string(dest).unwrap(), "existing");
    }

    #[test]
    fn poisoned_state_still_supports_snapshot_counting_and_stop() {
        let temp = Temp::new();
        let src = temp.join("source");
        fs::write(&src, "data").unwrap();
        let dest = temp.join("destination");
        let pairs = vec![(src.clone(), dest.clone())];
        let mut job = Job::new(&pairs, false);
        let handle = job.handle.clone();
        assert!(
            mimshel_core::crash::catch(|| {
                let _guard = handle.state.lock().unwrap();
                panic!("deliberately poison test state");
            })
            .is_err()
        );
        assert!(handle.state.is_poisoned());
        job.count(&pairs);
        job.item(&src, &dest);
        assert_eq!(handle.snapshot().total, Some(Amount { bytes: 4, files: 1 }));
        handle.stop();
        assert!(job.stopped());
        assert!(!handle.commit(false));
        drop(job);
        assert_eq!(handle.snapshot().phase, Phase::Done);
    }

    #[test]
    fn staging_name_requires_the_exact_generated_pattern() {
        assert_eq!(staging_pid(".mimshel-transfer-123-456"), Some(123));
        for name in [
            "mimshel-transfer-123-456",
            ".mimshel-transfer-123-456-old",
            ".mimshel-transfer-123-456.txt",
            ".mimshel-transfer--456",
            ".mimshel-transfer-123-",
            ".mimshel-transfer-0-1",
            ".mimshel-transfer-123-0",
            ".mimshel-transfer-00123-1",
            ".mimshel-transfer-123-+1",
            ".mimshel-transfer-123-１",
            ".mimshel-transfer-4294967296-1",
        ] {
            assert_eq!(staging_pid(name), None, "{name}");
        }
    }

    #[test]
    fn cleanup_skips_lookalikes_even_with_exact_names_and_a_dead_owner() {
        let temp = Temp::new();
        let dead_pid = u32::MAX;
        assert!(!Path::new(&format!("/proc/{dead_pid}")).exists());
        let stale = temp.join(&format!(".mimshel-transfer-{dead_pid}-1"));
        fs::create_dir(&stale).unwrap();
        fs::write(stale.join("partial"), "old partial").unwrap();
        let live = temp.join(&format!(".mimshel-transfer-{}-123456", std::process::id()));
        fs::create_dir(&live).unwrap();
        fs::write(live.join("active"), "active").unwrap();
        let lookalike = temp.join(&format!(".mimshel-transfer-{dead_pid}-2-backup"));
        fs::create_dir(&lookalike).unwrap();
        let file = temp.join(&format!(".mimshel-transfer-{dead_pid}-3"));
        fs::write(&file, "ordinary file").unwrap();
        let external = temp.join("external");
        fs::create_dir(&external).unwrap();
        fs::write(external.join("keep"), "keep").unwrap();
        let link = temp.join(&format!(".mimshel-transfer-{dead_pid}-4"));
        std::os::unix::fs::symlink(&external, &link).unwrap();
        std::os::unix::fs::symlink(&external, stale.join("external")).unwrap();
        let uid = fs::metadata("/proc/self").unwrap().uid();
        // Force the ownership mismatch without requiring chown privileges.
        cleanup_stale_owned(&temp.0, uid.checked_add(1).unwrap());
        assert!(stale.exists());
        cleanup_stale(&temp.0);
        let new = Staging::new(&temp.join("destination")).unwrap();
        assert_eq!(fs::read(stale.join("partial")).unwrap(), b"old partial");
        assert!(new.path.is_dir());
        assert_eq!(fs::read_to_string(live.join("active")).unwrap(), "active");
        assert!(lookalike.is_dir());
        assert_eq!(fs::read_to_string(file).unwrap(), "ordinary file");
        assert!(fs::symlink_metadata(link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(external.join("keep")).unwrap(), "keep");
        drop(new);
        assert!(live.exists());
    }

    #[test]
    fn cleanup_requires_both_records_and_no_unknown_siblings() {
        let temp = Temp::new();
        let stale = temp.join(".mimshel-transfer-4294967295-8");
        fs::create_dir(&stale).unwrap();
        let journal = register(&stale, &stale.symlink_metadata().unwrap()).unwrap();
        let item = stale.join("item");
        fs::write(&item, "partial").unwrap();
        fs::write(stale.join("notes"), "personal").unwrap();
        cleanup_stale(&temp.0);
        assert!(item.exists() && stale.join("notes").exists());
        fs::remove_file(stale.join("notes")).unwrap();
        let id = fs::read(stale.join(MARKER)).unwrap();
        fs::write(stale.join(MARKER), "wrong").unwrap();
        cleanup_stale(&temp.0);
        assert!(item.exists());
        fs::write(stale.join(MARKER), id).unwrap();
        fs::remove_file(journal).unwrap();
        cleanup_stale(&temp.0);
        assert!(item.exists());
    }

    #[test]
    fn a_dead_transfers_folder_is_left_while_its_copy_still_writes() {
        let temp = Temp::new();
        let dead_pid = u32::MAX;
        let orphan = temp.join(&format!(".mimshel-transfer-{dead_pid}-7"));
        fs::create_dir(&orphan).unwrap();
        register(&orphan, &orphan.symlink_metadata().unwrap()).unwrap();
        fs::write(orphan.join("item"), "being written").unwrap();
        // The copy the dead service started: it holds the folder's lock.
        let held = fs::File::open(&orphan).unwrap();
        held.try_lock().unwrap();
        cleanup_stale(&temp.0);
        assert_eq!(
            fs::read_to_string(orphan.join("item")).unwrap(),
            "being written"
        );
        // The copy has ended: the leftovers go.
        drop(held);
        // A concurrent test can briefly inherit the lock between fork
        // and exec. Cleanup deliberately skips any still-locked directory.
        for _ in 0..50 {
            cleanup_stale(&temp.0);
            if !orphan.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!orphan.exists());
    }

    #[test]
    fn the_copy_gets_the_staging_lock_and_leftovers_are_cleared_once_per_folder() {
        let temp = Temp::new();
        let dead_pid = u32::MAX;
        let pairs: Vec<(PathBuf, PathBuf)> = ["a", "b"]
            .iter()
            .map(|name| {
                let src = temp.join(&format!("src-{name}"));
                fs::write(&src, name).unwrap();
                (src, temp.join(&format!("dest-{name}")))
            })
            .collect();
        let mut job = Job::new(&pairs, false);
        job.count(&pairs);
        let stale = temp.join(&format!(".mimshel-transfer-{dead_pid}-1"));
        fs::create_dir(&stale).unwrap();
        register(&stale, &stale.symlink_metadata().unwrap()).unwrap();
        // The command's standard input must be its own staging folder.
        let checked = || {
            let mut cmd = Command::new("sh");
            cmd.args([
                "-c",
                "test \"$(readlink /proc/$$/fd/0)\" = \"$(dirname -- \"$2\")\" || exit 1; \
                 exec cp --no-clobber -T -a -- \"$1\" \"$2\"",
            ]);
            cmd
        };
        let (src, dest) = &pairs[0];
        assert!(job.copy_item(&mut checked(), src, dest, 0, false).unwrap());
        assert_eq!(fs::read_to_string(dest).unwrap(), "a");
        assert!(!stale.exists(), "leftovers go before the first item");
        // A folder that turns up later is not looked for again by this job.
        fs::create_dir(&stale).unwrap();
        let (src, dest) = &pairs[1];
        assert!(job.copy_item(&mut checked(), src, dest, 1, false).unwrap());
        assert!(stale.exists());
        fs::remove_dir(&stale).unwrap();
        assert!(temp.staging().is_empty());
    }

    #[test]
    fn a_second_direct_copy_to_the_same_name_does_not_touch_the_first() {
        let temp = Temp::new();
        let dest = temp.join("destination");
        let first = DirectCopy::new(&dest).unwrap();
        assert_eq!(
            DirectCopy::new(&dest).err().map(|e| e.kind()),
            Some(io::ErrorKind::AlreadyExists)
        );
        // An independent file manager publishes its own directory after our
        // reservation. Releasing the reservation must preserve that directory.
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("photo"), "other client").unwrap();
        drop(first);
        assert_eq!(fs::read(dest.join("photo")).unwrap(), b"other client");
        fs::rename(&dest, temp.join("saved")).unwrap();
        let again = DirectCopy::new(&dest).unwrap();
        drop(again);
    }

    #[test]
    fn the_wrapped_command_keeps_arguments_and_environment() {
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "test \"$1\" = 'two words' && test \"$MARK\" = set",
            "sh",
        ])
        .arg("two words")
        .env("MARK", "set");
        assert!(dying_with_us(&cmd).status().unwrap().success());
    }
}
