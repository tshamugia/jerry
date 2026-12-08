//! Which program has a file open, for an `InUse` error: "“plan.dwg” is open in AutoCAD"
//! (PRD «შეცდომები…», Tech PRD «გახსნა»). Windows' Restart Manager knows: a session registers the
//! file, and `RmGetList` lists the processes that hold it, each with its application's name.
//!
//! Restart Manager asks every process and service, which can take a while on a busy machine, so
//! callers run [`holder`] on a Shell pool with [`HOLDER_TIMEOUT`], off the main thread and tokio.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use jerry_core::JerryError;
use jerry_core::path::plain_path;
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows::core::{PCWSTR, PWSTR};

/// How long a caller waits for [`holder`] before it gives up and leaves the program unnamed.
pub const HOLDER_TIMEOUT: Duration = Duration::from_secs(2);

/// Most tries at `RmGetList` when processes come and go between its two calls.
const LIST_TRIES: usize = 3;

/// The name of the program that has `path` open, as Windows shows it ("Microsoft Word",
/// "AutoCAD Application"); the first of several. `Ok(None)` when nothing holds it any more, or
/// Windows doesn't know who does. A Restart Manager failure is an error.
pub fn holder(path: &Path) -> Result<Option<String>, JerryError> {
    let session = Session::start()?;
    // The prefix-less path: Restart Manager compares it with the names processes opened by.
    let name: Vec<u16> = plain_path(path)
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let files = [PCWSTR(name.as_ptr())];
    // SAFETY: a session we started; `files` holds a NUL-terminated name that outlives the call.
    check(unsafe { RmRegisterResources(session.0, Some(&files), None, None) })?;
    let holders = session.list()?;
    Ok(holders.iter().find_map(app_name))
}

/// A Restart Manager session, ended when dropped.
struct Session(u32);

impl Session {
    fn start() -> Result<Self, JerryError> {
        let mut handle = 0;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        // SAFETY: `handle` takes the session; `key` has the room the call needs (CCH_RM_SESSION_KEY + 1).
        check(unsafe { RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())) })?;
        Ok(Self(handle))
    }

    /// The processes that hold the registered files.
    fn list(&self) -> Result<Vec<RM_PROCESS_INFO>, JerryError> {
        let mut infos: Vec<RM_PROCESS_INFO> = Vec::new();
        for _ in 0..LIST_TRIES {
            let (mut needed, mut count, mut reasons) = (0u32, infos.len() as u32, 0u32);
            let buffer = (!infos.is_empty()).then_some(infos.as_mut_ptr());
            // SAFETY: a live session; `buffer` (when given) has room for `count` entries.
            let status =
                unsafe { RmGetList(self.0, &mut needed, &mut count, buffer, &mut reasons) };
            if status == ERROR_SUCCESS {
                infos.truncate(count as usize);
                return Ok(infos);
            }
            if status != ERROR_MORE_DATA {
                return Err(JerryError::from_win32(status.0));
            }
            infos = vec![RM_PROCESS_INFO::default(); needed as usize];
        }
        // Processes kept coming faster than the list: name none.
        Ok(Vec::new())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: a session we started, ended once.
        let _ = unsafe { RmEndSession(self.0) };
    }
}

/// A process's application name, when it has one.
fn app_name(info: &RM_PROCESS_INFO) -> Option<String> {
    let units = &info.strAppName;
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    let name = String::from_utf16_lossy(&units[..end]);
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn check(status: WIN32_ERROR) -> Result<(), JerryError> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(JerryError::from_win32(status.0))
    }
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    use jerry_core::path::long_path;

    use super::*;

    #[test]
    fn names_the_program_that_holds_a_file() {
        let dir = tempfile::tempdir().expect("temp folder");
        let file = dir.path().join("ნახაზი.dwg");
        std::fs::write(&file, b"drawing").expect("write");
        assert_eq!(holder(&file).expect("looked up"), None, "nothing holds it");

        // Held with no sharing, as AutoCAD holds a drawing: this test is the holder.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .expect("open");
        let long = long_path(&file).expect("long path");
        for path in [file.as_path(), long.as_path()] {
            let name = holder(path).expect("looked up");
            assert!(
                name.as_deref().is_some_and(|name| !name.is_empty()),
                "{path:?}: {name:?}"
            );
        }
        drop(held);
        assert_eq!(holder(&file).expect("looked up"), None, "let go");
    }

    #[test]
    fn a_missing_file_has_no_holder() {
        let dir = tempfile::tempdir().expect("temp folder");
        let missing = dir.path().join("აღარ არის.xlsx");
        assert_eq!(holder(&missing).expect("looked up"), None);
    }
}
