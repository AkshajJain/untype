//! Toggle-only shortcut integration: GNOME `media-keys` custom keybindings
//! (via `gsettings`, keeping `untype-core` GLib-free) + Myna's key-repeat
//! rhythm filter so holding a GNOME custom shortcut never double-toggles.

use crate::context::AppHandle;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MEDIA_KEYS_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const CUSTOM_KB_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";
const TOGGLE_PATH: &str =
    "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/untype-toggle/";
const POST_PROCESS_PATH: &str =
    "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/untype-post-process/";

/// GNOME repeats held custom shortcuts after ~500 ms every ~30 ms.
/// A poke within `REPEAT_QUIET` of the previous poke that is followed closely
/// (within `REPEAT_FOLLOW`) is part of a repeat stream and ignored.
const REPEAT_QUIET: Duration = Duration::from_millis(800);
const REPEAT_FOLLOW: Duration = Duration::from_millis(200);

/// Rhythm-based repeat filter (adapted from Myna's `ControlTrigger`).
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

    /// Returns `true` if this poke is a genuine toggle press, `false` if it
    /// looks like a GNOME held-key auto-repeat.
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
                // Could be the first repeat after GNOME's 500 ms repeat delay
                // or a fast deliberate stop. Treat gaps around 400–650 ms cautiously
                // by allowing the press unless we're already streaming; subsequent
                // 30 ms repeats are immediately suppressed above.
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

pub fn toggle_command_string(post_process: bool) -> String {
    let method = if post_process {
        "TogglePostProcess"
    } else {
        "Toggle"
    };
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
        format!(
            "gdbus call --session --dest dev.untype.Dictation --object-path /dev/untype/Dictation --method dev.untype.Dictation.{method}"
        )
    }
}

fn which(cmd: &str) -> bool {
    Command::new("which")
        .arg(cmd)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn gsettings_get(schema_with_path: &str, key: &str) -> Option<String> {
    let out = Command::new("gsettings")
        .args(["get", schema_with_path, key])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn gsettings_set(schema_with_path: &str, key: &str, value: &str) -> Result<(), String> {
    let out = Command::new("gsettings")
        .args(["set", schema_with_path, key, value])
        .output()
        .map_err(|e| format!("Failed to run gsettings: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

/// Parse a GVariant string array like `['path1', 'path2']` or `@as []`.
fn parse_gvariant_strv(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed == "@as []" || trimmed == "[]" {
        return Vec::new();
    }
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or("");
    inner
        .split(',')
        .filter_map(|part| {
            let s = part.trim();
            s.strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .or_else(|| s.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
                .map(String::from)
        })
        .collect()
}

fn format_gvariant_strv(items: &[String]) -> String {
    if items.is_empty() {
        return "@as []".to_string();
    }
    let quoted: Vec<String> = items
        .iter()
        .map(|s| format!("'{}'", s.replace('\'', "\\'")))
        .collect();
    format!("[{}]", quoted.join(", "))
}

pub fn gnome_shortcuts_supported() -> bool {
    crate::utils::is_gnome() && which("gsettings")
}

pub fn read_gnome_binding(post_process: bool) -> Option<String> {
    if !gnome_shortcuts_supported() {
        return None;
    }
    let path = if post_process {
        POST_PROCESS_PATH
    } else {
        TOGGLE_PATH
    };
    let list_raw = gsettings_get(MEDIA_KEYS_SCHEMA, "custom-keybindings")?;
    let list = parse_gvariant_strv(&list_raw);
    if !list.iter().any(|p| p == path) {
        return None;
    }
    let reloc = format!("{CUSTOM_KB_SCHEMA}:{path}");
    let raw = gsettings_get(&reloc, "binding")?;
    let val = raw.trim_matches('\'').trim_matches('"').to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

/// Install or update the GNOME custom shortcut in `media-keys`.
/// Empty `binding` removes the entry cleanly.
pub fn set_gnome_binding(binding: &str, post_process: bool) -> Result<(), String> {
    if !gnome_shortcuts_supported() {
        return Err("GNOME gsettings custom-keybindings are not available on this desktop".into());
    }
    let path = if post_process {
        POST_PROCESS_PATH
    } else {
        TOGGLE_PATH
    };
    let name = if post_process {
        "Untype: Dictate with Post-Processing"
    } else {
        "Untype: Toggle Dictation"
    };
    let reloc = format!("{CUSTOM_KB_SCHEMA}:{path}");

    let list_raw = gsettings_get(MEDIA_KEYS_SCHEMA, "custom-keybindings")
        .unwrap_or_else(|| "@as []".to_string());
    let mut list = parse_gvariant_strv(&list_raw);

    let trimmed = binding.trim();
    if trimmed.is_empty() {
        list.retain(|p| p != path);
        gsettings_set(
            MEDIA_KEYS_SCHEMA,
            "custom-keybindings",
            &format_gvariant_strv(&list),
        )?;
        let _ = gsettings_set(&reloc, "binding", "''");
        return Ok(());
    }

    let cmd = toggle_command_string(post_process);
    gsettings_set(&reloc, "name", &format!("'{}'", name.replace('\'', "\\'")))?;
    gsettings_set(&reloc, "command", &format!("'{}'", cmd.replace('\'', "\\'")))?;
    gsettings_set(
        &reloc,
        "binding",
        &format!("'{}'", trimmed.replace('\'', "\\'")),
    )?;

    if !list.iter().any(|p| p == path) {
        list.push(path.to_string());
        gsettings_set(
            MEDIA_KEYS_SCHEMA,
            "custom-keybindings",
            &format_gvariant_strv(&list),
        )?;
    }
    Ok(())
}

// Compatibility no-ops for Handy's `actions.rs` / `utils.rs` (Toggle-only mode).
pub fn register_cancel_shortcut(_app: &AppHandle) {}
pub fn unregister_cancel_shortcut(_app: &AppHandle) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gvariant_strv() {
        assert!(parse_gvariant_strv("@as []").is_empty());
        assert_eq!(
            parse_gvariant_strv("['/a/b/', '/c/d/']"),
            vec!["/a/b/".to_string(), "/c/d/".to_string()]
        );
    }

    #[test]
    fn repeat_filter_drops_fast_repeats_and_accepts_separate_presses() {
        let f = RepeatFilter::new();
        let t0 = Instant::now();
        assert!(f.accept(t0));
        // Rapid 30 ms key repeats suppressed
        assert!(!f.accept(t0 + Duration::from_millis(30)));
        assert!(!f.accept(t0 + Duration::from_millis(60)));
        assert!(!f.accept(t0 + Duration::from_millis(90)));
        // Deliberate tap 1 second later accepted
        assert!(f.accept(t0 + Duration::from_millis(1200)));
    }
}
