use crate::audio_toolkit::audio::output_device_name;
use crate::context::AppHandle;
use crate::settings::SoundTheme;
use crate::settings::{self, AppSettings};
use log::{debug, error, warn};
use rodio::cpal::traits::HostTrait;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

pub enum SoundType {
    Start,
    Stop,
}

fn resolve_sound_path(
    app: &AppHandle,
    settings: &AppSettings,
    sound_type: SoundType,
) -> Option<PathBuf> {
    let sound_file = get_sound_path(settings, sound_type);
    let base_dir = get_sound_base_dir(settings);
    match base_dir {
        crate::context::BaseDirectory::AppData => {
            crate::paths::resolve_app_data(app, &sound_file).ok()
        }
        _ => app.path().resolve(&sound_file, base_dir).ok(),
    }
}

fn get_sound_path(settings: &AppSettings, sound_type: SoundType) -> String {
    match (settings.sound_theme, sound_type) {
        (SoundTheme::Custom, SoundType::Start) => "custom_start.wav".to_string(),
        (SoundTheme::Custom, SoundType::Stop) => "custom_stop.wav".to_string(),
        (_, SoundType::Start) => settings.sound_theme.to_start_path(),
        (_, SoundType::Stop) => settings.sound_theme.to_stop_path(),
    }
}

fn get_sound_base_dir(settings: &AppSettings) -> crate::context::BaseDirectory {
    match settings.sound_theme {
        SoundTheme::Custom => crate::context::BaseDirectory::AppData,
        _ => crate::context::BaseDirectory::Resource,
    }
}

pub fn play_feedback_sound(app: &AppHandle, sound_type: SoundType) {
    let settings = settings::get_settings(app);
    if !settings.audio_feedback {
        return;
    }
    if let Some(path) = resolve_sound_path(app, &settings, sound_type) {
        play_sound_async(app, path);
    }
}

pub fn play_feedback_sound_blocking(app: &AppHandle, sound_type: SoundType) {
    let settings = settings::get_settings(app);
    if !settings.audio_feedback {
        return;
    }
    if let Some(path) = resolve_sound_path(app, &settings, sound_type) {
        play_sound_blocking(app, &path);
    }
}

pub fn play_test_sound(app: &AppHandle, sound_type: SoundType) {
    let settings = settings::get_settings(app);
    if let Some(path) = resolve_sound_path(app, &settings, sound_type) {
        play_sound_blocking(app, &path);
    }
}

/// Fast duration lookup for saved audio recordings (uses WAV headers directly
/// via `hound` before falling back to `rodio::Decoder`).
pub fn audio_file_duration_secs(path: &Path) -> Option<f64> {
    if let Ok(reader) = hound::WavReader::open(path) {
        let spec = reader.spec();
        if spec.sample_rate > 0 {
            return Some(reader.duration() as f64 / spec.sample_rate as f64);
        }
    }
    let file = File::open(path).ok()?;
    let decoder = Decoder::try_from(file).ok()?;
    decoder.total_duration().map(|d| d.as_secs_f64())
}

/// Snapshot of the single-active History recording player.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaybackState {
    pub entry_id: Option<i64>,
    pub is_playing: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
}

enum PlaybackCmd {
    Toggle {
        entry_id: i64,
        path: PathBuf,
        selected_device: Option<String>,
    },
    Seek {
        entry_id: i64,
        position_secs: f64,
    },
    Stop {
        entry_id: Option<i64>,
    },
}

struct ActivePlayback {
    entry_id: i64,
    _sink: MixerDeviceSink,
    player: Player,
    duration_secs: f64,
}

/// Single-active, pausable, seekable recording player for the History view.
///
/// Runs all `cpal`/`rodio` output-stream operations on a dedicated worker thread
/// so the GTK main loop never blocks and overlapping streams are impossible.
pub struct RecordingPlayer {
    cmd_tx: Mutex<mpsc::Sender<PlaybackCmd>>,
    state: Arc<Mutex<PlaybackState>>,
}

impl Default for RecordingPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl RecordingPlayer {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<PlaybackCmd>();
        let state = Arc::new(Mutex::new(PlaybackState::default()));
        let state_worker = state.clone();

        let _ = thread::Builder::new()
            .name("untype-playback".to_string())
            .spawn(move || playback_worker(rx, state_worker));

        Self {
            cmd_tx: Mutex::new(tx),
            state,
        }
    }

    /// Play `entry_id`, or toggle pause/resume if `entry_id` is already loaded.
    /// Automatically stops any previously active recording.
    pub fn toggle(&self, app: &AppHandle, entry_id: i64, path: PathBuf) {
        let selected_device = settings::get_settings(app).selected_output_device;
        if let Ok(tx) = self.cmd_tx.lock() {
            let _ = tx.send(PlaybackCmd::Toggle {
                entry_id,
                path,
                selected_device,
            });
        }
    }

    /// Seek the currently loaded recording if it matches `entry_id`.
    pub fn seek(&self, entry_id: i64, position_secs: f64) {
        if let Ok(tx) = self.cmd_tx.lock() {
            let _ = tx.send(PlaybackCmd::Seek {
                entry_id,
                position_secs,
            });
        }
    }

    /// Stop playback completely and release the output device.
    pub fn stop(&self) {
        if let Ok(tx) = self.cmd_tx.lock() {
            let _ = tx.send(PlaybackCmd::Stop { entry_id: None });
        }
    }

    /// Stop playback if `entry_id` is currently loaded (e.g., on entry deletion).
    pub fn stop_if_entry(&self, entry_id: i64) {
        if let Ok(tx) = self.cmd_tx.lock() {
            let _ = tx.send(PlaybackCmd::Stop {
                entry_id: Some(entry_id),
            });
        }
    }

    /// Current playback state snapshot.
    pub fn state(&self) -> PlaybackState {
        self.state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }
}

fn set_state(state: &Arc<Mutex<PlaybackState>>, next: PlaybackState) {
    if let Ok(mut guard) = state.lock() {
        *guard = next;
    }
}

fn playback_worker(rx: mpsc::Receiver<PlaybackCmd>, state: Arc<Mutex<PlaybackState>>) {
    let mut active: Option<ActivePlayback> = None;

    loop {
        let cmd = if active.is_some() {
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(c) => Some(c),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        };

        if let Some(cmd) = cmd {
            match cmd {
                PlaybackCmd::Toggle {
                    entry_id,
                    path,
                    selected_device,
                } => {
                    // Same entry already loaded and not finished: toggle pause/resume.
                    if let Some(ref cur) = active {
                        if cur.entry_id == entry_id && !cur.player.empty() {
                            if cur.player.is_paused() {
                                cur.player.play();
                            } else {
                                cur.player.pause();
                            }
                            let pos = cur
                                .player
                                .get_pos()
                                .as_secs_f64()
                                .clamp(0.0, cur.duration_secs.max(0.0));
                            set_state(
                                &state,
                                PlaybackState {
                                    entry_id: Some(cur.entry_id),
                                    is_playing: !cur.player.is_paused(),
                                    position_secs: pos,
                                    duration_secs: cur.duration_secs,
                                },
                            );
                            continue;
                        }
                    }

                    // Stop and release any previous recording before starting the new one.
                    if let Some(prev) = active.take() {
                        prev.player.stop();
                        drop(prev);
                        set_state(&state, PlaybackState::default());
                    }

                    match start_recording_playback(entry_id, &path, selected_device) {
                        Ok(started) => {
                            set_state(
                                &state,
                                PlaybackState {
                                    entry_id: Some(started.entry_id),
                                    is_playing: true,
                                    position_secs: 0.0,
                                    duration_secs: started.duration_secs,
                                },
                            );
                            active = Some(started);
                        }
                        Err(e) => {
                            error!("Failed to play recording '{}': {}", path.display(), e);
                            set_state(&state, PlaybackState::default());
                        }
                    }
                }
                PlaybackCmd::Seek {
                    entry_id,
                    position_secs,
                } => {
                    if let Some(ref cur) = active {
                        if cur.entry_id == entry_id && !cur.player.empty() {
                            // Keep 50ms headroom before EOF so decoders don't reject exact-end seeks.
                            let max_pos = (cur.duration_secs - 0.05).max(0.0);
                            let target = position_secs.clamp(0.0, max_pos);
                            if let Err(e) = cur.player.try_seek(Duration::from_secs_f64(target)) {
                                warn!("Recording seek to {target:.2}s failed: {e:?}");
                            } else {
                                set_state(
                                    &state,
                                    PlaybackState {
                                        entry_id: Some(cur.entry_id),
                                        is_playing: !cur.player.is_paused(),
                                        position_secs: target,
                                        duration_secs: cur.duration_secs,
                                    },
                                );
                            }
                        }
                    }
                }
                PlaybackCmd::Stop { entry_id } => {
                    let should_stop = match (&active, entry_id) {
                        (Some(_), None) => true,
                        (Some(cur), Some(id)) => cur.entry_id == id,
                        (None, _) => false,
                    };
                    if should_stop {
                        if let Some(prev) = active.take() {
                            prev.player.stop();
                            drop(prev);
                        }
                        set_state(&state, PlaybackState::default());
                    }
                }
            }
        }

        // Poll current position & detect natural end-of-track.
        if let Some(ref cur) = active {
            if cur.player.empty() {
                if let Some(done) = active.take() {
                    done.player.stop();
                    drop(done);
                }
                set_state(&state, PlaybackState::default());
            } else {
                let raw_pos = cur.player.get_pos().as_secs_f64();
                let pos = if cur.duration_secs > 0.0 {
                    raw_pos.clamp(0.0, cur.duration_secs)
                } else {
                    raw_pos.max(0.0)
                };
                set_state(
                    &state,
                    PlaybackState {
                        entry_id: Some(cur.entry_id),
                        is_playing: !cur.player.is_paused(),
                        position_secs: pos,
                        duration_secs: cur.duration_secs,
                    },
                );
            }
        }
    }

    if let Some(prev) = active.take() {
        prev.player.stop();
        drop(prev);
    }
}

fn start_recording_playback(
    entry_id: i64,
    path: &Path,
    selected_device: Option<String>,
) -> Result<ActivePlayback, Box<dyn std::error::Error>> {
    let mut sink = open_output_sink(selected_device)?;
    sink.log_on_drop(false);

    let file = File::open(path)?;
    let decoder = Decoder::try_from(file)?;
    let duration_secs = audio_file_duration_secs(path)
        .or_else(|| decoder.total_duration().map(|d| d.as_secs_f64()))
        .unwrap_or(0.0);

    let player = Player::connect_new(sink.mixer());
    player.set_volume(1.0);
    player.append(decoder);
    player.play();

    Ok(ActivePlayback {
        entry_id,
        _sink: sink,
        player,
        duration_secs,
    })
}

fn play_sound_async(app: &AppHandle, path: PathBuf) {
    let app_handle = app.clone();
    thread::spawn(move || {
        if let Err(e) = play_sound_at_path(&app_handle, path.as_path()) {
            error!("Failed to play sound '{}': {}", path.display(), e);
        }
    });
}

fn play_sound_blocking(app: &AppHandle, path: &Path) {
    if let Err(e) = play_sound_at_path(app, path) {
        error!("Failed to play sound '{}': {}", path.display(), e);
    }
}

fn play_sound_at_path(app: &AppHandle, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let settings = settings::get_settings(app);
    let volume = settings.audio_feedback_volume;
    let selected_device = settings.selected_output_device.clone();
    play_audio_file(path, selected_device, volume)
}

fn open_output_sink(
    selected_device: Option<String>,
) -> Result<MixerDeviceSink, Box<dyn std::error::Error>> {
    let sink_builder = if let Some(device_name) = selected_device {
        if device_name == "Default" {
            debug!("Using default device");
            DeviceSinkBuilder::from_default_device()?
        } else {
            let host = crate::audio_toolkit::get_cpal_host();
            let found_device = host
                .output_devices()?
                .find(|device| output_device_name(device).as_deref() == Some(&device_name));

            match found_device {
                Some(device) => DeviceSinkBuilder::from_device(device)?,
                None => {
                    warn!("Device '{}' not found, using default device", device_name);
                    DeviceSinkBuilder::from_default_device()?
                }
            }
        }
    } else {
        debug!("Using default device");
        DeviceSinkBuilder::from_default_device()?
    };

    // rodio defaults to a fixed 2048-frame buffer, which some Bluetooth
    // outputs reject (#2524).
    let sink = sink_builder
        .with_buffer_size(rodio::cpal::BufferSize::Default)
        .open_stream()?;
    Ok(sink)
}

fn play_audio_file(
    path: &std::path::Path,
    selected_device: Option<String>,
    volume: f32,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut device_sink = open_output_sink(selected_device)?;
    device_sink.log_on_drop(false);
    let mixer = device_sink.mixer();

    let file = File::open(path)?;
    let buf_reader = BufReader::new(file);

    let player = rodio::play(mixer, buf_reader)?;
    player.set_volume(volume);
    player.sleep_until_end();

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_file_duration_reads_wav_header_accurately() {
        let dir = tempfile::tempdir().expect("tempdir");
        let wav_path = dir.path().join("sample.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        {
            let mut writer = hound::WavWriter::create(&wav_path, spec).expect("wav writer");
            // 1.5 seconds of stereo audio = 24,000 frames = 48,000 interleaved samples.
            for _ in 0..(24_000 * 2) {
                writer.write_sample(0_i16).expect("write sample");
            }
            writer.finalize().expect("finalize");
        }

        let dur = audio_file_duration_secs(&wav_path).expect("duration");
        assert!((dur - 1.5).abs() < 0.001, "expected ~1.5s, got {dur}");
    }

    #[test]
    fn recording_player_starts_idle_and_handles_stop_cleanly() {
        let player = RecordingPlayer::new();
        assert_eq!(player.state(), PlaybackState::default());
        player.stop_if_entry(42);
        player.stop();
        assert_eq!(player.state(), PlaybackState::default());
    }
}
