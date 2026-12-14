//! Saving the shortcuts (`.lnk`) a drop with Alt makes (PRD «Drag & Drop», #59). What is in one is
//! the Shell's (`jerry_win::shortcut`); its name and the safe way into the folder are here.
//!
//! Blocking IO: run it on a background thread.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW,
};
use windows::core::PCWSTR;

use crate::error::{ErrorCode, JerryError};
use crate::name::MAX_NAME_UNITS;
use crate::rename::{is_taken, move_file};

/// How far the number after a taken name goes.
const MAX_NUMBER: u32 = 9_999;

/// Saves `content`, a shortcut to a file or folder called `name`, in `folder` (a long path), and
/// returns where: `name.ext - Shortcut.lnk`, as Explorer names it, or the first free one of
/// `name.ext - Shortcut (2).lnk`… It is written hidden under a temporary name and gets its own once
/// it is complete, so it never replaces anything and never shows half-written (data safety rule 2).
/// Fails with the folder's path for anything Windows refuses there.
pub fn save_shortcut(folder: &Path, name: &OsStr, content: &[u8]) -> Result<PathBuf, JerryError> {
    let at_folder = |error: io::Error| JerryError::from(error).at(folder);
    let (part, file) = create_part(folder, name).map_err(at_folder)?;
    let saved = write(file, content)
        .map_err(at_folder)
        .and_then(|()| show(&part))
        .and_then(|()| give_name(folder, name, &part));
    if saved.is_err()
        && let Err(error) = std::fs::remove_file(&part)
    {
        tracing::warn!(%error, "a shortcut's temporary file stays");
    }
    saved
}

/// The new temporary file, hidden: `name.jerrypart`, with a number if one is there.
fn create_part(folder: &Path, name: &OsStr) -> io::Result<(PathBuf, File)> {
    let mut number = 1;
    loop {
        let ending = match number {
            1 => ".lnk.jerrypart".to_owned(),
            number => format!(".lnk.{number}.jerrypart"),
        };
        let part = folder.join(fitted(name, &ending));
        let created = OpenOptions::new()
            .write(true)
            .create_new(true)
            .attributes(FILE_ATTRIBUTE_HIDDEN.0)
            .open(&part);
        match created {
            Ok(file) => return Ok((part, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && number < MAX_NUMBER => {
                number += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

fn write(mut file: File, content: &[u8]) -> io::Result<()> {
    file.write_all(content)?;
    file.sync_all()
}

/// The finished file isn't hidden.
fn show(part: &Path) -> Result<(), JerryError> {
    let wide: Vec<u16> = part.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_ARCHIVE) }
        .map_err(|error| JerryError::from(error).at(part))
}

fn give_name(folder: &Path, name: &OsStr, part: &Path) -> Result<PathBuf, JerryError> {
    for candidate in names(name).take(MAX_NUMBER as usize) {
        let target = folder.join(candidate);
        match move_file(part, &target) {
            Ok(()) => return Ok(target),
            Err(error) if is_taken(&error) => {}
            Err(error) => return Err(JerryError::from(error).at(folder)),
        }
    }
    Err(JerryError::new(ErrorCode::InvalidName).at(folder))
}

/// The names a shortcut to `name` tries, in order.
fn names(name: &OsStr) -> impl Iterator<Item = OsString> + '_ {
    (1u32..).map(move |number| match number {
        1 => fitted(name, " - Shortcut.lnk"),
        number => fitted(name, &format!(" - Shortcut ({number}).lnk")),
    })
}

/// `name` and `ending` as one name, `name` cut short where it would be longer than a file system
/// takes.
fn fitted(name: &OsStr, ending: &str) -> OsString {
    let name: Vec<u16> = name.encode_wide().collect();
    let mut keep = name.len().min(MAX_NAME_UNITS.saturating_sub(ending.len()));
    // Not between the two halves of a surrogate pair.
    if name
        .get(keep)
        .is_some_and(|unit| (0xDC00..=0xDFFF).contains(unit))
    {
        keep = keep.saturating_sub(1);
    }
    let mut fitted = OsString::from_wide(&name[..keep]);
    fitted.push(ending);
    fitted
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::MetadataExt;

    use super::*;
    use crate::path::long_path;

    #[test]
    fn named_as_explorer_names_them() {
        let names: Vec<String> = names(OsStr::new("ნახაზი.dwg"))
            .take(3)
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "ნახაზი.dwg - Shortcut.lnk",
                "ნახაზი.dwg - Shortcut (2).lnk",
                "ნახაზი.dwg - Shortcut (3).lnk",
            ]
        );
        let long = fitted(OsStr::new(&"ა".repeat(250)), " - Shortcut.lnk");
        assert_eq!(long.encode_wide().count(), MAX_NAME_UNITS);
        assert!(long.to_string_lossy().ends_with(" - Shortcut.lnk"));
        // An emoji on the cut isn't halved.
        let emoji = format!("{}😀tail", "a".repeat(MAX_NAME_UNITS - 16));
        let cut = fitted(OsStr::new(&emoji), " - Shortcut.lnk");
        assert!(cut.to_str().is_some(), "still valid Unicode");
    }

    #[test]
    fn saved_complete_next_to_what_is_there() {
        let dir = tempfile::tempdir().expect("temp folder");
        let folder = long_path(&dir.path().join("მალსახმობები")).expect("long path");
        std::fs::create_dir(&folder).expect("mkdir");
        let name = OsStr::new("ნახაზი.dwg");

        let first = save_shortcut(&folder, name, b"one").expect("saved");
        let second = save_shortcut(&folder, name, b"two").expect("saved");
        assert_eq!(first, folder.join("ნახაზი.dwg - Shortcut.lnk"));
        assert_eq!(second, folder.join("ნახაზი.dwg - Shortcut (2).lnk"));
        assert_eq!(std::fs::read(&first).expect("reads"), b"one");
        assert_eq!(std::fs::read(&second).expect("reads"), b"two");
        let attributes = std::fs::metadata(&first)
            .expect("metadata")
            .file_attributes();
        assert_eq!(attributes & FILE_ATTRIBUTE_HIDDEN.0, 0);
        assert_eq!(std::fs::read_dir(&folder).expect("lists").count(), 2);
    }

    #[test]
    fn a_folder_that_is_gone_is_an_error_at_the_folder() {
        let dir = tempfile::tempdir().expect("temp folder");
        let gone = long_path(&dir.path().join("gone")).expect("long path");
        let error = save_shortcut(&gone, OsStr::new("a.txt"), b"x").expect_err("no folder");
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.path.as_deref(), Some(gone.as_path()));
    }
}
