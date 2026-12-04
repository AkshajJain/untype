//! Post-Processing page — LLM provider setup (OpenAI, OpenRouter, Anthropic,
//! Groq, Cerebras, Custom/Ollama), model fetch, prompt presets, and shortcut.

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use untype_core::context::async_runtime;
use untype_core::llm_client;
use untype_core::settings::{LLMPrompt, PostProcessApiFormat};
use untype_core::shortcut;

use crate::ui::UiContext;

pub struct PostProcessingPage {
    pub widget: adw::PreferencesPage,
}

impl PostProcessingPage {
    pub fn new(ctx: &UiContext) -> Self {
        let page = adw::PreferencesPage::new();
        page.set_title("Post-Processing");
        page.set_icon_name(Some("document-edit-symbolic"));

        let s = ctx.core.settings();

        // ── 1. Provider & Model ─────────────────────────────────────────────
        let api_group = adw::PreferencesGroup::builder()
            .title("LLM provider")
            .description("Optional cleanup pass using OpenAI-compatible, Anthropic, or local Ollama endpoints.")
            .build();

        let providers = s.post_process_providers.clone();
        let provider_ids: Vec<String> = providers.iter().map(|p| p.id.clone()).collect();
        let provider_labels: Vec<&str> = providers.iter().map(|p| p.label.as_str()).collect();

        let provider_row = adw::ComboRow::builder()
            .title("Provider")
            .model(&gtk::StringList::new(&provider_labels))
            .build();
        let cur_prov_idx = provider_ids
            .iter()
            .position(|id| *id == s.post_process_provider_id)
            .unwrap_or(0) as u32;
        provider_row.set_selected(cur_prov_idx);
        api_group.add(&provider_row);

        let cur_provider = s
            .active_post_process_provider()
            .cloned()
            .unwrap_or_else(|| providers[0].clone());

        let base_url_row = adw::EntryRow::builder()
            .title("Base URL")
            .text(&cur_provider.base_url)
            .show_apply_button(true)
            .visible(cur_provider.allow_base_url_edit)
            .build();
        api_group.add(&base_url_row);

        let api_fmt_row = adw::ComboRow::builder()
            .title("API format")
            .model(&gtk::StringList::new(&["OpenAI-compatible", "Anthropic"]))
            .visible(cur_provider.allow_base_url_edit)
            .build();
        api_fmt_row.set_selected(if cur_provider.api_format == PostProcessApiFormat::Anthropic {
            1
        } else {
            0
        });
        api_group.add(&api_fmt_row);

        let initial_key = s
            .post_process_api_keys
            .get(&cur_provider.id)
            .cloned()
            .unwrap_or_default();
        let api_key_row = adw::PasswordEntryRow::builder()
            .title("API key")
            .text(&initial_key)
            .show_apply_button(true)
            .build();
        api_group.add(&api_key_row);

        let initial_model = s
            .post_process_models
            .get(&cur_provider.id)
            .cloned()
            .unwrap_or_default();
        let model_row = adw::EntryRow::builder()
            .title("Model ID")
            .text(&initial_model)
            .show_apply_button(true)
            .build();

        let fetch_btn = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text("Fetch available models from endpoint")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        model_row.add_suffix(&fetch_btn);
        api_group.add(&model_row);

        let fetched_models_row = adw::ComboRow::builder()
            .title("Available models")
            .subtitle("Pick a fetched model to fill Model ID")
            .visible(false)
            .build();
        api_group.add(&fetched_models_row);

        let syncing = Rc::new(RefCell::new(false));
        let fetched_list: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

        // Provider switch handler
        {
            let core = ctx.core.clone();
            let ids = provider_ids.clone();
            let base_url_row = base_url_row.clone();
            let api_fmt_row = api_fmt_row.clone();
            let api_key_row = api_key_row.clone();
            let model_row = model_row.clone();
            let fetched_models_row = fetched_models_row.clone();
            let syncing = syncing.clone();

            provider_row.connect_selected_notify(move |r| {
                let Some(id) = ids.get(r.selected() as usize).cloned() else {
                    return;
                };
                *syncing.borrow_mut() = true;
                let updated = core.update_settings(|cfg| cfg.post_process_provider_id = id.clone());
                if let Some(p) = updated.post_process_provider(&id) {
                    base_url_row.set_visible(p.allow_base_url_edit);
                    base_url_row.set_text(&p.base_url);
                    api_fmt_row.set_visible(p.allow_base_url_edit);
                    api_fmt_row.set_selected(if p.api_format == PostProcessApiFormat::Anthropic {
                        1
                    } else {
                        0
                    });
                }
                api_key_row.set_text(
                    updated
                        .post_process_api_keys
                        .get(&id)
                        .map(String::as_str)
                        .unwrap_or(""),
                );
                model_row.set_text(
                    updated
                        .post_process_models
                        .get(&id)
                        .map(String::as_str)
                        .unwrap_or(""),
                );
                fetched_models_row.set_visible(false);
                *syncing.borrow_mut() = false;
            });
        }

        // Base URL apply
        {
            let ctx_u = ctx.clone();
            base_url_row.connect_apply(move |r| {
                let url = r.text().trim().to_string();
                ctx_u.core.update_settings(|cfg| {
                    let pid = cfg.post_process_provider_id.clone();
                    if let Some(p) = cfg.post_process_provider_mut(&pid) {
                        p.base_url = url;
                    }
                });
                ctx_u.toast("Base URL saved");
            });
        }

        // API Format switch
        {
            let core = ctx.core.clone();
            let syncing = syncing.clone();
            api_fmt_row.connect_selected_notify(move |r| {
                if *syncing.borrow() {
                    return;
                }
                let fmt = if r.selected() == 1 {
                    PostProcessApiFormat::Anthropic
                } else {
                    PostProcessApiFormat::OpenAi
                };
                core.update_settings(|cfg| {
                    let pid = cfg.post_process_provider_id.clone();
                    if let Some(p) = cfg.post_process_provider_mut(&pid) {
                        p.api_format = fmt;
                    }
                });
            });
        }

        // API Key apply
        {
            let ctx_k = ctx.clone();
            api_key_row.connect_apply(move |r| {
                let key = r.text().trim().to_string();
                ctx_k.core.update_settings(|cfg| {
                    let pid = cfg.post_process_provider_id.clone();
                    cfg.post_process_api_keys.insert(pid, key);
                });
                ctx_k.toast("API key saved");
            });
        }

        // Model ID apply
        {
            let ctx_m = ctx.clone();
            model_row.connect_apply(move |r| {
                let model = r.text().trim().to_string();
                ctx_m.core.update_settings(|cfg| {
                    let pid = cfg.post_process_provider_id.clone();
                    cfg.post_process_models.insert(pid, model);
                });
                ctx_m.toast("Model ID saved");
            });
        }

        // Fetch Models button
        {
            let ctx_f = ctx.clone();
            let fetched_models_row = fetched_models_row.clone();
            let fetched_list = fetched_list.clone();
            let syncing = syncing.clone();
            fetch_btn.connect_clicked(move |btn| {
                let cfg = ctx_f.core.settings();
                let Some(provider) = cfg.active_post_process_provider().cloned() else {
                    return;
                };
                let key = cfg
                    .post_process_api_keys
                    .get(&provider.id)
                    .cloned()
                    .unwrap_or_default();
                btn.set_sensitive(false);
                ctx_f.toast(&format!("Fetching models from {}…", provider.label));

                let (tx, rx) = async_channel::bounded::<Result<Vec<String>, String>>(1);
                async_runtime::spawn(async move {
                    let res = llm_client::fetch_models(&provider, key).await;
                    let _ = tx.send(res).await;
                });

                let btn_c = btn.clone();
                let ctx_c = ctx_f.clone();
                let frow = fetched_models_row.clone();
                let flist = fetched_list.clone();
                let sync_c = syncing.clone();
                glib::spawn_future_local(async move {
                    if let Ok(res) = rx.recv().await {
                        btn_c.set_sensitive(true);
                        match res {
                            Ok(mut models) => {
                                models.sort();
                                if models.is_empty() {
                                    ctx_c.toast("No models returned by endpoint");
                                } else {
                                    let count = models.len();
                                    let refs: Vec<&str> =
                                        models.iter().map(String::as_str).collect();
                                    *sync_c.borrow_mut() = true;
                                    frow.set_model(Some(&gtk::StringList::new(&refs)));
                                    frow.set_visible(true);
                                    *flist.borrow_mut() = models;
                                    *sync_c.borrow_mut() = false;
                                    ctx_c.toast(&format!("Fetched {count} models"));
                                }
                            }
                            Err(e) => ctx_c.toast(&format!("Fetch failed: {e}")),
                        }
                    }
                });
            });
        }

        // Fetched model dropdown picks into Model ID
        {
            let core = ctx.core.clone();
            let model_row = model_row.clone();
            let flist = fetched_list.clone();
            let syncing = syncing.clone();
            fetched_models_row.connect_selected_notify(move |r| {
                if *syncing.borrow() {
                    return;
                }
                if let Some(model) = flist.borrow().get(r.selected() as usize).cloned() {
                    model_row.set_text(&model);
                    core.update_settings(|cfg| {
                        let pid = cfg.post_process_provider_id.clone();
                        cfg.post_process_models.insert(pid, model);
                    });
                }
            });
        }

        page.add(&api_group);

        // ── 2. Prompt Presets ───────────────────────────────────────────────
        let prompt_group = adw::PreferencesGroup::builder()
            .title("Prompts")
            .description("Use ${output} as the placeholder for the transcribed text.")
            .build();

        let new_prompt_btn = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .label("New Prompt")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        prompt_group.set_header_suffix(Some(&new_prompt_btn));

        let prompt_combo = adw::ComboRow::builder().title("Active prompt").build();
        let del_prompt_btn = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Delete selected prompt")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        prompt_combo.add_suffix(&del_prompt_btn);
        prompt_group.add(&prompt_combo);

        let editor_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
        editor_box.set_margin_top(8);
        let scrolled = gtk::ScrolledWindow::builder()
            .min_content_height(160)
            .has_frame(true)
            .build();
        let prompt_tv = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(8)
            .right_margin(8)
            .build();
        scrolled.set_child(Some(&prompt_tv));
        editor_box.append(&scrolled);

        let save_prompt_btn = gtk::Button::builder()
            .label("Save Prompt")
            .halign(gtk::Align::End)
            .css_classes(["suggested-action"])
            .build();
        editor_box.append(&save_prompt_btn);
        prompt_group.add(&editor_box);
        page.add(&prompt_group);

        let prompt_ids: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let prompt_sync = Rc::new(RefCell::new(false));

        let rebuild_prompts: Rc<dyn Fn()> = {
            let core = ctx.core.clone();
            let prompt_combo = prompt_combo.clone();
            let prompt_tv = prompt_tv.clone();
            let prompt_ids = prompt_ids.clone();
            let prompt_sync = prompt_sync.clone();
            Rc::new(move || {
                *prompt_sync.borrow_mut() = true;
                let cfg = core.settings();
                let names: Vec<&str> = cfg
                    .post_process_prompts
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect();
                let ids: Vec<String> = cfg
                    .post_process_prompts
                    .iter()
                    .map(|p| p.id.clone())
                    .collect();
                let sel_idx = cfg
                    .post_process_selected_prompt_id
                    .as_deref()
                    .and_then(|sid| ids.iter().position(|id| id == sid))
                    .unwrap_or(0);
                prompt_combo.set_model(Some(&gtk::StringList::new(&names)));
                prompt_combo.set_selected(sel_idx as u32);
                if let Some(p) = cfg.post_process_prompts.get(sel_idx) {
                    prompt_tv.buffer().set_text(&p.prompt);
                }
                *prompt_ids.borrow_mut() = ids;
                *prompt_sync.borrow_mut() = false;
            })
        };
        rebuild_prompts();

        {
            let core = ctx.core.clone();
            let prompt_ids = prompt_ids.clone();
            let prompt_tv = prompt_tv.clone();
            let prompt_sync = prompt_sync.clone();
            prompt_combo.connect_selected_notify(move |r| {
                if *prompt_sync.borrow() {
                    return;
                }
                if let Some(id) = prompt_ids.borrow().get(r.selected() as usize).cloned() {
                    let cfg = core.update_settings(|c| {
                        c.post_process_selected_prompt_id = Some(id.clone());
                    });
                    if let Some(p) = cfg.post_process_prompts.iter().find(|p| p.id == id) {
                        prompt_tv.buffer().set_text(&p.prompt);
                    }
                }
            });
        }

        {
            let ctx_s = ctx.clone();
            let prompt_ids = prompt_ids.clone();
            let prompt_combo = prompt_combo.clone();
            let prompt_tv = prompt_tv.clone();
            save_prompt_btn.connect_clicked(move |_| {
                let Some(id) = prompt_ids
                    .borrow()
                    .get(prompt_combo.selected() as usize)
                    .cloned()
                else {
                    return;
                };
                let buf = prompt_tv.buffer();
                let text = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                ctx_s.core.update_settings(|cfg| {
                    if let Some(p) = cfg.post_process_prompts.iter_mut().find(|p| p.id == id) {
                        p.prompt = text;
                    }
                });
                ctx_s.toast("Prompt saved");
            });
        }

        {
            let ctx_n = ctx.clone();
            let rb = rebuild_prompts.clone();
            new_prompt_btn.connect_clicked(move |_| {
                let dlg = adw::AlertDialog::new(Some("New Prompt Preset"), None);
                dlg.add_response("cancel", "Cancel");
                dlg.add_response("create", "Create");
                dlg.set_response_appearance("create", adw::ResponseAppearance::Suggested);
                let name_entry = gtk::Entry::builder()
                    .placeholder_text("Prompt name (e.g. Concise Email)")
                    .build();
                dlg.set_extra_child(Some(&name_entry));
                let ctx_c = ctx_n.clone();
                let rb_c = rb.clone();
                dlg.connect_response(None, move |_, resp| {
                    if resp == "create" {
                        let name = name_entry.text().trim().to_string();
                        if name.is_empty() {
                            return;
                        }
                        let id = format!("prompt-{}", chrono::Utc::now().timestamp_millis());
                        ctx_c.core.update_settings(|cfg| {
                            cfg.post_process_prompts.push(LLMPrompt {
                                id: id.clone(),
                                name,
                                prompt: "Clean up the following transcription and return only the improved text:\n\n${output}".to_string(),
                            });
                            cfg.post_process_selected_prompt_id = Some(id);
                        });
                        rb_c();
                        ctx_c.toast("Prompt created");
                    }
                });
                dlg.present(Some(&ctx_n.window));
            });
        }

        {
            let ctx_d = ctx.clone();
            let prompt_ids = prompt_ids.clone();
            let prompt_combo = prompt_combo.clone();
            let rb = rebuild_prompts.clone();
            del_prompt_btn.connect_clicked(move |_| {
                let ids = prompt_ids.borrow().clone();
                if ids.len() <= 1 {
                    ctx_d.toast("At least one prompt must remain");
                    return;
                }
                if let Some(id) = ids.get(prompt_combo.selected() as usize).cloned() {
                    ctx_d.core.update_settings(|cfg| {
                        cfg.post_process_prompts.retain(|p| p.id != id);
                        cfg.post_process_selected_prompt_id =
                            cfg.post_process_prompts.first().map(|p| p.id.clone());
                    });
                    rb();
                    ctx_d.toast("Prompt deleted");
                }
            });
        }

        // ── 3. Dedicated Post-Processing Shortcut ───────────────────────────
        if shortcut::gnome_shortcuts_supported() {
            let sc_group = adw::PreferencesGroup::builder()
                .title("Post-processing shortcut")
                .description("Optional separate shortcut that dictates and runs LLM cleanup automatically.")
                .build();
            let current = shortcut::read_gnome_binding(true).unwrap_or_default();
            let sc_row = adw::EntryRow::builder()
                .title("GNOME post-process shortcut")
                .text(&current)
                .show_apply_button(true)
                .build();
            let ctx_sc = ctx.clone();
            sc_row.connect_apply(move |r| {
                let val = r.text().trim().to_string();
                match shortcut::set_gnome_binding(&val, true) {
                    Ok(()) => {
                        ctx_sc.core.update_settings(|cfg| {
                            if let Some(b) = cfg.bindings.get_mut("transcribe_with_post_process") {
                                b.current_binding = val.clone();
                            }
                        });
                        ctx_sc.toast(if val.is_empty() {
                            "Post-process shortcut cleared"
                        } else {
                            "Post-process shortcut updated"
                        });
                    }
                    Err(e) => ctx_sc.toast(&format!("Could not bind shortcut: {e}")),
                }
            });
            sc_group.add(&sc_row);
            page.add(&sc_group);
        }

        Self { widget: page }
    }
}
