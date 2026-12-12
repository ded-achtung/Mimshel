//! Disk calls that may never answer. A network share whose server is gone
//! (NFS, SMB) keeps `stat` waiting for minutes or for ever; done on the
//! thread that draws, that froze the whole shell — and the guard only sees
//! a process that is alive. [`within`] waits for an answer only so long.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// How long a quick question to the disk (is it a folder? which disk is
/// it on?) may take before the answer is "unknown".
pub const QUICK: Duration = Duration::from_millis(400);

/// Calls still waiting for a disk. Each holds a thread; a disk that stays
/// silent must not collect them without end.
static WAITING: AtomicUsize = AtomicUsize::new(0);
const MOST_WAITING: usize = 8;

/// Run `call` on its own thread and wait for its answer up to `limit`.
/// `None` — no answer in time: the call goes on by itself and its result is
/// dropped, so `call` must be safe to finish late. Also `None` at once when
/// [`MOST_WAITING`] earlier calls are still waiting.
pub fn within<T: Send + 'static>(
    limit: Duration,
    call: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    within_counted(&WAITING, limit, call)
}

fn within_counted<T: Send + 'static>(
    waiting: &'static AtomicUsize,
    limit: Duration,
    call: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if waiting.fetch_add(1, Ordering::SeqCst) >= MOST_WAITING {
        waiting.fetch_sub(1, Ordering::SeqCst);
        return None;
    }
    let (tx, rx) = mpsc::channel();
    let started = std::thread::Builder::new()
        .name("disk".into())
        .spawn(move || {
            let answer = call();
            waiting.fetch_sub(1, Ordering::SeqCst);
            let _ = tx.send(answer);
        });
    if started.is_err() {
        waiting.fetch_sub(1, Ordering::SeqCst);
        return None;
    }
    rx.recv_timeout(limit).ok()
}

/// A file is revealed in its parent; keep the entry name even for symlinks.
pub struct Address {
    pub dir: std::path::PathBuf,
    pub file: Option<std::path::PathBuf>,
}

pub fn resolve_address(path: std::path::PathBuf) -> Result<Address, std::io::ErrorKind> {
    use std::{
        fs,
        io::{self, ErrorKind},
    };
    within(QUICK, move || -> io::Result<Address> {
        let entry = fs::symlink_metadata(&path)?;
        let directory = if entry.is_symlink() {
            match fs::metadata(&path) {
                Ok(target) => target.is_dir(),
                Err(e) if e.kind() == ErrorKind::NotFound => false,
                Err(e) => return Err(e),
            }
        } else {
            entry.is_dir()
        };
        let parent = if directory {
            path.as_path()
        } else {
            path.parent().ok_or(ErrorKind::NotFound)?
        };
        let dir = parent.canonicalize()?;
        // Both listing and traversal must be possible, including on an ACL mount.
        fs::read_dir(&dir)?;
        fs::metadata(dir.join("."))?;
        let file = if directory {
            None
        } else {
            Some(dir.join(path.file_name().ok_or(ErrorKind::NotFound)?))
        };
        Ok(Address { dir, file })
    })
    .ok_or(ErrorKind::TimedOut)?
    .map_err(|e| e.kind())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_in_time_comes_back() {
        static WAITING: AtomicUsize = AtomicUsize::new(0);
        assert_eq!(within_counted(&WAITING, QUICK, || 7), Some(7));
        // The helper thread has finished or is about to: nothing is held.
        for _ in 0..100 {
            if WAITING.load(Ordering::SeqCst) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(WAITING.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_silent_disk_is_given_up_on_and_does_not_collect_threads() {
        static WAITING: AtomicUsize = AtomicUsize::new(0);
        let (release, gate) = mpsc::channel::<()>();
        let gate = std::sync::Arc::new(std::sync::Mutex::new(gate));
        let short = Duration::from_millis(20);
        let silent = |gate: &std::sync::Arc<std::sync::Mutex<mpsc::Receiver<()>>>| {
            let gate = gate.clone();
            move || {
                // Like a `stat` on a dead share: no answer until released.
                let _ = gate.lock().unwrap().recv();
            }
        };
        let began = std::time::Instant::now();
        for _ in 0..MOST_WAITING {
            assert_eq!(within_counted(&WAITING, short, silent(&gate)), None);
        }
        assert_eq!(WAITING.load(Ordering::SeqCst), MOST_WAITING);
        // The next question is not even asked.
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = asked.clone();
        assert_eq!(
            within_counted(&WAITING, Duration::from_secs(5), move || {
                flag.store(true, Ordering::SeqCst)
            }),
            None
        );
        assert!(!asked.load(Ordering::SeqCst));
        assert!(began.elapsed() < Duration::from_secs(3));
        // The disk answers again: the waiting calls end and questions work.
        drop(release);
        for _ in 0..200 {
            if WAITING.load(Ordering::SeqCst) == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(WAITING.load(Ordering::SeqCst), 0);
        assert_eq!(within_counted(&WAITING, QUICK, || 1), Some(1));
    }
}
