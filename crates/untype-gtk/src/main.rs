//! Untype — Native GTK4 + libadwaita Linux offline speech-to-text application.

mod cli;
mod tray;
mod ui;

use clap::Parser;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use untype_core::audio_toolkit;
use untype_core::dbus;
use untype_core::logging;
use untype_core::managers::transcription;
use untype_core::UntypeCore;

use crate::cli::CliArgs;
use crate::tray::TrayController;
use crate::ui::window::MainWindow;

const APP_ID: &str = "dev.untype.Untype";
const STYLE_CSS: &str = include_str!("style.css");

fn main() {
    // 1. CRITICAL: handle `--transcribe-worker` child subprocess before CLI or GTK init!
    if untype_core::engine_supervisor::is_worker_invocation() {
        std::process::exit(untype_core::engine_supervisor::run_worker());
    }

    let args = CliArgs::parse();

    // 2. Fast-path D-Bus forwarding for CLI shortcut triggers when Untype is already running
    //    (skips GTK/libadwaita initialization completely for ~3ms toggle latency).
    if args.toggle_transcription || args.toggle_post_process || args.cancel {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        if rt.block_on(dbus::is_instance_running()) {
            let method = cli_dbus_method(&args);
            if let Err(e) = rt.block_on(dbus::call_running_instance(method)) {
                eprintln!("Untype D-Bus call failed: {e}");
                std::process::exit(1);
            }
            return;
        }
    }

    // 3. Logging setup
    let log_level = if args.debug {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    };
    logging::init_logging(log_level);

    // 4. Headless CLI utilities (--list-models, --list-devices, --transcribe-file)
    if args.list_models || args.list_devices || args.transcribe_file.is_some() {
        if let Err(e) = run_headless_cli(&args) {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
        return;
    }

    // 5. Atomic single-instance ownership via GApplication (`dev.untype.Untype` on D-Bus).
    //    Calling `app.register()` BEFORE `UntypeCore::init()` guarantees that at most one
    //    process ever initializes managers, claims `dev.untype.Dictation`, or spawns a tray icon.
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .build();

    if let Err(e) = app.register(gio::Cancellable::NONE) {
        eprintln!("Failed to register Untype application instance: {e}");
        std::process::exit(1);
    }

    if app.is_remote() {
        // Another primary instance is already running.
        if args.toggle_transcription || args.toggle_post_process || args.cancel {
            // Primary may still be mid-startup initializing `dev.untype.Dictation`; retry briefly.
            let method = cli_dbus_method(&args);
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            if let Err(e) = rt.block_on(call_running_with_retry(method)) {
                eprintln!("Untype D-Bus call failed: {e}");
                std::process::exit(1);
            }
        } else if (!args.start_hidden && !args.autostart) || args.show {
            // Focus/show the existing primary window via standard GApplication activation.
            app.activate();
        }
        return;
    }

    // 6. Primary instance only: initialize core engine, SQLite, D-Bus server, and SIGUSR2 handler
    let core = match UntypeCore::init() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Failed to initialize Untype core: {e}");
            std::process::exit(1);
        }
    };
    if args.debug {
        core.update_settings(|s| s.debug_mode = true);
    }
    untype_core::autostart::migrate_legacy_entry();
    core.start_background_services();

    // Preload active speech model in background if already downloaded
    {
        let tm = core.transcription_manager.clone();
        let selected = core.settings().selected_model;
        if !selected.is_empty() {
            std::thread::spawn(move || {
                tm.initiate_model_load(false);
            });
        }
    }

    let args_rc = Rc::new(args);
    let main_win: Rc<RefCell<Option<MainWindow>>> = Rc::new(RefCell::new(None));
    let tray_holder: Rc<RefCell<Option<TrayController>>> = Rc::new(RefCell::new(None));
    let hud_child: Rc<RefCell<Option<std::process::Child>>> = Rc::new(RefCell::new(None));
    let hold_guard: Rc<RefCell<Option<gio::ApplicationHoldGuard>>> = Rc::new(RefCell::new(None));

    // On non-GNOME Wayland compositors (KDE Plasma Wayland, Hyprland, Sway, Niri,
    // COSMIC), spawn `untype-hud --host layer-shell` automatically so the overlay
    // works without requiring `untype-shell`. On GNOME Wayland, `untype-shell`
    // owns launching `untype-hud` via `Meta.WaylandClient`.
    if untype_core::utils::is_wayland() && !untype_core::utils::is_gnome_wayland() {
        *hud_child.borrow_mut() = spawn_layer_shell_hud();
    }

    {
        let core_c = core.clone();
        let args_c = args_rc.clone();
        let main_win_c = main_win.clone();
        let tray_c = tray_holder.clone();
        let hold_c = hold_guard.clone();

        app.connect_activate(move |app| {
            // Subsequent remote `activate` calls simply raise the existing window.
            if let Some(ref existing) = *main_win_c.borrow() {
                existing.window.set_visible(true);
                existing.window.present();
                return;
            }

            // Load app CSS once on initial startup
            load_css();

            // Hold application alive when the window is closed to tray/background
            if hold_c.borrow().is_none() {
                *hold_c.borrow_mut() = Some(app.hold());
            }

            // Spawn ksni StatusNotifierItem tray unless disabled
            let tray = if !args_c.no_tray && core_c.settings().show_tray_icon {
                let core_show = core_c.clone();
                let (quit_tx, quit_rx) = async_channel::bounded::<()>(1);
                let app_q = app.clone();
                glib::spawn_future_local(async move {
                    if quit_rx.recv().await.is_ok() {
                        app_q.quit();
                    }
                });
                let ctrl = TrayController::spawn(
                    core_c.clone(),
                    Arc::new(move || {
                        let _ = untype_core::Emitter::emit(&core_show.app, "show-main-window", ());
                    }),
                    Arc::new(move || {
                        let _ = quit_tx.try_send(());
                    }),
                );
                *tray_c.borrow_mut() = Some(ctrl.clone());
                Some(ctrl)
            } else {
                None
            };

            let mw = MainWindow::new(app, core_c.clone(), tray);
            if should_present_on_launch(&args_c, core_c.settings().start_hidden) {
                mw.window.present();
                mw.maybe_open_onboarding();
            }

            // If launched cold with --toggle-transcription / --toggle-post-process, trigger now
            if args_c.toggle_transcription {
                core_c.toggle_dictation(false);
            } else if args_c.toggle_post_process {
                core_c.toggle_dictation(true);
            }

            *main_win_c.borrow_mut() = Some(mw);
        });
    }

    {
        let tray_c = tray_holder.clone();
        let hud_c = hud_child.clone();
        app.connect_shutdown(move |_| {
            if let Some(ref tray) = *tray_c.borrow() {
                tray.shutdown();
            }
            if let Some(mut child) = hud_c.borrow_mut().take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        });
    }

    // Pass empty argv to GTK because clap already parsed our CLI flags
    let exit_code = app.run_with_args::<&str>(&[]);
    std::process::exit(exit_code.into());
}

fn should_present_on_launch(args: &CliArgs, start_hidden_setting: bool) -> bool {
    if args.show {
        return true;
    }
    if args.start_hidden || args.toggle_transcription || args.toggle_post_process || args.cancel {
        return false;
    }
    if args.autostart && start_hidden_setting {
        return false;
    }
    true
}

fn cli_dbus_method(args: &CliArgs) -> &'static str {
    if args.cancel {
        "Cancel"
    } else if args.toggle_post_process {
        "TogglePostProcess"
    } else if args.toggle_transcription {
        "Toggle"
    } else {
        "ShowWindow"
    }
}

async fn call_running_with_retry(method: &str) -> Result<(), String> {
    let mut last_err = String::new();
    for _ in 0..40 {
        match dbus::call_running_instance(method).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e;
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
    }
    Err(last_err)
}

fn spawn_layer_shell_hud() -> Option<std::process::Child> {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("untype-hud")))
        .filter(|p| p.exists());
    let mut cmd = if let Some(bin) = sibling {
        std::process::Command::new(bin)
    } else {
        std::process::Command::new("untype-hud")
    };
    cmd.args(["--host", "layer-shell"]);
    match cmd.spawn() {
        Ok(child) => {
            log::info!("Spawned layer-shell untype-hud (pid {})", child.id());
            Some(child)
        }
        Err(e) => {
            log::warn!("Could not launch untype-hud for layer-shell session: {e}");
            None
        }
    }
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(STYLE_CSS);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn run_headless_cli(args: &CliArgs) -> anyhow::Result<()> {
    let core = UntypeCore::init()?;

    if args.list_models {
        let models = core.model_manager.get_available_models();
        if args.json {
            println!("{}", serde_json::to_string_pretty(&models)?);
        } else {
            let selected = core.settings().selected_model;
            for m in models {
                let status = if m.id == selected && m.is_downloaded {
                    "[active]"
                } else if m.is_downloaded {
                    "[downloaded]"
                } else {
                    "[available]"
                };
                println!("{:<14} {:<44} {} ({} MB)", status, m.id, m.name, m.size_mb);
            }
        }
        return Ok(());
    }

    if args.list_devices {
        let devices = transcription::describe_compute_devices(&core.transcription_manager)?;
        if args.json {
            println!("{}", serde_json::to_string_pretty(&devices)?);
        } else {
            for d in devices {
                println!("{d}");
            }
        }
        return Ok(());
    }

    if let Some(ref path) = args.transcribe_file {
        let model_id = args
            .model
            .clone()
            .unwrap_or_else(|| core.settings().selected_model);
        anyhow::ensure!(
            !model_id.is_empty(),
            "No model selected. Pass --model <id> or select one in Untype."
        );
        core.transcription_manager.load_model(&model_id)?;
        let samples = audio_toolkit::decode_audio_file(path)?;
        let text = core.transcription_manager.transcribe(samples)?;
        if args.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "file": path,
                    "model": model_id,
                    "text": text,
                }))?
            );
        } else {
            println!("{text}");
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_launch_always_presents_even_when_start_hidden_enabled() {
        let manual = CliArgs::default();
        assert!(should_present_on_launch(&manual, false));
        assert!(should_present_on_launch(&manual, true));
    }

    #[test]
    fn autostart_honors_start_hidden_setting() {
        let login = CliArgs {
            autostart: true,
            ..Default::default()
        };
        assert!(should_present_on_launch(&login, false));
        assert!(!should_present_on_launch(&login, true));
    }

    #[test]
    fn explicit_flags_and_cold_hotkey_behave_predictably() {
        let hidden = CliArgs {
            start_hidden: true,
            ..Default::default()
        };
        assert!(!should_present_on_launch(&hidden, false));

        let cold_toggle = CliArgs {
            toggle_transcription: true,
            ..Default::default()
        };
        assert!(!should_present_on_launch(&cold_toggle, false));

        let forced_show = CliArgs {
            autostart: true,
            start_hidden: true,
            show: true,
            ..Default::default()
        };
        assert!(should_present_on_launch(&forced_show, true));
    }
}
