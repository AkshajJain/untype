//! Models page — Handy-style searchable, sectioned model table with pixel-aligned
//! columns (via shared `gtk::SizeGroup`s), Accuracy grade chips, 4-bar Speed
//! meters, Size column, and one-click use/download.

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use untype_core::catalog::{self, GradeLetter};
use untype_core::context::async_runtime;
use untype_core::languages::language_name;
use untype_core::managers::model::{CatalogQuantOption, ModelInfo};
use untype_core::paths;
use untype_core::Emitter;

use crate::ui::{format_bytes, make_badge, UiContext, CONTENT_MAX_WIDTH};

const COL_GAP: i32 = 12;
const DENSE_COL_GAP: i32 = 8;
const MIN_MODEL_COL_WIDTH: i32 = 220;

type RefreshCallback = Rc<dyn Fn()>;
type WeakRefreshCallback = Weak<dyn Fn()>;

/// Live widgets for an in-progress model download so progress events redraw
/// the circular progress ring and subtitle without rebuilding the table.
struct DownloadRowHandles {
    fraction: Rc<Cell<f64>>,
    ring: gtk::DrawingArea,
    button: gtk::Button,
    subtitle: gtk::Label,
    size_text: String,
}

/// Horizontal `SizeGroup`s shared between the table header and every row so
/// every column lines up to the exact pixel regardless of system font or DPI.
#[derive(Clone)]
struct TableColumns {
    mark: gtk::SizeGroup,
    quant: gtk::SizeGroup,
    grades: Vec<gtk::SizeGroup>,
    speed: gtk::SizeGroup,
    size: gtk::SizeGroup,
    action: gtk::SizeGroup,
}

impl TableColumns {
    fn new(grade_count: usize) -> Self {
        Self {
            mark: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            quant: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            grades: (0..grade_count)
                .map(|_| gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal))
                .collect(),
            speed: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            size: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            action: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
        }
    }
}

/// One visual row in the Models table. Catalog models with multiple
/// quantizations collapse into a single row with an inline `QUANT` popover.
struct ModelDisplayRow {
    group_id: String,
    title: String,
    target_model_id: String,
    target_quant: Option<String>,
    target_size_bytes: u64,
    target_is_downloaded: bool,
    target_is_downloading: bool,
    target_is_selected: bool,
    group_has_local: bool,
    group_has_selected: bool,
    downloaded_quant_count: usize,
    is_recommended: bool,
    missing_lang_count: usize,
    spoken_avg_error: Option<f64>,
    meta: ModelInfo,
    quant_options: Vec<CatalogQuantOption>,
}

pub struct ModelsPage {
    pub widget: gtk::Box,
    refresh_fn: Rc<dyn Fn()>,
    downloads: Rc<RefCell<HashMap<String, DownloadRowHandles>>>,
    last_progress: Rc<RefCell<HashMap<String, f64>>>,
}

impl ModelsPage {
    pub fn new(ctx: &UiContext) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        // ── Top Search & Capability Filter Bar (matches History margins) ────
        let top_clamp = adw::Clamp::builder()
            .maximum_size(CONTENT_MAX_WIDTH)
            .tightening_threshold(560)
            .margin_top(16)
            .margin_bottom(8)
            .margin_start(16)
            .margin_end(16)
            .build();

        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text("Search models…")
            .hexpand(true)
            .build();
        toolbar.append(&search_entry);

        let live_toggle = gtk::ToggleButton::builder()
            .label("Live")
            .tooltip_text("Only show models supporting live streaming preview")
            .build();
        toolbar.append(&live_toggle);

        let translate_toggle = gtk::ToggleButton::builder()
            .label("Translate")
            .tooltip_text("Only show models supporting translation to English")
            .build();
        toolbar.append(&translate_toggle);

        let open_dir_btn = gtk::Button::builder()
            .icon_name("folder-open-symbolic")
            .tooltip_text("Open models folder")
            .build();
        let app_dir = ctx.core.app.clone();
        open_dir_btn.connect_clicked(move |_| {
            if let Ok(dir) = paths::app_data_dir(&app_dir) {
                let models_dir = dir.join("models");
                let _ = std::fs::create_dir_all(&models_dir);
                let _ = std::process::Command::new("xdg-open").arg(models_dir).spawn();
            }
        });
        toolbar.append(&open_dir_btn);

        top_clamp.set_child(Some(&toolbar));
        root.append(&top_clamp);

        // ── Scrollable Table Panel ──────────────────────────────────────────
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();

        let table_clamp = adw::Clamp::builder()
            .maximum_size(CONTENT_MAX_WIDTH)
            .tightening_threshold(560)
            .margin_top(8)
            .margin_bottom(24)
            .margin_start(16)
            .margin_end(16)
            .build();

        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        card.set_overflow(gtk::Overflow::Hidden);

        // Horizontal scroll safeguard inside the card so picking many spoken
        // languages on a narrow window never crushes the Model name column.
        let h_scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .build();
        let table_inner = gtk::Box::new(gtk::Orientation::Vertical, 0);
        table_inner.set_hexpand(true);

        let header_slot = adw::Bin::new();
        table_inner.append(&header_slot);

        let list_box = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["untype-model-list"])
            .build();
        table_inner.append(&list_box);

        h_scroller.set_child(Some(&table_inner));
        card.append(&h_scroller);

        table_clamp.set_child(Some(&card));
        scrolled.set_child(Some(&table_clamp));
        root.append(&scrolled);

        let downloads: Rc<RefCell<HashMap<String, DownloadRowHandles>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let last_progress: Rc<RefCell<HashMap<String, f64>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let chosen_quants: Rc<RefCell<HashMap<String, String>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let refresh_slot: Rc<RefCell<Option<WeakRefreshCallback>>> = Rc::new(RefCell::new(None));
        let schedule_refresh: RefreshCallback = {
            let slot = refresh_slot.clone();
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

        let refresh_fn: Rc<dyn Fn()> = {
            let ctx = ctx.clone();
            let header_slot = header_slot.clone();
            let list_box = list_box.clone();
            let downloads = downloads.clone();
            let last_progress = last_progress.clone();
            let chosen_quants = chosen_quants.clone();
            let schedule_refresh = schedule_refresh.clone();
            let search_entry = search_entry.clone();
            let live_toggle = live_toggle.clone();
            let translate_toggle = translate_toggle.clone();

            Rc::new(move || {
                while let Some(child) = list_box.first_child() {
                    list_box.remove(&child);
                }
                downloads.borrow_mut().clear();

                let settings = ctx.core.settings();
                let selected_id = settings.selected_model;
                let spoken_langs = catalog::effective_spoken_languages(&settings.spoken_languages);
                let dense = spoken_langs.len() >= 4;
                let col_gap = if dense { DENSE_COL_GAP } else { COL_GAP };
                let enforce_min_model_w = spoken_langs.len() > 2;
                let cols = TableColumns::new(spoken_langs.len());

                header_slot.set_child(Some(&build_table_header(
                    &cols,
                    &spoken_langs,
                    col_gap,
                    enforce_min_model_w,
                )));

                let query = search_entry.text().trim().to_lowercase();
                let only_live = live_toggle.is_active();
                let only_translate = translate_toggle.is_active();

                let all_models: Vec<ModelInfo> = ctx.core.model_manager.get_available_models();
                let by_id: HashMap<&str, &ModelInfo> =
                    all_models.iter().map(|m| (m.id.as_str(), m)).collect();
                let chosen_snapshot = chosen_quants.borrow().clone();

                let mut seen_groups: HashSet<String> = HashSet::new();
                let mut rows: Vec<ModelDisplayRow> = Vec::new();

                for m in &all_models {
                    if let Some(group) = ctx.core.model_manager.catalog_quant_group(&m.id) {
                        if !seen_groups.insert(group.group_id.clone()) {
                            continue;
                        }
                        let chosen_id = chosen_snapshot.get(&group.group_id).map(String::as_str);
                        let Some(target) =
                            pick_display_quant(&group.options, chosen_id, &selected_id)
                        else {
                            continue;
                        };
                        let meta = by_id
                            .get(target.model_id.as_str())
                            .or_else(|| by_id.get(group.group_id.as_str()))
                            .copied()
                            .unwrap_or(m)
                            .clone();
                        let group_has_local = group
                            .options
                            .iter()
                            .any(|o| o.is_downloaded || o.is_downloading);
                        let group_has_selected = group
                            .options
                            .iter()
                            .any(|o| o.model_id == selected_id && o.is_downloaded);
                        let downloaded_quant_count =
                            group.options.iter().filter(|o| o.is_downloaded).count();
                        let missing_lang_count = spoken_langs
                            .iter()
                            .filter(|l| !catalog::model_supports_language(&meta.supported_languages, l))
                            .count();
                        let spoken_avg_error = if missing_lang_count == 0 {
                            catalog::geometric_mean_error(&target.model_id, &spoken_langs)
                        } else {
                            None
                        };

                        rows.push(ModelDisplayRow {
                            group_id: group.group_id,
                            title: group.base_name,
                            target_model_id: target.model_id.clone(),
                            target_quant: Some(target.quant.clone()),
                            target_size_bytes: target.size_bytes,
                            target_is_downloaded: target.is_downloaded,
                            target_is_downloading: target.is_downloading,
                            target_is_selected: target.model_id == selected_id
                                && target.is_downloaded,
                            group_has_local,
                            group_has_selected,
                            downloaded_quant_count,
                            is_recommended: group.is_recommended,
                            missing_lang_count,
                            spoken_avg_error,
                            meta,
                            quant_options: group.options,
                        });
                    } else {
                        let is_selected = m.id == selected_id && m.is_downloaded;
                        let missing_lang_count = if m.is_custom && m.supported_languages.is_empty()
                        {
                            0
                        } else {
                            spoken_langs
                                .iter()
                                .filter(|l| {
                                    !catalog::model_supports_language(&m.supported_languages, l)
                                })
                                .count()
                        };
                        rows.push(ModelDisplayRow {
                            group_id: m.id.clone(),
                            title: m.name.clone(),
                            target_model_id: m.id.clone(),
                            target_quant: infer_quant_from_filename(&m.filename),
                            target_size_bytes: m.size_mb * 1024 * 1024,
                            target_is_downloaded: m.is_downloaded,
                            target_is_downloading: m.is_downloading,
                            target_is_selected: is_selected,
                            group_has_local: m.is_downloaded || m.is_downloading,
                            group_has_selected: is_selected,
                            downloaded_quant_count: usize::from(m.is_downloaded),
                            is_recommended: m.is_recommended,
                            missing_lang_count,
                            spoken_avg_error: None,
                            meta: m.clone(),
                            quant_options: Vec::new(),
                        });
                    }
                }

                let filtered: Vec<ModelDisplayRow> = rows
                    .into_iter()
                    .filter(|r| {
                        if only_live && !r.meta.supports_streaming {
                            return false;
                        }
                        if only_translate && !r.meta.supports_translation {
                            return false;
                        }
                        if query.is_empty() {
                            return true;
                        }
                        let quants = r
                            .quant_options
                            .iter()
                            .map(|o| o.quant.as_str())
                            .collect::<Vec<_>>()
                            .join(" ");
                        let hay = format!(
                            "{} {} {} {} {}",
                            r.title, r.meta.description, r.group_id, r.target_model_id, quants
                        )
                        .to_lowercase();
                        query.split_whitespace().all(|tok| hay.contains(tok))
                    })
                    .collect();

                let mut yours: Vec<ModelDisplayRow> = Vec::new();
                let mut fits: Vec<ModelDisplayRow> = Vec::new();
                let mut partial: Vec<ModelDisplayRow> = Vec::new();
                for r in filtered {
                    if r.group_has_local {
                        yours.push(r);
                    } else if r.missing_lang_count == 0 {
                        fits.push(r);
                    } else {
                        partial.push(r);
                    }
                }

                yours.sort_by(|a, b| {
                    b.group_has_selected
                        .cmp(&a.group_has_selected)
                        .then_with(|| b.target_is_downloading.cmp(&a.target_is_downloading))
                        .then_with(|| a.title.cmp(&b.title))
                });

                let english_only = spoken_langs.len() == 1 && spoken_langs[0] == "en";
                fits.sort_by(|a, b| {
                    let rec_cmp = if english_only {
                        b.is_recommended.cmp(&a.is_recommended)
                    } else {
                        std::cmp::Ordering::Equal
                    };
                    rec_cmp
                        .then_with(|| compare_opt_error(a.spoken_avg_error, b.spoken_avg_error))
                        .then_with(|| {
                            b.meta
                                .accuracy_score
                                .partial_cmp(&a.meta.accuracy_score)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .then_with(|| a.title.cmp(&b.title))
                });

                partial.sort_by(|a, b| {
                    a.missing_lang_count
                        .cmp(&b.missing_lang_count)
                        .then_with(|| {
                            b.meta
                                .accuracy_score
                                .partial_cmp(&a.meta.accuracy_score)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .then_with(|| a.title.cmp(&b.title))
                });

                if yours.is_empty() && fits.is_empty() && partial.is_empty() {
                    let empty = gtk::ListBoxRow::new();
                    empty.set_activatable(false);
                    let lbl = gtk::Label::builder()
                        .label("No models match your filters")
                        .css_classes(["dim-label"])
                        .margin_top(24)
                        .margin_bottom(24)
                        .build();
                    empty.set_child(Some(&lbl));
                    list_box.append(&empty);
                    return;
                }

                let best_fit_id = if !english_only {
                    fits.first()
                        .filter(|r| r.spoken_avg_error.is_some())
                        .map(|r| r.group_id.clone())
                } else {
                    None
                };

                let mut has_prev = false;
                if !yours.is_empty() {
                    list_box.append(&build_section_row("YOUR MODELS", false));
                    for r in &yours {
                        let initial_pct = last_progress
                            .borrow()
                            .get(&r.target_model_id)
                            .copied()
                            .unwrap_or(0.0);
                        let row = build_model_row(
                            &ctx,
                            r,
                            &selected_id,
                            &spoken_langs,
                            dense,
                            col_gap,
                            enforce_min_model_w,
                            false,
                            false,
                            initial_pct,
                            &downloads,
                            &chosen_quants,
                            &schedule_refresh,
                            &cols,
                        );
                        list_box.append(&row);
                    }
                    has_prev = true;
                }

                if !fits.is_empty() {
                    let sec_title = if spoken_langs.len() > 1 {
                        "FITS YOUR LANGUAGES"
                    } else {
                        "AVAILABLE MODELS"
                    };
                    list_box.append(&build_section_row(sec_title, has_prev));
                    for r in &fits {
                        let initial_pct = last_progress
                            .borrow()
                            .get(&r.target_model_id)
                            .copied()
                            .unwrap_or(0.0);
                        let is_best_fit = best_fit_id.as_deref() == Some(r.group_id.as_str());
                        let row = build_model_row(
                            &ctx,
                            r,
                            &selected_id,
                            &spoken_langs,
                            dense,
                            col_gap,
                            enforce_min_model_w,
                            false,
                            is_best_fit,
                            initial_pct,
                            &downloads,
                            &chosen_quants,
                            &schedule_refresh,
                            &cols,
                        );
                        list_box.append(&row);
                    }
                    has_prev = true;
                }

                if !partial.is_empty() {
                    list_box.append(&build_section_row("MISSING A LANGUAGE", has_prev));
                    for r in &partial {
                        let initial_pct = last_progress
                            .borrow()
                            .get(&r.target_model_id)
                            .copied()
                            .unwrap_or(0.0);
                        let row = build_model_row(
                            &ctx,
                            r,
                            &selected_id,
                            &spoken_langs,
                            dense,
                            col_gap,
                            enforce_min_model_w,
                            true,
                            false,
                            initial_pct,
                            &downloads,
                            &chosen_quants,
                            &schedule_refresh,
                            &cols,
                        );
                        list_box.append(&row);
                    }
                }
            })
        };
        *refresh_slot.borrow_mut() = Some(Rc::downgrade(&refresh_fn));

        {
            let r = refresh_fn.clone();
            search_entry.connect_search_changed(move |_| r());
        }
        {
            let r = refresh_fn.clone();
            live_toggle.connect_toggled(move |_| r());
        }
        {
            let r = refresh_fn.clone();
            translate_toggle.connect_toggled(move |_| r());
        }

        // Row click activates downloaded quant or downloads selected quant
        {
            let ctx_act = ctx.clone();
            list_box.connect_row_activated(move |_, row| {
                let widget_name = row.widget_name();
                let id = widget_name.as_str();
                if id.is_empty() || id.starts_with("__") {
                    return;
                }
                if let Some(info) = ctx_act.core.model_manager.get_model_info(id) {
                    if info.is_downloading {
                        return;
                    }
                    if info.is_downloaded {
                        if ctx_act.core.settings().selected_model == info.id {
                            return;
                        }
                        select_model(&ctx_act, &info.id, &info.name);
                    } else {
                        start_download(&ctx_act, &info.id, &info.name);
                    }
                } else if let Some((desc, file)) = untype_core::catalog::quant_by_model_id(id) {
                    let display = format!("{} ({})", desc.name, file.quant);
                    start_download(&ctx_act, id, &display);
                }
            });
        }

        refresh_fn();

        Self {
            widget: root,
            refresh_fn,
            downloads,
            last_progress,
        }
    }

    pub fn refresh(&self) {
        (self.refresh_fn)();
    }

    pub fn clear_download_progress(&self, model_id: &str) {
        self.last_progress.borrow_mut().remove(model_id);
    }

    pub fn update_download_progress(&self, model_id: &str, percentage: f64) {
        let clamped = percentage.clamp(0.0, 100.0);
        self.last_progress
            .borrow_mut()
            .insert(model_id.to_string(), clamped);

        let updated = {
            let map = self.downloads.borrow();
            if let Some(h) = map.get(model_id) {
                h.fraction.set(clamped / 100.0);
                h.ring.queue_draw();
                h.button.set_tooltip_text(Some(&format!(
                    "Downloading {:.0}% — Click to cancel",
                    clamped
                )));
                h.subtitle
                    .set_text(&format_download_line(clamped, &h.size_text));
                true
            } else {
                false
            }
        };

        // If progress arrived before the row switched into its downloading state,
        // rebuild once so the progress ring appears immediately.
        if !updated {
            (self.refresh_fn)();
        }
    }
}

fn select_model(ctx: &UiContext, id: &str, name: &str) {
    let core = ctx.core.clone();
    let id_owned = id.to_string();
    let name_owned = name.to_string();
    let ctx_done = ctx.clone();

    let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
    std::thread::spawn(move || {
        let res = core.switch_active_model(&id_owned);
        let _ = tx.send_blocking(res);
    });

    glib::spawn_future_local(async move {
        if let Ok(res) = rx.recv().await {
            match res {
                Ok(()) => ctx_done.toast(&format!("Selected {name_owned}")),
                Err(e) => ctx_done.toast(&format!("Failed to load {name_owned}: {e}")),
            }
            (ctx_done.refresh_sidebar)();
        }
    });
}

fn start_download(ctx: &UiContext, id: &str, name: &str) {
    let mm = ctx.core.model_manager.clone();
    let app = ctx.core.app.clone();
    let id_owned = id.to_string();
    ctx.toast(&format!("Downloading {name}…"));
    async_runtime::spawn(async move {
        if let Err(e) = mm.download_model(&id_owned).await {
            log::error!("Model download failed for {id_owned}: {e}");
            let _ = app.emit("models-changed", ());
        }
    });
}

fn format_download_line(percentage: f64, size_text: &str) -> String {
    if size_text == "—" {
        format!("Downloading… {:.0}%", percentage)
    } else {
        format!("Downloading… {:.0}% of {size_text}", percentage)
    }
}

fn make_col_cell(
    group: &gtk::SizeGroup,
    child: &impl IsA<gtk::Widget>,
    align: gtk::Align,
) -> adw::Bin {
    // Per GTK4 GtkSizeGroup docs, widgets in a SizeGroup must NOT expand
    // horizontally; explicitly setting `hexpand(false)` on both child and Bin
    // prevents expand propagation so every column gets the exact SizeGroup width.
    child.set_hexpand(false);
    child.set_halign(align);
    child.set_valign(gtk::Align::Center);
    let cell = adw::Bin::new();
    cell.set_hexpand(false);
    cell.set_halign(gtk::Align::Fill);
    cell.set_valign(gtk::Align::Center);
    cell.set_child(Some(child));
    group.add_widget(&cell);
    cell
}

fn build_table_header(
    cols: &TableColumns,
    spoken_langs: &[String],
    col_gap: i32,
    enforce_min_model_w: bool,
) -> gtk::Box {
    let h = gtk::Box::new(gtk::Orientation::Horizontal, col_gap);
    h.add_css_class("untype-table-header");

    let mark_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    mark_spacer.set_width_request(24);
    h.append(&make_col_cell(&cols.mark, &mark_spacer, gtk::Align::Center));

    let model_lbl = gtk::Label::builder()
        .label("MODEL")
        .halign(gtk::Align::Fill)
        .xalign(0.0)
        .hexpand(true)
        .build();
    if enforce_min_model_w {
        model_lbl.set_width_request(MIN_MODEL_COL_WIDTH);
    }
    h.append(&model_lbl);

    let quant_lbl = gtk::Label::new(Some("QUANT"));
    h.append(&make_col_cell(&cols.quant, &quant_lbl, gtk::Align::Center));

    for (code, sg) in spoken_langs.iter().zip(cols.grades.iter()) {
        let lang_lbl = gtk::Label::builder()
            .label(code.to_uppercase())
            .tooltip_text(format!(
                "{} accuracy grade (A <5%, B 5–10%, C 10–20%, D 20–30% error)",
                language_name(code)
            ))
            .build();
        h.append(&make_col_cell(sg, &lang_lbl, gtk::Align::Center));
    }

    let spd_lbl = gtk::Label::new(Some("SPEED"));
    h.append(&make_col_cell(&cols.speed, &spd_lbl, gtk::Align::Center));

    let size_lbl = gtk::Label::new(Some("SIZE"));
    h.append(&make_col_cell(&cols.size, &size_lbl, gtk::Align::End));

    let act_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    act_spacer.set_width_request(34);
    h.append(&make_col_cell(&cols.action, &act_spacer, gtk::Align::Center));

    h
}

fn build_section_row(title: &str, top_border: bool) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_activatable(false);
    row.set_selectable(false);
    row.set_widget_name("__section");

    let lbl = gtk::Label::builder()
        .label(title)
        .halign(gtk::Align::Fill)
        .hexpand(true)
        .xalign(0.0)
        .build();
    if top_border {
        lbl.add_css_class("untype-table-section");
    } else {
        lbl.add_css_class("untype-table-section-first");
    }
    row.set_child(Some(&lbl));
    row
}

#[allow(clippy::too_many_arguments)]
fn build_model_row(
    ctx: &UiContext,
    r: &ModelDisplayRow,
    selected_id: &str,
    spoken_langs: &[String],
    dense: bool,
    col_gap: i32,
    enforce_min_model_w: bool,
    dim_missing: bool,
    is_best_fit: bool,
    initial_pct: f64,
    downloads: &Rc<RefCell<HashMap<String, DownloadRowHandles>>>,
    chosen_quants: &Rc<RefCell<HashMap<String, String>>>,
    schedule_refresh: &Rc<dyn Fn()>,
    cols: &TableColumns,
) -> gtk::ListBoxRow {
    let m = &r.meta;
    let row = gtk::ListBoxRow::new();
    row.set_activatable(!r.target_is_downloading);
    row.set_widget_name(&r.target_model_id);

    let h = gtk::Box::new(gtk::Orientation::Horizontal, col_gap);
    h.add_css_class("untype-model-row");
    if r.target_is_selected {
        h.add_css_class("untype-model-row-active");
    }
    if dim_missing && r.missing_lang_count > 0 {
        h.add_css_class("untype-model-row-dim");
    }

    // 1. Left status mark
    let mark_widget: gtk::Widget = if r.target_is_downloading {
        let icon = gtk::Image::from_icon_name("folder-download-symbolic");
        icon.add_css_class("accent");
        icon.upcast()
    } else if r.target_is_selected {
        let icon = gtk::Image::from_icon_name("radio-checked-symbolic");
        icon.add_css_class("accent");
        icon.upcast()
    } else if r.target_is_downloaded {
        let icon = gtk::Image::from_icon_name("radio-symbolic");
        icon.add_css_class("dim-label");
        icon.upcast()
    } else {
        let icon = gtk::Image::from_icon_name("folder-download-symbolic");
        icon.add_css_class("dim-label");
        icon.upcast()
    };
    h.append(&make_col_cell(&cols.mark, &mark_widget, gtk::Align::Center));

    // 2. Model name + compact badges + 1-line description/languages (ONLY expanding column)
    let info_col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    info_col.set_hexpand(true);
    info_col.set_halign(gtk::Align::Fill);
    info_col.set_valign(gtk::Align::Center);
    if enforce_min_model_w {
        info_col.set_width_request(MIN_MODEL_COL_WIDTH);
    }

    let title_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let name_lbl = gtk::Label::builder()
        .label(&r.title)
        .halign(gtk::Align::Start)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    title_line.append(&name_lbl);

    if r.target_is_selected {
        title_line.append(&make_badge("Active", "untype-badge-accent"));
    } else if is_best_fit {
        title_line.append(&make_badge("Best fit", "untype-badge-ok"));
    } else if r.is_recommended && r.missing_lang_count == 0 {
        title_line.append(&make_badge("Recommended", ""));
    }
    if m.supports_streaming {
        title_line.append(&make_badge("Live", ""));
    }
    if m.supports_translation {
        title_line.append(&make_badge("Translate", ""));
    }
    if m.is_custom {
        title_line.append(&make_badge("Custom", ""));
    }
    info_col.append(&title_line);

    let size_text = if r.target_size_bytes > 0 {
        format_bytes(r.target_size_bytes)
    } else {
        "—".to_string()
    };

    let sub_lbl = if r.target_is_downloading {
        gtk::Label::builder()
            .label(format_download_line(initial_pct, &size_text))
            .halign(gtk::Align::Start)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label", "untype-tabular"])
            .build()
    } else {
        let mut sub_parts = Vec::new();
        if m.supported_languages.len() > 1 {
            sub_parts.push(format!("{} languages", m.supported_languages.len()));
        } else if let Some(lang) = m.supported_languages.first() {
            sub_parts.push(lang.to_uppercase());
        }
        if !m.description.is_empty() {
            sub_parts.push(m.description.clone());
        }
        if r.downloaded_quant_count > 1 {
            sub_parts.push(format!("{} quants downloaded", r.downloaded_quant_count));
        }
        gtk::Label::builder()
            .label(sub_parts.join(" · "))
            .halign(gtk::Align::Start)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label"])
            .build()
    };
    info_col.append(&sub_lbl);
    h.append(&info_col);

    // 3. Quantization column (inline popover picker when multiple quants exist)
    let quant_widget = build_quant_cell(
        ctx,
        r,
        selected_id,
        chosen_quants,
        schedule_refresh,
    );
    h.append(&make_col_cell(&cols.quant, &quant_widget, gtk::Align::Center));

    // 4. Individual per-language Accuracy Grade Chips (one column per spoken language)
    for (lang_code, sg) in spoken_langs.iter().zip(cols.grades.iter()) {
        let grade = catalog::model_grade_for_language(
            &r.target_model_id,
            &m.supported_languages,
            m.is_custom,
            lang_code,
        );
        let tip = format_grade_tooltip(lang_code, &grade, m.is_custom);
        let chip = gtk::Label::builder()
            .label(grade.label)
            .tooltip_text(tip)
            .build();
        chip.add_css_class("untype-grade-chip");
        if dense {
            chip.add_css_class("untype-grade-chip-dense");
        }
        chip.add_css_class(grade_css_class(grade.letter));
        h.append(&make_col_cell(sg, &chip, gtk::Align::Center));
    }

    // 5. Speed 4-Bar Meter (centered inside shared `cols.speed` width)
    let spd_bar = build_speed_bars(
        m.speed_score,
        m.is_custom,
        catalog::model_rtf(&r.target_model_id),
    );
    h.append(&make_col_cell(&cols.speed, &spd_bar, gtk::Align::Center));

    // 6. Size column (right-aligned inside shared `cols.size` width)
    let size_lbl = gtk::Label::builder()
        .label(&size_text)
        .css_classes(["caption", "dim-label", "untype-tabular"])
        .build();
    h.append(&make_col_cell(&cols.size, &size_lbl, gtk::Align::End));

    // 7. Action slot (Progress Ring + Cancel while downloading / Delete / Download)
    let target_display_name = match &r.target_quant {
        Some(q) => format!("{} ({q})", r.title),
        None => r.title.clone(),
    };
    let act_btn: gtk::Button = if r.target_is_downloading {
        let fraction = Rc::new(Cell::new((initial_pct / 100.0).clamp(0.0, 1.0)));
        let ring = build_progress_ring(fraction.clone());
        let cancel_btn = gtk::Button::builder()
            .child(&ring)
            .tooltip_text(format!(
                "Downloading {:.0}% — Click to cancel",
                initial_pct
            ))
            .css_classes(["flat", "circular"])
            .build();
        let mm = ctx.core.model_manager.clone();
        let id = r.target_model_id.clone();
        cancel_btn.connect_clicked(move |_| {
            let _ = mm.cancel_download(&id);
        });
        downloads.borrow_mut().insert(
            r.target_model_id.clone(),
            DownloadRowHandles {
                fraction,
                ring,
                button: cancel_btn.clone(),
                subtitle: sub_lbl,
                size_text,
            },
        );
        cancel_btn
    } else if r.target_is_downloaded {
        let del_btn = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text(format!("Delete {target_display_name}"))
            .css_classes(["flat"])
            .build();
        let ctx_d = ctx.clone();
        let id = r.target_model_id.clone();
        let group_id = r.group_id.clone();
        let name = target_display_name;
        let chosen_d = chosen_quants.clone();
        del_btn.connect_clicked(move |_| {
            if chosen_d.borrow().get(&group_id).map(String::as_str) == Some(id.as_str()) {
                chosen_d.borrow_mut().remove(&group_id);
            }
            match ctx_d.core.model_manager.delete_model(&id) {
                Ok(()) => {
                    if ctx_d.core.settings().selected_model == id {
                        ctx_d.core.update_settings(|s| s.selected_model.clear());
                    }
                    let tm = ctx_d.core.transcription_manager.clone();
                    let deleted_id = id.clone();
                    if tm.get_current_model().as_deref() == Some(deleted_id.as_str()) {
                        std::thread::spawn(move || {
                            let _ = tm.unload_model();
                        });
                    }
                    ctx_d.toast(&format!("Deleted {name}"));
                }
                Err(e) => ctx_d.toast(&format!("Delete failed: {e}")),
            }
        });
        del_btn
    } else {
        let dl_btn = gtk::Button::builder()
            .icon_name("document-save-symbolic")
            .tooltip_text(format!("Download {target_display_name}"))
            .css_classes(["flat"])
            .build();
        let ctx_dl = ctx.clone();
        let id = r.target_model_id.clone();
        let name = target_display_name;
        dl_btn.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            start_download(&ctx_dl, &id, &name);
        });
        dl_btn
    };
    h.append(&make_col_cell(&cols.action, &act_btn, gtk::Align::Center));

    row.set_child(Some(&h));
    row
}

fn build_quant_cell(
    ctx: &UiContext,
    r: &ModelDisplayRow,
    selected_id: &str,
    chosen_quants: &Rc<RefCell<HashMap<String, String>>>,
    schedule_refresh: &Rc<dyn Fn()>,
) -> gtk::Widget {
    if r.quant_options.len() > 1 {
        let label_text = r.target_quant.as_deref().unwrap_or("—");
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        inner.append(&gtk::Label::new(Some(label_text)));
        let arrow = gtk::Image::from_icon_name("pan-down-symbolic");
        arrow.set_pixel_size(12);
        inner.append(&arrow);

        let pop = gtk::Popover::new();
        let pop_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        pop_box.set_margin_top(6);
        pop_box.set_margin_bottom(6);
        pop_box.set_margin_start(6);
        pop_box.set_margin_end(6);

        let hdr = gtk::Label::builder()
            .label("Quantization")
            .halign(gtk::Align::Start)
            .xalign(0.0)
            .margin_start(8)
            .margin_bottom(4)
            .css_classes(["caption", "dim-label"])
            .build();
        pop_box.append(&hdr);

        for opt in &r.quant_options {
            let row_btn = gtk::Button::builder()
                .css_classes(["flat"])
                .build();
            let rh = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            rh.set_width_request(248);

            let q_lbl = gtk::Label::builder()
                .label(&opt.quant)
                .width_chars(7)
                .xalign(0.0)
                .css_classes(["heading", "untype-tabular"])
                .build();
            rh.append(&q_lbl);

            let hint = quant_hint(&opt.quant, opt.is_default);
            let h_lbl = gtk::Label::builder()
                .label(hint)
                .hexpand(true)
                .xalign(0.0)
                .css_classes(["caption", "dim-label"])
                .build();
            rh.append(&h_lbl);

            let opt_is_active = opt.is_downloaded && opt.model_id == selected_id;
            if opt_is_active {
                let badge = make_badge("Active", "untype-badge-accent");
                rh.append(&badge);
            } else if opt.is_downloaded {
                let chk = gtk::Image::from_icon_name("object-select-symbolic");
                chk.add_css_class("accent");
                chk.set_tooltip_text(Some("Downloaded"));
                rh.append(&chk);
            }

            let s_lbl = gtk::Label::builder()
                .label(format_bytes(opt.size_bytes))
                .css_classes(["caption", "dim-label", "untype-tabular"])
                .build();
            rh.append(&s_lbl);

            row_btn.set_child(Some(&rh));

            let ctx_p = ctx.clone();
            let chosen_p = chosen_quants.clone();
            let refresh_p = schedule_refresh.clone();
            let pop_p = pop.clone();
            let group_id = r.group_id.clone();
            let opt_id = opt.model_id.clone();
            let opt_downloaded = opt.is_downloaded;
            let opt_display = format!("{} ({})", r.title, opt.quant);

            row_btn.connect_clicked(move |_| {
                pop_p.popdown();
                chosen_p
                    .borrow_mut()
                    .insert(group_id.clone(), opt_id.clone());
                if opt_downloaded && ctx_p.core.settings().selected_model != opt_id {
                    select_model(&ctx_p, &opt_id, &opt_display);
                }
                refresh_p();
            });

            pop_box.append(&row_btn);
        }

        pop.set_child(Some(&pop_box));

        let menu_btn = gtk::MenuButton::builder()
            .child(&inner)
            .popover(&pop)
            .tooltip_text("Choose quantization")
            .sensitive(!r.target_is_downloading)
            .css_classes(["flat", "untype-tabular"])
            .build();
        menu_btn.upcast()
    } else if let Some(ref q) = r.target_quant {
        gtk::Label::builder()
            .label(q)
            .css_classes(["untype-badge-quant"])
            .build()
            .upcast()
    } else {
        gtk::Label::builder()
            .label("—")
            .css_classes(["caption", "dim-label"])
            .build()
            .upcast()
    }
}

fn pick_display_quant<'a>(
    options: &'a [CatalogQuantOption],
    chosen_id: Option<&str>,
    selected_id: &str,
) -> Option<&'a CatalogQuantOption> {
    if options.is_empty() {
        return None;
    }
    if let Some(downloading) = options.iter().find(|o| o.is_downloading) {
        return Some(downloading);
    }
    if let Some(id) = chosen_id {
        if let Some(found) = options.iter().find(|o| o.model_id == id) {
            return Some(found);
        }
    }
    if let Some(active) = options
        .iter()
        .find(|o| o.model_id == selected_id && o.is_downloaded)
    {
        return Some(active);
    }
    if let Some(default_dl) = options.iter().find(|o| o.is_default && o.is_downloaded) {
        return Some(default_dl);
    }
    if let Some(any_dl) = options.iter().find(|o| o.is_downloaded) {
        return Some(any_dl);
    }
    options
        .iter()
        .find(|o| o.is_default)
        .or_else(|| options.first())
}

fn quant_hint(quant: &str, is_default: bool) -> &'static str {
    if is_default {
        return "Recommended";
    }
    match quant.to_ascii_uppercase().as_str() {
        "F32" => "Full precision",
        "BF16" => "Half precision (bf16)",
        "F16" => "Half precision",
        "Q8_0" => "High quality",
        "Q6_K" => "Near-lossless",
        "Q5_K_M" | "Q5_K_S" | "Q5_1" | "Q5_0" => "Compact",
        "Q4_K_M" | "Q4_K_S" | "Q4_1" | "Q4_0" => "Smallest",
        _ => "",
    }
}

fn infer_quant_from_filename(filename: &str) -> Option<String> {
    let stem = filename
        .strip_suffix(".gguf")
        .or_else(|| filename.strip_suffix(".GGUF"))?;
    let is_quant_token = |tok: &str| -> bool {
        let u = tok.to_ascii_uppercase();
        if matches!(u.as_str(), "F32" | "F16" | "BF16") {
            return true;
        }
        if let Some(rest) = u.strip_prefix("IQ").or_else(|| u.strip_prefix('Q')) {
            return rest.chars().next().is_some_and(|c| c.is_ascii_digit())
                && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        }
        false
    };
    if let Some((_, tail)) = stem.rsplit_once(['-', '.']) {
        if is_quant_token(tail) {
            return Some(tail.to_ascii_uppercase());
        }
    }
    for (idx, ch) in stem.char_indices() {
        if ch == '_' {
            let tail = &stem[idx + 1..];
            if is_quant_token(tail) {
                return Some(tail.to_ascii_uppercase());
            }
        }
    }
    None
}

/// Circular Cairo progress ring with a subtle centered stop square (replaces
/// the Download button while a model is downloading).
fn build_progress_ring(fraction: Rc<Cell<f64>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(22)
        .content_height(22)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();

    area.set_draw_func(move |_a, cr, w, h| {
        let cx = w as f64 / 2.0;
        let cy = h as f64 / 2.0;
        let radius = (cx.min(cy) - 2.0).max(4.0);
        let style = adw::StyleManager::default();
        let accent = style.accent_color_rgba();
        let is_dark = style.is_dark();

        cr.set_line_width(2.4);
        cr.set_line_cap(gtk::cairo::LineCap::Round);

        // Background track ring
        if is_dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.16);
        }
        cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();

        // Accent progress arc starting at 12 o'clock (minimum 6% notch while connecting)
        let frac = fraction.get().clamp(0.06, 1.0);
        let start = -std::f64::consts::FRAC_PI_2;
        let end = start + std::f64::consts::TAU * frac;
        cr.set_source_rgba(
            accent.red() as f64,
            accent.green() as f64,
            accent.blue() as f64,
            0.98,
        );
        cr.arc(cx, cy, radius, start, end);
        let _ = cr.stroke();

        // Subtle centered stop square so clicking the ring to cancel is obvious
        let sq = 5.5;
        if is_dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.72);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.65);
        }
        cr.rectangle(cx - sq / 2.0, cy - sq / 2.0, sq, sq);
        let _ = cr.fill();
    });

    area
}

fn compare_opt_error(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

fn grade_css_class(letter: GradeLetter) -> &'static str {
    match letter {
        GradeLetter::A => "untype-grade-a",
        GradeLetter::B => "untype-grade-b",
        GradeLetter::C => "untype-grade-c",
        GradeLetter::D | GradeLetter::F => "untype-grade-d",
        GradeLetter::None => "untype-grade-none",
    }
}

fn format_grade_tooltip(lang_code: &str, grade: &catalog::LanguageGrade, is_custom: bool) -> String {
    let lang = language_name(lang_code);
    if is_custom && grade.error_percent.is_none() && !grade.unsupported {
        return format!("{lang}: Unrated custom model");
    }
    if grade.unsupported {
        return format!("{lang}: Not supported by this model");
    }
    match grade.error_percent {
        Some(err) => {
            let band = match grade.letter {
                GradeLetter::A => "Excellent",
                GradeLetter::B => "Very good",
                GradeLetter::C => "Usable",
                GradeLetter::D => "Rough",
                GradeLetter::F => "High error",
                GradeLetter::None => "Rated",
            };
            format!("{lang}: {} — {band} ({err:.1}% error)", grade.label)
        }
        None => format!("{lang}: Supported, not benchmarked yet"),
    }
}

fn build_speed_bars(score: f32, is_custom: bool, rtf: Option<f64>) -> gtk::DrawingArea {
    let level: usize = if is_custom || score <= 0.0 {
        0
    } else if score >= 0.82 {
        4
    } else if score >= 0.62 {
        3
    } else if score >= 0.42 {
        2
    } else {
        1
    };

    let base_tip = match level {
        4 => "Very fast",
        3 => "Fast",
        2 => "Moderate speed",
        1 => "Slower (heavier model)",
        _ => "Speed unrated",
    };
    let tip = match rtf {
        Some(r) if r > 0.0 => format!("{base_tip} (~{:.1}s per 30s audio)", 30.0 / r),
        _ => base_tip.to_string(),
    };

    let area = gtk::DrawingArea::builder()
        .content_width(28)
        .content_height(14)
        .tooltip_text(tip)
        .valign(gtk::Align::Center)
        .build();

    area.set_draw_func(move |_a, cr, _w, h| {
        let hf = h as f64;
        let style = adw::StyleManager::default();
        let accent = style.accent_color_rgba();
        let is_dark = style.is_dark();

        let bar_w = 4.0;
        let gap = 3.0;
        let heights = [0.35, 0.55, 0.77, 1.0];

        for (i, &frac) in heights.iter().enumerate() {
            let bh = (hf * frac).max(3.0);
            let x = i as f64 * (bar_w + gap);
            let y = hf - bh;
            if i < level {
                cr.set_source_rgba(
                    accent.red() as f64,
                    accent.green() as f64,
                    accent.blue() as f64,
                    0.95,
                );
            } else if is_dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.16);
            }
            cr.rectangle(x, y, bar_w, bh);
            let _ = cr.fill();
        }
    });

    area
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(id: &str, quant: &str, is_default: bool, dl: bool, ing: bool) -> CatalogQuantOption {
        CatalogQuantOption {
            model_id: id.into(),
            quant: quant.into(),
            filename: format!("m-{quant}.gguf"),
            size_bytes: 100,
            is_default,
            is_downloaded: dl,
            is_downloading: ing,
        }
    }

    #[test]
    fn pick_display_quant_respects_downloading_chosen_active_and_default_priority() {
        let opts = vec![
            opt("m/f16", "F16", false, false, false),
            opt("m/q8", "Q8_0", true, false, false),
            opt("m/q4", "Q4_K_M", false, true, false),
        ];
        // Downloaded alternate wins over undownloaded default when nothing chosen/active.
        assert_eq!(
            pick_display_quant(&opts, None, "").unwrap().model_id,
            "m/q4"
        );
        // Explicit user choice overrides downloaded alternate (e.g. previewing F16 to download).
        assert_eq!(
            pick_display_quant(&opts, Some("m/f16"), "m/q4")
                .unwrap()
                .model_id,
            "m/f16"
        );
        // Active downloading quant always takes top priority.
        let opts_dl = vec![
            opt("m/f16", "F16", false, false, true),
            opt("m/q8", "Q8_0", true, true, false),
        ];
        assert_eq!(
            pick_display_quant(&opts_dl, Some("m/q8"), "m/q8")
                .unwrap()
                .model_id,
            "m/f16"
        );
    }

    #[test]
    fn infer_quant_extracts_common_gguf_quant_tags() {
        assert_eq!(
            infer_quant_from_filename("cohere-transcribe-2.0-Q4_K_M.gguf").as_deref(),
            Some("Q4_K_M")
        );
        assert_eq!(
            infer_quant_from_filename("whisper-medium-q8_0.gguf").as_deref(),
            Some("Q8_0")
        );
        assert_eq!(
            infer_quant_from_filename("custom.BF16.gguf").as_deref(),
            Some("BF16")
        );
        assert_eq!(
            infer_quant_from_filename("custom_IQ4_XS.gguf").as_deref(),
            Some("IQ4_XS")
        );
        assert_eq!(infer_quant_from_filename("legacy-model.bin"), None);
    }
}
