//! In-app System Diagnostics (inspired by WhisPaste & Myna).
//!
//! Checks microphone availability, `transcribe-cpp` GPU/CPU compute devices,
//! `untype-shell` GNOME Shell extension status, GNOME shortcut binding, IBus
//! daemon reachability, and clipboard/paste fallback tools.

use crate::context::{AppHandle, Manager};
use crate::managers::transcription::{self, TranscriptionManager};
use crate::paths;
use crate::shortcut;
use crate::utils;
use serde::{Deserialize, Serialize};
use std::process::Command;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warning,
    Error,
    Info,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiagnosticItem {
    pub id: String,
    pub label: String,
    pub status: CheckStatus,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiagnosticsReport {
    pub session_summary: String,
    pub items: Vec<DiagnosticItem>,
}

pub fn run_diagnostics(app: &AppHandle) -> DiagnosticsReport {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "Unknown".into());
    let session = if utils::is_wayland() { "Wayland" } else { "X11" };
    let session_summary = format!("{desktop} ({session})");

    let items = vec![
        check_microphone(),
        check_compute_devices(app),
        check_gnome_extension(),
        check_shortcut(),
        check_ibus(),
        check_clipboard_fallback(),
    ];

    DiagnosticsReport {
        session_summary,
        items,
    }
}

fn check_microphone() -> DiagnosticItem {
    match handy_recorder::list_input_devices() {
        Ok(devs) if !devs.is_empty() => DiagnosticItem {
            id: "microphone".into(),
            label: "Microphone".into(),
            status: CheckStatus::Ok,
            detail: format!("{} input device(s) detected", devs.len()),
        },
        Ok(_) => DiagnosticItem {
            id: "microphone".into(),
            label: "Microphone".into(),
            status: CheckStatus::Error,
            detail: "No microphone input devices found".into(),
        },
        Err(e) => DiagnosticItem {
            id: "microphone".into(),
            label: "Microphone".into(),
            status: CheckStatus::Error,
            detail: format!("Audio probe failed: {e}"),
        },
    }
}

fn check_compute_devices(app: &AppHandle) -> DiagnosticItem {
    if let Some(tm) = app.try_state::<Arc<TranscriptionManager>>() {
        match transcription::describe_compute_devices(&tm) {
            Ok(lines) if !lines.is_empty() => DiagnosticItem {
                id: "compute".into(),
                label: "Transcription Engine (transcribe-cpp)".into(),
                status: CheckStatus::Ok,
                detail: lines.join(" · "),
            },
            Ok(_) => DiagnosticItem {
                id: "compute".into(),
                label: "Transcription Engine (transcribe-cpp)".into(),
                status: CheckStatus::Warning,
                detail: "No compute devices reported".into(),
            },
            Err(e) => DiagnosticItem {
                id: "compute".into(),
                label: "Transcription Engine (transcribe-cpp)".into(),
                status: CheckStatus::Warning,
                detail: format!("Could not enumerate devices: {e}"),
            },
        }
    } else {
        DiagnosticItem {
            id: "compute".into(),
            label: "Transcription Engine".into(),
            status: CheckStatus::Info,
            detail: "Not initialized".into(),
        }
    }
}

pub fn is_gnome_extension_installed() -> bool {
    paths::extension_user_dir().join("metadata.json").exists()
        || std::path::Path::new("/usr/share/gnome-shell/extensions/untype-shell@untype.dev/metadata.json")
            .exists()
}

pub fn is_gnome_extension_enabled() -> bool {
    Command::new("gnome-extensions")
        .args(["info", "untype-shell@untype.dev"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            s.contains("State: ENABLED") || s.contains("State: ACTIVE") || s.contains("Enabled: Yes")
        })
        .unwrap_or(false)
}

/// Install `extensions/untype-shell` into `~/.local/share/gnome-shell/extensions/`
/// and enable it via `gnome-extensions enable`.
pub fn install_and_enable_gnome_extension() -> Result<String, String> {
    let dest = paths::extension_user_dir();
    let src_candidates = [
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extensions/untype-shell"),
        std::path::PathBuf::from("/usr/share/untype/untype-shell"),
        paths::data_dir_path().join("untype-shell"),
    ];
    let src = src_candidates
        .iter()
        .find(|p| p.join("metadata.json").exists())
        .ok_or_else(|| "Could not find untype-shell extension source files".to_string())?;

    std::fs::create_dir_all(&dest)
        .map_err(|e| format!("Failed to create extension dir {}: {e}", dest.display()))?;
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.ends_with(".js") || name == "metadata.json" {
            std::fs::copy(&path, dest.join(name))
                .map_err(|e| format!("Failed to copy {name}: {e}"))?;
        }
    }

    let status = Command::new("gnome-extensions")
        .args(["enable", "untype-shell@untype.dev"])
        .output();
    match status {
        Ok(o) if o.status.success() => Ok(
            "Extension installed and enabled. If this is the first install on Wayland, log out and log back in once so GNOME Shell loads it."
                .to_string(),
        ),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            Ok(format!(
                "Extension files installed to {}. Log out and log back in, then run `gnome-extensions enable untype-shell@untype.dev` ({err}).",
                dest.display()
            ))
        }
        Err(_) => Ok(format!(
            "Extension files installed to {}. Log out and log back in, then enable `untype-shell@untype.dev`.",
            dest.display()
        )),
    }
}

fn check_gnome_extension() -> DiagnosticItem {
    if !utils::is_gnome_wayland() {
        return DiagnosticItem {
            id: "overlay".into(),
            label: "Overlay Host".into(),
            status: CheckStatus::Ok,
            detail: "Non-GNOME session — untype-hud uses gtk4-layer-shell".into(),
        };
    }
    if is_gnome_extension_enabled() {
        DiagnosticItem {
            id: "overlay".into(),
            label: "GNOME Shell Overlay Extension".into(),
            status: CheckStatus::Ok,
            detail: "untype-shell@untype.dev is installed and enabled".into(),
        }
    } else if is_gnome_extension_installed() {
        DiagnosticItem {
            id: "overlay".into(),
            label: "GNOME Shell Overlay Extension".into(),
            status: CheckStatus::Warning,
            detail: "Installed, but not enabled yet (enable or re-login)".into(),
        }
    } else {
        DiagnosticItem {
            id: "overlay".into(),
            label: "GNOME Shell Overlay Extension".into(),
            status: CheckStatus::Warning,
            detail: "Not installed — install from General/Onboarding for focus-safe overlay".into(),
        }
    }
}

fn check_shortcut() -> DiagnosticItem {
    if let Some(binding) = shortcut::read_gnome_binding(false) {
        DiagnosticItem {
            id: "shortcut".into(),
            label: "Global Shortcut".into(),
            status: CheckStatus::Ok,
            detail: format!("GNOME custom shortcut bound to {binding}"),
        }
    } else if shortcut::gnome_shortcuts_supported() {
        DiagnosticItem {
            id: "shortcut".into(),
            label: "Global Shortcut".into(),
            status: CheckStatus::Warning,
            detail: "Not bound in GNOME Keyboard Settings yet".into(),
        }
    } else {
        DiagnosticItem {
            id: "shortcut".into(),
            label: "Global Shortcut".into(),
            status: CheckStatus::Info,
            detail: format!("Bind `{}` in your desktop settings", shortcut::toggle_command_string(false)),
        }
    }
}

fn check_ibus() -> DiagnosticItem {
    let ibus_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .map(|d| d.join("ibus/bus"));
    let has_bus = ibus_dir
        .as_ref()
        .and_then(|d| std::fs::read_dir(d).ok())
        .map(|mut it| it.next().is_some())
        .unwrap_or(false);
    if has_bus {
        DiagnosticItem {
            id: "ibus".into(),
            label: "IBus Native Injection".into(),
            status: CheckStatus::Ok,
            detail: "IBus daemon bus detected (zero-clipboard injection ready)".into(),
        }
    } else {
        DiagnosticItem {
            id: "ibus".into(),
            label: "IBus Native Injection".into(),
            status: CheckStatus::Warning,
            detail: "IBus bus not found — will fall back to clipboard/paste".into(),
        }
    }
}

fn check_clipboard_fallback() -> DiagnosticItem {
    let has_wl_copy = which("wl-copy");
    let has_ydotool = which("ydotool");
    let has_dotool = which("dotool");
    let has_wtype = which("wtype");
    let has_xdotool = which("xdotool");

    let mut found = Vec::new();
    if has_wl_copy {
        found.push("wl-copy");
    }
    if has_ydotool {
        found.push("ydotool");
    }
    if has_dotool {
        found.push("dotool");
    }
    if has_wtype {
        found.push("wtype");
    }
    if has_xdotool {
        found.push("xdotool");
    }

    if !found.is_empty() {
        DiagnosticItem {
            id: "fallback_tools".into(),
            label: "Clipboard / Keystroke Fallback".into(),
            status: CheckStatus::Ok,
            detail: format!("Available: {}", found.join(", ")),
        }
    } else {
        DiagnosticItem {
            id: "fallback_tools".into(),
            label: "Clipboard / Keystroke Fallback".into(),
            status: CheckStatus::Warning,
            detail: "Install wl-clipboard + ydotool (or dotool) for Electron/XWayland fallback"
                .into(),
        }
    }
}

fn which(tool: &str) -> bool {
    Command::new("which")
        .arg(tool)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
