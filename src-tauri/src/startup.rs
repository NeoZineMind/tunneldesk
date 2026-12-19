#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::fs;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::PathBuf;
#[cfg(target_os = "windows")]
use std::process::Command;
#[cfg(target_os = "windows")]
use std::sync::Mutex;

use crate::error::{AppError, AppResult};
#[cfg(any(target_os = "windows", target_os = "linux"))]
use crate::model::APP_NAME;

pub fn set_launch_at_login(enabled: bool) -> AppResult<()> {
    #[cfg(target_os = "windows")]
    let _guard = WINDOWS_STARTUP_LOCK
        .lock()
        .map_err(|_| AppError::Message(String::from("Windows startup lock poisoned")))?;
    platform_set_launch_at_login(enabled)
}

#[cfg(feature = "tauri-ui")]
pub fn launch_at_login_enabled() -> bool {
    launch_at_login_enabled_checked().unwrap_or(false)
}

pub fn launch_at_login_enabled_checked() -> AppResult<bool> {
    #[cfg(target_os = "windows")]
    {
        let _guard = WINDOWS_STARTUP_LOCK
            .lock()
            .map_err(|_| AppError::Message(String::from("Windows startup lock poisoned")))?;
        crate::windows_startup::enabled_checked(&std::env::current_exe()?)
    }
    #[cfg(not(target_os = "windows"))]
    Ok(platform_launch_at_login_enabled())
}

#[cfg(target_os = "windows")]
static WINDOWS_STARTUP_LOCK: Mutex<()> = Mutex::new(());
#[cfg(target_os = "windows")]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(target_os = "macos")]
const MACOS_LAUNCH_AGENT_ID: &str = "com.tunneldesk.app";

#[cfg(target_os = "windows")]
fn windows_registry_command() -> Command {
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let mut command = Command::new("reg.exe");
    // Capturing stdout does not prevent a console window in a Windows GUI app.
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(target_os = "windows")]
fn platform_set_launch_at_login(enabled: bool) -> AppResult<()> {
    if enabled {
        enable_windows_launch_at_login()
    } else {
        disable_windows_launch_at_login()
    }
}

#[cfg(target_os = "windows")]
fn enable_windows_launch_at_login() -> AppResult<()> {
    let exe = std::env::current_exe()?;
    // Register successfully before removing the old startup entry. An elevated
    // interactive task uses this user's session and never stores a password.
    crate::windows_startup::set_enabled(true, &exe)?;
    remove_legacy_windows_launch_at_login(&exe)
}

#[cfg(target_os = "windows")]
fn disable_windows_launch_at_login() -> AppResult<()> {
    let exe = std::env::current_exe()?;
    crate::windows_startup::set_enabled(false, &exe)?;
    remove_legacy_windows_launch_at_login(&exe)
}

#[cfg(target_os = "windows")]
#[cfg(feature = "tauri-ui")]
pub fn migrate_windows_launch_at_login() -> AppResult<()> {
    let _guard = WINDOWS_STARTUP_LOCK
        .lock()
        .map_err(|_| AppError::Message(String::from("Windows startup lock poisoned")))?;
    let exe = std::env::current_exe()?;
    if windows_registry_run_value().is_some_and(|value| legacy_run_entry_matches(&value, &exe)) {
        enable_windows_launch_at_login()?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn legacy_run_entry_matches(value: &str, exe: &std::path::Path) -> bool {
    let expected = exe.to_string_lossy();
    value.trim().eq_ignore_ascii_case(&expected)
        || value
            .trim()
            .eq_ignore_ascii_case(&format!("\"{expected}\""))
}

#[cfg(target_os = "windows")]
fn remove_legacy_windows_launch_at_login(exe: &std::path::Path) -> AppResult<()> {
    if !windows_registry_run_value().is_some_and(|value| legacy_run_entry_matches(&value, exe)) {
        return Ok(());
    }
    let output = windows_registry_command()
        .args(["delete", RUN_KEY, "/v", APP_NAME, "/f"])
        .output()?;
    ensure_windows_reg_success(output)
}

#[cfg(target_os = "windows")]
fn windows_registry_run_value() -> Option<String> {
    let output = windows_registry_command()
        .args(["query", RUN_KEY, "/v", APP_NAME])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout.lines().find_map(|line| {
        if !line.contains(APP_NAME) {
            return None;
        }
        let marker = "REG_SZ";
        let index = line.find(marker)?;
        Some(line[index + marker.len()..].trim().to_string())
    })
}

#[cfg(target_os = "windows")]
fn ensure_windows_reg_success(output: std::process::Output) -> AppResult<()> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let message = if stderr.is_empty() { stdout } else { stderr };
    Err(AppError::Message(if message.is_empty() {
        String::from("Failed to update Windows startup registry")
    } else {
        message
    }))
}

#[cfg(target_os = "linux")]
fn platform_set_launch_at_login(enabled: bool) -> AppResult<()> {
    let desktop_file = linux_autostart_file()?;
    if !enabled {
        if desktop_file.exists() {
            fs::remove_file(desktop_file)?;
        }
        return Ok(());
    }

    if let Some(parent) = desktop_file.parent() {
        fs::create_dir_all(parent)?;
    }
    let exe = std::env::current_exe()?;
    let content = format!(
        "[Desktop Entry]\nType=Application\nName={APP_NAME}\nExec={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        linux_desktop_exec(&exe)
    );
    fs::write(desktop_file, content)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn platform_launch_at_login_enabled() -> bool {
    let Ok(desktop_file) = linux_autostart_file() else {
        return false;
    };
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let expected = exe.to_string_lossy().to_string();
    fs::read_to_string(desktop_file)
        .map(|content| content.contains(&expected))
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn linux_autostart_file() -> AppResult<PathBuf> {
    let config_home = if let Ok(value) = std::env::var("XDG_CONFIG_HOME") {
        PathBuf::from(value)
    } else {
        let home = std::env::var("HOME")
            .map_err(|_| AppError::Message(String::from("HOME is not set")))?;
        PathBuf::from(home).join(".config")
    };
    Ok(config_home
        .join("autostart")
        .join(format!("{APP_NAME}.desktop")))
}

#[cfg(target_os = "linux")]
fn linux_desktop_exec(path: &Path) -> String {
    let escaped = path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{escaped}\"")
}

#[cfg(target_os = "macos")]
fn platform_set_launch_at_login(enabled: bool) -> AppResult<()> {
    let launch_agent = macos_launch_agent_file()?;
    if !enabled {
        if launch_agent.exists() {
            fs::remove_file(launch_agent)?;
        }
        return Ok(());
    }

    if let Some(parent) = launch_agent.parent() {
        fs::create_dir_all(parent)?;
    }
    let exe = std::env::current_exe()?;
    let exe_path = exe.to_string_lossy().to_string();
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#,
        MACOS_LAUNCH_AGENT_ID,
        macos_plist_escape(&exe_path)
    );
    fs::write(launch_agent, content)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn platform_launch_at_login_enabled() -> bool {
    let Ok(launch_agent) = macos_launch_agent_file() else {
        return false;
    };
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let expected = macos_plist_escape(&exe.to_string_lossy());
    fs::read_to_string(launch_agent)
        .map(|content| content.contains(MACOS_LAUNCH_AGENT_ID) && content.contains(&expected))
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn macos_launch_agent_file() -> AppResult<PathBuf> {
    let home =
        std::env::var("HOME").map_err(|_| AppError::Message(String::from("HOME is not set")))?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{MACOS_LAUNCH_AGENT_ID}.plist")))
}

#[cfg(target_os = "macos")]
fn macos_plist_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn platform_set_launch_at_login(_enabled: bool) -> AppResult<()> {
    Err(AppError::Message(String::from(
        "Launch at login is not supported on this platform",
    )))
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn platform_launch_at_login_enabled() -> bool {
    false
}

#[cfg(all(test, target_os = "windows"))]
mod windows_tests {
    use super::*;

    #[test]
    fn migration_only_matches_the_current_executable() {
        let exe = std::path::Path::new(r"C:\Program Files\TunnelDesk\tunneldesk.exe");
        assert!(legacy_run_entry_matches(
            r#""C:\Program Files\TunnelDesk\tunneldesk.exe""#,
            exe
        ));
        assert!(legacy_run_entry_matches(
            r#""c:\program files\tunneldesk\tunneldesk.exe""#,
            exe
        ));
        assert!(!legacy_run_entry_matches(
            r#""C:\Program Files\TunnelDesk\tunneldesk.exe" --other"#,
            exe
        ));
        assert!(!legacy_run_entry_matches(
            r#""C:\other\tunneldesk.exe""#,
            exe
        ));
    }
}
