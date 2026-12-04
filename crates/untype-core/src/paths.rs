//! XDG directory resolution and resource lookup for Untype.
//!
//! Also provides `portable`-compatible helper signatures so ported Handy
//! managers resolve `~/.local/share/untype` and `~/.local/state/untype/logs`
//! with minimal diffs.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::context::{AppContext, ContextError};

static DATA_DIR_OVERRIDE: OnceLock<Option<PathBuf>> = OnceLock::new();
static CONFIG_DIR_OVERRIDE: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Override config and data directories (used in integration tests).
pub fn set_test_dirs(config: PathBuf, data: PathBuf) {
    let _ = CONFIG_DIR_OVERRIDE.set(Some(config));
    let _ = DATA_DIR_OVERRIDE.set(Some(data));
}

pub fn config_dir() -> PathBuf {
    if let Some(Some(p)) = CONFIG_DIR_OVERRIDE.get() {
        return p.clone();
    }
    if let Some(env) = std::env::var_os("UNTYPE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(env);
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("untype");
    }
    home_dir().join(".config").join("untype")
}

pub fn data_dir_path() -> PathBuf {
    if let Some(Some(p)) = DATA_DIR_OVERRIDE.get() {
        return p.clone();
    }
    if let Some(env) = std::env::var_os("UNTYPE_DATA_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(env);
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("untype");
    }
    home_dir().join(".local").join("share").join("untype")
}

pub fn log_dir_path() -> PathBuf {
    if let Some(Some(p)) = DATA_DIR_OVERRIDE.get() {
        return p.join("logs");
    }
    if let Some(xdg) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("untype").join("logs");
    }
    home_dir()
        .join(".local")
        .join("state")
        .join("untype")
        .join("logs")
}

pub fn settings_file_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn autostart_desktop_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg)
            .join("autostart")
            .join("dev.untype.Untype.desktop");
    }
    home_dir()
        .join(".config")
        .join("autostart")
        .join("dev.untype.Untype.desktop")
}

pub fn extension_user_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg)
            .join("gnome-shell")
            .join("extensions")
            .join("untype-shell@untype.dev");
    }
    home_dir()
        .join(".local")
        .join("share")
        .join("gnome-shell")
        .join("extensions")
        .join("untype-shell@untype.dev")
}

/// Locate a bundled resource (e.g. `resources/models/silero-vad-v6.2-F32.gguf`
/// or `resources/marimba_start.wav`). Strips Handy's legacy `resources/` prefix
/// automatically and searches installed + dev `data/` directories.
pub fn resolve_resource(relative: &str) -> Result<PathBuf, ContextError> {
    let trimmed = relative
        .strip_prefix("resources/")
        .unwrap_or(relative);

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(env_dir) = std::env::var_os("UNTYPE_RESOURCE_DIR").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(env_dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            candidates.push(bin_dir.join("../share/untype"));
            candidates.push(bin_dir.join("data"));
            // Cargo target/{debug,release}/untype -> repo root data/
            candidates.push(bin_dir.join("../../data"));
            candidates.push(bin_dir.join("../../../data"));
        }
    }
    candidates.push(home_dir().join(".local/share/untype"));
    candidates.push(PathBuf::from("/usr/share/untype"));
    candidates.push(PathBuf::from("/usr/local/share/untype"));
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data"));

    for base in &candidates {
        for rel in [
            PathBuf::from(trimmed),
            PathBuf::from("sounds").join(trimmed),
            PathBuf::from("models").join(trimmed),
        ] {
            let full = base.join(&rel);
            if full.exists() {
                return Ok(full);
            }
        }
    }

    // Fallback to the primary dev/install path so callers get a descriptive path.
    Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data")
        .join(trimmed))
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

// --- Handy `portable` compatibility helpers ---

pub fn init() {}

pub fn is_portable() -> bool {
    false
}

pub fn data_dir() -> Option<&'static PathBuf> {
    None
}

pub fn previous_hf_home() -> Option<&'static PathBuf> {
    None
}

pub fn app_data_dir(app: &AppContext) -> Result<PathBuf, ContextError> {
    let dir = app.data_dir_override().unwrap_or_else(data_dir_path);
    let _ = std::fs::create_dir_all(&dir);
    Ok(dir)
}

pub fn app_log_dir(app: &AppContext) -> Result<PathBuf, ContextError> {
    let dir = app
        .data_dir_override()
        .map(|d| d.join("logs"))
        .unwrap_or_else(log_dir_path);
    let _ = std::fs::create_dir_all(&dir);
    Ok(dir)
}

pub fn resolve_app_data(app: &AppContext, relative: &str) -> Result<PathBuf, ContextError> {
    Ok(app_data_dir(app)?.join(relative))
}

pub fn ensure_parent(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}
