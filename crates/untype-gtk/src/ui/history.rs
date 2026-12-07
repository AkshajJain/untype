//! History page — FTS5 search, tags, saved filter, inline editing, single-active
//! pausable/seekable WAV playback, collapsible original text for polished entries,
//! audio file drop/import, retry transcription, and TXT/MD/JSON/CSV export.

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use untype_core::audio_feedback::{self, PlaybackState};
use untype_core::context::async_runtime;
use untype_core::managers::analytics::ExportFormat;
use untype_core::managers::history::{HistoryEntry, HistoryManager};
use untype_core::managers::transcription_jobs::{TranscriptionJob, TranscriptionJobStatus};

use crate::ui::{make_badge, UiContext, CONTENT_MAX_WIDTH};

pub struct HistoryPage {
    pub widget: gtk::Box,
    refresh_fn: Rc<dyn Fn()>,
    active_jobs: Rc<RefCell<HashMap<i64, TranscriptionJobStatus>>>,
}

struct PlaybackRowHandle {
    entry_id: i64,
    duration_secs: f64,
    header_play_btn: gtk::Button,
    bar_play_btn: gtk::Button,
    revealer: gtk::Revealer,
    cur_lbl: gtk::Label,
    dur_lbl: gtk::Label,
    adj: gtk::Adjustment,
    syncing: Rc<Cell<bool>>,
    seeking_until: Rc<Cell<Option<Instant>>>,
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

        // State shared by filter controls, export, and playback progress sync
        let tag_items: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec!["All tags".into()]));
        let visible_entries: Rc<RefCell<Vec<HistoryEntry>>> = Rc::new(RefCell::new(Vec::new()));
        let refreshing_tags = Rc::new(RefCell::new(false));
        let row_players: Rc<RefCell<Vec<PlaybackRowHandle>>> = Rc::new(RefCell::new(Vec::new()));
        let last_synced_state: Rc<RefCell<PlaybackState>> =
            Rc::new(RefCell::new(PlaybackState::default()));
        let active_jobs: Rc<RefCell<HashMap<i64, TranscriptionJobStatus>>> =
            Rc::new(RefCell::new(HashMap::new()));

        // Lightweight playback UI poller: skips all GTK work when idle & unchanged.
        {
            let player = ctx.core.recording_player.clone();
            let handles_ref = row_players.clone();
            let last_ref = last_synced_state.clone();
            glib::timeout_add_local(Duration::from_millis(80), move || {
                let st = player.state();
                let mut last = last_ref.borrow_mut();
                if *last != st {
                    sync_playback_rows(&st, &handles_ref.borrow());
                    *last = st;
                }
                glib::ControlFlow::Continue
            });
        }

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
            let row_players = row_players.clone();
            let last_synced_state = last_synced_state.clone();
            let active_jobs = active_jobs.clone();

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
                row_players.borrow_mut().clear();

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

                let jobs_snapshot = active_jobs.borrow();
                for entry in entries {
                    let active_job = jobs_snapshot.get(&entry.id);
                    let (row, player_handle) = build_history_row(&ctx, &entry, &query, active_job);
                    if let Some(handle) = player_handle {
                        row_players.borrow_mut().push(handle);
                    }
                    list_box.append(&row);
                }

                // Immediately re-apply active playback state so starring/tagging
                // an entry while listening keeps its seekbar revealed and synced.
                let cur_state = ctx.core.recording_player.state();
                sync_playback_rows(&cur_state, &row_players.borrow());
                *last_synced_state.borrow_mut() = cur_state;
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
            active_jobs,
        }
    }

    pub fn refresh(&self) {
        (self.refresh_fn)();
    }

    pub fn update_job(&self, job: TranscriptionJob) {
        {
            let mut jobs = self.active_jobs.borrow_mut();
            match job.status {
                TranscriptionJobStatus::Queued | TranscriptionJobStatus::Running { .. } => {
                    jobs.insert(job.entry_id, job.status);
                }
                TranscriptionJobStatus::Finished | TranscriptionJobStatus::Failed { .. } => {
                    jobs.remove(&job.entry_id);
                }
            }
        }
        (self.refresh_fn)();
    }
}

fn sync_playback_rows(state: &PlaybackState, handles: &[PlaybackRowHandle]) {
    let now = Instant::now();
    for h in handles {
        let is_active = state.entry_id == Some(h.entry_id);
        if is_active {
            let (icon, tip) = if state.is_playing {
                ("media-playback-pause-symbolic", "Pause")
            } else {
                ("media-playback-start-symbolic", "Resume recording")
            };
            h.header_play_btn.set_icon_name(icon);
            h.header_play_btn.set_tooltip_text(Some(tip));
            h.bar_play_btn.set_icon_name(icon);
            h.bar_play_btn.set_tooltip_text(Some(tip));
            h.revealer.set_reveal_child(true);

            let dur = if state.duration_secs > 0.0 {
                state.duration_secs
            } else {
                h.duration_secs
            };
            if dur > 0.0 && (h.adj.upper() - dur).abs() > 0.05 {
                h.adj.set_upper(dur);
                h.dur_lbl.set_text(&format_duration(dur));
            }

            let hold_seek = h
                .seeking_until
                .get()
                .map(|until| now < until)
                .unwrap_or(false);
            if !hold_seek {
                let pos = if dur > 0.0 {
                    state.position_secs.clamp(0.0, dur)
                } else {
                    state.position_secs.max(0.0)
                };
                h.cur_lbl.set_text(&format_position(pos));
                h.syncing.set(true);
                h.adj.set_value(pos);
                h.syncing.set(false);
            }
        } else {
            h.header_play_btn
                .set_icon_name("media-playback-start-symbolic");
            h.header_play_btn.set_tooltip_text(Some("Play recording"));
            h.bar_play_btn
                .set_icon_name("media-playback-start-symbolic");
            h.bar_play_btn.set_tooltip_text(Some("Play recording"));
            if h.revealer.reveals_child() {
                h.revealer.set_reveal_child(false);
            }
            h.cur_lbl.set_text("0:00");
            h.syncing.set(true);
            h.adj.set_value(0.0);
            h.syncing.set(false);
        }
    }
}

fn build_history_row(
    ctx: &UiContext,
    entry: &HistoryEntry,
    search_query: &str,
    active_job: Option<&TranscriptionJobStatus>,
) -> (gtk::ListBoxRow, Option<PlaybackRowHandle>) {
    let row = gtk::ListBoxRow::new();
    row.set_activatable(false);

    let outer = gtk::Box::new(gtk::Orientation::Vertical, 6);
    outer.set_margin_top(12);
    outer.set_margin_bottom(12);
    outer.set_margin_start(14);
    outer.set_margin_end(14);

    let wav_path = ctx.core.history_manager.get_audio_file_path(&entry.file_name);
    let has_audio = wav_path.exists();
    let audio_dur_secs = if has_audio {
        audio_feedback::audio_file_duration_secs(&wav_path)
    } else {
        None
    };

    // Header row: title (+ audio duration) + badges + action buttons
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);

    let mut title_text = if let Some(ref src) = entry.source_name {
        format!("{} · {}", entry.title, src)
    } else {
        entry.title.clone()
    };
    if let Some(dur) = audio_dur_secs {
        if dur > 0.0 {
            title_text.push_str(&format!(" · {}", format_duration(dur)));
        }
    }
    let title_lbl = gtk::Label::builder()
        .label(&title_text)
        .halign(gtk::Align::Start)
        .hexpand(true)
        .css_classes(["caption", "dim-label", "untype-tabular"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    header.append(&title_lbl);

    if let Some(ref lang) = entry.language {
        if !lang.is_empty() {
            header.append(&make_badge(&lang.to_uppercase(), ""));
        }
    }

    let polished_text = entry
        .post_processed_text
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    if polished_text.is_some() {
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

    let display_text = polished_text
        .unwrap_or(&entry.transcription_text)
        .to_string();
    let is_job_active = active_job.is_some();

    // Copy button (disabled while empty or re-transcribing)
    let copy_btn = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text("Copy text")
        .sensitive(!is_job_active && !display_text.trim().is_empty())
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

    // Header Play/Pause button (if WAV exists) — expands seekbar below on play
    let header_play_btn = if has_audio {
        let play_btn = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .tooltip_text("Play recording")
            .css_classes(["flat"])
            .build();
        let player = ctx.core.recording_player.clone();
        let app = ctx.core.app.clone();
        let id = entry.id;
        let path_c = wav_path.clone();
        play_btn.connect_clicked(move |_| {
            player.toggle(&app, id, path_c.clone());
        });
        header.append(&play_btn);
        Some(play_btn)
    } else {
        None
    };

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

    // Retry (or Cancel while a background transcription job is active)
    if is_job_active {
        let cancel_btn = gtk::Button::builder()
            .icon_name("process-stop-symbolic")
            .tooltip_text("Cancel transcription")
            .css_classes(["flat"])
            .build();
        let jobs = ctx.core.job_manager.clone();
        let id = entry.id;
        cancel_btn.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            jobs.cancel(id);
        });
        header.append(&cancel_btn);
    } else {
        let retry_btn = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text("Transcribe again with active model")
            .css_classes(["flat"])
            .build();
        let jobs = ctx.core.job_manager.clone();
        let ctx_r = ctx.clone();
        let id = entry.id;
        retry_btn.connect_clicked(move |_| {
            jobs.retry(id);
            ctx_r.toast("Queued for re-transcription");
        });
        header.append(&retry_btn);
    }

    // Delete button (stops playback if this entry is currently playing)
    let del_btn = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .tooltip_text("Delete entry")
        .css_classes(["flat"])
        .build();
    {
        let hm = ctx.core.history_manager.clone();
        let player = ctx.core.recording_player.clone();
        let id = entry.id;
        del_btn.connect_clicked(move |_| {
            player.stop_if_entry(id);
            let hm = hm.clone();
            async_runtime::spawn(async move {
                let _ = hm.delete_entry(id).await;
            });
        });
    }
    header.append(&del_btn);

    outer.append(&header);

    // Transcript body (tracks live background job progress; never mislabels
    // idle empty rows as "Transcribing…")
    let (body_text, is_placeholder) =
        resolve_row_body(&display_text, entry.source_name.as_deref(), active_job);
    let dark = adw::StyleManager::default().is_dark();
    let body = gtk::Label::builder()
        .halign(gtk::Align::Start)
        .xalign(0.0)
        .wrap(true)
        .selectable(true)
        .build();
    if is_placeholder {
        body.set_text(&body_text);
        body.add_css_class("dim-label");
    } else if !search_query.trim().is_empty() {
        body.set_markup(&highlight_search_markup(&body_text, search_query, dark));
    } else {
        body.set_text(&body_text);
    }
    outer.append(&body);

    // Collapsible "Show original" disclosure for polished entries (Option 1)
    if let Some(polished) = polished_text {
        let raw_text = entry.transcription_text.trim();
        if !raw_text.is_empty() {
            let toggle_btn = gtk::ToggleButton::builder()
                .halign(gtk::Align::Start)
                .css_classes(["flat", "untype-disclosure-btn"])
                .build();
            let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            let chev = gtk::Image::from_icon_name("pan-end-symbolic");
            let btn_lbl = gtk::Label::builder()
                .label("Show original")
                .css_classes(["dim-label"])
                .build();
            btn_box.append(&chev);
            btn_box.append(&btn_lbl);
            toggle_btn.set_child(Some(&btn_box));
            outer.append(&toggle_btn);

            let raw_rev = gtk::Revealer::builder()
                .transition_type(gtk::RevealerTransitionType::SlideDown)
                .transition_duration(150)
                .reveal_child(false)
                .build();

            let raw_card = gtk::Box::new(gtk::Orientation::Vertical, 4);
            raw_card.add_css_class("untype-raw-box");

            let raw_hdr = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let raw_cap = gtk::Label::builder()
                .label("Original transcription")
                .halign(gtk::Align::Start)
                .hexpand(true)
                .css_classes(["caption", "dim-label"])
                .build();
            let copy_raw_btn = gtk::Button::builder()
                .icon_name("edit-copy-symbolic")
                .tooltip_text("Copy original text")
                .css_classes(["flat"])
                .build();
            {
                let raw_owned = entry.transcription_text.clone();
                let ctx_c = ctx.clone();
                copy_raw_btn.connect_clicked(move |btn| {
                    btn.clipboard().set_text(&raw_owned);
                    ctx_c.toast("Copied original text");
                });
            }
            raw_hdr.append(&raw_cap);
            raw_hdr.append(&copy_raw_btn);
            raw_card.append(&raw_hdr);

            let raw_lbl = gtk::Label::builder()
                .halign(gtk::Align::Start)
                .xalign(0.0)
                .wrap(true)
                .selectable(true)
                .css_classes(["dim-label"])
                .build();
            if !search_query.trim().is_empty() {
                raw_lbl.set_markup(&highlight_search_markup(
                    &entry.transcription_text,
                    search_query,
                    dark,
                ));
            } else {
                raw_lbl.set_text(&entry.transcription_text);
            }
            raw_card.append(&raw_lbl);
            raw_rev.set_child(Some(&raw_card));
            outer.append(&raw_rev);

            {
                let raw_rev_c = raw_rev.clone();
                let chev_c = chev.clone();
                let btn_lbl_c = btn_lbl.clone();
                toggle_btn.connect_toggled(move |btn| {
                    let active = btn.is_active();
                    raw_rev_c.set_reveal_child(active);
                    chev_c.set_icon_name(Some(if active {
                        "pan-down-symbolic"
                    } else {
                        "pan-end-symbolic"
                    }));
                    btn_lbl_c.set_text(if active {
                        "Hide original"
                    } else {
                        "Show original"
                    });
                });
            }

            // Auto-expand original text when the user's search matched the raw
            // transcript rather than the polished text.
            if !search_query.trim().is_empty()
                && query_matches(raw_text, search_query)
                && !query_matches(polished, search_query)
            {
                toggle_btn.set_active(true);
            }
        }
    }

    // Expand-on-play seekable audio bar (Option B — symmetric padding, rounded-rect .flat buttons)
    let player_handle = header_play_btn.map(|hdr_play_btn| {
        let initial_dur = audio_dur_secs.unwrap_or(1.0).max(0.1);
        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(160)
            .reveal_child(false)
            .build();

        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bar.add_css_class("untype-audio-bar");

        let bar_play_btn = gtk::Button::builder()
            .icon_name("media-playback-pause-symbolic")
            .tooltip_text("Pause")
            .css_classes(["flat"])
            .build();
        bar.append(&bar_play_btn);

        let cur_lbl = gtk::Label::builder()
            .label("0:00")
            .valign(gtk::Align::Center)
            .css_classes(["caption", "dim-label", "untype-tabular"])
            .build();
        bar.append(&cur_lbl);

        let adj = gtk::Adjustment::new(0.0, 0.0, initial_dur, 0.25, 2.0, 0.0);
        let scale = gtk::Scale::builder()
            .orientation(gtk::Orientation::Horizontal)
            .adjustment(&adj)
            .draw_value(false)
            .hexpand(true)
            .css_classes(["untype-audio-scale"])
            .build();
        bar.append(&scale);

        let dur_lbl = gtk::Label::builder()
            .label(format_duration(audio_dur_secs.unwrap_or(0.0)))
            .valign(gtk::Align::Center)
            .css_classes(["caption", "dim-label", "untype-tabular"])
            .build();
        bar.append(&dur_lbl);

        let stop_btn = gtk::Button::builder()
            .icon_name("media-playback-stop-symbolic")
            .tooltip_text("Stop")
            .css_classes(["flat"])
            .build();
        bar.append(&stop_btn);

        revealer.set_child(Some(&bar));
        outer.append(&revealer);

        let syncing = Rc::new(Cell::new(false));
        let seeking_until: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));

        {
            let player = ctx.core.recording_player.clone();
            let app = ctx.core.app.clone();
            let id = entry.id;
            let path_c = wav_path.clone();
            bar_play_btn.connect_clicked(move |_| {
                player.toggle(&app, id, path_c.clone());
            });
        }
        {
            let player = ctx.core.recording_player.clone();
            let id = entry.id;
            stop_btn.connect_clicked(move |_| {
                player.stop_if_entry(id);
            });
        }
        {
            let player = ctx.core.recording_player.clone();
            let id = entry.id;
            let syncing_c = syncing.clone();
            let seeking_c = seeking_until.clone();
            let cur_lbl_c = cur_lbl.clone();
            let adj_c = adj.clone();
            scale.connect_change_value(move |_scale, _scroll, val| {
                if !syncing_c.get() {
                    let clamped = val.clamp(0.0, adj_c.upper().max(0.0));
                    seeking_c.set(Some(Instant::now() + Duration::from_millis(160)));
                    cur_lbl_c.set_text(&format_position(clamped));
                    player.seek(id, clamped);
                }
                glib::Propagation::Proceed
            });
        }

        PlaybackRowHandle {
            entry_id: entry.id,
            duration_secs: audio_dur_secs.unwrap_or(0.0),
            header_play_btn: hdr_play_btn,
            bar_play_btn,
            revealer,
            cur_lbl,
            dur_lbl,
            adj,
            syncing,
            seeking_until,
        }
    });

    row.set_child(Some(&outer));
    (row, player_handle)
}

fn resolve_row_body(
    display_text: &str,
    source_name: Option<&str>,
    active_job: Option<&TranscriptionJobStatus>,
) -> (String, bool) {
    if let Some(status) = active_job {
        return match status {
            TranscriptionJobStatus::Queued => ("Waiting…".to_string(), true),
            TranscriptionJobStatus::Running { percent } if *percent > 0 => {
                (format!("Transcribing {percent}%…"), true)
            }
            TranscriptionJobStatus::Running { .. } => ("Transcribing…".to_string(), true),
            TranscriptionJobStatus::Finished | TranscriptionJobStatus::Failed { .. } => {
                resolve_row_body(display_text, source_name, None)
            }
        };
    }

    if !display_text.trim().is_empty() {
        return (display_text.to_string(), false);
    }

    if source_name.is_some() {
        ("Not transcribed".to_string(), true)
    } else {
        ("No speech recognized".to_string(), true)
    }
}

fn format_position(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

fn format_duration(secs: f64) -> String {
    let total = if secs > 0.0 {
        secs.round().max(1.0) as u64
    } else {
        0
    };
    format!("{}:{:02}", total / 60, total % 60)
}

fn query_matches(text: &str, query: &str) -> bool {
    let lower = text.to_lowercase();
    query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .any(|tok| lower.contains(&tok))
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

    #[test]
    fn formats_playback_position_and_duration_cleanly() {
        assert_eq!(format_position(0.0), "0:00");
        assert_eq!(format_position(9.9), "0:09");
        assert_eq!(format_position(65.2), "1:05");
        assert_eq!(format_duration(0.0), "0:00");
        assert_eq!(format_duration(0.4), "0:01");
        assert_eq!(format_duration(18.2), "0:18");
        assert_eq!(format_duration(125.6), "2:06");
    }

    #[test]
    fn query_matches_is_case_insensitive_and_token_based() {
        assert!(query_matches("uh let's test the HUD", "hud"));
        assert!(!query_matches("polished sentence", "uh"));
    }

    #[test]
    fn row_body_distinguishes_active_jobs_from_empty_entries() {
        assert_eq!(
            resolve_row_body("", None, Some(&TranscriptionJobStatus::Queued)),
            ("Waiting…".to_string(), true)
        );
        assert_eq!(
            resolve_row_body("", None, Some(&TranscriptionJobStatus::Running { percent: 0 })),
            ("Transcribing…".to_string(), true)
        );
        assert_eq!(
            resolve_row_body(
                "Old text",
                None,
                Some(&TranscriptionJobStatus::Running { percent: 45 })
            ),
            ("Transcribing 45%…".to_string(), true)
        );
        assert_eq!(
            resolve_row_body("", None, None),
            ("No speech recognized".to_string(), true)
        );
        assert_eq!(
            resolve_row_body("", Some("meeting.wav"), None),
            ("Not transcribed".to_string(), true)
        );
        assert_eq!(
            resolve_row_body("Hello world", None, None),
            ("Hello world".to_string(), false)
        );
    }
}
