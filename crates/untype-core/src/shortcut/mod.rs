//! Minimal shortcut helpers: CLI toggle command formatting (for binding in
//! GNOME Settings / KDE / Hyprland / Sway) and Myna's held-key repeat filter
//! so holding a desktop custom shortcut never double-toggles dictation.

use crate::context::AppHandle;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const REPEAT_QUIET: Duration = Duration::from_millis(800);
const REPEAT_FOLLOW: Duration = Duration::from_millis(200);

/// Rhythm-based repeat filter (adapted from Myna's `ControlTrigger`) so held
/// custom shortcuts never double-toggle.
#[derive(Default)]
pub struct RepeatFilter {
    state: Mutex<RepeatState>,
}

#[derive(Default)]
struct RepeatState {
    last_poke: Option<Instant>,
    streaming: bool,
}

impl RepeatFilter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` for a genuine toggle press, `false` for held-key auto-repeat.
    pub fn accept(&self, now: Instant) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let gap = st.last_poke.map(|prev| now.duration_since(prev));
        st.last_poke = Some(now);

        match gap {
            None => {
                st.streaming = false;
                true
            }
            Some(g) if st.streaming && g <= REPEAT_FOLLOW => false,
            Some(g) if g <= REPEAT_FOLLOW => {
                st.streaming = true;
                false
            }
            Some(g) if g <= REPEAT_QUIET => {
                st.streaming = false;
                true
            }
            Some(_) => {
                st.streaming = false;
                true
            }
        }
    }
}

/// Command string users bind in their desktop keyboard settings.
pub fn toggle_command_string(post_process: bool) -> String {
    let flag = if post_process {
        "--toggle-post-process"
    } else {
        "--toggle-transcription"
    };
    if which("untype") {
        format!("untype {flag}")
    } else if let Ok(exe) = std::env::current_exe() {
        format!("{} {flag}", exe.display())
    } else {
        format!("untype {flag}")
    }
}

fn which(cmd: &str) -> bool {
    Command::new("which")
        .arg(cmd)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

// Compatibility no-ops for Handy's `actions.rs` / `utils.rs` (Toggle-only mode).
pub fn register_cancel_shortcut(_app: &AppHandle) {}
pub fn unregister_cancel_shortcut(_app: &AppHandle) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_filter_drops_fast_repeats_and_accepts_separate_presses() {
        let f = RepeatFilter::new();
        let t0 = Instant::now();
        assert!(f.accept(t0));
        assert!(!f.accept(t0 + Duration::from_millis(30)));
        assert!(!f.accept(t0 + Duration::from_millis(60)));
        assert!(!f.accept(t0 + Duration::from_millis(90)));
        assert!(f.accept(t0 + Duration::from_millis(1200)));
    }
}
