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
             Exec={exe} --start-hidden\n\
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
