//! Linux XDG autostart (`~/.config/autostart/dev.untype.Untype.desktop`).

use crate::paths;
use anyhow::Result;
use std::fs;

pub fn is_enabled() -> bool {
    paths::autostart_desktop_path().exists()
}

pub fn set_enabled(enabled: bool) -> Result<()> {
    let path = paths::autostart_desktop_path();
    if enabled {
        paths::ensure_parent(&path)?;
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.to_str().map(String::from))
            .unwrap_or_else(|| "untype".to_string());
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Untype\n\
             Comment=Offline speech-to-text dictation\n\
             Exec={exe} --autostart\n\
             Icon=dev.untype.Untype\n\
             X-GNOME-Autostart-enabled=true\n\
             StartupNotify=false\n"
        );
        fs::write(&path, content)?;
    } else if path.exists() {
        fs::remove_file(&path)?;
    }
    Ok(())
}

/// Upgrade an existing autostart `.desktop` entry written by older versions
/// (`--start-hidden`) to `--autostart` so the `start_hidden` setting controls
/// login behavior while manual launches always open the window.
pub fn migrate_legacy_entry() {
    let path = paths::autostart_desktop_path();
    let Ok(content) = fs::read_to_string(&path) else {
        return;
    };
    if content.contains("--start-hidden") {
        let updated = content.replace("--start-hidden", "--autostart");
        let _ = fs::write(&path, updated);
    }
}
