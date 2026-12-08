//! What Properties (Alt+Enter, #74) shows of an item and the two attributes it changes: Read-only
//! and Hidden (PRD «ფაილური ოპერაციები» → «ცვლილება»).
//!
//! [`details`] reads an item's attributes, size and times as its folder records them
//! (`GetFileAttributesExW`): no file is opened, so a cloud-only OneDrive file stays in the cloud.
//! [`set_attributes`] changes Read-only and Hidden on exactly the item it is given, never on what a
//! folder holds, and keeps every other attribute as it is (Archive, System, OneDrive's pinned and
//! unpinned). A folder's Read-only attribute isn't a write lock to Windows: the Shell reads it as
//! "this folder is customized" (its `desktop.ini`), so Jerry leaves it alone on folders, as
//! Explorer's own checkbox does.
//!
//! Everything here is blocking IO: run it on a background thread.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use specta::Type;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_READONLY, FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesExW,
    GetFileExInfoStandard, SetFileAttributesW, WIN32_FILE_ATTRIBUTE_DATA,
};
use windows::core::PCWSTR;

use crate::error::{ErrorCode, JerryError};
use crate::file_id::{FileId, file_id};
use crate::listing::list_error;

/// An item as its folder records it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Details {
    /// `FILE_ATTRIBUTE_*`.
    pub attributes: u32,
    /// In bytes; 0 for a folder.
    pub size: u64,
    /// FILETIME, as the listing keeps times.
    pub created: u64,
    pub modified: u64,
}

impl Details {
    pub fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }
}

/// The item at `path` (a long path, as core keeps them), without opening it: a link's own
/// attributes and times, not those of what it points to. Fails with `NotFound`, `AccessDenied`
/// or `DeviceGone`.
pub fn details(path: &Path) -> Result<Details, JerryError> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    // SAFETY: `wide` is NUL-terminated and outlives the call; `data` is the
    // WIN32_FILE_ATTRIBUTE_DATA that GetFileExInfoStandard fills.
    unsafe {
        GetFileAttributesExW(
            PCWSTR(wide.as_ptr()),
            GetFileExInfoStandard,
            (&raw mut data).cast(),
        )
    }
    .map_err(|error| list_error(&error, path))?;
    Ok(Details {
        attributes: data.dwFileAttributes,
        size: (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
        created: filetime(data.ftCreationTime),
        modified: filetime(data.ftLastWriteTime),
    })
}

fn filetime(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// Read-only and Hidden to turn on (`true`) or off (`false`); `None` leaves one as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AttributeChange {
    /// Files only: a folder's Read-only attribute stays as it is.
    pub read_only: Option<bool>,
    pub hidden: Option<bool>,
}

impl AttributeChange {
    /// `attributes` with this change made, for an item that is a folder or not. Only Read-only
    /// and Hidden can differ from `attributes`.
    pub fn apply(self, attributes: u32) -> u32 {
        let folder = attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        let mut changed = attributes;
        if let (Some(on), false) = (self.read_only, folder) {
            changed = with(changed, FILE_ATTRIBUTE_READONLY.0, on);
        }
        if let Some(on) = self.hidden {
            changed = with(changed, FILE_ATTRIBUTE_HIDDEN.0, on);
        }
        changed
    }
}

fn with(attributes: u32, bit: u32, on: bool) -> u32 {
    if on {
        attributes | bit
    } else {
        attributes & !bit
    }
}

/// An item whose attributes [`set_attributes`] changed: what it had and has now, and what Undo
/// (#56) needs to know it is still the same item, unchanged (data safety rule 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributesChanged {
    /// The item, as a long path.
    pub path: PathBuf,
    /// The item's own identity (a link's, not what it leads to). `None` if the file system gave
    /// none: Undo then can't tell it is still the same item, and leaves it.
    pub file_id: Option<FileId>,
    /// In bytes, as [`details`] read it before the change; 0 for a folder.
    pub size: u64,
    /// FILETIME, as [`details`] read it before the change. Setting attributes keeps the modified
    /// time, so an item whose time differs later was written to since.
    pub modified: u64,
    pub before: u32,
    pub after: u32,
}

/// Turns Read-only and Hidden on or off for the item at `path` (a long path), as `change` says,
/// and nothing else: not what a folder holds, not its other attributes. Returns what changed, with
/// the item's identity, size and modified time from before the change, or `None` when the item
/// already was as asked. Fails with why the item couldn't be read or changed (`NotFound`,
/// `AccessDenied`, `InUse`, `DeviceGone`).
pub fn set_attributes(
    path: &Path,
    change: AttributeChange,
) -> Result<Option<AttributesChanged>, JerryError> {
    let item = details(path)?;
    let before = item.attributes;
    let after = change.apply(before);
    if after == before {
        return Ok(None);
    }
    let file_id = match file_id(path, false) {
        Ok(id) => Some(id),
        Err(error) => {
            tracing::warn!(code = ?error.code, "no file ID; Undo will leave this change");
            None
        }
    };
    write_attributes(path, after)?;
    tracing::info!(before, after, "attributes changed");
    Ok(Some(AttributesChanged {
        path: path.to_owned(),
        file_id,
        size: item.size,
        modified: item.modified,
        before,
        after,
    }))
}

/// Sets the attributes of the item at `path` to `attributes`, as `GetFileAttributesExW` reported
/// them with Read-only or Hidden changed. Windows ignores the bits it doesn't set this way
/// (Directory, Reparse point, Compressed).
fn write_attributes(path: &Path, attributes: u32) -> Result<(), JerryError> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // No attribute at all is written as Normal.
    let attributes = if attributes == 0 {
        FILE_ATTRIBUTE_NORMAL.0
    } else {
        attributes
    };
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(attributes)) }
        .map_err(|error| JerryError::new(ErrorCode::from_hresult(error.code())).at(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: u32 = FILE_ATTRIBUTE_DIRECTORY.0;
    const READ_ONLY: u32 = FILE_ATTRIBUTE_READONLY.0;
    const HIDDEN: u32 = FILE_ATTRIBUTE_HIDDEN.0;
    /// Archive, and OneDrive's "always keep on this device".
    const OTHERS: u32 = 0x20 | 0x8_0000;

    #[test]
    fn a_change_touches_only_read_only_and_hidden() {
        let both = AttributeChange {
            read_only: Some(true),
            hidden: Some(true),
        };
        assert_eq!(both.apply(OTHERS), OTHERS | READ_ONLY | HIDDEN);
        let off = AttributeChange {
            read_only: Some(false),
            hidden: Some(false),
        };
        assert_eq!(off.apply(OTHERS | READ_ONLY | HIDDEN), OTHERS);
        let hidden_only = AttributeChange {
            read_only: None,
            hidden: Some(true),
        };
        assert_eq!(hidden_only.apply(READ_ONLY), READ_ONLY | HIDDEN);
        assert_eq!(AttributeChange::default().apply(OTHERS), OTHERS);
    }

    #[test]
    fn a_folder_keeps_its_read_only_attribute() {
        let change = AttributeChange {
            read_only: Some(false),
            hidden: Some(true),
        };
        assert_eq!(
            change.apply(FOLDER | READ_ONLY),
            FOLDER | READ_ONLY | HIDDEN
        );
        let on = AttributeChange {
            read_only: Some(true),
            hidden: None,
        };
        assert_eq!(on.apply(FOLDER), FOLDER);
    }
}
