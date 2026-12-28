//! Forward page names to this user's settings window on the same display.
//! A datagram is one name. There are no commands, arguments or file paths.
use super::Msg;
use std::io;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

fn path() -> io::Result<PathBuf> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    std::env::var_os("DISPLAY").hash(&mut hash);
    std::env::var_os("WAYLAND_DISPLAY").hash(&mut hash);
    Ok(crate::ipc::socket_path()?.with_file_name(format!("settings-{:x}.sock", hash.finish())))
}

pub(super) fn forward(page: &str) -> io::Result<()> {
    let socket = UnixDatagram::unbound()?;
    socket.set_nonblocking(true)?;
    socket.send_to(page.as_bytes(), path()?)?;
    Ok(())
}

pub(super) struct Listener(PathBuf);

impl Listener {
    pub(super) fn start(tx: Sender<Msg>) -> io::Result<Self> {
        let path = path()?;
        // A crash leaves the socket behind. Only replace a dead socket in
        // the private runtime directory verified by ipc::socket_path.
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_socket())
            && let Err(e) = UnixDatagram::unbound()?.connect(&path)
            && e.kind() == io::ErrorKind::ConnectionRefused
        {
            std::fs::remove_file(&path)?;
        }
        let socket = UnixDatagram::bind(&path)?;
        std::thread::spawn(move || {
            let mut buf = [0u8; 65];
            while let Ok(n) = socket.recv(&mut buf) {
                if n < buf.len()
                    && let Ok(page) = std::str::from_utf8(&buf[..n])
                    && tx.send(Msg::Page(page.to_owned())).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self(path))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
