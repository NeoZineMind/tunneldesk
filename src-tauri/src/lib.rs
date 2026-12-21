mod commands;
mod config;
mod credential;
mod error;
mod health;
mod host_key;
mod hosts;
pub mod hosts_core;
mod listener_diagnostics;
mod log_reader;
mod metrics;
mod model;
mod monitor;
#[cfg(target_os = "linux")]
mod privileged_hosts;
mod profile_start;
mod profile_transfer;
mod single_instance;
mod startup;
mod state;
mod tunnel;
mod validation;
#[cfg(target_os = "windows")]
mod windows_startup;
#[cfg(windows)]
mod windows_tray;

#[cfg(feature = "tauri-ui")]
mod tauri_app;
#[cfg(feature = "tauri-ui")]
pub use tauri_app::run;
#[cfg(feature = "cpui-ui")]
mod cpui_app;
#[cfg(feature = "cpui-ui")]
pub use cpui_app::run as run_cpui;

fn init_logging() {
    let logs_dir = config::logs_dir().unwrap_or_else(|_| std::env::temp_dir().join("TunnelDesk"));
    let file_appender = tracing_appender::rolling::daily(logs_dir, "tunneldesk.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    std::mem::forget(guard);

    let subscriber = tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .finish();

    let _ = tracing::subscriber::set_global_default(subscriber);
}
