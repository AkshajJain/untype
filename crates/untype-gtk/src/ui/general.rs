//! General page — Shortcut, Auto-stop on silence, Languages, Active Model, Audio.
//! Follows GNOME HIG PreferencesPage / PreferencesGroup patterns cleanly.

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use untype_core::audio_feedback::{play_test_sound, SoundType};
use untype_core::audio_toolkit::audio::list_output_devices;
use untype_core::settings::SoundTheme;
use untype_core::shortcut;

use crate::ui::{make_badge, make_combo_row, UiContext, WidePage};

pub struct GeneralPage {
    pub widget: gtk::ScrolledWindow,
    refresh_model: std::rc::Rc<dyn Fn()>,
}

impl GeneralPage {
    pub fn new(ctx: &UiContext) -> Self {
        let page = WidePage::new();

        let settings = ctx.core.settings();

        // ── 1. Dictation & Desktop Shortcut Command ─────────────────────────
        let shortcut_group = adw::PreferencesGroup::builder()
            .title("Dictation")
            .description(
                "Bind this command in GNOME Settings → Keyboard → Custom Shortcuts (or your compositor config). Tap once to start, tap again to stop.",
            )
            .build();

        let dictate_btn = gtk::Button::builder()
            .label("Test Dictation")
            .valign(gtk::Align::Center)
            .css_classes(["suggested-action"])
            .build();
        let core_d = ctx.core.clone();
        dictate_btn.connect_clicked(move |_| {
            core_d.toggle_dictation(false);
        });
        shortcut_group.set_header_suffix(Some(&dictate_btn));

        let cmd = shortcut::toggle_command_string(false);
        let cmd_row = adw::ActionRow::builder()
            .title("Toggle dictation command")
            .subtitle(&cmd)
            .use_markup(false)
            .subtitle_selectable(true)
            .build();
        let copy_btn = gtk::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text("Copy command")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        {
            let ctx_c = ctx.clone();
            let cmd_copy = cmd.clone();
            copy_btn.connect_clicked(move |btn| {
                btn.clipboard().set_text(&cmd_copy);
                ctx_c.toast("Copied toggle command");
            });
        }
        cmd_row.add_suffix(&copy_btn);
        shortcut_group.add(&cmd_row);

        // Auto-stop on silence (pairs cleanly with Toggle-only mode)
        let silence_options = ["Off", "3 seconds", "5 seconds", "10 seconds"];
        let silence_values = [0u32, 3, 5, 10];
        let silence_row = make_combo_row(
            "Auto-stop after silence",
            Some("Automatically finish recording after you pause speaking"),
            &silence_options,
        );
        let cur_idx = silence_values
            .iter()
            .position(|&v| v == settings.auto_stop_silence_secs)
            .unwrap_or(0) as u32;
        silence_row.set_selected(cur_idx);
        let core_sil = ctx.core.clone();
        silence_row.connect_selected_notify(move |row| {
            let secs = silence_values.get(row.selected() as usize).copied().unwrap_or(0);
            core_sil.update_settings(|s| s.auto_stop_silence_secs = secs);
        });
        shortcut_group.add(&silence_row);

        page.add(&shortcut_group);

        // ── 2. Active Model Card ────────────────────────────────────────────
        let model_group = adw::PreferencesGroup::builder()
            .title("Speech model")
            .build();
        let active_model_row = adw::ActionRow::builder()
            .title("Active model")
            .use_markup(false)
            .activatable(true)
            .build();
        let model_badge = make_badge("None", "");
        active_model_row.add_suffix(&model_badge);
        active_model_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let ctx_m = ctx.clone();
        active_model_row.connect_activated(move |_| {
            ctx_m.navigate_to("models");
        });
        model_group.add(&active_model_row);
        page.add(&model_group);

        let refresh_model: std::rc::Rc<dyn Fn()> = {
            let core = ctx.core.clone();
            let row = active_model_row.clone();
            let badge = model_badge.clone();
            std::rc::Rc::new(move || {
                let selected = core.settings().selected_model;
                if selected.is_empty() {
                    row.set_subtitle("No model selected — open Models to download one");
                    badge.set_text("Setup needed");
                    badge.remove_css_class("untype-badge-ok");
                    badge.add_css_class("untype-badge-warn");
                } else if let Some(info) = core.model_manager.get_model_info(&selected) {
                    row.set_subtitle(&info.name);
                    if info.is_downloaded {
                        badge.set_text("Ready");
                        badge.remove_css_class("untype-badge-warn");
                        badge.add_css_class("untype-badge-ok");
                    } else {
                        badge.set_text("Not downloaded");
                        badge.remove_css_class("untype-badge-ok");
                        badge.add_css_class("untype-badge-warn");
                    }
                } else {
                    row.set_subtitle(&selected);
                    badge.set_text("Selected");
                }
            })
        };
        refresh_model();

        // ── 3. Language ─────────────────────────────────────────────────────
        let lang_group = adw::PreferencesGroup::builder()
            .title("Language")
            .build();
        let lang_entries: &[(&str, &str)] = &[
            ("auto", "Automatic detection"),
            ("en", "English"),
            ("es", "Spanish"),
            ("fr", "French"),
            ("de", "German"),
            ("it", "Italian"),
            ("pt", "Portuguese"),
            ("nl", "Dutch"),
            ("ru", "Russian"),
            ("ja", "Japanese"),
            ("ko", "Korean"),
            ("zh", "Chinese"),
            ("hi", "Hindi"),
            ("ar", "Arabic"),
            ("pl", "Polish"),
            ("tr", "Turkish"),
            ("uk", "Ukrainian"),
            ("sv", "Swedish"),
        ];
        let lang_labels: Vec<&str> = lang_entries.iter().map(|(_, l)| *l).collect();
        let lang_row = make_combo_row(
            "Recognition language",
            Some("Choose a fixed language or let Untype detect it automatically"),
            &lang_labels,
        );
        let cur_lang_idx = lang_entries
            .iter()
            .position(|(code, _)| *code == settings.selected_language)
            .unwrap_or(0) as u32;
        lang_row.set_selected(cur_lang_idx);
        let core_l = ctx.core.clone();
        lang_row.connect_selected_notify(move |row| {
            let code = lang_entries
                .get(row.selected() as usize)
                .map(|(c, _)| *c)
                .unwrap_or("auto");
            core_l.update_settings(|s| s.selected_language = code.to_string());
        });
        lang_group.add(&lang_row);

        let translate_row = adw::SwitchRow::builder()
            .title("Translate to English")
            .subtitle("Output English text when supported by the active model (e.g. Whisper)")
            .active(settings.translate_to_english)
            .build();
        let core_tr = ctx.core.clone();
        translate_row.connect_active_notify(move |row| {
            let on = row.is_active();
            core_tr.update_settings(|s| s.translate_to_english = on);
        });
        lang_group.add(&translate_row);
        page.add(&lang_group);

        // ── 4. Audio Input & Feedback ───────────────────────────────────────
        let audio_group = adw::PreferencesGroup::builder()
            .title("Sound")
            .build();

        // Microphone selector
        let mut mic_names = vec!["System Default".to_string()];
        if let Ok(devs) = untype_core::list_input_devices() {
            for d in devs {
                if !mic_names.contains(&d.name) {
                    mic_names.push(d.name);
                }
            }
        }
        let mic_refs: Vec<&str> = mic_names.iter().map(String::as_str).collect();
        let mic_row = make_combo_row("Microphone", None, &mic_refs);
        let cur_mic = settings
            .selected_microphone
            .as_deref()
            .and_then(|sel| mic_names.iter().position(|n| n == sel))
            .unwrap_or(0) as u32;
        mic_row.set_selected(cur_mic);
        let core_mic = ctx.core.clone();
        let mic_names_clone = mic_names.clone();
        mic_row.connect_selected_notify(move |row| {
            let idx = row.selected() as usize;
            let picked = if idx == 0 {
                None
            } else {
                mic_names_clone.get(idx).cloned()
            };
            core_mic.update_settings(|s| s.selected_microphone = picked.clone());
            core_mic.audio_manager.invalidate_device_cache();
        });
        audio_group.add(&mic_row);

        // Mute system audio while recording
        let mute_row = adw::SwitchRow::builder()
            .title("Mute system audio while recording")
            .subtitle("Temporarily mutes output via PipeWire (wpctl) or PulseAudio (pactl)")
            .active(settings.mute_while_recording)
            .build();
        let core_mu = ctx.core.clone();
        mute_row.connect_active_notify(move |row| {
            let on = row.is_active();
            core_mu.update_settings(|s| s.mute_while_recording = on);
        });
        audio_group.add(&mute_row);

        // Audio feedback cues
        let feedback_row = adw::SwitchRow::builder()
            .title("Audio feedback")
            .subtitle("Play subtle cues when recording starts and stops")
            .active(settings.audio_feedback)
            .build();
        let core_fb = ctx.core.clone();
        feedback_row.connect_active_notify(move |row| {
            let on = row.is_active();
            core_fb.update_settings(|s| s.audio_feedback = on);
        });
        audio_group.add(&feedback_row);

        // Sound theme + preview button
        let theme_names = ["Marimba", "Pop", "Custom"];
        let theme_row = make_combo_row("Sound theme", None, &theme_names);
        theme_row.set_selected(match settings.sound_theme {
            SoundTheme::Marimba => 0,
            SoundTheme::Pop => 1,
            SoundTheme::Custom => 2,
        });
        let core_st = ctx.core.clone();
        theme_row.connect_selected_notify(move |row| {
            let th = match row.selected() {
                1 => SoundTheme::Pop,
                2 => SoundTheme::Custom,
                _ => SoundTheme::Marimba,
            };
            core_st.update_settings(|s| s.sound_theme = th);
        });
        let preview_btn = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .tooltip_text("Preview sound")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let app_prev = ctx.core.app.clone();
        preview_btn.connect_clicked(move |_| {
            let app = app_prev.clone();
            std::thread::spawn(move || {
                play_test_sound(&app, SoundType::Start);
            });
        });
        theme_row.add_suffix(&preview_btn);
        audio_group.add(&theme_row);

        // Output device selector
        let mut out_names = vec!["Default".to_string()];
        if let Ok(devs) = list_output_devices() {
            for d in devs {
                if !out_names.contains(&d.name) {
                    out_names.push(d.name);
                }
            }
        }
        let out_refs: Vec<&str> = out_names.iter().map(String::as_str).collect();
        let out_row = make_combo_row("Feedback output device", None, &out_refs);
        let cur_out = settings
            .selected_output_device
            .as_deref()
            .and_then(|sel| out_names.iter().position(|n| n == sel))
            .unwrap_or(0) as u32;
        out_row.set_selected(cur_out);
        let core_out = ctx.core.clone();
        let out_names_clone = out_names.clone();
        out_row.connect_selected_notify(move |row| {
            let idx = row.selected() as usize;
            let picked = if idx == 0 {
                None
            } else {
                out_names_clone.get(idx).cloned()
            };
            core_out.update_settings(|s| s.selected_output_device = picked.clone());
        });
        audio_group.add(&out_row);

        // Feedback volume slider
        let vol_row = adw::ActionRow::builder().title("Feedback volume").build();
        let vol_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.05);
        vol_scale.set_value(settings.audio_feedback_volume as f64);
        vol_scale.set_width_request(160);
        vol_scale.set_valign(gtk::Align::Center);
        let core_v = ctx.core.clone();
        vol_scale.connect_value_changed(move |scale| {
            let v = scale.value() as f32;
            core_v.update_settings(|s| s.audio_feedback_volume = v);
        });
        vol_row.add_suffix(&vol_scale);
        audio_group.add(&vol_row);

        page.add(&audio_group);

        Self {
            widget: page.widget,
            refresh_model,
        }
    }

    pub fn refresh(&self) {
        (self.refresh_model)();
    }
}
