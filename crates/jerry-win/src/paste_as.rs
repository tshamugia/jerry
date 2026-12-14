//! Paste as (PRD «Clipboard», #55): text or an image on the clipboard, as the file it becomes.
//! [`read`] copies it out on the main thread, where the clipboard is; [`Image::into_png`] then
//! makes the PNG on a background thread, as a large bitmap takes a while.

use jerry_core::JerryError;
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Graphics::Gdi::BI_BITFIELDS;
use windows::Win32::Graphics::Imaging::{
    GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::DataExchange::GetClipboardData;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIBV5, CF_UNICODETEXT};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::Interface;

use crate::clipboard::{Open, PNG};
use crate::data_object::registered_format;
use crate::wic;

/// What the clipboard holds that isn't files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Image(Image),
}

/// An image as the clipboard holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Image {
    /// The program's own PNG.
    Png(Vec<u8>),
    /// A bitmap (`CF_DIBV5`): its header, then its pixels. Windows makes one from whatever bitmap
    /// the program put there.
    Dib(Vec<u8>),
}

/// The text or image on the clipboard, whoever put it there; `None` without either. With both it
/// is the text, unless that is blank (see [`clipboard::kind`](crate::clipboard::kind)). Main thread
/// only.
pub fn read() -> Result<Option<Content>, JerryError> {
    let _open = Open::new()?;
    let text = bytes(CF_UNICODETEXT.0).map(|bytes| text_of(&bytes));
    if text.as_ref().is_none_or(|text| text.trim().is_empty())
        && let Some(image) = read_image()
    {
        return Ok(Some(Content::Image(image)));
    }
    Ok(text.filter(|text| !text.is_empty()).map(Content::Text))
}

/// The image on the open clipboard: the PNG, which keeps its transparency, or the bitmap.
fn read_image() -> Option<Image> {
    registered_format(PNG)
        .and_then(bytes)
        .and_then(whole_png)
        .map(Image::Png)
        .or_else(|| bytes(CF_DIBV5.0).map(Image::Dib))
}

/// A copy of what the open clipboard holds as `format`.
fn bytes(format: u16) -> Option<Vec<u8>> {
    // SAFETY: the caller has the clipboard open. The memory stays the clipboard's: it is only read
    // here, before the clipboard closes.
    let memory = HGLOBAL(unsafe { GetClipboardData(u32::from(format)) }.ok()?.0);
    // SAFETY: a valid global block, locked while it is read; null means it has no memory.
    let start = unsafe { GlobalLock(memory) }.cast::<u8>().cast_const();
    if start.is_null() {
        return None;
    }
    // SAFETY: the same block.
    let length = unsafe { GlobalSize(memory) };
    // SAFETY: a locked block of `length` bytes.
    let copy = unsafe { std::slice::from_raw_parts(start, length) }.to_vec();
    // SAFETY: balanced with the lock above. It "fails" with no error once the count is 0.
    let _ = unsafe { GlobalUnlock(memory) };
    Some(copy)
}

/// `CF_UNICODETEXT`'s bytes as text, up to its NUL.
fn text_of(bytes: &[u8]) -> String {
    let (units, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = units
        .iter()
        .map(|unit| u16::from_le_bytes(*unit))
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// `bytes` cut after the PNG in them (global memory can be longer than what was put in it), or
/// `None` if they aren't a whole PNG.
fn whole_png(mut bytes: Vec<u8>) -> Option<Vec<u8>> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !bytes.starts_with(SIGNATURE) {
        return None;
    }
    let mut at = SIGNATURE.len();
    loop {
        // A chunk: the length of its data, its type, the data, a checksum.
        let length = bytes.get(at..at + 4)?.try_into().map(u32::from_be_bytes);
        let last = bytes.get(at + 4..at + 8)? == b"IEND";
        at = at.checked_add(length.ok()? as usize)?.checked_add(12)?;
        if last {
            return (at <= bytes.len()).then(|| {
                bytes.truncate(at);
                bytes
            });
        }
    }
}

impl Image {
    /// The image as a PNG file. Blocking work: run it on a background thread.
    pub fn into_png(self) -> Result<Vec<u8>, JerryError> {
        match self {
            Self::Png(bytes) => Ok(bytes),
            Self::Dib(dib) => {
                let _com = Com::enter()?;
                png_of(&dib)
            }
        }
    }
}

/// The bitmap `dib` as a PNG: as the .bmp file it would be, which WIC reads.
fn png_of(dib: &[u8]) -> Result<Vec<u8>, JerryError> {
    /// `BITMAPFILEHEADER`'s size.
    const FILE_HEADER: usize = 14;
    let pixels = pixels_at(dib).filter(|&at| at < dib.len()).ok_or_else(|| {
        tracing::warn!(
            bytes = dib.len(),
            "the clipboard's bitmap has a broken header"
        );
        JerryError::internal()
    })?;
    let size = |bytes: usize| u32::try_from(bytes).map_err(|_| JerryError::internal());
    let mut bmp = Vec::with_capacity(FILE_HEADER + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&size(FILE_HEADER + dib.len())?.to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&size(FILE_HEADER + pixels)?.to_le_bytes());
    bmp.extend_from_slice(dib);

    let factory = wic::factory()?;
    // SAFETY: an in-memory stream with a copy of `bmp`.
    let stream = unsafe { SHCreateMemStream(Some(&bmp)) }.ok_or_else(JerryError::internal)?;
    drop(bmp);
    // SAFETY: the stream above; no preferred vendor.
    let decoder = unsafe {
        factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
    }?;
    // SAFETY: a bitmap has one frame.
    let frame = unsafe { decoder.GetFrame(0) }?;
    // SAFETY: a new converter, over the frame above.
    let converter = unsafe { factory.CreateFormatConverter() }?;
    // SAFETY: as above; no palette is needed for a 32-bit format.
    unsafe {
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }?;
    let (mut width, mut height) = (0, 0);
    // SAFETY: two writable sizes.
    unsafe { converter.GetSize(&mut width, &mut height) }?;
    let stride = width.checked_mul(4).ok_or_else(JerryError::internal)?;
    let length = (stride as usize)
        .checked_mul(height as usize)
        .ok_or_else(JerryError::internal)?;
    let mut pixels = vec![0_u8; length];
    // SAFETY: the whole bitmap into a buffer of `stride` × `height` bytes.
    unsafe { converter.CopyPixels(std::ptr::null(), stride, &mut pixels) }?;
    opaque_if_clear(&mut pixels);
    // SAFETY: `pixels` holds `height` rows of `stride` bytes; WIC copies them.
    let bitmap = unsafe {
        factory.CreateBitmapFromMemory(
            width,
            height,
            &GUID_WICPixelFormat32bppBGRA,
            stride,
            &pixels,
        )
    }?;
    wic::png(&factory, &bitmap.cast()?, width, height)
}

/// Where the pixels start in `dib`: after its header, the color masks an old header has behind it,
/// and the palette.
fn pixels_at(dib: &[u8]) -> Option<usize> {
    /// `BITMAPINFOHEADER`'s size: later headers have the masks inside.
    const INFO_HEADER: usize = 40;
    /// Red, green and blue, four bytes each.
    const MASKS: usize = 3;
    let dword = |at: usize| {
        let bytes = dib.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes) as usize)
    };
    let header = dword(0)?;
    let (width, height) = (dword(4)?, (dword(8)? as i32).unsigned_abs() as usize);
    let bits = dword(12)? >> 16;
    // The `CF_DIBV5` Windows makes from another program's `CF_DIB` has the masks twice: in the
    // new header, and behind it, where they were.
    let masks_again = || {
        let image = width
            .checked_mul(bits)?
            .div_ceil(32)
            .checked_mul(4 * height)?;
        let has_room = dib.len() >= header.checked_add(MASKS * 4)?.checked_add(image)?;
        let repeated = dib.get(header..header + MASKS * 4)? == dib.get(40..40 + MASKS * 4)?;
        Some(has_room && repeated)
    };
    let masks = if dword(16)? == BI_BITFIELDS.0 as usize
        && (header == INFO_HEADER || masks_again() == Some(true))
    {
        MASKS
    } else {
        0
    };
    let colors = match dword(32)? {
        0 if bits <= 8 => 1 << bits,
        used => used,
    };
    header.checked_add(colors.checked_add(masks)?.checked_mul(4)?)
}

/// Makes BGRA pixels whose alpha is 0 everywhere opaque: the program left the byte unused, as many
/// screenshot tools do. An image can't be all transparent and worth pasting.
fn opaque_if_clear(pixels: &mut [u8]) {
    let (pixels, _) = pixels.as_chunks_mut::<4>();
    if pixels.iter().all(|pixel| pixel[3] == 0) {
        for pixel in pixels {
            pixel[3] = u8::MAX;
        }
    }
}

/// COM on this thread while it is alive, for WIC.
struct Com(());

impl Com {
    fn enter() -> Result<Self, JerryError> {
        // SAFETY: no reserved pointer; `drop` balances it on this thread.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Self(()))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: pairs with the successful CoInitializeEx in `enter`; `Com` is dropped after every
        // COM object made under it.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests;
