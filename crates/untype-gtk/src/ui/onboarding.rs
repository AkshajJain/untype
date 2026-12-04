//! First-run Setup Assistant (libadwaita modal window):
//!   1. Download a recommended offline speech model
//!   2. Install/enable GNOME Shell overlay extension + bind toggle shortcut
//!   3. Test dictation & finish

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use untype_core::context::async_runtime;
use untype_core::diagnostics;
use untype_core::shortcut;

use crate::ui::{format_bytes, UiContext};

pub fn present_onboarding(ctx: &UiContext) {
    let win = adw::Window::builder()
        .title("Welcome to Untype")
        .transient_for(&ctx.window)
        .modal(true)
        .default_width(560)
        .default_height(500)
        .build();

    let toolbar_view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(true);
    toolbar_view.add_top_bar(&header);

    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::SlideLeftRight)
        .vexpand(true)
        .build();

    // ── Step 1: Welcome + Recommended Model ─────────────────────────────────
    let step1 = adw::PreferencesPage::new();
    let welcome = adw::StatusPage::builder()
        .icon_name("audio-input-microphone-symbolic")
        .title("Welcome to Untype")
        .description("Fast, private, completely offline speech-to-text for Linux.")
        .build();
    let welcome_group = adw::PreferencesGroup::new();
    welcome_group.add(&welcome);
    step1.add(&welcome_group);

    let model_group = adw::PreferencesGroup::builder()
        .title("Choose your first speech model")
        .description("Recommended models balance speed and accuracy locally on your device.")
        .build();

    let recommended: Vec<_> = ctx
        .core
        .model_manager
        .get_available_models()
        .into_iter()
        .filter(|m| m.is_recommended || m.is_downloaded)
        .take(3)
        .collect();

    for m in recommended {
        let row = adw::ActionRow::builder()
            .title(&m.name)
            .subtitle(format!(
                "{} · {}",
                format_bytes(m.size_mb * 1024 * 1024),
                m.description
            ))
            .build();
        if m.is_downloaded {
            let use_btn = gtk::Button::builder()
                .label("Use")
                .valign(gtk::Align::Center)
                .css_classes(["suggested-action"])
                .build();
            let c = ctx.core.clone();
            let id = m.id.clone();
            use_btn.connect_clicked(move |b| {
                c.update_settings(|s| s.selected_model = id.clone());
                let tm = c.transcription_manager.clone();
                std::thread::spawn(move || {
                    tm.initiate_model_load(true);
                });
                b.set_label("Selected");
                b.set_sensitive(false);
            });
            row.add_suffix(&use_btn);
        } else {
            let dl_btn = gtk::Button::builder()
                .label("Download")
                .valign(gtk::Align::Center)
                .css_classes(["suggested-action"])
                .build();
            let c = ctx.core.clone();
            let id = m.id.clone();
            dl_btn.connect_clicked(move |b| {
                b.set_sensitive(false);
                b.set_label("Downloading…");
                let mm = c.model_manager.clone();
                let core_done = c.clone();
                let id_c = id.clone();
                let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
                async_runtime::spawn(async move {
                    let res = mm.download_model(&id_c).await.map_err(|e| e.to_string());
                    let _ = tx.send(res).await;
                });
                let btn_c = b.clone();
                let id_sel = id.clone();
                glib::spawn_future_local(async move {
                    if let Ok(res) = rx.recv().await {
                        match res {
                            Ok(()) => {
                                core_done.update_settings(|s| s.selected_model = id_sel);
                                let tm = core_done.transcription_manager.clone();
                                std::thread::spawn(move || {
                                    tm.initiate_model_load(true);
                                });
                                btn_c.set_label("Ready");
                            }
                            Err(_) => {
                                btn_c.set_label("Retry");
                                btn_c.set_sensitive(true);
                            }
                        }
                    }
                });
            });
            row.add_suffix(&dl_btn);
        }
        model_group.add(&row);
    }
    step1.add(&model_group);
    stack.add_named(&step1, Some("step1"));

    // ── Step 2: Desktop Integration (Extension + Shortcut) ──────────────────
    let step2 = adw::PreferencesPage::new();
    let desk_group = adw::PreferencesGroup::builder()
        .title("Desktop integration")
        .description("Enable the floating overlay and bind your global dictation toggle shortcut.")
        .build();

    if untype_core::utils::is_gnome_wayland() {
        let ext_row = adw::ActionRow::builder()
            .title("GNOME Shell overlay extension")
            .subtitle(if diagnostics::is_gnome_extension_enabled() {
                "untype-shell@untype.dev is already enabled"
            } else {
                "Keeps the recording pill on top without stealing focus on Wayland"
            })
            .build();
        let ext_btn = gtk::Button::builder()
            .label(if diagnostics::is_gnome_extension_enabled() {
                "Enabled"
            } else {
                "Install & Enable"
            })
            .sensitive(!diagnostics::is_gnome_extension_enabled())
            .valign(gtk::Align::Center)
            .css_classes(["suggested-action"])
            .build();
        let ext_row_c = ext_row.clone();
        ext_btn.connect_clicked(move |b| {
            match diagnostics::install_and_enable_gnome_extension() {
                Ok(msg) => {
                    ext_row_c.set_subtitle(&msg);
                    b.set_label("Installed");
                    b.set_sensitive(false);
                }
                Err(e) => ext_row_c.set_subtitle(&format!("Error: {e}")),
            }
        });
        ext_row.add_suffix(&ext_btn);
        desk_group.add(&ext_row);
    }

    if shortcut::gnome_shortcuts_supported() {
        let cur = shortcut::read_gnome_binding(false).unwrap_or_else(|| "<Super><Alt>d".into());
        let sc_row = adw::EntryRow::builder()
            .title("GNOME toggle shortcut")
            .text(&cur)
            .show_apply_button(true)
            .build();
        let c = ctx.core.clone();
        sc_row.connect_apply(move |r| {
            let val = r.text().trim().to_string();
            if shortcut::set_gnome_binding(&val, false).is_ok() {
                c.update_settings(|s| {
                    if let Some(b) = s.bindings.get_mut("transcribe") {
                        b.current_binding = val.clone();
                    }
                });
            }
        });
        desk_group.add(&sc_row);
    } else {
        let cmd = shortcut::toggle_command_string(false);
        let cmd_row = adw::ActionRow::builder()
            .title("Bind this command in your desktop shortcuts")
            .subtitle(&cmd)
            .build();
        desk_group.add(&cmd_row);
    }
    step2.add(&desk_group);
    stack.add_named(&step2, Some("step2"));

    // ── Step 3: Try It & Finish ─────────────────────────────────────────────
    let step3 = adw::PreferencesPage::new();
    let try_group = adw::PreferencesGroup::builder()
        .title("Try dictating")
        .description("Click in the box below, press your shortcut or Test Dictation, speak, and press again.")
        .build();

    let test_btn = gtk::Button::builder()
        .label("Start / Stop Dictation")
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    let c_test = ctx.core.clone();
    test_btn.connect_clicked(move |_| {
        c_test.toggle_dictation(false);
    });
    try_group.set_header_suffix(Some(&test_btn));

    let scrolled = gtk::ScrolledWindow::builder()
        .min_content_height(140)
        .has_frame(true)
        .build();
    let scratch = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(10)
        .bottom_margin(10)
        .left_margin(10)
        .right_margin(10)
        .build();
    scrolled.set_child(Some(&scratch));
    try_group.add(&scrolled);
    step3.add(&try_group);
    stack.add_named(&step3, Some("step3"));

    toolbar_view.set_content(Some(&stack));

    // ── Footer Navigation Bar ───────────────────────────────────────────────
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.set_margin_top(10);
    footer.set_margin_bottom(12);
    footer.set_margin_start(16);
    footer.set_margin_end(16);

    let back_btn = gtk::Button::builder()
        .label("Back")
        .visible(false)
        .build();
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let next_btn = gtk::Button::builder()
        .label("Next")
        .css_classes(["suggested-action"])
        .build();

    footer.append(&back_btn);
    footer.append(&spacer);
    footer.append(&next_btn);
    toolbar_view.add_bottom_bar(&footer);

    let step_idx = Rc::new(Cell::new(0u8));
    let sync_buttons = {
        let step_idx = step_idx.clone();
        let stack = stack.clone();
        let back_btn = back_btn.clone();
        let next_btn = next_btn.clone();
        Rc::new(move || match step_idx.get() {
            0 => {
                stack.set_visible_child_name("step1");
                back_btn.set_visible(false);
                next_btn.set_label("Next");
            }
            1 => {
                stack.set_visible_child_name("step2");
                back_btn.set_visible(true);
                next_btn.set_label("Next");
            }
            _ => {
                stack.set_visible_child_name("step3");
                back_btn.set_visible(true);
                next_btn.set_label("Finish");
            }
        })
    };

    {
        let step_idx = step_idx.clone();
        let sync = sync_buttons.clone();
        back_btn.connect_clicked(move |_| {
            let cur = step_idx.get();
            if cur > 0 {
                step_idx.set(cur - 1);
                sync();
            }
        });
    }

    {
        let step_idx = step_idx.clone();
        let sync = sync_buttons.clone();
        let win_c = win.clone();
        let core_c = ctx.core.clone();
        next_btn.connect_clicked(move |_| {
            let cur = step_idx.get();
            if cur < 2 {
                step_idx.set(cur + 1);
                sync();
            } else {
                core_c.update_settings(|s| s.onboarding_completed = true);
                win_c.close();
            }
        });
    }

    win.set_content(Some(&toolbar_view));
    win.present();
}
