//! UI-agnostic tray icon state broadcast (consumed by `untype-gtk`'s `ksni`
//! StatusNotifierItem tray).

use serde::{Deserialize, Serialize};
use std::sync::{Mutex, PoisonError};

use crate::context::{AppContext, Emitter, Manager};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TrayIconState {
    #[default]
    Idle,
    Recording,
    Transcribing,
}

#[derive(Default)]
pub struct TrayState {
    icon_state: Mutex<TrayIconState>,
}

impl TrayState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self) -> TrayIconState {
        *self.icon_state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set(&self, state: TrayIconState) {
        *self.icon_state.lock().unwrap_or_else(PoisonError::into_inner) = state;
    }
}

pub fn set_tray_state(app: &AppContext, state: TrayIconState) {
    if let Some(ts) = app.try_state::<TrayState>() {
        ts.set(state);
    }
    let _ = app.emit("tray-state-changed", state);
}

pub fn refresh_tray_icon(app: &AppContext) {
    let state = app
        .try_state::<TrayState>()
        .map(|ts| ts.get())
        .unwrap_or(TrayIconState::Idle);
    let _ = app.emit("tray-state-changed", state);
}

pub fn update_tray_menu(app: &AppContext) {
    refresh_tray_icon(app);
}

pub fn dictation_in_progress(app: &AppContext) -> bool {
    app.try_state::<TrayState>()
        .map(|ts| ts.get() != TrayIconState::Idle)
        .unwrap_or(false)
}
