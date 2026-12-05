# Untype

Untype is a native Linux offline speech-to-text dictation application built with Rust, GTK4, and libadwaita. It targets GNOME on Wayland and also supports KDE Plasma Wayland and wlroots-based compositors via `gtk4-layer-shell`.

## Screenshots

| General | Models |
| --- | --- |
| ![General](docs/screenshots/general.png) | ![Models](docs/screenshots/models.png) |

| Statistics | Live Overlay HUD |
| --- | --- |
| ![Statistics](docs/screenshots/statistics.png) | ![Live Overlay HUD](docs/screenshots/hud.png) |

## Features

- Runs Whisper, Parakeet, Nemotron, Canary, Moonshine, and other GGUF models locally via `transcribe-cpp` in a separate worker process, with selectable CPU or Vulkan GPU acceleration.
- Inserts text directly through IBus on GNOME Wayland without touching the clipboard, with fallback to `wl-clipboard`, `ydotool`, `dotool`, `wtype`, `kwtype`, and `xdotool`.
- Click-through floating overlay (`untype-hud`) with live streaming preview and waveform, hosted by `untype-shell` on GNOME Wayland or `gtk4-layer-shell` on KDE and wlroots compositors.
- SQLite FTS5 searchable history with tags, inline editing, audio playback, file transcription, and TXT/Markdown/JSON/CSV export.
- Custom vocabulary, text replacements, optional LLM post-processing, local usage statistics, silence auto-stop, and built-in diagnostics.

## Requirements

- Linux with GTK4 (`>= 4.14`), libadwaita (`>= 1.7`), `gtk4-layer-shell`, ALSA, OpenSSL, Rust toolchain, CMake, Clang, and `pkg-config`.
- For Vulkan GPU acceleration (default): `vulkan-headers`, `vulkan-icd-loader`, `shaderc`, `spirv-headers`, `glslang`.
- Optional fallback tools: `ibus`, `wl-clipboard`, `ydotool`, `dotool`, `wtype`, or `xdotool`.

**Arch Linux:**

```bash
sudo pacman -S gtk4 libadwaita gtk4-layer-shell alsa-lib openssl rust cmake clang pkgconf \
  vulkan-headers vulkan-icd-loader shaderc spirv-headers glslang
```

## Build and Install

```bash
make install-local
```

This builds `untype` and `untype-hud` in release mode and installs binaries, runtime libraries, assets, desktop files, and the GNOME Shell extension into `~/.local`.

To build without Vulkan (CPU-only):

```bash
cargo build --workspace --release --no-default-features
cargo build -p untype-hud --release
```

## Setup (GNOME Wayland)

1. **Enable the overlay extension** (log out and back in once after the first install so GNOME Shell loads it):
   ```bash
   gnome-extensions enable untype-shell@untype.dev
   ```
2. **Bind a global shortcut** in **GNOME Settings -> Keyboard -> View and Customize Shortcuts -> Custom Shortcuts**:
   - Command: `~/.local/bin/untype --toggle-transcription` (use your full path, e.g. `/home/<user>/.local/bin/untype --toggle-transcription`, or `untype --toggle-transcription` if `~/.local/bin` is on `PATH`).
   - Optional post-processing shortcut: `/home/<user>/.local/bin/untype --toggle-post-process`.
3. **Launch Untype** from your application launcher or run `~/.local/bin/untype`.

## Project Structure

- `crates/untype-core` - UI-free backend (audio capture, VAD, `transcribe-cpp` worker supervisor, model catalog, IBus/clipboard injection, SQLite history/analytics, D-Bus `dev.untype.Dictation` service).
- `crates/untype-gtk` - Native GTK4/libadwaita desktop application (`untype`) and StatusNotifierItem system tray.
- `crates/untype-hud` - Standalone floating overlay binary (`untype-hud`).
- `extensions/untype-shell` - Minimal GNOME Shell 46-51 overlay host extension (`untype-shell@untype.dev`).
- `packaging/arch` - Arch Linux `PKGBUILD`.

## Testing

```bash
cargo test --workspace
make test-extension
```

## Attribution

Untype builds directly upon and adapts work from the following open-source projects:

- [Handy](https://github.com/cjpais/Handy) (MIT) - Core transcription architecture, `transcribe-cpp` engine supervisor, model catalog, audio pipeline, and settings/history design.
- [Myna](https://github.com/canonical/myna) (AGPL-3.0-or-later) - GNOME Wayland overlay host extension (`myna-shell`), click-through HUD window patterns, and pure-Rust IBus text injector.
- [WhisPaste](https://github.com/whispaste/whispaste) (MIT) - Inspiration for local statistics, history search/tagging/export, text replacements, and diagnostics.

## License

Licensed under the [GNU Affero General Public License v3.0 or later](LICENSE) (`AGPL-3.0-or-later`).
