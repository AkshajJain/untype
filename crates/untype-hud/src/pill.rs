//! Reactive 9-bar waveform pill + expandable live streaming transcript card.
//!
//! Draws with `gtk::DrawingArea` tinted by `adw::StyleManager::accent_color_rgba()`
//! and ticks smoothly only while visible (zero CPU when idle).

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::dbus_client::HudState;

pub const PILL_MIN_WIDTH: i32 = 196;
pub const PILL_MIN_HEIGHT: i32 = 42;
pub const LIVE_CARD_WIDTH: i32 = 420;
const BAR_COUNT: usize = 9;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnimMode {
    Idle,
    Arming,
    Waveform,
    Working,
    Notice,
}

pub struct HudPill {
    shell: gtk::Box,
    waveform: gtk::DrawingArea,
    status_label: gtk::Label,
    live_box: gtk::Box,
    committed_label: gtk::Label,
    tentative_label: gtk::Label,
    bars_target: Rc<RefCell<[f64; BAR_COUNT]>>,
    bars_current: Rc<RefCell<[f64; BAR_COUNT]>>,
    anim_mode: Rc<Cell<AnimMode>>,
    phase: Rc<Cell<f64>>,
    tick_active: Rc<Cell<bool>>,
}

impl HudPill {
    pub fn new() -> Rc<Self> {
        let shell = gtk::Box::new(gtk::Orientation::Vertical, 6);
        shell.add_css_class("untype-hud-shell");
        shell.set_halign(gtk::Align::Center);
        shell.set_valign(gtk::Align::Center);

        // Top compact row: 9-bar waveform + concise status label
        let top_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        top_row.set_halign(gtk::Align::Center);
        top_row.set_valign(gtk::Align::Center);

        let waveform = gtk::DrawingArea::builder()
            .content_width(68)
            .content_height(24)
            .valign(gtk::Align::Center)
            .build();

        let status_label = gtk::Label::builder()
            .label("Listening")
            .css_classes(["untype-hud-status"])
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(36)
            .build();

        top_row.append(&waveform);
        top_row.append(&status_label);
        shell.append(&top_row);

        // Expandable live streaming transcript area (visible only in Live mode with text)
        let live_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        live_box.set_visible(false);
        live_box.set_width_request(LIVE_CARD_WIDTH - 32);

        let committed_label = gtk::Label::builder()
            .halign(gtk::Align::Start)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(4)
            .ellipsize(gtk::pango::EllipsizeMode::Start)
            .css_classes(["untype-hud-committed"])
            .build();
        let tentative_label = gtk::Label::builder()
            .halign(gtk::Align::Start)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::Start)
            .css_classes(["untype-hud-tentative"])
            .build();

        live_box.append(&committed_label);
        live_box.append(&tentative_label);
        shell.append(&live_box);

        let bars_target: Rc<RefCell<[f64; BAR_COUNT]>> = Rc::new(RefCell::new([0.08_f64; BAR_COUNT]));
        let bars_current: Rc<RefCell<[f64; BAR_COUNT]>> = Rc::new(RefCell::new([0.08_f64; BAR_COUNT]));
        let anim_mode = Rc::new(Cell::new(AnimMode::Idle));
        let phase = Rc::new(Cell::new(0.0_f64));
        let tick_active = Rc::new(Cell::new(false));

        // Cairo 9-bar reactive waveform renderer
        {
            let bars_current = bars_current.clone();
            let anim_mode = anim_mode.clone();
            let phase = phase.clone();
            waveform.set_draw_func(move |_area, cr, w, h| {
                let wf = w as f64;
                let hf = h as f64;
                let mode = anim_mode.get();
                let t = phase.get();
                let bars = bars_current.borrow();

                let accent = adw::StyleManager::default().accent_color_rgba();
                let (r, g, b) = match mode {
                    AnimMode::Notice => (0.96, 0.38, 0.32),
                    AnimMode::Arming => (0.96, 0.72, 0.28),
                    _ => (accent.red() as f64, accent.green() as f64, accent.blue() as f64),
                };

                let bar_w = 4.0_f64;
                let gap = (wf - bar_w * BAR_COUNT as f64) / (BAR_COUNT as f64 - 1.0);
                let mid_y = hf / 2.0;

                for (i, &bar_val) in bars.iter().enumerate() {
                    let frac: f64 = match mode {
                        AnimMode::Waveform => bar_val.clamp(0.14, 1.0),
                        AnimMode::Working => {
                            let wave = ((t * 5.0 - i as f64 * 0.55).sin() * 0.5 + 0.5).powf(1.6);
                            0.18 + 0.68 * wave
                        }
                        AnimMode::Arming => {
                            let pulse = (t * 3.0).sin() * 0.5 + 0.5;
                            0.16 + 0.24 * pulse
                        }
                        AnimMode::Notice => 0.22,
                        AnimMode::Idle => 0.14,
                    };

                    let bh = (hf * frac).max(bar_w);
                    let x = i as f64 * (bar_w + gap);
                    let y = mid_y - bh / 2.0;

                    cr.set_source_rgba(r, g, b, if mode == AnimMode::Arming { 0.75 } else { 0.96 });
                    pill_rect(cr, x, y, bar_w, bh);
                    let _ = cr.fill();
                }
            });
        }

        let pill = Rc::new(Self {
            shell,
            waveform,
            status_label,
            live_box,
            committed_label,
            tentative_label,
            bars_target,
            bars_current,
            anim_mode,
            phase,
            tick_active,
        });

        pill.install_tick_loop();
        pill
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.shell
    }

    pub fn waveform(&self) -> &gtk::DrawingArea {
        &self.waveform
    }

    /// Apply a `HudState` snapshot and return whether the overlay should be hidden.
    pub fn apply_state(&self, st: &HudState) -> bool {
        if st.overlay_style == "none" {
            self.anim_mode.set(AnimMode::Idle);
            self.tick_active.set(false);
            return true;
        }

        self.shell.remove_css_class("untype-hud-notice");
        self.shell.remove_css_class("untype-hud-live");

        let is_live = st.overlay_style == "live";
        let has_text = !st.committed_text.trim().is_empty() || !st.tentative_text.trim().is_empty();

        let (hidden, mode, status) = match st.state.as_str() {
            "recording" => {
                if !st.capture_ready {
                    (false, AnimMode::Arming, "Starting…".to_string())
                } else {
                    (false, AnimMode::Waveform, "Listening".to_string())
                }
            }
            "transcribing" => {
                let lbl = if st.work_kind == "polishing" {
                    "Polishing…"
                } else {
                    "Transcribing…"
                };
                (false, AnimMode::Working, lbl.to_string())
            }
            "polishing" => (false, AnimMode::Working, "Polishing…".to_string()),
            "loading" => (false, AnimMode::Working, "Loading model…".to_string()),
            "notice" => {
                self.shell.add_css_class("untype-hud-notice");
                let msg = if st.notice_message.is_empty() {
                    "Notice".to_string()
                } else {
                    st.notice_message.clone()
                };
                (false, AnimMode::Notice, msg)
            }
            _ => {
                if st.model_loading {
                    (false, AnimMode::Working, "Loading model…".to_string())
                } else {
                    (true, AnimMode::Idle, String::new())
                }
            }
        };

        self.anim_mode.set(mode);
        self.tick_active.set(!hidden);
        if !status.is_empty() {
            self.status_label.set_text(&status);
        }

        let show_live_text = !hidden && is_live && has_text && mode != AnimMode::Notice;
        self.live_box.set_visible(show_live_text);
        if show_live_text {
            self.shell.add_css_class("untype-hud-live");
            self.committed_label.set_text(st.committed_text.trim());
            self.committed_label
                .set_visible(!st.committed_text.trim().is_empty());
            self.tentative_label.set_text(st.tentative_text.trim());
            self.tentative_label
                .set_visible(!st.tentative_text.trim().is_empty());
        } else {
            self.committed_label.set_text("");
            self.tentative_label.set_text("");
        }

        self.waveform.queue_draw();
        hidden
    }

    /// Push incoming audio meter buckets (typically 16 floats from `untype-core`).
    pub fn push_levels(&self, levels: &[f64]) {
        let mut target = self.bars_target.borrow_mut();
        if levels.is_empty() {
            *target = [0.12; BAR_COUNT];
            return;
        }
        // Symmetrically resample incoming buckets into 9 visually balanced bars
        for i in 0..BAR_COUNT {
            let src_idx = (i * levels.len()) / BAR_COUNT;
            let raw = levels.get(src_idx).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            // Slight perceptual boost so normal speech fills the waveform nicely
            target[i] = (raw.sqrt() * 1.15).clamp(0.14, 1.0);
        }
    }

    fn install_tick_loop(self: &Rc<Self>) {
        let bars_target = self.bars_target.clone();
        let bars_current = self.bars_current.clone();
        let phase = self.phase.clone();
        let tick_active = self.tick_active.clone();

        self.waveform.add_tick_callback(move |area, _clock| {
            if !tick_active.get() {
                return glib::ControlFlow::Continue;
            }
            phase.set(phase.get() + 0.016);
            {
                let mut cur = bars_current.borrow_mut();
                let mut tgt = bars_target.borrow_mut();
                for i in 0..BAR_COUNT {
                    // Fast attack, smooth exponential release
                    let alpha = if tgt[i] > cur[i] { 0.45 } else { 0.18 };
                    cur[i] += (tgt[i] - cur[i]) * alpha;
                    // Gentle natural decay toward floor when silent
                    tgt[i] = (tgt[i] * 0.94).max(0.14);
                }
            }
            area.queue_draw();
            glib::ControlFlow::Continue
        });
    }
}

fn pill_rect(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    let r = (w / 2.0).min(h / 2.0);
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi / 2.0);
    cr.arc(x + r, y + h - r, r, pi / 2.0, pi);
    cr.arc(x + r, y + r, r, pi, 1.5 * pi);
    cr.close_path();
}
