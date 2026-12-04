//! Models page — Handy's offline catalog, resumable downloads, active model
//! selection, deletion, and local GGUF folder access.

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use untype_core::context::async_runtime;
use untype_core::managers::model::ModelInfo;
use untype_core::paths;

use crate::ui::{format_bytes, make_badge, UiContext};

pub struct ModelsPage {
    pub widget: adw::PreferencesPage,
    refresh_fn: Rc<dyn Fn()>,
    progress_bars: Rc<RefCell<HashMap<String, gtk::ProgressBar>>>,
}

impl ModelsPage {
    pub fn new(ctx: &UiContext) -> Self {
        let page = adw::PreferencesPage::new();
        page.set_title("Models");
        page.set_icon_name(Some("application-x-addon-symbolic"));

        let list_group = adw::PreferencesGroup::builder()
            .title("Speech recognition models")
            .description("Models run completely offline via transcribe-cpp (GGUF).")
            .build();

        let open_dir_btn = gtk::Button::builder()
            .icon_name("folder-open-symbolic")
            .tooltip_text("Open models folder")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let app_dir = ctx.core.app.clone();
        open_dir_btn.connect_clicked(move |_| {
            if let Ok(dir) = paths::app_data_dir(&app_dir) {
                let models_dir = dir.join("models");
                let _ = std::fs::create_dir_all(&models_dir);
                let _ = std::process::Command::new("xdg-open").arg(models_dir).spawn();
            }
        });
        list_group.set_header_suffix(Some(&open_dir_btn));

        let rows_box = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        list_group.add(&rows_box);
        page.add(&list_group);

        let progress_bars: Rc<RefCell<HashMap<String, gtk::ProgressBar>>> =
            Rc::new(RefCell::new(HashMap::new()));

        let refresh_fn: Rc<dyn Fn()> = {
            let ctx = ctx.clone();
            let rows_box = rows_box.clone();
            let progress_bars = progress_bars.clone();
            Rc::new(move || {
                while let Some(child) = rows_box.first_child() {
                    rows_box.remove(&child);
                }
                progress_bars.borrow_mut().clear();

                let selected_id = ctx.core.settings().selected_model;
                let mut models: Vec<ModelInfo> = ctx.core.model_manager.get_available_models();
                // Show downloaded & recommended models first, preserving Handy order.
                models.sort_by_key(|m| (!m.is_downloaded, !m.is_recommended));

                for m in models {
                    let is_selected = m.id == selected_id;
                    let mut subtitle_parts = Vec::new();
                    if m.size_mb > 0 {
                        subtitle_parts.push(format_bytes(m.size_mb * 1024 * 1024));
                    }
                    if m.supports_streaming {
                        subtitle_parts.push("Streaming".to_string());
                    }
                    if m.supported_languages.len() > 1 {
                        subtitle_parts.push(format!("{} languages", m.supported_languages.len()));
                    } else if let Some(lang) = m.supported_languages.first() {
                        subtitle_parts.push(lang.to_uppercase());
                    }
                    if !m.description.is_empty() {
                        subtitle_parts.push(m.description.clone());
                    }

                    let row = adw::ActionRow::builder()
                        .title(&m.name)
                        .subtitle(subtitle_parts.join(" · "))
                        .build();

                    if is_selected {
                        row.add_suffix(&make_badge("Active", "untype-badge-accent"));
                    } else if m.is_recommended && !m.is_downloaded {
                        row.add_suffix(&make_badge("Recommended", ""));
                    }

                    if m.is_downloading {
                        let pbar = gtk::ProgressBar::builder()
                            .valign(gtk::Align::Center)
                            .width_request(110)
                            .show_text(true)
                            .build();
                        progress_bars.borrow_mut().insert(m.id.clone(), pbar.clone());
                        row.add_suffix(&pbar);

                        let cancel_btn = gtk::Button::builder()
                            .icon_name("process-stop-symbolic")
                            .tooltip_text("Cancel download")
                            .valign(gtk::Align::Center)
                            .css_classes(["flat"])
                            .build();
                        let mm = ctx.core.model_manager.clone();
                        let id = m.id.clone();
                        cancel_btn.connect_clicked(move |_| {
                            let _ = mm.cancel_download(&id);
                        });
                        row.add_suffix(&cancel_btn);
                    } else if m.is_downloaded {
                        if !is_selected {
                            let use_btn = gtk::Button::builder()
                                .label("Use")
                                .valign(gtk::Align::Center)
                                .css_classes(["suggested-action"])
                                .build();
                            let ctx_u = ctx.clone();
                            let id = m.id.clone();
                            let name = m.name.clone();
                            use_btn.connect_clicked(move |_| {
                                ctx_u.core.update_settings(|s| s.selected_model = id.clone());
                                let tm = ctx_u.core.transcription_manager.clone();
                                std::thread::spawn(move || {
                                    tm.initiate_model_load(true);
                                });
                                ctx_u.toast(&format!("Selected {name}"));
                                (ctx_u.refresh_sidebar)();
                            });
                            row.add_suffix(&use_btn);
                        }

                        let del_btn = gtk::Button::builder()
                            .icon_name("user-trash-symbolic")
                            .tooltip_text("Delete model")
                            .valign(gtk::Align::Center)
                            .css_classes(["flat"])
                            .build();
                        let ctx_d = ctx.clone();
                        let id = m.id.clone();
                        let name = m.name.clone();
                        del_btn.connect_clicked(move |_| {
                            match ctx_d.core.model_manager.delete_model(&id) {
                                Ok(()) => {
                                    if ctx_d.core.settings().selected_model == id {
                                        ctx_d.core.update_settings(|s| s.selected_model.clear());
                                    }
                                    ctx_d.toast(&format!("Deleted {name}"));
                                }
                                Err(e) => ctx_d.toast(&format!("Delete failed: {e}")),
                            }
                        });
                        row.add_suffix(&del_btn);
                    } else {
                        let dl_btn = gtk::Button::builder()
                            .icon_name("document-save-symbolic")
                            .label("Download")
                            .valign(gtk::Align::Center)
                            .build();
                        let ctx_dl = ctx.clone();
                        let id = m.id.clone();
                        let name = m.name.clone();
                        dl_btn.connect_clicked(move |btn| {
                            btn.set_sensitive(false);
                            let mm = ctx_dl.core.model_manager.clone();
                            let id_clone = id.clone();
                            ctx_dl.toast(&format!("Downloading {name}…"));
                            async_runtime::spawn(async move {
                                if let Err(e) = mm.download_model(&id_clone).await {
                                    log::error!("Model download failed for {id_clone}: {e}");
                                }
                            });
                        });
                        row.add_suffix(&dl_btn);
                    }

                    rows_box.append(&row);
                }
            })
        };
        refresh_fn();

        Self {
            widget: page,
            refresh_fn,
            progress_bars,
        }
    }

    pub fn refresh(&self) {
        (self.refresh_fn)();
    }

    pub fn update_download_progress(&self, model_id: &str, percentage: f64) {
        if let Some(bar) = self.progress_bars.borrow().get(model_id) {
            bar.set_fraction((percentage / 100.0).clamp(0.0, 1.0));
            bar.set_text(Some(&format!("{percentage:.0}%")));
        }
    }
}
