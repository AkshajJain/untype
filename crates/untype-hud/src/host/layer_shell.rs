//! `zwlr_layer_shell_v1` overlay host (adapted from canonical/myna
//! `client/myna-hud/src/host/layer_shell.rs`, adding Top/Bottom anchor switching).

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::Cell;

use super::OverlayHost;

pub const NAMESPACE: &str = "untype-hud";
pub const EDGE_MARGIN: i32 = 24;

pub fn supported() -> bool {
    gtk4_layer_shell::is_supported()
}

pub struct LayerShellHost {
    anchored_top: Cell<bool>,
}

impl LayerShellHost {
    pub fn new() -> Self {
        Self {
            anchored_top: Cell::new(false),
        }
    }

    fn apply_anchor(&self, window: &gtk::ApplicationWindow, top: bool) {
        self.anchored_top.set(top);
        window.set_anchor(Edge::Top, top);
        window.set_anchor(Edge::Bottom, !top);
        window.set_margin(Edge::Top, if top { EDGE_MARGIN } else { 0 });
        window.set_margin(Edge::Bottom, if top { 0 } else { EDGE_MARGIN });
    }
}

impl OverlayHost for LayerShellHost {
    fn install(&self, window: &gtk::ApplicationWindow) {
        window.init_layer_shell();
        window.set_namespace(Some(NAMESPACE));
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(0);
        self.apply_anchor(window, false);
        WidgetExt::realize(window);
    }

    fn set_anchor_top(&self, window: &gtk::ApplicationWindow, top: bool) {
        if self.anchored_top.get() != top {
            self.apply_anchor(window, top);
        }
    }
}
