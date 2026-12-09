//! `untype-core` — UI-free offline speech-to-text backend for Untype.

pub mod actions;
pub mod audio_feedback;
pub mod audio_toolkit;
pub mod autostart;
pub mod catalog;
pub mod context;
pub mod dbus;
pub mod diagnostics;
pub mod engine_supervisor;
pub mod inject;
pub mod input;
pub mod language_detection;
pub mod languages;
pub mod llm_client;
pub mod logging;
pub mod managers;
pub mod memory;
pub mod notices;
pub mod overlay;
pub mod paths;
pub mod primary_selection;
pub mod settings;
pub mod shortcut;
pub mod signal_handle;
pub mod system_languages;
pub mod transcription_coordinator;
pub mod transcription_hook;
pub mod tray;
pub mod utils;

pub use context::{AppContext, AppHandle, CoreEvent, Emitter, Event, Manager};
pub use handy_recorder::list_input_devices;
pub use transcription_coordinator::TranscriptionCoordinator;

use audio_feedback::RecordingPlayer;
use managers::audio::AudioRecordingManager;
use managers::history::HistoryManager;
use managers::model::ModelManager;
use managers::transcription::TranscriptionManager;
use managers::transcription_jobs::TranscriptionJobManager;
use std::sync::Arc;

/// High-level UI-free facade initializing all core managers, state, signal
/// handlers, and D-Bus `dev.untype.Dictation` server.
#[derive(Clone)]
pub struct UntypeCore {
    pub app: AppContext,
    pub model_manager: Arc<ModelManager>,
    pub transcription_manager: Arc<TranscriptionManager>,
    pub audio_manager: Arc<AudioRecordingManager>,
    pub history_manager: Arc<HistoryManager>,
    pub job_manager: Arc<TranscriptionJobManager>,
    pub recording_player: Arc<RecordingPlayer>,
}

impl UntypeCore {
    pub fn init() -> anyhow::Result<Self> {
        Self::init_with_context(AppContext::new())
    }

    pub fn init_with_context(app: AppContext) -> anyhow::Result<Self> {
        memory::init_allocator();
        utils::disable_gamescope_wsi_layer();

        let cfg = settings::load_or_create_app_settings(&app);
        logging::set_file_log_level(cfg.log_level.to_level_filter());
        logging::set_live_log_streaming(cfg.debug_mode);
        system_languages::log_system_languages();

        app.manage(notices::NoticeStore::default());
        app.manage(tray::TrayState::new());
        app.manage(inject::IbusInjectorState::new());
        overlay::create_recording_overlay(&app);

        if let Ok(enigo_state) = input::EnigoState::new() {
            app.manage(enigo_state);
        } else {
            log::warn!("Enigo could not be initialized (normal on pure Wayland without XTEST)");
        }

        let model_manager = Arc::new(ModelManager::new(&app)?);
        let transcription_manager =
            Arc::new(TranscriptionManager::new(&app, model_manager.clone())?);
        let audio_manager = Arc::new(AudioRecordingManager::new(
            &app,
            transcription_manager.stream_router(),
        )?);
        let history_manager = Arc::new(HistoryManager::new(&app)?);
        let job_manager = TranscriptionJobManager::new(&app);
        let recording_player = Arc::new(RecordingPlayer::new());

        app.manage(audio_manager.clone());
        app.manage(model_manager.clone());
        app.manage(transcription_manager.clone());
        app.manage(history_manager.clone());
        app.manage(job_manager.clone());

        let coordinator = TranscriptionCoordinator::new(app.clone());
        app.manage(coordinator);

        // Keep HUD `model_loading` flag synchronized with ModelStateEvent.
        let app_for_model = app.clone();
        let mut rx = app.subscribe();
        context::async_runtime::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) if ev.name == "model-state-changed" => {
                        if let Some(kind) = ev.payload.get("event_type").and_then(|v| v.as_str()) {
                            overlay::set_model_loading(&app_for_model, kind == "loading_started");
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        Ok(Self {
            app,
            model_manager,
            transcription_manager,
            audio_manager,
            history_manager,
            job_manager,
            recording_player,
        })
    }

    pub fn start_background_services(&self) {
        signal_handle::setup_signal_handler(self.app.clone());
        let app = self.app.clone();
        context::async_runtime::spawn(async move {
            match dbus::start_dbus_server(app).await {
                Ok(_conn) => {
                    log::info!("D-Bus service {} active at {}", dbus::BUS_NAME, dbus::OBJECT_PATH);
                    // Keep the connection alive for the lifetime of the runtime.
                    std::future::pending::<()>().await;
                }
                Err(e) => {
                    log::error!("Failed to start D-Bus server {}: {e}", dbus::BUS_NAME);
                }
            }
        });
    }

    pub fn toggle_dictation(&self, post_process: bool) {
        let id = if post_process {
            "transcribe_with_post_process"
        } else {
            "transcribe"
        };
        signal_handle::send_transcription_input(&self.app, id, "ui-toggle");
    }

    pub fn cancel_dictation(&self) {
        utils::cancel_current_operation(&self.app);
    }

    pub fn settings(&self) -> settings::AppSettings {
        settings::get_settings(&self.app)
    }

    pub fn update_settings(&self, f: impl FnOnce(&mut settings::AppSettings)) -> settings::AppSettings {
        let mut s = settings::get_settings(&self.app);
        f(&mut s);
        settings::write_settings(&self.app, s.clone());
        s
    }

    /// Switch the active transcription model (matching Handy's `switch_active_model`):
    /// validates the model, persists `selected_model`, unloads/skips eager load
    /// when `ModelUnloadTimeout::Immediately` is active, otherwise loads the new
    /// model immediately into the worker and rolls back `selected_model` on failure.
    pub fn switch_active_model(&self, model_id: &str) -> std::result::Result<(), String> {
        use crate::managers::transcription::ModelStateEvent;
        use crate::notices::{self, NoticeSource};
        use crate::settings::ModelUnloadTimeout;

        self.transcription_manager.ensure_model_unlocked()?;

        let _loading_guard = self
            .transcription_manager
            .try_start_loading()
            .ok_or_else(|| "Model load already in progress".to_string())?;

        let model_info = self
            .model_manager
            .get_model_info(model_id)
            .ok_or_else(|| format!("Model not found: {model_id}"))?;
        if !model_info.is_downloaded {
            return Err(format!("Model not downloaded: {model_id}"));
        }

        let cur_settings = self.settings();
        let unload_timeout = cur_settings.model_unload_timeout;
        let old_model = cur_settings.selected_model.clone();

        self.update_settings(|s| s.selected_model = model_id.to_string());

        if unload_timeout == ModelUnloadTimeout::Immediately {
            if self.transcription_manager.get_current_model().as_deref() != Some(model_id) {
                let _ = self.transcription_manager.unload_model();
            }
            let _ = self.app.emit(
                "model-state-changed",
                ModelStateEvent {
                    event_type: "selection_changed".to_string(),
                    model_id: Some(model_id.to_string()),
                    model_name: Some(model_info.name),
                    error: None,
                },
            );
            log::info!(
                "Model selection changed to {} (not loading — unload set to Immediately).",
                model_id
            );
            return Ok(());
        }

        if let Err(e) = self.transcription_manager.load_model(model_id) {
            notices::raise(
                &self.app,
                self.transcription_manager
                    .model_load_notice(model_id, &e, NoticeSource::Model),
            );
            self.update_settings(|s| s.selected_model = old_model);
            return Err(e.to_string());
        }

        Ok(())
    }
}

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
