//! Pause only Wallpaper Animator sessions while a foreground window is full screen.
//! The child watches a pipe so an unexpected daemon exit also resumes playback.
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

#[derive(Default)]
pub struct Controller {
    child: Option<Child>,
    active: bool,
}
impl Controller {
    pub fn update(&mut self, fullscreen: bool) {
        if self.active == fullscreen {
            return;
        }
        if self.child.is_none() && fullscreen {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            let Ok(child) = Command::new(exe)
                .arg("--wallpaper-control")
                .stdin(Stdio::piped())
                .spawn()
            else {
                return;
            };
            self.child = Some(child);
        }
        let Some(child) = self.child.as_mut() else {
            return;
        };
        if child
            .stdin
            .as_mut()
            .is_some_and(|p| p.write_all(&[u8::from(fullscreen)]).is_ok())
        {
            self.active = fullscreen;
        } else {
            self.active = false;
            if let Some(mut old) = self.child.take() {
                old.stdin.take();
                std::thread::spawn(move || {
                    let _ = old.wait();
                });
            }
        }
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            child.stdin.take();
            let _ = child.wait();
        }
    }
}

fn wallpaper_name(name: &str) -> bool {
    let Some((helper, window)) = name
        .strip_prefix("wa-helper-")
        .and_then(|s| s.strip_suffix(".sock"))
        .and_then(|s| s.split_once(".lifeline."))
    else {
        return false;
    };
    let Some((pid, index)) = helper.split_once('-') else {
        return false;
    };
    [pid, index, window]
        .iter()
        .all(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
}

fn owned_socket(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(wallpaper_name)
        && path.symlink_metadata().is_ok_and(|m| {
            m.file_type().is_socket() && m.uid() == rustix::process::geteuid().as_raw()
        })
}

struct Paused(UnixStream);
impl Drop for Paused {
    fn drop(&mut self) {
        let _ = self
            .0
            .write_all(b"{\"command\":[\"set_property\",\"pause\",false]}\n");
    }
}
fn pause(mut socket: UnixStream) -> Option<Paused> {
    let limit = Some(Duration::from_millis(250));
    socket.set_write_timeout(limit).ok()?;
    socket.set_read_timeout(limit).ok()?;
    socket
        .write_all(b"{\"command\":[\"get_property\",\"pause\"],\"request_id\":43}\n")
        .ok()?;
    let mut reader = BufReader::new((&socket).take(4096));
    let mut line = String::new();
    for _ in 0..4 {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let compact = line.replace([' ', '\t'], "");
        if !compact.contains("\"request_id\":43") {
            continue;
        }
        if !compact.contains("\"error\":\"success\"") || !compact.contains("\"data\":false") {
            return None;
        }
        socket
            .write_all(b"{\"command\":[\"set_property\",\"pause\",true]}\n")
            .ok()?;
        return Some(Paused(socket));
    }
    None
}

pub fn worker() {
    let mut held = Vec::new();
    let mut input = std::io::stdin().lock();
    let mut byte = [0];
    while input.read_exact(&mut byte).is_ok() {
        if byte[0] == 0 {
            held.clear();
            continue;
        }
        if byte[0] != 1 || !held.is_empty() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir("/tmp") else {
            continue;
        };
        for path in entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| owned_socket(p))
            .take(8)
        {
            if let Some(guard) = UnixStream::connect(&path).ok().and_then(pause) {
                held.push(guard)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_wallpaper_animator() {
        assert!(wallpaper_name("wa-helper-3605-0.lifeline.35651591.sock"));
        assert!(!wallpaper_name("mpv.sock"));
        assert!(!wallpaper_name("wa-helper-x-0.lifeline.12.sock"));
    }
    #[test]
    fn resumes_only_our_pauses() {
        for already in [true, false] {
            let (mut client, server) = UnixStream::pair().unwrap();
            writeln!(
                client,
                "{{\"data\":{already},\"request_id\":43,\"error\":\"success\"}}"
            )
            .unwrap();
            let guard = pause(server);
            assert_eq!(guard.is_some(), !already);
            drop(guard);
            let mut messages = String::new();
            client.read_to_string(&mut messages).unwrap();
            assert_eq!(
                messages.matches("set_property").count(),
                if already { 0 } else { 2 }
            );
            if !already {
                assert!(messages.ends_with("\"pause\",false]}\n"))
            }
        }
    }
}
