//! Models page — Handy-style searchable, sectioned model table with pixel-aligned
//! columns (via shared `gtk::SizeGroup`s), Accuracy grade chips, 4-bar Speed
//! meters, Size column, and one-click use/download.

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use untype_core::context::async_runtime;
use untype_core::managers::model::ModelInfo;
use untype_core::paths;
use untype_core::Emitter;

use crate::ui::{format_bytes, make_badge, UiContext, CONTENT_MAX_WIDTH};

const COL_GAP: i32 = 12;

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
    accuracy: gtk::SizeGroup,
    speed: gtk::SizeGroup,
    size: gtk::SizeGroup,
    action: gtk::SizeGroup,
}

impl TableColumns {
    fn new() -> Self {
        Self {
            mark: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            accuracy: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            speed: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            size: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            action: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
        }
    }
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
            .placeholder_text("Search models or languages…")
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
            .margin_top(4)
            .margin_bottom(24)
            .margin_start(16)
            .margin_end(16)
            .build();

        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        card.add_css_class("untype-model-table-card");

        let cols = TableColumns::new();

        // Aligned column header row sharing `TableColumns` SizeGroups with every data row
        card.append(&build_table_header(&cols));

        let list_box = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["untype-model-list"])
            .build();
        card.append(&list_box);

        table_clamp.set_child(Some(&card));
        scrolled.set_child(Some(&table_clamp));
        root.append(&scrolled);

        let downloads: Rc<RefCell<HashMap<String, DownloadRowHandles>>> =
            Rc::new(RefCell::new(HashMap::new()));
        let last_progress: Rc<RefCell<HashMap<String, f64>>> =
            Rc::new(RefCell::new(HashMap::new()));

        let refresh_fn: Rc<dyn Fn()> = {
            let ctx = ctx.clone();
            let list_box = list_box.clone();
            let downloads = downloads.clone();
            let last_progress = last_progress.clone();
            let search_entry = search_entry.clone();
            let live_toggle = live_toggle.clone();
            let translate_toggle = translate_toggle.clone();
            let cols = cols.clone();

            Rc::new(move || {
                while let Some(child) = list_box.first_child() {
                    list_box.remove(&child);
                }
                downloads.borrow_mut().clear();

                let selected_id = ctx.core.settings().selected_model;
                let query = search_entry.text().trim().to_lowercase();
                let only_live = live_toggle.is_active();
                let only_translate = translate_toggle.is_active();

                let all_models: Vec<ModelInfo> = ctx
                    .core
                    .model_manager
                    .get_available_models()
                    .into_iter()
                    .filter(|m| {
                        if only_live && !m.supports_streaming {
                            return false;
                        }
                        if only_translate && !m.supports_translation {
                            return false;
                        }
                        if query.is_empty() {
                            return true;
                        }
                        let langs = m.supported_languages.join(" ");
                        let hay = format!("{} {} {} {}", m.name, m.description, m.id, langs)
                            .to_lowercase();
                        query.split_whitespace().all(|tok| hay.contains(tok))
                    })
                    .collect();

                let (mut yours, mut available): (Vec<ModelInfo>, Vec<ModelInfo>) = all_models
                    .into_iter()
                    .partition(|m| m.is_downloaded || m.is_downloading);

                yours.sort_by(|a, b| {
                    let a_active = a.id == selected_id;
                    let b_active = b.id == selected_id;
                    b_active
                        .cmp(&a_active)
                        .then_with(|| b.is_downloading.cmp(&a.is_downloading))
                        .then_with(|| a.name.cmp(&b.name))
                });

                available.sort_by(|a, b| {
                    b.is_recommended
                        .cmp(&a.is_recommended)
                        .then_with(|| {
                            b.accuracy_score
                                .partial_cmp(&a.accuracy_score)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .then_with(|| a.name.cmp(&b.name))
                });

                if yours.is_empty() && available.is_empty() {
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

                if !yours.is_empty() {
                    list_box.append(&build_section_row("YOUR MODELS", false));
                    for m in &yours {
                        let initial_pct = last_progress.borrow().get(&m.id).copied().unwrap_or(0.0);
                        let row = build_model_row(
                            &ctx,
                            m,
                            m.id == selected_id,
                            initial_pct,
                            &downloads,
                            &cols,
                        );
                        list_box.append(&row);
                    }
                }

                if !available.is_empty() {
                    list_box.append(&build_section_row("AVAILABLE MODELS", !yours.is_empty()));
                    for m in &available {
                        let initial_pct = last_progress.borrow().get(&m.id).copied().unwrap_or(0.0);
                        let row =
                            build_model_row(&ctx, m, false, initial_pct, &downloads, &cols);
                        list_box.append(&row);
                    }
                }
            })
        };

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

        // Row click activates downloaded model or downloads remote model (Handy behavior)
        {
            let ctx_act = ctx.clone();
            list_box.connect_row_activated(move |_, row| {
                let widget_name = row.widget_name();
                let id = widget_name.as_str();
                if id.is_empty() || id.starts_with("__") {
                    return;
                }
                let Some(info) = ctx_act.core.model_manager.get_model_info(id) else {
                    return;
                };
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
    let id_owned = id.to_string();
    ctx.core.update_settings(|s| s.selected_model = id_owned);
    let tm = ctx.core.transcription_manager.clone();
    std::thread::spawn(move || {
        tm.initiate_model_load(true);
    });
    ctx.toast(&format!("Selected {name}"));
    (ctx.refresh_sidebar)();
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

fn build_table_header(cols: &TableColumns) -> gtk::Box {
    let h = gtk::Box::new(gtk::Orientation::Horizontal, COL_GAP);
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
    h.append(&model_lbl);

    let acc_lbl = gtk::Label::new(Some("ACCURACY"));
    h.append(&make_col_cell(&cols.accuracy, &acc_lbl, gtk::Align::Center));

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

fn build_model_row(
    ctx: &UiContext,
    m: &ModelInfo,
    is_selected: bool,
    initial_pct: f64,
    downloads: &Rc<RefCell<HashMap<String, DownloadRowHandles>>>,
    cols: &TableColumns,
) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_activatable(!m.is_downloading);
    row.set_widget_name(&m.id);

    let h = gtk::Box::new(gtk::Orientation::Horizontal, COL_GAP);
    h.add_css_class("untype-model-row");
    if is_selected {
        h.add_css_class("untype-model-row-active");
    }

    // 1. Left status mark
    let mark_widget: gtk::Widget = if m.is_downloading {
        let icon = gtk::Image::from_icon_name("folder-download-symbolic");
        icon.add_css_class("accent");
        icon.upcast()
    } else if is_selected {
        let icon = gtk::Image::from_icon_name("radio-checked-symbolic");
        icon.add_css_class("accent");
        icon.upcast()
    } else if m.is_downloaded {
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

    let title_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let name_lbl = gtk::Label::builder()
        .label(&m.name)
        .halign(gtk::Align::Start)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["heading"])
        .build();
    title_line.append(&name_lbl);

    if is_selected {
        title_line.append(&make_badge("Active", "untype-badge-accent"));
    } else if m.is_recommended {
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

    let size_text = if m.size_mb > 0 {
        format_bytes(m.size_mb * 1024 * 1024)
    } else {
        "—".to_string()
    };

    let sub_lbl = if m.is_downloading {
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

    // 3. Accuracy Grade Chip (centered inside shared `cols.accuracy` width)
    let (grade_lbl, grade_css) = accuracy_grade(m.accuracy_score, m.is_custom);
    let chip = gtk::Label::builder()
        .label(grade_lbl)
        .css_classes(["untype-grade-chip", grade_css])
        .tooltip_text(if m.is_custom || m.accuracy_score <= 0.0 {
            "Unrated custom model".to_string()
        } else {
            format!("Accuracy score: {:.0}%", m.accuracy_score * 100.0)
        })
        .build();
    h.append(&make_col_cell(&cols.accuracy, &chip, gtk::Align::Center));

    // 4. Speed 4-Bar Meter (centered inside shared `cols.speed` width)
    let spd_bar = build_speed_bars(m.speed_score, m.is_custom);
    h.append(&make_col_cell(&cols.speed, &spd_bar, gtk::Align::Center));

    // 5. Size column (right-aligned inside shared `cols.size` width)
    let size_lbl = gtk::Label::builder()
        .label(&size_text)
        .css_classes(["caption", "dim-label", "untype-tabular"])
        .build();
    h.append(&make_col_cell(&cols.size, &size_lbl, gtk::Align::End));

    // 6. Action slot (Progress Ring + Cancel while downloading / Delete / Download)
    let act_btn: gtk::Button = if m.is_downloading {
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
        let id = m.id.clone();
        cancel_btn.connect_clicked(move |_| {
            let _ = mm.cancel_download(&id);
        });
        downloads.borrow_mut().insert(
            m.id.clone(),
            DownloadRowHandles {
                fraction,
                ring,
                button: cancel_btn.clone(),
                subtitle: sub_lbl,
                size_text,
            },
        );
        cancel_btn
    } else if m.is_downloaded {
        let del_btn = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Delete model")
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
        del_btn
    } else {
        let dl_btn = gtk::Button::builder()
            .icon_name("document-save-symbolic")
            .tooltip_text(format!("Download {}", m.name))
            .css_classes(["flat"])
            .build();
        let ctx_dl = ctx.clone();
        let id = m.id.clone();
        let name = m.name.clone();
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

fn accuracy_grade(score: f32, is_custom: bool) -> (&'static str, &'static str) {
    if is_custom || score <= 0.0 {
        return ("—", "untype-grade-c");
    }
    if score >= 0.88 {
        ("A+", "untype-grade-a")
    } else if score >= 0.78 {
        ("A", "untype-grade-a")
    } else if score >= 0.68 {
        ("B+", "untype-grade-b")
    } else if score >= 0.55 {
        ("B", "untype-grade-b")
    } else {
        ("C", "untype-grade-c")
    }
}

fn build_speed_bars(score: f32, is_custom: bool) -> gtk::DrawingArea {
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

    let tip = match level {
        4 => "Very fast",
        3 => "Fast",
        2 => "Moderate speed",
        1 => "Slower (heavier model)",
        _ => "Speed unrated",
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
