//! `untype-hud` — Lean standalone GTK4 floating dictation overlay for Untype.
//!
//! Driven exclusively by session D-Bus `dev.untype.Dictation` so it stays tiny,
//! starts instantaneously, and is hosted cleanly by `extensions/untype-shell`
//! on GNOME Wayland or `gtk4-layer-shell` on KDE/wlroots compositors.

mod dbus_client;
mod host;
mod pill;
mod window;

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::dbus_client::{HudMessage, HudState};
use crate::host::{create_host, HostMode};
use crate::window::HudWindow;

const APP_ID: &str = "dev.untype.UntypeHud";
const STYLE_CSS: &str = include_str!("style.css");

struct Args {
    host_mode: HostMode,
    preview: bool,
}

fn parse_args() -> Args {
    let mut host_mode = HostMode::Auto;
    let mut preview = false;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--host" => {
                if let Some(val) = it.next() {
                    host_mode = match val.as_str() {
                        "gnome" => HostMode::Gnome,
                        "layer-shell" => HostMode::LayerShell,
                        _ => HostMode::Auto,
                    };
                }
            }
            "--preview" => preview = true,
            _ => {}
        }
    }
    Args { host_mode, preview }
}

fn main() {
    let args = parse_args();

    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let hud_holder: Rc<RefCell<Option<Rc<HudWindow>>>> = Rc::new(RefCell::new(None));
    let hold_guard: Rc<RefCell<Option<gio::ApplicationHoldGuard>>> = Rc::new(RefCell::new(None));

    app.connect_activate(move |app| {
        load_css();

        // Keep process alive when HUD window unmaps at idle
        if hold_guard.borrow().is_none() {
            *hold_guard.borrow_mut() = Some(app.hold());
        }
        if hud_holder.borrow().is_some() {
            return;
        }

        let overlay_host = create_host(args.host_mode);
        let hud = HudWindow::new(app, overlay_host);
        *hud_holder.borrow_mut() = Some(hud.clone());

        if args.preview {
            run_preview_loop(hud);
            return;
        }

        let (tx, rx) = async_channel::bounded::<HudMessage>(128);
        dbus_client::spawn_dbus_watcher(tx);

        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                match msg {
                    HudMessage::State(st) => hud.apply_state(&st),
                    HudMessage::Levels(levels) => hud.push_levels(&levels),
                }
            }
        });
    });

    let exit_code = app.run_with_args::<&str>(&[]);
    std::process::exit(exit_code.into());
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(STYLE_CSS);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// Standalone `--preview` mode for visual verification without a live daemon.
fn run_preview_loop(hud: Rc<HudWindow>) {
    let words: &[&str] = &[
        "Hello,", "this", "is", "Untype", "streaming", "live", "offline", "on", "your", "Radeon",
        "GPU.", "Notice", "how", "the", "overlay", "stays", "a", "fixed", "compact", "size",
        "with", "two", "auto-scrolling", "lines", "of", "text", "and", "the", "waveform",
        "centered", "cleanly", "at", "the", "bottom.",
    ];

    let step = Rc::new(std::cell::Cell::new(0usize));
    let mut demo = HudState {
        state: "streaming".into(),
        overlay_style: "live".into(),
        overlay_position: "bottom".into(),
        capture_ready: true,
        ..Default::default()
    };
    hud.apply_state(&demo);

    glib::timeout_add_local(Duration::from_millis(60), move || {
        let tick = step.get();
        step.set(tick + 1);
        let t = tick as f64 * 0.25;
        let levels: Vec<f64> = (0..9)
            .map(|i| ((t + i as f64 * 0.6).sin() * 0.5 + 0.5) * 0.85)
            .collect();
        hud.push_levels(&levels);

        // Append a new word every ~360ms to test fixed-width 2-line auto-scroll
        if tick.is_multiple_of(6) {
            let count = (tick / 6) % (words.len() + 2);
            let split = count.saturating_sub(2).min(words.len());
            let end = count.min(words.len());
            demo.committed_text = words[..split].join(" ");
            demo.tentative_text = words[split..end].join(" ");
            hud.apply_state(&demo);
        }
        glib::ControlFlow::Continue
    });
}
