use std::io::{self, Cursor};
use windows_sys::Win32::{
    System::Registry::{RegNotifyChangeKeyValue, REG_NOTIFY_CHANGE_LAST_SET},
    UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON},
};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

// Windows lets the taskbar and application windows use different themes.
pub fn dark_taskbar() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(PERSONALIZE)
        .and_then(|key| key.get_value::<u32, _>("SystemUsesLightTheme"))
        .ok()
        == Some(0)
}

pub fn watch_theme(mut dark: bool, changed: impl Fn(bool) + Send + 'static) {
    // The tray lives for the lifetime of the application. Block on notifications
    // off the UI thread, including while the main window is hidden.
    let result = std::thread::Builder::new()
        .name("tray-theme".into())
        .spawn(move || {
            let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(PERSONALIZE) else {
                return;
            };
            loop {
                let next = dark_taskbar();
                if next != dark {
                    changed(next);
                    dark = next;
                }
                // SAFETY: The key stays open during this synchronous wait. No event
                // handle is required in synchronous mode.
                let status = unsafe {
                    RegNotifyChangeKeyValue(
                        key.raw_handle(),
                        0,
                        REG_NOTIFY_CHANGE_LAST_SET,
                        std::ptr::null_mut(),
                        0,
                    )
                };
                if status != 0 {
                    tracing::warn!("Taskbar theme notifications unavailable: {status}");
                    break;
                }
            }
        });
    if let Err(error) = result {
        tracing::warn!("Could not watch taskbar theme: {error}");
    }
}

fn frame(dark: bool, size: u32) -> io::Result<ico::IconImage> {
    let bytes: &[u8] = if dark {
        include_bytes!("../icons/tray-icon-dark.ico")
    } else {
        include_bytes!("../icons/tray-icon.ico")
    };
    let icons = ico::IconDir::read(Cursor::new(bytes))?;
    icons
        .entries()
        .iter()
        .min_by_key(|entry| entry.width().abs_diff(size))
        .ok_or_else(|| io::Error::other("empty tray icon"))?
        .decode()
}

pub fn image(dark: bool) -> io::Result<ico::IconImage> {
    // SAFETY: This read-only system metric takes no pointers.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
    frame(dark, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_frames_match_the_taskbar_size_and_theme() {
        for size in [16, 20, 24, 28, 32, 36, 40, 48, 64, 96, 128, 256] {
            let light = frame(false, size).unwrap();
            let dark = frame(true, size).unwrap();
            for icon in [&light, &dark] {
                assert_eq!((icon.width(), icon.height()), (size, size));
                assert_eq!(icon.rgba_data()[3], 0, "expected a transparent corner");
            }
            // Sample the solid T stem, away from the arrow and antialiased edges.
            let stem = ((size / 3 * size + size * 7 / 16) * 4) as usize;
            assert!(light.rgba_data()[stem] < 60);
            assert!(dark.rgba_data()[stem] > 120);
        }
    }
}
