//! Undo and Redo (Tech PRD «Undo და Redo», #56): the operations of this session, newest last, each
//! with what it did to the files ([`step`]) and so how to take it back ([`revert`]).
//!
//! - Every operation that did something is [`record`](History::record)ed once it is done: a
//!   transfer as it ends, also a cancelled one or one with failed items, for what it did do.
//!   A permanent delete isn't: nothing can bring it back.
//! - The last [`KEPT`] are kept, in memory only. A new operation empties the Redo list.
//! - [`undo`](History::undo) takes back the last one, or any one by its id (#57). What it did is
//!   the operation Redo takes back, and the other way round.
//! - An item that can't be put back now but may be later (another program has it open) stays on
//!   the list with its operation, and the next Undo tries it again. One that changed, or whose name
//!   was taken, is left for good.
//! - Copies the Recycle Bin can't take wait for the user's word. Once the user keeps them
//!   ([`leave`](History::leave)), the next Undo goes on to the operation before.
//! - A move back from another volume goes through the transfer queue as a job marked with
//!   [`undoing`](crate::transfer::queue::TransferJob::undoing). The operation waits in neither
//!   list until the job ends, and then says what came of it ([`Notice::Reverted`]).
//!
//! Undoing is blocking IO: run it on a background thread. One runs at a time, so holding Ctrl+Z
//! takes back one operation after another.

pub mod revert;
mod step;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use revert::{Mover, Revert};
pub use revert::{Reason, Reverted, Skip, Tools};
use serde::Serialize;
use specta::Type;
pub use step::{Count, Dates, Place, Print, Step, Steps};
use step::{Reborn, folded};

use crate::error::display_path;
use crate::job::run_job;
use crate::rename::move_file;
use crate::transfer::Job;

/// How many operations are kept (PRD «Undo»).
pub const KEPT: usize = 50;

/// How many of the items that weren't put back are named; the rest are only counted.
const NAMED: usize = 100;

/// What an operation was, for the toast and the history panel (#57).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
#[serde(rename = "HistoryKind")]
pub enum Kind {
    Copy,
    Move,
    Rename,
    /// To the Recycle Bin.
    Delete,
    NewFolder,
    NewFile,
    /// Shortcuts, from a drop with Alt.
    NewShortcut,
    /// Read-only and Hidden.
    Attributes,
}

/// Which list an operation is taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Undo,
    Redo,
}

/// An operation that can be undone, or redone.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Its own on each of the two lists, and the same on both.
    pub id: u32,
    /// When it ended, in ms since the Unix epoch.
    pub at: i64,
    pub kind: Kind,
    /// What it was done to: its first item, as it was before.
    pub source: PathBuf,
    /// Where that went: the folder of a transfer, the new path of a rename.
    pub destination: Option<PathBuf>,
    steps: Steps,
    /// The transfer it was. A Retry of its failed items is the same operation.
    job: Option<u32>,
    /// The undoing that put it on this list through the transfer queue, whose failed items may be
    /// tried again too, and whether it was an Undo or a Redo.
    undoing: Option<(u32, Direction)>,
    /// The user keeps what is left of it: only an Undo by its id takes it back.
    kept: bool,
}

impl Entry {
    /// What it was done to, as the toast counts it.
    pub fn count(&self) -> Count {
        self.steps.count()
    }

    fn label(&self) -> HistoryLabel {
        let count = self.count();
        HistoryLabel {
            id: self.id,
            kind: self.kind,
            files: count.files,
            folders: count.folders,
        }
    }
}

/// What Undo or Redo would take back next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct HistoryLabel {
    pub id: u32,
    pub kind: Kind,
    #[specta(type = f64)]
    pub files: u64,
    #[specta(type = f64)]
    pub folders: u64,
}

/// What can be undone and redone now; null when nothing can.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Type)]
pub struct HistoryState {
    /// The higher one is newer.
    pub generation: u32,
    pub undo: Option<HistoryLabel>,
    pub redo: Option<HistoryLabel>,
}

/// An item Undo or Redo left as it is, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct UndoSkip {
    /// Where it is, as display text.
    pub path: String,
    pub reason: Reason,
}

/// What an Undo or a Redo did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Undone {
    /// The operation, by the id `undo` and `redo` take.
    pub id: u32,
    /// It was a Redo.
    pub redo: bool,
    pub kind: Kind,
    /// What was put back.
    #[specta(type = f64)]
    pub files: u64,
    #[specta(type = f64)]
    pub folders: u64,
    /// How many items stay as they are.
    pub skipped: u32,
    /// The first of them, with why.
    pub skips: Vec<UndoSkip>,
    /// How many of them the Recycle Bin can't take: Undo again, with `forGood`, deletes them.
    pub no_recycle_bin: u32,
}

/// What came of asking for an Undo or a Redo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UndoResult {
    /// There is nothing to take back.
    Nothing,
    Done {
        undone: Undone,
    },
    /// The transfer queue moves the items back, and `history:undone` follows once it has.
    Queued,
    /// The transfer queue is still moving these very items back for an earlier Undo or Redo.
    Busy,
}

/// What the history reports.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    /// What can be undone or redone changed.
    Changed(HistoryState),
    /// What an Undo or Redo did to the files. `later`: it went through the transfer queue, so
    /// nothing waits for its result.
    Reverted {
        undone: Undone,
        done: Steps,
        later: bool,
    },
}

/// The operations of this session. Clones share them.
#[derive(Clone)]
pub struct History(Arc<Shared>);

struct Shared {
    tools: Box<dyn Tools>,
    notify: Box<dyn Fn(Notice) + Send + Sync>,
    mover: Mover,
    state: Mutex<State>,
    /// Held while one is taken back.
    turn: Mutex<()>,
}

#[derive(Default)]
struct State {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    /// The ones the transfer queue is moving back, by the number their jobs have.
    waiting: HashMap<u32, Waiting>,
    last_id: u32,
    last_undoing: u32,
    generation: u32,
}

/// An operation whose items the transfer queue is moving back.
struct Waiting {
    entry: Entry,
    direction: Direction,
    revert: Revert,
    /// Jobs that haven't ended.
    jobs: usize,
    /// What the ones that have did.
    moved: Steps,
    /// Where they take items from and put them, and the folders above those ([`folded`]).
    moving: HashSet<PathBuf>,
    above: HashSet<PathBuf>,
}

impl Waiting {
    /// Whether `entry` is about what is on its way.
    fn moves(&self, entry: &Entry) -> bool {
        entry
            .steps
            .as_slice()
            .iter()
            .flat_map(Step::places)
            .any(|place| {
                let path = folded(&place.path());
                self.above.contains(&path)
                    || path.ancestors().any(|above| self.moving.contains(above))
            })
    }
}

impl State {
    fn list(&self, direction: Direction) -> &Vec<Entry> {
        match direction {
            Direction::Undo => &self.undo,
            Direction::Redo => &self.redo,
        }
    }

    fn list_mut(&mut self, direction: Direction) -> &mut Vec<Entry> {
        match direction {
            Direction::Undo => &mut self.undo,
            Direction::Redo => &mut self.redo,
        }
    }

    fn find(&self, direction: Direction, id: Option<u32>) -> Option<usize> {
        let list = self.list(direction);
        match id {
            None => list.iter().rposition(|entry| !entry.kept),
            Some(id) => list.iter().position(|entry| entry.id == id),
        }
    }

    /// What the other operations know of items that came back as others.
    fn rename_items(&mut self, reborn: &Reborn) {
        if reborn.is_empty() {
            return;
        }
        for entry in self.undo.iter_mut().chain(&mut self.redo) {
            entry.steps.rename_items(reborn);
        }
    }

    /// Puts `entry` on top of a list. What is left of the same operation there joins it.
    fn put(&mut self, direction: Direction, mut entry: Entry) {
        let before = self.find(direction, Some(entry.id));
        let list = self.list_mut(direction);
        if let Some(index) = before {
            let mut before = list.remove(index);
            before.steps.append(entry.steps);
            entry.steps = before.steps;
            entry.kept = false;
        }
        list.push(entry);
        if list.len() > KEPT {
            list.remove(0);
        }
    }

    fn changed(&mut self) -> Notice {
        self.generation += 1;
        Notice::Changed(self.view())
    }

    fn view(&self) -> HistoryState {
        let next = |direction| {
            let index = self.find(direction, None)?;
            Some(self.list(direction)[index].label())
        };
        HistoryState {
            generation: self.generation,
            undo: next(Direction::Undo),
            redo: next(Direction::Redo),
        }
    }
}

impl Direction {
    fn other(self) -> Self {
        match self {
            Self::Undo => Self::Redo,
            Self::Redo => Self::Undo,
        }
    }
}

impl History {
    /// An empty history. `tools` is the Recycle Bin. `notify` hears of every change, in order and
    /// under a lock: it must be quick and must not call back into the history.
    pub fn new(
        tools: impl Tools + 'static,
        notify: impl Fn(Notice) + Send + Sync + 'static,
    ) -> Self {
        Self::with(tools, notify, move_file)
    }

    fn with(
        tools: impl Tools + 'static,
        notify: impl Fn(Notice) + Send + Sync + 'static,
        mover: Mover,
    ) -> Self {
        Self(Arc::new(Shared {
            tools: Box::new(tools),
            notify: Box::new(notify),
            mover,
            state: Mutex::default(),
            turn: Mutex::new(()),
        }))
    }

    /// Writes down an operation that did `steps`, and empties the Redo list. Returns its id, or
    /// None if it did nothing. Quick: no IO.
    pub fn record(
        &self,
        kind: Kind,
        source: &Path,
        destination: Option<&Path>,
        steps: Steps,
    ) -> Option<u32> {
        self.add(kind, source, destination, steps, None)
    }

    /// Writes down what transfer `id` did as it ended. A Retry of it adds to the same operation.
    pub fn record_transfer(&self, id: u32, job: &Job, steps: Steps) -> Option<u32> {
        let kind = match job.kind {
            crate::transfer::Kind::Copy => Kind::Copy,
            crate::transfer::Kind::Move => Kind::Move,
        };
        let source = job.sources.first().unwrap_or(&job.destination);
        self.add(kind, source, Some(&job.destination), steps, Some(id))
    }

    fn add(
        &self,
        kind: Kind,
        source: &Path,
        destination: Option<&Path>,
        steps: Steps,
        job: Option<u32>,
    ) -> Option<u32> {
        if steps.is_empty() {
            return None;
        }
        let mut state = self.0.lock();
        let same = job.and_then(|_| state.undo.iter().find(|entry| entry.job == job));
        let id = match same {
            Some(entry) => entry.id,
            None => {
                state.last_id += 1;
                state.last_id
            }
        };
        state.put(
            Direction::Undo,
            Entry {
                id,
                at: now_ms(),
                kind,
                source: source.to_owned(),
                destination: destination.map(Path::to_owned),
                steps,
                job,
                undoing: None,
                kept: false,
            },
        );
        state.redo.clear();
        let notice = state.changed();
        (self.0.notify)(notice);
        Some(id)
    }

    /// What can be undone and redone now.
    pub fn state(&self) -> HistoryState {
        self.0.lock().view()
    }

    /// The operations Undo can take back, oldest first: for the history panel (#57).
    pub fn entries(&self) -> Vec<Entry> {
        self.0.lock().undo.clone()
    }

    /// Takes back the last operation of a list, or operation `id` of it. With `for_good` (the
    /// user said so) the copies the Recycle Bin can't take are deleted. `enqueue` gives the
    /// transfer queue a job marked with the undoing it belongs to. Blocking IO, one at a time.
    pub fn undo(
        &self,
        direction: Direction,
        id: Option<u32>,
        for_good: bool,
        enqueue: impl Fn(Job, u32),
    ) -> UndoResult {
        let _turn = self.0.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let mut entry = {
            let mut state = self.0.lock();
            let Some(index) = state.find(direction, id) else {
                return UndoResult::Nothing;
            };
            let entry = &state.list(direction)[index];
            if state.waiting.values().any(|waiting| waiting.moves(entry)) {
                return UndoResult::Busy;
            }
            let mut entry = state.list_mut(direction).remove(index);
            entry.kept = false;
            let notice = state.changed();
            (self.0.notify)(notice);
            entry
        };
        let steps = std::mem::take(&mut entry.steps).into_vec();
        let revert = Revert::begin_with(steps, &*self.0.tools, for_good, self.0.mover);
        let jobs = revert.jobs();
        if jobs.is_empty() {
            let reverted = revert.finish(Steps::new(), &*self.0.tools);
            let undone = self.0.settle(entry, direction, reverted, None);
            return UndoResult::Done { undone };
        }
        let undoing = {
            // Before the first job: it may end before `enqueue` returns.
            let moving: HashSet<PathBuf> = revert.moving().map(folded).collect();
            let above = moving
                .iter()
                .flat_map(|path| path.ancestors().skip(1))
                .map(Path::to_owned)
                .collect();
            let mut state = self.0.lock();
            state.last_undoing += 1;
            let undoing = state.last_undoing;
            state.waiting.insert(
                undoing,
                Waiting {
                    entry,
                    direction,
                    revert,
                    jobs: jobs.len(),
                    moved: Steps::new(),
                    moving,
                    above,
                },
            );
            undoing
        };
        for job in jobs {
            enqueue(job, undoing);
        }
        UndoResult::Queued
    }

    /// The user keeps what is left of operation `id`: the copies the Recycle Bin can't take. It
    /// stays on its list, but Undo without an id goes on to the one before it.
    pub fn leave(&self, direction: Direction, id: u32) {
        let mut state = self.0.lock();
        if let Some(index) = state.find(direction, Some(id)) {
            state.list_mut(direction)[index].kept = true;
            let notice = state.changed();
            (self.0.notify)(notice);
        }
    }

    /// A job of undoing `undoing` ended, having done `moved`. Quick, so it may be called under
    /// the queue's lock: what is left to do is done on a thread of its own.
    pub fn transfer_ended(&self, undoing: u32, moved: Steps) {
        let mut state = self.0.lock();
        let Some(waiting) = state.waiting.get_mut(&undoing) else {
            // Its failed items were tried again.
            self.0.add_late(&mut state, undoing, moved);
            return;
        };
        waiting.moved.append(moved);
        waiting.jobs = waiting.jobs.saturating_sub(1);
        if waiting.jobs > 0 {
            return;
        }
        let Some(waiting) = state.waiting.remove(&undoing) else {
            return;
        };
        drop(state);
        let shared = Arc::clone(&self.0);
        let started = std::thread::Builder::new()
            .name("undo".into())
            .spawn(move || {
                let finished = run_job("undo", || {
                    shared.finish_waiting(waiting, undoing);
                    Ok(())
                });
                if finished.is_err() {
                    tracing::error!("an Undo didn't finish after its transfer");
                }
            });
        if let Err(error) = started {
            tracing::error!(%error, "a thread to finish an Undo didn't start");
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn finish_waiting(&self, waiting: Waiting, undoing: u32) {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let reverted = waiting.revert.finish(waiting.moved, &*self.tools);
        self.settle(waiting.entry, waiting.direction, reverted, Some(undoing));
    }

    /// Puts what an Undo came to on the lists: what it did on the other one, and what it
    /// couldn't do yet back where it was.
    fn settle(
        &self,
        entry: Entry,
        direction: Direction,
        reverted: Reverted,
        undoing: Option<u32>,
    ) -> Undone {
        let Reverted {
            done,
            left,
            skipped,
            count,
            reborn,
        } = reverted;
        let undoing = undoing.map(|undoing| (undoing, direction));
        let undone = Undone {
            id: entry.id,
            redo: direction == Direction::Redo,
            kind: entry.kind,
            files: count.files,
            folders: count.folders,
            skipped: skipped.len() as u32,
            no_recycle_bin: skipped
                .iter()
                .filter(|skip| skip.reason == Reason::NoRecycleBin)
                .count() as u32,
            skips: skipped
                .iter()
                .take(NAMED)
                .map(|skip| UndoSkip {
                    path: display_path(&skip.path),
                    reason: skip.reason.clone(),
                })
                .collect(),
        };
        tracing::info!(
            ?direction,
            kind = ?entry.kind,
            files = undone.files,
            folders = undone.folders,
            skipped = undone.skipped,
            left = left.len(),
            "taken back"
        );
        let mut state = self.lock();
        state.rename_items(&reborn);
        if !left.is_empty() {
            state.put(
                direction,
                Entry {
                    steps: left.into(),
                    undoing,
                    ..entry.clone()
                },
            );
        }
        if !done.is_empty() {
            state.put(
                direction.other(),
                Entry {
                    steps: done.clone(),
                    undoing,
                    ..entry
                },
            );
        }
        let notice = state.changed();
        (self.notify)(notice);
        drop(state);
        (self.notify)(Notice::Reverted {
            undone: undone.clone(),
            done,
            later: undoing.is_some(),
        });
        undone
    }

    /// Items an undoing's transfer moved back only when it was tried again: they leave what that
    /// operation still has to take back, and join what it took back.
    fn add_late(&self, state: &mut State, undoing: u32, moved: Steps) {
        if moved.is_empty() {
            return;
        }
        let of_it = |entry: &Entry| entry.undoing.filter(|(id, _)| *id == undoing);
        let Some((header, (_, direction))) = state
            .undo
            .iter()
            .chain(&state.redo)
            .find_map(|entry| Some((entry, of_it(entry)?)))
        else {
            tracing::info!("items moved back late have no operation to belong to");
            return;
        };
        let mut entry = Entry {
            steps: Steps::new(),
            ..header.clone()
        };
        let mut reborn = Reborn::default();
        if let Some(index) = state.find(direction, Some(entry.id)) {
            let list = state.list_mut(direction);
            let left = &mut list[index].steps;
            reborn = Reborn::of(&left.take_back(moved.as_slice()), moved.as_slice());
            if left.is_empty() {
                list.remove(index);
            }
        }
        state.rename_items(&reborn);
        let count = moved.count();
        let undone = Undone {
            id: entry.id,
            redo: direction == Direction::Redo,
            kind: entry.kind,
            files: count.files,
            folders: count.folders,
            skipped: 0,
            skips: Vec::new(),
            no_recycle_bin: 0,
        };
        entry.steps = moved.clone();
        state.put(direction.other(), entry);
        let notice = state.changed();
        (self.notify)(notice);
        (self.notify)(Notice::Reverted {
            undone,
            done: moved,
            later: true,
        });
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}
