use super::*;
use state::AppState;
#[cfg(not(all(target_os = "linux", target_arch = "x86")))]
use tauri::menu::{Menu, MenuItem};
#[cfg(not(all(target_os = "linux", target_arch = "x86")))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Listener, Manager, RunEvent};

pub fn run() {
    if single_instance::notify_existing_instance() {
        return;
    }

    init_logging();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState::default())
        .setup(|app| {
            setup_tray(app)?;
            single_instance::start_wake_listener({
                let handle = app.handle().clone();
                move || single_instance::show_main_window(&handle)
            });
            let startup_handle = app.handle().clone();

            #[cfg(target_os = "windows")]
            tauri::async_runtime::spawn_blocking(|| {
                if let Err(error) = startup::migrate_windows_launch_at_login() {
                    tracing::warn!("Failed to migrate Windows launch at login: {error}");
                }
            });

            let settings = config::load_settings().unwrap_or_default();
            monitor::configure(&settings.behavior);
            tauri::async_runtime::spawn(monitor::run(app.handle().clone()));
            if settings.behavior.start_minimized {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
            if settings.behavior.auto_repair_on_start || settings.behavior.auto_start_profile {
                tauri::async_runtime::spawn(async move {
                    let state = startup_handle.state::<AppState>();
                    if settings.behavior.auto_repair_on_start {
                        let _operation = state.operation.lock().await;
                        let running = state
                            .tunnels
                            .lock()
                            .map(|tunnels| !tunnels.is_empty())
                            .unwrap_or(true);
                        let result = if running {
                            Ok(Ok(()))
                        } else {
                            tauri::async_runtime::spawn_blocking(|| {
                                if hosts::can_write_hosts() {
                                    hosts::remove_block_without_elevation().map(|_| ())
                                } else {
                                    Ok(())
                                }
                            })
                            .await
                        };
                        if let Err(error) = result.unwrap_or_else(|error| {
                            Err(error::AppError::Message(error.to_string()))
                        }) {
                            tracing::warn!("Startup hosts repair failed: {error}");
                        }
                    }
                    if settings.behavior.auto_start_profile {
                        if let Err(error) = commands::start_profile_for_state(state.inner()).await {
                            tracing::error!("Failed to auto start profile: {error}");
                        }
                        let _ = startup_handle.emit("autostart-finished", ());
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::load_settings,
            commands::launch_at_login_enabled,
            commands::save_settings,
            commands::set_launch_at_login,
            commands::load_profiles,
            commands::save_profiles,
            commands::list_config_backups,
            commands::restore_config_backup,
            commands::delete_config_backup,
            commands::export_profiles,
            commands::preview_profiles_import,
            commands::apply_profiles_import,
            commands::save_tunnel_password,
            commands::delete_tunnel_password,
            commands::has_tunnel_password,
            commands::review_host_key,
            commands::test_ssh,
            commands::start_profile,
            commands::check_profile_start,
            listener_diagnostics::check_local_listener,
            listener_diagnostics::suggest_local_port,
            commands::retry_skipped_services,
            commands::stop_profile,
            commands::get_status,
            commands::live_services,
            monitor::network_restored,
            commands::test_service,
            commands::repair_hosts,
            commands::read_logs,
            commands::open_log_dir
        ])
        .build(tauri::generate_context!())
        .expect("failed to build TunnelDesk")
        .run(|_app_handle, event| {
            if let RunEvent::ExitRequested { .. } = event {
                tracing::info!("TunnelDesk exiting");
            }
        });
}

#[cfg(windows)]
fn tray_icon(dark: bool) -> tauri::Result<tauri::image::Image<'static>> {
    let image = windows_tray::image(dark)?;
    let (w, h) = (image.width(), image.height());
    Ok(tauri::image::Image::new_owned(image.into_rgba_data(), w, h))
}

#[cfg(not(any(windows, all(target_os = "linux", target_arch = "x86"))))]
fn tray_icon(dark: bool) -> tauri::Result<tauri::image::Image<'static>> {
    Ok(if dark {
        tauri::include_image!("icons/tray-icon-dark.png")
    } else {
        tauri::include_image!("icons/tray-icon.png")
    })
}

#[cfg(not(all(target_os = "linux", target_arch = "x86")))]
fn setup_tray(app: &mut tauri::App) -> tauri::Result<()> {
    let exit_handle = app.handle().clone();
    app.listen("app-exit-confirmed", move |_| exit_app(&exit_handle));
    let show = MenuItem::with_id(app, "show", "打开 TunnelDesk", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let app_handle = app.handle().clone();
    #[cfg(windows)]
    let dark = windows_tray::dark_taskbar();
    #[cfg(not(windows))]
    let window = app.get_webview_window("main");
    #[cfg(not(windows))]
    let dark = matches!(
        window.as_ref().and_then(|w| w.theme().ok()),
        Some(tauri::Theme::Dark)
    );

    let tray = TrayIconBuilder::new()
        .menu(&menu)
        .icon(tray_icon(dark)?)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "show" => {
                single_instance::show_main_window(app);
            }
            "quit" => {
                single_instance::show_main_window(app);
                if let Err(error) = app.emit("app-exit-requested", ()) {
                    tracing::warn!("Failed to request exit confirmation: {error}");
                }
            }
            _ => {}
        })
        .on_tray_icon_event(move |_tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                single_instance::show_main_window(&app_handle);
            }
        })
        .build(app)?;

    let update_icon = move |next| {
        if let Err(error) = tray_icon(next).and_then(|icon| tray.set_icon(Some(icon))) {
            tracing::warn!("Could not update tray icon: {error}");
        }
    };
    #[cfg(windows)]
    windows_tray::watch_theme(dark, update_icon);
    #[cfg(not(windows))]
    if let Some(window) = window {
        window.on_window_event(move |event| {
            if let tauri::WindowEvent::ThemeChanged(theme) = event {
                update_icon(*theme == tauri::Theme::Dark);
            }
        });
    }

    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86"))]
fn setup_tray(_app: &mut tauri::App) -> tauri::Result<()> {
    Ok(())
}

fn exit_app(app: &tauri::AppHandle) {
    let settings = config::load_settings().unwrap_or_default();
    if settings.behavior.cleanup_on_exit {
        if hosts::can_write_hosts() {
            if let Err(error) = hosts::remove_block_without_elevation() {
                tracing::warn!("Failed to clean hosts on exit: {error}");
            }
        } else {
            tracing::info!("Skipped hosts cleanup on exit; direct hosts access is unavailable");
        }
    }
    app.exit(0);
}
