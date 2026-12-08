//! Calculate size on real temp folders: Georgian names, paths past 260 characters, hidden items,
//! links that count but aren't entered, folders that can't be read, several items at once,
//! progress, and cancelling mid-walk.

#![allow(
    clippy::expect_used,
    reason = "test helpers: a failed setup fails the test"
)]

use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use jerry_core::ErrorCode;
use jerry_core::path::long_path;
use jerry_core::size::{Size, calculate_size};
use tempfile::TempDir;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesW,
    SetFileAttributesW,
};
use windows::core::PCWSTR;

fn temp() -> TempDir {
    tempfile::Builder::new()
        .prefix("jerry-size-")
        .tempdir()
        .expect("temp folder")
}

/// Makes `relative` under `root`: a folder if it ends in `/`, else a file of `size` bytes, with
/// its folders. Returns its long path.
fn make(root: &Path, relative: &str, size: u64) -> PathBuf {
    let path = long_path(&root.join(relative.trim_end_matches('/'))).expect("long path");
    if relative.ends_with('/') {
        std::fs::create_dir_all(&path).expect("mkdir");
    } else {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        File::create(&path)
            .and_then(|file| file.set_len(size))
            .expect("write");
    }
    path
}

fn add_attributes(path: &Path, bits: u32) {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated and outlives both calls.
    unsafe {
        let attributes = GetFileAttributesW(PCWSTR(wide.as_ptr()));
        SetFileAttributesW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(attributes | bits),
        )
        .expect("set attributes");
    }
}

/// A junction at `link` to `target`. Junctions need no admin rights or developer mode.
fn junction(link: &Path, target: &Path) {
    let plain = |path: &Path| jerry_core::error::display_path(path);
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(plain(link))
        .arg(plain(target))
        .output()
        .expect("mklink runs");
    assert!(made.status.success(), "mklink /J: {made:?}");
}

/// The size of each of `paths`, with nothing cancelled; `None` for an item that failed.
fn sizes(paths: &[PathBuf]) -> Vec<Result<Size, ErrorCode>> {
    calculate_size(paths, &AtomicBool::new(false), |_| {})
        .expect("not cancelled")
        .into_iter()
        .map(|result| result.map_err(|error| error.code))
        .collect()
}

fn size(path: &Path) -> Size {
    let [result] = sizes(&[path.to_owned()])
        .try_into()
        .expect("one result per path");
    result.expect("readable")
}

fn counted(bytes: u64, files: u64, folders: u64) -> Size {
    Size {
        bytes,
        files,
        folders,
        skipped: 0,
    }
}

#[test]
fn a_folder_counts_everything_in_it() {
    let dir = temp();
    let root = make(dir.path(), "პროექტი/", 0);
    make(&root, "ნახაზი.dwg", 1_000);
    make(&root, "ქვე/ანგარიში.pdf", 250);
    make(&root, "ქვე/ღრმა/ცხრილი.xlsx", 4_000_000);
    make(&root, "ცარიელი/", 0);
    assert_eq!(size(&root), counted(4_001_250, 3, 3));

    // An empty folder holds nothing.
    assert_eq!(size(&root.join("ცარიელი")), Size::default());
}

#[test]
fn hidden_and_system_items_count() {
    let dir = temp();
    let root = make(dir.path(), "root/", 0);
    let secret = make(&root, "secret.txt", 7);
    let system = make(&root, "Hidden/system.dat", 3);
    add_attributes(&secret, FILE_ATTRIBUTE_HIDDEN.0);
    add_attributes(&root.join("Hidden"), FILE_ATTRIBUTE_HIDDEN.0);
    add_attributes(&system, FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0);
    assert_eq!(size(&root), counted(10, 2, 1));
}

#[test]
fn a_file_is_its_own_size() {
    let dir = temp();
    let file = make(dir.path(), "მონაცემები.bin", 123_456);
    assert_eq!(size(&file), counted(123_456, 1, 0));
}

#[test]
fn links_inside_count_but_are_not_entered() {
    let dir = temp();
    let root = make(dir.path(), "root/", 0);
    let outside = make(dir.path(), "outside/", 0);
    make(&root, "a/file.txt", 10);
    make(&outside, "far.txt", 1_000);
    // A loop back up to the root, and a way out of it.
    junction(&root.join("a").join("loop"), &root);
    junction(&root.join("out"), &outside);
    // a, a\loop, out; only a\file.txt's bytes.
    assert_eq!(size(&root), counted(10, 1, 3));

    // The user's own pick is entered, even as a link.
    assert_eq!(size(&root.join("out")), counted(1_000, 1, 0));
}

#[test]
fn paths_past_260_characters_are_counted() {
    let dir = temp();
    let deep: String = (0..12)
        .map(|i| format!("ფოლდერი ნომერი {i:02} - საკმაოდ გრძელი/"))
        .collect();
    let file = make(dir.path(), &format!("{deep}ბოლო ნახაზი.dwg"), 77);
    assert!(
        jerry_core::error::display_path(&file).chars().count() > 300,
        "the path is long enough"
    );
    assert_eq!(size(dir.path()), counted(77, 1, 12));
    // And from down there.
    let last = file.parent().expect("parent").to_path_buf();
    assert_eq!(size(&last), counted(77, 1, 0));
}

#[test]
fn several_items_are_counted_each_on_its_own() {
    let dir = temp();
    let first = make(dir.path(), "პირველი/", 0);
    let second = make(dir.path(), "მეორე/", 0);
    make(&first, "a.txt", 1);
    make(&first, "b/c.txt", 2);
    make(&second, "d.txt", 30);
    let file = make(dir.path(), "e.txt", 400);
    let gone = dir.path().join("აღარ არის");

    let results = sizes(&[first, second, file, gone]);
    assert_eq!(
        results,
        [
            Ok(counted(3, 2, 1)),
            Ok(counted(30, 1, 0)),
            Ok(counted(400, 1, 0)),
            Err(ErrorCode::NotFound),
        ]
    );
}

/// Denies everyone listing `dir` until dropped (`icacls`, so no Security API in the tests).
struct Denied<'a>(&'a Path);

impl<'a> Denied<'a> {
    fn new(dir: &'a Path) -> Self {
        let status = Command::new("icacls")
            .arg(jerry_core::error::display_path(dir))
            .args(["/deny", "*S-1-1-0:(RD)"])
            .output()
            .expect("icacls runs");
        assert!(status.status.success(), "icacls /deny: {status:?}");
        Self(dir)
    }
}

impl Drop for Denied<'_> {
    fn drop(&mut self) {
        let _ = Command::new("icacls")
            .arg(jerry_core::error::display_path(self.0))
            .args(["/remove:d", "*S-1-1-0"])
            .output();
    }
}

#[test]
fn a_folder_that_cannot_be_read_is_skipped_inside_and_fails_on_its_own() {
    let dir = temp();
    let root = make(dir.path(), "root/", 0);
    make(&root, "open.txt", 5);
    let locked = make(&root, "დახურული/", 0);
    make(&locked, "secret.txt", 50);

    let _denied = Denied::new(&locked);
    // An elevated process (the CI runner) lists past the deny: nothing to skip then.
    if std::fs::read_dir(&locked).is_ok() {
        eprintln!("skipped: this process lists past a deny ACE");
        return;
    }
    assert_eq!(
        size(&root),
        Size {
            bytes: 5,
            files: 1,
            folders: 1,
            skipped: 1,
        }
    );
    assert_eq!(
        sizes(std::slice::from_ref(&locked)),
        [Err(ErrorCode::AccessDenied)]
    );
}

#[test]
fn progress_comes_while_counting_and_cancelling_stops_it() {
    let dir = temp();
    for folder in 0..60 {
        for file in 0..40 {
            make(dir.path(), &format!("ბლოკი {folder}/ფაილი {file}.txt"), 1);
        }
    }
    let root = vec![long_path(dir.path()).expect("long path")];

    // Cancelled from the first progress on: the walk stops, and no progress follows.
    let cancel = AtomicBool::new(false);
    let mut after = 0;
    let result = calculate_size(&root, &cancel, |sizes| {
        assert_eq!(sizes.len(), 1, "one count per item");
        if cancel.swap(true, Ordering::Relaxed) {
            after += 1;
        }
    });
    // The walk may beat the first progress on a fast disk; then it simply finished.
    if let Err(error) = result {
        assert_eq!(error.code, ErrorCode::Cancelled);
        assert_eq!(after, 0);
    }

    // Cancelled before it starts: nothing comes back.
    let cancelled = AtomicBool::new(true);
    let result = calculate_size(&root, &cancelled, |_| panic!("no progress"));
    assert_eq!(
        result.map_err(|error| error.code),
        Err(ErrorCode::Cancelled)
    );

    // Not cancelled: all of it, and the counts never went down.
    let mut last = Size::default();
    let result = calculate_size(&root, &AtomicBool::new(false), |sizes| {
        let now = sizes[0];
        assert!(now.bytes >= last.bytes && now.files >= last.files);
        last = now;
    })
    .expect("not cancelled");
    assert_eq!(
        result.into_iter().map(|size| size.ok()).collect::<Vec<_>>(),
        [Some(counted(2_400, 2_400, 60))]
    );
}
