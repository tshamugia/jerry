//! Taking an operation back: the inverse of each of its [`Step`]s, last one first.
//!
//! What keeps the user's files safe:
//!
//! - Only an item that still is what Jerry left, by file ID, size and modified time, is touched
//!   (data safety rule 4). One that changed stays, with the reason.
//! - A folder of copies goes to the Recycle Bin whole only if everything in it is such a copy. If
//!   it holds anything else, only the copies go and the folder stays with the rest.
//! - Nothing is ever replaced: a name that was taken meanwhile keeps its item, and the one that
//!   should come back stays where it is.
//! - What the Recycle Bin can't take is left, for the user to decide (rule 5): only with
//!   `for_good` it is deleted.
//!
//! A move back to another volume is a transfer, with progress, Pause and Retry, so it goes through
//! the transfer queue: [`Revert::begin`] does what is instant and says what the queue has to move
//! ([`Revert::jobs`]), and [`Revert::finish`] does the rest once that has ended.
//!
//! Steps are taken back in the reverse of the order they were done in, so each finds the folders
//! as its step left them. What has to wait for the queue holds up only the steps that need its
//! place or what comes there ([`Revert::waits`]); those are done in `finish`, in the same order.
//!
//! Everything here is blocking IO: run it on a background thread.

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use specta::Type;
use windows::Win32::Foundation::{ERROR_NOT_SAME_DEVICE, FILETIME, WIN32_ERROR};

use super::step::{Count, Dates, Place, Print, Reborn, Step, Steps, folded};
use crate::attributes::{AttributeChange, details, set_attributes};
use crate::delete::{children, delete_permanently, probe, remove};
use crate::error::{ErrorCode, JerryError};
use crate::rename::{change_case, is_taken, move_file};
use crate::transfer::{Control, Event, Job, Kind, Status, copy, run};
use crate::volume::missing_or_gone;

/// The Recycle Bin, which `jerry_win` knows (core doesn't call the Shell, CLAUDE.md), or a fake
/// in tests.
pub trait Tools: Send + Sync {
    /// Sends `paths` to the Recycle Bin and returns, for each in order, where it is there, if
    /// that is known. [`ErrorCode::NoRecycleBin`] where none can take it; it stays then.
    fn recycle(&self, paths: &[PathBuf]) -> Vec<Result<Option<PathBuf>, JerryError>>;

    /// Puts what is at `in_bin` in the Recycle Bin back as `original`, whose folder exists. Never
    /// replaces: fails if the name is taken.
    fn restore(&self, in_bin: &Path, original: &Path) -> Result<(), JerryError>;
}

/// What renames: [`move_file`], or a fake in tests, where every folder is on one volume.
pub(super) type Mover = fn(&Path, &Path) -> windows::core::Result<()>;

/// Why an item wasn't put back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[serde(rename = "UndoSkipReason")]
pub enum Reason {
    /// It isn't what the operation left: another item has its name, or it was written to.
    Changed,
    /// It isn't there any more.
    Gone,
    /// Another item has the name it had before.
    NameTaken,
    /// A folder that was made has something in it now.
    NotEmpty,
    /// It isn't in the Recycle Bin any more.
    NotInBin,
    /// The Recycle Bin can't take it: Undo can only delete it for good.
    NoRecycleBin,
    /// The file system gave it no identity, so whether it changed can't be told.
    Unknown,
    /// The transfer that was moving it back didn't.
    NotMoved,
    /// Windows refused.
    Failed { error: JerryError },
}

impl Reason {
    /// Whether it may work later: the item stays on the list, and the next Undo tries it again.
    fn may_pass(&self) -> bool {
        matches!(
            self,
            Self::NoRecycleBin | Self::NotMoved | Self::Failed { .. }
        )
    }
}

/// An item that wasn't put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skip {
    /// Where it is, or was.
    pub path: PathBuf,
    pub reason: Reason,
}

/// What became of a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fate {
    Waiting,
    /// Taken back.
    Done,
    /// Not taken back, and never will be.
    Skipped,
    /// Not taken back, but it may be later.
    Left,
}

/// What taking an operation back came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Reverted {
    /// What it did: undoing this is Redo.
    pub done: Steps,
    /// What is still to take back: it may work later.
    pub left: Vec<Step>,
    pub skipped: Vec<Skip>,
    /// What was put back, as the toast counts it.
    pub count: Count,
    /// What came back as another item, for the other operations of the history.
    pub(super) reborn: Reborn,
}

/// A folder or file the transfer queue moves back, and the steps that takes back.
struct Carried {
    steps: Vec<usize>,
    at: PathBuf,
    back: PathBuf,
}

/// An operation being taken back.
pub struct Revert {
    steps: Vec<Step>,
    fate: Vec<Fate>,
    done: Steps,
    skipped: Vec<Skip>,
    carried: Vec<Carried>,
    /// Where the items that wait for [`finish`](Self::finish) are until then, the carried ones
    /// too, and where the first come back to.
    on_way: Stays,
    awaited: Stays,
    /// Items of the operation that weren't put back, and where they would have gone.
    stays: Stays,
    refused: Stays,
    /// Folders made again: their dates come back last, because what goes into a folder changes
    /// its date.
    dates: Vec<(PathBuf, Dates)>,
    mover: Mover,
    for_good: bool,
}

impl Revert {
    /// Takes `steps` back as far as that is instant. With `for_good` (the user said so), what the
    /// Recycle Bin can't take is deleted.
    pub fn begin(steps: Vec<Step>, tools: &dyn Tools, for_good: bool) -> Self {
        Self::begin_with(steps, tools, for_good, move_file)
    }

    pub(super) fn begin_with(
        steps: Vec<Step>,
        tools: &dyn Tools,
        for_good: bool,
        mover: Mover,
    ) -> Self {
        let steps = without_own_replaced(steps);
        let mut revert = Self {
            fate: vec![Fate::Waiting; steps.len()],
            steps,
            done: Steps::new(),
            skipped: Vec::new(),
            carried: Vec::new(),
            on_way: Stays::default(),
            awaited: Stays::default(),
            stays: Stays::default(),
            refused: Stays::default(),
            dates: Vec::new(),
            mover,
            for_good,
        };
        let whole = whole_folders(&revert.steps);
        revert.take_back(&whole, tools);
        revert
    }

    /// What the transfer queue has to move back, before [`finish`](Self::finish). Usually nothing,
    /// else one job: one for each volume the items came from.
    pub fn jobs(&self) -> Vec<Job> {
        let mut jobs: Vec<Job> = Vec::new();
        for Carried { at, back, .. } in &self.carried {
            let folder = back.parent().unwrap_or(back);
            let found = jobs.iter_mut().find_map(|job| {
                common_folder(&job.destination, folder).map(|common| (job, common))
            });
            match found {
                Some((job, common)) => {
                    job.destination = common;
                    job.sources.push(at.clone());
                }
                None => jobs.push(Job {
                    kind: Kind::Move,
                    sources: vec![at.clone()],
                    destination: folder.to_owned(),
                    names: Vec::new(),
                }),
            }
        }
        let back: HashMap<&Path, &Path> = self
            .carried
            .iter()
            .map(|carried| (carried.at.as_path(), carried.back.as_path()))
            .collect();
        for job in &mut jobs {
            job.names = job
                .sources
                .iter()
                .filter_map(|source| back.get(source.as_path()))
                .filter_map(|back| back.strip_prefix(&job.destination).ok())
                .map(|name| name.as_os_str().to_owned())
                .collect();
        }
        jobs
    }

    /// Where the transfers of [`jobs`](Self::jobs) take items from and put them.
    pub(super) fn moving(&self) -> impl Iterator<Item = &Path> {
        self.carried
            .iter()
            .flat_map(|carried| [carried.at.as_path(), carried.back.as_path()])
    }

    /// The rest, once the transfers of [`jobs`](Self::jobs) have ended, having done `moved`: a
    /// folder they took items out of moves back, what Replace had sent to the Recycle Bin comes
    /// back, and the folders the operation made go if they are empty.
    pub fn finish(mut self, moved: Steps, tools: &dyn Tools) -> Reverted {
        self.settle_carried(&moved);
        self.done.append(moved);
        self.follow_folders();
        for index in (0..self.steps.len()).rev() {
            if self.fate[index] != Fate::Waiting {
                continue;
            }
            match self.steps[index].clone() {
                Step::Recycled {
                    original,
                    in_bin,
                    print,
                    made_by,
                    aside,
                    ..
                } => {
                    let original = original.path();
                    if let Some(fate) = self.stays.at(&original) {
                        // What this operation put there is still there, and that was said.
                        self.fate[index] = fate;
                        continue;
                    }
                    let restored = self.restore(
                        in_bin.as_deref(),
                        print.as_ref(),
                        &original,
                        made_by,
                        aside,
                        tools,
                    );
                    self.settle(index, &original, restored);
                }
                Step::Made {
                    at,
                    folder,
                    print,
                    aside,
                    ..
                } => {
                    let path = at.path();
                    let removed = self.unmake(&path, folder, print.as_ref(), aside);
                    if removed == Err(Reason::NotEmpty)
                        && let Some(fate) = self.stays.within(&path)
                    {
                        // Because of an item of this operation that stays, and that was said.
                        self.fate[index] = fate;
                    } else if aside && removed.is_err() {
                        self.fate[index] = Fate::Skipped;
                    } else {
                        self.settle(index, &path, removed);
                    }
                    if self.fate[index] != Fate::Done {
                        self.stays.add(&path, self.fate[index]);
                    }
                }
                Step::Moved {
                    from, to, print, ..
                } => {
                    let (path, from) = (to.path(), from.path());
                    if self.stays.within(&path) == Some(Fate::Left) {
                        // With what is still to be moved out of it.
                        self.stay(index, &path, &from, Fate::Left);
                        continue;
                    }
                    self.move_one_back(index, &path, print, &from);
                    if self.carried.pop().is_some() {
                        self.settle(index, &path, Err(Reason::NotMoved));
                    }
                }
                Step::Removed {
                    at,
                    folder,
                    dates,
                    aside,
                    ..
                } => self.make_one_again(index, &at.path(), folder, dates, aside),
                // Nothing else waits this long.
                Step::Added { .. } | Step::Attributes { .. } => {}
            }
        }
        for (path, dates) in self.dates.iter().rev() {
            set_dates(path, dates);
        }
        self.into_reverted()
    }

    /// What was replaced in a folder that is back already, having moved whole, comes back to where
    /// that folder is now. Unless something of this operation still has its place.
    fn follow_folders(&mut self) {
        let mut back: HashMap<PathBuf, PathBuf> = HashMap::new();
        for index in 0..self.steps.len() {
            let original = match &self.steps[index] {
                Step::Moved { from, to, .. } if self.fate[index] == Fate::Done => {
                    back.insert(folded(&to.path()), from.path());
                    continue;
                }
                Step::Recycled {
                    original,
                    aside: true,
                    ..
                } if self.fate[index] == Fate::Waiting && !back.is_empty() => original.path(),
                _ => continue,
            };
            if self.stays.at(&original).is_some() {
                continue;
            }
            let now = original.ancestors().skip(1).find_map(|folder| {
                let from = back.get(&folded(folder))?;
                Some(from.join(original.strip_prefix(folder).ok()?))
            });
            if let (Some(now), Step::Recycled { original, .. }) = (now, &mut self.steps[index]) {
                *original = Place::new(&now);
            }
        }
    }

    fn into_reverted(self) -> Reverted {
        let reborn = Reborn::of(&self.steps, self.done.as_slice());
        let mut count = Count::default();
        let mut left = Vec::new();
        for (step, fate) in self.steps.into_iter().zip(self.fate) {
            match fate {
                Fate::Done => count.add(&step),
                Fate::Left => left.push(step),
                Fate::Waiting | Fate::Skipped => {}
            }
        }
        // A folder that is gone speaks for what was in it.
        let gone: HashSet<PathBuf> = self
            .skipped
            .iter()
            .filter(|skip| skip.reason == Reason::Gone)
            .map(|skip| skip.path.clone())
            .collect();
        let skipped = self
            .skipped
            .into_iter()
            .filter(|skip| {
                skip.reason != Reason::Gone
                    || !skip
                        .path
                        .parent()
                        .is_some_and(|folder| gone.contains(folder))
            })
            .collect();
        Reverted {
            done: self.done,
            left,
            skipped,
            count,
            reborn,
        }
    }

    /// Writes down how step `index`, about the item at `path`, came out.
    fn settle(&mut self, index: usize, path: &Path, result: Result<(), Reason>) {
        self.settle_all(&[index], path, result);
    }

    fn settle_all(&mut self, steps: &[usize], path: &Path, result: Result<(), Reason>) {
        match result {
            Ok(()) => {
                for &step in steps {
                    self.fate[step] = Fate::Done;
                }
            }
            Err(reason) => {
                let fate = if reason.may_pass() {
                    Fate::Left
                } else {
                    Fate::Skipped
                };
                tracing::info!(?reason, "an item isn't put back");
                self.skipped.push(Skip {
                    path: path.to_owned(),
                    reason,
                });
                for &step in steps {
                    if let Some((at, _)) = self.steps[step].now() {
                        self.stays.add(&at.path(), fate);
                    }
                    if let Some((before, _)) = self.steps[step].before() {
                        self.refused.add(&before.path(), fate);
                    }
                    self.fate[step] = fate;
                }
            }
        }
    }

    /// Step `index`, which moved an item from `from` to `path`, isn't taken back because of
    /// another one, which was said.
    fn stay(&mut self, index: usize, path: &Path, from: &Path, fate: Fate) {
        self.fate[index] = fate;
        self.stays.add(path, fate);
        self.refused.add(from, fate);
    }

    /// Whether what goes back to `back` has to wait for [`finish`](Self::finish): another item has
    /// its place until then, or the folder it goes into comes back only then.
    fn waits(&self, back: &Path) -> bool {
        self.on_way.above(back).is_some() || self.awaited.above(back).is_some()
    }

    /// Makes the folder (or empty file) that step `index` removed again, for what comes back into
    /// it.
    fn make_one_again(
        &mut self,
        index: usize,
        path: &Path,
        folder: bool,
        dates: Dates,
        aside: bool,
    ) {
        if let Some(fate) = self.refused.above(path) {
            // The folder it was in isn't put back, and that was said.
            self.fate[index] = fate;
            return;
        }
        match self.make(path, folder, dates, aside) {
            // A source folder that stayed, or is there again.
            Err(Reason::NameTaken) if aside && is_folder(path) => self.fate[index] = Fate::Done,
            result => self.settle(index, path, result),
        }
    }

    fn make(&mut self, path: &Path, folder: bool, dates: Dates, aside: bool) -> Result<(), Reason> {
        self.folder_for(path)?;
        let made = if folder {
            std::fs::create_dir(path)
        } else {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map(drop)
        };
        made.map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                Reason::NameTaken
            } else {
                failed(JerryError::from(error), path)
            }
        })?;
        if folder {
            self.done.made_folder(path, None, aside);
            self.dates.push((path.to_owned(), dates));
        } else {
            // Before it is written down: its date says whether it changed since.
            set_dates(path, &dates);
            self.done.made_file(path);
        }
        Ok(())
    }

    /// Makes the folder `path` goes back into again if it is gone, and the folders above it.
    fn folder_for(&mut self, path: &Path) -> Result<(), Reason> {
        let missing: Vec<&Path> = path
            .ancestors()
            .skip(1)
            .take_while(|folder| details(folder).is_err())
            .collect();
        for folder in missing.into_iter().rev() {
            std::fs::create_dir(folder).map_err(|error| failed(JerryError::from(error), folder))?;
            self.done.made_folder(folder, None, true);
        }
        Ok(())
    }

    /// Takes back what is instant: renames, moves within a volume, copies (to the Recycle Bin),
    /// attributes, and the folders that were removed. Notes what the transfer queue has to move.
    fn take_back(&mut self, whole: &Whole, tools: &dyn Tools) {
        // What was in a folder that moves back whole comes with it.
        let mut coming = Stays::default();
        for &top in whole.keys() {
            if let Step::Made {
                origin: Some(origin),
                ..
            } = &self.steps[top]
            {
                coming.add(&origin.path(), Fate::Done);
            }
        }
        let inside: HashSet<usize> = whole
            .iter()
            .flat_map(|(top, steps)| steps.iter().filter(move |step| *step != top))
            .copied()
            .collect();
        // Copies that follow one another go to the Recycle Bin together.
        let mut copies: Vec<(Vec<usize>, PathBuf)> = Vec::new();
        for index in (0..self.steps.len()).rev() {
            if self.fate[index] != Fate::Waiting || inside.contains(&index) {
                continue;
            }
            match self.steps[index].clone() {
                Step::Added { at, print, .. } => {
                    let path = at.path();
                    match Print::check(print.as_ref(), &path) {
                        Ok(()) => copies.push((vec![index], path)),
                        Err(reason) => self.settle(index, &path, Err(reason)),
                    }
                }
                Step::Made {
                    at, origin, print, ..
                } => {
                    let Some(steps) = whole.get(&index) else {
                        // It goes last, if it is empty by then.
                        self.on_way.add(&at.path(), Fate::Waiting);
                        continue;
                    };
                    match origin {
                        None => copies.push((steps.clone(), at.path())),
                        Some(origin) => {
                            self.recycle(std::mem::take(&mut copies), tools);
                            self.move_back(steps.clone(), at.path(), print, origin.path());
                        }
                    }
                }
                Step::Moved {
                    from, to, print, ..
                } => {
                    self.recycle(std::mem::take(&mut copies), tools);
                    let (path, from) = (to.path(), from.path());
                    // What was merged into it goes out first.
                    if self.on_way.within(&path).is_some() || self.waits(&from) {
                        self.on_way.add(&path, Fate::Waiting);
                        self.awaited.add(&from, Fate::Waiting);
                        continue;
                    }
                    self.move_one_back(index, &path, print, &from);
                }
                Step::Removed {
                    at,
                    folder,
                    dates,
                    aside,
                    ..
                } => {
                    let path = at.path();
                    if coming.above(&path).is_some() {
                        self.fate[index] = Fate::Done;
                    } else if self.waits(&path) {
                        self.awaited.add(&path, Fate::Waiting);
                    } else {
                        self.recycle(std::mem::take(&mut copies), tools);
                        self.make_one_again(index, &path, folder, dates, aside);
                    }
                }
                Step::Attributes {
                    at,
                    print,
                    before,
                    after,
                } => {
                    let path = at.path();
                    let result = Print::check(print.as_ref(), &path)
                        .and_then(|()| self.set_back(&path, before, after));
                    self.settle(index, &path, result);
                }
                // They come back in `finish`, when what took their names is gone.
                Step::Recycled { .. } => {}
            }
        }
        self.recycle(copies, tools);
    }

    /// Takes back step `index`, which moved one item from `from` to `path`.
    fn move_one_back(&mut self, index: usize, path: &Path, print: Option<Print>, from: &Path) {
        match Print::check(print.as_ref(), path) {
            Ok(()) => {
                if let Some(fate) = self.stays.at(from) {
                    // Another item of the operation has its old place and stays there.
                    self.stay(index, path, from, fate);
                } else {
                    self.move_back(vec![index], path.to_owned(), print, from.to_owned());
                }
            }
            Err(reason) => self.settle(index, path, Err(reason)),
        }
    }

    /// Moves the item at `at`, which is `print`, back to `back`, or notes that the transfer queue
    /// has to.
    fn move_back(&mut self, steps: Vec<usize>, at: PathBuf, print: Option<Print>, back: PathBuf) {
        let result = match self.folder_for(&back) {
            Err(reason) => Err(reason),
            Ok(()) => match (self.mover)(&at, &back) {
                Ok(()) => Ok(()),
                Err(error) if WIN32_ERROR::from_error(&error) == Some(ERROR_NOT_SAME_DEVICE) => {
                    if details(&back).is_err() {
                        self.on_way.add(&at, Fate::Waiting);
                        self.carried.push(Carried { steps, at, back });
                        return;
                    }
                    Err(Reason::NameTaken)
                }
                Err(error) if is_taken(&error) => match change_case(&at, &back) {
                    Some(changed) => changed.map_err(|error| Reason::Failed { error }),
                    None => Err(Reason::NameTaken),
                },
                Err(error) => Err(failed(JerryError::from(error), &at)),
            },
        };
        if result.is_ok() {
            self.done.moved(&at, print, &back);
        }
        self.settle_all(&steps, &at, result);
    }

    /// Sends copies to the Recycle Bin, each with the steps that made it.
    fn recycle(&mut self, copies: Vec<(Vec<usize>, PathBuf)>, tools: &dyn Tools) {
        if copies.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = copies.iter().map(|(_, path)| path.clone()).collect();
        let mut outcomes = tools.recycle(&paths).into_iter();
        for (steps, path) in copies {
            let outcome = outcomes
                .next()
                .unwrap_or_else(|| Err(JerryError::internal()));
            let result = match outcome {
                Ok(in_bin) => {
                    let (aside, made_by) = match steps.as_slice() {
                        [only] if matches!(self.steps[*only], Step::Added { .. }) => (
                            matches!(self.steps[*only], Step::Added { aside: true, .. }),
                            Vec::new(),
                        ),
                        steps => (
                            false,
                            steps.iter().map(|&step| self.steps[step].clone()).collect(),
                        ),
                    };
                    // The first step is the one that put the item itself there.
                    let was = steps
                        .first()
                        .and_then(|&step| self.steps[step].now())
                        .and_then(|(_, print)| print.copied());
                    self.done.recycled_made(&path, was, in_bin, made_by, aside);
                    Ok(())
                }
                Err(error) if error.code == ErrorCode::NoRecycleBin && self.for_good => {
                    tracing::info!("a copy with no Recycle Bin to go to is deleted for good");
                    delete_permanently(std::slice::from_ref(&path))
                        .into_iter()
                        .collect::<Result<(), JerryError>>()
                        .map_err(|error| Reason::Failed { error })
                }
                Err(error) if error.code == ErrorCode::NoRecycleBin => Err(Reason::NoRecycleBin),
                Err(error) if error.code == ErrorCode::NotFound => Err(Reason::Gone),
                Err(error) => Err(Reason::Failed { error }),
            };
            self.settle_all(&steps, &path, result);
        }
    }

    /// Sets Read-only and Hidden back to what they were in `before`, where `after` differs.
    fn set_back(&mut self, path: &Path, before: u32, after: u32) -> Result<(), Reason> {
        use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY};
        let was = |bit: u32| ((before ^ after) & bit != 0).then_some(before & bit != 0);
        let change = AttributeChange {
            read_only: was(FILE_ATTRIBUTE_READONLY.0),
            hidden: was(FILE_ATTRIBUTE_HIDDEN.0),
        };
        // None: it is already as it was.
        if let Some(changed) =
            set_attributes(path, change).map_err(|error| Reason::Failed { error })?
        {
            self.done.attributes(&changed);
        }
        Ok(())
    }

    /// The transfers have ended, having done `moved`: what they brought back is done.
    fn settle_carried(&mut self, moved: &Steps) {
        let mut went = HashSet::new();
        let mut emptied = HashSet::new();
        for step in moved.as_slice() {
            match step {
                Step::Moved { from, .. } => went.insert(folded(&from.path())),
                Step::Removed { at, .. } => emptied.insert(folded(&at.path())),
                _ => false,
            };
        }
        for carried in std::mem::take(&mut self.carried) {
            let all_went = went.contains(&folded(&carried.at));
            for index in carried.steps {
                match &self.steps[index] {
                    Step::Moved { to, .. } => {
                        let path = to.path();
                        let result = if all_went || went.contains(&folded(&path)) {
                            Ok(())
                        } else {
                            Err(Reason::NotMoved)
                        };
                        self.settle(index, &path, result);
                    }
                    // One that is still there goes below, if it is empty.
                    Step::Made { at, .. } if all_went || emptied.contains(&folded(&at.path())) => {
                        self.fate[index] = Fate::Done;
                    }
                    _ => {}
                }
            }
        }
    }

    fn restore(
        &mut self,
        in_bin: Option<&Path>,
        print: Option<&Print>,
        original: &Path,
        made_by: Vec<Step>,
        aside: bool,
        tools: &dyn Tools,
    ) -> Result<(), Reason> {
        let in_bin = in_bin.ok_or(Reason::NotInBin)?;
        Print::check(print, in_bin).map_err(|reason| match reason {
            Reason::Gone => Reason::NotInBin,
            reason => reason,
        })?;
        if details(original).is_ok() {
            return Err(Reason::NameTaken);
        }
        self.folder_for(original)?;
        tools
            .restore(in_bin, original)
            .or_else(|error| match error.code {
                ErrorCode::Os { os } if os == ERROR_NOT_SAME_DEVICE.0 => bring(in_bin, original),
                _ => Err(error),
            })
            .map_err(|error| {
                if details(original).is_ok() {
                    Reason::NameTaken
                } else {
                    Reason::Failed { error }
                }
            })?;
        if made_by.is_empty() {
            self.done.added(original, aside);
        } else {
            for step in made_by {
                self.done.push(step);
            }
        }
        Ok(())
    }

    /// Removes a folder or file the operation made, if it is still empty.
    fn unmake(
        &mut self,
        path: &Path,
        folder: bool,
        print: Option<&Print>,
        aside: bool,
    ) -> Result<(), Reason> {
        Print::check(print, path)?;
        let refused = |error| failed(error, path);
        let item = probe(path).map_err(refused)?;
        if folder {
            if !children(path).map_err(refused)?.is_empty() {
                return Err(Reason::NotEmpty);
            }
        } else if item.size > 0 {
            return Err(Reason::Changed);
        }
        let dates = Dates::of(path);
        remove(&item).map_err(refused)?;
        self.done
            .removed(path, folder, print.copied(), dates, aside);
        Ok(())
    }
}

/// Brings an item in the Recycle Bin back to another volume than it was deleted on: a move put it
/// there and then replaced it with another of its files. Rare enough to go without progress.
fn bring(in_bin: &Path, original: &Path) -> Result<(), JerryError> {
    let job = Job {
        kind: Kind::Move,
        sources: vec![in_bin.to_owned()],
        destination: original.parent().unwrap_or(original).to_owned(),
        names: vec![original.file_name().unwrap_or_default().to_owned()],
    };
    let control = Control::new();
    let no_bin = |path: &Path| Err(JerryError::new(ErrorCode::NoRecycleBin).at(path));
    let summary = run(&job, &control, &no_bin, |event| {
        // Its name was taken just now.
        if let Event::Conflict(_) = event {
            control.cancel();
        }
    })?;
    match summary.failed.into_iter().next() {
        Some(failure) => Err(failure.error),
        None if summary.status == Status::Done => Ok(()),
        None => Err(JerryError::new(ErrorCode::Cancelled).at(original)),
    }
}

/// `steps` without the items the operation itself put somewhere and then replaced with another of
/// its own: two files of one name, from two folders. Such a copy stays in the Recycle Bin, and
/// such a moved item comes back from there to where it was first.
fn without_own_replaced(steps: Vec<Step>) -> Vec<Step> {
    if !steps
        .iter()
        .any(|step| matches!(step, Step::Recycled { aside: true, .. }))
    {
        return steps;
    }
    let mut put: HashMap<PathBuf, usize> = HashMap::new();
    let mut left: Vec<Option<Step>> = Vec::with_capacity(steps.len());
    for mut step in steps {
        if let Step::Recycled {
            original,
            was,
            aside: aside @ true,
            ..
        } = &mut step
        {
            let mut copy = false;
            // Back through its moves, if the operation moved it more than once.
            while let Some(own) = put
                .remove(&folded(&original.path()))
                .and_then(|index| left[index].take())
            {
                let Step::Moved {
                    from, was: before, ..
                } = own
                else {
                    copy = true;
                    break;
                };
                *original = from;
                *was = before;
                *aside = false;
            }
            if copy {
                continue;
            }
        }
        if let Step::Moved { to: at, .. } | Step::Added { at, .. } = &step {
            put.insert(folded(&at.path()), left.len());
        }
        left.push(Some(step));
    }
    left.into_iter().flatten().collect()
}

/// Places of some of the operation's items, and the folders they are in ([`folded`]).
#[derive(Default)]
struct Stays {
    items: HashMap<PathBuf, Fate>,
    folders: HashMap<PathBuf, Fate>,
}

impl Stays {
    fn add(&mut self, path: &Path, fate: Fate) {
        let path = folded(path);
        self.items.insert(path.clone(), fate);
        for folder in path.ancestors().skip(1) {
            match self.folders.get_mut(folder) {
                // The ones above know already.
                Some(known) if *known >= fate => break,
                Some(known) => *known = fate,
                None => {
                    self.folders.insert(folder.to_owned(), fate);
                }
            }
        }
    }

    fn at(&self, path: &Path) -> Option<Fate> {
        self.items.get(&folded(path)).copied()
    }

    fn within(&self, folder: &Path) -> Option<Fate> {
        self.folders.get(&folded(folder)).copied()
    }

    /// That of the item `path` is, or the innermost one it is in.
    fn above(&self, path: &Path) -> Option<Fate> {
        if self.items.is_empty() {
            return None;
        }
        folded(path)
            .ancestors()
            .find_map(|at| self.items.get(at).copied())
    }
}

/// The folders the operation made that hold exactly what it put there, each with the steps that
/// made it and everything in it, in order. Only the outermost ones.
type Whole = HashMap<usize, Vec<usize>>;

/// Finds the folders that can go back as one: to the Recycle Bin, or where they came from.
fn whole_folders(steps: &[Step]) -> Whole {
    let mut whole = Whole::new();
    if !steps.iter().any(|step| {
        matches!(
            step,
            Step::Made {
                folder: true,
                aside: false,
                ..
            }
        )
    }) {
        return whole;
    }
    let there: HashMap<PathBuf, usize> = steps
        .iter()
        .enumerate()
        .filter_map(|(index, step)| match step {
            Step::Moved { to: at, .. } | Step::Added { at, .. } | Step::Made { at, .. } => {
                Some((folded(&at.path()), index))
            }
            _ => None,
        })
        .collect();
    // A folder is made after the one it is in, so backwards every folder comes after what it
    // holds.
    for index in (0..steps.len()).rev() {
        if let Some((subfolders, files)) = own_content(steps, index, &there, &whole) {
            let mut own = vec![index];
            own.extend(files);
            for subfolder in subfolders {
                own.extend(whole.remove(&subfolder).unwrap_or_default());
            }
            own.sort_unstable();
            whole.insert(index, own);
        }
    }
    // One with no files in it is removed as the empty folder it is.
    whole.retain(|_, own| {
        own.iter()
            .any(|&step| !matches!(steps[step], Step::Made { .. }))
    });
    whole
}

/// The steps that put the subfolders and the files into the folder step `index` made, if
/// everything in it now is the operation's and unchanged.
fn own_content(
    steps: &[Step],
    index: usize,
    there: &HashMap<PathBuf, usize>,
    whole: &Whole,
) -> Option<(Vec<usize>, Vec<usize>)> {
    let Step::Made {
        at,
        folder: true,
        print,
        origin,
        aside: false,
    } = &steps[index]
    else {
        return None;
    };
    let origin = origin.as_ref().map(Place::path);
    if origin
        .as_deref()
        .is_some_and(|origin| details(origin).is_ok())
    {
        return None; // It can't go back as one: its folder is still there.
    }
    let folder = at.path();
    Print::check(print.as_ref(), &folder).ok()?;
    let mut subfolders = Vec::new();
    let mut files = Vec::new();
    for child in children(&folder).ok()? {
        let &step = there.get(&folded(&child.path))?;
        let came_from = origin
            .as_ref()
            .and_then(|origin| Some(origin.join(child.path.file_name()?)));
        match &steps[step] {
            Step::Made { origin, .. }
                if whole.contains_key(&step) && origin.as_ref().map(Place::path) == came_from =>
            {
                subfolders.push(step);
            }
            Step::Added { print, .. }
                if came_from.is_none() && Print::check(print.as_ref(), &child.path).is_ok() =>
            {
                files.push(step);
            }
            Step::Moved { from, print, .. }
                if came_from == Some(from.path())
                    && Print::check(print.as_ref(), &child.path).is_ok() =>
            {
                files.push(step);
            }
            _ => return None,
        }
    }
    Some((subfolders, files))
}

/// The deepest folder both are in or are. None if they are on different volumes.
fn common_folder(a: &Path, b: &Path) -> Option<PathBuf> {
    let common: PathBuf = a
        .components()
        .zip(b.components())
        .take_while(|(a, b)| a == b)
        .map(|(component, _)| component)
        .collect();
    common
        .components()
        .any(|component| component == Component::RootDir)
        .then_some(common)
}

fn is_folder(path: &Path) -> bool {
    details(path).is_ok_and(|item| item.is_dir())
}

/// Why `path` couldn't be touched: Windows' reason, or that its volume is gone.
fn failed(error: JerryError, path: &Path) -> Reason {
    let error = if error.path.is_none() {
        error.at(path)
    } else {
        error
    };
    Reason::Failed {
        error: missing_or_gone(error, path),
    }
}

/// Gives a folder or file that was made again what it had. It is fine without, so a failure is
/// only logged.
fn set_dates(path: &Path, dates: &Dates) {
    let time = |ticks: u64| FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    if details(path).is_err() {
        return;
    }
    if let Err(error) = copy::set_times(
        path,
        Some(&time(dates.created)),
        Some(&time(dates.modified)),
    )
    .and_then(|()| copy::set_attributes(path, dates.attributes))
    {
        tracing::warn!(%error, "can't set the dates of a folder made again");
    }
}
