//! Advanced page — App behavior, Overlay, Text Injection (IBus + fallback),
//! Transcription tuning, Custom Vocabulary, Text Replacements/Snippets,
//! History retention, and Experimental toggles.

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use untype_core::autostart;
use untype_core::managers::transcription;
use untype_core::settings::{
    AutoSubmitKey, ClipboardHandling, LanguageDetectionMode, ModelUnloadTimeout, OverlayPosition,
    OverlayStyle, PasteMethod, RecordingRetentionPeriod, TextReplacement, Theme,
    TranscribeAcceleratorSetting, TypingTool, VadBackend,
};

use crate::ui::{apply_theme, make_combo_row, UiContext, WidePage};

pub struct AdvancedPage {
    pub widget: gtk::ScrolledWindow,
}

impl AdvancedPage {
    pub fn new(ctx: &UiContext) -> Self {
        let page = WidePage::new();

        let s = ctx.core.settings();

        // ── 1. Application & Overlay ────────────────────────────────────────
        let app_group = adw::PreferencesGroup::builder()
            .title("Application &amp; Overlay")
            .build();

        let autostart_row = adw::SwitchRow::builder()
            .title("Launch at login")
            .subtitle("Start Untype automatically when your desktop session begins")
            .active(autostart::is_enabled() || s.autostart_enabled)
            .build();
        let ctx_as = ctx.clone();
        autostart_row.connect_active_notify(move |r| {
            let on = r.is_active();
            match autostart::set_enabled(on) {
                Ok(()) => {
                    ctx_as.core.update_settings(|cfg| cfg.autostart_enabled = on);
                }
                Err(e) => ctx_as.toast(&format!("Autostart update failed: {e}")),
            }
        });
        app_group.add(&autostart_row);

        let start_hidden = adw::SwitchRow::builder()
            .title("Start hidden at login")
            .subtitle("Keep Untype in the system tray when started at login; opening it manually always shows the window")
            .active(s.start_hidden)
            .build();
        let c = ctx.core.clone();
        start_hidden.connect_active_notify(move |r| {
            let on = r.is_active();
            c.update_settings(|cfg| cfg.start_hidden = on);
            autostart::migrate_legacy_entry();
        });
        app_group.add(&start_hidden);

        let tray_row = adw::SwitchRow::builder()
            .title("Show system tray icon")
            .subtitle("StatusNotifierItem icon (takes effect on next launch)")
            .active(s.show_tray_icon)
            .build();
        let c = ctx.core.clone();
        tray_row.connect_active_notify(move |r| {
            let on = r.is_active();
            c.update_settings(|cfg| cfg.show_tray_icon = on);
        });
        app_group.add(&tray_row);

        let ov_styles = [OverlayStyle::Live, OverlayStyle::Minimal, OverlayStyle::None];
        let ov_style_row = make_combo_row(
            "Overlay style",
            Some("Floating recording indicator on top of other windows"),
            &["Live transcript", "Minimal pill", "Hidden"],
        );
        ov_style_row.set_selected(
            ov_styles
                .iter()
                .position(|&x| x == s.overlay_style)
                .unwrap_or(0) as u32,
        );
        let c = ctx.core.clone();
        ov_style_row.connect_selected_notify(move |r| {
            let val = ov_styles.get(r.selected() as usize).copied().unwrap_or(OverlayStyle::Live);
            c.update_settings(|cfg| cfg.overlay_style = val);
        });
        app_group.add(&ov_style_row);

        let ov_pos_row = make_combo_row("Overlay position", None, &["Bottom", "Top"]);
        ov_pos_row.set_selected(if s.overlay_position == OverlayPosition::Top {
            1
        } else {
            0
        });
        let c = ctx.core.clone();
        ov_pos_row.connect_selected_notify(move |r| {
            let pos = if r.selected() == 1 {
                OverlayPosition::Top
            } else {
                OverlayPosition::Bottom
            };
            c.update_settings(|cfg| cfg.overlay_position = pos);
        });
        app_group.add(&ov_pos_row);

        let timeouts = [
            (ModelUnloadTimeout::Never, "Never"),
            (ModelUnloadTimeout::Immediately, "Immediately"),
            (ModelUnloadTimeout::Sec15, "After 15 seconds"),
            (ModelUnloadTimeout::Min2, "After 2 minutes"),
            (ModelUnloadTimeout::Min5, "After 5 minutes"),
            (ModelUnloadTimeout::Min10, "After 10 minutes"),
            (ModelUnloadTimeout::Min15, "After 15 minutes"),
            (ModelUnloadTimeout::Hour1, "After 1 hour"),
        ];
        let timeout_labels: Vec<&str> = timeouts.iter().map(|(_, l)| *l).collect();
        let unload_row = make_combo_row(
            "Unload model when idle",
            Some("Free RAM/VRAM after a period without dictation"),
            &timeout_labels,
        );
        unload_row.set_selected(
            timeouts
                .iter()
                .position(|(t, _)| *t == s.model_unload_timeout)
                .unwrap_or(4) as u32,
        );
        let c = ctx.core.clone();
        unload_row.connect_selected_notify(move |r| {
            let val = timeouts
                .get(r.selected() as usize)
                .map(|(t, _)| *t)
                .unwrap_or(ModelUnloadTimeout::Min5);
            c.update_settings(|cfg| cfg.model_unload_timeout = val);
        });
        app_group.add(&unload_row);

        let theme_row = make_combo_row("Appearance", None, &["Follow system", "Light", "Dark"]);
        theme_row.set_selected(match s.theme {
            Theme::System => 0,
            Theme::Light => 1,
            Theme::Dark => 2,
        });
        let c = ctx.core.clone();
        theme_row.connect_selected_notify(move |r| {
            let theme = match r.selected() {
                1 => Theme::Light,
                2 => Theme::Dark,
                _ => Theme::System,
            };
            c.update_settings(|cfg| cfg.theme = theme);
            apply_theme(theme);
        });
        app_group.add(&theme_row);

        let exp_group = adw::PreferencesGroup::builder()
            .title("Experimental")
            .visible(s.experimental_enabled)
            .build();

        let exp_row = adw::SwitchRow::builder()
            .title("Experimental features")
            .subtitle("Show LLM post-processing, accelerator, VAD, and language detection options")
            .active(s.experimental_enabled)
            .build();
        {
            let c = ctx.core.clone();
            let eg = exp_group.clone();
            let refresh_sb = ctx.refresh_sidebar.clone();
            exp_row.connect_active_notify(move |r| {
                let on = r.is_active();
                c.update_settings(|cfg| cfg.experimental_enabled = on);
                eg.set_visible(on);
                refresh_sb();
            });
        }
        app_group.add(&exp_row);
        page.add(&app_group);

        // ── 2. Text Injection & Clipboard ───────────────────────────────────
        let inject_group = adw::PreferencesGroup::builder()
            .title("Text injection")
            .description("How dictated text is inserted into the active application.")
            .build();

        let paste_methods = [
            (PasteMethod::IBus, "IBus native (zero-clipboard, GNOME Wayland)"),
            (PasteMethod::ShiftInsert, "Clipboard + Shift+Insert"),
            (PasteMethod::CtrlV, "Clipboard + Ctrl+V"),
            (PasteMethod::CtrlShiftV, "Clipboard + Ctrl+Shift+V"),
            (PasteMethod::Direct, "Direct typing (wtype / dotool / ydotool)"),
            (PasteMethod::ExternalScript, "External script"),
            (PasteMethod::None, "Clipboard only (no automatic paste)"),
        ];
        let pm_labels: Vec<&str> = paste_methods.iter().map(|(_, l)| *l).collect();
        let pm_row = make_combo_row("Paste method", None, &pm_labels);
        pm_row.set_selected(
            paste_methods
                .iter()
                .position(|(m, _)| *m == s.paste_method)
                .unwrap_or(0) as u32,
        );

        let script_row = adw::EntryRow::builder()
            .title("External script path")
            .text(s.external_script_path.as_deref().unwrap_or(""))
            .show_apply_button(true)
            .visible(s.paste_method == PasteMethod::ExternalScript)
            .build();
        {
            let c = ctx.core.clone();
            let sr = script_row.clone();
            pm_row.connect_selected_notify(move |r| {
                let val = paste_methods
                    .get(r.selected() as usize)
                    .map(|(m, _)| *m)
                    .unwrap_or(PasteMethod::IBus);
                c.update_settings(|cfg| cfg.paste_method = val);
                sr.set_visible(val == PasteMethod::ExternalScript);
            });
        }
        inject_group.add(&pm_row);

        let ibus_fb_row = adw::SwitchRow::builder()
            .title("IBus automatic clipboard fallback")
            .subtitle("Fall back to clipboard paste in Electron/XWayland apps without an IBus text target")
            .active(s.ibus_fallback_to_clipboard)
            .build();
        let c = ctx.core.clone();
        ibus_fb_row.connect_active_notify(move |r| {
            let on = r.is_active();
            c.update_settings(|cfg| cfg.ibus_fallback_to_clipboard = on);
        });
        inject_group.add(&ibus_fb_row);

        let fb_methods = [
            (PasteMethod::ShiftInsert, "Shift+Insert"),
            (PasteMethod::CtrlV, "Ctrl+V"),
            (PasteMethod::CtrlShiftV, "Ctrl+Shift+V"),
            (PasteMethod::Direct, "Direct typing"),
        ];
        let fb_labels: Vec<&str> = fb_methods.iter().map(|(_, l)| *l).collect();
        let fb_row = make_combo_row("IBus fallback method", None, &fb_labels);
        fb_row.set_selected(
            fb_methods
                .iter()
                .position(|(m, _)| *m == s.ibus_fallback_paste_method)
                .unwrap_or(0) as u32,
        );
        let c = ctx.core.clone();
        fb_row.connect_selected_notify(move |r| {
            let val = fb_methods
                .get(r.selected() as usize)
                .map(|(m, _)| *m)
                .unwrap_or(PasteMethod::ShiftInsert);
            c.update_settings(|cfg| cfg.ibus_fallback_paste_method = val);
        });
        inject_group.add(&fb_row);

        let tools = [
            (TypingTool::Auto, "Automatic"),
            (TypingTool::Wtype, "wtype"),
            (TypingTool::Kwtype, "kwtype (KDE)"),
            (TypingTool::Dotool, "dotool"),
            (TypingTool::Ydotool, "ydotool"),
            (TypingTool::Xdotool, "xdotool (X11)"),
        ];
        let tool_labels: Vec<&str> = tools.iter().map(|(_, l)| *l).collect();
        let tool_row = make_combo_row("Keystroke / typing tool", None, &tool_labels);
        tool_row.set_selected(
            tools
                .iter()
                .position(|(t, _)| *t == s.typing_tool)
                .unwrap_or(0) as u32,
        );
        let c = ctx.core.clone();
        tool_row.connect_selected_notify(move |r| {
            let val = tools
                .get(r.selected() as usize)
                .map(|(t, _)| *t)
                .unwrap_or(TypingTool::Auto);
            c.update_settings(|cfg| cfg.typing_tool = val);
        });
        inject_group.add(&tool_row);

        let clip_row = make_combo_row(
            "Clipboard handling",
            None,
            &[
                "Preserve previous clipboard",
                "Leave transcript in clipboard",
            ],
        );
        clip_row.set_selected(if s.clipboard_handling == ClipboardHandling::CopyToClipboard {
            1
        } else {
            0
        });
        let c = ctx.core.clone();
        clip_row.connect_selected_notify(move |r| {
            let val = if r.selected() == 1 {
                ClipboardHandling::CopyToClipboard
            } else {
                ClipboardHandling::DontModify
            };
            c.update_settings(|cfg| cfg.clipboard_handling = val);
        });
        inject_group.add(&clip_row);

        let auto_submit = adw::SwitchRow::builder()
            .title("Auto-submit after paste")
            .subtitle("Press Enter automatically after inserting text")
            .active(s.auto_submit)
            .build();
        let c = ctx.core.clone();
        auto_submit.connect_active_notify(move |r| {
            let on = r.is_active();
            c.update_settings(|cfg| cfg.auto_submit = on);
        });
        inject_group.add(&auto_submit);

        let submit_keys = [
            (AutoSubmitKey::Enter, "Enter"),
            (AutoSubmitKey::CtrlEnter, "Ctrl+Enter"),
        ];
        let sk_labels: Vec<&str> = submit_keys.iter().map(|(_, l)| *l).collect();
        let sk_row = make_combo_row("Auto-submit key", None, &sk_labels);
        sk_row.set_selected(if s.auto_submit_key == AutoSubmitKey::CtrlEnter {
            1
        } else {
            0
        });
        let c = ctx.core.clone();
        sk_row.connect_selected_notify(move |r| {
            let val = if r.selected() == 1 {
                AutoSubmitKey::CtrlEnter
            } else {
                AutoSubmitKey::Enter
            };
            c.update_settings(|cfg| cfg.auto_submit_key = val);
        });
        inject_group.add(&sk_row);

        let ctx_sc = ctx.clone();
        script_row.connect_apply(move |r| {
            let t = r.text().trim().to_string();
            ctx_sc.core.update_settings(|cfg| {
                cfg.external_script_path = if t.is_empty() { None } else { Some(t) };
            });
            ctx_sc.toast("External script path saved");
        });
        inject_group.add(&script_row);
        page.add(&inject_group);

        // ── 3. Transcription Tuning & Hardware Accelerator ──────────────────
        let tr_group = adw::PreferencesGroup::builder()
            .title("Transcription")
            .build();

        tr_group.add(&build_accelerator_row(ctx));

        let vad_row = adw::SwitchRow::builder()
            .title("Voice activity detection (VAD)")
            .subtitle("Trim leading and trailing silence before transcription")
            .active(s.vad_enabled)
            .build();
        let c = ctx.core.clone();
        vad_row.connect_active_notify(move |r| {
            let on = r.is_active();
            c.update_settings(|cfg| cfg.vad_enabled = on);
        });
        tr_group.add(&vad_row);

        let chunk_row = adw::SwitchRow::builder()
            .title("Long-form chunking")
            .subtitle("Split long recordings on speech boundaries for better accuracy")
            .active(s.long_form_chunking)
            .build();
        let c = ctx.core.clone();
        chunk_row.connect_active_notify(move |r| {
            let on = r.is_active();
            c.update_settings(|cfg| cfg.long_form_chunking = on);
        });
        tr_group.add(&chunk_row);

        let filler_row = adw::SwitchRow::builder()
            .title("Remove filler words")
            .subtitle("Strip hesitations such as \"uh\" and \"um\"")
            .active(s.filler_word_removal_enabled)
            .build();
        let c = ctx.core.clone();
        filler_row.connect_active_notify(move |r| {
            let on = r.is_active();
            c.update_settings(|cfg| cfg.filler_word_removal_enabled = on);
        });
        tr_group.add(&filler_row);

        let lead_space_row = adw::SwitchRow::builder()
            .title("Smart leading space (IBus)")
            .subtitle("Insert a space before dictation when IBus detects preceding text without whitespace")
            .active(s.auto_leading_space)
            .build();
        let c = ctx.core.clone();
        lead_space_row.connect_active_notify(move |r| {
            let on = r.is_active();
            c.update_settings(|cfg| cfg.auto_leading_space = on);
        });
        tr_group.add(&lead_space_row);

        let space_row = adw::SwitchRow::builder()
            .title("Append trailing space")
            .subtitle("Add a space after each dictation for continuous writing")
            .active(s.append_trailing_space)
            .build();
        let c = ctx.core.clone();
        space_row.connect_active_notify(move |r| {
            let on = r.is_active();
            c.update_settings(|cfg| cfg.append_trailing_space = on);
        });
        tr_group.add(&space_row);
        page.add(&tr_group);

        // ── 4. Custom Vocabulary ────────────────────────────────────────────
        page.add(&build_custom_words_group(ctx));

        // ── 5. Text Replacements / Voice Snippets ───────────────────────────
        page.add(&build_replacements_group(ctx));

        // ── 6. History Retention ────────────────────────────────────────────
        let hist_group = adw::PreferencesGroup::builder()
            .title("History &amp; recordings")
            .build();

        let limit_adj = gtk::Adjustment::new(s.history_limit as f64, 0.0, 10000.0, 25.0, 100.0, 0.0);
        let limit_row = adw::SpinRow::builder()
            .title("Maximum unsaved entries")
            .subtitle("Saved (starred) items are always kept")
            .adjustment(&limit_adj)
            .build();
        let c = ctx.core.clone();
        limit_row.connect_value_notify(move |r| {
            let v = r.value().round().max(0.0) as usize;
            c.update_settings(|cfg| cfg.history_limit = v);
        });
        hist_group.add(&limit_row);

        let retentions = [
            (RecordingRetentionPeriod::PreserveLimit, "Keep up to history limit"),
            (RecordingRetentionPeriod::Days3, "Delete after 3 days"),
            (RecordingRetentionPeriod::Weeks2, "Delete after 2 weeks"),
            (RecordingRetentionPeriod::Months3, "Delete after 3 months"),
            (RecordingRetentionPeriod::Never, "Keep forever"),
        ];
        let ret_labels: Vec<&str> = retentions.iter().map(|(_, l)| *l).collect();
        let ret_row = make_combo_row("Recording retention", None, &ret_labels);
        ret_row.set_selected(
            retentions
                .iter()
                .position(|(p, _)| *p == s.recording_retention_period)
                .unwrap_or(0) as u32,
        );
        let c = ctx.core.clone();
        ret_row.connect_selected_notify(move |r| {
            let val = retentions
                .get(r.selected() as usize)
                .map(|(p, _)| *p)
                .unwrap_or(RecordingRetentionPeriod::PreserveLimit);
            c.update_settings(|cfg| cfg.recording_retention_period = val);
        });
        hist_group.add(&ret_row);
        page.add(&hist_group);

        // ── 7. Experimental Controls ────────────────────────────────────────
        let pp_row = adw::SwitchRow::builder()
            .title("LLM post-processing")
            .subtitle("Show the Post-Processing page to polish transcripts with an LLM")
            .active(s.post_process_enabled)
            .build();
        {
            let c = ctx.core.clone();
            let refresh_sb = ctx.refresh_sidebar.clone();
            pp_row.connect_active_notify(move |r| {
                let on = r.is_active();
                c.update_settings(|cfg| cfg.post_process_enabled = on);
                refresh_sb();
            });
        }
        exp_group.add(&pp_row);

        let vad_backend_row = make_combo_row(
            "VAD engine",
            None,
            &["Silero (GGUF)", "Earshot (WebRTC)"],
        );
        vad_backend_row.set_selected(if s.vad_backend == VadBackend::Earshot {
            1
        } else {
            0
        });
        let c = ctx.core.clone();
        vad_backend_row.connect_selected_notify(move |r| {
            let val = if r.selected() == 1 {
                VadBackend::Earshot
            } else {
                VadBackend::Silero
            };
            c.update_settings(|cfg| cfg.vad_backend = val);
        });
        exp_group.add(&vad_backend_row);

        let ld_row = make_combo_row("Spoken language detection", None, &["When needed", "Always"]);
        ld_row.set_selected(if s.language_detection == LanguageDetectionMode::Always {
            1
        } else {
            0
        });
        let c = ctx.core.clone();
        ld_row.connect_selected_notify(move |r| {
            let val = if r.selected() == 1 {
                LanguageDetectionMode::Always
            } else {
                LanguageDetectionMode::WhenNeeded
            };
            c.update_settings(|cfg| cfg.language_detection = val);
        });
        exp_group.add(&ld_row);
        page.add(&exp_group);

        Self { widget: page.widget }
    }
}

#[derive(Clone, Debug)]
struct AcceleratorChoice {
    label: String,
    accelerator: TranscribeAcceleratorSetting,
    gpu_device: Option<String>,
}

/// Hardware accelerator selector matching Handy's `AccelerationSelector`:
/// lists Auto, each detected Vulkan/GPU device with VRAM (e.g. Radeon 780M,
/// RTX 4060), and CPU, and reloads the active model when changed.
fn build_accelerator_row(ctx: &UiContext) -> adw::ComboRow {
    let row = make_combo_row(
        "Hardware accelerator",
        Some("Device used by transcribe-cpp for offline inference"),
        &["Detecting compute devices…"],
    );
    row.set_sensitive(false);

    let choices: Rc<RefCell<Vec<AcceleratorChoice>>> = Rc::new(RefCell::new(Vec::new()));
    let syncing = Rc::new(RefCell::new(true));

    // Probe transcribe-cpp worker off the GTK main thread so startup stays instant
    let (tx, rx) = async_channel::bounded::<transcription::AvailableAccelerators>(1);
    let tm_probe = ctx.core.transcription_manager.clone();
    std::thread::spawn(move || {
        let avail = transcription::get_available_accelerators(&tm_probe);
        let _ = tx.send_blocking(avail);
    });

    {
        let row_c = row.clone();
        let choices_c = choices.clone();
        let syncing_c = syncing.clone();
        let core_c = ctx.core.clone();

        glib::spawn_future_local(async move {
            let Ok(avail) = rx.recv().await else {
                return;
            };
            let mut opts = Vec::new();
            if avail.transcribe.iter().any(|a| a == "auto") {
                opts.push(AcceleratorChoice {
                    label: "Auto".to_string(),
                    accelerator: TranscribeAcceleratorSetting::Auto,
                    gpu_device: None,
                });
            }
            if avail.transcribe.iter().any(|a| a == "gpu") {
                for dev in avail.gpu_devices {
                    let label = if dev.total_vram_mb >= 1024 {
                        format!(
                            "{} ({:.1} GB)",
                            dev.name,
                            dev.total_vram_mb as f64 / 1024.0
                        )
                    } else if dev.total_vram_mb > 0 {
                        format!("{} ({} MB)", dev.name, dev.total_vram_mb)
                    } else {
                        dev.name
                    };
                    opts.push(AcceleratorChoice {
                        label,
                        accelerator: TranscribeAcceleratorSetting::Gpu,
                        gpu_device: Some(dev.id),
                    });
                }
            }
            if avail.transcribe.iter().any(|a| a == "cpu") {
                opts.push(AcceleratorChoice {
                    label: "CPU".to_string(),
                    accelerator: TranscribeAcceleratorSetting::Cpu,
                    gpu_device: None,
                });
            }
            if opts.is_empty() {
                opts.push(AcceleratorChoice {
                    label: "Auto".to_string(),
                    accelerator: TranscribeAcceleratorSetting::Auto,
                    gpu_device: None,
                });
            }

            let cfg = core_c.settings();
            let sel_idx = opts
                .iter()
                .position(|o| {
                    o.accelerator == cfg.transcribe_accelerator && o.gpu_device == cfg.transcribe_gpu_device
                })
                .unwrap_or(0) as u32;

            let labels: Vec<&str> = opts.iter().map(|o| o.label.as_str()).collect();
            let model = gtk::StringList::new(&labels);
            *syncing_c.borrow_mut() = true;
            *choices_c.borrow_mut() = opts;
            row_c.set_model(Some(&model));
            row_c.set_selected(sel_idx);
            row_c.set_sensitive(true);
            *syncing_c.borrow_mut() = false;
        });
    }

    {
        let ctx_sel = ctx.clone();
        let choices_c = choices.clone();
        let syncing_c = syncing.clone();
        row.connect_selected_notify(move |r| {
            if *syncing_c.borrow() {
                return;
            }
            let Some(choice) = choices_c.borrow().get(r.selected() as usize).cloned() else {
                return;
            };
            ctx_sel.core.update_settings(|cfg| {
                cfg.transcribe_gpu_device = choice.gpu_device.clone();
                cfg.transcribe_accelerator = choice.accelerator;
            });
            let tm = ctx_sel.core.transcription_manager.clone();
            tm.reload_model_on_next_use();
            std::thread::spawn(move || {
                if tm.is_model_loaded() {
                    let _ = tm.unload_model();
                    tm.initiate_model_load(false);
                }
            });
            ctx_sel.toast(&format!("Accelerator set to {}", choice.label));
        });
    }

    row
}

fn build_custom_words_group(ctx: &UiContext) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title("Custom vocabulary")
        .description("Names, acronyms, and technical terms corrected automatically after transcription.")
        .build();

    let expander = adw::ExpanderRow::builder()
        .title("Custom words")
        .use_markup(false)
        .build();
    group.add(&expander);

    let add_row = adw::EntryRow::builder()
        .title("Add words (comma-separated)")
        .show_apply_button(true)
        .build();
    expander.add_row(&add_row);

    let chips_row = adw::PreferencesRow::builder()
        .activatable(false)
        .selectable(false)
        .build();
    let wrap_box = adw::WrapBox::builder()
        .child_spacing(6)
        .line_spacing(6)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    chips_row.set_child(Some(&wrap_box));
    expander.add_row(&chips_row);

    type RebuildSlot = Rc<RefCell<Option<Rc<dyn Fn()>>>>;
    let rebuild: RebuildSlot = Rc::new(RefCell::new(None));
    let rebuild_fn: Rc<dyn Fn()> = {
        let ctx = ctx.clone();
        let wrap_box = wrap_box.clone();
        let chips_row = chips_row.clone();
        let expander = expander.clone();
        let rebuild_self = rebuild.clone();

        Rc::new(move || {
            while let Some(c) = wrap_box.first_child() {
                wrap_box.remove(&c);
            }
            let words = ctx.core.settings().custom_words;
            chips_row.set_visible(!words.is_empty());

            if words.is_empty() {
                expander.set_subtitle("No custom words added");
            } else {
                let preview = words.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
                let suffix = if words.len() > 5 { "…" } else { "" };
                let unit = if words.len() == 1 { "word" } else { "words" };
                expander.set_subtitle(&format!("{} {unit} · {preview}{suffix}", words.len()));
            }

            for word in words {
                let chip = gtk::Box::builder()
                    .orientation(gtk::Orientation::Horizontal)
                    .spacing(2)
                    .valign(gtk::Align::Center)
                    .css_classes(["untype-lang-chip"])
                    .build();
                chip.append(&gtk::Label::new(Some(&word)));

                let x_btn = gtk::Button::builder()
                    .icon_name("window-close-symbolic")
                    .tooltip_text(format!("Remove \"{word}\""))
                    .css_classes(["flat", "untype-lang-chip-x"])
                    .build();

                let c = ctx.core.clone();
                let rb_ref = rebuild_self.clone();
                let w = word.clone();
                x_btn.connect_clicked(move |_| {
                    c.update_settings(|cfg| cfg.custom_words.retain(|x| x != &w));
                    if let Some(ref f) = *rb_ref.borrow() {
                        f();
                    }
                });
                chip.append(&x_btn);
                wrap_box.append(&chip);
            }
        })
    };
    *rebuild.borrow_mut() = Some(rebuild_fn.clone());
    rebuild_fn();

    let ctx_a = ctx.clone();
    let rb = rebuild_fn.clone();
    add_row.connect_apply(move |entry| {
        let raw = entry.text().to_string();
        let incoming: Vec<String> = raw
            .split([',', ';', '\n'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.len() <= 60)
            .collect();
        if incoming.is_empty() {
            return;
        }
        let mut added = 0usize;
        ctx_a.core.update_settings(|cfg| {
            for w in incoming {
                if !cfg.custom_words.iter().any(|x| x.eq_ignore_ascii_case(&w)) {
                    cfg.custom_words.push(w);
                    added += 1;
                }
            }
        });
        entry.set_text("");
        rb();
        if added > 1 {
            ctx_a.toast(&format!("Added {added} custom words"));
        }
    });

    group
}

fn build_replacements_group(ctx: &UiContext) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title("Text replacements &amp; voice snippets")
        .description("Replace spoken trigger phrases with exact text (runs offline before injection).")
        .build();

    let add_btn = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .label("Add Snippet")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    group.set_header_suffix(Some(&add_btn));

    let list_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    group.add(&list_box);

    let rebuild: Rc<dyn Fn()> = {
        let ctx = ctx.clone();
        let list_box = list_box.clone();
        Rc::new(move || {
            while let Some(c) = list_box.first_child() {
                list_box.remove(&c);
            }
            let rules = ctx.core.settings().text_replacements;
            if rules.is_empty() {
                let empty = adw::ActionRow::builder()
                    .title("No text replacements yet")
                    .subtitle("Example: \"my email\" → \"you@example.com\"")
                    .build();
                list_box.append(&empty);
                return;
            }
            for rule in rules {
                let row = adw::ActionRow::builder()
                    .title(&rule.trigger)
                    .subtitle(&rule.replacement)
                    .use_markup(false)
                    .build();

                let sw = gtk::Switch::builder()
                    .active(rule.enabled)
                    .valign(gtk::Align::Center)
                    .build();
                let c_sw = ctx.core.clone();
                let id_sw = rule.id.clone();
                sw.connect_active_notify(move |s| {
                    let on = s.is_active();
                    c_sw.update_settings(|cfg| {
                        if let Some(r) = cfg.text_replacements.iter_mut().find(|r| r.id == id_sw) {
                            r.enabled = on;
                        }
                    });
                });
                row.add_suffix(&sw);

                let del = gtk::Button::builder()
                    .icon_name("user-trash-symbolic")
                    .tooltip_text("Delete snippet")
                    .valign(gtk::Align::Center)
                    .css_classes(["flat"])
                    .build();
                let c_del = ctx.core.clone();
                let id_del = rule.id.clone();
                let lb = list_box.clone();
                let row_ref = row.clone();
                del.connect_clicked(move |_| {
                    c_del.update_settings(|cfg| {
                        cfg.text_replacements.retain(|r| r.id != id_del);
                    });
                    lb.remove(&row_ref);
                });
                row.add_suffix(&del);
                list_box.append(&row);
            }
        })
    };
    rebuild();

    let ctx_add = ctx.clone();
    let rb = rebuild.clone();
    add_btn.connect_clicked(move |_| {
        let dialog = adw::AlertDialog::new(
            Some("Add Text Replacement"),
            Some("Whenever Untype hears the trigger phrase, it substitutes the replacement text."),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("add", "Add");
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("add"));

        let form = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let trig_entry = gtk::Entry::builder()
            .placeholder_text("Spoken trigger (e.g. my email)")
            .build();
        let repl_entry = gtk::Entry::builder()
            .placeholder_text("Replacement text (e.g. alice@example.com)")
            .build();
        let case_check = gtk::CheckButton::with_label("Case sensitive");
        form.append(&trig_entry);
        form.append(&repl_entry);
        form.append(&case_check);
        dialog.set_extra_child(Some(&form));

        let ctx_c = ctx_add.clone();
        let rb_c = rb.clone();
        dialog.connect_response(None, move |_, resp| {
            if resp == "add" {
                let trigger = trig_entry.text().trim().to_string();
                let replacement = repl_entry.text().to_string();
                if trigger.is_empty() {
                    return;
                }
                let id = format!("snip-{}", chrono::Utc::now().timestamp_millis());
                ctx_c.core.update_settings(|cfg| {
                    cfg.text_replacements.push(TextReplacement {
                        id,
                        trigger,
                        replacement,
                        case_sensitive: case_check.is_active(),
                        enabled: true,
                    });
                });
                rb_c();
                ctx_c.toast("Snippet added");
            }
        });
        dialog.present(Some(&ctx_add.window));
    });

    group
}
