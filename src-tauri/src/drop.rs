//! Drops into Jerry (#59), from other programs and from Jerry's own lists. Windows calls the drop
//! target (`jerry_win::drop`) on the main thread, and the page, which gets no mouse input during a
//! drag, finds what is under the cursor:
//!
//! - `dnd:over {session, seq, x, y, keys, items}` goes to the page at most once a frame, from a
//!   thread of its own, never from inside OLE's call (ADR-0002).
//! - The page answers with `drop_target_update {session, seq, target}`: a row, a list, a tab, a
//!   breadcrumb or a sidebar item. The place becomes a folder here, in the background (it can be
//!   a network share), and the page hears what a drop there would do, for its highlight.
//! - `DragOver` answers Windows at once from the last answer and the keys down now. The answer is
//!   a frame behind the cursor; the keys aren't, so Ctrl, Shift and Alt switch at once.
//! - `dnd:drop` asks the page once more, at the exact point of the drop, and `drop_finish` does
//!   it: a copy or a move through the transfer queue, with its conflicts (#51), or shortcuts. After
//!   a drag with the right button the page shows Copy here, Move here and Cancel first. Undo takes
//!   each of them back (`history.rs`).
//!
//! The rules (which action, what is refused) are `jerry_core::drop`'s. Paths stay here: the page
//! names a place by what the core told it, an id, a token or a sidebar item, and the one text
//! among them, a network place's or a recent folder's, only picks from the core's own list.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use jerry_core::drop::{Actions, DropAction, Fit, Modifiers, Sources, drop_action};
use jerry_core::error::display_path;
use jerry_core::history::{History, Kind as Operation, Steps};
use jerry_core::shortcut::save_shortcut;
use jerry_core::transfer::{Job, Kind};
use jerry_core::{ErrorCode, JerryError};
use jerry_win::drop::{Dragged, DropHandler, Feedback, Point};
use jerry_win::main_thread::run_on_main;
use jerry_win::shell_pool::ShellPool;
use jerry_win::shortcut::{SHORTCUT_TIMEOUT, shortcut_to};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_specta::Event;

use crate::delete::Deleting;
use crate::drives::{PlaceName, drive_letter, place_folder};
use crate::favorites::RECENT;
use crate::jobs;
use crate::listing::Listings;
use crate::storage::Db;
use crate::title_bar::hwnd;
use crate::transfers::Transfers;

/// `FILE_ATTRIBUTE_DIRECTORY`.
const DIRECTORY: u32 = 0x10;

/// The page hears where the cursor is at most this often: once a frame at 60 fps.
const FRAME: Duration = Duration::from_millis(16);

/// The modifier keys down during a drag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Type)]
pub struct DragKeys {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl From<Modifiers> for DragKeys {
    fn from(keys: Modifiers) -> Self {
        Self {
            ctrl: keys.ctrl,
            shift: keys.shift,
            alt: keys.alt,
        }
    }
}

/// Sent to the window a drag of files is over when the cursor moved or a key changed. Answer with
/// `drop_target_update`. `x` and `y` are physical pixels of the page: divide by
/// `devicePixelRatio`.
#[derive(Debug, Clone, PartialEq, Serialize, Type, Event)]
#[tauri_specta(event_name = "dnd:over")]
pub struct DragOver {
    /// The drag: one that leaves the window and comes back is a new one.
    pub session: u32,
    /// Counts the drag's events, for the answer.
    pub seq: u32,
    pub x: i32,
    pub y: i32,
    pub keys: DragKeys,
    /// How many files and folders are dragged.
    pub items: u32,
}

/// Sent to the window when the drag left it or was cancelled.
#[derive(Debug, Clone, PartialEq, Serialize, Type, Event)]
#[tauri_specta(event_name = "dnd:leave")]
pub struct DragLeft {
    pub session: u32,
}

/// Sent to the window when the files were dropped on it, at a point like [`DragOver`]'s. End it
/// with `drop_finish`.
#[derive(Debug, Clone, PartialEq, Serialize, Type, Event)]
#[tauri_specta(event_name = "dnd:drop")]
pub struct DragDropped {
    pub session: u32,
    pub x: i32,
    pub y: i32,
    /// Dragged with the right button: ask the user for the action.
    pub menu: bool,
}

/// What is under the cursor, as the page knows it: somewhere that is a folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DropPlace {
    /// The folder the open listing `listing` shows.
    Listing { listing: u32 },
    /// Subfolder `entry` of the open listing or search results `listing`.
    Entry { listing: u32, entry: u32 },
    /// A folder the core named before: a tab's, a breadcrumb segment's.
    Folder { folder: u32 },
    /// A favorite, by its id.
    Favorite { id: u32 },
    /// A drive, by its letter ("E").
    Drive { letter: String },
    /// One of the sidebar's standard places.
    Place { place: PlaceName },
    /// A network location of the sidebar, as `NetworkPlace::path` names it.
    Network { path: String },
    /// A recent folder of the sidebar, as `RecentFolder::path` names it.
    Recent { path: String },
}

/// The target under the cursor, and what Windows says by the cursor while it is.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
pub struct DropTarget {
    pub place: DropPlace,
    /// The folder's name, for the texts' `%1`.
    pub name: String,
    pub texts: DropTexts,
}

/// The text for each action, with `%1` for the target's name: "Move 5 items to %1".
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
pub struct DropTexts {
    pub copy: String,
    #[serde(rename = "move")]
    pub moves: String,
    pub link: String,
}

/// What a drop on a target would do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Type)]
pub struct DropOffer {
    /// With the keys down now; null: no drop here.
    pub action: Option<DropAction>,
    /// What the right button's menu can offer.
    pub copy: bool,
    #[serde(rename = "move")]
    pub moves: bool,
}

/// The drag over Jerry, and the drop the page hasn't finished yet. Clones share them.
#[derive(Clone)]
pub struct Drops(Arc<Inner>);

struct Inner {
    state: Mutex<State>,
    events: Sender<Outgoing>,
    /// Makes the shortcuts. Started with the first one.
    shell: OnceLock<ShellPool>,
}

#[derive(Default)]
struct State {
    /// The last drag's `session`.
    sessions: u32,
    /// The drag over a window now.
    over: Option<Drag>,
    /// The last drop, until the page finishes it. A newer one takes its place: nothing is lost,
    /// the files just stay where they are.
    dropped: Option<Drag>,
}

/// One drag, from entering a window to the end of its drop.
struct Drag {
    session: u32,
    /// The label of the window it is over.
    window: String,
    files: Arc<Files>,
    allowed: Actions,
    right_button: bool,
    keys: Modifiers,
    at: Point,
    seq: u32,
    answer: Option<Answer>,
}

/// The dragged files and the folders they were over, worked out in the background once each.
struct Files {
    paths: Vec<PathBuf>,
    sources: OnceLock<Sources>,
    targets: Mutex<HashMap<DropPlace, Option<Target>>>,
}

/// A folder under the cursor, and how the dragged files sit to it.
#[derive(Debug, Clone)]
struct Target {
    folder: PathBuf,
    fit: Fit,
    /// What a drop there could do.
    possible: Actions,
}

/// The page's last answer.
struct Answer {
    seq: u32,
    target: Option<(Target, DropTarget)>,
}

/// An event on its way to the page of window `0`.
#[derive(Debug, Clone, PartialEq)]
enum Outgoing {
    Over(String, DragOver),
    Left(String, DragLeft),
    Dropped(String, DragDropped),
}

impl Drops {
    /// Starts the thread that sends the pages the drag's events.
    pub fn start(app: &AppHandle) -> Self {
        let (events, outgoing) = mpsc::channel();
        let app = app.clone();
        let started = std::thread::Builder::new()
            .name("jerry-drop-events".into())
            .spawn(move || forward(&outgoing, |event| send(&app, event)));
        if let Err(error) = started {
            tracing::error!(%error, "no thread for drop events: nothing can be dropped on Jerry");
        }
        Self::new(events)
    }

    fn new(events: Sender<Outgoing>) -> Self {
        Self(Arc::new(Inner {
            state: Mutex::default(),
            events,
            shell: OnceLock::new(),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, event: Outgoing) {
        if self.0.events.send(event).is_err() {
            tracing::debug!("a drop event went nowhere");
        }
    }

    fn enter(&self, window: &str, dragged: Dragged, at: Point, keys: Modifiers) -> Feedback {
        let mut state = self.state();
        state.sessions = state.sessions.wrapping_add(1);
        let drag = Drag {
            session: state.sessions,
            window: window.to_owned(),
            files: Arc::new(Files::new(dragged.paths)),
            allowed: dragged.allowed,
            right_button: dragged.right_button,
            keys,
            at,
            seq: 0,
            answer: None,
        };
        tracing::debug!(
            session = drag.session,
            items = drag.files.paths.len(),
            right_button = drag.right_button,
            "a drag came over Jerry"
        );
        self.send(drag.over());
        state.over = Some(drag);
        // Nothing is known yet about what is under the cursor: the page's answer comes in a frame.
        Feedback::default()
    }

    fn over(&self, at: Point, keys: Modifiers) -> Feedback {
        let mut state = self.state();
        let Some(drag) = state.over.as_mut() else {
            return Feedback::default();
        };
        if drag.at != at || drag.keys != keys {
            drag.at = at;
            drag.keys = keys;
            drag.seq = drag.seq.wrapping_add(1);
            self.send(drag.over());
        }
        drag.feedback()
    }

    fn leave(&self) {
        if let Some(drag) = self.state().over.take() {
            self.send(Outgoing::Left(
                drag.window,
                DragLeft {
                    session: drag.session,
                },
            ));
        }
    }

    fn dropped(&self, at: Point, keys: Modifiers) -> Option<DropAction> {
        let mut state = self.state();
        let mut drag = state.over.take()?;
        drag.at = at;
        drag.keys = keys;
        let action = drag.feedback().action;
        self.send(Outgoing::Dropped(
            drag.window.clone(),
            DragDropped {
                session: drag.session,
                x: at.x,
                y: at.y,
                menu: drag.right_button,
            },
        ));
        state.dropped = Some(drag);
        action
    }

    /// Takes the page's answer to event `seq` of drag `session`: `found` is what its `target`
    /// turned out to be. Returns what a drop there would do.
    fn answer(
        &self,
        session: u32,
        seq: u32,
        target: Option<DropTarget>,
        found: Option<Target>,
    ) -> DropOffer {
        let mut state = self.state();
        let Some(drag) = state.drag(session) else {
            return DropOffer::default();
        };
        let target = found.zip(target);
        let offer = target
            .as_ref()
            .map(|(found, _)| drag.offer(found))
            .unwrap_or_default();
        // Answers come from background jobs, so an older one can come late.
        if drag.answer.as_ref().is_none_or(|last| last.seq <= seq) {
            drag.answer = Some(Answer { seq, target });
        }
        offer
    }

    /// The files of drag `session` over `window`, if it is still on.
    fn files(&self, window: &str, session: u32) -> Option<(Arc<Files>, Actions)> {
        self.state()
            .drag(session)
            .filter(|drag| drag.window == window)
            .map(|drag| (drag.files.clone(), drag.allowed))
    }

    /// Takes the drop `session` on `window` to finish it.
    fn take_dropped(&self, window: &str, session: u32) -> Option<Drag> {
        self.state()
            .dropped
            .take_if(|drag| drag.session == session && drag.window == window)
    }
}

impl State {
    fn drag(&mut self, session: u32) -> Option<&mut Drag> {
        [&mut self.over, &mut self.dropped]
            .into_iter()
            .flatten()
            .find(|drag| drag.session == session)
    }
}

impl Drag {
    fn over(&self) -> Outgoing {
        Outgoing::Over(
            self.window.clone(),
            DragOver {
                session: self.session,
                seq: self.seq,
                x: self.at.x,
                y: self.at.y,
                keys: self.keys.into(),
                items: u32::try_from(self.files.paths.len()).unwrap_or(u32::MAX),
            },
        )
    }

    /// What a drop on `target` does with the keys down now.
    fn action(&self, target: &Target) -> Option<DropAction> {
        let (fit, possible) = (target.fit, target.possible);
        let action = drop_action(self.keys, fit.same_volume, possible, self.allowed);
        if !self.right_button {
            return action;
        }
        // The menu will ask. Until then the cursor shows one of the two it has.
        [action, Some(DropAction::Copy), Some(DropAction::Move)]
            .into_iter()
            .flatten()
            .find(|&action| action != DropAction::Link && possible.has(action))
    }

    fn offer(&self, target: &Target) -> DropOffer {
        DropOffer {
            action: self.action(target),
            copy: target.possible.copy,
            moves: target.possible.moves,
        }
    }

    /// What Windows shows by the cursor now.
    fn feedback(&self) -> Feedback {
        let Some((found, target)) = self.answer.as_ref().and_then(|last| last.target.as_ref())
        else {
            return Feedback::default();
        };
        let Some(action) = self.action(found) else {
            return Feedback::default();
        };
        let text = match action {
            DropAction::Copy => &target.texts.copy,
            DropAction::Move => &target.texts.moves,
            DropAction::Link => &target.texts.link,
        };
        Feedback {
            action: Some(action),
            message: text.clone(),
            insert: target.name.clone(),
        }
    }
}

impl Files {
    fn new(paths: Vec<PathBuf>) -> Self {
        Self {
            paths,
            sources: OnceLock::new(),
            targets: Mutex::default(),
        }
    }

    /// The files as the rules see them. Blocking IO the first time.
    fn sources(&self, system: &[PathBuf]) -> &Sources {
        self.sources
            .get_or_init(|| Sources::read(self.paths.clone(), system))
    }

    /// What `place` is for these files: the folder `find` gives for it, and how they sit to it.
    /// Blocking IO the first time for each place.
    fn target(
        &self,
        place: &DropPlace,
        allowed: Actions,
        system: &[PathBuf],
        find: impl FnOnce(&DropPlace) -> Result<Option<PathBuf>, JerryError>,
    ) -> Result<Option<Target>, JerryError> {
        let targets = || self.targets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = targets().get(place) {
            return Ok(known.clone());
        }
        let found = find(place)?.map(|folder| {
            let sources = self.sources(system);
            let fit = sources.fit(&folder);
            Target {
                fit,
                possible: sources.possible(fit, allowed),
                folder,
            }
        });
        targets().insert(place.clone(), found.clone());
        Ok(found)
    }
}

/// Makes `window` take drops. Call once it is built.
pub fn install(window: &WebviewWindow) {
    let owner = match hwnd(window) {
        Ok(owner) => owner,
        Err(error) => {
            tracing::error!(code = ?error.code, "no window handle: nothing can be dropped on it");
            return;
        }
    };
    let handler = Handler {
        window: window.label().to_owned(),
        drops: window.state::<Drops>().inner().clone(),
    };
    let queued = run_on_main("drop target", move || {
        if let Err(error) = jerry_win::drop::install(owner, Rc::new(handler)) {
            tracing::error!(code = ?error.code, "no drop target: nothing can be dropped on Jerry");
        }
    });
    if let Err(error) = queued {
        tracing::error!(code = ?error.code, "can't queue the drop target");
    }
}

/// One window's side of the drags over it, on the main thread.
struct Handler {
    window: String,
    drops: Drops,
}

impl DropHandler for Handler {
    fn enter(&self, dragged: Dragged, at: Point, keys: Modifiers) -> Feedback {
        self.drops.enter(&self.window, dragged, at, keys)
    }

    fn over(&self, at: Point, keys: Modifiers) -> Feedback {
        self.drops.over(at, keys)
    }

    fn leave(&self) {
        self.drops.leave();
    }

    fn dropped(&self, at: Point, keys: Modifiers) -> Option<DropAction> {
        self.drops.dropped(at, keys)
    }
}

/// Passes the events on in their order, the cursor's moves at most one a [`FRAME`]: only the
/// newest of those that come faster, and none right before the drag's end.
fn forward(outgoing: &Receiver<Outgoing>, send: impl Fn(Outgoing)) {
    let mut next = None;
    let mut sent: Option<Instant> = None;
    while let Some(mut event) = next.take().or_else(|| outgoing.recv().ok()) {
        if matches!(event, Outgoing::Over(..)) {
            loop {
                let wait = sent.map_or(Duration::ZERO, |at| FRAME.saturating_sub(at.elapsed()));
                match outgoing.recv_timeout(wait) {
                    Ok(newer @ Outgoing::Over(..)) => event = newer,
                    Ok(end) => {
                        next = Some(end);
                        break;
                    }
                    Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
                }
            }
            if next.is_some() {
                continue;
            }
            sent = Some(Instant::now());
        }
        send(event);
    }
}

fn send(app: &AppHandle, event: Outgoing) {
    let sent = match event {
        Outgoing::Over(window, over) => over.emit_to(app, window),
        Outgoing::Left(window, left) => left.emit_to(app, window),
        Outgoing::Dropped(window, dropped) => dropped.emit_to(app, window),
    };
    if let Err(error) = sent {
        tracing::error!(%error, "can't send a drop event");
    }
}

/// The page's answer to event `seq` of drag `session`: what is under the cursor, or null for
/// nothing that is a folder. Returns what a drop there would do, for the highlight. Windows gets
/// the answer with the next `DragOver`. Also for the right button's menu, after `dnd:drop`.
#[tauri::command]
#[specta::specta]
pub async fn drop_target_update(
    app: AppHandle,
    window: WebviewWindow,
    session: u32,
    seq: u32,
    target: Option<DropTarget>,
) -> Result<DropOffer, JerryError> {
    let drops = app.state::<Drops>().inner().clone();
    let Some((files, allowed)) = drops.files(window.label(), session) else {
        return Ok(DropOffer::default());
    };
    let Some(target) = target else {
        return Ok(drops.answer(session, seq, None, None));
    };
    let place = target.place.clone();
    let found = jobs::background("drop target", move || find(&app, &files, allowed, &place))
        .await
        .inspect_err(|error| tracing::debug!(code = ?error.code, "no folder under the cursor"))
        .ok()
        .flatten();
    Ok(drops.answer(session, seq, Some(target), found))
}

/// Ends the drop `session`: on `place`, what is under the point `dnd:drop` gave, with `action`
/// from the right button's menu, or null for what the keys said. Null for `place` drops it
/// nowhere (nothing under it, or the menu's Cancel). A copy or a move goes to the transfer queue;
/// an action that isn't possible there does nothing. `NotFound` if the folder can't be found any
/// more, and what Windows says when a shortcut can't be made.
#[tauri::command]
#[specta::specta]
pub async fn drop_finish(
    app: AppHandle,
    window: WebviewWindow,
    session: u32,
    place: Option<DropPlace>,
    action: Option<DropAction>,
) -> Result<(), JerryError> {
    let drops = app.state::<Drops>().inner().clone();
    let (Some(drag), Some(place)) = (drops.take_dropped(window.label(), session), place) else {
        return Ok(());
    };
    jobs::background("drop", move || {
        let target = find(&app, &drag.files, drag.allowed, &place)?
            .ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
        let action = match action {
            Some(chosen) => Some(chosen).filter(|&action| target.possible.has(action)),
            None => drag.action(&target),
        };
        let Some(action) = action else {
            tracing::debug!(session, "nothing to do for a drop");
            return Ok(());
        };
        let sources = drag.files.sources(app.state::<Deleting>().system());
        tracing::info!(items = sources.paths().len(), ?action, "dropped on Jerry");
        match job(sources, action, &target.folder) {
            Some(job) => {
                app.state::<Transfers>().enqueue(job);
                Ok(())
            }
            None => {
                let shell = drops.0.shell.get_or_init(ShellPool::new);
                let history = app.state::<History>();
                make_shortcuts(shell, &history, sources.paths(), &target.folder)
            }
        }
    })
    .await
}

/// The transfer for `sources` dropped on `folder`; `None` for shortcuts, which the queue doesn't
/// make.
fn job(sources: &Sources, action: DropAction, folder: &Path) -> Option<Job> {
    let (kind, paths) = match action {
        DropAction::Copy => (Kind::Copy, sources.paths().to_vec()),
        DropAction::Move => (Kind::Move, sources.to_move(folder)),
        DropAction::Link => return None,
    };
    Some(Job {
        kind,
        sources: paths,
        destination: folder.to_path_buf(),
        names: Vec::new(),
    })
}

/// Makes a shortcut in `folder` to each of `paths`. One that fails doesn't stop the others; the
/// first failure comes back. Those that were made are one operation to Undo.
fn make_shortcuts(
    shell: &ShellPool,
    history: &History,
    paths: &[PathBuf],
    folder: &Path,
) -> Result<(), JerryError> {
    let mut failed = None;
    let mut steps = Steps::new();
    for path in paths {
        let target = path.clone();
        let made = shell
            .run("shortcut", SHORTCUT_TIMEOUT, move || shortcut_to(&target))
            .and_then(|content| {
                save_shortcut(folder, path.file_name().unwrap_or_default(), &content)
            });
        match made {
            Ok(shortcut) => steps.added(&shortcut, false),
            Err(error) => {
                tracing::warn!(code = ?error.code, "couldn't make a shortcut");
                failed.get_or_insert(error);
            }
        }
    }
    if let Some(first) = paths.first() {
        history.record(Operation::NewShortcut, first, Some(folder), steps);
    }
    failed.map_or(Ok(()), Err)
}

/// What `place` is for the dragged `files`. Blocking IO.
fn find(
    app: &AppHandle,
    files: &Files,
    allowed: Actions,
    place: &DropPlace,
) -> Result<Option<Target>, JerryError> {
    let deleting = app.state::<Deleting>();
    files.target(place, allowed, deleting.system(), |place| {
        folder_of(&app.state::<Listings>(), &app.state::<Db>(), place)
    })
}

/// The folder `place` is, as a long path; `None` if it is none, or gone.
fn folder_of(
    listings: &Listings,
    db: &Db,
    place: &DropPlace,
) -> Result<Option<PathBuf>, JerryError> {
    Ok(match place {
        DropPlace::Listing { listing } => listings.folder(*listing),
        DropPlace::Entry { listing, entry } => listings
            .entry(*listing, *entry)
            .filter(|(_, attributes, _)| attributes & DIRECTORY != 0)
            .map(|(path, ..)| path),
        DropPlace::Folder { folder } => listings.folder_path(*folder),
        DropPlace::Favorite { id } => db
            .with(|storage| storage.favorite(*id))?
            .map(|favorite| favorite.path),
        DropPlace::Drive { letter } => {
            let letter = char::from(drive_letter(letter)?);
            Some(PathBuf::from(format!(r"\\?\{letter}:\")))
        }
        DropPlace::Place { place } => place_folder(*place)?,
        DropPlace::Network { path } => named(db.with(|storage| storage.network_places())?, path),
        DropPlace::Recent { path } => {
            let recent = db.with(|storage| storage.recent_folders(RECENT))?;
            named(recent.into_iter().map(|folder| folder.path), path)
        }
    })
}

/// The one of `folders` that shows as `text`.
fn named(folders: impl IntoIterator<Item = PathBuf>, text: &str) -> Option<PathBuf> {
    folders
        .into_iter()
        .find(|folder| display_path(folder) == text)
}

#[cfg(test)]
mod tests {
    use jerry_core::history::{Direction, UndoResult};
    use jerry_core::path::long_path;
    use jerry_core::sort::Sort;

    use super::*;
    use crate::history::test_history;

    const NONE: Modifiers = Modifiers {
        ctrl: false,
        shift: false,
        alt: false,
    };
    const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
    const ALT: Modifiers = Modifiers { alt: true, ..NONE };
    const AT: Point = Point { x: 10, y: 20 };

    fn drops() -> (Drops, Receiver<Outgoing>) {
        let (events, outgoing) = mpsc::channel();
        (Drops::new(events), outgoing)
    }

    fn dragged(paths: &[&str], right_button: bool) -> Dragged {
        Dragged {
            paths: paths.iter().map(PathBuf::from).collect(),
            allowed: Actions::ALL,
            right_button,
        }
    }

    fn over_name(name: &str) -> DropTarget {
        DropTarget {
            place: DropPlace::Folder { folder: 1 },
            name: name.into(),
            texts: DropTexts {
                copy: "Copy to %1".into(),
                moves: "Move to %1".into(),
                link: "Create shortcut in %1".into(),
            },
        }
    }

    fn found(possible: Actions) -> Target {
        Target {
            folder: PathBuf::from(r"\\?\C:\Work\Archive"),
            fit: Fit {
                same_volume: true,
                ..Fit::default()
            },
            possible,
        }
    }

    #[test]
    fn windows_is_answered_from_the_last_answer_and_the_keys_now() {
        let (drops, events) = drops();
        let first = drops.enter("main", dragged(&[r"\\?\C:\Work\a.txt"], false), AT, NONE);
        assert_eq!(first, Feedback::default(), "nothing is known yet");
        let Ok(Outgoing::Over(window, over)) = events.try_recv() else {
            panic!("the page hears of the drag");
        };
        assert_eq!(window, "main");
        assert_eq!((over.x, over.y, over.items, over.seq), (10, 20, 1, 0));

        // The cursor still where it was: nothing new for the page.
        assert_eq!(drops.over(AT, NONE), Feedback::default());
        assert!(events.try_recv().is_err());

        let offer = drops.answer(
            over.session,
            over.seq,
            Some(over_name("Archive")),
            Some(found(Actions::ALL)),
        );
        assert_eq!(offer.action, Some(DropAction::Move));
        let moving = drops.over(AT, NONE);
        assert_eq!(moving.action, Some(DropAction::Move));
        assert_eq!(moving.message, "Move to %1");
        assert_eq!(moving.insert, "Archive");

        // A key changes it at once, before the page answers again.
        let copying = drops.over(AT, CTRL);
        assert_eq!(copying.action, Some(DropAction::Copy));
        assert_eq!(copying.message, "Copy to %1");
        let Ok(Outgoing::Over(_, over)) = events.try_recv() else {
            panic!("the page hears of the key");
        };
        assert!(over.keys.ctrl);
        assert_eq!(over.seq, 1);
        assert_eq!(
            drops.over(AT, ALT).message,
            "Create shortcut in %1",
            "and the text with it"
        );
    }

    #[test]
    fn a_late_older_answer_changes_nothing() {
        let (drops, _events) = drops();
        drops.enter("main", dragged(&[r"\\?\C:\Work\a.txt"], false), AT, NONE);
        drops.answer(1, 5, Some(over_name("New")), Some(found(Actions::ALL)));
        drops.answer(1, 4, Some(over_name("Old")), Some(found(Actions::ALL)));
        assert_eq!(drops.over(AT, NONE).insert, "New");
        // Nothing under the cursor any more: no drop.
        drops.answer(1, 6, None, None);
        assert_eq!(drops.over(AT, NONE), Feedback::default());
        // A drag that is over, or never was.
        let offer = drops.answer(7, 1, Some(over_name("X")), Some(found(Actions::ALL)));
        assert_eq!(offer, DropOffer::default());
    }

    #[test]
    fn a_drop_is_finished_once_by_its_own_window() {
        let (drops, events) = drops();
        drops.enter("main", dragged(&[r"\\?\C:\Work\a.txt"], false), AT, NONE);
        drops.answer(1, 0, Some(over_name("Archive")), Some(found(Actions::ALL)));
        let at = Point { x: 30, y: 40 };
        assert_eq!(drops.dropped(at, CTRL), Some(DropAction::Copy));
        assert_eq!(
            events.try_iter().last(),
            Some(Outgoing::Dropped(
                "main".into(),
                DragDropped {
                    session: 1,
                    x: 30,
                    y: 40,
                    menu: false
                }
            ))
        );
        // The page can still ask about it, for the menu.
        assert!(drops.files("main", 1).is_some());
        assert!(drops.files("other", 1).is_none());

        assert!(drops.take_dropped("other", 1).is_none());
        assert!(drops.take_dropped("main", 2).is_none());
        let drag = drops.take_dropped("main", 1).expect("the drop");
        assert_eq!(
            drag.action(&found(Actions::ALL)),
            Some(DropAction::Copy),
            "with the keys of the drop"
        );
        assert!(drops.take_dropped("main", 1).is_none(), "only once");
    }

    #[test]
    fn leaving_ends_the_drag() {
        let (drops, events) = drops();
        drops.enter("main", dragged(&[r"\\?\C:\Work\a.txt"], false), AT, NONE);
        drops.leave();
        assert_eq!(
            events.try_iter().last(),
            Some(Outgoing::Left("main".into(), DragLeft { session: 1 }))
        );
        assert_eq!(drops.over(AT, NONE), Feedback::default());
        assert_eq!(drops.dropped(AT, NONE), None);
        // Back again: a new drag.
        drops.enter("main", dragged(&[r"\\?\C:\Work\a.txt"], false), AT, NONE);
        assert!(drops.files("main", 1).is_none());
        assert!(drops.files("main", 2).is_some());
    }

    #[test]
    fn the_right_button_shows_what_its_menu_has() {
        let (drops, _events) = drops();
        drops.enter("main", dragged(&[r"\\?\C:\Work\a.txt"], true), AT, NONE);
        let offer = drops.answer(1, 0, Some(over_name("X")), Some(found(Actions::ALL)));
        assert_eq!(
            offer,
            DropOffer {
                action: Some(DropAction::Move),
                copy: true,
                moves: true
            }
        );
        // Alt makes no shortcut here: the menu has none.
        assert_eq!(drops.over(AT, ALT).action, Some(DropAction::Copy));
        // Where they are already, the menu still has Copy here.
        let copy_only = Actions {
            moves: false,
            ..Actions::ALL
        };
        let offer = drops.answer(1, 1, Some(over_name("X")), Some(found(copy_only)));
        assert_eq!(offer.action, Some(DropAction::Copy));
        assert!(offer.copy && !offer.moves);
        let nothing = Some(found(Actions::default()));
        let offer = drops.answer(1, 2, Some(over_name("X")), nothing);
        assert_eq!(offer, DropOffer::default());
    }

    #[test]
    fn moves_reach_the_page_once_a_frame_and_ends_at_once() {
        let over = |seq| {
            Outgoing::Over(
                "main".into(),
                DragOver {
                    session: 1,
                    seq,
                    x: 0,
                    y: 0,
                    keys: DragKeys::default(),
                    items: 1,
                },
            )
        };
        let left = Outgoing::Left("main".into(), DragLeft { session: 1 });
        let passed = |queued: Vec<Outgoing>| {
            let (events, outgoing) = mpsc::channel();
            for event in queued {
                events.send(event).expect("sends");
            }
            drop(events);
            let heard = std::cell::RefCell::new(Vec::new());
            forward(&outgoing, |event| heard.borrow_mut().push(event));
            heard.into_inner()
        };
        assert_eq!(
            passed(vec![over(0), over(1), over(2)]),
            [over(2)],
            "only the newest of those that came meanwhile"
        );
        assert_eq!(
            passed(vec![over(0), over(1), left.clone(), over(2)]),
            [left, over(2)],
            "a move right before the end isn't worth a frame"
        );

        let (events, outgoing) = mpsc::channel();
        let (sender, heard) = mpsc::channel();
        let started = Instant::now();
        let forwarding = std::thread::spawn(move || {
            forward(&outgoing, |event| sender.send(event).expect("heard"));
        });
        events.send(over(0)).expect("sends");
        assert_eq!(heard.recv(), Ok(over(0)));
        events.send(over(1)).expect("sends");
        assert_eq!(heard.recv(), Ok(over(1)));
        assert!(started.elapsed() >= FRAME, "not sooner than a frame later");
        drop(events);
        forwarding.join().expect("the thread ends with its events");
    }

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
    fn places_become_folders_by_what_the_core_knows() {
        let dir = tempfile::tempdir().expect("temp folder");
        let root = long_path(dir.path()).expect("long path");
        let folder = root.join("ნახაზები");
        std::fs::create_dir(&folder).expect("mkdir");
        std::fs::write(root.join("a.txt"), b"x").expect("write");
        let listings = Listings::default();
        let listing = open(&listings, &root, 2);
        let db = Db::open(Ok(dir.path().join("jerry.db")));
        let nas = PathBuf::from(r"\\?\UNC\nas\პროექტები");
        let (favorite, _) = db
            .with(|storage| {
                storage.add_network_place(&nas)?;
                storage.add_favorite(&folder)
            })
            .expect("saves");
        let find = |place: &DropPlace| folder_of(&listings, &db, place);

        assert_eq!(
            find(&DropPlace::Listing { listing }),
            Ok(Some(root.clone()))
        );
        let entries: Vec<_> = (0..2)
            .map(|entry| find(&DropPlace::Entry { listing, entry }).expect("finds"))
            .collect();
        assert!(entries.contains(&Some(folder.clone())));
        assert!(entries.contains(&None), "a file is no place to drop on");
        let token = listings.folder_token(&folder);
        assert_eq!(
            find(&DropPlace::Folder { folder: token }),
            Ok(Some(folder.clone()))
        );
        assert_eq!(
            find(&DropPlace::Favorite { id: favorite }),
            Ok(Some(folder.clone()))
        );
        assert_eq!(find(&DropPlace::Favorite { id: 99 }), Ok(None));
        assert_eq!(
            find(&DropPlace::Drive { letter: "e".into() }),
            Ok(Some(PathBuf::from(r"\\?\E:\")))
        );
        assert!(
            find(&DropPlace::Drive {
                letter: "E:\\x".into()
            })
            .is_err()
        );
        let network = |path: &str| find(&DropPlace::Network { path: path.into() });
        assert_eq!(network(r"\\nas\პროექტები"), Ok(Some(nas)));
        // Text the core doesn't know itself never becomes a path.
        assert_eq!(network(r"\\nas\other"), Ok(None));
        assert_eq!(
            find(&DropPlace::Recent {
                path: r"C:\Windows".into()
            }),
            Ok(None)
        );
        // The database's file goes with the folder.
        drop(db);
    }

    #[test]
    fn a_place_is_looked_up_once_a_drag() {
        let dir = tempfile::tempdir().expect("temp folder");
        let root = long_path(dir.path()).expect("long path");
        let file = root.join("a.txt");
        std::fs::write(&file, b"x").expect("write");
        let target = root.join("არქივი");
        std::fs::create_dir(&target).expect("mkdir");
        let files = Files::new(vec![file]);
        let place = DropPlace::Folder { folder: 1 };
        let known = files
            .target(&place, Actions::ALL, &[], |_| Ok(Some(target.clone())))
            .expect("finds")
            .expect("a folder");
        assert!(known.fit.same_volume && known.possible.moves);
        let again = files
            .target(&place, Actions::ALL, &[], |_| panic!("known already"))
            .expect("finds");
        assert_eq!(again.map(|target| target.folder), Some(target));
    }

    #[test]
    fn a_drop_becomes_a_transfer_or_shortcuts() {
        let dir = tempfile::tempdir().expect("temp folder");
        let root = long_path(dir.path()).expect("long path");
        let target = root.join("არქივი");
        std::fs::create_dir(&target).expect("mkdir");
        let (here, there) = (root.join("ნახაზი.dwg"), target.join("b.txt"));
        for path in [&here, &there] {
            std::fs::write(path, b"x").expect("write");
        }
        let sources = Sources::read(vec![here.clone(), there.clone()], &[]);

        let copy = job(&sources, DropAction::Copy, &target).expect("a job");
        assert_eq!(copy.kind, Kind::Copy);
        assert_eq!(copy.sources, [here.clone(), there.clone()]);
        assert_eq!(copy.destination, target);
        assert!(copy.names.is_empty(), "they keep their names");
        let moving = job(&sources, DropAction::Move, &target).expect("a job");
        assert_eq!(moving.kind, Kind::Move);
        assert_eq!(
            moving.sources,
            std::slice::from_ref(&here),
            "the other is there already"
        );
        assert!(job(&sources, DropAction::Link, &target).is_none());

        let shell = ShellPool::new();
        let gone = root.join("gone.txt");
        let history = test_history();
        let made = make_shortcuts(&shell, &history, &[gone.clone(), here.clone()], &target);
        assert_eq!(
            made.err().map(|error| error.code),
            Some(ErrorCode::NotFound)
        );
        let shortcut = target.join("ნახაზი.dwg - Shortcut.lnk");
        assert!(shortcut.is_file(), "one that fails doesn't stop the others");

        // Redo last: it takes the shortcut back out of the Recycle Bin.
        for (direction, there) in [(Direction::Undo, false), (Direction::Redo, true)] {
            let done = history.undo(direction, None, false, |_, _| {});
            assert!(
                matches!(&done, UndoResult::Done { undone }
                    if undone.kind == Operation::NewShortcut
                        && (undone.files, undone.skipped) == (1, 0)),
                "{done:?}"
            );
            assert_eq!(shortcut.is_file(), there);
            assert!(here.is_file(), "what it leads to stays");
        }
        // Nothing made, nothing to undo.
        make_shortcuts(&shell, &history, &[gone], &target).expect_err("it is gone");
        assert_eq!(history.entries().len(), 1);
    }
}
