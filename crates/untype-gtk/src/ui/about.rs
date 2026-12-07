//! About & System Diagnostics page (WhisPaste + Myna diagnostics style,
//! native libadwaita AboutDialog).

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;
use untype_core::diagnostics::{self, CheckStatus};
use untype_core::paths;

use crate::ui::{make_badge, UiContext, WidePage};

pub struct AboutPage {
    pub widget: gtk::ScrolledWindow,
    refresh_fn: Rc<dyn Fn()>,
}

impl AboutPage {
    pub fn new(ctx: &UiContext) -> Self {
        let page = WidePage::new();

        // ── 1. System Diagnostics ───────────────────────────────────────────
        let diag_group = adw::PreferencesGroup::builder()
            .title("System diagnostics")
            .description("Verify audio capture, speech engine acceleration, overlay host, and text injection.")
            .build();

        let refresh_btn = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text("Re-run checks")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        diag_group.set_header_suffix(Some(&refresh_btn));

        let diag_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        diag_group.add(&diag_list);
        page.add(&diag_group);

        let refresh_fn: Rc<dyn Fn()> = {
            let ctx = ctx.clone();
            let diag_list = diag_list.clone();
            let diag_group = diag_group.clone();
            Rc::new(move || {
                while let Some(c) = diag_list.first_child() {
                    diag_list.remove(&c);
                }
                let report = diagnostics::run_diagnostics(&ctx.core.app);
                diag_group.set_description(Some(&glib::markup_escape_text(&format!(
                    "Session: {}",
                    report.session_summary
                ))));

                for item in report.items {
                    let row = adw::ActionRow::builder()
                        .title(&item.label)
                        .subtitle(&item.detail)
                        .use_markup(false)
                        .build();

                    let (badge_text, badge_css) = match item.status {
                        CheckStatus::Ok => ("Ready", "untype-badge-ok"),
                        CheckStatus::Warning => ("Warning", "untype-badge-warn"),
                        CheckStatus::Error => ("Error", "untype-badge-err"),
                        CheckStatus::Info => ("Info", ""),
                    };
                    row.add_suffix(&make_badge(badge_text, badge_css));

                    // One-click GNOME Shell extension installer when not active
                    if item.id == "overlay" && item.status != CheckStatus::Ok {
                        let install_btn = gtk::Button::builder()
                            .label("Install & Enable")
                            .valign(gtk::Align::Center)
                            .css_classes(["suggested-action"])
                            .build();
                        let ctx_i = ctx.clone();
                        install_btn.connect_clicked(move |_| {
                            match diagnostics::install_and_enable_gnome_extension() {
                                Ok(msg) => ctx_i.toast(&msg),
                                Err(e) => ctx_i.toast(&format!("Install failed: {e}")),
                            }
                        });
                        row.add_suffix(&install_btn);
                    }

                    diag_list.append(&row);
                }
            })
        };

        {
            let r = refresh_fn.clone();
            refresh_btn.connect_clicked(move |_| r());
        }
        refresh_fn();

        // ── 2. Untype Info & Data Folders ───────────────────────────────────
        let info_group = adw::PreferencesGroup::builder()
            .title("Untype")
            .build();

        let about_row = adw::ActionRow::builder()
            .title("About Untype")
            .subtitle(format!("Version {} · AGPL-3.0-or-later", untype_core::version()))
            .activatable(true)
            .build();
        about_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let ctx_ab = ctx.clone();
        about_row.connect_activated(move |_| {
            let dlg = adw::AboutDialog::builder()
                .application_name("Untype")
                .application_icon("dev.untype.Untype")
                .version(untype_core::version())
                .license_type(gtk::License::Agpl30)
                .comments(
                    "Native Linux offline speech-to-text built with Rust, GTK4/libadwaita, \
                     transcribe-cpp, and pure-Rust IBus injection.\n\n\
                     Standing on the shoulders of Handy (cjpais/Handy), Myna (canonical/myna), \
                     and WhisPaste.",
                )
                .build();
            dlg.present(Some(&ctx_ab.window));
        });
        info_group.add(&about_row);

        let logs_row = adw::ActionRow::builder()
            .title("Open logs folder")
            .subtitle(paths::log_dir_path().display().to_string())
            .use_markup(false)
            .activatable(true)
            .build();
        logs_row.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));
        logs_row.connect_activated(|_| {
            let dir = paths::log_dir_path();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        });
        info_group.add(&logs_row);

        let data_row = adw::ActionRow::builder()
            .title("Open data folder")
            .subtitle(paths::data_dir_path().display().to_string())
            .use_markup(false)
            .activatable(true)
            .build();
        data_row.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));
        data_row.connect_activated(|_| {
            let dir = paths::data_dir_path();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        });
        info_group.add(&data_row);

        page.add(&info_group);

        Self {
            widget: page.widget,
            refresh_fn,
        }
    }

    pub fn refresh(&self) {
        (self.refresh_fn)();
    }
}
