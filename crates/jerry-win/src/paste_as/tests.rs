//! Paste as on a real clipboard, but never the user's: each window station has a clipboard, and
//! these tests move to another one ([`own_clipboard`]). So Windows' own conversions between the
//! formats are tested too. nextest gives each test a process of its own, so nothing else notices.

use std::ffi::OsStr;

use windows::Win32::Foundation::{GENERIC_ALL, HANDLE, WAIT_TIMEOUT};
use windows::Win32::Graphics::Gdi::{BI_RGB, CreateBitmap};
use windows::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
use windows::Win32::System::Ole::{CF_BITMAP, CF_DIB};
use windows::Win32::System::StationsAndDesktops::{
    CreateDesktopW, CreateWindowStationW, DESKTOP_CONTROL_FLAGS, GetProcessWindowStation,
    GetUserObjectInformationW, SetProcessWindowStation, SetThreadDesktop, UOI_NAME,
};
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::core::{PCWSTR, w};

use super::*;
use crate::clipboard::{Kind, kind, set_text};
use crate::data_object::global_copy;
use crate::thumbnails::tests::decode;

/// A 2 × 2 image, BGRA from the top left: a clear red, then green, blue and white.
const PIXELS: [u8; 16] = [
    0, 0, 255, 128, 0, 255, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255,
];

/// Puts this process on the window station Windows has for programs without a screen, away from the
/// user's (`WinSta0`), and empties the clipboard there. That station is shared by the whole logon,
/// so the tests that use it, in other checkouts too, take turns until their processes end.
fn own_clipboard() {
    // SAFETY: plain calls, before this thread has any window; the mutex, the station and the
    // desktop last as long as the test's process.
    unsafe {
        let turn = CreateMutexW(None, false, w!("jerry-test-clipboard")).expect("a mutex");
        assert_ne!(WaitForSingleObject(turn, 60_000), WAIT_TIMEOUT, "its turn");
        let station =
            CreateWindowStationW(PCWSTR::null(), 0, GENERIC_ALL.0, None).expect("a station");
        SetProcessWindowStation(station).expect("on the station");
        let desktop = CreateDesktopW(
            w!("jerry-test"),
            PCWSTR::null(),
            None,
            DESKTOP_CONTROL_FLAGS(0),
            GENERIC_ALL.0,
            None,
        )
        .expect("a desktop");
        SetThreadDesktop(desktop).expect("on the desktop");
    }
    // Before anything is written: never the user's clipboard.
    assert!(!station_name().eq_ignore_ascii_case("WinSta0"));
    crate::main_thread::init().expect("Jerry's window");
    put(&[]);
    assert_eq!(kind(), None);
}

/// The name of the window station this process is on.
fn station_name() -> String {
    let mut name = [0_u16; 128];
    // SAFETY: the process's own station, and a writable buffer of the size given.
    unsafe {
        let station = GetProcessWindowStation().expect("a station");
        GetUserObjectInformationW(
            HANDLE(station.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            size_of_val(&name) as u32,
            None,
        )
        .expect("its name");
    }
    String::from_utf16_lossy(&name)
        .trim_end_matches('\0')
        .to_owned()
}

/// Puts `formats` on the clipboard, in place of what it held.
fn put(formats: &[(u16, &[u8])]) {
    let _open = Open::new().expect("open");
    // SAFETY: the clipboard is open, and takes over each block.
    unsafe { EmptyClipboard() }.expect("empty");
    for (format, data) in formats {
        let memory = global_copy(data).expect("memory");
        // SAFETY: as above.
        unsafe { SetClipboardData(u32::from(*format), Some(HANDLE(memory.0))) }.expect("set");
    }
}

/// A 2 × 2 bitmap: a header of `header` bytes, `masks` (inside it, or behind an old one) and
/// `rows`, from the bottom up.
fn dib(header: u32, bits: u16, masks: &[u32], rows: &[u8]) -> Vec<u8> {
    let compression = if masks.is_empty() {
        BI_RGB
    } else {
        BI_BITFIELDS
    };
    let mut dib = Vec::new();
    for field in [header, 2, 2, 1 | u32::from(bits) << 16, compression.0] {
        dib.extend(field.to_le_bytes());
    }
    dib.extend([0; 20]);
    for mask in masks {
        dib.extend(mask.to_le_bytes());
    }
    dib.resize(dib.len().max(header as usize), 0);
    dib.extend(rows);
    dib
}

/// [`PIXELS`]' rows as a 32-bit bitmap has them, with `alpha` in each pixel if given.
fn rows(alpha: Option<u8>) -> Vec<u8> {
    let mut rows = [&PIXELS[8..], &PIXELS[..8]].concat();
    if let Some(alpha) = alpha {
        rows.as_chunks_mut::<4>()
            .0
            .iter_mut()
            .for_each(|pixel| pixel[3] = alpha);
    }
    rows
}

/// What Paste as makes of the image on the clipboard: its PNG's pixels.
fn pasted() -> Vec<u8> {
    let Some(Content::Image(image)) = read().expect("read") else {
        panic!("no image");
    };
    let png = std::thread::spawn(|| image.into_png())
        .join()
        .expect("no panic")
        .expect("a PNG");
    assert_eq!(whole_png(png.clone()).as_ref(), Some(&png));
    let (width, height, pixels) = decode(&png);
    assert_eq!((width, height), (2, 2));
    pixels
}

fn opaque() -> Vec<u8> {
    let mut pixels = PIXELS.to_vec();
    pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|pixel| pixel[3] = 255);
    pixels
}

#[test]
fn every_bitmap_becomes_the_same_picture() {
    const RGB: [u32; 3] = [0xFF_0000, 0xFF00, 0xFF];
    own_clipboard();
    let (dib_only, v5) = (CF_DIB.0, CF_DIBV5.0);
    // With alpha, as Windows' own screenshots have it.
    let alpha = [RGB.as_slice(), &[0xFF00_0000]].concat();
    put(&[(v5, &dib(124, 32, &alpha, &rows(None)))]);
    assert_eq!(kind(), Some(Kind::Image));
    assert_eq!(pasted(), PIXELS);

    // The fourth byte unused: not transparent, but opaque.
    put(&[(v5, &dib(124, 32, &alpha, &rows(Some(0))))]);
    assert_eq!(pasted(), opaque());

    // Windows makes the CF_DIBV5 from an older format, and keeps the masks behind the header.
    put(&[(dib_only, &dib(40, 32, &RGB, &rows(Some(0))))]);
    assert_eq!(kind(), Some(Kind::Image));
    assert_eq!(pasted(), opaque());
    put(&[(dib_only, &dib(40, 32, &[], &rows(Some(0))))]);
    assert_eq!(pasted(), opaque());
    // 24 bits: each row fills up to four bytes.
    let rgb: Vec<u8> = rows(None)
        .as_chunks::<4>()
        .0
        .chunks(2)
        .flat_map(|row| [&row[0][..3], &row[1][..3], &[0, 0]].concat())
        .collect();
    put(&[(dib_only, &dib(40, 24, &[], &rgb))]);
    assert_eq!(pasted(), opaque());

    let opaque_pixels = opaque();
    // SAFETY: a bitmap over 2 × 2 pixels of 32 bits, which the clipboard takes over.
    let bitmap = unsafe { CreateBitmap(2, 2, 1, 32, Some(opaque_pixels.as_ptr().cast())) };
    {
        let _open = Open::new().expect("open");
        // SAFETY: the clipboard is open.
        unsafe { EmptyClipboard() }.expect("empty");
        // SAFETY: as above.
        unsafe { SetClipboardData(u32::from(CF_BITMAP.0), Some(HANDLE(bitmap.0))) }.expect("set");
    }
    assert_eq!(kind(), Some(Kind::Image));
    assert_eq!(pasted(), opaque_pixels);
}

#[test]
fn a_programs_own_png_is_kept_byte_for_byte() {
    own_clipboard();
    let png = png_in_its_own_thread(&dib(40, 32, &[], &rows(None)));
    let format = registered_format(PNG).expect("registered");
    // Global memory can be longer than the PNG; the bitmap next to it isn't asked.
    put(&[
        (CF_DIB.0, &dib(40, 32, &[], &rows(Some(0)))),
        (format, &[png.as_slice(), &[0; 9]].concat()),
    ]);
    assert_eq!(read(), Ok(Some(Content::Image(Image::Png(png.clone())))));

    // Half a PNG is no PNG: the bitmap it is, or nothing.
    put(&[
        (format, &png[..png.len() - 8]),
        (CF_DIB.0, &dib(40, 32, &[], &rows(Some(0)))),
    ]);
    assert_eq!(pasted(), opaque());
    put(&[(format, b"not a PNG")]);
    assert_eq!(kind(), Some(Kind::Image));
    assert_eq!(read(), Ok(None));
}

#[test]
fn text_goes_before_the_picture_of_it_unless_it_is_blank() {
    own_clipboard();
    assert_eq!(read(), Ok(None));
    let text = "ხარჯთაღრიცხვა\t№ 1\r\n😀";
    set_text(OsStr::new(text)).expect("set");
    assert_eq!(kind(), Some(Kind::Text));
    assert_eq!(read(), Ok(Some(Content::Text(text.to_owned()))));

    let utf16 = |text: &str| -> Vec<u8> {
        let units = text.encode_utf16().chain([0]);
        units.flat_map(u16::to_le_bytes).collect()
    };
    let bitmap = dib(40, 32, &[], &rows(None));
    // Excel's cells: their text, and how they look.
    put(&[
        (CF_DIB.0, &bitmap),
        (CF_UNICODETEXT.0, &utf16("12\t13\r\n")),
    ]);
    assert_eq!(kind(), Some(Kind::Text));
    assert_eq!(read(), Ok(Some(Content::Text("12\t13\r\n".to_owned()))));

    put(&[(CF_DIB.0, &bitmap), (CF_UNICODETEXT.0, &utf16(" \r\n"))]);
    assert_eq!(pasted(), opaque());
    put(&[(CF_UNICODETEXT.0, &utf16(""))]);
    assert_eq!(read(), Ok(None));
}

#[test]
fn a_broken_bitmap_is_an_error_not_a_panic() {
    let whole = dib(124, 32, &[1, 2, 3], &rows(None));
    for broken in [&[][..], &whole[..30], &whole[..124], &[0xFF; 60]] {
        assert!(Image::Dib(broken.to_vec()).into_png().is_err());
    }
}

/// [`png_of`] on a thread where COM can be entered: the test's own is an STA already.
fn png_in_its_own_thread(dib: &[u8]) -> Vec<u8> {
    let image = Image::Dib(dib.to_vec());
    std::thread::spawn(|| image.into_png())
        .join()
        .expect("no panic")
        .expect("a PNG")
}
