//! A file's Shell properties for the preview panel's metadata (PRD «Preview პანელი», #69):
//! Windows' name for its type, an image's or a video's size in pixels, a document's page count,
//! title and authors, and the file's own Windows Tags (read only, as Explorer shows them).
//!
//! They come from the file's property store (`SHGetPropertyStoreFromParsingName`), the one
//! Explorer's Details pane reads: the file system's properties plus what the type's property
//! handler reads from the file (EXIF, a PDF's or an Office file's document properties). A
//! cloud-only file (OneDrive "online only") is read with `GPS_FASTPROPERTIESONLY`: no handler
//! opens it, so its content is never read, which would download it. That goes by the listing's
//! attributes and by the file's attributes now, which reading never downloads.
//!
//! Reads run on a [`ShellPool`] of their own, started with the first preview, each with a
//! [`TIMEOUT`]: a handler that hangs on one file never freezes Jerry, and never holds up icons
//! or thumbnails. The preview reads one file at a time, so the pool's newest-first queue serves
//! the file the user is on.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use jerry_core::{ErrorCode, JerryError};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_Author, PKEY_Document_PageCount, PKEY_Image_HorizontalSize, PKEY_Image_VerticalSize,
    PKEY_ItemTypeText, PKEY_Keywords, PKEY_Title, PKEY_Video_FrameHeight, PKEY_Video_FrameWidth,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PropVariantClear, PropVariantGetElementCount, PropVariantGetStringElem,
    PropVariantToStringAlloc, PropVariantToUInt32,
};
use windows::Win32::System::Variant::VT_EMPTY;
use windows::Win32::UI::Shell::PropertiesSystem::{
    GETPROPERTYSTOREFLAGS, GPS_BESTEFFORT, GPS_FASTPROPERTIESONLY, IPropertyStore,
    SHGetPropertyStoreFromParsingName,
};
use windows::core::{PCWSTR, PWSTR};

use crate::icons::keys::CLOUD_ONLY;
use crate::icons::shell::{is_cloud_only, shell_path};
use crate::shell_pool::ShellPool;

/// How long one file's properties may take. A property handler reads a little of the file (a
/// PDF's trailer, a photo's EXIF); a slow share or a hung handler gets this long.
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// Longest text kept from a property, in UTF-16 units, and most authors or tags: a file's own
/// metadata can be anything.
const MAX_TEXT: usize = 512;
const MAX_ITEMS: usize = 32;

/// What the preview shows of a file's Shell properties; each is missing where Windows has none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileProperties {
    /// Windows' name for the file's type, as Explorer's Type column says it ("PDF Document").
    pub type_text: Option<String>,
    /// An image's or a video's width and height in pixels.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// A document's page count.
    pub pages: Option<u32>,
    /// A document's title.
    pub title: Option<String>,
    /// A document's authors.
    pub authors: Vec<String>,
    /// The file's Windows Tags (`System.Keywords`).
    pub tags: Vec<String>,
}

/// Reads Shell properties on a pool of their own.
pub struct Properties {
    pool: OnceLock<ShellPool>,
    timeout: Duration,
}

impl Properties {
    /// Nothing starts until the first file is read.
    pub fn new() -> Self {
        Self {
            pool: OnceLock::new(),
            timeout: TIMEOUT,
        }
    }

    /// Reads the properties of the file at `path` (exact, as core has it), whose listing gave it
    /// `attributes`, on the pool, and calls `done` there with them: `NotFound` for a path too long
    /// for the Shell, `ERROR_TIMEOUT` (as `Os`) for a hung handler, the Shell's error for a file
    /// that is gone.
    pub fn read(
        &self,
        path: PathBuf,
        attributes: u32,
        done: impl FnOnce(Result<FileProperties, JerryError>) + Send + 'static,
    ) {
        self.pool.get_or_init(ShellPool::new).submit(
            "properties",
            self.timeout,
            move || read(&path, attributes),
            done,
        );
    }
}

impl Default for Properties {
    fn default() -> Self {
        Self::new()
    }
}

/// Runs on a Shell pool worker.
fn read(path: &Path, attributes: u32) -> Result<FileProperties, JerryError> {
    let shell = shell_path(path).ok_or_else(|| JerryError::new(ErrorCode::NotFound))?;
    let cloud_only = attributes & CLOUD_ONLY != 0 || is_cloud_only(path);
    let store = store(&shell, cloud_only)?;
    let size = |image: &PROPERTYKEY, video: &PROPERTYKEY| {
        number(&store, image)
            .or_else(|| number(&store, video))
            .filter(|&pixels| pixels > 0)
    };
    Ok(FileProperties {
        type_text: text(&store, &PKEY_ItemTypeText),
        width: size(&PKEY_Image_HorizontalSize, &PKEY_Video_FrameWidth),
        height: size(&PKEY_Image_VerticalSize, &PKEY_Video_FrameHeight),
        pages: number(&store, &PKEY_Document_PageCount).filter(|&pages| pages > 0),
        title: text(&store, &PKEY_Title),
        authors: texts(&store, &PKEY_Author),
        tags: texts(&store, &PKEY_Keywords),
    })
}

/// The property store of the file at `shell` (NUL-terminated). A cloud-only file's comes from
/// what Windows has without opening it.
fn store(shell: &[u16], cloud_only: bool) -> Result<IPropertyStore, JerryError> {
    let flags: GETPROPERTYSTOREFLAGS = if cloud_only {
        GPS_FASTPROPERTIESONLY
    } else {
        GPS_BESTEFFORT
    };
    // SAFETY: a NUL-terminated path that outlives the call; COM is initialized on this thread (a
    // Shell pool worker).
    Ok(unsafe { SHGetPropertyStoreFromParsingName(PCWSTR(shell.as_ptr()), None, flags) }?)
}

/// A property's value; `None` if the store has none or can't read it.
fn value(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<Value> {
    // SAFETY: a valid key; the value that comes back is ours and cleared on drop.
    let value = Value(unsafe { store.GetValue(key) }.ok()?);
    (!value.is_empty()).then_some(value)
}

fn number(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
    let value = value(store, key)?;
    // SAFETY: a valid PROPVARIANT; numbers of other types are converted, others fail.
    unsafe { PropVariantToUInt32(&value.0) }.ok()
}

fn text(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    let value = value(store, key)?;
    // SAFETY: a valid PROPVARIANT; the string that comes back is ours and freed on drop.
    let text = TaskString(unsafe { PropVariantToStringAlloc(&value.0) }.ok()?);
    text.trimmed()
}

/// A list of strings (authors, tags); one string counts as a list of one.
fn texts(store: &IPropertyStore, key: &PROPERTYKEY) -> Vec<String> {
    let Some(value) = value(store, key) else {
        return Vec::new();
    };
    // SAFETY: a valid PROPVARIANT.
    let count = unsafe { PropVariantGetElementCount(&value.0) };
    (0..count)
        .filter_map(|index| {
            // SAFETY: an element index below the count; the string that comes back is ours.
            let item = TaskString(unsafe { PropVariantGetStringElem(&value.0, index) }.ok()?);
            item.trimmed()
        })
        .take(MAX_ITEMS)
        .collect()
}

/// A property value, cleared on drop.
struct Value(PROPVARIANT);

impl Value {
    fn is_empty(&self) -> bool {
        // SAFETY: every PROPVARIANT starts with its type tag.
        unsafe { self.0.Anonymous.Anonymous.vt == VT_EMPTY }
    }
}

impl Drop for Value {
    fn drop(&mut self) {
        // SAFETY: a value the property store gave this module, cleared once.
        let _ = unsafe { PropVariantClear(&mut self.0) };
    }
}

/// A string the Shell allocated with `CoTaskMemAlloc`, freed on drop.
struct TaskString(PWSTR);

impl TaskString {
    /// The text without surrounding white space (and NULs, which some files' metadata ends
    /// with), at most `MAX_TEXT` units; `None` if nothing is left.
    fn trimmed(&self) -> Option<String> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: a NUL-terminated string the Shell gave this module.
        let units = unsafe { self.0.as_wide() };
        let text = String::from_utf16_lossy(&units[..units.len().min(MAX_TEXT)]);
        let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        (!text.is_empty()).then(|| text.to_owned())
    }
}

impl Drop for TaskString {
    fn drop(&mut self) {
        // SAFETY: memory the Shell allocated for this module with CoTaskMemAlloc, freed once
        // (freeing null is a no-op).
        unsafe { CoTaskMemFree(Some(self.0.0.cast_const().cast())) };
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    const FILE: u32 = 0x20;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;

    fn read(properties: &Properties, path: &Path, attributes: u32) -> FileProperties {
        let (sender, result) = mpsc::channel();
        properties.read(path.to_path_buf(), attributes, move |read| {
            let _ = sender.send(read);
        });
        result
            .recv_timeout(Duration::from_secs(60))
            .expect("answered")
            .expect("properties")
    }

    /// A 24-bit BMP of `width` × `height` gray pixels: Windows' image handler reads its size.
    fn write_bmp(path: &Path, width: u32, height: u32) {
        let row = (width * 3).div_ceil(4) * 4;
        let pixels = row * height;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"BM");
        bytes.extend_from_slice(&(54 + pixels).to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&54_u32.to_le_bytes());
        bytes.extend_from_slice(&40_u32.to_le_bytes());
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&24_u16.to_le_bytes());
        bytes.extend_from_slice(&[0; 24]);
        bytes.resize(bytes.len() + pixels as usize, 0x80);
        std::fs::write(path, bytes).expect("written");
    }

    #[test]
    fn an_image_has_its_type_and_size_in_pixels() {
        let dir = tempfile::tempdir().expect("temp folder");
        let image = dir.path().join("ნახატი.bmp");
        write_bmp(&image, 3, 2);
        let read = read(&Properties::new(), &image, FILE);
        assert!(read.type_text.is_some(), "{read:?}");
        assert_eq!((read.width, read.height), (Some(3), Some(2)));
        assert_eq!(read.pages, None);
    }

    #[test]
    fn a_file_without_a_handler_still_has_its_type() {
        let dir = tempfile::tempdir().expect("temp folder");
        let file = dir.path().join("ჩანაწერი.jerrytest");
        std::fs::write(&file, b"no handler reads this").expect("written");
        let read = read(&Properties::new(), &file, FILE);
        assert!(read.type_text.is_some(), "{read:?}");
        assert_eq!(
            FileProperties {
                type_text: None,
                ..read
            },
            FileProperties::default()
        );
    }

    #[test]
    fn a_cloud_only_file_is_read_without_its_handler() {
        let dir = tempfile::tempdir().expect("temp folder");
        let image = dir.path().join("photo.bmp");
        write_bmp(&image, 3, 2);
        // Listed as online-only: only what Windows has without opening the file. The size in
        // pixels is the image handler's, which reads the file: there is none.
        let read = read(&Properties::new(), &image, FILE | RECALL_ON_DATA_ACCESS);
        assert_eq!((read.width, read.height), (None, None), "{read:?}");
        assert!(read.type_text.is_some(), "{read:?}");
    }

    #[test]
    fn a_path_too_long_for_the_shell_has_none() {
        let dir = tempfile::tempdir().expect("temp folder");
        let long = PathBuf::from(format!(
            r"\\?\{}\{}\photo.jpg",
            dir.path().display(),
            "ა".repeat(300)
        ));
        let (sender, result) = mpsc::channel();
        let properties = Properties::new();
        properties.read(long, FILE, move |read| {
            let _ = sender.send(read.map_err(|error| error.code));
        });
        assert_eq!(
            result
                .recv_timeout(Duration::from_secs(60))
                .expect("answered"),
            Err(ErrorCode::NotFound)
        );
    }
}
