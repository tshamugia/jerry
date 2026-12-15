//! What an operation did to the files, step by step: the record Undo works from (Tech PRD «Undo და
//! Redo», #56). Each [`Step`] has one inverse, which is a step again, so undoing a record writes
//! the record that Redo undoes.
//!
//! A record says what happened, not what was asked: the transfer engine writes down the name each
//! item really got (Keep both), only what it wrote in a merge, and nothing for an item it skipped.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

use super::Reason;
use crate::attributes::{AttributesChanged, details};
use crate::delete::probe;
use crate::error::{ErrorCode, JerryError};
use crate::file_id::{FileId, file_id};
use crate::search::fold;
use crate::volume::missing_or_gone;

/// An item's exact path. The items of one folder share its path: a record of a big copy names
/// every file it wrote.
#[derive(Clone, PartialEq, Eq)]
pub struct Place {
    folder: Arc<Path>,
    /// Empty for a volume's root, which has no name.
    name: Box<OsStr>,
}

impl Place {
    pub fn new(path: &Path) -> Self {
        Self::within(path, &mut None)
    }

    /// `path`, sharing `last` if that is its folder; `last` is its folder after this.
    fn within(path: &Path, last: &mut Option<Arc<Path>>) -> Self {
        let folder = path.parent().unwrap_or(path);
        let folder = match last {
            Some(last) if last.as_os_str() == folder.as_os_str() => Arc::clone(last),
            _ => {
                let folder = Arc::<Path>::from(folder);
                *last = Some(Arc::clone(&folder));
                folder
            }
        };
        Self {
            folder,
            name: path.file_name().unwrap_or_default().to_owned().into(),
        }
    }

    pub fn path(&self) -> PathBuf {
        if self.name.is_empty() {
            return self.folder.to_path_buf();
        }
        self.folder.join(&*self.name)
    }

    /// The folder it is in.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn name(&self) -> &OsStr {
        &self.name
    }
}

impl std::fmt::Debug for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.path().fmt(f)
    }
}

/// `path` for comparing with others: to Windows, names that differ only in case are one item.
/// Mtavruli letters keep theirs, because NTFS takes `Ა` and `ა` for two.
pub(super) fn folded(path: &Path) -> PathBuf {
    let units: Vec<u16> = char::decode_utf16(path.as_os_str().encode_wide())
        .flat_map(|unit| {
            let mut units = [0; 2];
            match unit {
                Ok(c @ '\u{1C90}'..='\u{1CBF}') => c.encode_utf16(&mut units).to_vec(),
                Ok(c) => fold(c).encode_utf16(&mut units).to_vec(),
                Err(lone) => vec![lone.unpaired_surrogate()],
            }
        })
        .collect();
    OsString::from_wide(&units).into()
}

/// What an item was as Jerry left it: Undo touches only one that still is (data safety rule 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Print {
    /// The item's own identity, a link's and not what it leads to.
    pub id: FileId,
    /// A folder, not a link to one. Only its identity counts: what it holds is its own.
    pub folder: bool,
    /// In bytes.
    pub size: u64,
    /// FILETIME.
    pub modified: u64,
}

impl Print {
    /// The item at `path` as it is now. None, logged, if it can't be read: Undo then leaves it,
    /// because it couldn't tell whether the item changed.
    pub fn of(path: &Path) -> Option<Self> {
        Self::read(path)
            .inspect_err(|error| {
                tracing::warn!(code = ?error.code, "an item can't be read; Undo will leave it");
            })
            .ok()
    }

    fn read(path: &Path) -> Result<Self, JerryError> {
        let now = details(path)?;
        let link = now.attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && probe(path)?.link;
        Ok(Self {
            id: file_id(path, false)?,
            folder: now.is_dir() && !link,
            size: now.size,
            modified: now.modified,
        })
    }

    /// Whether the item at `path` is still this one, unchanged.
    pub(super) fn check(this: Option<&Self>, path: &Path) -> Result<(), Reason> {
        let now = Self::read(path).map_err(|error| {
            let error = missing_or_gone(error, path);
            if error.code == ErrorCode::NotFound {
                Reason::Gone
            } else {
                Reason::Failed { error }
            }
        })?;
        match this {
            None => Err(Reason::Unknown),
            Some(this) if this.is(&now) => Ok(()),
            Some(_) => Err(Reason::Changed),
        }
    }

    /// Whether both are the same item, unchanged.
    fn is(&self, other: &Self) -> bool {
        self.id == other.id
            && self.folder == other.folder
            && (self.folder || (self.size == other.size && self.modified == other.modified))
    }
}

/// A removed item's attributes and dates, for when it is made again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dates {
    pub attributes: u32,
    /// FILETIME.
    pub created: u64,
    pub modified: u64,
}

impl Dates {
    /// Those of the item at `path`, nothing in particular if it can't be read.
    pub fn of(path: &Path) -> Self {
        let now = details(path).unwrap_or_default();
        Self {
            attributes: now.attributes,
            created: now.created,
            modified: now.modified,
        }
    }
}

/// One thing that happened to an item. `aside` marks what came with the operation and isn't what
/// it was about (the file Replace sent away, the emptied source folder of a move, a folder made
/// again for a file to come back to): Undo takes it back too, and the toast doesn't count it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `from` is at `to` now: a file or link moved or renamed, or a folder with all it holds.
    /// Undo moves it back.
    Moved {
        from: Place,
        to: Place,
        /// What it was at `from`: another volume, or a FAT one, gives it another identity.
        was: Option<Print>,
        print: Option<Print>,
    },
    /// An item that wasn't there before: a copy, or one that came back from the Recycle Bin. Undo
    /// sends it to the Recycle Bin.
    Added {
        at: Place,
        print: Option<Print>,
        aside: bool,
    },
    /// An item that went to the Recycle Bin. Undo puts it back.
    Recycled {
        original: Place,
        /// What it was there.
        was: Option<Print>,
        /// Where it is in the Recycle Bin; None if Windows didn't say.
        in_bin: Option<PathBuf>,
        print: Option<Print>,
        /// A folder of copies that went whole: the steps that made it, which hold again once it
        /// is back.
        made_by: Vec<Step>,
        aside: bool,
    },
    /// A folder or file made empty. Undo removes it if it is still empty.
    Made {
        at: Place,
        folder: bool,
        print: Option<Print>,
        /// A move across volumes: the folder it stands for, whose content moved here.
        origin: Option<Place>,
        aside: bool,
    },
    /// An empty folder or file that was removed. Undo makes it again.
    Removed {
        at: Place,
        folder: bool,
        /// What it was: made again, it has another identity.
        was: Option<Print>,
        dates: Dates,
        aside: bool,
    },
    /// Read-only and Hidden changed. Undo sets them back.
    Attributes {
        at: Place,
        print: Option<Print>,
        before: u32,
        after: u32,
    },
}

impl Step {
    /// Where the item is now, with what it is there, as far as the step says.
    pub(super) fn now(&self) -> Option<(&Place, Option<&Print>)> {
        match self {
            Self::Moved { to: at, print, .. }
            | Self::Added { at, print, .. }
            | Self::Made { at, print, .. }
            | Self::Attributes { at, print, .. } => Some((at, print.as_ref())),
            Self::Recycled { .. } | Self::Removed { .. } => None,
        }
    }

    /// Where the item was before and isn't any more, with what it was there.
    pub(super) fn before(&self) -> Option<(&Place, Option<&Print>)> {
        match self {
            Self::Moved { from: at, was, .. } | Self::Removed { at, was, .. } => {
                Some((at, was.as_ref()))
            }
            Self::Recycled { original, was, .. } => Some((original, was.as_ref())),
            Self::Added { .. } | Self::Made { .. } | Self::Attributes { .. } => None,
        }
    }

    /// Every place it names.
    pub(super) fn places(&self) -> impl Iterator<Item = &Place> {
        let now = self.now().map(|(at, _)| at);
        now.into_iter().chain(self.before().map(|(at, _)| at))
    }

    /// Gives the items that came back as others their new identity.
    fn rename_items(&mut self, reborn: &Reborn) {
        let (was, print) = match self {
            Self::Moved { was, print, .. } => (Some(was), Some(print)),
            Self::Removed { was, .. } => (Some(was), None),
            Self::Recycled {
                was,
                print,
                made_by,
                ..
            } => {
                for step in made_by {
                    step.rename_items(reborn);
                }
                (Some(was), Some(print))
            }
            Self::Added { print, .. }
            | Self::Made { print, .. }
            | Self::Attributes { print, .. } => (None, Some(print)),
        };
        for print in was.into_iter().chain(print).flatten() {
            if let Some((old, new)) = reborn.0.get(&print.id)
                && old.is(print)
            {
                *print = *new;
            }
        }
    }
}

/// Items an Undo or Redo put back that aren't the same to the file system any more: copied back
/// from another volume, or made again. What the other operations of the history know of them moves
/// on to what they are now ([`Steps::rename_items`]), or those would take them for changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Reborn(HashMap<FileId, (Print, Print)>);

impl Reborn {
    /// What undoing `steps`, which did `done`, put back as another item.
    pub(super) fn of(steps: &[Step], done: &[Step]) -> Self {
        let now: HashMap<PathBuf, &Print> = done
            .iter()
            .filter_map(Step::now)
            .filter_map(|(at, print)| Some((folded(&at.path()), print?)))
            .collect();
        let mut reborn = HashMap::new();
        let mut put: HashSet<PathBuf> = HashSet::new();
        for step in steps {
            if let Some((at, Some(was))) = step.before() {
                let path = folded(&at.path());
                // Where the operation itself had put it, another item may be back. Its first place
                // says what it is now.
                if !put.contains(&path)
                    && let Some(now) = now.get(&path)
                    && !was.is(now)
                {
                    reborn.insert(was.id, (*was, **now));
                }
            }
            if let Some((at, _)) = step.now() {
                put.insert(folded(&at.path()));
            }
        }
        Self(reborn)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Files and folders an operation did something to, as the toast counts them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    /// Links count as files.
    pub files: u64,
    pub folders: u64,
}

impl Count {
    pub(super) fn add(&mut self, step: &Step) {
        match step {
            Step::Moved { print, .. }
            | Step::Added {
                print,
                aside: false,
                ..
            } => self.one(print.is_some_and(|print| print.folder)),
            Step::Recycled {
                print,
                made_by,
                aside: false,
                ..
            } => {
                if made_by.is_empty() {
                    self.one(print.is_some_and(|print| print.folder));
                }
                for step in made_by {
                    self.add(step);
                }
            }
            Step::Made {
                folder,
                aside: false,
                ..
            }
            | Step::Removed {
                folder,
                aside: false,
                ..
            } => self.one(*folder),
            Step::Attributes { print, .. } => self.one(print.is_some_and(|print| print.folder)),
            Step::Added { .. }
            | Step::Recycled { .. }
            | Step::Made { .. }
            | Step::Removed { .. } => {}
        }
    }

    fn one(&mut self, folder: bool) {
        if folder {
            self.folders += 1;
        } else {
            self.files += 1;
        }
    }
}

/// What an operation did, in order.
#[derive(Debug, Clone, Default)]
pub struct Steps {
    list: Vec<Step>,
    /// The folders last named, on either side of a move.
    here: Option<Arc<Path>>,
    there: Option<Arc<Path>>,
}

impl PartialEq for Steps {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list
    }
}

impl From<Vec<Step>> for Steps {
    fn from(list: Vec<Step>) -> Self {
        Self {
            list,
            ..Self::default()
        }
    }
}

impl Steps {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn as_slice(&self) -> &[Step] {
        &self.list
    }

    pub fn into_vec(self) -> Vec<Step> {
        self.list
    }

    pub fn count(&self) -> Count {
        let mut count = Count::default();
        for step in &self.list {
            count.add(step);
        }
        count
    }

    pub(super) fn push(&mut self, step: Step) {
        self.list.push(step);
    }

    pub(super) fn rename_items(&mut self, reborn: &Reborn) {
        for step in &mut self.list {
            step.rename_items(reborn);
        }
    }

    /// Drops the steps that `late`, done in undoing them, took back.
    pub(super) fn take_back(&mut self, late: &[Step]) -> Vec<Step> {
        let went: HashSet<PathBuf> = late
            .iter()
            .filter_map(Step::before)
            .map(|(at, _)| folded(&at.path()))
            .collect();
        self.list
            .extract_if(.., |step| {
                step.now()
                    .is_some_and(|(at, _)| went.contains(&folded(&at.path())))
            })
            .collect()
    }

    /// `from`, which was `was`, is at `to` now. Nothing, if it was moved into its own folder.
    pub fn moved(&mut self, from: &Path, was: Option<Print>, to: &Path) {
        if from == to {
            return;
        }
        let step = Step::Moved {
            from: Place::within(from, &mut self.there),
            to: Place::within(to, &mut self.here),
            was,
            print: Print::of(to),
        };
        self.list.push(step);
    }

    /// A copy, or an item that came back, is at `path`.
    pub fn added(&mut self, path: &Path, aside: bool) {
        let step = Step::Added {
            at: Place::within(path, &mut self.here),
            print: Print::of(path),
            aside,
        };
        self.list.push(step);
    }

    /// What was at `original`, `was`, went to the Recycle Bin, as `in_bin`.
    pub fn recycled(
        &mut self,
        original: &Path,
        was: Option<Print>,
        in_bin: Option<PathBuf>,
        aside: bool,
    ) {
        self.recycled_made(original, was, in_bin, Vec::new(), aside);
    }

    pub(super) fn recycled_made(
        &mut self,
        original: &Path,
        was: Option<Print>,
        in_bin: Option<PathBuf>,
        made_by: Vec<Step>,
        aside: bool,
    ) {
        let step = Step::Recycled {
            original: Place::within(original, &mut self.here),
            was,
            print: in_bin.as_deref().and_then(Print::of),
            in_bin,
            made_by,
            aside,
        };
        self.list.push(step);
    }

    /// An empty folder was made at `path`, for the content of `origin` if that moves there.
    pub fn made_folder(&mut self, path: &Path, origin: Option<&Path>, aside: bool) {
        let step = Step::Made {
            at: Place::within(path, &mut self.here),
            folder: true,
            print: Print::of(path),
            origin: origin.map(|origin| Place::within(origin, &mut self.there)),
            aside,
        };
        self.list.push(step);
    }

    /// An empty file was made at `path`.
    pub fn made_file(&mut self, path: &Path) {
        let step = Step::Made {
            at: Place::within(path, &mut self.here),
            folder: false,
            print: Print::of(path),
            origin: None,
            aside: false,
        };
        self.list.push(step);
    }

    /// The folder just made at `path` was removed again: it never was.
    pub(crate) fn unmade(&mut self, path: &Path) {
        let found = self.list.iter().rposition(
            |step| matches!(step, Step::Made { at, .. } if at.path().as_os_str() == path.as_os_str()),
        );
        if let Some(index) = found {
            self.list.remove(index);
        }
    }

    /// The empty folder or file at `path`, which was `was` and had `dates`, was removed.
    pub fn removed(
        &mut self,
        path: &Path,
        folder: bool,
        was: Option<Print>,
        dates: Dates,
        aside: bool,
    ) {
        let step = Step::Removed {
            at: Place::within(path, &mut self.there),
            folder,
            was,
            dates,
            aside,
        };
        self.list.push(step);
    }

    /// Read-only or Hidden changed, as `changed` says. That keeps the item's modified time.
    pub fn attributes(&mut self, changed: &AttributesChanged) {
        // What it was as the change was made; a write since then is the user's.
        let print = changed.file_id.and_then(|id| {
            Some(Print {
                id,
                size: changed.size,
                modified: changed.modified,
                ..Print::of(&changed.path)?
            })
        });
        let step = Step::Attributes {
            at: Place::within(&changed.path, &mut self.here),
            print,
            before: changed.before,
            after: changed.after,
        };
        self.list.push(step);
    }

    /// Adds what a later turn of the same operation did. A move whose copy was complete and whose
    /// source only now went is one move, not a copy and then a move.
    pub fn append(&mut self, later: Self) {
        let finished: HashSet<PathBuf> = later
            .list
            .iter()
            .filter_map(|step| match step {
                Step::Moved { to, .. } => Some(folded(&to.path())),
                _ => None,
            })
            .collect();
        if !finished.is_empty() {
            self.list.retain(|step| match step {
                Step::Added { at, .. } => !finished.contains(&folded(&at.path())),
                _ => true,
            });
        }
        self.list.extend(later.list);
    }
}
