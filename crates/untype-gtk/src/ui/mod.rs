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
use libadwaita::prelude::*;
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

/// Shared horizontal max width across every view (matches History's width).
pub const CONTENT_MAX_WIDTH: i32 = 760;

/// Scrollable content page matching History's 760px width and 16px side margins
/// while hosting native `adw::PreferencesGroup` widgets.
pub struct WidePage {
    pub widget: gtk::ScrolledWindow,
    content: gtk::Box,
}

impl WidePage {
    pub fn new() -> Self {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 20);
        let clamp = adw::Clamp::builder()
            .maximum_size(CONTENT_MAX_WIDTH)
            .tightening_threshold(560)
            .margin_top(16)
            .margin_bottom(24)
            .margin_start(16)
            .margin_end(16)
            .child(&content)
            .build();
        let widget = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();
        Self { widget, content }
    }

    pub fn add(&self, child: &impl IsA<gtk::Widget>) {
        self.content.append(child);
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

/// Build a standard `adw::ComboRow` (native right-aligned value on the closed
/// row) whose dropdown popover expands to show full item text without `...`
/// truncation and renders libadwaita's native checkmark on the active choice.
pub fn make_combo_row(title: &str, subtitle: Option<&str>, items: &[&str]) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .title(title)
        .use_markup(false)
        .model(&gtk::StringList::new(items))
        .build();
    if let Some(sub) = subtitle {
        row.set_subtitle(sub);
    }

    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, obj| {
        if let Some(item) = obj.downcast_ref::<gtk::ListItem>() {
            let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let lbl = gtk::Label::builder()
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::None)
                .build();
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            hbox.append(&lbl);
            hbox.append(&check);
            item.set_child(Some(&hbox));
        }
    });

    let handlers: std::rc::Rc<
        std::cell::RefCell<std::collections::HashMap<usize, gtk::glib::SignalHandlerId>>,
    > = std::rc::Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));

    {
        let row_weak = row.downgrade();
        let handlers_bind = handlers.clone();
        factory.connect_bind(move |_, obj| {
            let Some(item) = obj.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(hbox) = item.child().and_downcast::<gtk::Box>() else {
                return;
            };
            let Some(lbl) = hbox.first_child().and_downcast::<gtk::Label>() else {
                return;
            };
            let Some(check) = lbl.next_sibling().and_downcast::<gtk::Image>() else {
                return;
            };
            if let Some(str_obj) = item.item().and_downcast::<gtk::StringObject>() {
                lbl.set_text(&str_obj.string());
            }

            let pos = item.position();
            if let Some(r) = row_weak.upgrade() {
                check.set_opacity(if r.selected() == pos { 1.0 } else { 0.0 });
                let check_c = check.clone();
                let sig = r.connect_selected_notify(move |combo| {
                    check_c.set_opacity(if combo.selected() == pos { 1.0 } else { 0.0 });
                });
                let key = item.as_ptr() as usize;
                if let Some(prev) = handlers_bind.borrow_mut().insert(key, sig) {
                    r.disconnect(prev);
                }
            }
        });
    }

    {
        let row_weak = row.downgrade();
        let handlers_unbind = handlers;
        factory.connect_unbind(move |_, obj| {
            if let Some(item) = obj.downcast_ref::<gtk::ListItem>() {
                let key = item.as_ptr() as usize;
                if let Some(sig) = handlers_unbind.borrow_mut().remove(&key) {
                    if let Some(r) = row_weak.upgrade() {
                        r.disconnect(sig);
                    }
                }
            }
        });
    }

    row.set_list_factory(Some(&factory));
    row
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
