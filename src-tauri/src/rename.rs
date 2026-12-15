//! Naming entries of an open listing (#36): `create_folder` makes a new folder in the listing's
//! folder (Ctrl+Shift+N), `create_file` a new file (Ctrl+Alt+N, #55), `rename` gives an entry a new
//! name (F2). The UI checks names as the user types (`src/features/rename/name.ts`); core checks
//! them again before anything is named (`jerry_core::name`). The listing's watcher shows the
//! result, and Undo takes it back (`history.rs`).

use jerry_core::create::{create_file as make_file, create_folder as make_folder};
use jerry_core::history::{History, Kind, Print, Steps};
use jerry_core::rename::rename as rename_path;
use jerry_core::{ErrorCode, JerryError};
use tauri::{AppHandle, Manager};

use crate::delete::Deleting;
use crate::history::record_new_file;
use crate::jobs;
use crate::listing::Listings;

/// Makes a folder named `name` in the folder of listing `listing`, or `name (2)`, `name (3)`…
/// when that name is taken, as Explorer does. Returns the name it got, so the UI can find the
/// new entry and open its name for editing. Fails with `InvalidName` for a name Windows doesn't
/// allow, with `NotFound` for a closed listing, and with the folder's path when Windows refuses
/// (`AccessDenied`, `NotFound` for a folder that is gone).
#[tauri::command]
#[specta::specta]
pub async fn create_folder(
    app: AppHandle,
    listing: u32,
    name: String,
) -> Result<String, JerryError> {
    let listings = app.state::<Listings>().inner().clone();
    let history = app.state::<History>().inner().clone();
    jobs::background("create folder", move || {
        new_folder(&listings, &history, listing, &name)
    })
    .await
}

/// Makes a file named `name` in the folder of listing `listing`: an empty document Word or Excel
/// opens for `.docx` and `.xlsx`, an empty file for any other extension. A name that is taken gets a
/// number, `name (2).ext`; nothing is ever replaced. Returns the name it got, and fails as
/// `create_folder` does.
#[tauri::command]
#[specta::specta]
pub async fn create_file(app: AppHandle, listing: u32, name: String) -> Result<String, JerryError> {
    let listings = app.state::<Listings>().inner().clone();
    let history = app.state::<History>().inner().clone();
    jobs::background("create file", move || {
        new_file(&listings, &history, listing, &name)
    })
    .await
}

/// Renames entry `entry` of listing `listing` to `name`, in the same folder. A change of case
/// only works too. Fails with `InvalidName` for a name Windows doesn't allow (no path) or another
/// item there has (its path), never replacing it; with `InUse` (naming the program that holds
/// it, when Windows knows) or `AccessDenied` when Windows refuses; with `NotFound` when the entry
/// is gone.
#[tauri::command]
#[specta::specta]
pub async fn rename(
    app: AppHandle,
    listing: u32,
    entry: u32,
    name: String,
) -> Result<(), JerryError> {
    let listings = app.state::<Listings>().inner().clone();
    let history = app.state::<History>().inner().clone();
    let deleting = app.state::<Deleting>().inner().clone();
    jobs::background("rename", move || {
        rename_entry(&listings, &history, listing, entry, &name).map_err(|mut error| {
            deleting.name_holders([&mut error]);
            error
        })
    })
    .await
}

fn new_folder(
    listings: &Listings,
    history: &History,
    listing: u32,
    name: &str,
) -> Result<String, JerryError> {
    let folder = listings
        .folder(listing)
        .ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
    let created = make_folder(&folder, name)?;
    tracing::info!("folder created");
    let path = folder.join(&created);
    let mut steps = Steps::new();
    steps.made_folder(&path, None, false);
    history.record(Kind::NewFolder, &path, None, steps);
    Ok(created)
}

fn new_file(
    listings: &Listings,
    history: &History,
    listing: u32,
    name: &str,
) -> Result<String, JerryError> {
    let folder = listings
        .folder(listing)
        .ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
    let created = make_file(&folder, name)?;
    tracing::info!("file created");
    record_new_file(history, &folder.join(&created));
    Ok(created)
}

fn rename_entry(
    listings: &Listings,
    history: &History,
    listing: u32,
    entry: u32,
    name: &str,
) -> Result<(), JerryError> {
    let (path, _, _) = listings
        .entry(listing, entry)
        .ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
    let print = Print::of(&path);
    let renamed = rename_path(&path, name)?;
    tracing::info!("renamed");
    // Search results don't watch their folders: they follow Jerry's own renames.
    listings.results_renamed(&path, &renamed);
    if renamed.as_os_str() != path.as_os_str() {
        let mut steps = Steps::new();
        steps.moved(&path, print, &renamed);
        history.record(Kind::Rename, &path, Some(&renamed), steps);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use jerry_core::history::{Direction, UndoResult};
    use jerry_core::sort::Sort;

    use super::*;
    use crate::history::test_history;

    /// Opens `folder` as a listing and waits until it has `count` entries.
    fn open(listings: &Listings, folder: &Path, count: u32) -> u32 {
        let id = listings
            .prestart(1, folder, Sort::default())
            .expect("starts");
        let started = Instant::now();
        while listings.entry(id, count - 1).is_none() {
            assert!(started.elapsed() < Duration::from_secs(10), "listed");
            std::thread::sleep(Duration::from_millis(10));
        }
        id
    }

    #[test]
    fn names_entries_of_an_open_listing() {
        let dir = tempfile::tempdir().expect("temp folder");
        std::fs::write(dir.path().join("ნახაზი.dwg"), b"x").expect("write");
        let listings = Listings::default();
        let history = test_history();
        let listing = open(&listings, dir.path(), 1);

        assert_eq!(
            new_folder(&listings, &history, listing, "New folder").as_deref(),
            Ok("New folder")
        );
        assert_eq!(
            new_folder(&listings, &history, listing, "New folder").as_deref(),
            Ok("New folder (2)")
        );
        assert_eq!(
            new_file(&listings, &history, listing, "ნახაზი.dwg").as_deref(),
            Ok("ნახაზი (2).dwg")
        );
        rename_entry(&listings, &history, listing, 0, "Ნახაზი v2.dwg").expect("renames");
        assert!(dir.path().join("Ნახაზი v2.dwg").exists());

        let invalid = rename_entry(&listings, &history, listing, 0, "a?b").expect_err("invalid");
        assert_eq!(invalid.code, ErrorCode::InvalidName);
        let gone = rename_entry(&listings, &history, listing, 99, "x").expect_err("no such entry");
        assert_eq!(gone.code, ErrorCode::NotFound);
        let closed =
            new_folder(&listings, &history, listing + 1, "x").expect_err("no such listing");
        assert_eq!(closed.code, ErrorCode::NotFound);
        let closed =
            new_file(&listings, &history, listing + 1, "x.txt").expect_err("no such listing");
        assert_eq!(closed.code, ErrorCode::NotFound);

        // Each of the four can be undone, and what failed isn't on the list.
        let kinds: Vec<Kind> = history.entries().iter().map(|entry| entry.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::NewFolder,
                Kind::NewFolder,
                Kind::NewFile,
                Kind::Rename
            ]
        );
        for _ in kinds {
            let undone = history.undo(Direction::Undo, None, false, |_, _| {});
            assert!(
                matches!(&undone, UndoResult::Done { undone } if undone.skipped == 0),
                "{undone:?}"
            );
        }
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("the folder")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(names, ["ნახაზი.dwg"]);
    }
}
