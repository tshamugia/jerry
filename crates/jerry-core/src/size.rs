//! Calculate size (PRD «დალაგება და სვეტები», Tech PRD «Listing»): what a folder holds, counted
//! on request and never on its own, since a big tree takes a while.
//!
//! The walk is the search's (#65): every folder is one task on the search's own rayon pool, read
//! with `FindFirstFileExW` as the listing reads it, so sizes come with the directory read and no
//! file is opened (a OneDrive file that lives only in the cloud counts with its size and isn't
//! downloaded). Everything is counted, hidden and system items too, as Explorer counts them.
//! Links inside (symbolic links, junctions, mount points) count as themselves and aren't entered:
//! what they point to is counted where it lives, and a link back up the tree can't loop. An item
//! the user picked is entered even if it is a link: they asked for it.
//!
//! A folder inside that can't be read (no permission, gone meanwhile) counts as skipped; only an
//! item itself failing fails that item. Everything here is blocking IO: run it on a background
//! thread.

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rayon::Scope;
use serde::Serialize;
use specta::Type;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW};

use crate::attributes::details;
use crate::error::{ErrorCode, JerryError};
use crate::listing::{find_data_name, list_error};
use crate::path::long_path;
use crate::search::{in_scope, is_link, join, read_folder};

/// How often [`calculate_size`] reports what it has counted so far: at most ten times a second.
pub const SIZE_PROGRESS: Duration = Duration::from_millis(100);

/// A folder's task adds what it counted to the item's total once per this many entries, so a
/// folder of 100 000 files shows progress while it is read.
const FLUSH_EVERY: u64 = 1024;

/// What an item holds: for a folder everything in it, through every subfolder but not through
/// links; for a file the file itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Size {
    /// The files' size, in bytes.
    #[specta(type = f64)]
    pub bytes: u64,
    /// Files, links to files included.
    #[specta(type = f64)]
    pub files: u64,
    /// Folders inside, links to folders included; not the folder itself.
    #[specta(type = f64)]
    pub folders: u64,
    /// Folders inside that couldn't be read (no permission, gone meanwhile): what they hold
    /// isn't counted, so the size is at least this.
    #[specta(type = f64)]
    pub skipped: u64,
}

impl Size {
    /// `self` and `other` together.
    #[must_use]
    pub fn plus(self, other: Self) -> Self {
        Self {
            bytes: self.bytes + other.bytes,
            files: self.files + other.files,
            folders: self.folders + other.folders,
            skipped: self.skipped + other.skipped,
        }
    }
}

/// Counts what each of `paths` holds (files, folders and bytes), all of them at once on the
/// search's pool. `progress` gets every item's count so far, in the order of `paths`, every
/// [`SIZE_PROGRESS`] while the count goes on. Returns one result per path once every folder is
/// read: the item's [`Size`], or why the item itself couldn't be read (`NotFound`,
/// `AccessDenied`, `DeviceGone`). Fails only with [`ErrorCode::Cancelled`], once `cancel` is set.
/// Blocking IO: call it on a background thread.
pub fn calculate_size(
    paths: &[PathBuf],
    cancel: &AtomicBool,
    mut progress: impl FnMut(&[Size]),
) -> Result<Vec<Result<Size, JerryError>>, JerryError> {
    let started = Instant::now();
    let sizer = Sizer {
        counts: paths.iter().map(|_| Count::default()).collect(),
        failed: paths.iter().map(|_| Mutex::new(None)).collect(),
        cancel,
    };
    // Each item: a folder to walk (as a wide long path), or a file already counted.
    let mut roots = Vec::new();
    for (item, path) in paths.iter().enumerate() {
        match root(path) {
            Ok(Root::Folder(folder)) => roots.push((item, folder)),
            Ok(Root::File(bytes)) => sizer.counts[item].add(bytes, 1, 0),
            Err(error) => sizer.fail(item, error),
        }
    }

    let (sender, done) = mpsc::channel::<()>();
    let sizer = &sizer;
    in_scope(|scope| {
        for (item, folder) in roots {
            let sender = sender.clone();
            scope.spawn(move |scope| sizer.walk(scope, item, folder, &sender, true));
        }
        drop(sender);
        // Every task holds a sender; the last one gone means every folder is read.
        while let Ok(()) | Err(RecvTimeoutError::Timeout) = done.recv_timeout(SIZE_PROGRESS) {
            if sizer.cancelled() {
                break;
            }
            progress(&sizer.sizes());
        }
    });
    if sizer.cancelled() {
        return Err(JerryError::new(ErrorCode::Cancelled));
    }
    let sizes = sizer.sizes();
    tracing::debug!(
        items = paths.len(),
        files = sizes.iter().map(|size| size.files).sum::<u64>(),
        ms = started.elapsed().as_secs_f64() * 1000.0,
        "sizes calculated"
    );
    Ok(sizes
        .into_iter()
        .zip(&sizer.failed)
        .map(|(size, failed)| match lock(failed).take() {
            Some(error) => Err(error),
            None => Ok(size),
        })
        .collect())
}

/// An item the user picked: a folder to walk, or a file and its size.
enum Root {
    Folder(Arc<[u16]>),
    File(u64),
}

fn root(path: &Path) -> Result<Root, JerryError> {
    let path = long_path(path)?;
    // Read without opening it: a cloud-only file stays in the cloud.
    let details = details(&path)?;
    if details.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
        Ok(Root::Folder(path.as_os_str().encode_wide().collect()))
    } else {
        Ok(Root::File(details.size))
    }
}

/// One item's count, which its folder tasks add to.
#[derive(Default)]
struct Count {
    bytes: AtomicU64,
    files: AtomicU64,
    folders: AtomicU64,
    skipped: AtomicU64,
}

impl Count {
    fn add(&self, bytes: u64, files: u64, folders: u64) {
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        self.files.fetch_add(files, Ordering::Relaxed);
        self.folders.fetch_add(folders, Ordering::Relaxed);
    }

    fn size(&self) -> Size {
        Size {
            bytes: self.bytes.load(Ordering::Relaxed),
            files: self.files.load(Ordering::Relaxed),
            folders: self.folders.load(Ordering::Relaxed),
            skipped: self.skipped.load(Ordering::Relaxed),
        }
    }
}

/// What every folder task shares.
struct Sizer<'a> {
    /// By item, in the order of the paths.
    counts: Vec<Count>,
    /// Why an item itself couldn't be read.
    failed: Vec<Mutex<Option<JerryError>>>,
    cancel: &'a AtomicBool,
}

impl Sizer<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn sizes(&self) -> Vec<Size> {
        self.counts.iter().map(Count::size).collect()
    }

    fn fail(&self, item: usize, error: JerryError) {
        lock(&self.failed[item]).get_or_insert(error);
    }

    /// Counts what `folder` (a folder of item `item`) holds, and spawns a task for every folder in
    /// it that isn't a link. `done` is dropped once the folder is read.
    fn walk<'s>(
        &'s self,
        scope: &Scope<'s>,
        item: usize,
        folder: Arc<[u16]>,
        done: &Sender<()>,
        root: bool,
    ) {
        if self.cancelled() {
            return;
        }
        let count = &self.counts[item];
        let (mut bytes, mut files, mut folders, mut seen) = (0_u64, 0_u64, 0_u64, 0_u64);
        let read = read_folder(&folder, |data| {
            if self.cancelled() {
                return ControlFlow::Break(());
            }
            if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                folders += 1;
                if !is_link(data) {
                    let inner = join(&folder, find_data_name(data));
                    let done = done.clone();
                    scope.spawn(move |scope| self.walk(scope, item, inner, &done, false));
                }
            } else {
                files += 1;
                bytes += file_size(data);
            }
            seen += 1;
            if seen % FLUSH_EVERY == 0 {
                count.add(bytes, files, folders);
                (bytes, files, folders) = (0, 0, 0);
            }
            ControlFlow::Continue(())
        });
        count.add(bytes, files, folders);
        if let Err(error) = read {
            if root {
                let path = PathBuf::from(OsString::from_wide(&folder));
                self.fail(item, list_error(&error, &path));
            } else {
                count.skipped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

fn file_size(data: &WIN32_FIND_DATAW) -> u64 {
    (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_add_up() {
        let one = Size {
            bytes: 10,
            files: 2,
            folders: 1,
            skipped: 0,
        };
        let two = Size {
            bytes: 5,
            files: 1,
            folders: 0,
            skipped: 1,
        };
        assert_eq!(
            one.plus(two),
            Size {
                bytes: 15,
                files: 3,
                folders: 1,
                skipped: 1
            }
        );
    }
}
