//! Pluggable overlay window host abstraction (`OverlayHost`).
//!
//! - On GNOME Wayland, `extensions/untype-shell` adopts the window via
//!   `Meta.WaylandClient` and sets `Meta.WindowType.DOCK` before map.
//! - On KDE Plasma Wayland, Hyprland, Sway, Niri, and COSMIC, `LayerShellHost`
//!   anchors the window directly via `zwlr_layer_shell_v1`.
//! - Future X11 support (`--features x11`) can drop in a third impl here cleanly.

#[cfg(feature = "layer-shell")]
pub mod layer_shell;

use gtk4 as gtk;
use gtk4::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostMode {
    Auto,
    Gnome,
    LayerShell,
}

pub trait OverlayHost {
    /// One-time setup before first map (e.g. initialize layer-shell role).
    fn install(&self, window: &gtk::ApplicationWindow);

    /// Switch top vs bottom edge anchor dynamically when `OverlayPosition` changes.
    fn set_anchor_top(&self, _window: &gtk::ApplicationWindow, _top: bool) {}

    /// Hook invoked right before re-mapping the overlay after idle.
    fn before_map(&self, _window: &gtk::ApplicationWindow) {}
}

/// No-op in-process host used under GNOME Wayland where `untype-shell`
/// handles DOCK-typing, monitor targeting, Overview lifting, and positioning.
pub struct GnomeExtensionHost;

impl OverlayHost for GnomeExtensionHost {
    fn install(&self, window: &gtk::ApplicationWindow) {
        // Realize unmapped so GTK/GPU initialization completes before first dictation.
        WidgetExt::realize(window);
    }
}

pub fn create_host(mode: HostMode) -> Box<dyn OverlayHost> {
    let want_layer_shell = match mode {
        HostMode::Gnome => false,
        HostMode::LayerShell => true,
        HostMode::Auto => {
            let desktop = std::env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_default()
                .to_ascii_lowercase();
            let is_gnome = desktop.contains("gnome");
            #[cfg(feature = "layer-shell")]
            {
                !is_gnome && layer_shell::supported()
            }
            #[cfg(not(feature = "layer-shell"))]
            {
                let _ = is_gnome;
                false
            }
        }
    };

    if want_layer_shell {
        #[cfg(feature = "layer-shell")]
        if layer_shell::supported() {
            log::info!("untype-hud using gtk4-layer-shell overlay host");
            return Box::new(layer_shell::LayerShellHost::new());
        }
        log::warn!("layer-shell requested but compositor does not support zwlr_layer_shell_v1; falling back");
    }

    log::info!("untype-hud using external/GNOME Shell extension overlay host");
    Box::new(GnomeExtensionHost)
}
