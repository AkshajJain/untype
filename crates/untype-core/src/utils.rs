//! Core utility helpers (adapted from Handy's Linux `utils.rs`).

use crate::context::{AppHandle, Manager};
use crate::managers::audio::AudioRecordingManager;
use crate::managers::transcription::TranscriptionManager;
use crate::shortcut;
use crate::TranscriptionCoordinator;
use log::info;
use std::sync::Arc;

pub use crate::inject::clipboard::*;
pub use crate::overlay::*;
pub use crate::tray::*;

pub fn redact_text(text: &str) -> &str {
    if cfg!(debug_assertions) {
        text
    } else {
        "[REDACTED]"
    }
}

pub fn is_windows_x64_emulated_on_arm64() -> bool {
    false
}

pub fn foreground_window_is_elevated() -> bool {
    false
}

pub fn cancel_current_operation(app: &AppHandle) {
    info!("Initiating operation cancellation...");

    shortcut::unregister_cancel_shortcut(app);

    let audio_manager = app.state::<Arc<AudioRecordingManager>>();
    let recording_was_active = audio_manager.is_recording();
    audio_manager.cancel_recording();

    let tm = app.state::<Arc<TranscriptionManager>>();
    tm.cancel_stream();
    tm.cancel_transcription();

    set_tray_state(app, crate::tray::TrayIconState::Idle);
    hide_recording_overlay(app);

    tm.maybe_unload_immediately("cancellation");

    if let Some(coordinator) = app.try_state::<TranscriptionCoordinator>() {
        coordinator.notify_cancel(recording_was_active);
    }

    info!("Operation cancellation completed - returned to idle state");
}

pub fn is_wayland() -> bool {
    std::env::var("WAYLAND_DISPLAY").is_ok()
        || std::env::var("XDG_SESSION_TYPE")
            .map(|v| v.to_lowercase() == "wayland")
            .unwrap_or(false)
}

pub fn is_kde_plasma() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .map(|v| v.to_uppercase().contains("KDE"))
        .unwrap_or(false)
        || std::env::var("KDE_SESSION_VERSION").is_ok()
}

pub fn is_kde_wayland() -> bool {
    is_wayland() && is_kde_plasma()
}

pub fn is_gnome() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .map(|v| v.to_uppercase().contains("GNOME"))
        .unwrap_or(false)
}

pub fn is_gnome_wayland() -> bool {
    is_wayland() && is_gnome()
}

pub fn env_flag_enabled(name: &str) -> bool {
    match std::env::var(name) {
        Ok(v) => !matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "" | "0" | "false" | "no" | "off"
        ),
        Err(_) => false,
    }
}

static GAMESCOPE_WSI_DISABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn disable_gamescope_wsi_layer() {
    if std::env::var_os("DISABLE_GAMESCOPE_WSI").is_none() {
        std::env::set_var("DISABLE_GAMESCOPE_WSI", "1");
        GAMESCOPE_WSI_DISABLED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub fn gamescope_wsi_disabled_by_handy() -> bool {
    GAMESCOPE_WSI_DISABLED.load(std::sync::atomic::Ordering::Relaxed)
}

pub mod helpers {
    pub mod clamshell {
        pub fn is_clamshell() -> Result<bool, String> {
            Ok(false)
        }
    }
}
