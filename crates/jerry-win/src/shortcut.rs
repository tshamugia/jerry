//! Shortcuts (`.lnk`), which a drop with Alt makes (PRD «Drag & Drop», #59). `jerry_core::shortcut`
//! names and saves them.

use std::path::Path;
use std::time::Duration;

use jerry_core::path::plain_path;
use jerry_core::{ErrorCode, JerryError};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistStream};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{Interface, PCWSTR};

use crate::data_object::Pidl;

/// How long the Shell may take for one shortcut before Jerry stops waiting.
pub const SHORTCUT_TIMEOUT: Duration = Duration::from_secs(10);

/// What a shortcut to `target` (core's, `\\?\` long paths welcome) holds: the bytes of its `.lnk`
/// file. A program starts in its own folder, as from Explorer's shortcuts. `NotFound` for a target
/// that is gone.
///
/// Runs on a Shell pool thread (an STA).
pub fn shortcut_to(target: &Path) -> Result<Vec<u8>, JerryError> {
    let plain = plain_path(target);
    let item =
        Pidl::from_path(&plain).ok_or_else(|| JerryError::new(ErrorCode::NotFound).at(target))?;
    // SAFETY: creating the Shell's in-process link object on an STA thread.
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }?;
    // SAFETY: `item` is a valid absolute ID list that outlives the call; the link copies it.
    unsafe { link.SetIDList(item.as_ptr()) }?;
    if plain.is_file()
        && let Some(folder) = plain.parent()
    {
        let folder = wide(folder);
        // SAFETY: `folder` is NUL-terminated and outlives the call.
        if let Err(error) = unsafe { link.SetWorkingDirectory(PCWSTR(folder.as_ptr())) } {
            // A folder longer than MAX_PATH: the shortcut works without it.
            tracing::debug!(%error, "a shortcut without its start folder");
        }
    }
    // SAFETY: a stream in memory of its own, which goes with the stream.
    let stream = unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true) }?;
    // SAFETY: both are live objects of this thread.
    unsafe { link.cast::<IPersistStream>()?.Save(&stream, true) }?;
    let mut written = 0;
    // SAFETY: a valid out pointer; moving by 0 from the current position only reads it.
    unsafe {
        stream.Seek(
            0,
            windows::Win32::System::Com::STREAM_SEEK_CUR,
            Some(&mut written),
        )
    }?;
    // SAFETY: the stream was made on global memory, which it keeps until it is dropped.
    let memory = unsafe { GetHGlobalFromStream(&stream) }?;
    // SAFETY: the stream's own memory, valid while `stream` lives.
    let size = unsafe { GlobalSize(memory) }.min(usize::try_from(written).unwrap_or(0));
    // SAFETY: as above; null means it can't be locked.
    let bytes = unsafe { GlobalLock(memory) }.cast::<u8>();
    if bytes.is_null() || size == 0 {
        return Err(JerryError::internal());
    }
    // SAFETY: the locked block holds at least `size` bytes, and nothing writes to it.
    let content = unsafe { std::slice::from_raw_parts(bytes, size) }.to_vec();
    // SAFETY: balances the lock above. It "fails" with no error once the count is 0.
    let _ = unsafe { GlobalUnlock(memory) };
    Ok(content)
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    use jerry_core::path::long_path;
    use jerry_core::shortcut::save_shortcut;
    use windows::Win32::System::Com::{IPersistFile, STGM_READ};
    use windows::Win32::UI::Shell::SLGP_RAWPATH;

    use super::*;
    use crate::data_object::tests::{files, long_file, sta, temp};

    /// Where the `.lnk` at `path` points, as the Shell reads it.
    fn target_of(path: &Path) -> PathBuf {
        // SAFETY: the Shell's link object on this STA thread, loading a file that exists.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let file = wide(&plain_path(path));
            link.cast::<IPersistFile>()
                .unwrap()
                .Load(PCWSTR(file.as_ptr()), STGM_READ)
                .unwrap();
            let mut target = [0u16; 1024];
            link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                .unwrap();
            let len = target.iter().position(|&unit| unit == 0).unwrap();
            PathBuf::from(OsString::from_wide(&target[..len]))
        }
    }

    #[test]
    fn a_saved_shortcut_leads_to_its_file_or_folder() {
        sta();
        let (_dir, dir) = temp();
        let file = files(&dir, &["ნახაზი — სართული 1.dwg"]).remove(0);
        let folder = dir.join("არქივი");
        std::fs::create_dir(&folder).unwrap();
        for target in [&file, &folder] {
            let long = long_path(target).unwrap();
            let content = shortcut_to(&long).unwrap();
            let saved = save_shortcut(
                &long_path(&folder).unwrap(),
                target.file_name().unwrap(),
                &content,
            )
            .unwrap();
            assert_eq!(&target_of(&saved), target);
        }
    }

    #[test]
    fn a_target_that_is_gone_is_not_found() {
        sta();
        let (_dir, dir) = temp();
        let gone = long_path(&dir.join("gone.txt")).unwrap();
        let error = shortcut_to(&gone).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.path.as_deref(), Some(gone.as_path()));
    }

    /// Paths longer than MAX_PATH have shortcuts too (the Shell parses them without `\\?\`).
    #[test]
    fn a_long_path_gets_a_shortcut() {
        sta();
        let (_dir, dir) = temp();
        let long = long_path(&long_file(&dir)).unwrap();
        assert!(!shortcut_to(&long).unwrap().is_empty());
    }
}
