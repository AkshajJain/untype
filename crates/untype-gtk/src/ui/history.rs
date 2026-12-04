//! History page — FTS5 search, tags, saved filter, inline editing, WAV playback,
//! audio file drop/import, retry transcription, and TXT/MD/JSON/CSV export.

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use untype_core::audio_feedback;
use untype_core::context::async_runtime;
use untype_core::managers::analytics::ExportFormat;
use untype_core::managers::history::{HistoryEntry, HistoryManager};

use crate::ui::{make_badge, UiContext, CONTENT_MAX_WIDTH};

pub struct HistoryPage {
    pub widget: gtk::Box,
    refresh_fn: Rc<dyn Fn()>,
}

impl HistoryPage {
    pub fn new(ctx: &UiContext) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        // ── Filter & Action Toolbar ─────────────────────────────────────────
        let filter_clamp = adw::Clamp::builder()
            .maximum_size(CONTENT_MAX_WIDTH)
            .tightening_threshold(560)
            .margin_top(16)
            .margin_bottom(8)
            .margin_start(16)
            .margin_end(16)
            .build();

        let toolbar_box = gtk::Box::new(gtk::Orientation::Vertical, 8);

        let top_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text("Search transcriptions…")
            .hexpand(true)
            .build();
        top_row.append(&search_entry);

        let saved_toggle = gtk::ToggleButton::builder()
            .icon_name("starred-symbolic")
            .tooltip_text("Show saved entries only")
            .build();
        top_row.append(&saved_toggle);

        let tag_dropdown = gtk::DropDown::from_strings(&["All tags"]);
        tag_dropdown.set_tooltip_text(Some("Filter by tag"));
        top_row.append(&tag_dropdown);

        let import_btn = gtk::Button::builder()
            .icon_name("document-open-symbolic")
            .tooltip_text("Transcribe audio file…")
            .build();
        top_row.append(&import_btn);

        let export_popover = gtk::Popover::new();
        let export_menu_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        export_menu_box.set_margin_top(4);
        export_menu_box.set_margin_bottom(4);
        export_menu_box.set_margin_start(4);
        export_menu_box.set_margin_end(4);
        export_popover.set_child(Some(&export_menu_box));

        let export_btn = gtk::MenuButton::builder()
            .icon_name("document-save-as-symbolic")
            .tooltip_text("Export visible history")
            .popover(&export_popover)
            .build();
        top_row.append(&export_btn);

        toolbar_box.append(&top_row);
        filter_clamp.set_child(Some(&toolbar_box));
        root.append(&filter_clamp);

        // ── Scrollable List / Empty State ───────────────────────────────────
        let stack = gtk::Stack::new();
        stack.set_vexpand(true);

        let empty_page = adw::StatusPage::builder()
            .icon_name("document-open-recent-symbolic")
            .title("No transcriptions yet")
            .description("Dictate using your shortcut or drop an audio file here.")
            .build();
        stack.add_named(&empty_page, Some("empty"));

        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let list_clamp = adw::Clamp::builder()
            .maximum_size(CONTENT_MAX_WIDTH)
            .tightening_threshold(560)
            .margin_top(8)
            .margin_bottom(24)
            .margin_start(16)
            .margin_end(16)
            .build();
        let list_box = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        list_clamp.set_child(Some(&list_box));
        scrolled.set_child(Some(&list_clamp));
        stack.add_named(&scrolled, Some("list"));

        root.append(&stack);

        // Drag-and-drop audio files anywhere onto the History page
        let drop_target = gtk::DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
        let ctx_drop = ctx.clone();
        drop_target.connect_drop(move |_, value, _, _| {
            if let Ok(file) = value.get::<gio::File>() {
                if let Some(path) = file.path() {
                    let jobs = ctx_drop.core.job_manager.clone();
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "audio file".to_string());
                    ctx_drop.toast(&format!("Transcribing {name}…"));
                    std::thread::spawn(move || {
                        if let Err(e) = jobs.transcribe_file(path) {
                            log::error!("File transcription failed: {e}");
                        }
                    });
                    return true;
                }
            }
            false
        });
        root.add_controller(drop_target);

        // File picker import button
        {
            let ctx_imp = ctx.clone();
            import_btn.connect_clicked(move |_| {
                let dialog = gtk::FileDialog::builder()
                    .title("Transcribe Audio File")
                    .modal(true)
                    .build();
                let filter = gtk::FileFilter::new();
                filter.set_name(Some("Audio files"));
                for pat in ["*.wav", "*.mp3", "*.m4a", "*.ogg", "*.opus", "*.flac", "*.webm"] {
                    filter.add_pattern(pat);
                }
                let filters = gio::ListStore::new::<gtk::FileFilter>();
                filters.append(&filter);
                dialog.set_filters(Some(&filters));

                let ctx_cb = ctx_imp.clone();
                dialog.open(Some(&ctx_imp.window), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| "audio file".to_string());
                            ctx_cb.toast(&format!("Queued {name} for transcription"));
                            let jobs = ctx_cb.core.job_manager.clone();
                            std::thread::spawn(move || {
                                if let Err(e) = jobs.transcribe_file(path) {
                                    log::error!("File transcription failed: {e}");
                                }
                            });
                        }
                    }
                });
            });
        }

        // State shared by filter controls + export
        let tag_items: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec!["All tags".into()]));
        let visible_entries: Rc<RefCell<Vec<HistoryEntry>>> = Rc::new(RefCell::new(Vec::new()));
        let refreshing_tags = Rc::new(RefCell::new(false));

        // Export popover menu buttons
        for (label, ext, fmt) in [
            ("Plain text (.txt)", "txt", ExportFormat::Txt),
            ("Markdown (.md)", "md", ExportFormat::Markdown),
            ("JSON (.json)", "json", ExportFormat::Json),
            ("CSV (.csv)", "csv", ExportFormat::Csv),
        ] {
            let btn = gtk::Button::builder()
                .label(label)
                .css_classes(["flat"])
                .halign(gtk::Align::Fill)
                .build();
            let ctx_exp = ctx.clone();
            let entries_ref = visible_entries.clone();
            let pop = export_popover.clone();
            btn.connect_clicked(move |_| {
                pop.popdown();
                let snapshot = entries_ref.borrow().clone();
                if snapshot.is_empty() {
                    ctx_exp.toast("Nothing to export");
                    return;
                }
                let dialog = gtk::FileDialog::builder()
                    .title("Export Transcription History")
                    .initial_name(format!("untype-history.{ext}"))
                    .modal(true)
                    .build();
                let ctx_save = ctx_exp.clone();
                dialog.save(Some(&ctx_exp.window), gio::Cancellable::NONE, move |res| {
                    if let Ok(file) = res {
                        if let Some(path) = file.path() {
                            match HistoryManager::export_entries(&snapshot, fmt)
                                .and_then(|data| Ok(std::fs::write(&path, data)?))
                            {
                                Ok(()) => ctx_save.toast(&format!("Exported to {}", path.display())),
                                Err(e) => ctx_save.toast(&format!("Export failed: {e}")),
                            }
                        }
                    }
                });
            });
            export_menu_box.append(&btn);
        }

        let refresh_fn: Rc<dyn Fn()> = {
            let ctx = ctx.clone();
            let search_entry = search_entry.clone();
            let saved_toggle = saved_toggle.clone();
            let tag_dropdown = tag_dropdown.clone();
            let tag_items = tag_items.clone();
            let refreshing_tags = refreshing_tags.clone();
            let list_box = list_box.clone();
            let stack = stack.clone();
            let empty_page = empty_page.clone();
            let visible_entries = visible_entries.clone();

            Rc::new(move || {
                // Refresh tag dropdown options without recursive firing
                let prev_selected = {
                    let idx = tag_dropdown.selected() as usize;
                    tag_items
                        .borrow()
                        .get(idx)
                        .cloned()
                        .filter(|t| t != "All tags")
                };
                if let Ok(tags) = ctx.core.history_manager.list_all_tags() {
                    let mut opts = vec!["All tags".to_string()];
                    opts.extend(tags);
                    if *tag_items.borrow() != opts {
                        *refreshing_tags.borrow_mut() = true;
                        let refs: Vec<&str> = opts.iter().map(String::as_str).collect();
                        tag_dropdown.set_model(Some(&gtk::StringList::new(&refs)));
                        let new_idx = prev_selected
                            .as_deref()
                            .and_then(|p| opts.iter().position(|t| t == p))
                            .unwrap_or(0) as u32;
                        tag_dropdown.set_selected(new_idx);
                        *tag_items.borrow_mut() = opts;
                        *refreshing_tags.borrow_mut() = false;
                    }
                }

                let query = search_entry.text().to_string();
                let saved_only = saved_toggle.is_active();
                let tag_filter = {
                    let idx = tag_dropdown.selected() as usize;
                    tag_items
                        .borrow()
                        .get(idx)
                        .cloned()
                        .filter(|t| t != "All tags")
                };

                let entries = ctx
                    .core
                    .history_manager
                    .search_entries(&query, tag_filter.as_deref(), saved_only, 100)
                    .unwrap_or_default();

                *visible_entries.borrow_mut() = entries.clone();

                while let Some(child) = list_box.first_child() {
                    list_box.remove(&child);
                }

                if entries.is_empty() {
                    let filtered = !query.trim().is_empty() || saved_only || tag_filter.is_some();
                    if filtered {
                        empty_page.set_title("No matching transcriptions");
                        empty_page.set_description(Some(
                            "Try a different search query or clear active filters.",
                        ));
                    } else {
                        empty_page.set_title("No transcriptions yet");
                        empty_page.set_description(Some(
                            "Dictate using your shortcut or drop an audio file here.",
                        ));
                    }
                    stack.set_visible_child_name("empty");
                    return;
                }
                stack.set_visible_child_name("list");

                for entry in entries {
                    let row = build_history_row(&ctx, &entry, &query);
                    list_box.append(&row);
                }
            })
        };

        // Connect filter widgets
        {
            let r = refresh_fn.clone();
            search_entry.connect_search_changed(move |_| r());
        }
        {
            let r = refresh_fn.clone();
            saved_toggle.connect_toggled(move |_| r());
        }
        {
            let r = refresh_fn.clone();
            let guard = refreshing_tags.clone();
            tag_dropdown.connect_selected_notify(move |_| {
                if !*guard.borrow() {
                    r();
                }
            });
        }

        refresh_fn();

        Self {
            widget: root,
            refresh_fn,
        }
    }

    pub fn refresh(&self) {
        (self.refresh_fn)();
    }
}

fn build_history_row(ctx: &UiContext, entry: &HistoryEntry, search_query: &str) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_activatable(false);

    let outer = gtk::Box::new(gtk::Orientation::Vertical, 6);
    outer.set_margin_top(12);
    outer.set_margin_bottom(12);
    outer.set_margin_start(14);
    outer.set_margin_end(14);

    // Header row: title + badges + action buttons
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);

    let title_text = if let Some(ref src) = entry.source_name {
        format!("{} · {}", entry.title, src)
    } else {
        entry.title.clone()
    };
    let title_lbl = gtk::Label::builder()
        .label(&title_text)
        .halign(gtk::Align::Start)
        .hexpand(true)
        .css_classes(["caption", "dim-label"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    header.append(&title_lbl);

    if let Some(ref lang) = entry.language {
        if !lang.is_empty() {
            header.append(&make_badge(&lang.to_uppercase(), ""));
        }
    }
    if entry.post_processed_text.is_some() {
        header.append(&make_badge("Polished", "untype-badge-accent"));
    }

    let tags = ctx
        .core
        .history_manager
        .get_entry_tags(entry.id)
        .unwrap_or_default();
    for tag in &tags {
        header.append(&make_badge(&format!("#{tag}"), ""));
    }

    let display_text = entry
        .post_processed_text
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&entry.transcription_text)
        .to_string();

    // Copy button
    let copy_btn = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text("Copy text")
        .css_classes(["flat"])
        .build();
    {
        let text = display_text.clone();
        let ctx_c = ctx.clone();
        copy_btn.connect_clicked(move |btn| {
            btn.clipboard().set_text(&text);
            ctx_c.toast("Copied to clipboard");
        });
    }
    header.append(&copy_btn);

    // Play audio button (if WAV exists)
    let wav_path = ctx.core.history_manager.get_audio_file_path(&entry.file_name);
    if wav_path.exists() {
        let play_btn = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .tooltip_text("Play recording")
            .css_classes(["flat"])
            .build();
        let app = ctx.core.app.clone();
        play_btn.connect_clicked(move |_| {
            audio_feedback::play_recording_async(&app, wav_path.clone());
        });
        header.append(&play_btn);
    }

    // Edit text button
    let edit_btn = gtk::Button::builder()
        .icon_name("document-edit-symbolic")
        .tooltip_text("Edit transcription")
        .css_classes(["flat"])
        .build();
    {
        let ctx_e = ctx.clone();
        let id = entry.id;
        let cur_text = display_text.clone();
        edit_btn.connect_clicked(move |_| {
            show_edit_dialog(&ctx_e, id, &cur_text);
        });
    }
    header.append(&edit_btn);

    // Tag button (uses Adwaita's bookmark-new-symbolic since tag-symbolic isn't bundled)
    let tag_btn = gtk::Button::builder()
        .icon_name("bookmark-new-symbolic")
        .tooltip_text("Edit tags")
        .css_classes(["flat"])
        .build();
    {
        let ctx_t = ctx.clone();
        let id = entry.id;
        let existing = tags.join(", ");
        tag_btn.connect_clicked(move |_| {
            show_tags_dialog(&ctx_t, id, &existing);
        });
    }
    header.append(&tag_btn);

    // Save/pin toggle
    let save_btn = gtk::Button::builder()
        .icon_name(if entry.saved {
            "starred-symbolic"
        } else {
            "non-starred-symbolic"
        })
        .tooltip_text(if entry.saved {
            "Remove from saved"
        } else {
            "Save (keep permanently)"
        })
        .css_classes(["flat"])
        .build();
    {
        let hm = ctx.core.history_manager.clone();
        let id = entry.id;
        save_btn.connect_clicked(move |_| {
            let hm = hm.clone();
            async_runtime::spawn(async move {
                let _ = hm.toggle_saved_status(id).await;
            });
        });
    }
    header.append(&save_btn);

    // Retry transcription button
    let retry_btn = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Transcribe again with active model")
        .css_classes(["flat"])
        .build();
    {
        let jobs = ctx.core.job_manager.clone();
        let ctx_r = ctx.clone();
        let id = entry.id;
        retry_btn.connect_clicked(move |_| {
            jobs.retry(id);
            ctx_r.toast("Queued for re-transcription");
        });
    }
    header.append(&retry_btn);

    // Delete button
    let del_btn = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .tooltip_text("Delete entry")
        .css_classes(["flat"])
        .build();
    {
        let hm = ctx.core.history_manager.clone();
        let id = entry.id;
        del_btn.connect_clicked(move |_| {
            let hm = hm.clone();
            async_runtime::spawn(async move {
                let _ = hm.delete_entry(id).await;
            });
        });
    }
    header.append(&del_btn);

    outer.append(&header);

    // Transcript body (with highlighted search matches when searching)
    let body_text = if display_text.trim().is_empty() {
        "Transcribing…".to_string()
    } else {
        display_text
    };
    let body = gtk::Label::builder()
        .halign(gtk::Align::Start)
        .xalign(0.0)
        .wrap(true)
        .selectable(true)
        .build();
    if body_text == "Transcribing…" {
        body.set_text(&body_text);
        body.add_css_class("dim-label");
    } else if !search_query.trim().is_empty() {
        let dark = adw::StyleManager::default().is_dark();
        body.set_markup(&highlight_search_markup(&body_text, search_query, dark));
    } else {
        body.set_text(&body_text);
    }
    outer.append(&body);

    row.set_child(Some(&outer));
    row
}

fn show_edit_dialog(ctx: &UiContext, entry_id: i64, current: &str) {
    let dialog = adw::AlertDialog::new(Some("Edit Transcription"), None);
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("save", "Save");
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));

    let scrolled = gtk::ScrolledWindow::builder()
        .min_content_width(420)
        .min_content_height(140)
        .has_frame(true)
        .build();
    let tv = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(8)
        .bottom_margin(8)
        .left_margin(8)
        .right_margin(8)
        .build();
    tv.buffer().set_text(current);
    scrolled.set_child(Some(&tv));
    dialog.set_extra_child(Some(&scrolled));

    let ctx_c = ctx.clone();
    dialog.connect_response(None, move |_, resp| {
        if resp == "save" {
            let buf = tv.buffer();
            let text = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            match ctx_c.core.history_manager.update_entry_text(entry_id, text) {
                Ok(_) => ctx_c.toast("Updated transcription"),
                Err(e) => ctx_c.toast(&format!("Save failed: {e}")),
            }
        }
    });
    dialog.present(Some(&ctx.window));
}

fn show_tags_dialog(ctx: &UiContext, entry_id: i64, existing: &str) {
    let dialog = adw::AlertDialog::new(
        Some("Edit Tags"),
        Some("Separate tags with commas (e.g. work, notes, meeting)."),
    );
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("save", "Save");
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));

    let entry = gtk::Entry::builder()
        .text(existing)
        .placeholder_text("work, ideas")
        .build();
    dialog.set_extra_child(Some(&entry));

    let ctx_c = ctx.clone();
    dialog.connect_response(None, move |_, resp| {
        if resp == "save" {
            let tags: Vec<String> = entry
                .text()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            match ctx_c.core.history_manager.set_entry_tags(entry_id, &tags) {
                Ok(()) => ctx_c.toast("Tags saved"),
                Err(e) => ctx_c.toast(&format!("Could not save tags: {e}")),
            }
        }
    });
    dialog.present(Some(&ctx.window));
}

/// Escape `text` for Pango markup and highlight all case-insensitive occurrences
/// of whitespace-separated query tokens.
fn highlight_search_markup(text: &str, query: &str, is_dark: bool) -> String {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() || text.is_empty() {
        return glib::markup_escape_text(text).to_string();
    }

    // Build char-index-aligned lowercase mapping so byte slices stay valid UTF-8
    // even for multi-byte characters.
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let lower_chars: Vec<char> = chars
        .iter()
        .map(|(_, c)| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut marked = vec![false; chars.len()];

    for tok in &tokens {
        let needle: Vec<char> = tok.chars().collect();
        if needle.is_empty() || needle.len() > lower_chars.len() {
            continue;
        }
        for start in 0..=(lower_chars.len() - needle.len()) {
            if lower_chars[start..start + needle.len()] == needle[..] {
                for flag in &mut marked[start..start + needle.len()] {
                    *flag = true;
                }
            }
        }
    }

    let bg = if is_dark { "#f6d32d52" } else { "#f6d32d88" };
    let mut out = String::with_capacity(text.len() + 64);
    let mut i = 0;
    while i < chars.len() {
        let is_hi = marked[i];
        let start_byte = chars[i].0;
        let mut j = i + 1;
        while j < chars.len() && marked[j] == is_hi {
            j += 1;
        }
        let end_byte = if j < chars.len() {
            chars[j].0
        } else {
            text.len()
        };
        let escaped = glib::markup_escape_text(&text[start_byte..end_byte]);
        if is_hi {
            out.push_str(&format!(
                "<span background='{bg}' font_weight='bold'>{escaped}</span>"
            ));
        } else {
            out.push_str(&escaped);
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_matches_case_insensitively_and_escapes_markup() {
        let m = highlight_search_markup("Hello <Untype> & world", "untype world", true);
        assert!(m.contains("&lt;<span background="));
        assert!(m.contains(">Untype</span>&gt; &amp; <span background="));
        assert!(m.contains(">world</span>"));
    }

    #[test]
    fn empty_query_escapes_without_spans() {
        let m = highlight_search_markup("A & B", "   ", false);
        assert_eq!(m, "A &amp; B");
    }
}

