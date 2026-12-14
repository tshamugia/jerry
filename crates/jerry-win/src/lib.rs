//! Jerry's Windows integration: icons, thumbnails, Recycle Bin, clipboard, drag & drop,
//! context menu, OneDrive, drives, registry, toast and the program holding a file, plus the
//! Windows look the window follows (theme, accent, Mica) and the native half of its title bar
//! (caption-button hit-testing).
//!
//! This is the only crate that touches Shell, COM or OLE. OLE, clipboard, drag & drop and the
//! native context menu run on the main STA thread; other Shell calls run on the Shell pool with
//! timeouts, except opening files in their programs, which can take seconds and gets a thread of
//! its own ([`open`]), and Windows' notifications, which live on a thread of their own in the MTA
//! ([`toast`]).

pub mod appearance;
pub mod clipboard;
mod data_object;
pub mod devices;
pub mod drag;
pub mod drives;
pub mod drop;
pub mod folders;
pub mod holders;
pub mod icons;
pub mod main_thread;
pub mod open;
pub mod paste_as;
pub mod placement;
pub mod properties;
pub mod recycle;
pub mod shell_pool;
pub mod shortcut;
pub mod thumbnails;
pub mod title_bar;
pub mod toast;
mod wic;

use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

/// First Windows 11 build. Snap Layouts and Mica need it.
pub const WINDOWS_11_BUILD: u32 = 22_000;

/// The Windows build number (for example 26100), read with `RtlGetVersion`, which unlike
/// `GetVersionExW` doesn't depend on the calling executable's compatibility manifest.
/// Returns `None` if the call fails.
pub fn os_build() -> Option<u32> {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid, writable OSVERSIONINFOW with its size field set, as required.
    let status = unsafe { RtlGetVersion(&mut info) };
    status.is_ok().then_some(info.dwBuildNumber)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_build_is_windows_10_22h2_or_later() {
        // Windows 10 22H2 is build 19045; CI runners are newer.
        let build = os_build().expect("RtlGetVersion failed");
        assert!(build >= 19_045, "unexpected build {build}");
    }
}
