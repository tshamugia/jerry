//! An item's identity on real temp files: it stays with the item through a rename, a new item in
//! its place has another, a junction has its own unless followed, and it answers for Georgian
//! names, paths past 260 characters and files another program holds open.

#![allow(
    clippy::expect_used,
    reason = "test helpers: a failed setup fails the test"
)]

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use jerry_core::ErrorCode;
use jerry_core::file_id::file_id;
use jerry_core::path::long_path;
use tempfile::TempDir;

fn temp() -> TempDir {
    tempfile::Builder::new()
        .prefix("jerry-file-id-")
        .tempdir()
        .expect("temp folder")
}

fn file(dir: &Path, name: &str) -> PathBuf {
    let path = long_path(&dir.join(name)).expect("long path");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    File::create(&path).expect("write");
    path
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

#[test]
fn an_item_keeps_its_id_through_a_rename_and_a_new_one_in_its_place_has_another() {
    let dir = temp();
    let path = file(dir.path(), "ნახაზი.dwg");
    let first = file_id(&path, false).expect("id");

    let renamed = long_path(&dir.path().join("ნახაზი (ძველი).dwg")).expect("long path");
    std::fs::rename(&path, &renamed).expect("rename");
    assert_eq!(file_id(&renamed, false).expect("id"), first);

    // Another file took the name: the same path, not the same item.
    File::create(&path).expect("write");
    let other = file_id(&path, false).expect("id");
    assert_eq!(other.volume, first.volume);
    assert_ne!(other, first);
}

#[test]
fn a_junction_has_its_own_id_unless_followed() {
    let dir = temp();
    let target = long_path(&dir.path().join("პროექტები")).expect("long path");
    std::fs::create_dir(&target).expect("mkdir");
    let link = long_path(&dir.path().join("ბმული")).expect("long path");
    junction(&link, &target);

    let folder = file_id(&target, false).expect("id");
    assert_eq!(file_id(&target, true).expect("id"), folder);
    assert_eq!(file_id(&link, true).expect("id"), folder);
    assert_ne!(file_id(&link, false).expect("id"), folder);
}

#[test]
fn paths_past_260_characters_have_an_id() {
    let dir = temp();
    let deep: String = (0..12)
        .map(|i| format!("ფოლდერი ნომერი {i:02} - საკმაოდ გრძელი\\"))
        .collect();
    let path = file(dir.path(), &format!("{deep}ბოლო ნახაზი.dwg"));
    assert!(jerry_core::error::display_path(&path).chars().count() > 300);

    let id = file_id(&path, false).expect("id");
    assert_ne!(
        id,
        file_id(path.parent().expect("parent"), false).expect("id")
    );
}

#[test]
fn a_file_another_program_holds_open_still_answers() {
    let dir = temp();
    let path = file(dir.path(), "ღიაა.xlsx");
    // Shares nothing, as Excel holds a workbook.
    let held = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&path)
        .expect("hold");

    assert!(file_id(&path, false).is_ok());
    drop(held);
}

#[test]
fn an_item_that_is_gone_is_not_found() {
    let dir = temp();
    let gone = long_path(&dir.path().join("აღარ არის.txt")).expect("long path");
    assert_eq!(
        file_id(&gone, false).map_err(|error| error.code),
        Err(ErrorCode::NotFound)
    );
}
