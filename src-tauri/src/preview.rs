//! The preview panel's file (#69): which entry each window previews, its Shell properties, and
//! the one file the asset protocol serves that window (`asset.rs`).
//!
//! `preview_open` makes an entry of an open listing the window's preview and gives the UI a
//! token for it; `preview_close` ends it. The asset protocol serves a window only its preview's
//! file, by that token, and nothing once the preview closed or moved on: the dynamic scope of the
//! Tech PRD («Preview»). A folder or a cloud-only file gets no token: the asset protocol never
//! serves a folder, and never reads a cloud-only file, which would download it. The path stays
//! here; the UI only ever has the token.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use jerry_core::{ErrorCode, JerryError};
use jerry_win::icons::keys::CLOUD_ONLY;
use jerry_win::properties::{FileProperties, Properties};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager, WebviewWindow};

use crate::listing::Listings;

/// `FILE_ATTRIBUTE_DIRECTORY`.
const DIRECTORY: u32 = 0x10;

/// Each window's preview: the file the asset protocol serves it.
#[derive(Default)]
pub struct Previews {
    files: Mutex<HashMap<String, Previewed>>,
    /// The last token given; tokens start at 1.
    last: AtomicU32,
}

struct Previewed {
    token: u32,
    path: PathBuf,
}

impl Previews {
    /// Makes `path` window `window`'s preview, with a new token.
    fn open(&self, window: &str, path: PathBuf) -> u32 {
        let token = self.last.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        self.files()
            .insert(window.to_owned(), Previewed { token, path });
        token
    }

    /// Window `window` previews nothing the asset protocol serves, or the window is gone.
    pub fn close(&self, window: &str) {
        self.files().remove(window);
    }

    /// The file window `window` previews, if `token` is its token.
    pub fn file(&self, window: &str, token: u32) -> Option<PathBuf> {
        self.files()
            .get(window)
            .filter(|previewed| previewed.token == token)
            .map(|previewed| previewed.path.clone())
    }

    fn files(&self) -> MutexGuard<'_, HashMap<String, Previewed>> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Makes entry `entry` of listing `listing` this window's preview, in place of the one before.
/// Its asset token (`http://asset.localhost/<token>`), or none for a folder or a file the listing
/// has as cloud-only: then the asset protocol serves this window nothing. `NotFound` for an
/// entry or listing that is gone, and the window previews nothing.
#[tauri::command]
#[specta::specta]
pub async fn preview_open(
    app: AppHandle,
    window: WebviewWindow,
    listing: u32,
    entry: u32,
) -> Result<Option<u32>, JerryError> {
    let previews = app.state::<Previews>();
    let Some((path, attributes, _)) = app.state::<Listings>().entry(listing, entry) else {
        previews.close(window.label());
        return Err(JerryError::new(ErrorCode::NotFound));
    };
    if attributes & (DIRECTORY | CLOUD_ONLY) != 0 {
        previews.close(window.label());
        return Ok(None);
    }
    Ok(Some(previews.open(window.label(), path)))
}

/// This window previews nothing: the asset protocol serves it nothing.
#[tauri::command]
#[specta::specta]
pub async fn preview_close(app: AppHandle, window: WebviewWindow) {
    app.state::<Previews>().close(window.label());
}

/// What the preview panel shows of a file's Shell properties; each is missing where Windows has
/// none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewProperties {
    /// Windows' name for the file's type, as Explorer's Type column says it ("PDF Document").
    pub type_text: Option<String>,
    /// An image's or a video's size in pixels.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// A document's page count.
    pub pages: Option<u32>,
    /// A document's title and authors.
    pub title: Option<String>,
    pub authors: Vec<String>,
    /// The file's own Windows Tags, read only.
    pub tags: Vec<String>,
}

impl From<FileProperties> for PreviewProperties {
    fn from(properties: FileProperties) -> Self {
        Self {
            type_text: properties.type_text,
            width: properties.width,
            height: properties.height,
            pages: properties.pages,
            title: properties.title,
            authors: properties.authors,
            tags: properties.tags,
        }
    }
}

/// The Shell properties of entry `entry` of listing `listing`, read on their Shell pool with a
/// timeout (`jerry_win::properties`); a cloud-only file's without opening it. `NotFound` for an
/// entry or listing that is gone or a path too long for the Shell, `ERROR_TIMEOUT` (as `Os`)
/// for a hung property handler.
#[tauri::command]
#[specta::specta]
pub async fn preview_properties(
    app: AppHandle,
    listing: u32,
    entry: u32,
) -> Result<PreviewProperties, JerryError> {
    let (path, attributes, _) = app
        .state::<Listings>()
        .entry(listing, entry)
        .ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
    let (sender, read) = tokio::sync::oneshot::channel();
    app.state::<Properties>()
        .read(path, attributes, move |result| {
            let _ = sender.send(result);
        });
    read.await
        .unwrap_or_else(|_| Err(JerryError::internal()))
        .map(PreviewProperties::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_served_only_the_file_it_previews_now() {
        let previews = Previews::default();
        let first = previews.open("main", PathBuf::from(r"C:\a.pdf"));
        assert_eq!(
            previews.file("main", first),
            Some(PathBuf::from(r"C:\a.pdf"))
        );
        assert_eq!(previews.file("window-2", first), None, "another window's");

        let second = previews.open("main", PathBuf::from(r"C:\b.jpg"));
        assert_ne!(first, second);
        assert_eq!(previews.file("main", first), None, "the one before");
        assert_eq!(
            previews.file("main", second),
            Some(PathBuf::from(r"C:\b.jpg"))
        );

        previews.close("main");
        assert_eq!(previews.file("main", second), None, "closed");
    }

    #[test]
    fn windows_preview_files_of_their_own() {
        let previews = Previews::default();
        let main = previews.open("main", PathBuf::from(r"C:\a.pdf"));
        let other = previews.open("window-2", PathBuf::from(r"D:\ნახაზი.dwg"));
        previews.close("window-2");
        assert_eq!(
            previews.file("main", main),
            Some(PathBuf::from(r"C:\a.pdf"))
        );
        assert_eq!(previews.file("window-2", other), None);
    }
}
