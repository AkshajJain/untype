//! D-Bus service (`dev.untype.Dictation` at `/dev/untype/Dictation`).
//!
//! Drives both `untype-hud` (standalone overlay process hosted by `untype-shell`
//! on GNOME Wayland or `gtk4-layer-shell` on KDE/wlroots) and CLI/GNOME shortcut
//! triggers (`Toggle`, `TogglePostProcess`, `Cancel`, `ShowWindow`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use zbus::object_server::SignalEmitter;
use zbus::{interface, Connection};

use crate::context::{AppHandle, Emitter, Manager};
use crate::overlay::{HudSnapshot, HudStateStore};
use crate::shortcut::RepeatFilter;
use crate::signal_handle::send_transcription_input;
use crate::utils::cancel_current_operation;

pub const BUS_NAME: &str = "dev.untype.Dictation";
pub const OBJECT_PATH: &str = "/dev/untype/Dictation";

#[derive(Clone)]
pub struct DictationDbusState {
    app: AppHandle,
    repeat_filter: Arc<RepeatFilter>,
    clients: Arc<Mutex<HashSet<String>>>,
}

impl DictationDbusState {
    fn snapshot(&self) -> HudSnapshot {
        self.app
            .try_state::<HudStateStore>()
            .map(|s| s.snapshot())
            .unwrap_or_default()
    }
}

#[interface(name = "dev.untype.Dictation")]
impl DictationDbusState {
    fn toggle(&self) {
        if !self.repeat_filter.accept(Instant::now()) {
            log::debug!("Ignored held-key repeat on D-Bus Toggle");
            return;
        }
        send_transcription_input(&self.app, "transcribe", "dbus-toggle");
    }

    fn toggle_post_process(&self) {
        if !self.repeat_filter.accept(Instant::now()) {
            log::debug!("Ignored held-key repeat on D-Bus TogglePostProcess");
            return;
        }
        send_transcription_input(
            &self.app,
            "transcribe_with_post_process",
            "dbus-toggle-post-process",
        );
    }

    fn cancel(&self) {
        cancel_current_operation(&self.app);
    }

    fn show_window(&self) {
        let _ = self.app.emit("show-main-window", ());
    }

    fn register_client(&self, #[zbus(header)] header: zbus::message::Header<'_>) {
        if let Some(sender) = header.sender() {
            let mut set = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
            set.insert(sender.to_string());
        }
    }

    fn unregister_client(&self, #[zbus(header)] header: zbus::message::Header<'_>) {
        if let Some(sender) = header.sender() {
            let mut set = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
            set.remove(sender.as_str());
        }
    }

    #[zbus(property)]
    fn state(&self) -> String {
        self.snapshot().state
    }

    #[zbus(property)]
    fn overlay_style(&self) -> String {
        serde_json::to_value(self.snapshot().overlay_style)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_else(|| "live".to_string())
    }

    #[zbus(property)]
    fn overlay_position(&self) -> String {
        serde_json::to_value(self.snapshot().overlay_position)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_else(|| "bottom".to_string())
    }

    #[zbus(property)]
    fn capture_ready(&self) -> bool {
        self.snapshot().capture_ready
    }

    #[zbus(property)]
    fn model_loading(&self) -> bool {
        self.snapshot().model_loading
    }

    #[zbus(property)]
    fn committed_text(&self) -> String {
        self.snapshot().committed_text
    }

    #[zbus(property)]
    fn tentative_text(&self) -> String {
        self.snapshot().tentative_text
    }

    #[zbus(property)]
    fn work_kind(&self) -> String {
        self.snapshot().work_kind
    }

    #[zbus(property)]
    fn notice_json(&self) -> String {
        self.snapshot()
            .notice
            .and_then(|n| {
                let message = match n.detail.as_deref().filter(|d| !d.trim().is_empty()) {
                    Some(detail) => format!("{}: {}", n.code.title(), detail),
                    None => n.code.title().to_string(),
                };
                serde_json::to_string(&serde_json::json!({
                    "code": n.code,
                    "level": n.level,
                    "message": message,
                }))
                .ok()
            })
            .unwrap_or_default()
    }

    #[zbus(signal)]
    async fn audio_levels(emitter: &SignalEmitter<'_>, levels: Vec<f64>) -> zbus::Result<()>;
}

/// Start the session D-Bus server and bridge `CoreEvent` updates into D-Bus
/// property change notifications and `AudioLevels` signals.
pub async fn start_dbus_server(app: AppHandle) -> zbus::Result<Connection> {
    let iface = DictationDbusState {
        app: app.clone(),
        repeat_filter: Arc::new(RepeatFilter::new()),
        clients: Arc::new(Mutex::new(HashSet::new())),
    };

    let conn = zbus::connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, iface)?
        .build()
        .await?;

    let conn_clone = conn.clone();
    let mut rx = app.subscribe();
    tokio::spawn(async move {
        let Ok(iface_ref) = conn_clone
            .object_server()
            .interface::<_, DictationDbusState>(OBJECT_PATH)
            .await
        else {
            return;
        };

        loop {
            match rx.recv().await {
                Ok(ev) if ev.name == "hud-snapshot" => {
                    let emitter = iface_ref.signal_emitter();
                    let guard = iface_ref.get().await;
                    let _ = guard.state_changed(emitter).await;
                    let _ = guard.overlay_style_changed(emitter).await;
                    let _ = guard.overlay_position_changed(emitter).await;
                    let _ = guard.capture_ready_changed(emitter).await;
                    let _ = guard.model_loading_changed(emitter).await;
                    let _ = guard.committed_text_changed(emitter).await;
                    let _ = guard.tentative_text_changed(emitter).await;
                    let _ = guard.work_kind_changed(emitter).await;
                    let _ = guard.notice_json_changed(emitter).await;
                }
                Ok(ev) if ev.name == "mic-level" => {
                    if let Ok(levels) = serde_json::from_value::<Vec<f32>>(ev.payload) {
                        let f64s: Vec<f64> = levels.into_iter().map(f64::from).collect();
                        let _ = DictationDbusState::audio_levels(iface_ref.signal_emitter(), f64s)
                            .await;
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    Ok(conn)
}

/// Client helper used by CLI flags (`--toggle-transcription`, `--cancel`, etc.)
/// to talk to an already-running Untype instance.
pub async fn call_running_instance(method: &str) -> Result<(), String> {
    let conn = Connection::session()
        .await
        .map_err(|e| format!("Failed to connect to session D-Bus: {e}"))?;
    conn.call_method(Some(BUS_NAME), OBJECT_PATH, Some(BUS_NAME), method, &())
        .await
        .map_err(|e| format!("D-Bus call {method} failed: {e}"))?;
    Ok(())
}

/// Check if an Untype instance already owns `dev.untype.Dictation` on the bus.
pub async fn is_instance_running() -> bool {
    let Ok(conn) = Connection::session().await else {
        return false;
    };
    let Ok(proxy) = zbus::fdo::DBusProxy::new(&conn).await else {
        return false;
    };
    proxy
        .name_has_owner(BUS_NAME.try_into().unwrap())
        .await
        .unwrap_or(false)
}
