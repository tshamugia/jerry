//! Making new items in a folder (PRD «შექმნა», #36, #55): a new folder, named as Explorer names
//! them, and a new file, empty or with what it starts with. Nothing there is ever replaced: a name
//! that is taken gets a number.
//!
//! Blocking IO: run it on a background thread.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN};

use crate::error::{ErrorCode, JerryError};
use crate::name::check_name;
use crate::transfer::conflict::kept_names;
use crate::transfer::copy::{PART_NAMES, discard, part_name, set_attributes, take_name};

/// How far the number after a taken name goes: `New folder (9999)`.
const MAX_NUMBER: u32 = 9_999;

/// Documents their program can't open empty: what a new one starts as, by its extension.
/// `templates/build.mjs` makes them.
const TEMPLATES: [(&str, &[u8]); 2] = [
    ("docx", include_bytes!("../templates/empty.docx")),
    ("xlsx", include_bytes!("../templates/empty.xlsx")),
];

/// Makes a folder named `name` in `folder` (a long path, as core keeps them), or `name (2)`,
/// `name (3)`… when an item there has the name, as Explorer does. Returns the name it got.
/// Fails with [`ErrorCode::InvalidName`] for a name that breaks a naming rule, and with the
/// folder's path for anything Windows refuses there ([`ErrorCode::AccessDenied`],
/// [`ErrorCode::NotFound`] for a folder that is gone).
pub fn create_folder(folder: &Path, name: &str) -> Result<String, JerryError> {
    check_name(name).map_err(|_| JerryError::new(ErrorCode::InvalidName))?;
    for number in 1..=MAX_NUMBER {
        let candidate = if number == 1 {
            name.to_owned()
        } else {
            format!("{name} ({number})")
        };
        // The number can make a long name too long.
        check_name(&candidate).map_err(|_| JerryError::new(ErrorCode::InvalidName))?;
        match std::fs::create_dir(folder.join(&candidate)) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(JerryError::from(error).at(folder)),
        }
    }
    Err(JerryError::new(ErrorCode::InvalidName).at(folder))
}

/// Makes a file named `name` in `folder` (a long path): an empty document for `.docx` and `.xlsx`,
/// which Word and Excel open, and an empty file for any other extension. A name that is taken gets
/// a number, as Keep both gives it: `name (2).ext`. Returns the name it got, and fails as
/// [`create_folder`] does.
pub fn create_file(folder: &Path, name: &str) -> Result<String, JerryError> {
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    let content = TEMPLATES
        .iter()
        .find(|(kind, _)| extension.eq_ignore_ascii_case(kind))
        .map_or(&[][..], |(_, content)| content);
    create_file_with(folder, name, content)
}

/// [`create_file`] with `content` in the file: what Paste as writes. The file is written under a
/// temporary name and gets its own only once it is complete and on the disk (data safety rule 2).
pub fn create_file_with(folder: &Path, name: &str, content: &[u8]) -> Result<String, JerryError> {
    check_name(name).map_err(|_| JerryError::new(ErrorCode::InvalidName))?;
    let target = folder.join(name);
    let names = std::iter::once(target.clone()).chain(kept_names(&target, false));
    let made = if content.is_empty() {
        // Nothing to write, so nothing can be half-written: straight under its name.
        first_free(names, folder, |candidate| {
            create_new(candidate, FILE_ATTRIBUTE_ARCHIVE.0).map(drop)
        })?
    } else {
        let part = write_part(&target, folder, content)?;
        first_free(names, folder, |candidate| take_name(&part, candidate))
            .inspect_err(|_| discard(&part))?
    };
    made.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .ok_or_else(JerryError::internal)
}

/// The first of `names` that `make` gets. A name that is taken is passed over; any other failure
/// is the folder's.
fn first_free(
    names: impl Iterator<Item = PathBuf>,
    folder: &Path,
    mut make: impl FnMut(&Path) -> Result<(), JerryError>,
) -> Result<PathBuf, JerryError> {
    for candidate in names {
        match make(&candidate) {
            Ok(()) => return Ok(candidate),
            // Taken, and not a name this file system refuses.
            Err(error)
                if error.code == ErrorCode::InvalidName && candidate.symlink_metadata().is_ok() => {
            }
            Err(error) => return Err(error.at(folder)),
        }
    }
    Err(JerryError::new(ErrorCode::InvalidName).at(folder))
}

/// Creates the file at `path` with `attributes`; [`ErrorCode::InvalidName`] when the name is taken.
fn create_new(path: &Path, attributes: u32) -> Result<std::fs::File, JerryError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .attributes(attributes)
        .open(path)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                JerryError::new(ErrorCode::InvalidName)
            } else {
                JerryError::from(error)
            }
        })
}

/// Writes `content` to a hidden temporary file next to `target`, ready to take its name. Nothing
/// stays behind if it fails.
fn write_part(target: &Path, folder: &Path, content: &[u8]) -> Result<PathBuf, JerryError> {
    // A temporary name that is taken isn't this file's to touch (data safety rule 7).
    let names = (0..PART_NAMES).map(|attempt| part_name(target, attempt));
    let mut file = None;
    let part = first_free(names, folder, |candidate| {
        file = Some(create_new(candidate, FILE_ATTRIBUTE_HIDDEN.0)?);
        Ok(())
    })?;
    let mut file = file.ok_or_else(JerryError::internal)?;
    let written = file.write_all(content).and_then(|()| file.sync_all());
    drop(file);
    written
        .map_err(JerryError::from)
        .and_then(|()| set_attributes(&part, FILE_ATTRIBUTE_ARCHIVE.0))
        .map_err(|error| {
            discard(&part);
            error.at(folder)
        })?;
    Ok(part)
}
