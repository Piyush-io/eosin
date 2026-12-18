//! The channel between a running viewer and its clients, one per user.
//!
//! - macOS and Linux: a Unix socket in a folder only this user can enter (0700), the socket
//!   itself 0600, as darkline's agent socket is.
//! - Windows: a named pipe whose name carries the user's name.
//!
//! `WSI_CONTROL` names another socket path (or pipe name on Windows); a socket placed in an
//! existing folder leaves that folder as it is.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A connection: `&Conn` reads and writes, so one connection serves both ways.
#[cfg(unix)]
pub type Conn = std::os::unix::net::UnixStream;
#[cfg(windows)]
pub type Conn = interprocess::local_socket::Stream;

/// Where the channel is, for messages.
pub fn describe() -> String {
    imp::address().to_string_lossy().into_owned()
}

/// Whether this process opened the channel, so only its owner takes it down.
static OWNED: AtomicBool = AtomicBool::new(false);

/// Opens the channel for a viewer. Fails when another viewer already listens.
pub fn listen() -> io::Result<Listener> {
    let l = imp::listen()?;
    OWNED.store(true, Ordering::SeqCst);
    Ok(Listener(l))
}

/// Takes the channel down as the viewer quits, if this viewer opened it.
pub fn release() {
    if OWNED.swap(false, Ordering::SeqCst) {
        imp::release();
    }
}

/// Connects to the running viewer; a read waits at most `timeout`.
pub fn connect(timeout: Duration) -> io::Result<Conn> {
    imp::connect(timeout)
}

pub struct Listener(imp::Inner);

impl Listener {
    /// Waits for the next client.
    pub fn accept(&self) -> io::Result<Conn> {
        imp::accept(&self.0)
    }
}

#[cfg(unix)]
mod imp {
    use super::Conn;
    use std::ffi::OsString;
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::time::Duration;

    pub type Inner = UnixListener;

    fn default_path() -> PathBuf {
        wsi_places::data_root().join("control").join("control.sock")
    }

    fn path() -> PathBuf {
        std::env::var_os("WSI_CONTROL").filter(|p| !p.is_empty()).map(PathBuf::from).unwrap_or_else(default_path)
    }

    pub fn address() -> OsString {
        path().into_os_string()
    }

    pub fn listen() -> io::Result<UnixListener> {
        let path = path();
        let dir = path.parent().ok_or_else(|| io::Error::other("no folder for the socket"))?;
        // Only a folder that is the viewer's (its own, or one it makes) is closed to others.
        if !dir.exists() || path == default_path() {
            std::fs::create_dir_all(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        if path.exists() {
            // A live viewer answers: leave it be. A dead one's socket is stale: replace it.
            if UnixStream::connect(&path).is_ok() {
                return Err(io::Error::other("another viewer is listening"));
            }
            std::fs::remove_file(&path)?;
        }
        let l = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(l)
    }

    pub fn accept(l: &UnixListener) -> io::Result<Conn> {
        l.accept().map(|(c, _)| c)
    }

    pub fn release() {
        let _ = std::fs::remove_file(path());
    }

    pub fn connect(timeout: Duration) -> io::Result<Conn> {
        let c = UnixStream::connect(path())?;
        c.set_read_timeout(Some(timeout))?;
        Ok(c)
    }
}

#[cfg(windows)]
mod imp {
    use super::Conn;
    use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Name, prelude::*};
    use std::ffi::OsString;
    use std::io;
    use std::time::Duration;

    pub type Inner = interprocess::local_socket::Listener;

    /// The pipe's name: `WSI_CONTROL`, else one per user.
    fn name_text() -> String {
        std::env::var("WSI_CONTROL").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| {
            let user = std::env::var("USERNAME").unwrap_or_default();
            format!("eosin-control-{user}")
        })
    }

    fn name() -> io::Result<Name<'static>> {
        OsString::from(name_text()).to_ns_name::<GenericNamespaced>()
    }

    pub fn address() -> OsString {
        format!(r"\\.\pipe\{}", name_text()).into()
    }

    pub fn listen() -> io::Result<Inner> {
        // Creating a pipe that exists fails, so a second viewer leaves the first one be.
        ListenerOptions::new().name(name()?).create_sync().map_err(|e| match e.kind() {
            io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied => io::Error::other("another viewer is listening"),
            _ => e,
        })
    }

    pub fn accept(l: &Inner) -> io::Result<Conn> {
        l.accept()
    }

    /// A pipe goes away with the last handle to it.
    pub fn release() {}

    pub fn connect(timeout: Duration) -> io::Result<Conn> {
        let c = Conn::connect(name()?)?;
        c.set_recv_timeout(Some(timeout))?;
        Ok(c)
    }
}
