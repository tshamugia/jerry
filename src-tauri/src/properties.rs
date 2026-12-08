//! Properties (Alt+Enter) and Calculate size (#74), on entries of an open listing or search
//! results. Core does the work (`jerry_core::size`, `jerry_core::attributes`); these commands find
//! the entries' exact paths and run it in the background.
//!
//! - `properties_read`: what the dialog shows of each entry, read now: its path as text, size,
//!   times and attributes.
//! - `calculate_size`: what folders hold, on the search's walker. Streams every entry's count so
//!   far and stops with `calculate_size_cancel`; the UI shows it in the Size column and the dialog.
//! - `attributes_set`: Read-only and Hidden on exactly the chosen entries. The listing's watcher
//!   shows the change. What changed is kept in memory for Undo (#56).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jerry_core::attributes::{AttributeChange, AttributesChanged, details, set_attributes};
use jerry_core::error::display_path;
use jerry_core::listing::filetime_to_unix_ms;
use jerry_core::size::{Size, calculate_size as calculate};
use jerry_core::{ErrorCode, JerryError};
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};

use crate::jobs;
use crate::listing::Listings;

/// An entry as Properties shows it, read when asked.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EntryDetails {
    pub entry: u32,
    /// The full path, as text (without the `\\?\` prefix).
    pub path: String,
    /// `FILE_ATTRIBUTE_*`.
    pub attributes: u32,
    /// In bytes; 0 for a folder.
    pub size: f64,
    /// ms since the Unix epoch, as the listing sends times.
    pub created: f64,
    pub modified: f64,
}

/// What an entry holds, so far or in the end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct EntrySize {
    pub entry: u32,
    pub size: Size,
    /// Why the entry itself couldn't be read; its size is nothing then.
    pub error: Option<JerryError>,
}

/// An entry whose attributes `attributes_set` changed, with the ones it has now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct EntryAttributes {
    pub entry: u32,
    pub attributes: u32,
}

/// An entry `attributes_set` couldn't change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct AttributesFailure {
    pub entry: u32,
    pub error: JerryError,
}

/// What `attributes_set` did, entry by entry. Entries that already were as asked are in neither.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AttributesOutcome {
    pub changed: Vec<EntryAttributes>,
    pub failed: Vec<AttributesFailure>,
}

/// A size calculation's cancel flag, by listing and the UI's job number.
type Running = HashMap<(u32, u32), Arc<AtomicBool>>;

/// The size calculations running, with their cancel flags. Clones share it.
#[derive(Clone, Default)]
pub struct Sizing(Arc<Mutex<Running>>);

impl Sizing {
    fn start(&self, listing: u32, job: u32) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        if let Some(previous) = lock(&self.0).insert((listing, job), cancel.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
        cancel
    }

    fn end(&self, listing: u32, job: u32, cancel: &Arc<AtomicBool>) {
        let mut jobs = lock(&self.0);
        if jobs
            .get(&(listing, job))
            .is_some_and(|current| Arc::ptr_eq(current, cancel))
        {
            jobs.remove(&(listing, job));
        }
    }

    fn cancel(&self, listing: u32, job: u32) {
        if let Some(cancel) = lock(&self.0).remove(&(listing, job)) {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Attribute changes the record keeps, newest last (PRD «Undo»: the last 50 operations).
const RECORDED: usize = 50;

/// What each `attributes_set` changed, newest last, one list per call. Undo (#56) sets `before`
/// back only on items that still have `after` and the recorded file ID, size and modified time
/// (data safety rule 4). Clones share it.
#[derive(Clone, Default)]
pub struct AttributeChanges(Arc<Mutex<VecDeque<Vec<AttributesChanged>>>>);

impl AttributeChanges {
    /// The last changes, oldest first, one list per `attributes_set`.
    pub fn recorded(&self) -> Vec<Vec<AttributesChanged>> {
        lock(&self.0).iter().cloned().collect()
    }

    fn record(&self, changed: Vec<AttributesChanged>) {
        if changed.is_empty() {
            return;
        }
        let mut recorded = lock(&self.0);
        if recorded.len() == RECORDED {
            recorded.pop_front();
        }
        recorded.push_back(changed);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The exact paths of `entries` of listing `listing` that it still has, in order.
fn resolve(listings: &Listings, listing: u32, entries: &[u32]) -> Vec<(u32, PathBuf)> {
    entries
        .iter()
        .filter_map(|&entry| Some((entry, listings.entry(listing, entry)?.0)))
        .collect()
}

/// What Properties shows of `entries` of listing `listing`, read from the file system now (a
/// cloud-only file isn't opened). Entries that are gone are left out; `NotFound` when all are.
#[tauri::command]
#[specta::specta]
pub async fn properties_read(
    app: AppHandle,
    listing: u32,
    entries: Vec<u32>,
) -> Result<Vec<EntryDetails>, JerryError> {
    let listings = app.state::<Listings>().inner().clone();
    jobs::background("properties read", move || {
        let found: Vec<EntryDetails> = resolve(&listings, listing, &entries)
            .into_iter()
            .filter_map(|(entry, path)| {
                let details = details(&path).ok()?;
                Some(EntryDetails {
                    entry,
                    path: display_path(&path),
                    attributes: details.attributes,
                    size: details.size as f64,
                    created: filetime_to_unix_ms(details.created),
                    modified: filetime_to_unix_ms(details.modified),
                })
            })
            .collect();
        if found.is_empty() && !entries.is_empty() {
            return Err(JerryError::new(ErrorCode::NotFound));
        }
        Ok(found)
    })
    .await
}

/// Calculate size: what each of `entries` of listing `listing` holds, through every subfolder but
/// not through links, on the search's walker. Sends every entry's count so far to `on_progress`
/// at most ten times a second, and returns the counts once all are read. `job` is the UI's number
/// for it: `calculate_size_cancel` with the same listing and job stops it with `Cancelled`.
#[tauri::command]
#[specta::specta]
pub async fn calculate_size(
    app: AppHandle,
    listing: u32,
    job: u32,
    entries: Vec<u32>,
    on_progress: Channel<Vec<EntrySize>>,
) -> Result<Vec<EntrySize>, JerryError> {
    let sizing = app.state::<Sizing>().inner().clone();
    let listings = app.state::<Listings>().inner().clone();
    let cancel = sizing.start(listing, job);
    let job_cancel = cancel.clone();
    let sizes = jobs::background("calculate size", move || {
        let found = resolve(&listings, listing, &entries);
        let ids: Vec<u32> = found.iter().map(|(entry, _)| *entry).collect();
        let paths: Vec<PathBuf> = found.into_iter().map(|(_, path)| path).collect();
        let results = calculate(&paths, &job_cancel, |sizes| {
            let report = ids
                .iter()
                .zip(sizes)
                .map(|(&entry, &size)| EntrySize {
                    entry,
                    size,
                    error: None,
                })
                .collect();
            if let Err(error) = on_progress.send(report) {
                tracing::debug!(%error, "size progress not delivered");
            }
        })?;
        let mut sizes: Vec<EntrySize> = ids
            .iter()
            .zip(results)
            .map(|(&entry, result)| match result {
                Ok(size) => EntrySize {
                    entry,
                    size,
                    error: None,
                },
                Err(error) => EntrySize {
                    entry,
                    size: Size::default(),
                    error: Some(error),
                },
            })
            .collect();
        // Entries the listing no longer has.
        sizes.extend(
            entries
                .iter()
                .filter(|entry| !ids.contains(entry))
                .map(|&entry| EntrySize {
                    entry,
                    size: Size::default(),
                    error: Some(JerryError::new(ErrorCode::NotFound)),
                }),
        );
        Ok(sizes)
    })
    .await;
    sizing.end(listing, job, &cancel);
    sizes
}

/// Stops the size calculation `job` of listing `listing`, if it runs.
#[tauri::command]
#[specta::specta]
pub async fn calculate_size_cancel(app: AppHandle, listing: u32, job: u32) {
    app.state::<Sizing>().cancel(listing, job);
}

/// Turns Read-only and Hidden on or off for exactly `entries` of listing `listing`, as `change`
/// says: not what a folder holds, and a folder's Read-only never (`jerry_core::attributes`).
#[tauri::command]
#[specta::specta]
pub async fn attributes_set(
    app: AppHandle,
    listing: u32,
    entries: Vec<u32>,
    change: AttributeChange,
) -> Result<AttributesOutcome, JerryError> {
    let listings = app.state::<Listings>().inner().clone();
    let record = app.state::<AttributeChanges>().inner().clone();
    jobs::background("attributes set", move || {
        let found = resolve(&listings, listing, &entries);
        let mut outcome = AttributesOutcome::default();
        let mut changes = Vec::new();
        for &entry in entries
            .iter()
            .filter(|entry| !found.iter().any(|(id, _)| id == *entry))
        {
            outcome.failed.push(AttributesFailure {
                entry,
                error: JerryError::new(ErrorCode::NotFound),
            });
        }
        for (entry, path) in found {
            match set_attributes(&path, change) {
                Ok(Some(changed)) => {
                    outcome.changed.push(EntryAttributes {
                        entry,
                        attributes: changed.after,
                    });
                    changes.push(changed);
                }
                Ok(None) => {}
                Err(error) => outcome.failed.push(AttributesFailure { entry, error }),
            }
        }
        record.record(changes);
        tracing::info!(
            changed = outcome.changed.len(),
            failed = outcome.failed.len(),
            "attributes set"
        );
        Ok(outcome)
    })
    .await
}

#[cfg(test)]
mod tests {
    use jerry_core::file_id::FileId;

    use super::*;

    fn change(n: u32) -> Vec<AttributesChanged> {
        vec![AttributesChanged {
            path: PathBuf::from(format!(r"\?\C:\Work\ნახაზი {n}.dwg")),
            file_id: Some(FileId {
                volume: 0x1234_5678,
                id: u128::from(n),
            }),
            size: 1_024,
            modified: 133_000_000_000_000_000,
            before: 0x20,
            after: 0x22,
        }]
    }

    #[test]
    fn the_record_keeps_the_last_changes_and_skips_calls_that_changed_nothing() {
        let record = AttributeChanges::default();
        record.record(Vec::new());
        assert!(record.recorded().is_empty());

        for n in 0..RECORDED as u32 + 2 {
            record.record(change(n));
        }
        let recorded = record.recorded();
        assert_eq!(recorded.len(), RECORDED);
        assert_eq!(recorded.first(), Some(&change(2)));
        assert_eq!(recorded.last(), Some(&change(RECORDED as u32 + 1)));
    }
}
