//! Shell commands on what the lists show: opening files in their programs, showing them in
//! Explorer, opening a terminal in a folder and copying a folder's path. Paths come from core (an
//! entry of an open listing, a folder token), never from the UI's text.

use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use jerry_core::path::plain_path;
use jerry_core::{ErrorCode, JerryError};
use tauri::{AppHandle, Manager, WebviewWindow};

use crate::jobs;
use crate::listing::Listings;
use crate::title_bar::hwnd;

/// How long `open_entries` waits for the files to start opening. A program that answers by DDE
/// (AutoCAD with a DWG, say) can take longer; it goes on opening, and the command returns.
const OPEN_WAIT: Duration = Duration::from_secs(5);

/// `FILE_ATTRIBUTE_DIRECTORY`.
const DIRECTORY: u32 = 0x10;

/// Opens entries `entries` of listing `listing` in their programs, as Explorer does (Enter, a
/// double click): the default verb, with Windows' own messages ("How do you want to open this
/// file?", an error box) over this window. Folders open in Jerry, so they are skipped here.
/// Fails with the first file's error, or `NotFound` for an entry or listing that is gone; a
/// prompt the user cancelled isn't an error.
#[tauri::command]
#[specta::specta]
pub async fn open_entries(
    app: AppHandle,
    window: WebviewWindow,
    listing: u32,
    entries: Vec<u32>,
) -> Result<(), JerryError> {
    let listings = app.state::<Listings>().inner().clone();
    let mut files = Vec::with_capacity(entries.len());
    for entry in entries {
        let (path, attributes, _) = listings
            .entry(listing, entry)
            .ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
        if attributes & DIRECTORY == 0 {
            files.push(path);
        }
    }
    if files.is_empty() {
        return Ok(());
    }
    let owner = hwnd(&window).ok();
    jobs::background("open files", move || {
        match jerry_win::open::open_files(owner, files).recv_timeout(OPEN_WAIT) {
            Ok(outcome) => outcome,
            Err(RecvTimeoutError::Timeout) => {
                tracing::info!("files still opening; not waiting");
                Ok(())
            }
            Err(RecvTimeoutError::Disconnected) => Err(JerryError::internal()),
        }
    })
    .await
}

/// Shows entries `entries` of listing `listing` selected in an Explorer window on the listing's
/// folder: the context menu's "Show in Explorer". Search results from several folders get a
/// window per folder. Waits for Explorer to take each, at most a few seconds. `NotFound` for an
/// entry or listing that is gone.
#[tauri::command]
#[specta::specta]
pub async fn show_in_explorer(
    app: AppHandle,
    listing: u32,
    entries: Vec<u32>,
) -> Result<(), JerryError> {
    let listings = app.state::<Listings>().inner().clone();
    let not_found = || JerryError::new(ErrorCode::NotFound);
    let items = entries
        .into_iter()
        .map(|entry| listings.entry(listing, entry).map(|(path, ..)| path))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(not_found)?;
    let groups = match listings.folder(listing) {
        Some(folder) => vec![(folder, items)],
        None => by_folder(items),
    };
    in_explorer(groups).await
}

/// Shows the folder listing `listing` shows, or couldn't read, selected in Explorer in the
/// folder above it; a drive root opens on its own. The next step where Jerry can't open a folder
/// ("You don't have permission to open this folder"): Explorer can ask Windows for access.
/// `NotFound` for a listing that is closed.
#[tauri::command]
#[specta::specta]
pub async fn listing_show_in_explorer(app: AppHandle, listing: u32) -> Result<(), JerryError> {
    let folder = app
        .state::<Listings>()
        .folder(listing)
        .ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
    reveal(folder).await
}

/// Shows `item` selected in an Explorer window on the folder it is in, or opens it where it is
/// in none (a drive root). Waits for Explorer a few seconds at most.
pub async fn reveal(item: PathBuf) -> Result<(), JerryError> {
    in_explorer(vec![placed(item)]).await
}

/// `item` as Explorer shows it: its folder, with it selected; a drive root, on its own.
fn placed(item: PathBuf) -> (PathBuf, Vec<PathBuf>) {
    match item.parent() {
        Some(folder) => (folder.to_path_buf(), vec![item]),
        None => (item, Vec::new()),
    }
}

/// An Explorer window on each folder of `groups`, with its items selected, one after another.
async fn in_explorer(groups: Vec<(PathBuf, Vec<PathBuf>)>) -> Result<(), JerryError> {
    jobs::background("show in Explorer", move || {
        for (folder, items) in groups {
            match jerry_win::open::show_in_explorer(folder, items).recv_timeout(OPEN_WAIT) {
                Ok(outcome) => outcome?,
                Err(RecvTimeoutError::Timeout) => {
                    tracing::info!("Explorer still opening; not waiting");
                }
                Err(RecvTimeoutError::Disconnected) => return Err(JerryError::internal()),
            }
        }
        Ok(())
    })
    .await
}

/// `items` grouped by the folder they are in, folders in the order their first item comes.
fn by_folder(items: Vec<PathBuf>) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let mut groups: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    for item in items {
        let Some(folder) = item.parent().map(Path::to_path_buf) else {
            continue;
        };
        match groups.iter_mut().find(|(each, _)| *each == folder) {
            Some((_, group)) => group.push(item),
            None => groups.push((folder, vec![item])),
        }
    }
    groups
}

/// Opens a terminal in the folder listing `listing` shows, or in its subfolder `entry`, or in
/// the folder of its file `entry` (search results have no folder of their own): Windows
/// Terminal, or Windows PowerShell where it isn't installed. `NotFound` for an entry or listing
/// that is gone.
#[tauri::command]
#[specta::specta]
pub async fn open_terminal(
    app: AppHandle,
    listing: u32,
    entry: Option<u32>,
) -> Result<(), JerryError> {
    let listings = app.state::<Listings>().inner().clone();
    let folder = match entry {
        None => listings.folder(listing),
        Some(entry) => match listings.entry(listing, entry) {
            Some((path, attributes, _)) if attributes & DIRECTORY != 0 => Some(path),
            Some((path, ..)) => path.parent().map(Path::to_path_buf),
            None => None,
        },
    }
    .ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
    jobs::background("open terminal", move || {
        jerry_win::open::open_terminal(&folder)
    })
    .await
}

/// Puts the path of folder token `folder` (`ListingOpened::folder`) on the clipboard as text,
/// exactly, without the `\\?\` prefix: a tab's "Copy path". `NotFound` for an unknown token.
#[tauri::command]
#[specta::specta]
pub async fn folder_copy_path(app: AppHandle, folder: u32) -> Result<(), JerryError> {
    let path = app
        .state::<Listings>()
        .folder_path(folder)
        .ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
    let text = plain_path(&path).into_os_string();
    jobs::on_main("copy path", move || jerry_win::clipboard::set_text(&text)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_shows_in_its_folder_and_a_drive_root_on_its_own() {
        let file = PathBuf::from(r"\\?\C:\Work\ნახაზი.dwg");
        assert_eq!(
            placed(file.clone()),
            (PathBuf::from(r"\\?\C:\Work"), vec![file])
        );
        let root = PathBuf::from(r"\\?\D:\");
        assert_eq!(placed(root.clone()), (root, Vec::new()));
        let share = PathBuf::from(r"\\?\UNC\server\share\");
        assert_eq!(placed(share.clone()), (share, Vec::new()));
    }
}
