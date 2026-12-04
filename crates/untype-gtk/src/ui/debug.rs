//! Debug page (toggled via Ctrl+Shift+D) — live log viewer, log level,
//! timing tunables, folder shortcuts, and Setup Assistant relaunch.

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;
use untype_core::logging::{self, LogEntry};
use untype_core::paths;
use untype_core::settings::LogLevel;

use crate::ui::UiContext;

pub struct DebugPage {
    pub widget: adw::PreferencesPage,
}

impl DebugPage {
    pub fn new(ctx: &UiContext, on_open_onboarding: Rc<dyn Fn()>) -> Self {
        let page = adw::PreferencesPage::new();
        page.set_title("Debug");
        page.set_icon_name(Some("utilities-terminal-symbolic"));

        let s = ctx.core.settings();

        // ── 1. Logging & Live Log Viewer ────────────────────────────────────
        let log_group = adw::PreferencesGroup::builder()
            .title("Diagnostics & live logs")
            .build();

        let levels = [
            (LogLevel::Error, "Error"),
            (LogLevel::Warn, "Warn"),
            (LogLevel::Info, "Info"),
            (LogLevel::Debug, "Debug"),
            (LogLevel::Trace, "Trace"),
        ];
        let level_labels: Vec<&str> = levels.iter().map(|(_, l)| *l).collect();
        let level_row = adw::ComboRow::builder()
            .title("File log level")
            .model(&gtk::StringList::new(&level_labels))
            .build();
        level_row.set_selected(
            levels
                .iter()
                .position(|(l, _)| *l == s.log_level)
                .unwrap_or(2) as u32,
        );
        let c = ctx.core.clone();
        level_row.connect_selected_notify(move |r| {
            let lv = levels
                .get(r.selected() as usize)
                .map(|(l, _)| *l)
                .unwrap_or(LogLevel::Info);
            c.update_settings(|cfg| cfg.log_level = lv);
        });
        log_group.add(&level_row);

        let scrolled = gtk::ScrolledWindow::builder()
            .min_content_height(220)
            .has_frame(true)
            .margin_top(8)
            .build();
        let log_tv = gtk::TextView::builder()
            .editable(false)
            .monospace(true)
            .wrap_mode(gtk::WrapMode::WordChar)
            .css_classes(["untype-log-view"])
            .top_margin(6)
            .bottom_margin(6)
            .left_margin(8)
            .right_margin(8)
            .build();
        scrolled.set_child(Some(&log_tv));
        log_group.add(&scrolled);

        let buf = log_tv.buffer();
        for entry in logging::recent_logs() {
            append_log(&buf, &entry);
        }

        // Stream live log lines into the buffer
        if let Some(mut rx) = logging::subscribe_logs() {
            let (tx, ui_rx) = async_channel::bounded::<LogEntry>(128);
            untype_core::context::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(entry) => {
                            if tx.send(entry).await.is_err() {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            let tv_c = log_tv.clone();
            glib::spawn_future_local(async move {
                while let Ok(entry) = ui_rx.recv().await {
                    let b = tv_c.buffer();
                    append_log(&b, &entry);
                }
            });
        }

        let clear_btn = gtk::Button::builder()
            .label("Clear")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        {
            let tv_c = log_tv.clone();
            clear_btn.connect_clicked(move |_| {
                tv_c.buffer().set_text("");
            });
        }
        log_group.set_header_suffix(Some(&clear_btn));
        page.add(&log_group);

        // ── 2. Timing & Matching Tunables ───────────────────────────────────
        let tune_group = adw::PreferencesGroup::builder()
            .title("Internal tunables")
            .build();

        let paste_delay = adw::SpinRow::builder()
            .title("Paste delay before keystroke (ms)")
            .adjustment(&gtk::Adjustment::new(
                s.paste_delay_ms as f64,
                0.0,
                1000.0,
                10.0,
                50.0,
                0.0,
            ))
            .build();
        let c = ctx.core.clone();
        paste_delay.connect_value_notify(move |r| {
            let v = r.value().round().max(0.0) as u64;
            c.update_settings(|cfg| cfg.paste_delay_ms = v);
        });
        tune_group.add(&paste_delay);

        let paste_after = adw::SpinRow::builder()
            .title("Clipboard restore delay (ms)")
            .adjustment(&gtk::Adjustment::new(
                s.paste_delay_after_ms as f64,
                0.0,
                2000.0,
                20.0,
                100.0,
                0.0,
            ))
            .build();
        let c = ctx.core.clone();
        paste_after.connect_value_notify(move |r| {
            let v = r.value().round().max(0.0) as u64;
            c.update_settings(|cfg| cfg.paste_delay_after_ms = v);
        });
        tune_group.add(&paste_after);

        let extra_buf = adw::SpinRow::builder()
            .title("Extra recording buffer on stop (ms)")
            .adjustment(&gtk::Adjustment::new(
                s.extra_recording_buffer_ms as f64,
                0.0,
                1500.0,
                50.0,
                100.0,
                0.0,
            ))
            .build();
        let c = ctx.core.clone();
        extra_buf.connect_value_notify(move |r| {
            let v = r.value().round().max(0.0) as u64;
            c.update_settings(|cfg| cfg.extra_recording_buffer_ms = v);
        });
        tune_group.add(&extra_buf);

        let thresh = adw::SpinRow::builder()
            .title("Custom word correction threshold")
            .subtitle("Lower values require closer phonetic matches (0.05 – 0.50)")
            .digits(2)
            .adjustment(&gtk::Adjustment::new(
                s.word_correction_threshold,
                0.05,
                0.50,
                0.01,
                0.05,
                0.0,
            ))
            .build();
        let c = ctx.core.clone();
        thresh.connect_value_notify(move |r| {
            let v = r.value();
            c.update_settings(|cfg| cfg.word_correction_threshold = v);
        });
        tune_group.add(&thresh);
        page.add(&tune_group);

        // ── 3. Paths & Tools ────────────────────────────────────────────────
        let tools_group = adw::PreferencesGroup::builder()
            .title("Developer tools")
            .build();

        let cfg_row = adw::ActionRow::builder()
            .title("Open config directory")
            .subtitle(paths::config_dir().display().to_string())
            .activatable(true)
            .build();
        cfg_row.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));
        cfg_row.connect_activated(|_| {
            let d = paths::config_dir();
            let _ = std::fs::create_dir_all(&d);
            let _ = std::process::Command::new("xdg-open").arg(d).spawn();
        });
        tools_group.add(&cfg_row);

        let onboard_row = adw::ActionRow::builder()
            .title("Run setup assistant")
            .subtitle("Re-open the first-run onboarding wizard")
            .activatable(true)
            .build();
        onboard_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        onboard_row.connect_activated(move |_| {
            on_open_onboarding();
        });
        tools_group.add(&onboard_row);
        page.add(&tools_group);

        Self { widget: page }
    }
}

fn append_log(buf: &gtk::TextBuffer, entry: &LogEntry) {
    let mut end = buf.end_iter();
    let line = format!(
        "[{} {} {}] {}\n",
        entry.timestamp, entry.level, entry.target, entry.message
    );
    buf.insert(&mut end, &line);
}
