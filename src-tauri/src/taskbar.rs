//! The transfer queue's progress on Jerry's taskbar button (#62), through Tauri's
//! `set_progress_bar` (`ITaskbarList3`): one bar for every job that hasn't ended.
//!
//! - Green: how much of the queue is done, by bytes (by files where there are none); moving
//!   while no running job has counted what it does yet.
//! - Yellow (paused): nothing runs, and a job waits for the user: paused, asking about a name
//!   that is taken, or left unfinished by the Jerry before.
//! - Red: a job stopped on an error and waits (a drive went away or filled up).
//! - None once every job has ended.
//!
//! The queue's notices come under its lock, so [`heard`] only passes them on. A thread of its
//! own works out the bar and hands it to every window at most 10 times a second (CLAUDE.md rule
//! 3), and again every second while it shows: a window that was hidden and is shown again has a
//! new taskbar button, without it.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use jerry_core::transfer::Phase;
use jerry_core::transfer::queue::{Notice, TransferJob, TransferProgress, TransferState};
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Manager};

/// The bar changes at most this often.
const EVERY: Duration = Duration::from_millis(100);

/// While it shows, it is handed to the windows again this often.
const AGAIN: Duration = Duration::from_secs(1);

/// The taskbar's part in the transfers: a channel to its thread.
pub struct Taskbar(Sender<Update>);

enum Update {
    /// The jobs that haven't ended, as the queue lists them now.
    Jobs(Vec<TransferJob>),
    Progress(Vec<TransferProgress>),
}

impl Taskbar {
    /// Starts the thread that keeps the windows' taskbar buttons up to date.
    pub fn start(app: &AppHandle) -> Self {
        let (sender, updates) = mpsc::channel();
        let app = app.clone();
        let started = std::thread::Builder::new()
            .name("taskbar".into())
            .spawn(move || follow(&app, &updates));
        if let Err(error) = started {
            tracing::error!(%error, "can't start the taskbar thread; no progress there");
        }
        Self(sender)
    }
}

/// Takes note of what the queue reports. Under the queue's lock: it only passes it on.
pub fn heard(app: &AppHandle, notice: &Notice) {
    let Some(taskbar) = app.try_state::<Taskbar>() else {
        return;
    };
    let update = match notice {
        Notice::Jobs(list) => Update::Jobs(
            list.jobs
                .iter()
                .filter(|job| !ended(&job.state))
                .cloned()
                .collect(),
        ),
        Notice::Progress(running) => Update::Progress(running.clone()),
        _ => return,
    };
    // A send fails only once the thread is gone, and that was logged.
    let _ = taskbar.0.send(update);
}

/// What the taskbar button shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bar {
    /// No bar: nothing to do.
    None,
    /// Running, with nothing counted yet.
    Counting,
    /// Running, this many percent done.
    Running(u64),
    /// Nothing runs and a job waits for the user.
    Paused(u64),
    /// A job stopped on an error.
    Stopped(u64),
}

/// The bar for `jobs`, the queue's jobs in any order; those that ended are left out.
pub fn bar(jobs: &[TransferJob]) -> Bar {
    let active: Vec<&TransferJob> = jobs.iter().filter(|job| !ended(&job.state)).collect();
    if active.is_empty() {
        return Bar::None;
    }
    let done = percent(&active);
    let any = |test: fn(&TransferState) -> bool| active.iter().any(|job| test(&job.state));
    if any(|state| matches!(state, TransferState::Waiting { .. })) {
        return Bar::Stopped(done);
    }
    let running = any(|state| *state == TransferState::Running);
    let held = any(|state| {
        matches!(
            state,
            TransferState::Paused | TransferState::Conflict { .. } | TransferState::Unfinished
        )
    });
    if !running && held {
        return Bar::Paused(done);
    }
    let working = active
        .iter()
        .any(|job| job.state == TransferState::Running && job.progress.phase == Phase::Working);
    if working {
        Bar::Running(done)
    } else {
        Bar::Counting
    }
}

fn ended(state: &TransferState) -> bool {
    matches!(
        state,
        TransferState::Done | TransferState::Cancelled | TransferState::Failed { .. }
    )
}

/// How much of `jobs` is done, 0 to 100: by bytes, or by files where they have no bytes.
fn percent(jobs: &[&TransferJob]) -> u64 {
    let sum = |amount: fn(&TransferProgress) -> u64| -> u128 {
        jobs.iter()
            .map(|job| u128::from(amount(&job.progress)))
            .sum()
    };
    let (done, total) = match sum(|progress| progress.bytes_total) {
        0 => (
            sum(|progress| progress.files_done),
            sum(|progress| progress.files_total),
        ),
        bytes => (sum(|progress| progress.bytes_done), bytes),
    };
    if total == 0 {
        return 0;
    }
    u64::try_from((done * 100 / total).min(100)).unwrap_or(100)
}

/// The shortest yellow or red bar, in percent. Windows draws a bar as long as its value, so a
/// job that waits for the user before it wrote anything (a conflict on its first file) would
/// show no color at all.
const SEEN: u64 = 10;

/// What Tauri hands to `ITaskbarList3` for `bar`.
fn state_of(bar: Bar) -> ProgressBarState {
    let (status, progress) = match bar {
        Bar::None => (ProgressBarStatus::None, None),
        Bar::Counting => (ProgressBarStatus::Indeterminate, None),
        Bar::Running(done) => (ProgressBarStatus::Normal, Some(done)),
        Bar::Paused(done) => (ProgressBarStatus::Paused, Some(done.max(SEEN))),
        Bar::Stopped(done) => (ProgressBarStatus::Error, Some(done.max(SEEN))),
    };
    ProgressBarState {
        status: Some(status),
        progress,
    }
}

/// The taskbar thread: keeps the queue's jobs as their updates come, and shows their bar.
fn follow(app: &AppHandle, updates: &Receiver<Update>) {
    let mut jobs: Vec<TransferJob> = Vec::new();
    let mut shown = Bar::None;
    // When `shown` was handed to the windows last.
    let mut at: Option<Instant> = None;
    loop {
        let wanted = bar(&jobs);
        let since = at.map_or(Duration::MAX, |at| at.elapsed());
        let wait = if wanted != shown {
            EVERY.saturating_sub(since)
        } else if shown != Bar::None {
            AGAIN.saturating_sub(since)
        } else {
            Duration::MAX
        };
        if wait.is_zero() {
            apply(app, wanted);
            shown = wanted;
            at = Some(Instant::now());
            continue;
        }
        match updates.recv_timeout(wait) {
            Ok(update) => take(&mut jobs, update),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Everything that came meanwhile.
        while let Ok(update) = updates.try_recv() {
            take(&mut jobs, update);
        }
    }
}

fn take(jobs: &mut Vec<TransferJob>, update: Update) {
    match update {
        Update::Jobs(listed) => *jobs = listed,
        Update::Progress(running) => {
            for progress in running {
                if let Some(job) = jobs.iter_mut().find(|job| job.id == progress.id) {
                    job.progress = progress;
                }
            }
        }
    }
}

/// Shows `bar` on every window's taskbar button.
fn apply(app: &AppHandle, bar: Bar) {
    for window in app.webview_windows().values() {
        if let Err(error) = window.set_progress_bar(state_of(bar)) {
            tracing::warn!(%error, "can't show transfer progress on the taskbar");
        }
    }
}

#[cfg(test)]
mod tests {
    use jerry_core::transfer::Kind;
    use jerry_core::{ErrorCode, JerryError};

    use super::*;

    fn job(id: u32, state: TransferState, bytes: (u64, u64)) -> TransferJob {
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
                bytes_done: bytes.0,
                bytes_total: bytes.1,
                speed: 0,
                failed: 0,
            },
        }
    }

    #[test]
    fn the_bar_shows_how_much_of_the_whole_queue_is_done() {
        let running = job(1, TransferState::Running, (300, 1000));
        let queued = job(2, TransferState::Queued, (0, 0));
        let done = job(3, TransferState::Done, (5000, 5000));
        assert_eq!(bar(std::slice::from_ref(&running)), Bar::Running(30));
        assert_eq!(
            bar(&[running.clone(), queued, done.clone()]),
            Bar::Running(30),
            "an ended job doesn't count"
        );
        let other = job(4, TransferState::Running, (700, 1000));
        assert_eq!(bar(&[running, other]), Bar::Running(50));
        assert_eq!(bar(&[done]), Bar::None);
        assert_eq!(bar(&[]), Bar::None);
    }

    #[test]
    fn jobs_without_bytes_count_by_files() {
        let mut empty_files = job(1, TransferState::Running, (0, 0));
        empty_files.progress.files_done = 1;
        empty_files.progress.files_total = 4;
        assert_eq!(bar(&[empty_files]), Bar::Running(25));
    }

    #[test]
    fn a_job_that_is_still_counting_moves_without_a_value() {
        let mut counting = job(1, TransferState::Running, (0, 4096));
        counting.progress.phase = Phase::Counting;
        assert_eq!(bar(&[counting.clone()]), Bar::Counting);
        let queued = job(2, TransferState::Queued, (0, 0));
        assert_eq!(bar(&[queued]), Bar::Counting, "about to start");
        let working = job(3, TransferState::Running, (1024, 4096));
        assert_eq!(bar(&[counting, working]), Bar::Running(12));
    }

    #[test]
    fn it_turns_yellow_when_nothing_runs_and_a_job_waits_for_the_user() {
        let paused = job(1, TransferState::Paused, (500, 1000));
        let queued = job(2, TransferState::Queued, (0, 0));
        assert_eq!(bar(std::slice::from_ref(&paused)), Bar::Paused(50));
        assert_eq!(
            bar(&[paused.clone(), queued]),
            Bar::Paused(50),
            "queued behind the paused one"
        );
        let unfinished = job(3, TransferState::Unfinished, (250, 1000));
        assert_eq!(bar(&[unfinished]), Bar::Paused(25));
        let running = job(4, TransferState::Running, (500, 1000));
        assert_eq!(
            bar(&[paused, running]),
            Bar::Running(50),
            "another job still runs"
        );
    }

    #[test]
    fn it_turns_red_when_a_job_stopped_on_an_error() {
        let waiting = job(
            1,
            TransferState::Waiting {
                error: JerryError::new(ErrorCode::DeviceGone),
                ready: false,
            },
            (100, 1000),
        );
        let running = job(2, TransferState::Running, (900, 1000));
        assert_eq!(bar(&[waiting, running]), Bar::Stopped(50));
    }

    #[test]
    fn progress_updates_the_jobs_it_names() {
        let mut jobs = vec![job(1, TransferState::Running, (0, 1000))];
        let mut progress = jobs[0].progress.clone();
        progress.bytes_done = 600;
        let mut stranger = progress.clone();
        stranger.id = 9;
        take(&mut jobs, Update::Progress(vec![progress, stranger]));
        assert_eq!(bar(&jobs), Bar::Running(60));
        take(&mut jobs, Update::Jobs(Vec::new()));
        assert_eq!(bar(&jobs), Bar::None);
    }

    #[test]
    fn each_bar_has_its_taskbar_state() {
        let state = state_of(Bar::Stopped(40));
        assert!(matches!(state.status, Some(ProgressBarStatus::Error)));
        assert_eq!(state.progress, Some(40));
        let state = state_of(Bar::None);
        assert!(matches!(state.status, Some(ProgressBarStatus::None)));
        assert_eq!(state.progress, None);
        assert!(matches!(
            state_of(Bar::Counting).status,
            Some(ProgressBarStatus::Indeterminate)
        ));
        assert!(matches!(
            state_of(Bar::Paused(1)).status,
            Some(ProgressBarStatus::Paused)
        ));
    }

    #[test]
    fn a_job_that_waits_before_it_wrote_anything_still_shows_its_color() {
        assert_eq!(state_of(Bar::Paused(0)).progress, Some(SEEN));
        assert_eq!(state_of(Bar::Stopped(0)).progress, Some(SEEN));
        assert_eq!(state_of(Bar::Paused(70)).progress, Some(70));
        assert_eq!(state_of(Bar::Running(0)).progress, Some(0));
    }
}
