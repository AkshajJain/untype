# Upstream Checkpoints

Reference commits and dependency pins used when building Untype, recorded to make future upstream diffs and ports straightforward.

## Source Repositories

| Project | Repository | Checkpoint Commit | Commit Date | Usage in Untype |
| :--- | :--- | :--- | :--- | :--- |
| **Handy** | https://github.com/cjpais/Handy | `bd77b22ee33231114da09aff91b37810b9d0e955` | 2026-12-07 | Core Rust backend (`audio_toolkit`, `engine_supervisor`, `catalog`, `llm_client`, `managers/*`, `actions`, `transcription_coordinator`, `inject/clipboard`) |
| **Myna** | https://github.com/canonical/myna | `e517860821734616443f99fbbf3ef4626ac4cedc` | 2026-12-01 | Pure-Rust IBus injector (`inject/{ibus,lazy,mock,text_input}.rs`), GNOME Shell overlay host (`extensions/untype-shell/`), held-key `RepeatFilter`, focus-safe HUD architecture |
| **WhisPaste** | https://github.com/whispaste/whispaste | `42e6341fdb33d12c1d25737aa09b53d05cbfd660` | 2026-12-02 | Feature/UX reference only (analytics, FTS5 search/tags, deterministic text replacements); no code copied |

## Key Crate Pins (`Cargo.lock`)

| Crate | Version / Commit | Source |
| :--- | :--- | :--- |
| `transcribe-cpp` | `0.6.0` | crates.io |
| `handy-recorder` | `0.1.1` | crates.io |
| `hf-hub` | `0.5.0` (`fc273554a88ce5f5372c84386a9adf535ba71a1c`, branch `cancellable-downloads`) | https://github.com/cjpais/hf-hub |

## Sync Notes

To review upstream changes since these checkpoints inside a clone of Handy or Myna:

```bash
# Handy Rust backend + model catalog changes
git diff bd77b22ee33231114da09aff91b37810b9d0e955..HEAD -- src-tauri/src/

# Myna IBus injector + GNOME Shell extension changes
git diff e517860821734616443f99fbbf3ef4626ac4cedc..HEAD -- client/ extensions/myna-shell/
```

- **Drop-in syncs (verbatim upstream):** `catalog/catalog.json`, `catalog/mod.rs`, `audio_toolkit/*`, `engine_supervisor/*`, `llm_client.rs`, `managers/gguf_meta.rs`, `managers/transcription/{chunked,job,policy}.rs`, `language_detection/{detector,speech}.rs`, `inject/{text_input,mock}.rs`, and `extensions/untype-shell/{announcer,dockStrutsConsumer,mutterCompat,registration,respawn}.js`.
- **Shim-only syncs (97-99.8% match):** `managers/{model,transcription,audio,transcription_jobs,model_capabilities}.rs`, `managers/model/download.rs`, `managers/transcription/live.rs`, `actions.rs`, `transcription_coordinator.rs`, `inject/{ibus,lazy}.rs` (preserve `crate::context::` imports and Untype hooks).
- **Manual merge hotspots:** `settings.rs`, `managers/history.rs` (FTS5/tags/analytics/raw-preserve edit), `audio_feedback.rs` (`RecordingPlayer`), `inject/clipboard.rs` (IBus routing + `auto_leading_space`), `overlay.rs`, and `crates/untype-gtk/` (native GTK4/libadwaita UI).
