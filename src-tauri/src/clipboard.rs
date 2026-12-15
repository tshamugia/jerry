//! The clipboard (#38): Copy, Cut and Paste of files the way Explorer does them, so files go both
//! ways between Jerry and Explorer (and out to Outlook, Telegram), and Copy path / Copy name as
//! text. Entries come by id from an open listing; paths stay here.
//!
//! The OLE work is `jerry_win::clipboard`'s, on the main thread (`jobs::on_main`, ADR-0002).
//! Paste reads the clipboard there and hands the files to Jerry's transfer queue (#54), as a copy
//! or, after a cut, a move: its conflicts, progress and summary are the queue's, as for F5.
//! Without files there, Paste as (#55) saves the clipboard's image or text as a new file.
//! `clipboard:changed` goes to every window on every clipboard change: Jerry's cut shows dimmed
//! while the clipboard holds it (`clipboard_cut_entries`).

use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use jerry_core::create::create_file_with;
use jerry_core::delete::takes_system_folder;
use jerry_core::history::History;
use jerry_core::path::{long_path, plain_path};
use jerry_core::transfer::{Job, Kind};
use jerry_core::{ErrorCode, JerryError};
use jerry_win::clipboard::{self, Op};
use jerry_win::paste_as::{self, Content};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::history::record_new_file;
use crate::jobs;
use crate::listing::Listings;
use crate::transfers::Transfers;

/// `FILE_ATTRIBUTE_DIRECTORY`.
const DIRECTORY: u32 = 0x10;

/// Sent to every window on every clipboard change, Jerry's own included.
#[derive(Debug, Clone, Serialize, Type, Event)]
#[tauri_specta(event_name = "clipboard:changed")]
pub struct ClipboardChanged {
    /// Jerry's cut is on the clipboard: its rows show dimmed (`clipboard_cut_entries`).
    pub cut: bool,
}

/// What Paste finds on the clipboard: files to copy or move, or what it saves as a new file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardContent {
    Files,
    Text,
    Image,
}

/// The names Paste as suggests, by what it saves: the UI's, with their extensions.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
pub struct PasteNames {
    pub text: String,
    pub image: String,
}

/// What Copy path and Copy name put on the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CopyText {
    /// The full path (Ctrl+Shift+C).
    Path,
    /// The name, with its extension (Ctrl+Alt+C).
    Name,
}

/// Starts telling the windows about clipboard changes. Call from `setup`, on the main thread,
/// after `jerry_win::main_thread::init`.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    let watched = clipboard::watch(move || {
        let changed = ClipboardChanged {
            cut: clipboard::has_cut(),
        };
        if let Err(error) = changed.emit(&app) {
            tracing::error!(%error, "can't send clipboard:changed");
        }
    });
    if let Err(error) = watched {
        tracing::error!(code = ?error.code, "the clipboard isn't watched: cut rows stay dimmed");
    }
}

/// Copy (Ctrl+C), or Cut (`cut`, Ctrl+X): puts entries `entries` of listing `listing` on the
/// clipboard as Explorer does. `NotFound` for an entry or listing that is gone.
#[tauri::command]
#[specta::specta]
pub async fn clipboard_copy(
    app: AppHandle,
    listing: u32,
    entries: Vec<u32>,
    cut: bool,
) -> Result<(), JerryError> {
    let paths = paths_of(&app.state::<Listings>(), listing, &entries)?;
    let op = if cut { Op::Cut } else { Op::Copy };
    jobs::on_main("clipboard copy", move || clipboard::put_files(&paths, op)).await
}

/// Paste (Ctrl+V): queues a copy of the files on the clipboard, or a move after a Cut, whoever
/// put them there, into the folder of listing `listing`, or into its subfolder `into` (an entry
/// that is a file pastes into the listing's folder), and returns the job's id. The transfer queue
/// does the rest: a name that is taken is a conflict the user answers, never replaced unasked.
/// Once a cut's move is queued, the clipboard is emptied as Explorer does after pasting a cut, so
/// a second Paste doesn't move the same files again. Without files on the clipboard nothing happens
/// (null), and the UI goes on with `paste_as_file`. A cut that would move a system folder fails with
/// `AccessDenied` (data safety rule 6).
#[tauri::command]
#[specta::specta]
pub async fn clipboard_paste(
    app: AppHandle,
    listing: u32,
    into: Option<u32>,
) -> Result<Option<u32>, JerryError> {
    let destination = destination(&app.state::<Listings>(), listing, into)?;
    let Some(files) = jobs::on_main("clipboard read", clipboard::read_files).await? else {
        tracing::debug!("no files on the clipboard to paste");
        return Ok(None);
    };
    let transfers = app.state::<Transfers>().inner().clone();
    let (paths, op) = (files.paths.clone(), files.op);
    let id = jobs::background("paste", move || {
        let job = paste_job(&paths, op, destination)?;
        Ok(transfers.enqueue(job))
    })
    .await?;
    tracing::info!(id, files = files.paths.len(), ?op, "paste queued");
    if op == Op::Cut {
        jobs::on_main("clipboard finish cut", move || {
            clipboard::finish_cut(&files);
            Ok(())
        })
        .await?;
    }
    Ok(Some(id))
}

/// Paste as (#55): saves the image on the clipboard as a `.png`, or its text as a `.txt` (UTF-8), a
/// new file named as `names` suggests in the folder of listing `listing`, or in its subfolder
/// `into` as `clipboard_paste` takes it. A name that is taken gets a number. With text and an image
/// there it is the text, unless that is blank. Returns the name the file got; null when the
/// clipboard holds neither, and nothing happens.
#[tauri::command]
#[specta::specta]
pub async fn paste_as_file(
    app: AppHandle,
    listing: u32,
    into: Option<u32>,
    names: PasteNames,
) -> Result<Option<String>, JerryError> {
    let destination = destination(&app.state::<Listings>(), listing, into)?;
    let Some(content) = jobs::on_main("clipboard read", paste_as::read).await? else {
        tracing::debug!("no text or image on the clipboard to paste");
        return Ok(None);
    };
    let history = app.state::<History>().inner().clone();
    jobs::background("paste as file", move || {
        save(content, &destination, &names, &history).map(Some)
    })
    .await
}

/// Saves `content` in `folder` under the name `names` has for it; the name it got.
fn save(
    content: Content,
    folder: &Path,
    names: &PasteNames,
    history: &History,
) -> Result<String, JerryError> {
    let (name, bytes) = match content {
        Content::Text(text) => (&names.text, text.into_bytes()),
        Content::Image(image) => (&names.image, image.into_png()?),
    };
    let created = create_file_with(folder, name, &bytes)?;
    tracing::info!(bytes = bytes.len(), "clipboard saved as a file");
    record_new_file(history, &folder.join(&created));
    Ok(created)
}

/// The job that pastes `paths` (the clipboard's, as written there) into `destination`: a move
/// after a cut (`op`), else a copy. A cut that takes a system folder with it is refused.
fn paste_job(paths: &[PathBuf], op: Op, destination: PathBuf) -> Result<Job, JerryError> {
    let kind = match op {
        Op::Cut => {
            refuse_system_folders(paths)?;
            Kind::Move
        }
        Op::Copy => Kind::Copy,
    };
    let sources = paths
        .iter()
        .map(|path| long_path(path))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Job {
        kind,
        sources,
        destination,
        names: Vec::new(),
    })
}

/// Copy path (Ctrl+Shift+C) or Copy name (Ctrl+Alt+C): puts the full paths, or the names, of
/// entries `entries` of listing `listing` on the clipboard as text, one per line, exactly (paths
/// without the `\\?\` prefix). `NotFound` for an entry or listing that is gone.
#[tauri::command]
#[specta::specta]
pub async fn clipboard_copy_text(
    app: AppHandle,
    listing: u32,
    entries: Vec<u32>,
    text: CopyText,
) -> Result<(), JerryError> {
    let paths = paths_of(&app.state::<Listings>(), listing, &entries)?;
    let joined = lines(&paths, text);
    jobs::on_main("clipboard copy text", move || clipboard::set_text(&joined)).await
}

/// The entries of listing `listing` that Jerry cut, while the clipboard still holds that cut:
/// they show dimmed. Asked again on every `clipboard:changed` and when a listing is in.
#[tauri::command]
#[specta::specta]
pub async fn clipboard_cut_entries(app: AppHandle, listing: u32) -> Result<Vec<u32>, JerryError> {
    if !clipboard::has_cut() {
        return Ok(Vec::new());
    }
    let listings = app.state::<Listings>().inner().clone();
    jobs::background("clipboard cut entries", move || {
        let cut = clipboard::cut_paths();
        let Some(folder) = listings.folder(listing) else {
            // Search results: by their paths.
            let cut: HashSet<PathBuf> = cut.into_iter().collect();
            return Ok(listings
                .results(listing)
                .map(|results| results.entries_at(&cut))
                .unwrap_or_default());
        };
        let names: HashSet<Vec<u16>> = cut
            .iter()
            .filter(|path| path.parent() == Some(folder.as_path()))
            .filter_map(|path| path.file_name())
            .map(|name| name.encode_wide().collect())
            .collect();
        Ok(listings.entries_named(listing, &names))
    })
    .await
}

/// What Paste would find on the clipboard, whoever put it there: the context menu's Paste says what
/// it makes of it, and is grayed out on null.
#[tauri::command]
#[specta::specta]
pub async fn clipboard_content() -> Option<ClipboardContent> {
    clipboard::kind().map(|kind| match kind {
        clipboard::Kind::Files => ClipboardContent::Files,
        clipboard::Kind::Text => ClipboardContent::Text,
        clipboard::Kind::Image => ClipboardContent::Image,
    })
}

/// At exit, on the main thread: Jerry's files stay on the clipboard once it is gone.
pub fn flush_on_exit() {
    clipboard::flush();
}

/// The exact paths of entries `entries` of listing `listing`.
pub(crate) fn paths_of(
    listings: &Listings,
    listing: u32,
    entries: &[u32],
) -> Result<Vec<PathBuf>, JerryError> {
    if entries.is_empty() {
        return Err(JerryError::new(ErrorCode::NotFound));
    }
    entries
        .iter()
        .map(|&entry| {
            listings
                .entry(listing, entry)
                .map(|(path, _, _)| path)
                .ok_or_else(|| JerryError::new(ErrorCode::NotFound))
        })
        .collect()
}

/// Where Paste goes: subfolder `into` of listing `listing` if it is a folder, else the listing's
/// own folder.
fn destination(
    listings: &Listings,
    listing: u32,
    into: Option<u32>,
) -> Result<PathBuf, JerryError> {
    if let Some((path, attributes, _)) = into.and_then(|entry| listings.entry(listing, entry))
        && attributes & DIRECTORY != 0
    {
        return Ok(path);
    }
    listings
        .folder(listing)
        .ok_or_else(|| JerryError::new(ErrorCode::NotFound))
}

/// Copy path's or Copy name's text: one line per path, Windows' line breaks between them.
fn lines(paths: &[PathBuf], text: CopyText) -> OsString {
    let mut joined = OsString::new();
    for (at, path) in paths.iter().enumerate() {
        if at > 0 {
            joined.push("\r\n");
        }
        match text {
            CopyText::Path => joined.push(plain_path(path)),
            CopyText::Name => joined.push(path.file_name().unwrap_or(path.as_os_str())),
        }
    }
    joined
}

/// A move that takes Windows, Program Files or the Users root with it is refused: Jerry never
/// moves them (data safety rule 6). `AccessDenied` with the first such path.
fn refuse_system_folders(sources: &[PathBuf]) -> Result<(), JerryError> {
    static SYSTEM: OnceLock<Vec<PathBuf>> = OnceLock::new();
    let system = SYSTEM.get_or_init(jerry_win::folders::system_folders);
    match sources
        .iter()
        .find(|source| takes_system_folder(source, system))
    {
        Some(source) => {
            tracing::warn!(path = %source.display(), "refused to move a system folder");
            Err(JerryError::new(ErrorCode::AccessDenied).at(source))
        }
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use jerry_core::history::{Direction, UndoResult};

    use super::*;
    use crate::history::test_history;

    #[test]
    fn paste_as_saves_text_and_images_under_the_suggested_names() {
        let dir = tempfile::tempdir().expect("temp folder");
        let history = test_history();
        let names = PasteNames {
            text: "ჩასმული ტექსტი.txt".to_owned(),
            image: "სურათი.png".to_owned(),
        };
        let text = || Content::Text("ხარჯთაღრიცხვა\r\n№ 1".to_owned());
        assert_eq!(
            save(text(), dir.path(), &names, &history).as_deref(),
            Ok("ჩასმული ტექსტი.txt")
        );
        assert_eq!(
            save(text(), dir.path(), &names, &history).as_deref(),
            Ok("ჩასმული ტექსტი (2).txt")
        );
        let written = std::fs::read(dir.path().join("ჩასმული ტექსტი (2).txt")).expect("read");
        assert_eq!(written, "ხარჯთაღრიცხვა\r\n№ 1".as_bytes());

        let png = Content::Image(paste_as::Image::Png(b"png".to_vec()));
        assert_eq!(
            save(png, dir.path(), &names, &history).as_deref(),
            Ok("სურათი.png")
        );
        assert_eq!(
            std::fs::read(dir.path().join("სურათი.png")).expect("read"),
            b"png"
        );
        assert_eq!(history.entries().len(), 3);
    }

    #[test]
    fn undo_sends_what_was_pasted_to_the_recycle_bin_and_redo_brings_it_back() {
        let dir = tempfile::tempdir().expect("temp folder");
        let history = test_history();
        let names = PasteNames {
            text: "ჩასმული ტექსტი.txt".to_owned(),
            image: "x.png".to_owned(),
        };
        let content = Content::Text("ხარჯთაღრიცხვა".to_owned());
        save(content, dir.path(), &names, &history).expect("saves");
        let pasted = dir.path().join("ჩასმული ტექსტი.txt");
        for (direction, there) in [(Direction::Undo, false), (Direction::Redo, true)] {
            let done = history.undo(direction, None, false, |_, _| {});
            assert!(
                matches!(&done, UndoResult::Done { undone } if undone.skipped == 0),
                "{done:?}"
            );
            assert_eq!(pasted.exists(), there);
        }
        // Back out of the Recycle Bin, whole.
        assert_eq!(
            std::fs::read(&pasted).expect("read"),
            "ხარჯთაღრიცხვა".as_bytes()
        );
    }

    #[test]
    fn copy_path_and_name_give_one_line_per_item() {
        let paths = [
            PathBuf::from(r"\\?\C:\Work\ნახაზი — სართული 1.dwg"),
            PathBuf::from(r"\\?\UNC\server\share\ხარჯთაღრიცხვა.pdf"),
            PathBuf::from(r"C:\Work\Folder"),
        ];
        assert_eq!(
            lines(&paths, CopyText::Path),
            OsString::from(
                "C:\\Work\\ნახაზი — სართული 1.dwg\r\n\\\\server\\share\\ხარჯთაღრიცხვა.pdf\r\nC:\\Work\\Folder"
            )
        );
        assert_eq!(
            lines(&paths, CopyText::Name),
            OsString::from("ნახაზი — სართული 1.dwg\r\nხარჯთაღრიცხვა.pdf\r\nFolder")
        );
        assert_eq!(
            lines(&paths[..1], CopyText::Name),
            OsString::from("ნახაზი — სართული 1.dwg")
        );
    }

    #[test]
    fn paste_queues_a_copy_or_after_a_cut_a_move_of_the_exact_paths() {
        let destination = PathBuf::from(r"\\?\D:\არქივი");
        let paths = [
            PathBuf::from(r"C:\Work\ნახაზი.dwg"),
            PathBuf::from(r"\\server\share\ხარჯთაღრიცხვა.pdf"),
        ];
        let copy = paste_job(&paths, Op::Copy, destination.clone()).expect("a job");
        assert_eq!(copy.kind, Kind::Copy);
        assert_eq!(
            copy.sources,
            [
                PathBuf::from(r"\\?\C:\Work\ნახაზი.dwg"),
                PathBuf::from(r"\\?\UNC\server\share\ხარჯთაღრიცხვა.pdf"),
            ]
        );
        assert_eq!(copy.destination, destination);
        assert!(copy.names.is_empty(), "they keep their names");
        let cut = paste_job(&paths, Op::Cut, destination.clone()).expect("a job");
        assert_eq!(cut.kind, Kind::Move);

        let windows = jerry_win::folders::system_folders()
            .first()
            .cloned()
            .expect("Windows' folder");
        let refused = paste_job(&[windows], Op::Cut, destination.clone());
        assert_eq!(
            refused.err().map(|error| error.code),
            Some(ErrorCode::AccessDenied)
        );
    }

    #[test]
    fn moving_a_system_folder_or_what_holds_it_is_refused() {
        let system = jerry_win::folders::system_folders();
        let windows = system.first().expect("Windows' folder");
        let error = refuse_system_folders(&[PathBuf::from(r"D:\Work\a.txt"), windows.clone()])
            .expect_err("refused");
        assert_eq!(error.code, ErrorCode::AccessDenied);
        assert_eq!(error.path.as_deref(), Some(windows.as_path()));
        let root = windows.ancestors().last().unwrap_or(Path::new(r"C:\"));
        assert!(refuse_system_folders(&[root.to_path_buf()]).is_err());
        assert!(refuse_system_folders(&[windows.join("Temp").join("x.txt")]).is_ok());
    }
}
