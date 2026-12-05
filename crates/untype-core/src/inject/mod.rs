//! Text injection layer combining Myna's pure-Rust IBus engine (`ibus.rs`) and
//! Handy's Linux clipboard/keystroke fallback (`clipboard.rs`).
//!
//! `TextTarget` preserves `set_preedit()` / `clear_preedit()` from `text_input.rs`
//! so optional inline live preedit can be enabled later with zero rework.

pub mod clipboard;
pub mod ibus;
pub mod lazy;
#[cfg(test)]
pub mod mock;
pub mod text_input;

pub use text_input::{
    Activation, FocusEvent, InjectError, Injector, Support, Target, TextInputCapabilities,
};

use std::sync::Arc;
use tokio::sync::Mutex;

use crate::context::async_runtime;

/// Holds a lazily-connected `IbusInjector` shared across dictations.
#[derive(Clone)]
pub struct IbusInjectorState {
    inner: Arc<Mutex<lazy::LazyInjector>>,
}

impl Default for IbusInjectorState {
    fn default() -> Self {
        Self::new()
    }
}

impl IbusInjectorState {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(lazy::LazyInjector::new(lazy::IbusConnect))),
        }
    }

    /// Acquire the focused IBus field, commit `text`, and release cleanly.
    ///
    /// When `auto_leading_space` is enabled, prepends a compatibility space if
    /// IBus surrounding text reports a preceding word character without whitespace.
    pub fn commit_text_blocking(
        &self,
        text: &str,
        auto_leading_space: bool,
    ) -> Result<(), InjectError> {
        let inner = self.inner.clone();
        let owned = text.to_string();
        async_runtime::block_on(async move {
            let mut injector = inner.lock().await;
            let mut target = injector.acquire().await?;
            let commit_text = if auto_leading_space {
                match target.char_before_cursor() {
                    Some(prev) if needs_leading_space(prev, &owned) => format!(" {owned}"),
                    _ => owned,
                }
            } else {
                owned
            };
            let res = target.commit(&commit_text).await;
            let rel = target.release().await;
            res?;
            rel?;
            Ok(())
        })
    }
}

fn needs_leading_space(prev: char, next: &str) -> bool {
    let Some(first) = next.chars().next() else {
        return false;
    };
    if prev.is_whitespace() || prev.is_control() || first.is_whitespace() {
        return false;
    }
    // Rich-text / contenteditable fields (Chromium, Electron, GTK) often place
    // object-replacement or zero-width chars at new-line/block boundaries.
    if matches!(
        prev,
        '(' | '[' | '{' | '"' | '\'' | '/' | '-' | '\n' | '\r' | '\u{200B}' | '\u{200C}'
            | '\u{200D}' | '\u{FEFF}' | '\u{FFFC}'
    ) {
        return false;
    }
    if matches!(first, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}') {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_space_skips_whitespace_control_and_block_markers() {
        assert!(needs_leading_space('.', "Hello"));
        assert!(needs_leading_space('a', "world"));
        assert!(!needs_leading_space(' ', "Hello"));
        assert!(!needs_leading_space('\n', "Hello"));
        assert!(!needs_leading_space('\u{FFFC}', "Hello"));
        assert!(!needs_leading_space('\u{200B}', "Hello"));
        assert!(!needs_leading_space('a', ".next"));
    }
}

/// Lightweight log macro matching Myna's `myna_core::dbg_log!` so `ibus.rs`
/// and `lazy.rs` stay nearly verbatim.
#[macro_export]
macro_rules! myna_dbg_log {
    ($cat:expr, $($arg:tt)*) => {
        log::debug!(target: concat!("untype::", $cat), $($arg)*)
    };
}
