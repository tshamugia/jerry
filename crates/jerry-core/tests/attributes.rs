//! Item details and the Read-only and Hidden toggles on real temp files: Georgian names, paths past
//! 260 characters, folders, other attributes kept, items that are gone, and the record Undo (#56)
//! gets of each change.

#![allow(
    clippy::expect_used,
    reason = "test helpers: a failed setup fails the test"
)]

use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use jerry_core::ErrorCode;
use jerry_core::attributes::{AttributeChange, AttributesChanged, details, set_attributes};
use jerry_core::file_id::file_id;
use jerry_core::path::long_path;
use tempfile::TempDir;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_SYSTEM, FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesW,
    SetFileAttributesW,
};
use windows::core::PCWSTR;

const READ_ONLY: u32 = FILE_ATTRIBUTE_READONLY.0;
const HIDDEN: u32 = FILE_ATTRIBUTE_HIDDEN.0;

fn temp() -> TempDir {
    tempfile::Builder::new()
        .prefix("jerry-attributes-")
        .tempdir()
        .expect("temp folder")
}

fn file(dir: &Path, name: &str, size: u64) -> PathBuf {
    let path = long_path(&dir.join(name)).expect("long path");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    File::create(&path)
        .and_then(|file| file.set_len(size))
        .expect("write");
    path
}

fn attributes(path: &Path) -> u32 {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) }
}

fn set_raw(path: &Path, bits: u32) {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(bits)) }
        .expect("set attributes");
}

fn change(read_only: Option<bool>, hidden: Option<bool>) -> AttributeChange {
    AttributeChange { read_only, hidden }
}

/// Clears Read-only so the temp folder can go.
fn writable(path: &Path) {
    set_raw(path, attributes(path) & !READ_ONLY);
}

#[test]
fn details_come_without_opening_the_file() {
    let dir = temp();
    let path = file(dir.path(), "ნახაზი.dwg", 4_321);
    let written = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(written))
        .expect("set modified");

    let found = details(&path).expect("details");
    assert_eq!(found.size, 4_321);
    assert!(!found.is_dir());
    assert_eq!(
        jerry_core::listing::filetime_to_unix_ms(found.modified),
        1_700_000_000_000.0
    );
    assert!(found.created > 0);

    let folder = details(&long_path(dir.path()).expect("long path")).expect("details");
    assert!(folder.is_dir());
    assert_eq!(
        folder.attributes & FILE_ATTRIBUTE_DIRECTORY.0,
        FILE_ATTRIBUTE_DIRECTORY.0
    );

    let gone = long_path(&dir.path().join("აღარ არის")).expect("long path");
    assert_eq!(
        details(&gone).map_err(|error| error.code),
        Err(ErrorCode::NotFound)
    );
}

#[test]
fn read_only_and_hidden_turn_on_and_off() {
    let dir = temp();
    let path = file(dir.path(), "ანგარიში.pdf", 10);
    let before = attributes(&path);
    let item = details(&path).expect("details");

    let changed = set_attributes(&path, change(Some(true), Some(true)))
        .expect("set")
        .expect("something changed");
    assert_eq!(
        changed,
        AttributesChanged {
            path: path.clone(),
            file_id: Some(file_id(&path, false).expect("id")),
            size: 10,
            modified: item.modified,
            before,
            after: before | READ_ONLY | HIDDEN,
        }
    );
    assert_eq!(attributes(&path), before | READ_ONLY | HIDDEN);
    // What Undo (#56) checks stays as recorded: setting attributes doesn't write the file.
    let after = details(&path).expect("details");
    assert_eq!(
        (after.size, after.modified),
        (changed.size, changed.modified)
    );

    // Already so: nothing to change.
    assert_eq!(set_attributes(&path, change(Some(true), None)), Ok(None));

    let back = set_attributes(&path, change(Some(false), Some(false)))
        .expect("set")
        .expect("something changed");
    assert_eq!(back.after, before);
    assert_eq!(attributes(&path), before);
}

#[test]
fn other_attributes_stay() {
    let dir = temp();
    let path = file(dir.path(), "system.dat", 1);
    set_raw(&path, FILE_ATTRIBUTE_ARCHIVE.0 | FILE_ATTRIBUTE_SYSTEM.0);

    set_attributes(&path, change(None, Some(true))).expect("set");
    assert_eq!(
        attributes(&path),
        FILE_ATTRIBUTE_ARCHIVE.0 | FILE_ATTRIBUTE_SYSTEM.0 | HIDDEN
    );

    // Nothing left at all is Normal, which Windows reports as such.
    set_raw(&path, HIDDEN);
    set_attributes(&path, change(None, Some(false))).expect("set");
    assert_eq!(attributes(&path), FILE_ATTRIBUTE_NORMAL.0);
}

#[test]
fn a_folder_gets_hidden_but_keeps_its_read_only_attribute() {
    let dir = temp();
    let folder = long_path(&dir.path().join("საქაღალდე")).expect("long path");
    std::fs::create_dir(&folder).expect("mkdir");
    let inside = file(&folder, "შიგნით.txt", 1);
    let before = attributes(&folder);

    let changed = set_attributes(&folder, change(Some(true), Some(true)))
        .expect("set")
        .expect("hidden changed");
    assert_eq!(changed.after, before | HIDDEN);
    assert_eq!(changed.file_id, Some(file_id(&folder, false).expect("id")));
    assert_eq!(changed.size, 0);
    assert_eq!(
        attributes(&folder) & READ_ONLY,
        0,
        "no read-only on a folder"
    );
    // Only the folder itself: what it holds stays as it was.
    assert_eq!(attributes(&inside) & (READ_ONLY | HIDDEN), 0);

    // Read-only alone changes nothing on a folder.
    assert_eq!(set_attributes(&folder, change(Some(true), None)), Ok(None));
}

#[test]
fn paths_past_260_characters_change() {
    let dir = temp();
    let deep: String = (0..12)
        .map(|i| format!("ფოლდერი ნომერი {i:02} - საკმაოდ გრძელი\\"))
        .collect();
    let path = file(dir.path(), &format!("{deep}ბოლო ნახაზი.dwg"), 3);
    assert!(jerry_core::error::display_path(&path).chars().count() > 300);

    let changed = set_attributes(&path, change(Some(true), None))
        .expect("set")
        .expect("read-only changed");
    assert_eq!(attributes(&path) & READ_ONLY, READ_ONLY);
    assert_eq!(details(&path).expect("details").size, 3);
    assert_eq!(changed.size, 3);
    assert_eq!(changed.file_id, Some(file_id(&path, false).expect("id")));
    writable(&path);
}

#[test]
fn an_item_that_is_gone_is_not_found() {
    let dir = temp();
    let gone = long_path(&dir.path().join("აღარ არის.txt")).expect("long path");
    let result = set_attributes(&gone, change(None, Some(true)));
    assert_eq!(result.map_err(|error| error.code), Err(ErrorCode::NotFound));
}
