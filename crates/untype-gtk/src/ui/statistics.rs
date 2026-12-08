//! Statistics page — Local dictation KPIs, 52-week Cairo activity heatmap,
//! model usage breakdown, and duration distribution (WhisPaste-inspired).

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use untype_core::managers::analytics::{AnalyticsData, AnalyticsPeriod};
use untype_core::settings::TYPING_SPEED_WPM_RANGE;

use crate::ui::{UiContext, WidePage};

pub struct StatisticsPage {
    pub widget: gtk::ScrolledWindow,
    refresh_fn: Rc<dyn Fn()>,
}

impl StatisticsPage {
    pub fn new(ctx: &UiContext) -> Self {
        let page = WidePage::new();

        let period = Rc::new(Cell::new(AnalyticsPeriod::AllTime));
        let heatmap_data: Rc<RefCell<Vec<i64>>> = Rc::new(RefCell::new(vec![0; 364]));

        // ── 1. Overview & Period Switcher ───────────────────────────────────
        let kpi_group = adw::PreferencesGroup::builder()
            .title("Overview")
            .description("All dictation metrics are stored locally on your machine.")
            .build();

        let period_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        period_box.add_css_class("linked");
        period_box.set_valign(gtk::Align::Center);

        let periods = [
            (AnalyticsPeriod::Last7d, "7d"),
            (AnalyticsPeriod::Last30d, "30d"),
            (AnalyticsPeriod::Last90d, "90d"),
            (AnalyticsPeriod::AllTime, "All"),
        ];
        let mut first_btn: Option<gtk::ToggleButton> = None;
        let mut period_buttons = Vec::new();
        for (p, label) in periods {
            let btn = gtk::ToggleButton::with_label(label);
            if let Some(ref first) = first_btn {
                btn.set_group(Some(first));
            } else {
                first_btn = Some(btn.clone());
            }
            if p == AnalyticsPeriod::AllTime {
                btn.set_active(true);
            }
            period_box.append(&btn);
            period_buttons.push((btn, p));
        }
        kpi_group.set_header_suffix(Some(&period_box));

        let kpi_grid = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .max_children_per_line(3)
            .min_children_per_line(2)
            .row_spacing(10)
            .column_spacing(10)
            .build();

        let (card_words, val_words) = make_kpi_card("Words dictated", "0");
        let (card_count, val_count) = make_kpi_card("Dictations", "0");
        let (card_saved, val_saved) = make_kpi_card("Est. time saved", "0 min");
        let card_saved_ref = card_saved.clone();
        let (card_wpm, val_wpm) = make_kpi_card("Average speed", "—");
        let (card_latency, val_latency) = make_kpi_card("Avg. latency", "—");
        let (card_streak, val_streak) = make_kpi_card("Active streak", "0 days");

        for card in [
            card_words,
            card_count,
            card_saved,
            card_wpm,
            card_latency,
            card_streak,
        ] {
            kpi_grid.insert(&card, -1);
        }
        kpi_group.add(&kpi_grid);
        page.add(&kpi_group);

        // ── 2. 52-Week Activity Heatmap (Cairo) ─────────────────────────────
        let heat_group = adw::PreferencesGroup::builder()
            .title("Activity (last 52 weeks)")
            .build();
        let heat_card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        heat_card.add_css_class("card");
        heat_card.set_margin_top(4);
        heat_card.set_margin_bottom(4);

        let heat_area = gtk::DrawingArea::builder()
            .content_height(106)
            .hexpand(true)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();

        let hm_draw = heatmap_data.clone();
        heat_area.set_draw_func(move |_area, cr, width, height| {
            let days = hm_draw.borrow();
            let cols = 52usize;
            let rows = 7usize;
            let gap = 3.0_f64;
            let cell_w = ((width as f64 - gap * (cols as f64 - 1.0)) / cols as f64).clamp(4.0, 14.0);
            let cell_h = ((height as f64 - gap * (rows as f64 - 1.0)) / rows as f64).clamp(4.0, 14.0);
            let cell = cell_w.min(cell_h);
            let total_w = cols as f64 * cell + (cols - 1) as f64 * gap;
            let total_h = rows as f64 * cell + (rows - 1) as f64 * gap;
            let x0 = ((width as f64 - total_w) / 2.0).max(0.0);
            let y0 = ((height as f64 - total_h) / 2.0).max(0.0);

            let style = adw::StyleManager::default();
            let accent = style.accent_color_rgba();
            let is_dark = style.is_dark();
            let max_val = days.iter().copied().max().unwrap_or(1).max(1) as f64;

            for col in 0..cols {
                for row in 0..rows {
                    let idx = col * rows + row;
                    let count = days.get(idx).copied().unwrap_or(0);
                    let x = x0 + col as f64 * (cell + gap);
                    let y = y0 + row as f64 * (cell + gap);

                    if count <= 0 {
                        if is_dark {
                            cr.set_source_rgba(1.0, 1.0, 1.0, 0.08);
                        } else {
                            cr.set_source_rgba(0.0, 0.0, 0.0, 0.08);
                        }
                    } else {
                        let ratio = (count as f64 / max_val).sqrt();
                        let alpha = (0.28 + 0.72 * ratio).clamp(0.28, 1.0);
                        cr.set_source_rgba(
                            accent.red() as f64,
                            accent.green() as f64,
                            accent.blue() as f64,
                            alpha,
                        );
                    }
                    rounded_rect(cr, x, y, cell, cell, 2.5);
                    let _ = cr.fill();
                }
            }
        });

        heat_card.append(&heat_area);
        heat_group.add(&heat_card);
        page.add(&heat_group);

        // ── 3. Model Usage & Duration Distribution ──────────────────────────
        let models_group = adw::PreferencesGroup::builder()
            .title("Model usage")
            .build();
        let models_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        models_group.add(&models_list);
        page.add(&models_group);

        let dur_group = adw::PreferencesGroup::builder()
            .title("Recording duration distribution")
            .build();
        let dur_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        dur_group.add(&dur_list);
        page.add(&dur_group);

        // ── 4. Settings & Reset ─────────────────────────────────────────────
        let settings_group = adw::PreferencesGroup::builder()
            .title("Settings")
            .build();

        let (min_wpm, max_wpm) = TYPING_SPEED_WPM_RANGE.into_inner();
        let current_wpm = ctx.core.settings().clamped_typing_speed_wpm();
        let wpm_adj = gtk::Adjustment::new(
            current_wpm as f64,
            min_wpm as f64,
            max_wpm as f64,
            5.0,
            20.0,
            0.0,
        );
        let typing_speed_row = adw::SpinRow::builder()
            .title("Manual typing speed (WPM)")
            .subtitle("Baseline used to estimate time saved")
            .adjustment(&wpm_adj)
            .build();
        settings_group.add(&typing_speed_row);

        let reset_row = adw::ActionRow::builder()
            .title("Reset statistics")
            .subtitle("Clear daily rollup counters without deleting transcription history")
            .build();
        let reset_btn = gtk::Button::builder()
            .label("Reset")
            .valign(gtk::Align::Center)
            .css_classes(["destructive-action"])
            .build();
        reset_row.add_suffix(&reset_btn);
        settings_group.add(&reset_row);
        page.add(&settings_group);

        // Refresh closure
        let refresh_fn: Rc<dyn Fn()> = {
            let ctx = ctx.clone();
            let period = period.clone();
            let heatmap_data = heatmap_data.clone();
            let heat_area = heat_area.clone();
            let val_words = val_words.clone();
            let val_count = val_count.clone();
            let val_saved = val_saved.clone();
            let card_saved = card_saved_ref.clone();
            let val_wpm = val_wpm.clone();
            let val_latency = val_latency.clone();
            let val_streak = val_streak.clone();
            let models_list = models_list.clone();
            let dur_list = dur_list.clone();

            Rc::new(move || {
                let data: AnalyticsData = ctx
                    .core
                    .history_manager
                    .get_analytics(period.get())
                    .unwrap_or_default();

                let baseline_wpm = ctx.core.settings().clamped_typing_speed_wpm();
                val_words.set_text(&format_number(data.total_words));
                val_count.set_text(&format_number(data.total_recordings));
                val_saved.set_text(&format!("{} min", data.time_saved_minutes));
                card_saved.set_tooltip_text(Some(&format!(
                    "Compared against a {baseline_wpm} WPM manual typing speed"
                )));
                val_wpm.set_text(
                    &data
                        .words_per_minute
                        .map(|w| format!("{w:.0} WPM"))
                        .unwrap_or_else(|| "—".to_string()),
                );
                val_latency.set_text(
                    &data
                        .average_stop_to_text_ms
                        .map(|ms| {
                            if ms >= 1000.0 {
                                format!("{:.1} s", ms / 1000.0)
                            } else {
                                format!("{ms:.0} ms")
                            }
                        })
                        .unwrap_or_else(|| "—".to_string()),
                );
                val_streak.set_text(&if data.streak_days == 1 {
                    "1 day".to_string()
                } else {
                    format!("{} days", data.streak_days)
                });

                *heatmap_data.borrow_mut() = data.daily_activity;
                heat_area.queue_draw();

                // Model usage rows
                while let Some(c) = models_list.first_child() {
                    models_list.remove(&c);
                }
                if data.model_usage.is_empty() {
                    models_list.append(
                        &adw::ActionRow::builder()
                            .title("No usage recorded in this period")
                            .build(),
                    );
                } else {
                    for mu in &data.model_usage {
                        let row = adw::ActionRow::builder()
                            .title(&mu.model)
                            .subtitle(format!("{} dictations · {} words", mu.count, mu.words))
                            .use_markup(false)
                            .build();
                        let bar = gtk::LevelBar::for_interval(0.0, 1.0);
                        bar.set_value(mu.fraction.clamp(0.0, 1.0));
                        bar.set_width_request(110);
                        bar.set_valign(gtk::Align::Center);
                        row.add_suffix(&bar);
                        models_list.append(&row);
                    }
                }

                // Duration bucket rows
                while let Some(c) = dur_list.first_child() {
                    dur_list.remove(&c);
                }
                let bucket_labels = ["Under 15s", "15–30s", "30–60s", "1–3 min", "Over 3 min"];
                let max_bucket = data.duration_buckets.iter().copied().max().unwrap_or(1).max(1);
                for (label, count) in bucket_labels.iter().zip(data.duration_buckets.iter()) {
                    let row = adw::ActionRow::builder()
                        .title(*label)
                        .subtitle(format!("{count} recordings"))
                        .build();
                    let bar = gtk::LevelBar::for_interval(0.0, max_bucket as f64);
                    bar.set_value(*count as f64);
                    bar.set_width_request(110);
                    bar.set_valign(gtk::Align::Center);
                    row.add_suffix(&bar);
                    dur_list.append(&row);
                }
            })
        };

        for (btn, p) in period_buttons {
            let period = period.clone();
            let rf = refresh_fn.clone();
            btn.connect_toggled(move |b| {
                if b.is_active() {
                    period.set(p);
                    rf();
                }
            });
        }

        {
            let ctx_w = ctx.clone();
            let rf = refresh_fn.clone();
            typing_speed_row.connect_value_notify(move |r| {
                let wpm = r.value().round().clamp(min_wpm as f64, max_wpm as f64) as u32;
                if ctx_w.core.settings().typing_speed_wpm != wpm {
                    ctx_w.core.update_settings(|cfg| cfg.typing_speed_wpm = wpm);
                }
                rf();
            });
        }

        {
            let ctx_r = ctx.clone();
            let rf = refresh_fn.clone();
            reset_btn.connect_clicked(move |_| {
                let dlg = adw::AlertDialog::new(
                    Some("Reset Statistics?"),
                    Some("This clears local dictation counters and the activity heatmap. Your transcription history is not affected."),
                );
                dlg.add_response("cancel", "Cancel");
                dlg.add_response("reset", "Reset");
                dlg.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
                let ctx_c = ctx_r.clone();
                let rf_c = rf.clone();
                dlg.connect_response(None, move |_, resp| {
                    if resp == "reset" {
                        match ctx_c.core.history_manager.reset_analytics() {
                            Ok(()) => {
                                rf_c();
                                ctx_c.toast("Statistics reset");
                            }
                            Err(e) => ctx_c.toast(&format!("Reset failed: {e}")),
                        }
                    }
                });
                dlg.present(Some(&ctx_r.window));
            });
        }

        refresh_fn();

        Self {
            widget: page.widget,
            refresh_fn,
        }
    }

    pub fn refresh(&self) {
        (self.refresh_fn)();
    }
}

fn make_kpi_card(title: &str, value: &str) -> (gtk::Box, gtk::Label) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("card");
    card.add_css_class("untype-kpi-card");

    let val_lbl = gtk::Label::builder()
        .label(value)
        .halign(gtk::Align::Start)
        .css_classes(["title-2"])
        .build();
    let title_lbl = gtk::Label::builder()
        .label(title)
        .halign(gtk::Align::Start)
        .css_classes(["caption", "dim-label"])
        .build();

    card.append(&val_lbl);
    card.append(&title_lbl);
    (card, val_lbl)
}

fn format_number(n: i64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 && ch != '-' {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn rounded_rect(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi / 2.0);
    cr.arc(x + r, y + h - r, r, pi / 2.0, pi);
    cr.arc(x + r, y + r, r, pi, 1.5 * pi);
    cr.close_path();
}
