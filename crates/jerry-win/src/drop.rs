//! OLE drops into Jerry's windows (Tech PRD «Drag & drop» → «ჩაგდება Jerry-ში», ADR-0003, #59).
//!
//! Getting OLE to call Jerry is the hard part. Under the cursor there is always one of WebView2's
//! windows, which belong to the browser process, and OLE never walks up from them to Jerry's: a
//! target registered on Jerry's own windows isn't called while the cursor is over the page. So
//! [`install`] puts Jerry's `IDropTarget` on a transparent popup over the page, shown only while a
//! drag is over Jerry (the private `Overlay`); the page gets no mouse input during an OLE drag
//! anyway.
//!
//! The target reads what is dragged once, as it enters, and tells a [`DropHandler`] the rest: where
//! the cursor is and which keys are down. The handler answers at once with the action a drop would
//! have and the text under the cursor; finding the element under the cursor is the UI's job, a
//! frame behind (`src-tauri`).
//!
//! Jerry moves and copies the files itself, through its transfer queue, so `Drop` never tells the
//! source that they moved: it returns NONE for a move and writes "Performed DropEffect" = NONE,
//! and the source deletes nothing (data safety rule 1).
//!
//! Only files (`CF_HDROP`) are taken. Text and virtual files (Outlook's attachments, browsers'
//! images: #61) show the "no drop" cursor.
//!
//! Main thread only, after [`main_thread::init`](crate::main_thread::init).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use jerry_core::JerryError;
use jerry_core::drop::{Actions, DropAction, Modifiers};
use jerry_core::job::run_job;
use jerry_core::path::long_path;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, POINTL, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget,
    IDropTarget_Impl, MK_ALT, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::{
    MK_CONTROL, MK_RBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{
    CFSTR_PERFORMEDDROPEFFECT, CLSID_DragDropHelper, IDropTargetHelper,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GA_ROOT, GW_HWNDPREV, GetAncestor, GetClientRect,
    GetCursorPos, GetForegroundWindow, GetWindow, GetWindowThreadProcessId, HWND_TOP, IsIconic,
    IsWindowVisible, LWA_ALPHA, MA_NOACTIVATE, RegisterClassW, SW_HIDE, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer,
    SetWindowPos, ShowWindow, WM_DESTROY, WM_MOUSEACTIVATE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WindowFromPoint,
};
use windows::core::{PCWSTR, Ref, implement, w};

use crate::data_object::{self, Description};
use crate::drag;

/// A point in the window's client area, in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// A drag of files that came over a window.
#[derive(Clone, Debug)]
pub struct Dragged {
    /// Their exact long paths.
    pub paths: Vec<PathBuf>,
    /// What the source lets a target do with them.
    pub allowed: Actions,
    /// Dragged with the right button: the drop asks what to do.
    pub right_button: bool,
}

/// What a drop at the cursor would do, for Windows to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Feedback {
    /// `None`: no drop here, with the "no drop" cursor.
    pub action: Option<DropAction>,
    /// The text under the drag image, with `%1` where `insert` goes ("Move to %1"). Empty:
    /// Windows' own ("Move").
    pub message: String,
    /// The target's name.
    pub insert: String,
}

/// Jerry's side of the drags over one window. Called on the main thread from inside OLE's calls:
/// answer at once, and don't send the page events from here (ADR-0002).
pub trait DropHandler {
    fn enter(&self, dragged: Dragged, at: Point, keys: Modifiers) -> Feedback;
    fn over(&self, at: Point, keys: Modifiers) -> Feedback;
    /// The drag left the window, was cancelled, or was let go where no drop was possible.
    fn leave(&self);
    /// Dropped. Returns what Jerry is going to do, for the source to know.
    fn dropped(&self, at: Point, keys: Modifiers) -> Option<DropAction>;
}

/// Makes Jerry's window `top` a drop target. Its drags go to `handler` for as long as the window
/// lives. Doing it again for the same window changes nothing.
pub fn install(top: isize, handler: Rc<dyn DropHandler>) -> Result<(), JerryError> {
    let top = HWND(top as *mut core::ffi::c_void);
    if OVERLAYS.with_borrow(|overlays| overlays.iter().any(|overlay| overlay.top == top)) {
        return Ok(());
    }
    let window = create_window(top)?;
    // SAFETY: creating the Shell's in-process drag image helper on this STA thread.
    let helper = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }
        .inspect_err(|error| tracing::warn!(%error, "no drag images over Jerry"))
        .ok();
    let target: IDropTarget = Target {
        top,
        handler,
        helper,
        session: RefCell::new(None),
    }
    .into();
    // SAFETY: our own live window, on its thread, where OLE is initialized; OLE keeps its own
    // reference to the target until RevokeDragDrop in WM_DESTROY.
    unsafe { RegisterDragDrop(window, &target) }?;
    OVERLAYS.with_borrow_mut(|overlays| {
        overlays.push(Overlay {
            top,
            window,
            press: None,
            visible: false,
            interval: 0,
        });
    });
    tick(window);
    Ok(())
}

/// How often an overlay looks for a drag: rarely while its window can't be seen, every 50 ms while
/// no mouse button is down, every frame while one is.
const HIDDEN_MS: u32 = 500;
const IDLE_MS: u32 = 50;
const ACTIVE_MS: u32 = 16;
const TIMER: usize = 1;

/// A button that is down over Jerry this long after Jerry first saw it, while another program is
/// still in front, was pressed outside: a press on Jerry would have brought it to the front.
const SETTLED: Duration = Duration::from_millis(150);

/// The transparent window over one of Jerry's windows that carries its drop target. A timer shows
/// it while a mouse button pressed outside Jerry is held over it (a drag from another program), or
/// while Jerry's own drag runs, and hides it right after.
struct Overlay {
    /// Jerry's window, the overlay's owner.
    top: HWND,
    window: HWND,
    /// The mouse button that is down, if one is.
    press: Option<Press>,
    visible: bool,
    /// The timer's, in milliseconds.
    interval: u32,
}

#[derive(Clone, Copy)]
struct Press {
    /// First seen down with the cursor outside Jerry's window.
    outside: bool,
    seen: Instant,
}

thread_local! {
    /// The overlays of Jerry's windows, on the main thread.
    static OVERLAYS: RefCell<Vec<Overlay>> = const { RefCell::new(Vec::new()) };
}

/// Shows or hides every overlay for where the mouse is now. [`drag::drag_files`] calls it right
/// before Jerry's own drag starts, so OLE finds Jerry's target from the first move.
pub(crate) fn sync() {
    let windows: Vec<HWND> =
        OVERLAYS.with_borrow(|overlays| overlays.iter().map(|overlay| overlay.window).collect());
    windows.into_iter().for_each(tick);
}

/// One look at the mouse for the overlay `window`.
fn tick(window: HWND) {
    // Worked out on a copy: `SetWindowPos` sends messages, and one of them may land here again.
    let Some(mut overlay) = OVERLAYS.with_borrow(|overlays| {
        overlays
            .iter()
            .find(|overlay| overlay.window == window)
            .map(|overlay| Overlay { ..*overlay })
    }) else {
        return;
    };
    let was_visible = overlay.visible;
    let interval = overlay.look();
    let changed = interval != overlay.interval;
    overlay.interval = interval;
    let show = (overlay.visible != was_visible).then_some((overlay.top, overlay.visible));
    OVERLAYS.with_borrow_mut(|overlays| {
        if let Some(kept) = overlays.iter_mut().find(|kept| kept.window == window) {
            *kept = overlay;
        }
    });
    match show {
        Some((top, true)) => cover(window, top),
        Some((_, false)) => {
            // SAFETY: our own window.
            let _ = unsafe { ShowWindow(window, SW_HIDE) };
        }
        None => {}
    }
    if changed {
        // SAFETY: replaces the timer on our own window.
        if unsafe { SetTimer(Some(window), TIMER, interval, None) } == 0 {
            tracing::error!("no timer for the drop overlay: drops from other programs won't work");
        }
    }
}

impl Overlay {
    /// Decides whether the overlay belongs on screen now, and how soon to look again.
    fn look(&mut self) -> u32 {
        // SAFETY: plain window queries.
        let on_screen =
            unsafe { IsWindowVisible(self.top).as_bool() && !IsIconic(self.top).as_bool() };
        if !on_screen {
            self.press = None;
            self.visible = false;
            return HIDDEN_MS;
        }
        if !drag::button_down() {
            // The common look, kept to two key reads.
            self.press = None;
            self.visible = false;
            return IDLE_MS;
        }
        let over = self.under_cursor();
        let now = Instant::now();
        let press = *self.press.get_or_insert(Press {
            outside: !over,
            seen: now,
        });
        let foreign =
            over && (press.outside || (now.duration_since(press.seen) >= SETTLED && !in_front()));
        self.visible = over && (foreign || drag::is_dragging());
        ACTIVE_MS
    }

    /// Whether the window under the cursor is Jerry's, or the overlay over it.
    fn under_cursor(&self) -> bool {
        let mut cursor = POINT::default();
        // SAFETY: a valid out pointer.
        if unsafe { GetCursorPos(&mut cursor) }.is_err() {
            return false;
        }
        // SAFETY: plain window queries.
        let under = unsafe { GetAncestor(WindowFromPoint(cursor), GA_ROOT) };
        under == self.top || under == self.window
    }
}

/// Whether the window in front is one of Jerry's.
fn in_front() -> bool {
    let mut owner = 0;
    // SAFETY: plain queries with a valid out pointer; no window leaves `owner` 0.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut owner));
        owner == GetCurrentProcessId()
    }
}

/// Puts the overlay `window` exactly over the client area of `top`, right above it: windows of
/// other programs in front of Jerry stay in front of the overlay too.
fn cover(window: HWND, top: HWND) {
    let (mut client, mut origin) = (RECT::default(), POINT::default());
    // SAFETY: our own windows and valid out pointers.
    unsafe {
        if GetClientRect(top, &mut client).is_err() || !ClientToScreen(top, &mut origin).as_bool() {
            return;
        }
        let above = match GetWindow(top, GW_HWNDPREV) {
            Ok(above) if above != window => above,
            _ => HWND_TOP,
        };
        let placed = SetWindowPos(
            window,
            Some(above),
            origin.x,
            origin.y,
            client.right,
            client.bottom,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
        );
        if let Err(error) = placed {
            tracing::warn!(%error, "couldn't show the drop overlay");
        }
    }
}

/// The hidden popup over `top`: owned by it, never activated.
fn create_window(top: HWND) -> Result<HWND, JerryError> {
    let class = w!("JerryDropOverlay");
    // SAFETY: the module handle of this process.
    let instance = unsafe { GetModuleHandleW(None) }?;
    let info = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: a valid class description. A repeated registration fails harmlessly.
    unsafe { RegisterClassW(&info) };
    // SAFETY: a window of the registered class, owned by a live window of this thread.
    let window = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(top),
            None,
            Some(instance.into()),
            None,
        )
    }?;
    // Invisible, but still under the cursor to Windows: with alpha 0 it wouldn't be.
    // SAFETY: our own layered window.
    unsafe { SetLayeredWindowAttributes(window, COLORREF(0), 1, LWA_ALPHA) }?;
    Ok(window)
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER => {
            let _ = run_job("drop overlay", || {
                tick(window);
                Ok(())
            });
            LRESULT(0)
        }
        // Never takes the focus from the page.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => {
            // SAFETY: our own window, on its thread; the target was registered on it.
            let _ = unsafe { RevokeDragDrop(window) };
            OVERLAYS.with_borrow_mut(|overlays| overlays.retain(|kept| kept.window != window));
            LRESULT(0)
        }
        // SAFETY: default handling for our own window.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Explorer's file list sets this DWORD in what it drags: no text by the cursor. The Shell's drag
/// image heeds it once the process it draws in has dragged something itself (seen on Windows 11
/// 26H2): after Jerry's first own drag, files from Explorer came without "Move to Drawings" and
/// the "no drop" icon. The SDK doesn't name it.
const DISABLE_DRAG_TEXT: PCWSTR = w!("DisableDragText");

/// The drop target of one window.
#[implement(IDropTarget)]
struct Target {
    top: HWND,
    handler: Rc<dyn DropHandler>,
    /// Draws the source's drag image and text over Jerry.
    helper: Option<IDropTargetHelper>,
    session: RefCell<Option<Session>>,
}

/// The drag that is over the window.
struct Session {
    data: IDataObject,
    allowed: Actions,
    /// It carries files: the handler knows about it.
    files: bool,
    /// What the data object says about the drop now.
    described: Option<Description>,
    /// The source's own [`DISABLE_DRAG_TEXT`], off while the drag is over Jerry.
    no_text: Option<u32>,
}

impl Session {
    /// Lets Jerry's text show, whatever the source wanted over its own windows.
    fn allow_text(&mut self) {
        self.no_text = data_object::dword(&self.data, DISABLE_DRAG_TEXT).filter(|&off| off != 0);
        if self.no_text.is_some() {
            self.set_no_text(0);
        }
    }

    fn set_no_text(&self, off: u32) {
        if let Err(error) = data_object::set_dword(&self.data, DISABLE_DRAG_TEXT, off) {
            tracing::debug!(code = ?error.code, "the source keeps its drag text setting");
        }
    }

    /// Shows `feedback` by the cursor and returns its effect. Windows reads the text from the data
    /// object on the next `IDropTargetHelper` call.
    fn show(&mut self, feedback: &Feedback) -> DROPEFFECT {
        let action = feedback.action.filter(|&action| self.allowed.has(action));
        let described = Some(description(action, feedback));
        if self.described != described {
            self.describe(described);
        }
        effect(action)
    }

    fn describe(&mut self, description: Option<Description>) {
        if let Err(error) = data_object::set_description(&self.data, description.as_ref()) {
            // Some programs' data objects take nothing: their drags go without the text.
            tracing::debug!(code = ?error.code, "no drop description");
        }
        self.described = description;
    }
}

/// What to show by the cursor. A refused drop needs the "no drop" icon said outright: without it
/// Windows shows the text of the drag's default action, "Copy", though nothing would be dropped.
fn description(action: Option<DropAction>, feedback: &Feedback) -> Description {
    Description {
        action,
        message: action.map_or_else(String::new, |_| feedback.message.clone()),
        insert: action.map_or_else(String::new, |_| feedback.insert.clone()),
    }
}

fn effect(action: Option<DropAction>) -> DROPEFFECT {
    match action {
        None => DROPEFFECT_NONE,
        Some(DropAction::Copy) => DROPEFFECT_COPY,
        Some(DropAction::Move) => DROPEFFECT_MOVE,
        Some(DropAction::Link) => DROPEFFECT_LINK,
    }
}

/// What `Drop` tells the source: Jerry moves the files itself, so a move is no effect at all.
fn reported(action: Option<DropAction>, allowed: Actions) -> DROPEFFECT {
    match action {
        Some(DropAction::Move) => DROPEFFECT_NONE,
        action => effect(action.filter(|&action| allowed.has(action))),
    }
}

fn actions(effects: DROPEFFECT) -> Actions {
    let has = |effect: DROPEFFECT| effects.0 & effect.0 != 0;
    Actions {
        copy: has(DROPEFFECT_COPY),
        moves: has(DROPEFFECT_MOVE),
        link: has(DROPEFFECT_LINK),
    }
}

fn modifiers(keys: MODIFIERKEYS_FLAGS) -> Modifiers {
    Modifiers {
        ctrl: keys.0 & MK_CONTROL.0 != 0,
        shift: keys.0 & MK_SHIFT.0 != 0,
        alt: keys.0 & MK_ALT != 0,
    }
}

/// The exact long paths of the dragged files: of Jerry's own drag as it started, else from the
/// data object's `CF_HDROP`. Empty for a drag without files.
fn paths(data: &IDataObject) -> Vec<PathBuf> {
    if let Some(own) = drag::dragged() {
        return own;
    }
    data_object::hdrop_paths(data)
        .unwrap_or_default()
        .iter()
        .filter(|path| path.is_absolute())
        .filter_map(|path| long_path(path).ok())
        .collect()
}

impl Target {
    /// `at` in the window, and as the drag image helper takes it.
    fn place(&self, at: &POINTL) -> (Point, POINT) {
        let screen = POINT { x: at.x, y: at.y };
        let mut client = screen;
        // SAFETY: our own window and a valid point.
        let _ = unsafe { ScreenToClient(self.top, &mut client) };
        (
            Point {
                x: client.x,
                y: client.y,
            },
            screen,
        )
    }

    fn enter(
        &self,
        data: &IDataObject,
        keys: MODIFIERKEYS_FLAGS,
        at: Point,
        allowed: Actions,
    ) -> DROPEFFECT {
        let paths = paths(data);
        let mut session = Session {
            data: data.clone(),
            allowed,
            files: !paths.is_empty(),
            described: None,
            no_text: None,
        };
        session.allow_text();
        let feedback = if session.files {
            let dragged = Dragged {
                paths,
                allowed,
                right_button: keys.0 & MK_RBUTTON.0 != 0,
            };
            self.handler.enter(dragged, at, modifiers(keys))
        } else {
            Feedback::default()
        };
        let effect = session.show(&feedback);
        *self.session.borrow_mut() = Some(session);
        effect
    }

    fn over(&self, keys: MODIFIERKEYS_FLAGS, at: Point) -> DROPEFFECT {
        let mut session = self.session.borrow_mut();
        let Some(session) = session.as_mut() else {
            return DROPEFFECT_NONE;
        };
        let feedback = if session.files {
            self.handler.over(at, modifiers(keys))
        } else {
            Feedback::default()
        };
        session.show(&feedback)
    }

    fn leave(&self) {
        let Some(mut session) = self.session.borrow_mut().take() else {
            return;
        };
        // So the next target doesn't show "Move to Drawings".
        session.describe(None);
        if let Some(off) = session.no_text {
            session.set_no_text(off);
        }
        if session.files {
            self.handler.leave();
        }
    }

    fn dropped(&self, keys: MODIFIERKEYS_FLAGS, at: Point) -> DROPEFFECT {
        let Some(mut session) = self.session.borrow_mut().take() else {
            return DROPEFFECT_NONE;
        };
        session.describe(None);
        if !session.files {
            return DROPEFFECT_NONE;
        }
        let action = self.handler.dropped(at, modifiers(keys));
        // What sources go by, whatever `Drop` returns (spike #14): nothing left to delete.
        let performed = data_object::set_dword(
            &session.data,
            CFSTR_PERFORMEDDROPEFFECT,
            reported(action, session.allowed).0,
        );
        if let Err(error) = performed {
            tracing::debug!(code = ?error.code, "the source takes no Performed DropEffect");
        }
        // A question Jerry asks next (the right button's menu, a conflict) is in front then. OLE
        // lets the window that got the drop do that.
        // SAFETY: our own window.
        if !unsafe { SetForegroundWindow(self.top) }.as_bool() {
            tracing::debug!("Windows kept another window in front after the drop");
        }
        reported(action, session.allowed)
    }
}

/// Runs one of OLE's calls: a panic in it is logged and refuses the drop, and Jerry goes on.
fn guarded(name: &'static str, call: impl FnOnce() -> DROPEFFECT) -> DROPEFFECT {
    run_job(name, || Ok(call())).unwrap_or(DROPEFFECT_NONE)
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let data = data.ok()?;
        let (at, screen) = self.place(point);
        // SAFETY: OLE passes a valid in/out pointer that holds the effects the source allows.
        let allowed = actions(unsafe { effect.read() });
        let chosen = guarded("drop enter", || self.enter(data, keys, at, allowed));
        // SAFETY: as above.
        unsafe { effect.write(chosen) };
        if let Some(helper) = &self.helper {
            // SAFETY: our window, a live data object and a valid point.
            let _ = unsafe { helper.DragEnter(self.top, data, &screen, chosen) };
        }
        Ok(())
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let (at, screen) = self.place(point);
        let chosen = guarded("drop over", || self.over(keys, at));
        // SAFETY: OLE passes a valid in/out pointer.
        unsafe { effect.write(chosen) };
        if let Some(helper) = &self.helper {
            // SAFETY: a valid point.
            let _ = unsafe { helper.DragOver(&screen, chosen) };
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        guarded("drop leave", || {
            self.leave();
            DROPEFFECT_NONE
        });
        if let Some(helper) = &self.helper {
            // SAFETY: a plain call on the helper.
            let _ = unsafe { helper.DragLeave() };
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let (at, screen) = self.place(point);
        let chosen = guarded("drop", || self.dropped(keys, at));
        // SAFETY: OLE passes a valid in/out pointer.
        unsafe { effect.write(chosen) };
        if let (Some(helper), Ok(data)) = (&self.helper, data.ok()) {
            // SAFETY: a live data object and a valid point.
            let _ = unsafe { helper.Drop(data, &screen, chosen) };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use windows::Win32::System::SystemServices::MK_LBUTTON;

    use super::*;
    use crate::data_object::tests::{files, sta, temp};

    /// Answers every question with `feedback` and notes what it was told.
    #[derive(Default)]
    struct Fake {
        feedback: RefCell<Feedback>,
        told: RefCell<Vec<String>>,
        dragged: RefCell<Option<Dragged>>,
        panics: Cell<bool>,
    }

    impl Fake {
        fn tell(&self, what: String) {
            assert!(!self.panics.get(), "deliberate panic");
            self.told.borrow_mut().push(what);
        }
    }

    impl DropHandler for Fake {
        fn enter(&self, dragged: Dragged, at: Point, _: Modifiers) -> Feedback {
            self.tell(format!("enter {} {}", at.x, at.y));
            *self.dragged.borrow_mut() = Some(dragged);
            self.feedback.borrow().clone()
        }

        fn over(&self, at: Point, keys: Modifiers) -> Feedback {
            self.tell(format!("over {} {} ctrl {}", at.x, at.y, keys.ctrl));
            self.feedback.borrow().clone()
        }

        fn leave(&self) {
            self.tell("leave".into());
        }

        fn dropped(&self, _: Point, _: Modifiers) -> Option<DropAction> {
            self.tell("dropped".into());
            self.feedback.borrow().action
        }
    }

    fn target(handler: &Rc<Fake>) -> IDropTarget {
        Target {
            top: HWND::default(),
            handler: handler.clone(),
            helper: None,
            session: RefCell::new(None),
        }
        .into()
    }

    fn says(action: DropAction) -> Feedback {
        Feedback {
            action: Some(action),
            message: "Move 2 items to %1".into(),
            insert: "ნახაზები".into(),
        }
    }

    const ALL: DROPEFFECT = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);
    const AT: POINTL = POINTL { x: 10, y: 20 };

    #[test]
    fn a_drag_is_read_once_and_followed_to_its_drop() {
        sta();
        let (_dir, dir) = temp();
        let paths = files(&dir, &["ნახაზი.dwg", "b.txt"]);
        let data = data_object::files(&paths).unwrap();
        let handler = Rc::new(Fake::default());
        handler.feedback.replace(says(DropAction::Move));
        let target = target(&handler);

        let (mut entered, mut over, mut dropped) = (ALL, ALL, ALL);
        // SAFETY: calls on live objects of this thread, as OLE makes them.
        unsafe {
            target
                .DragEnter(&data, MK_RBUTTON, AT, &mut entered)
                .unwrap();
            target
                .DragOver(MK_RBUTTON | MK_CONTROL, AT, &mut over)
                .unwrap();
            target
                .Drop(&data, MODIFIERKEYS_FLAGS(0), AT, &mut dropped)
                .unwrap();
        }
        assert_eq!((entered, over), (DROPEFFECT_MOVE, DROPEFFECT_MOVE));
        assert_eq!(
            *handler.told.borrow(),
            ["enter 10 20", "over 10 20 ctrl true", "dropped"]
        );
        let dragged = handler.dragged.take().unwrap();
        let long: Vec<PathBuf> = paths.iter().map(|path| long_path(path).unwrap()).collect();
        assert_eq!(dragged.paths, long);
        assert!(dragged.right_button);
        assert_eq!(dragged.allowed, Actions::ALL);

        // Jerry moves them itself: the source has nothing left to delete.
        assert_eq!(dropped, DROPEFFECT_NONE);
        assert_eq!(
            data_object::dword(&data, CFSTR_PERFORMEDDROPEFFECT),
            Some(DROPEFFECT_NONE.0)
        );
    }

    #[test]
    fn a_copy_is_reported_and_a_refused_action_isnt_offered() {
        sta();
        let (_dir, dir) = temp();
        let data = data_object::files(&files(&dir, &["a.txt"])).unwrap();
        let handler = Rc::new(Fake::default());
        handler.feedback.replace(says(DropAction::Copy));
        let target = target(&handler);
        let mut dropped = ALL;
        // SAFETY: as above.
        unsafe {
            target
                .DragEnter(&data, MK_LBUTTON, AT, &mut ALL.clone())
                .unwrap();
            target
                .Drop(&data, MODIFIERKEYS_FLAGS(0), AT, &mut dropped)
                .unwrap();
        }
        assert_eq!(dropped, DROPEFFECT_COPY);

        // The source allows only copies: an answer that says move is no drop.
        handler.feedback.replace(says(DropAction::Move));
        let mut effect = DROPEFFECT_COPY;
        // SAFETY: as above.
        unsafe { target.DragEnter(&data, MK_LBUTTON, AT, &mut effect) }.unwrap();
        assert_eq!(effect, DROPEFFECT_NONE);
        // SAFETY: as above.
        unsafe { target.DragLeave() }.unwrap();
        assert_eq!(
            handler.told.borrow().last().map(String::as_str),
            Some("leave")
        );
    }

    #[test]
    fn a_source_that_turns_the_text_off_shows_it_over_jerry() {
        sta();
        let (_dir, dir) = temp();
        let data = data_object::files(&files(&dir, &["ნახაზი.dwg"])).unwrap();
        let handler = Rc::new(Fake::default());
        handler.feedback.replace(says(DropAction::Move));
        let target = target(&handler);
        let off = || data_object::dword(&data, DISABLE_DRAG_TEXT);
        // SAFETY: calls on live objects of this thread, as OLE makes them.
        let enter = || unsafe { target.DragEnter(&data, MK_LBUTTON, AT, &mut ALL.clone()) };
        // SAFETY: as above.
        let leave = || unsafe { target.DragLeave() };

        // Not every source has it: then Jerry leaves it out too.
        enter().unwrap();
        leave().unwrap();
        assert_eq!(off(), None);

        data_object::set_dword(&data, DISABLE_DRAG_TEXT, 1).unwrap();
        enter().unwrap();
        assert_eq!(off(), Some(0));
        leave().unwrap();
        assert_eq!(off(), Some(1));
    }

    #[test]
    fn a_drag_without_files_is_refused_untold() {
        sta();
        // SAFETY: an empty data object of the Shell.
        let data: IDataObject = unsafe {
            windows::Win32::UI::Shell::SHCreateDataObject(None, None, None::<&IDataObject>)
        }
        .unwrap();
        let handler = Rc::new(Fake::default());
        handler.feedback.replace(says(DropAction::Copy));
        let target = target(&handler);
        let (mut entered, mut over) = (ALL, ALL);
        // SAFETY: calls on live objects of this thread, as OLE makes them.
        unsafe {
            target
                .DragEnter(&data, MK_LBUTTON, AT, &mut entered)
                .unwrap();
            target.DragOver(MK_LBUTTON, AT, &mut over).unwrap();
            target.DragLeave().unwrap();
        }
        assert_eq!((entered, over), (DROPEFFECT_NONE, DROPEFFECT_NONE));
        assert!(handler.told.borrow().is_empty());
    }

    #[test]
    fn a_panic_refuses_the_drop_and_stays_inside() {
        sta();
        let (_dir, dir) = temp();
        let data = data_object::files(&files(&dir, &["a.txt"])).unwrap();
        let handler = Rc::new(Fake::default());
        handler.feedback.replace(says(DropAction::Copy));
        let target = target(&handler);
        let (mut entered, mut over) = (ALL, ALL);
        // SAFETY: calls on live objects of this thread, as OLE makes them.
        unsafe {
            target
                .DragEnter(&data, MK_LBUTTON, AT, &mut entered)
                .unwrap();
            handler.panics.set(true);
            target.DragOver(MK_LBUTTON, AT, &mut over).unwrap();
        }
        assert_eq!((entered, over), (DROPEFFECT_COPY, DROPEFFECT_NONE));
    }

    #[test]
    fn the_text_goes_with_the_action() {
        let shown = description(Some(DropAction::Copy), &says(DropAction::Copy));
        assert_eq!(shown.message, "Move 2 items to %1");
        assert_eq!(shown.insert, "ნახაზები");
        let refused = description(None, &says(DropAction::Copy));
        assert_eq!((refused.message, refused.insert), Default::default());
    }
}
