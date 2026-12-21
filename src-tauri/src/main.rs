#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    #[cfg(feature = "tauri-ui")]
    tunneldesk_lib::run();
    #[cfg(not(feature = "tauri-ui"))]
    tunneldesk_lib::run_cpui().expect("TunnelDesk startup failed");
}
