use once_cell::sync::{Lazy, OnceCell};
use parking_lot::RwLock;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use platform_dirs::AppDirs;
use std::path::PathBuf;

#[macro_use]
extern crate log;

pub mod time;

pub mod audio;
pub mod commands;
pub mod config;
pub mod db;
pub mod i18n;

#[cfg(feature = "jarvis_app")]
pub mod listener;

pub mod recorder;

#[cfg(feature = "jarvis_app")]
pub mod stt;

#[cfg(feature = "intent")]
pub mod intent;

#[cfg(feature = "jarvis_app")]
pub mod slots;

pub mod models;

// re-exported from models/
pub use models::vosk_models;
pub use models::gliner_models;

#[cfg(feature = "jarvis_app")]
pub mod audio_processing;

#[cfg(feature = "jarvis_app")]
pub mod ipc;

pub mod voices;

#[cfg(feature = "tts")]
pub mod tts;

pub mod audio_buffer;

#[cfg(feature = "lua")]
pub mod lua;

// shared statics
// pub static APP_DIR: Lazy<PathBuf> = Lazy::new(|| std::env::current_dir().unwrap());
pub static APP_DIR: Lazy<PathBuf> = Lazy::new(|| {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap())
});
pub static SOUND_DIR: Lazy<PathBuf> = Lazy::new(|| APP_DIR.clone().join(config::SOUND_PATH));
pub static APP_DIRS: OnceCell<AppDirs> = OnceCell::new();
pub static APP_CONFIG_DIR: OnceCell<PathBuf> = OnceCell::new();
pub static APP_LOG_DIR: OnceCell<PathBuf> = OnceCell::new();
pub static DB: OnceCell<Arc<RwLock<db::structs::Settings>>> = OnceCell::new();
// current commands list, swappable at runtime (see `commands_list` / `set_commands_list`)
pub static COMMANDS_LIST: Lazy<RwLock<Arc<Vec<JCommandsList>>>> =
    Lazy::new(|| RwLock::new(Arc::new(Vec::new())));

// snapshot of the current commands list (cheap Arc clone, safe to hold across a reload)
pub fn commands_list() -> Arc<Vec<JCommandsList>> {
    COMMANDS_LIST.read().clone()
}

// replace the current commands list (used on startup and on reload)
pub fn set_commands_list(commands: Vec<JCommandsList>) {
    *COMMANDS_LIST.write() = Arc::new(commands);
}

// voice input muted (set from the GUI). lives in core so IPC can report it to new clients.
static MUTED: AtomicBool = AtomicBool::new(false);

pub fn is_muted() -> bool {
    MUTED.load(Ordering::SeqCst)
}

// returns the previous value
pub fn set_muted(muted: bool) -> bool {
    MUTED.swap(muted, Ordering::SeqCst)
}

// re-exports
pub use commands::JCommandsList;
pub use config::structs::*;
pub use db::structs::Settings;
pub use db::SettingsManager;

// use crate::commands::{JComandsList, JCommand};