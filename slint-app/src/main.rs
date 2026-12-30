//! Ferrite Notes with a native Slint interface: an experiment to compare with the
//! Tauri app. The database, search, sync, export and settings are the Tauri app's own
//! source files, so only the interface differs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[path = "../../src-tauri/src/backup.rs"]
mod backup;
#[path = "../../src-tauri/src/db.rs"]
mod db;
#[path = "../../src-tauri/src/error.rs"]
mod error;
#[path = "../../src-tauri/src/export.rs"]
mod export;
#[path = "../../src-tauri/src/notes.rs"]
mod notes;
#[path = "../../src-tauri/src/settings.rs"]
mod settings;
#[path = "../../src-tauri/src/sync.rs"]
mod sync;
#[path = "../../src-tauri/src/util.rs"]
mod util;

mod code;
mod diagram;
mod doc;
mod editor;
mod pdf;
mod pictures;
mod preview;
mod system;
mod themes;
mod ui;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::Connection;

use error::{AppError, AppResult};
use settings::Settings;
use sync::{Sync, SyncConfig, SyncStatus};

slint::include_modules!();

const TRASH_MAX_AGE_MS: i64 = 30 * util::DAY_MS;

pub struct AppState {
    db: Mutex<Connection>,
    settings: Mutex<Settings>,
    sync: Sync,
    data_dir: PathBuf,
    portable: bool,
}

impl AppState {
    fn conn(&self) -> AppResult<MutexGuard<'_, Connection>> {
        self.db.lock().map_err(|_| AppError::Other("Database is unavailable".into()))
    }

    fn settings(&self) -> AppResult<MutexGuard<'_, Settings>> {
        self.settings.lock().map_err(|_| AppError::Other("Settings are unavailable".into()))
    }

    fn sync_config(&self) -> Option<SyncConfig> {
        self.settings().ok()?.sync_config()
    }

    fn sync_on(&self) -> bool {
        self.sync_config().is_some()
    }
}

#[derive(Clone)]
struct Host(Arc<AppState>);

impl sync::Host for Host {
    fn state(&self) -> &AppState {
        &self.0
    }
    fn sync_status(&self, status: &SyncStatus) {
        let status = status.clone();
        let _ = slint::invoke_from_event_loop(move || ui::with(|u| u.show_sync(&status)));
    }
    fn notes_changed(&self, ids: &[String]) {
        let ids = ids.to_vec();
        let _ = slint::invoke_from_event_loop(move || ui::with(|u| u.remote_changes(&ids)));
    }
}

/// Portable (a `portable` file next to the exe) or this experiment's own folder: never
/// the installed Tauri app's notes.
fn data_dir() -> AppResult<(PathBuf, bool)> {
    let exe = std::env::current_exe()?;
    let here = exe.parent().map(PathBuf::from).unwrap_or_default();
    let portable = ["portable", "portable.txt"].iter().any(|m| here.join(m).is_file());
    let dir = if portable {
        here.join("data")
    } else {
        ["APPDATA", "XDG_DATA_HOME", "HOME"]
            .iter()
            .find_map(std::env::var_os)
            .map(|base| PathBuf::from(base).join("com.ferritenotes.slint"))
            .ok_or_else(|| AppError::Other("Cannot find a folder for the notes".into()))?
    };
    std::fs::create_dir_all(&dir)?;
    Ok((dir, portable))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some(diagram::ARGUMENT) {
        diagram::draw_and_end(&args.next().unwrap_or_default());
    }

    // TLS for sync uses rustls with the small `ring` crypto backend.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let (data_dir, portable) = data_dir()?;
    // Starting the app again only brings the running copy's window to the front.
    let _only_copy = match system::only_copy(&data_dir, || {
        let _ = slint::invoke_from_event_loop(|| ui::with(|u| u.come_to_front()));
    }) {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => return Ok(()),
        Err(e) => {
            eprintln!("Can't check for another running copy: {e}");
            None
        }
    };
    let settings = settings::load(&data_dir.join("settings.json"));
    let sync_on = settings.sync_config().is_some();
    let db_path = data_dir.join("notes.db");
    let conn = db::open(&db_path)?;
    notes::purge_old_trash(&conn, TRASH_MAX_AGE_MS, sync_on)?;
    notes::clean_up_purged(&conn, sync_on)?;
    {
        let dir = data_dir.clone();
        std::thread::spawn(move || {
            if let Err(e) = backup::run_daily(&db_path, &dir) {
                eprintln!("Daily backup failed: {e}");
            }
        });
    }

    let (sync, triggers) = Sync::new();
    let state = Arc::new(AppState {
        db: Mutex::new(conn),
        settings: Mutex::new(settings),
        sync,
        data_dir,
        portable,
    });

    let backend = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into());
    // Without a system frame, Windows leaves out the shadow and rounded corners too.
    #[cfg(windows)]
    let backend = {
        use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
        backend.with_winit_window_attributes_hook(|a| a.with_undecorated_shadow(true))
    };
    backend.select()?;
    let window = AppWindow::new()?;
    ui::start(&window, state.clone())?;

    std::thread::spawn(move || {
        match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt.block_on(sync::run_loop(Host(state), triggers)),
            Err(e) => eprintln!("Sync can't start: {e}"),
        }
    });

    slint::ComponentHandle::run(&window)?;
    Ok(())
}
