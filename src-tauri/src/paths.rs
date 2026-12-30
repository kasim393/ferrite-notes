use std::fs;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

use crate::error::{AppError, AppResult};

/// Folder the app was launched from. For an AppImage this is the folder
/// holding the `.AppImage` file, not its temporary mount point.
fn exe_dir() -> Option<PathBuf> {
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        return Path::new(&appimage).parent().map(Path::to_path_buf);
    }
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// `Some(<exe_dir>/data)` when a `portable` marker file sits next to the app.
/// `portable.txt` counts too: Windows hides extensions, so a marker made with
/// "New → Text Document" is easy to get wrong.
pub fn portable_dir() -> Option<PathBuf> {
    let dir = exe_dir()?;
    ["portable", "portable.txt"]
        .iter()
        .any(|marker| dir.join(marker).is_file())
        .then(|| dir.join("data"))
}

/// Short name for a portable data folder, the same on every start however the folder
/// was reached (letter case, links). It starts with a letter, as D-Bus names must.
#[cfg(desktop)]
pub fn folder_id(data_dir: &Path) -> String {
    // The data folder may not exist yet on the first start; the app's folder does.
    let app_dir = data_dir.parent().unwrap_or(data_dir);
    let real = fs::canonicalize(app_dir).unwrap_or_else(|_| app_dir.to_path_buf());
    // FNV-1a: tiny, and unlike std's hasher it never changes between Rust versions.
    let hash = real
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("p{hash:016x}")
}

/// Where exports go: next to the app in portable mode, else the Downloads folder.
pub fn export_dir(app: &AppHandle, data_dir: &Path) -> PathBuf {
    if portable_dir().is_some() {
        if let Some(dir) = exe_dir() {
            return dir;
        }
    }
    app.path().download_dir().unwrap_or_else(|_| data_dir.to_path_buf())
}

pub fn data_dir(app: &AppHandle) -> AppResult<PathBuf> {
    let dir = match portable_dir() {
        Some(dir) => dir,
        None => app
            .path()
            .app_data_dir()
            .map_err(|e| AppError::Other(format!("Cannot find app data folder: {e}")))?,
    };
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[cfg(all(test, desktop))]
mod tests {
    use super::*;

    #[test]
    fn folder_id_is_per_folder() {
        let root = std::env::temp_dir().join(format!("ferrite-folder-id-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();

        let id = folder_id(&a.join("data"));
        assert!(id.starts_with('p') && id.len() == 17);
        assert_ne!(id, folder_id(&b.join("data")));
        // Same folder by another path, and still the same once `data` exists.
        assert_eq!(id, folder_id(&b.join("..").join("a").join("data")));
        fs::create_dir_all(a.join("data")).unwrap();
        assert_eq!(id, folder_id(&a.join("data")));
        #[cfg(windows)]
        assert_eq!(id, folder_id(&root.join("A").join("data")));

        fs::remove_dir_all(&root).unwrap();
    }
}
