//! Live HUD overlay state bridge.
//!
//! Instead of managing a Tauri WebView window, this module maintains the live
//! overlay snapshot and emits events consumed by our D-Bus `dev.untype.Dictation`
//! server (which drives `untype-hud`) and by `untype-gtk`.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::context::{AppContext, Emitter, Manager};
use crate::managers::transcription::{StreamPhase, StreamWorkKind};
use crate::notices::Notice;
use crate::settings::{self, OverlayPosition, OverlayStyle};

const NOTICE_HOLD: Duration = Duration::from_secs(4);
const EMIT_THROTTLE_MS: u64 = 33; // ~30 FPS

static OVERLAY_ENABLED: AtomicBool = AtomicBool::new(true);
static OVERLAY_SESSION_SHOWING: AtomicBool = AtomicBool::new(false);
static OVERLAY_SESSION_LIVE: AtomicBool = AtomicBool::new(false);
static OVERLAY_SHOW_GENERATION: AtomicU64 = AtomicU64::new(0);
static OVERLAY_NOTICE_GENERATION: AtomicU64 = AtomicU64::new(u64::MAX);
static LAST_MIC_LEVEL_EMIT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HudSnapshot {
    pub state: String,
    pub overlay_style: OverlayStyle,
    pub overlay_position: OverlayPosition,
    pub capture_ready: bool,
    pub model_loading: bool,
    pub committed_text: String,
    pub tentative_text: String,
    pub work_kind: String,
    pub notice: Option<Notice>,
}

impl Default for HudSnapshot {
    fn default() -> Self {
        Self {
            state: "idle".to_string(),
            overlay_style: OverlayStyle::Live,
            overlay_position: OverlayPosition::Bottom,
            capture_ready: false,
            model_loading: false,
            committed_text: String::new(),
            tentative_text: String::new(),
            work_kind: "transcribing".to_string(),
            notice: None,
        }
    }
}

#[derive(Default)]
pub struct HudStateStore(Mutex<HudSnapshot>);

impl HudStateStore {
    pub fn new(style: OverlayStyle, position: OverlayPosition) -> Self {
        Self(Mutex::new(HudSnapshot {
            overlay_style: style,
            overlay_position: position,
            ..Default::default()
        }))
    }

    pub fn snapshot(&self) -> HudSnapshot {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn update<F: FnOnce(&mut HudSnapshot)>(&self, f: F) -> HudSnapshot {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut guard);
        guard.clone()
    }
}

fn is_live_state(state: &str) -> bool {
    state == "streaming" || state == "live_notice"
}

fn publish_snapshot(app: &AppContext, snap: &HudSnapshot) {
    let _ = app.emit("hud-snapshot", snap);
}

fn show_overlay_state(app: &AppContext, state: &str) {
    let cfg = settings::get_settings(app);
    if cfg.overlay_style == OverlayStyle::None {
        return;
    }
    OVERLAY_ENABLED.store(true, Ordering::Relaxed);
    OVERLAY_SESSION_SHOWING.store(true, Ordering::SeqCst);
    OVERLAY_SESSION_LIVE.store(is_live_state(state), Ordering::SeqCst);
    OVERLAY_SHOW_GENERATION.fetch_add(1, Ordering::SeqCst);

    if let Some(store) = app.try_state::<HudStateStore>() {
        let snap = store.update(|s| {
            s.state = state.to_string();
            s.overlay_style = cfg.overlay_style;
            s.overlay_position = cfg.overlay_position;
            if state == "recording" || state == "streaming" {
                s.capture_ready = false;
                s.committed_text.clear();
                s.tentative_text.clear();
                s.notice = None;
            }
            if state == "transcribing" {
                s.work_kind = "transcribing".to_string();
            } else if state == "processing" {
                s.work_kind = "polishing".to_string();
            }
        });
        publish_snapshot(app, &snap);
    }
    let _ = app.emit("show-overlay", state);
}

pub fn create_recording_overlay(app: &AppContext) {
    let cfg = settings::get_settings(app);
    OVERLAY_ENABLED.store(cfg.overlay_style != OverlayStyle::None, Ordering::Relaxed);
    app.manage(HudStateStore::new(cfg.overlay_style, cfg.overlay_position));
}

pub fn sync_overlay_enabled(app: &AppContext) {
    let cfg = settings::get_settings(app);
    OVERLAY_ENABLED.store(cfg.overlay_style != OverlayStyle::None, Ordering::Relaxed);
    if let Some(store) = app.try_state::<HudStateStore>() {
        let snap = store.update(|s| {
            s.overlay_style = cfg.overlay_style;
            s.overlay_position = cfg.overlay_position;
            if cfg.overlay_style == OverlayStyle::None {
                s.state = "idle".to_string();
            }
        });
        publish_snapshot(app, &snap);
    }
}

pub fn set_model_loading(app: &AppContext, loading: bool) {
    if let Some(store) = app.try_state::<HudStateStore>() {
        let snap = store.update(|s| {
            s.model_loading = loading;
        });
        publish_snapshot(app, &snap);
    }
}

pub fn update_stream_text(app: &AppContext, committed: &str, tentative: &str) {
    if let Some(store) = app.try_state::<HudStateStore>() {
        let snap = store.update(|s| {
            s.committed_text = committed.to_string();
            s.tentative_text = tentative.to_string();
        });
        publish_snapshot(app, &snap);
    }
}

pub fn update_stream_phase(
    app: &AppContext,
    phase: StreamPhase,
    kind: Option<StreamWorkKind>,
) {
    if !OVERLAY_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if let Some(store) = app.try_state::<HudStateStore>() {
        let snap = store.update(|s| match phase {
            StreamPhase::Listening => {
                s.state = "streaming".to_string();
            }
            StreamPhase::Working => match kind {
                Some(StreamWorkKind::Polishing) => {
                    s.state = "processing".to_string();
                    s.work_kind = "polishing".to_string();
                }
                _ => {
                    s.state = "transcribing".to_string();
                    s.work_kind = "transcribing".to_string();
                }
            },
        });
        publish_snapshot(app, &snap);
    }
}

pub fn emit_recording_ready(app: &AppContext) {
    if !OVERLAY_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if let Some(store) = app.try_state::<HudStateStore>() {
        let snap = store.update(|s| {
            s.capture_ready = true;
        });
        publish_snapshot(app, &snap);
    }
    let _ = app.emit("recording-ready", ());
}

pub fn show_recording_overlay(app: &AppContext) {
    show_overlay_state(app, "recording");
}

pub fn show_streaming_overlay(app: &AppContext) {
    show_overlay_state(app, "streaming");
}

pub fn show_transcribing_overlay(app: &AppContext) {
    show_overlay_state(app, "transcribing");
}

pub fn show_processing_overlay(app: &AppContext) {
    show_overlay_state(app, "processing");
}

pub fn show_overlay_notice(app: &AppContext, notice: &Notice) {
    if !OVERLAY_ENABLED.load(Ordering::Relaxed) {
        hide_recording_overlay(app);
        return;
    }
    OVERLAY_SESSION_SHOWING.store(false, Ordering::SeqCst);
    let state = if OVERLAY_SESSION_LIVE.load(Ordering::SeqCst) {
        "live_notice"
    } else {
        "notice"
    };
    let generation = OVERLAY_SHOW_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    OVERLAY_NOTICE_GENERATION.store(generation, Ordering::SeqCst);

    if let Some(store) = app.try_state::<HudStateStore>() {
        let cfg = settings::get_settings(app);
        let snap = store.update(|s| {
            s.state = state.to_string();
            s.overlay_style = cfg.overlay_style;
            s.overlay_position = cfg.overlay_position;
            s.notice = Some(notice.clone());
        });
        publish_snapshot(app, &snap);
    }
    let _ = app.emit("overlay-notice", notice);

    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(NOTICE_HOLD);
        if OVERLAY_SHOW_GENERATION.load(Ordering::SeqCst) == generation {
            hide_recording_overlay(&handle);
        }
    });
}

pub fn dismiss_overlay_notice(app: &AppContext) {
    let shown = OVERLAY_SHOW_GENERATION.load(Ordering::SeqCst);
    if OVERLAY_NOTICE_GENERATION.load(Ordering::SeqCst) == shown {
        hide_recording_overlay(app);
    }
}

pub fn is_session_showing() -> bool {
    OVERLAY_SESSION_SHOWING.load(Ordering::SeqCst)
}

pub fn update_overlay_position(app: &AppContext) {
    sync_overlay_enabled(app);
}

pub fn hide_recording_overlay(app: &AppContext) {
    OVERLAY_SESSION_SHOWING.store(false, Ordering::SeqCst);
    OVERLAY_SESSION_LIVE.store(false, Ordering::SeqCst);
    OVERLAY_SHOW_GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Some(store) = app.try_state::<HudStateStore>() {
        let snap = store.update(|s| {
            s.state = "idle".to_string();
            s.capture_ready = false;
            s.committed_text.clear();
            s.tentative_text.clear();
            s.notice = None;
        });
        publish_snapshot(app, &snap);
    }
    let _ = app.emit("hide-overlay", ());
}

pub fn emit_levels(app: &AppContext, levels: &Vec<f32>) {
    if !OVERLAY_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let last = LAST_MIC_LEVEL_EMIT.load(Ordering::Relaxed);
    if now.saturating_sub(last) < EMIT_THROTTLE_MS {
        return;
    }
    LAST_MIC_LEVEL_EMIT.store(now, Ordering::Relaxed);
    let _ = app.emit("mic-level", levels);
}

pub fn force_overlay_enabled_for_settings(enabled: bool) {
    OVERLAY_ENABLED.store(enabled, Ordering::Relaxed);
}
