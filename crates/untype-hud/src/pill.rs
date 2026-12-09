//! Fixed-size floating HUD pill & 2-line auto-scrolling live transcript card.
//!
//! - Live mode: fixed `450 × 96` card with a 2-line auto-scrolling transcript
//!   area on top and the 9-bar reactive waveform centered at the bottom.
//! - Minimal mode: compact centered waveform pill (`148 × 40`).
//! - Waveform only — no redundant status labels beside the waveform (only
//!   error/warning notices show text).

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::dbus_client::HudState;

pub const PILL_MIN_WIDTH: i32 = 148;
pub const PILL_MIN_HEIGHT: i32 = 40;
pub const LIVE_CARD_WIDTH: i32 = 450;
pub const LIVE_CARD_HEIGHT: i32 = 96;
const LIVE_TEXT_WIDTH: i32 = LIVE_CARD_WIDTH - 32;
const LIVE_TEXT_HEIGHT: i32 = 46;
const BAR_COUNT: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudLayout {
    Hidden,
    Minimal,
    Live,
    Notice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnimMode {
    Idle,
    Arming,
    Waveform,
    Working,
    Notice,
}

fn classify_hud_state(st: &HudState) -> (bool, AnimMode, String) {
    if st.overlay_style == "none" {
        return (true, AnimMode::Idle, String::new());
    }
    match st.state.as_str() {
        "recording" | "streaming" => {
            let mode = if !st.capture_ready {
                AnimMode::Arming
            } else {
                AnimMode::Waveform
            };
            (false, mode, String::new())
        }
        "transcribing" | "processing" | "polishing" | "loading" => {
            (false, AnimMode::Working, String::new())
        }
        "notice" | "live_notice" => {
            let msg = if st.notice_message.is_empty() {
                "Notice".to_string()
            } else {
                st.notice_message.clone()
            };
            (false, AnimMode::Notice, msg)
        }
        // Stay hidden at idle even while a background startup preload runs.
        _ => (true, AnimMode::Idle, String::new()),
    }
}

fn format_transcript_markup(committed: &str, tentative: &str) -> String {
    let c = committed.trim();
    let t = tentative.trim();
    match (c.is_empty(), t.is_empty()) {
        (true, true) => String::new(),
        (false, true) => glib::markup_escape_text(c).to_string(),
        (true, false) => format!(
            "<span alpha='62%' style='italic'>{}</span>",
            glib::markup_escape_text(t)
        ),
        (false, false) => format!(
            "{} <span alpha='62%' style='italic'>{}</span>",
            glib::markup_escape_text(c),
            glib::markup_escape_text(t)
        ),
    }
}

fn should_use_live_layout(st: &HudState) -> bool {
    st.overlay_style == "live"
        && (st.state == "streaming"
            || !st.committed_text.trim().is_empty()
            || !st.tentative_text.trim().is_empty())
}

pub struct HudPill {
    shell: gtk::Box,
    live_scroll: gtk::ScrolledWindow,
    transcript_label: gtk::Label,
    bottom_row: gtk::Box,
    waveform: gtk::DrawingArea,
    status_label: gtk::Label,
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
        shell.set_halign(gtk::Align::Fill);
        shell.set_valign(gtk::Align::Fill);
        shell.set_hexpand(true);
        shell.set_vexpand(true);

        // ── Top: Fixed 2-line auto-scrolling live transcript viewport ───────
        let transcript_label = gtk::Label::builder()
            .halign(gtk::Align::Fill)
            .valign(gtk::Align::Start)
            .xalign(0.0)
            .yalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["untype-hud-transcript"])
            .build();

        let live_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_width(false)
            .propagate_natural_height(false)
            .min_content_width(LIVE_TEXT_WIDTH)
            .max_content_width(LIVE_TEXT_WIDTH)
            .min_content_height(LIVE_TEXT_HEIGHT)
            .max_content_height(LIVE_TEXT_HEIGHT)
            .width_request(LIVE_TEXT_WIDTH)
            .height_request(LIVE_TEXT_HEIGHT)
            .vexpand(true)
            .visible(false)
            .child(&transcript_label)
            .build();
        // Keep the 2-line viewport deterministically pinned to the newest lines
        // the instant GTK finishes measuring wrapped height.
        live_scroll.vadjustment().connect_upper_notify(|adj| {
            let target = (adj.upper() - adj.page_size()).max(0.0);
            adj.set_value(target);
        });
        shell.append(&live_scroll);

        // ── Bottom center: 9-bar reactive waveform (+ optional status) ──────
        let bottom_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        bottom_row.set_halign(gtk::Align::Center);
        bottom_row.set_valign(gtk::Align::Center);

        let waveform = gtk::DrawingArea::builder()
            .content_width(76)
            .content_height(20)
            .valign(gtk::Align::Center)
            .build();

        let status_label = gtk::Label::builder()
            .css_classes(["untype-hud-status"])
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(32)
            .visible(false)
            .build();

        bottom_row.append(&waveform);
        bottom_row.append(&status_label);
        shell.append(&bottom_row);

        let bars_target: Rc<RefCell<[f64; BAR_COUNT]>> = Rc::new(RefCell::new([0.14_f64; BAR_COUNT]));
        let bars_current: Rc<RefCell<[f64; BAR_COUNT]>> =
            Rc::new(RefCell::new([0.14_f64; BAR_COUNT]));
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
                    _ => (
                        accent.red() as f64,
                        accent.green() as f64,
                        accent.blue() as f64,
                    ),
                };

                let bar_w = 4.0_f64;
                let gap = (wf - bar_w * BAR_COUNT as f64) / (BAR_COUNT as f64 - 1.0);
                let mid_y = hf / 2.0;

                for (i, &bar_val) in bars.iter().enumerate() {
                    let frac: f64 = match mode {
                        AnimMode::Waveform => bar_val.clamp(0.18, 1.0),
                        AnimMode::Working => {
                            let wave = ((t * 5.0 - i as f64 * 0.55).sin() * 0.5 + 0.5).powf(1.6);
                            0.20 + 0.68 * wave
                        }
                        AnimMode::Arming => {
                            let pulse = (t * 3.0).sin() * 0.5 + 0.5;
                            0.18 + 0.24 * pulse
                        }
                        AnimMode::Notice => 0.24,
                        AnimMode::Idle => 0.18,
                    };

                    let bh = (hf * frac).max(bar_w);
                    let x = i as f64 * (bar_w + gap);
                    let y = mid_y - bh / 2.0;

                    cr.set_source_rgba(
                        r,
                        g,
                        b,
                        if mode == AnimMode::Arming { 0.75 } else { 0.96 },
                    );
                    pill_rect(cr, x, y, bar_w, bh);
                    let _ = cr.fill();
                }
            });
        }

        let pill = Rc::new(Self {
            shell,
            live_scroll,
            transcript_label,
            bottom_row,
            waveform,
            status_label,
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

    /// Apply a `HudState` snapshot and return the target fixed `HudLayout`.
    pub fn apply_state(&self, st: &HudState) -> HudLayout {
        let (hidden, mode, status) = classify_hud_state(st);
        if hidden {
            self.anim_mode.set(AnimMode::Idle);
            self.tick_active.set(false);
            return HudLayout::Hidden;
        }

        self.shell.remove_css_class("untype-hud-notice");
        self.shell.remove_css_class("untype-hud-live");

        self.anim_mode.set(mode);
        self.tick_active.set(true);

        if status.is_empty() {
            self.status_label.set_visible(false);
            self.status_label.set_text("");
        } else {
            self.status_label.set_text(&status);
            self.status_label.set_visible(true);
        }

        let layout = if mode == AnimMode::Notice {
            self.shell.add_css_class("untype-hud-notice");
            self.live_scroll.set_visible(false);
            self.bottom_row.set_vexpand(true);
            self.transcript_label.set_text("");
            HudLayout::Notice
        } else if should_use_live_layout(st) {
            // Fixed-size Live card from the very first frame (2-line transcript
            // viewport + bottom-center waveform) — never resizes mid-dictation.
            self.shell.add_css_class("untype-hud-live");
            self.live_scroll.set_visible(true);
            self.bottom_row.set_vexpand(false);
            let markup = format_transcript_markup(&st.committed_text, &st.tentative_text);
            if markup.is_empty() {
                self.transcript_label.set_text("");
                self.live_scroll.vadjustment().set_value(0.0);
            } else {
                self.transcript_label.set_markup(&markup);
            }
            HudLayout::Live
        } else {
            // Compact waveform pill when overlay_style is "minimal" or the
            // active model does not stream live preview text (state="recording").
            self.live_scroll.set_visible(false);
            self.bottom_row.set_vexpand(true);
            self.transcript_label.set_text("");
            HudLayout::Minimal
        };

        self.waveform.queue_draw();
        layout
    }

    pub fn push_levels(&self, levels: &[f64]) {
        let mut target = self.bars_target.borrow_mut();
        if levels.is_empty() {
            *target = [0.16; BAR_COUNT];
            return;
        }
        for i in 0..BAR_COUNT {
            let src_idx = (i * levels.len()) / BAR_COUNT;
            let raw = levels.get(src_idx).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            target[i] = (raw.sqrt() * 1.15).clamp(0.18, 1.0);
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
                    let alpha = if tgt[i] > cur[i] { 0.45 } else { 0.18 };
                    cur[i] += (tgt[i] - cur[i]) * alpha;
                    tgt[i] = (tgt[i] * 0.94).max(0.18);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_stays_hidden_even_when_model_preloads_in_background() {
        let st = HudState {
            state: "idle".into(),
            model_loading: true,
            ..Default::default()
        };
        let (hidden, mode, _) = classify_hud_state(&st);
        assert!(hidden);
        assert_eq!(mode, AnimMode::Idle);
    }

    #[test]
    fn non_notice_states_omit_redundant_waveform_text() {
        for (state, ready, expected_mode) in [
            ("recording", false, AnimMode::Arming),
            ("streaming", true, AnimMode::Waveform),
            ("transcribing", true, AnimMode::Working),
            ("processing", true, AnimMode::Working),
            ("loading", false, AnimMode::Working),
        ] {
            let st = HudState {
                state: state.into(),
                capture_ready: ready,
                ..Default::default()
            };
            let (hidden, mode, lbl) = classify_hud_state(&st);
            assert!(!hidden, "state {state} should be visible");
            assert_eq!(mode, expected_mode);
            assert!(lbl.is_empty(), "state {state} should have no label text");
        }

        let notice = HudState {
            state: "notice".into(),
            notice_message: "No microphone found".into(),
            ..Default::default()
        };
        let (hidden, mode, lbl) = classify_hud_state(&notice);
        assert!(!hidden);
        assert_eq!(mode, AnimMode::Notice);
        assert_eq!(lbl, "No microphone found");
    }

    #[test]
    fn transcript_markup_combines_and_escapes_committed_and_tentative() {
        let m = format_transcript_markup("Hello & world", "<next>");
        assert_eq!(
            m,
            "Hello &amp; world <span alpha='62%' style='italic'>&lt;next&gt;</span>"
        );
    }

    #[test]
    fn non_streaming_recording_falls_back_to_compact_pill_even_in_live_style() {
        let batch_rec = HudState {
            state: "recording".into(),
            overlay_style: "live".into(),
            ..Default::default()
        };
        assert!(!should_use_live_layout(&batch_rec));

        let streaming_rec = HudState {
            state: "streaming".into(),
            overlay_style: "live".into(),
            ..Default::default()
        };
        assert!(should_use_live_layout(&streaming_rec));

        // While polishing right after a streaming dictation, keep the Live card visible.
        let polishing_after_stream = HudState {
            state: "processing".into(),
            overlay_style: "live".into(),
            committed_text: "Hello world".into(),
            ..Default::default()
        };
        assert!(should_use_live_layout(&polishing_after_stream));

        let minimal_style = HudState {
            state: "streaming".into(),
            overlay_style: "minimal".into(),
            committed_text: "Hello world".into(),
            ..Default::default()
        };
        assert!(!should_use_live_layout(&minimal_style));
    }
}
