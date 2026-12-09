//! Main `AdwNavigationSplitView` window matching Handy's sidebar layout while
//! adhering strictly to GNOME HIG (adaptive breakpoint, ToolbarView, HeaderBar,
//! ToastOverlay, background hide-on-close, Ctrl+Shift+D debug toggle).

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use untype_core::context::CoreEvent;
use untype_core::managers::transcription_jobs::{TranscriptionJob, TranscriptionJobStatus};
use untype_core::tray::TrayIconState;
use untype_core::UntypeCore;

use crate::tray::TrayController;
use crate::ui::about::AboutPage;
use crate::ui::advanced::AdvancedPage;
use crate::ui::debug::DebugPage;
use crate::ui::general::GeneralPage;
use crate::ui::history::HistoryPage;
use crate::ui::models::ModelsPage;
use crate::ui::onboarding::present_onboarding;
use crate::ui::post_processing::PostProcessingPage;
use crate::ui::statistics::StatisticsPage;
use crate::ui::{apply_theme, UiContext};

struct NavItem {
    id: &'static str,
    title: &'static str,
    icon: &'static str,
}

const NAV_ITEMS: &[NavItem] = &[
    NavItem {
        id: "general",
        title: "General",
        icon: "audio-input-microphone-symbolic",
    },
    NavItem {
        id: "models",
        title: "Models",
        icon: "application-x-addon-symbolic",
    },
    NavItem {
        id: "history",
        title: "History",
        icon: "document-open-recent-symbolic",
    },
    NavItem {
        id: "statistics",
        title: "Statistics",
        icon: "view-list-bullet-symbolic",
    },
    NavItem {
        id: "post_processing",
        title: "Post-Processing",
        icon: "document-edit-symbolic",
    },
    NavItem {
        id: "advanced",
        title: "Advanced",
        icon: "preferences-system-symbolic",
    },
    NavItem {
        id: "debug",
        title: "Debug",
        icon: "utilities-terminal-symbolic",
    },
    NavItem {
        id: "about",
        title: "About",
        icon: "help-about-symbolic",
    },
];

pub struct MainWindow {
    pub window: adw::ApplicationWindow,
    ctx: UiContext,
}

impl MainWindow {
    pub fn new(
        app: &adw::Application,
        core: UntypeCore,
        tray: Option<TrayController>,
    ) -> Self {
        apply_theme(core.settings().theme);

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Untype")
            .default_width(980)
            .default_height(660)
            .width_request(360)
            .height_request(420)
            .build();

        let split_view = adw::NavigationSplitView::new();
        split_view.set_min_sidebar_width(210.0);
        split_view.set_max_sidebar_width(260.0);

        // Adaptive GNOME HIG breakpoint: collapse split view on narrow screens
        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            650.0,
            adw::LengthUnit::Sp,
        ));
        bp.add_setter(&split_view, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(bp);

        // ── Sidebar ─────────────────────────────────────────────────────────
        let sidebar_toolbar = adw::ToolbarView::new();
        let sidebar_header = adw::HeaderBar::new();
        sidebar_header.set_title_widget(Some(&adw::WindowTitle::new("Untype", "")));
        sidebar_toolbar.add_top_bar(&sidebar_header);

        let sidebar_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["navigation-sidebar"])
            .vexpand(true)
            .build();

        let sidebar_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&sidebar_list)
            .build();
        sidebar_toolbar.set_content(Some(&sidebar_scroll));

        // Sidebar footer: active model status + quick Dictate toggle
        let footer_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        footer_box.add_css_class("untype-sidebar-footer");
        let footer_model_lbl = gtk::Label::builder()
            .halign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label"])
            .build();
        let dictate_btn = gtk::Button::builder()
            .label("Dictate")
            .css_classes(["suggested-action", "pill"])
            .build();
        {
            let c = core.clone();
            dictate_btn.connect_clicked(move |_| c.toggle_dictation(false));
        }
        footer_box.append(&footer_model_lbl);
        footer_box.append(&dictate_btn);
        sidebar_toolbar.add_bottom_bar(&footer_box);

        let sidebar_page = adw::NavigationPage::builder()
            .title("Untype")
            .child(&sidebar_toolbar)
            .build();

        // ── Content Pane ────────────────────────────────────────────────────
        let content_toolbar = adw::ToolbarView::new();
        let content_header = adw::HeaderBar::new();
        let content_title = adw::WindowTitle::new("General", "");
        content_header.set_title_widget(Some(&content_title));
        content_toolbar.add_top_bar(&content_header);

        let toast_overlay = adw::ToastOverlay::new();
        let page_stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(120)
            .build();
        toast_overlay.set_child(Some(&page_stack));
        content_toolbar.set_content(Some(&toast_overlay));

        let content_page = adw::NavigationPage::builder()
            .title("General")
            .child(&content_toolbar)
            .build();

        split_view.set_sidebar(Some(&sidebar_page));
        split_view.set_content(Some(&content_page));
        window.set_content(Some(&split_view));

        // Track sidebar rows by page ID for dynamic visibility (Post-Processing, Debug)
        let nav_rows: Rc<RefCell<Vec<(&'static str, gtk::ListBoxRow)>>> =
            Rc::new(RefCell::new(Vec::new()));
        for item in NAV_ITEMS {
            let row = gtk::ListBoxRow::new();
            let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            hbox.set_margin_top(6);
            hbox.set_margin_bottom(6);
            hbox.set_margin_start(6);
            hbox.set_margin_end(6);
            hbox.append(&gtk::Image::from_icon_name(item.icon));
            hbox.append(&gtk::Label::new(Some(item.title)));
            row.set_child(Some(&hbox));
            sidebar_list.append(&row);
            nav_rows.borrow_mut().push((item.id, row));
        }

        let navigate: Rc<dyn Fn(&str)> = {
            let page_stack = page_stack.clone();
            let content_title = content_title.clone();
            let content_page = content_page.clone();
            let split_view = split_view.clone();
            let sidebar_list = sidebar_list.clone();
            let nav_rows = nav_rows.clone();
            Rc::new(move |id: &str| {
                page_stack.set_visible_child_name(id);
                if let Some(item) = NAV_ITEMS.iter().find(|n| n.id == id) {
                    content_title.set_title(item.title);
                    content_page.set_title(item.title);
                }
                if let Some((_, row)) = nav_rows.borrow().iter().find(|(k, _)| *k == id) {
                    sidebar_list.select_row(Some(row));
                }
                split_view.set_show_content(true);
            })
        };

        let refresh_sidebar: Rc<dyn Fn()> = {
            let core = core.clone();
            let nav_rows = nav_rows.clone();
            let footer_model_lbl = footer_model_lbl.clone();
            Rc::new(move || {
                let cfg = core.settings();
                let show_pp = cfg.experimental_enabled && cfg.post_process_enabled;
                let show_debug = cfg.debug_mode;
                for (id, row) in nav_rows.borrow().iter() {
                    match *id {
                        "post_processing" => row.set_visible(show_pp),
                        "debug" => row.set_visible(show_debug),
                        _ => row.set_visible(true),
                    }
                }
                let model_label = if cfg.selected_model.is_empty() {
                    "No model selected".to_string()
                } else if let Some(info) = core.model_manager.get_model_info(&cfg.selected_model) {
                    info.name
                } else {
                    cfg.selected_model
                };
                footer_model_lbl.set_text(&model_label);
            })
        };

        let ctx = UiContext {
            core: core.clone(),
            toast_overlay: toast_overlay.clone(),
            window: window.clone(),
            navigate: navigate.clone(),
            refresh_sidebar: refresh_sidebar.clone(),
        };

        // ── Instantiate Pages ───────────────────────────────────────────────
        let general_page = Rc::new(GeneralPage::new(&ctx));
        let models_page = Rc::new(ModelsPage::new(&ctx));
        let history_page = Rc::new(HistoryPage::new(&ctx));
        let stats_page = Rc::new(StatisticsPage::new(&ctx));
        let post_process_page = Rc::new(PostProcessingPage::new(&ctx));
        let advanced_page = Rc::new(AdvancedPage::new(&ctx));
        let about_page = Rc::new(AboutPage::new(&ctx));

        let ctx_ob = ctx.clone();
        let debug_page = Rc::new(DebugPage::new(
            &ctx,
            Rc::new(move || present_onboarding(&ctx_ob)),
        ));

        page_stack.add_named(&general_page.widget, Some("general"));
        page_stack.add_named(&models_page.widget, Some("models"));
        page_stack.add_named(&history_page.widget, Some("history"));
        page_stack.add_named(&stats_page.widget, Some("statistics"));
        page_stack.add_named(&post_process_page.widget, Some("post_processing"));
        page_stack.add_named(&advanced_page.widget, Some("advanced"));
        page_stack.add_named(&debug_page.widget, Some("debug"));
        page_stack.add_named(&about_page.widget, Some("about"));

        refresh_sidebar();
        navigate("general");

        // Sidebar selection changes content page
        {
            let nav_rows = nav_rows.clone();
            let page_stack = page_stack.clone();
            let content_title = content_title.clone();
            let content_page = content_page.clone();
            let split_view = split_view.clone();
            let stats_c = stats_page.clone();
            let about_c = about_page.clone();
            sidebar_list.connect_row_selected(move |_, row_opt| {
                let Some(row) = row_opt else {
                    return;
                };
                let rows = nav_rows.borrow();
                if let Some((id, _)) = rows.iter().find(|(_, r)| r == row) {
                    page_stack.set_visible_child_name(id);
                    if let Some(item) = NAV_ITEMS.iter().find(|n| n.id == *id) {
                        content_title.set_title(item.title);
                        content_page.set_title(item.title);
                    }
                    if *id == "statistics" {
                        stats_c.refresh();
                    } else if *id == "about" {
                        about_c.refresh();
                    }
                    split_view.set_show_content(true);
                }
            });
        }

        // Keyboard shortcuts: Ctrl+Shift+D toggles Debug panel; Ctrl+Q quits
        let key_ctrl = gtk::EventControllerKey::new();
        {
            let ctx_k = ctx.clone();
            let app_c = app.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
                let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
                if ctrl && shift && matches!(key, gdk::Key::D | gdk::Key::d) {
                    let updated = ctx_k.core.update_settings(|s| s.debug_mode = !s.debug_mode);
                    (ctx_k.refresh_sidebar)();
                    if updated.debug_mode {
                        ctx_k.navigate_to("debug");
                        ctx_k.toast("Debug panel enabled");
                    } else {
                        ctx_k.navigate_to("general");
                        ctx_k.toast("Debug panel hidden");
                    }
                    return glib::Propagation::Stop;
                }
                if ctrl && matches!(key, gdk::Key::Q | gdk::Key::q) {
                    app_c.quit();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        window.add_controller(key_ctrl);

        // Closing the window hides Untype to background so shortcuts keep working
        window.connect_close_request(|w| {
            w.set_visible(false);
            glib::Propagation::Stop
        });

        // ── Bridge CoreEvents from Tokio broadcast onto GTK Main Loop ───────
        let mut core_rx = core.app.subscribe();
        let (tx, ui_rx) = async_channel::bounded::<CoreEvent>(256);
        untype_core::context::async_runtime::spawn(async move {
            loop {
                match core_rx.recv().await {
                    Ok(ev) => {
                        if tx.send(ev).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        {
            let win_ev = window.clone();
            let general_ev = general_page.clone();
            let models_ev = models_page.clone();
            let history_ev = history_page.clone();
            let stats_ev = stats_page.clone();
            let refresh_sb = refresh_sidebar.clone();
            let dictate_btn_ev = dictate_btn.clone();
            let tray_ev = tray.clone();

            glib::spawn_future_local(async move {
                while let Ok(ev) = ui_rx.recv().await {
                    match ev.name.as_str() {
                        "show-main-window" => {
                            win_ev.set_visible(true);
                            win_ev.present();
                        }
                        "model-download-progress" => {
                            if let (Some(id), Some(pct)) = (
                                ev.payload.get("model_id").and_then(|v| v.as_str()),
                                ev.payload.get("percentage").and_then(|v| v.as_f64()),
                            ) {
                                models_ev.update_download_progress(id, pct);
                            }
                        }
                        "model-download-started" => {
                            models_ev.refresh();
                        }
                        "model-download-complete" | "model-download-cancelled" => {
                            if let Some(id) = ev.payload.as_str() {
                                models_ev.clear_download_progress(id);
                            }
                            models_ev.refresh();
                            general_ev.refresh();
                            refresh_sb();
                        }
                        "model-state-changed"
                        | "models-changed"
                        | "models-updated"
                        | "model-deleted"
                        | "settings-changed" => {
                            models_ev.refresh();
                            general_ev.refresh();
                            refresh_sb();
                        }
                        "history-updated" | "history-tags-updated" => {
                            history_ev.refresh();
                            stats_ev.refresh();
                        }
                        "transcription-job" => {
                            if let Ok(job) = serde_json::from_value::<TranscriptionJob>(ev.payload) {
                                let finished = matches!(
                                    job.status,
                                    TranscriptionJobStatus::Finished
                                        | TranscriptionJobStatus::Failed { .. }
                                );
                                history_ev.update_job(job);
                                if finished {
                                    stats_ev.refresh();
                                }
                            } else {
                                history_ev.refresh();
                            }
                        }
                        "stats-updated" => {
                            stats_ev.refresh();
                        }
                        "tray-state-changed" => {
                            if let Ok(state) = serde_json::from_value::<TrayIconState>(ev.payload) {
                                if let Some(ref t) = tray_ev {
                                    t.set_state(state);
                                }
                                dictate_btn_ev.set_label(match state {
                                    TrayIconState::Idle => "Dictate",
                                    TrayIconState::Recording => "Stop Recording",
                                    TrayIconState::Transcribing => "Transcribing…",
                                });
                            }
                        }
                        _ => {}
                    }
                }
            });
        }

        Self { window, ctx }
    }

    pub fn maybe_open_onboarding(&self) {
        let cfg = self.ctx.core.settings();
        if !cfg.onboarding_completed && cfg.selected_model.is_empty() {
            present_onboarding(&self.ctx);
        }
    }
}
