//! OS preferred languages for onboarding suggestions.

use log::info;
use once_cell::sync::Lazy;

const MAX_GUESSED: usize = 3;

static READ: Lazy<Vec<String>> = Lazy::new(|| sys_locale::get_locales().collect());

pub fn system_languages() -> &'static [String] {
    &READ
}

pub fn log_system_languages() {
    info!("System languages: {:?}", *READ);
}

pub fn suggested_languages<'a>(tags: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut languages: Vec<String> = Vec::new();
    for language in tags.into_iter().map(crate::catalog::language_identity) {
        if languages.len() == MAX_GUESSED {
            break;
        }
        if crate::catalog::offers_language(&language) && !languages.contains(&language) {
            languages.push(language);
        }
    }
    if !languages.iter().any(|l| l == "en") {
        languages.push("en".to_string());
    }
    languages
}
