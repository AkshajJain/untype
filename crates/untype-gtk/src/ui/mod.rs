pub mod about;
pub mod advanced;
pub mod debug;
pub mod general;
pub mod history;
pub mod models;
pub mod onboarding;
pub mod post_processing;
pub mod statistics;
pub mod window;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use untype_core::settings::Theme;
use untype_core::UntypeCore;

/// Shared context passed to every libadwaita page builder.
#[derive(Clone)]
pub struct UiContext {
    pub core: UntypeCore,
    pub toast_overlay: adw::ToastOverlay,
    pub window: adw::ApplicationWindow,
    pub navigate: std::rc::Rc<dyn Fn(&str)>,
    pub refresh_sidebar: std::rc::Rc<dyn Fn()>,
}

impl UiContext {
    pub fn toast(&self, message: &str) {
        let toast = adw::Toast::new(message);
        toast.set_timeout(3);
        self.toast_overlay.add_toast(toast);
    }

    pub fn navigate_to(&self, page: &str) {
        (self.navigate)(page);
    }
}

pub fn apply_theme(theme: Theme) {
    let style = adw::StyleManager::default();
    match theme {
        Theme::System => style.set_color_scheme(adw::ColorScheme::Default),
        Theme::Light => style.set_color_scheme(adw::ColorScheme::ForceLight),
        Theme::Dark => style.set_color_scheme(adw::ColorScheme::ForceDark),
    }
}

pub fn make_badge(text: &str, css_class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("untype-badge");
    if !css_class.is_empty() {
        label.add_css_class(css_class);
    }
    label.set_valign(gtk::Align::Center);
    label
}

pub fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = MB * 1024.0;
    if bytes as f64 >= GB {
        format!("{:.2} GB", bytes as f64 / GB)
    } else {
        format!("{:.0} MB", bytes as f64 / MB)
    }
}
