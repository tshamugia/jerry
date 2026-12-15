//! Undo and Redo in the app (#56): the commands `undo`, `redo` and `history_state`, and the events
//! `history:changed` and `history:undone` to every window. The history itself is
//! `jerry_core::history`; the Recycle Bin it sends copies to and takes deleted items out of is
//! `jerry_win::recycle`.
//!
//! What is recorded: transfers as they end (`transfers.rs`), Del (`delete.rs`), new folders, new
//! files and renames (`rename.rs`), Paste as (`clipboard.rs`), shortcuts from a drop (`drop.rs`),
//! Read-only and Hidden (`properties.rs`). A permanent delete isn't: nothing brings it back. What
//! Undo has to move back from another volume goes through the transfer queue.

use std::path::{Path, PathBuf};

use jerry_core::history::{
    Direction, History, HistoryState, Kind, Notice, Print, Reason, Step, Steps, Tools, UndoResult,
    Undone,
};
use jerry_core::{ErrorCode, JerryError};
use jerry_win::recycle::{Outcome, restore};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::delete::Deleting;
use crate::jobs;
use crate::listing::Listings;
use crate::transfers::Transfers;

/// Sent to every window when what Undo or Redo would take back changes. Keep the one with the
/// highest `generation`.
#[derive(Debug, Clone, Serialize, Type, Event)]
#[tauri_specta(event_name = "history:changed")]
pub struct HistoryChanged(pub HistoryState);

/// What an Undo or Redo did that went through the transfer queue, once that is done.
#[derive(Debug, Clone, Serialize, Type, Event)]
#[tauri_specta(event_name = "history:undone")]
pub struct HistoryUndone(pub Undone);

/// The app's history, empty. Before the transfer queue, which records in it.
pub fn start(app: &AppHandle) -> History {
    let handle = app.clone();
    let bin = RecycleBin(app.state::<Deleting>().inner().clone());
    History::new(bin, move |notice| announce(&handle, notice))
}

/// The Recycle Bin, on the delete commands' Shell pool.
struct RecycleBin(Deleting);

impl Tools for RecycleBin {
    fn recycle(&self, paths: &[PathBuf]) -> Vec<Result<Option<PathBuf>, JerryError>> {
        match self.0.recycle(paths.to_vec()) {
            Ok(outcomes) => outcomes
                .into_iter()
                .zip(paths)
                .map(|(outcome, path)| place(outcome, path))
                .collect(),
            Err(error) => paths.iter().map(|_| Err(error.clone())).collect(),
        }
    }

    fn restore(&self, in_bin: &Path, original: &Path) -> Result<(), JerryError> {
        restore(in_bin, original)
    }
}

/// Where `path` is in the Recycle Bin, if it went there and the Shell said.
pub fn place(outcome: Outcome, path: &Path) -> Result<Option<PathBuf>, JerryError> {
    match outcome {
        Outcome::Recycled { in_bin } => Ok(in_bin),
        Outcome::NoRecycleBin => Err(JerryError::new(ErrorCode::NoRecycleBin).at(path)),
        Outcome::Failed(error) => Err(error),
    }
}

/// Writes down the file Jerry just made at `path`, by New file or Paste as. Undo deletes it if it
/// was made empty and still is; one with content goes to the Recycle Bin, as a copy does.
pub fn record_new_file(history: &History, path: &Path) {
    let mut steps = Steps::new();
    if Print::of(path).is_some_and(|print| print.size == 0) {
        steps.made_file(path);
    } else {
        steps.added(path, false);
    }
    history.record(Kind::NewFile, path, None, steps);
}

fn announce(app: &AppHandle, notice: Notice) {
    let sent = match notice {
        Notice::Changed(state) => HistoryChanged(state).emit(app),
        Notice::Reverted {
            undone,
            done,
            later,
        } => {
            if let Some(listings) = app.try_state::<Listings>() {
                follow(listings.inner(), &done);
            }
            if later {
                HistoryUndone(undone).emit(app)
            } else {
                Ok(())
            }
        }
    };
    if let Err(error) = sent {
        tracing::error!(%error, "can't send a history event");
    }
}

/// Search results don't watch their folders: they follow what an Undo or Redo did.
fn follow(listings: &Listings, done: &Steps) {
    let mut gone = Vec::new();
    for step in done.as_slice() {
        match step {
            Step::Moved { from, to, .. } if from.folder() == to.folder() => {
                listings.results_renamed(&from.path(), &to.path());
            }
            Step::Moved { from, .. } => gone.push(from.path()),
            Step::Recycled { original, .. } => gone.push(original.path()),
            Step::Removed { at, .. } => gone.push(at.path()),
            Step::Added { .. } | Step::Made { .. } | Step::Attributes { .. } => {}
        }
    }
    listings.results_removed(&gone);
}

/// Takes back the last operation, or operation `id` (`TransferEnded::history`, `Undone::id`).
/// Only what is still as the operation left it goes back; the rest stays, with a reason
/// (`skips`). `forGood`: the user agreed to delete the copies the Recycle Bin can't take
/// (`noRecycleBin`). A move back from another volume goes through the transfer queue: `queued`,
/// and `history:undone` says what it came to.
#[tauri::command]
#[specta::specta]
pub async fn undo(
    app: AppHandle,
    id: Option<u32>,
    for_good: bool,
) -> Result<UndoResult, JerryError> {
    take_back(app, Direction::Undo, id, for_good).await
}

/// Does the last undone operation again, or undone operation `id`. As `undo` otherwise.
#[tauri::command]
#[specta::specta]
pub async fn redo(
    app: AppHandle,
    id: Option<u32>,
    for_good: bool,
) -> Result<UndoResult, JerryError> {
    take_back(app, Direction::Redo, id, for_good).await
}

/// The user keeps what is left of operation `id` after `noRecycleBin`: the next `undo` (or, with
/// `redo`, the next `redo`) goes on to the operation before it.
#[tauri::command]
#[specta::specta]
pub async fn history_leave(app: AppHandle, id: u32, redo: bool) {
    let direction = if redo {
        Direction::Redo
    } else {
        Direction::Undo
    };
    app.state::<History>().leave(direction, id);
}

/// What can be undone and redone now; `history:changed` brings every later state.
#[tauri::command]
#[specta::specta]
pub async fn history_state(app: AppHandle) -> HistoryState {
    app.state::<History>().state()
}

async fn take_back(
    app: AppHandle,
    direction: Direction,
    id: Option<u32>,
    for_good: bool,
) -> Result<UndoResult, JerryError> {
    let history = app.state::<History>().inner().clone();
    let transfers = app.state::<Transfers>().inner().clone();
    let deleting = app.state::<Deleting>().inner().clone();
    jobs::background("undo", move || {
        let mut result = history.undo(direction, id, for_good, |job, undoing| {
            transfers.enqueue_undoing(job, undoing);
        });
        if let UndoResult::Done { undone } = &mut result {
            deleting.name_holders(undone.skips.iter_mut().filter_map(
                |skip| match &mut skip.reason {
                    Reason::Failed { error } => Some(error),
                    _ => None,
                },
            ));
        }
        Ok(result)
    })
    .await
}

/// A history for tests: over the real Recycle Bin, telling no one.
#[cfg(test)]
pub fn test_history() -> History {
    History::new(RecycleBin(Deleting::default()), |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Del, as `delete_recycle` does it, then Undo and Redo, on the real Recycle Bin. Ends with
    /// everything undone, so nothing of the test's stays in it.
    #[test]
    fn what_went_to_the_recycle_bin_comes_back_and_goes_again() {
        let dir = tempfile::tempdir().expect("temp folder");
        let root = std::fs::canonicalize(dir.path()).expect("canonical path");
        let file = root.join("ნახაზი.dwg");
        std::fs::write(&file, b"drawing").expect("write");
        let folder = root.join("პროექტი");
        std::fs::create_dir(&folder).expect("mkdir");
        std::fs::write(folder.join("გეგმა.txt"), b"plan").expect("write");

        let history = test_history();
        let bin = RecycleBin(Deleting::default());
        let paths = [file.clone(), folder.clone()];
        let prints = paths.each_ref().map(|path| Print::of(path));
        let mut steps = Steps::new();
        for ((path, print), place) in paths.iter().zip(prints).zip(bin.recycle(&paths)) {
            steps.recycled(path, print, place.expect("recycled"), false);
        }
        history
            .record(Kind::Delete, &file, None, steps)
            .expect("recorded");
        assert!(!file.exists() && !folder.exists());

        let no_queue = |_, _| panic!("nothing to move");
        for direction in [Direction::Undo, Direction::Redo, Direction::Undo] {
            let UndoResult::Done { undone } = history.undo(direction, None, false, no_queue) else {
                panic!("{direction:?} did nothing");
            };
            assert_eq!(undone.skips, []);
            assert_eq!((undone.files, undone.folders), (1, 1));
            let back = direction == Direction::Undo;
            assert_eq!((file.exists(), folder.exists()), (back, back));
        }
        assert_eq!(std::fs::read(&file).expect("back"), b"drawing");
        assert_eq!(
            std::fs::read(folder.join("გეგმა.txt")).expect("back"),
            b"plan"
        );
    }
}
