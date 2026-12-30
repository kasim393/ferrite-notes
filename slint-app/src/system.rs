//! The few things that need the operating system: opening files and folders, the Downloads
//! folder, and keeping to one running copy per data folder.

use std::fs::File;
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use rusqlite::Connection;

use crate::error::AppResult;
use crate::export;

pub const PHONE: bool = false;

/// Opens a folder in the file manager, or a file in the app that handles it.
pub fn open(path: &Path) -> io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = Command::new(program).arg(path).spawn()?;
    // Waited for elsewhere, so it leaves no zombie process behind on Linux and macOS.
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn downloads() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join("Downloads")).filter(|d| d.is_dir())
}

/// Saves the PDF in `folder` and opens it. Returns the folder's name.
pub fn share_pdf(folder: &Path, stem: &str, bytes: &[u8]) -> AppResult<String> {
    let path = export::unused_path(folder, stem, "pdf");
    std::fs::write(&path, bytes)?;
    open(&path)?;
    Ok(folder.file_name().unwrap_or_default().to_string_lossy().into())
}

/// Returns where the zip was saved.
pub fn export(conn: &Connection, folder: &Path) -> AppResult<String> {
    Ok(export::export_zip(conn, folder)?.to_string_lossy().into())
}

/// Held for as long as the app runs; the system lets go of the lock when it ends.
pub struct OnlyCopy {
    _lock: File,
}

/// `None` when this folder's app is already running: it has been asked to come to the front.
/// `show` runs on another thread each time a second copy is started.
pub fn only_copy(data_dir: &Path, show: fn()) -> io::Result<Option<OnlyCopy>> {
    let port_file = data_dir.join("running.port");
    let lock = File::create(data_dir.join("running.lock"))?;
    if lock.try_lock().is_err() {
        // The other copy may still be starting and not have written its port yet.
        for _ in 0..20 {
            let port = std::fs::read_to_string(&port_file).ok().and_then(|p| p.trim().parse().ok());
            if let Some(port) = port {
                let address = (Ipv4Addr::LOCALHOST, port).into();
                if TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_ok() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        return Ok(None);
    }
    // Only this computer can connect, and connecting does nothing but show the window.
    if let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        if let Ok(address) = listener.local_addr() {
            let _ = std::fs::write(&port_file, address.port().to_string());
            std::thread::spawn(move || {
                for connection in listener.incoming() {
                    if connection.is_ok() {
                        show();
                    }
                }
            });
        }
    }
    Ok(Some(OnlyCopy { _lock: lock }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SHOWN: AtomicU32 = AtomicU32::new(0);

    #[test]
    fn second_copy_wakes_the_first() {
        let dir = std::env::temp_dir().join(format!("ferrite-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let show: fn() = || {
            SHOWN.fetch_add(1, Ordering::SeqCst);
        };
        let first = only_copy(&dir, show).unwrap();
        assert!(first.is_some());
        assert!(only_copy(&dir, show).unwrap().is_none());
        for _ in 0..100 {
            if SHOWN.load(Ordering::SeqCst) == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(SHOWN.load(Ordering::SeqCst), 1);
        drop(first);
        assert!(only_copy(&dir, show).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
