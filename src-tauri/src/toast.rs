//! Windows' notifications about transfers (#62), in the Notification Center: not the in-app
//! toasts. A job that ends, or stops on an error, while no Jerry window is in front says so,
//! unless "Notify when done" is off. A click opens the job's destination in a new tab of the last
//! active window, brought to the front.
//!
//! The queue says when one is due ([`heard`]); the page writes its text, since every
//! user-visible string lives in `src/strings/` (CLAUDE.md), and asks for it with
//! [`transfer_toast`]. Every window hears every transfer, so each asks: the first is shown, the
//! others find it taken. `jerry_win::toast` shows it.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use jerry_core::JerryError;
use jerry_core::transfer::queue::{Notice, TransferJob, TransferState};
use jerry_win::toast::Toast;
use serde::Deserialize;
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::instance;
use crate::jobs;
use crate::storage::Db;
use crate::transfers::Transfers;

/// Why a notification about a job is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TransferToast {
    /// It ended: it did everything it could, some items may have failed, or it couldn't start.
    /// Not when it was cancelled.
    Ended,
    /// It stopped on an error and waits: a drive went away or filled up.
    Stopped,
}

/// The app's notifications, managed by the app.
pub struct Toasts {
    due: Mutex<Due>,
    windows: jerry_win::toast::Toasts,
}

impl Toasts {
    /// Notifications as `app`'s identifier, the AUMID of the installer's Start menu shortcut
    /// (`jerry_win::toast`). A dev build has no shortcut, so it gives its AUMID the product's
    /// name and icon itself. A click on a notification of an earlier run brings Jerry forward.
    pub fn new(app: &AppHandle) -> Self {
        let app_id = app.config().identifier.clone();
        #[cfg(debug_assertions)]
        let shown_as = Some((
            app.package_info().name.clone(),
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(r"icons\icon.png"),
        ));
        #[cfg(not(debug_assertions))]
        let shown_as = None;
        let opener = app.clone();
        let windows = jerry_win::toast::Toasts::start(app_id, shown_as, move || {
            instance::come_forward(&opener);
        });
        Self {
            due: Mutex::default(),
            windows,
        }
    }

    fn due(&self) -> MutexGuard<'_, Due> {
        self.due.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Takes note of the jobs the queue lists. Under the queue's lock: quick, and never calls back
/// into it.
pub fn heard(app: &AppHandle, notice: &Notice) {
    if let Notice::Jobs(list) = notice
        && let Some(toasts) = app.try_state::<Toasts>()
    {
        toasts.due().follow(&list.jobs);
    }
}

/// Which notifications are due, from how the listed jobs' states change.
#[derive(Debug, Default)]
struct Due {
    /// Each listed job's state, as the queue last listed it.
    seen: HashMap<u32, Seen>,
    /// Jobs a notification is due for, and why.
    due: HashMap<u32, TransferToast>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    /// Queued, running, paused, asking, or unfinished.
    Going,
    /// Waiting after an error.
    Stopped,
    /// Done, or couldn't start.
    Ended,
    Cancelled,
}

impl Seen {
    fn of(state: &TransferState) -> Self {
        match state {
            TransferState::Waiting { .. } => Self::Stopped,
            TransferState::Done | TransferState::Failed { .. } => Self::Ended,
            TransferState::Cancelled => Self::Cancelled,
            _ => Self::Going,
        }
    }
}

impl Due {
    /// Takes in the queue's new list: a job seen going before that has ended, or has stopped,
    /// is due a notification. One that comes listed as it is (as Jerry starts) is not, and one
    /// that is no longer listed is forgotten.
    fn follow(&mut self, jobs: &[TransferJob]) {
        let mut seen = HashMap::with_capacity(jobs.len());
        for job in jobs {
            let now = Seen::of(&job.state);
            let before = self.seen.get(&job.id).copied();
            let reason = match (before, now) {
                (Some(Seen::Going | Seen::Stopped), Seen::Ended) => Some(TransferToast::Ended),
                (Some(Seen::Going), Seen::Stopped) => Some(TransferToast::Stopped),
                // Retried, or answered: whatever was due is out of date.
                (_, Seen::Going) => {
                    self.due.remove(&job.id);
                    None
                }
                _ => None,
            };
            if let Some(reason) = reason {
                self.due.insert(job.id, reason);
            }
            seen.insert(job.id, now);
        }
        self.due.retain(|id, _| seen.contains_key(id));
        self.seen = seen;
    }

    /// Whether a notification about `job` is due for `reason`; it no longer is.
    fn take(&mut self, job: u32, reason: TransferToast) -> bool {
        if self.due.get(&job) == Some(&reason) {
            self.due.remove(&job);
            true
        } else {
            false
        }
    }
}

/// Shows Windows' notification about job `job` with the page's `title` and `body`, if one is due
/// for `reason` and nobody showed it yet, no Jerry window is in front, and "Notify when done" is
/// on. A click on it opens the job's destination in Jerry. Nothing to report back.
#[tauri::command]
#[specta::specta]
pub async fn transfer_toast(
    app: AppHandle,
    job: u32,
    reason: TransferToast,
    title: String,
    body: String,
) -> Result<(), JerryError> {
    jobs::background("transfer toast", move || {
        let toasts = app.state::<Toasts>();
        if !toasts.due().take(job, reason) || jerry_win::toast::in_front() {
            return Ok(());
        }
        let notify = app
            .state::<Db>()
            .with(|storage| Ok(storage.settings().notify_on_finish))?;
        if !notify {
            return Ok(());
        }
        let Some(folder) = app.state::<Transfers>().destination(job) else {
            return Ok(());
        };
        let opener = app.clone();
        let toast = Toast {
            // Job ids start over with every run: the process id keeps an earlier run's
            // notification in the Action Center from being replaced by this one.
            tag: format!("transfer-{}-{job}", std::process::id()),
            title,
            body,
        };
        toasts.windows.show(toast, move || {
            tracing::info!(
                job,
                "notification clicked; opening the transfer's destination"
            );
            instance::open_folder(&opener, &folder);
        });
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use jerry_core::transfer::Kind;
    use jerry_core::transfer::Phase;
    use jerry_core::transfer::queue::TransferProgress;
    use jerry_core::{ErrorCode, JerryError};

    use super::*;

    fn job(id: u32, state: TransferState) -> TransferJob {
        TransferJob {
            id,
            kind: Kind::Copy,
            state,
            source: r"C:\Projects\ნახაზი.dwg".into(),
            sources: 1,
            destination: r"D:\Archive".into(),
            undoing: false,
            progress: TransferProgress {
                id,
                phase: Phase::Working,
                file: None,
                files_done: 0,
                files_total: 0,
                bytes_done: 0,
                bytes_total: 0,
                speed: 0,
                failed: 0,
            },
        }
    }

    fn waiting() -> TransferState {
        TransferState::Waiting {
            error: JerryError::new(ErrorCode::DeviceGone),
            ready: false,
        }
    }

    #[test]
    fn a_job_that_ends_or_stops_is_due_once() {
        let mut due = Due::default();
        due.follow(&[
            job(1, TransferState::Queued),
            job(2, TransferState::Running),
        ]);
        due.follow(&[job(1, TransferState::Running), job(2, waiting())]);
        assert!(due.take(2, TransferToast::Stopped));
        assert!(!due.take(2, TransferToast::Stopped), "only once");
        due.follow(&[job(1, TransferState::Done), job(2, waiting())]);
        assert!(!due.take(1, TransferToast::Stopped), "not for that reason");
        assert!(due.take(1, TransferToast::Ended));
        assert!(!due.take(1, TransferToast::Ended), "only once");
        assert!(!due.take(2, TransferToast::Stopped), "still the same stop");

        let failed = TransferState::Failed {
            error: JerryError::new(ErrorCode::AccessDenied),
        };
        due.follow(&[job(2, failed)]);
        assert!(due.take(2, TransferToast::Ended), "it waited, then failed");
    }

    #[test]
    fn a_cancelled_job_or_one_listed_as_it_is_says_nothing() {
        let mut due = Due::default();
        due.follow(&[
            job(1, TransferState::Done),
            job(2, TransferState::Unfinished),
            job(3, TransferState::Running),
        ]);
        due.follow(&[
            job(1, TransferState::Done),
            job(2, TransferState::Cancelled),
            job(3, TransferState::Cancelled),
        ]);
        for id in 1..=3 {
            assert!(!due.take(id, TransferToast::Ended), "job {id}");
        }
    }

    #[test]
    fn a_retried_job_is_due_again_and_a_forgotten_one_is_not() {
        let mut due = Due::default();
        due.follow(&[job(1, TransferState::Running)]);
        due.follow(&[job(1, TransferState::Done)]);
        due.follow(&[job(1, TransferState::Queued)]);
        assert!(
            !due.take(1, TransferToast::Ended),
            "retried before anyone asked"
        );
        due.follow(&[job(1, TransferState::Done)]);
        assert!(due.take(1, TransferToast::Ended));

        due.follow(&[job(2, TransferState::Running)]);
        due.follow(&[job(2, waiting())]);
        due.follow(&[]);
        assert!(!due.take(2, TransferToast::Stopped), "no longer listed");
    }

    #[test]
    fn the_uninstaller_deletes_the_installed_jerrys_click_activator() {
        let identifier = "io.github.tshamugia.jerry";
        assert!(include_str!("../tauri.conf.json").contains(&format!("\"{identifier}\"")));
        let class = jerry_win::toast::braced(&jerry_win::toast::activator(identifier));
        let hooks = include_str!("../windows/installer-hooks.nsh");
        assert!(
            hooks.contains(&format!(
                r#"DeleteRegKey HKCU "Software\Classes\CLSID\{class}""#
            )),
            "installer-hooks.nsh must delete {class}"
        );
    }
}
