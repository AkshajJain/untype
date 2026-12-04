//! Standard Linux StatusNotifierItem system tray via `ksni`
//! (works on GNOME AppIndicator, KDE Plasma, Waybar, and X11).
//!
//! Uses crisp native Adwaita symbolic icons so the tray integrates seamlessly
//! with the GNOME top bar while clearly distinguishing every state:
//! - Idle:         `microphone-sensitivity-low-symbolic` (hollow standby mic)
//! - Listening:    `audio-input-microphone-symbolic` (solid active mic)
//! - Transcribing: `content-loading-symbolic` (native three-dot indicator)

use ksni::blocking::TrayMethods;
use std::sync::{Arc, Mutex, PoisonError};
use untype_core::tray::TrayIconState;
use untype_core::UntypeCore;

#[derive(Clone)]
pub struct TrayController {
    handle: Arc<Mutex<Option<ksni::blocking::Handle<UntypeTray>>>>,
}

struct UntypeTray {
    core: UntypeCore,
    state: TrayIconState,
    on_show: Arc<dyn Fn() + Send + Sync>,
    on_quit: Arc<dyn Fn() + Send + Sync>,
}

fn tray_icon_name(state: TrayIconState) -> &'static str {
    match state {
        TrayIconState::Idle => "microphone-sensitivity-low-symbolic",
        TrayIconState::Recording => "audio-input-microphone-symbolic",
        TrayIconState::Transcribing => "content-loading-symbolic",
    }
}

impl ksni::Tray for UntypeTray {
    fn id(&self) -> String {
        "dev.untype.Untype".to_string()
    }

    fn title(&self) -> String {
        match self.state {
            TrayIconState::Idle => "Untype".to_string(),
            TrayIconState::Recording => "Untype — Listening".to_string(),
            TrayIconState::Transcribing => "Untype — Transcribing".to_string(),
        }
    }

    fn icon_name(&self) -> String {
        tray_icon_name(self.state).to_string()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.on_show)();
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let mut items = vec![
            StandardItem {
                label: match self.state {
                    TrayIconState::Idle => "Start Dictation".to_string(),
                    TrayIconState::Recording => "Stop Dictation".to_string(),
                    TrayIconState::Transcribing => "Transcribing…".to_string(),
                },
                enabled: self.state != TrayIconState::Transcribing,
                activate: Box::new(|this: &mut Self| {
                    this.core.toggle_dictation(false);
                }),
                ..Default::default()
            }
            .into(),
        ];

        if self.state != TrayIconState::Idle {
            items.push(
                StandardItem {
                    label: "Cancel".to_string(),
                    activate: Box::new(|this: &mut Self| {
                        this.core.cancel_dictation();
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }

        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: "Open Untype".to_string(),
                activate: Box::new(|this: &mut Self| {
                    (this.on_show)();
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Quit".to_string(),
                activate: Box::new(|this: &mut Self| {
                    (this.on_quit)();
                }),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

impl TrayController {
    pub fn spawn(
        core: UntypeCore,
        on_show: Arc<dyn Fn() + Send + Sync>,
        on_quit: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let tray = UntypeTray {
            core,
            state: TrayIconState::Idle,
            on_show,
            on_quit,
        };
        let handle = match tray.spawn() {
            Ok(h) => Some(h),
            Err(e) => {
                log::warn!("System tray unavailable (StatusNotifierWatcher missing?): {e}");
                None
            }
        };
        Self {
            handle: Arc::new(Mutex::new(handle)),
        }
    }

    pub fn set_state(&self, state: TrayIconState) {
        if let Some(ref handle) = *self.handle.lock().unwrap_or_else(PoisonError::into_inner) {
            handle.update(|t| {
                t.state = state;
            });
        }
    }

    pub fn shutdown(&self) {
        if let Some(handle) = self
            .handle
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            handle.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_state_icons_are_distinct() {
        let idle = tray_icon_name(TrayIconState::Idle);
        let rec = tray_icon_name(TrayIconState::Recording);
        let tr = tray_icon_name(TrayIconState::Transcribing);
        assert_ne!(idle, rec);
        assert_ne!(rec, tr);
        assert_ne!(idle, tr);
    }
}
