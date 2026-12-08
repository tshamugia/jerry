//! An item's identity: its volume's serial number and its file ID, the same whatever path leads to
//! it and whatever it is renamed to. The search walker knows a folder it already walked by it (link
//! loops); Undo (#56) knows by it that an item is still the one it changed, not another that took
//! its name since (data safety rule 4).
//!
//! The item is opened for its attributes only (`FILE_READ_ATTRIBUTES`, sharing everything):
//! nothing is read from it, a cloud-only OneDrive file stays in the cloud, and a file another
//! program holds open still answers. Blocking IO: run it on a background thread.

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_ID_INFO, FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
};

use crate::error::JerryError;

/// `FILE_READ_ATTRIBUTES`: enough to ask an item for its file ID.
const FILE_READ_ATTRIBUTES: u32 = 0x80;

/// `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`: asking for an ID gets in no one's
/// way.
const SHARE_ALL: u32 = 0x7;

/// An item by its volume and file ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId {
    /// The volume's serial number.
    pub volume: u64,
    /// The 128-bit file ID, or the 64-bit file index where the file system has no 128-bit ones
    /// (FAT, some shares).
    pub id: u128,
}

/// The identity of the item at `path` (a long path): with `follow_links`, of what a link leads
/// to, else of the link itself. A folder works as well as a file.
pub fn file_id(path: &Path, follow_links: bool) -> Result<FileId, JerryError> {
    let mut flags = FILE_FLAG_BACKUP_SEMANTICS.0;
    if !follow_links {
        flags |= FILE_FLAG_OPEN_REPARSE_POINT.0;
    }
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(flags)
        .open(path)
        .map_err(|error| JerryError::from(error).at(path))?;
    let handle = HANDLE(file.as_raw_handle());
    let mut id = FILE_ID_INFO::default();
    // SAFETY: `handle` stays open while `file` lives; `id` is a FILE_ID_INFO of the size given.
    let by_id = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&raw mut id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if by_id.is_ok() {
        return Ok(FileId {
            volume: id.VolumeSerialNumber,
            id: u128::from_le_bytes(id.FileId.Identifier),
        });
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: as above; `info` is the structure the call fills.
    unsafe { GetFileInformationByHandle(handle, &mut info) }
        .map_err(|error| JerryError::from(error).at(path))?;
    Ok(FileId {
        volume: u64::from(info.dwVolumeSerialNumber),
        id: (u128::from(info.nFileIndexHigh) << 32) | u128::from(info.nFileIndexLow),
    })
}
