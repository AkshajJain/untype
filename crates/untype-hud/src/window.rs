//! Focus-safe, click-through transparent overlay window (adapted from
//! canonical/myna `client/myna-hud/src/window.rs`).
//!
//! Uses a plain `gtk::ApplicationWindow` (never `adw::ApplicationWindow`, which
//! enforces a 200 px minimum height), disables focus, sets an empty Cairo
//! surface input region on map, and smoothly fades before unmapping.

use gtk4 as gtk;
use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use crate::dbus_client::HudState;
use crate::host::OverlayHost;
use crate::pill::{HudPill, PILL_MIN_HEIGHT, PILL_MIN_WIDTH};

const FADE_MS: u64 = 100;
const FADE_HIDDEN_CLASS: &str = "untype-hud-fade-hidden";

pub struct HudWindow {
    window: gtk::ApplicationWindow,
    pill: Rc<HudPill>,
    host: Box<dyn OverlayHost>,
    pending_hidden: Cell<bool>,
}

impl HudWindow {
    pub fn new(app: &adw::Application, host: Box<dyn OverlayHost>) -> Rc<Self> {
        let pill = HudPill::new();

        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .resizable(false)
            .decorated(false)
            .build();
        window.add_css_class("untype-hud-window");
        window.set_default_size(PILL_MIN_WIDTH, PILL_MIN_HEIGHT);
        window.set_can_focus(false);

        let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        holder.set_size_request(PILL_MIN_WIDTH, PILL_MIN_HEIGHT);
        holder.set_halign(gtk::Align::Center);
        holder.append(pill.widget());
        window.set_child(Some(&holder));

        // Let the host configure layer-shell or realize unmapped before first dictation.
        host.install(&window);

        let hud = Rc::new(Self {
            window,
            pill,
            host,
            pending_hidden: Cell::new(true),
        });

        hud.install_click_through_on_map();
        hud
    }

    pub fn apply_state(self: &Rc<Self>, st: &HudState) {
        self.host
            .set_anchor_top(&self.window, st.overlay_position == "top");
        let hidden = self.pill.apply_state(st);
        self.fit_size();
        self.set_hidden_faded(hidden);
        self.apply_input_region();
    }

    pub fn push_levels(&self, levels: &[f64]) {
        self.pill.push_levels(levels);
    }

    fn fit_size(&self) {
        let (_, nat_w, _, _) = self.pill.widget().measure(gtk::Orientation::Horizontal, -1);
        let width = nat_w.max(PILL_MIN_WIDTH);
        let (min_h, nat_h, _, _) = self.window.measure(gtk::Orientation::Vertical, width);
        let height = nat_h.max(min_h).max(PILL_MIN_HEIGHT);
        self.window.set_default_size(width, height);
    }

    fn set_hidden_faded(self: &Rc<Self>, hidden: bool) {
        self.pending_hidden.set(hidden);
        let shell = self.pill.widget();

        if hidden {
            if !self.window.is_visible() {
                return;
            }
            shell.add_css_class(FADE_HIDDEN_CLASS);
            let this = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(FADE_MS), move || {
                if this.pending_hidden.get() {
                    this.window.set_visible(false);
                }
            });
        } else if self.window.is_visible() {
            shell.remove_css_class(FADE_HIDDEN_CLASS);
        } else {
            if let Some(surface) = self.window.surface() {
                surface.request_layout();
            }
            let this = self.clone();
            glib::idle_add_local_once(move || {
                if !this.pending_hidden.get() && !this.window.is_visible() {
                    this.host.before_map(&this.window);
                    this.map_faded();
                }
            });
        }
    }

    fn map_faded(&self) {
        let shell = self.pill.widget();
        shell.add_css_class(FADE_HIDDEN_CLASS);
        self.window.set_visible(true);
        self.apply_input_region();
        let shell_c = shell.clone();
        glib::idle_add_local_once(move || {
            shell_c.remove_css_class(FADE_HIDDEN_CLASS);
        });
    }

    fn install_click_through_on_map(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.pill.waveform().connect_map(move |_| {
            if let Some(this) = weak.upgrade() {
                this.apply_input_region();
            }
        });
        let weak2 = Rc::downgrade(self);
        self.window.connect_map(move |_| {
            if let Some(this) = weak2.upgrade() {
                this.apply_input_region();
            }
        });
    }

    /// Empty input region -> 100% click-through in every state.
    fn apply_input_region(&self) {
        if let Some(surface) = self.window.surface() {
            surface.set_input_region(&cairo::Region::create());
        }
    }
}
