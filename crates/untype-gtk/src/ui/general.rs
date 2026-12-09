//! General page — Shortcut, Auto-stop on silence, Languages, Active Model, Audio.
//! Follows GNOME HIG PreferencesPage / PreferencesGroup patterns cleanly.

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use untype_core::audio_feedback::{play_test_sound, SoundType};
use untype_core::audio_toolkit::audio::list_output_devices;
use untype_core::catalog;
use untype_core::languages::language_name;
use untype_core::settings::SoundTheme;
use untype_core::shortcut;

use crate::ui::{make_badge, make_combo_row, UiContext, WidePage};

pub struct GeneralPage {
    pub widget: gtk::ScrolledWindow,
    refresh_model: Rc<dyn Fn()>,
    refresh_spoken: Rc<dyn Fn()>,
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

        // Option 1: Title/subtitle row with `+ Language` suffix, followed by an
        // always-visible full-width wrapping blue chip row directly underneath.
        let spoken_header_row = adw::ActionRow::builder()
            .title("Languages you speak")
            .subtitle("Used to grade models and improve automatic language detection")
            .build();
        let spoken_chips_row = adw::PreferencesRow::builder()
            .activatable(false)
            .selectable(false)
            .build();
        let spoken_wrap = adw::WrapBox::builder()
            .child_spacing(6)
            .line_spacing(6)
            .margin_top(10)
            .margin_bottom(10)
            .margin_start(12)
            .margin_end(12)
            .build();
        spoken_chips_row.set_child(Some(&spoken_wrap));

        let refresh_spoken: Rc<dyn Fn()> = {
            let core_sp = ctx.core.clone();
            let wrap = spoken_wrap.clone();
            Rc::new(move || {
                while let Some(c) = wrap.first_child() {
                    wrap.remove(&c);
                }
                let langs =
                    catalog::effective_spoken_languages(&core_sp.settings().spoken_languages);
                let can_remove = langs.len() > 1;
                for code in langs {
                    let display = language_name(&code);
                    let chip = gtk::Box::builder()
                        .orientation(gtk::Orientation::Horizontal)
                        .spacing(2)
                        .valign(gtk::Align::Center)
                        .css_classes(["untype-lang-chip"])
                        .build();
                    chip.append(&gtk::Label::new(Some(&display)));

                    let x_btn = gtk::Button::builder()
                        .icon_name("window-close-symbolic")
                        .sensitive(can_remove)
                        .tooltip_text(if can_remove {
                            format!("Remove {display}")
                        } else {
                            "Keep at least one spoken language".to_string()
                        })
                        .css_classes(["flat", "untype-lang-chip-x"])
                        .build();
                    let core_rm = core_sp.clone();
                    let code_rm = code.clone();
                    x_btn.connect_clicked(move |_| {
                        let mut cur = catalog::effective_spoken_languages(
                            &core_rm.settings().spoken_languages,
                        );
                        if cur.len() > 1 {
                            cur.retain(|c| c != &code_rm);
                            core_rm.update_settings(|s| s.spoken_languages = cur);
                        }
                    });
                    chip.append(&x_btn);
                    wrap.append(&chip);
                }
            })
        };
        refresh_spoken();

        let add_lang_btn = build_add_language_button(&ctx.core);
        spoken_header_row.add_suffix(&add_lang_btn);
        lang_group.add(&spoken_header_row);
        lang_group.add(&spoken_chips_row);

        let mut lang_codes: Vec<String> = vec!["auto".to_string()];
        let mut lang_labels_owned: Vec<String> = vec!["Automatic detection".to_string()];
        for code in catalog::offered_languages() {
            lang_labels_owned.push(language_name(&code));
            lang_codes.push(code);
        }
        let lang_label_refs: Vec<&str> = lang_labels_owned.iter().map(String::as_str).collect();
        let lang_row = make_combo_row(
            "Recognition language",
            Some("Choose a fixed language or let Untype detect it automatically"),
            &lang_label_refs,
        );
        let cur_lang_idx = lang_codes
            .iter()
            .position(|code| *code == settings.selected_language)
            .unwrap_or(0) as u32;
        lang_row.set_selected(cur_lang_idx);
        let core_l = ctx.core.clone();
        lang_row.connect_selected_notify(move |row| {
            let code = lang_codes
                .get(row.selected() as usize)
                .map(String::as_str)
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
            refresh_spoken,
        }
    }

    pub fn refresh(&self) {
        (self.refresh_model)();
        (self.refresh_spoken)();
    }
}

fn build_add_language_button(core: &untype_core::UntypeCore) -> gtk::MenuButton {
    let pop = gtk::Popover::new();
    let outer = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .width_request(250)
        .height_request(300)
        .build();

    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search languages…")
        .build();
    outer.append(&search);

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build();
    let list_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    scroller.set_child(Some(&list_box));
    outer.append(&scroller);

    let all_langs: Rc<Vec<(String, String)>> = Rc::new(
        catalog::offered_languages()
            .into_iter()
            .map(|c| {
                let name = language_name(&c);
                (c, name)
            })
            .collect(),
    );

    type PopCallback = Rc<dyn Fn()>;
    type WeakPopCallback = Weak<dyn Fn()>;
    let pop_slot: Rc<RefCell<Option<WeakPopCallback>>> = Rc::new(RefCell::new(None));
    let schedule_populate: PopCallback = {
        let slot = pop_slot.clone();
        Rc::new(move || {
            let slot_c = slot.clone();
            glib::idle_add_local_once(move || {
                let f = slot_c.borrow().as_ref().and_then(Weak::upgrade);
                if let Some(f) = f {
                    f();
                }
            });
        })
    };

    let populate_fn: Rc<dyn Fn()> = {
        let core = core.clone();
        let search = search.clone();
        let list_box = list_box.clone();
        let all_langs = all_langs.clone();
        let schedule = schedule_populate.clone();

        Rc::new(move || {
            while let Some(c) = list_box.first_child() {
                list_box.remove(&c);
            }
            let query = search.text().trim().to_lowercase();
            let current = catalog::effective_spoken_languages(&core.settings().spoken_languages);
            let can_remove = current.len() > 1;

            // Selected languages first (in chosen order), then remaining alphabetically.
            let mut ordered: Vec<&(String, String)> = Vec::with_capacity(all_langs.len());
            for code in &current {
                if let Some(pair) = all_langs.iter().find(|(c, _)| c == code) {
                    ordered.push(pair);
                }
            }
            for pair in all_langs.iter() {
                if !current.contains(&pair.0) {
                    ordered.push(pair);
                }
            }

            let mut any = false;
            for (code, name) in ordered {
                if !query.is_empty()
                    && !name.to_lowercase().contains(&query)
                    && !code.to_lowercase().contains(&query)
                {
                    continue;
                }
                any = true;
                let picked = current.contains(code);
                let locked = picked && !can_remove;

                let rh = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let name_lbl = gtk::Label::builder()
                    .label(name)
                    .hexpand(true)
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build();
                if picked {
                    name_lbl.add_css_class("heading");
                }
                rh.append(&name_lbl);

                let code_lbl = gtk::Label::builder()
                    .label(code.to_uppercase())
                    .css_classes(["caption", "dim-label"])
                    .build();
                rh.append(&code_lbl);

                if picked {
                    let chk = gtk::Image::from_icon_name("object-select-symbolic");
                    chk.add_css_class(if locked { "dim-label" } else { "accent" });
                    rh.append(&chk);
                }

                let btn = gtk::Button::builder()
                    .child(&rh)
                    .sensitive(!locked)
                    .css_classes(["flat"])
                    .build();

                let core_t = core.clone();
                let code_t = code.clone();
                let sched = schedule.clone();
                btn.connect_clicked(move |_| {
                    let mut next =
                        catalog::effective_spoken_languages(&core_t.settings().spoken_languages);
                    if let Some(pos) = next.iter().position(|c| c == &code_t) {
                        if next.len() > 1 {
                            next.remove(pos);
                        }
                    } else {
                        next.push(code_t.clone());
                    }
                    core_t.update_settings(|s| s.spoken_languages = next);
                    sched();
                });

                list_box.append(&btn);
            }

            if !any {
                let empty = gtk::Label::builder()
                    .label("No matching languages")
                    .margin_top(16)
                    .margin_bottom(16)
                    .css_classes(["caption", "dim-label"])
                    .build();
                list_box.append(&empty);
            }
        })
    };
    *pop_slot.borrow_mut() = Some(Rc::downgrade(&populate_fn));

    {
        let pf = populate_fn.clone();
        search.connect_search_changed(move |_| pf());
    }
    {
        let pf = populate_fn.clone();
        let search_s = search.clone();
        pop.connect_show(move |_| {
            search_s.set_text("");
            pf();
            search_s.grab_focus();
        });
    }

    pop.set_child(Some(&outer));

    gtk::MenuButton::builder()
        .label("Add Language")
        .popover(&pop)
        .valign(gtk::Align::Center)
        .tooltip_text("Add or remove spoken languages")
        .css_classes(["flat"])
        .build()
}
