//! New files (PRD «შექმნა», #55): empty ones, the documents Word and Excel open, and files with
//! content (Paste as), on temp folders. New folders are in `rename.rs`.

#![allow(
    clippy::expect_used,
    reason = "test helpers: a failed setup fails the test"
)]

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use jerry_core::ErrorCode;
use jerry_core::create::{create_file, create_file_with};
use jerry_core::path::long_path;

/// `FILE_ATTRIBUTE_HIDDEN`.
const HIDDEN: u32 = 0x2;

const DOCX: &[u8] = include_bytes!("../templates/empty.docx");
const XLSX: &[u8] = include_bytes!("../templates/empty.xlsx");

fn temp() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp folder");
    let folder = long_path(dir.path()).expect("long path");
    (dir, folder)
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("read folder")
        .map(|entry| {
            let name = entry.expect("entry").file_name();
            name.into_string().expect("valid Unicode")
        })
        .collect();
    names.sort();
    names
}

fn read(folder: &Path, name: &str) -> Vec<u8> {
    std::fs::read(folder.join(name)).expect("read file")
}

#[test]
fn a_new_file_is_empty_or_a_document_its_program_opens() {
    let (_dir, folder) = temp();
    for name in [
        "შენიშვნა.txt",
        "readme.md",
        "ნახაზი.dwg",
        ".gitignore",
        "Makefile",
    ] {
        assert_eq!(create_file(&folder, name).as_deref(), Ok(name));
        assert!(read(&folder, name).is_empty(), "{name}");
    }
    // Word and Excel refuse an empty file: these start from a template, whatever the case.
    for (name, template) in [
        ("წერილი.docx", DOCX),
        ("REPORT.DOCX", DOCX),
        ("ხარჯთაღრიცხვა.xlsx", XLSX),
    ] {
        assert_eq!(create_file(&folder, name).as_deref(), Ok(name));
        assert_eq!(read(&folder, name), template, "{name}");
        let attributes = std::fs::metadata(folder.join(name))
            .expect("metadata")
            .file_attributes();
        assert_eq!(attributes & HIDDEN, 0, "{name} is hidden");
    }
    assert_eq!(names(&folder).len(), 8, "no temporary file stays");
}

#[test]
fn a_taken_name_gets_a_number_and_nothing_is_replaced() {
    let (_dir, folder) = temp();
    std::fs::write(folder.join("ანგარიში.docx"), b"mine").expect("write");
    // A folder with the next name counts as taken, and so does a name in another case.
    std::fs::create_dir(folder.join("ანგარიში (2).docx")).expect("mkdir");
    std::fs::write(folder.join("notes.TXT"), b"mine").expect("write");

    assert_eq!(
        create_file(&folder, "ანგარიში.docx").as_deref(),
        Ok("ანგარიში (3).docx")
    );
    assert_eq!(
        create_file(&folder, "Notes.txt").as_deref(),
        Ok("Notes (2).txt")
    );
    // A name with a number counts on.
    assert_eq!(
        create_file(&folder, "Notes (2).txt").as_deref(),
        Ok("Notes (3).txt")
    );

    assert_eq!(read(&folder, "ანგარიში.docx"), b"mine");
    assert_eq!(read(&folder, "notes.TXT"), b"mine");
    assert_eq!(read(&folder, "ანგარიში (3).docx"), DOCX);
    assert_eq!(
        names(&folder),
        [
            "Notes (2).txt",
            "Notes (3).txt",
            "notes.TXT",
            "ანგარიში (2).docx",
            "ანგარიში (3).docx",
            "ანგარიში.docx"
        ]
    );
}

#[test]
fn content_goes_in_whole_and_another_temporary_file_stays_untouched() {
    let (_dir, folder) = temp();
    // A name like the temporary one, which isn't Jerry's to write over (data safety rule 7).
    std::fs::write(folder.join("სურათი.png.jerrypart"), b"mine").expect("write");
    let content: Vec<u8> = (0..3_000_000_u32).map(|byte| byte as u8).collect();

    assert_eq!(
        create_file_with(&folder, "სურათი.png", &content).as_deref(),
        Ok("სურათი.png")
    );
    assert_eq!(read(&folder, "სურათი.png"), content);
    assert_eq!(read(&folder, "სურათი.png.jerrypart"), b"mine");
    assert_eq!(names(&folder), ["სურათი.png", "სურათი.png.jerrypart"]);
}

#[test]
fn new_files_past_260_characters_and_with_the_longest_name() {
    let (_dir, mut deep) = temp();
    for _ in 0..6 {
        deep.push("ქვესაქაღალდე-ძალიან-გრძელი-სახელით-0123456789");
    }
    std::fs::create_dir_all(&deep).expect("mkdir deep");
    assert!(deep.as_os_str().len() > 260);
    assert_eq!(
        create_file(&deep, "ახალი ფაილი.xlsx").as_deref(),
        Ok("ახალი ფაილი.xlsx")
    );
    assert_eq!(read(&deep, "ახალი ფაილი.xlsx"), XLSX);

    // 255 characters: the temporary name and the number make room in it.
    let longest = format!("{}.docx", "ა".repeat(250));
    assert_eq!(
        create_file(&deep, &longest).as_deref(),
        Ok(longest.as_str())
    );
    assert_eq!(
        create_file(&deep, &longest),
        Ok(format!("{} (2).docx", "ა".repeat(246)))
    );
    assert_eq!(names(&deep).len(), 3);
}

#[test]
fn a_new_file_needs_a_valid_name_and_a_folder_that_is_there() {
    let (_dir, folder) = temp();
    for name in ["", "a|b.txt", "NUL.docx", "name.", r"..\up.txt"] {
        let error = create_file(&folder, name).expect_err("invalid");
        assert_eq!(error.code, ErrorCode::InvalidName, "{name}");
        assert_eq!(error.path, None, "{name}");
    }
    let gone = folder.join("gone");
    for name in ["a.txt", "a.docx"] {
        let error = create_file(&gone, name).expect_err("no folder");
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.path.as_ref(), Some(&gone));
    }
    assert!(names(&folder).is_empty());
}
