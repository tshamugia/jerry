//! Undo and Redo on real temp folders. Two folders of each test stand for two volumes ([`mover`]),
//! because a test machine may have only one, and a third for the Recycle Bin. "Operation + Undo =
//! the original tree" for random operations is at the end.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use tempfile::TempDir;
use windows::Win32::Foundation::ERROR_NOT_SAME_DEVICE;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY};

use super::*;
use crate::attributes::{AttributeChange, set_attributes};
use crate::create::create_folder;
use crate::path::long_path;
use crate::rename::rename;
use crate::transfer::conflict::Bin;
use crate::transfer::{
    Answer, Choice, Control, Event, Kind as Transfer, Options, Status, Summary, retry, run_with,
};
use crate::{ErrorCode, JerryError};

/// The folders that stand for volumes.
const VOLUMES: [&str; 2] = ["C", "დისკი D"];

/// The "volume" `path` is on.
fn volume_of(path: &Path) -> Option<&'static str> {
    path.components().find_map(|part| {
        VOLUMES
            .into_iter()
            .find(|volume| part.as_os_str() == *volume)
    })
}

/// Renames, but not from one "volume" to the other.
fn mover(from: &Path, to: &Path) -> windows::core::Result<()> {
    if volume_of(from) == volume_of(to) {
        move_file(from, to)
    } else {
        Err(ERROR_NOT_SAME_DEVICE.into())
    }
}

/// A Recycle Bin that is a folder of the test's, with one for each "volume".
#[derive(Clone)]
struct TempBin {
    folder: PathBuf,
    last: Arc<AtomicU32>,
}

impl TempBin {
    fn send(&self, path: &Path) -> Result<Option<PathBuf>, JerryError> {
        if path.components().any(|part| part.as_os_str() == "no bin") {
            return Err(JerryError::new(ErrorCode::NoRecycleBin).at(path));
        }
        let in_bin = self
            .folder
            .join(volume_of(path).expect("on a volume"))
            .join(format!("$R{}", self.last.fetch_add(1, Ordering::Relaxed)));
        mover(path, &in_bin).map_err(|error| JerryError::from(error).at(path))?;
        Ok(Some(in_bin))
    }

    fn items(&self) -> Vec<PathBuf> {
        VOLUMES
            .iter()
            .flat_map(|volume| fs::read_dir(self.folder.join(volume)).unwrap())
            .map(|entry| entry.unwrap().path())
            .collect()
    }
}

impl Bin for TempBin {
    fn recycle(&self, path: &Path) -> Result<Option<PathBuf>, JerryError> {
        self.send(path)
    }
}

impl Tools for TempBin {
    fn recycle(&self, paths: &[PathBuf]) -> Vec<Result<Option<PathBuf>, JerryError>> {
        paths.iter().map(|path| self.send(path)).collect()
    }

    fn restore(&self, in_bin: &Path, original: &Path) -> Result<(), JerryError> {
        mover(in_bin, original).map_err(|error| JerryError::from(error).at(original))
    }
}

struct Scene {
    _dir: TempDir,
    root: PathBuf,
    c: PathBuf,
    d: PathBuf,
    bin: TempBin,
}

fn scene() -> Scene {
    let dir = tempfile::Builder::new()
        .prefix("jerry-undo-")
        .tempdir()
        .unwrap();
    let root = long_path(dir.path()).unwrap();
    let (c, d) = (root.join(VOLUMES[0]), root.join(VOLUMES[1]));
    let folder = root.join("bin");
    for folder in [&c, &d] {
        fs::create_dir(folder).unwrap();
    }
    for volume in VOLUMES {
        fs::create_dir_all(folder.join(volume)).unwrap();
    }
    Scene {
        _dir: dir,
        root,
        c,
        d,
        bin: TempBin {
            folder,
            last: Arc::default(),
        },
    }
}

fn write(path: &Path, content: &str) {
    fs::write(path, content).unwrap();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn job(kind: Transfer, sources: &[&Path], destination: &Path) -> Job {
    Job {
        kind,
        sources: sources.iter().map(|source| source.to_path_buf()).collect(),
        destination: destination.to_owned(),
        names: Vec::new(),
    }
}

fn options() -> Options {
    Options::renaming_with(mover)
}

/// Runs `job`, answering its conflicts with `answers` in turn.
fn transfer(scene: &Scene, job: &Job, answers: &[Choice]) -> Summary {
    let control = Control::new();
    let mut answers = answers.iter();
    run_with(job, options(), &control, &scene.bin, &mut |event| {
        if let Event::Conflict(_) = event {
            control.answer(Answer {
                choice: *answers.next().unwrap(),
                all: false,
            });
        }
    })
    .unwrap()
}

/// Takes `steps` back, the queue's part included.
fn revert(scene: &Scene, steps: Steps) -> Reverted {
    revert_with(scene, steps.into_vec(), false)
}

fn revert_with(scene: &Scene, steps: Vec<Step>, for_good: bool) -> Reverted {
    let revert = Revert::begin_with(steps, &scene.bin, for_good, mover);
    let mut moved = Steps::new();
    for job in revert.jobs() {
        let summary = transfer(scene, &job, &[]);
        assert_eq!(summary.status, Status::Done);
        moved.append(summary.steps);
    }
    revert.finish(moved, &scene.bin)
}

/// An item as a tree remembers it: None for a folder, else its content and modified time, and
/// whether it is read-only and hidden.
type Seen = (Option<(Vec<u8>, u64)>, bool, bool);

/// Everything on the two "volumes", by its path from the root.
fn tree(scene: &Scene) -> BTreeMap<String, Seen> {
    let mut found = BTreeMap::new();
    let mut folders = vec![scene.c.clone(), scene.d.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let metadata = fs::symlink_metadata(&path).unwrap();
            let has = |bit: u32| metadata.file_attributes() & bit != 0;
            let content = if metadata.is_dir() {
                folders.push(path.clone());
                None
            } else {
                Some((fs::read(&path).unwrap(), metadata.last_write_time()))
            };
            let name = path.strip_prefix(&scene.root).unwrap();
            found.insert(
                name.to_string_lossy().into_owned(),
                (
                    content,
                    // A folder's own Read-only is Windows' business.
                    !metadata.is_dir() && has(FILE_ATTRIBUTE_READONLY.0),
                    has(FILE_ATTRIBUTE_HIDDEN.0),
                ),
            );
        }
    }
    found
}

/// Undo brings the tree back as it was before, and Redo as it was after.
fn goes_back_and_forth(scene: &Scene, before: &BTreeMap<String, Seen>, steps: Steps) {
    let after = tree(scene);
    assert_ne!(&after, before, "the operation did something");
    let undone = revert(scene, steps);
    assert_eq!(undone.skipped, []);
    assert_eq!(undone.left, []);
    assert_eq!(&tree(scene), before, "undone");
    let redone = revert(scene, undone.done);
    assert_eq!(redone.skipped, []);
    assert_eq!(tree(scene), after, "redone");
    assert_eq!(redone.count, undone.count);
    let again = revert(scene, redone.done);
    assert_eq!(again.skipped, []);
    assert_eq!(&tree(scene), before, "undone again");
}

/// `project` with files at two depths and an empty folder.
fn project(folder: &Path) -> PathBuf {
    let project = folder.join("პროექტი");
    fs::create_dir_all(project.join("ნახაზები")).unwrap();
    fs::create_dir(project.join("ცარიელი")).unwrap();
    write(&project.join("სია.xlsx"), "list");
    write(&project.join("ნახაზები").join("გეგმა.dwg"), "plan");
    project
}

fn lock(path: &Path) -> File {
    OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap()
}

fn reasons(reverted: &Reverted) -> Vec<(String, Reason)> {
    let mut reasons: Vec<(String, Reason)> = reverted
        .skipped
        .iter()
        .map(|skip| {
            let name = skip.path.file_name().unwrap();
            (name.to_string_lossy().into_owned(), skip.reason.clone())
        })
        .collect();
    reasons.sort_by(|a, b| a.0.cmp(&b.0));
    reasons
}

fn said(name: &str, reason: Reason) -> (String, Reason) {
    (name.to_owned(), reason)
}

/// Renames `from` as F2 does: its new path, and what that did.
fn renamed(from: &Path, name: &str) -> (PathBuf, Steps) {
    let was = Print::of(from);
    let to = rename(from, name).unwrap();
    let mut steps = Steps::new();
    steps.moved(from, was, &to);
    (to, steps)
}

#[test]
fn a_rename_goes_back() {
    let scene = scene();
    let old = scene.c.join("ნახაზი.dwg");
    write(&old, "x");
    let before = tree(&scene);
    goes_back_and_forth(&scene, &before, renamed(&old, "ნახაზი v2.dwg").1);
}

#[test]
fn a_change_of_case_goes_back() {
    let scene = scene();
    let old = scene.c.join("readme.txt");
    write(&old, "x");
    let before = tree(&scene);
    goes_back_and_forth(&scene, &before, renamed(&old, "README.txt").1);
}

#[test]
fn a_move_within_a_volume_goes_back() {
    let scene = scene();
    let project = project(&scene.c);
    let file = scene.c.join("a.txt");
    write(&file, "a");
    let to = scene.c.join("to");
    fs::create_dir(&to).unwrap();
    let before = tree(&scene);
    let summary = transfer(&scene, &job(Transfer::Move, &[&project, &file], &to), &[]);
    assert_eq!(
        summary.steps.count(),
        Count {
            files: 1,
            folders: 1
        }
    );
    goes_back_and_forth(&scene, &before, summary.steps);
}

#[test]
fn a_move_across_volumes_goes_back_through_the_queue() {
    let scene = scene();
    let project = project(&scene.c);
    let before = tree(&scene);
    let summary = transfer(&scene, &job(Transfer::Move, &[&project], &scene.d), &[]);
    assert!(!project.exists());
    assert_eq!(
        summary.steps.count(),
        Count {
            files: 2,
            folders: 3
        }
    );
    let revert = Revert::begin_with(summary.steps.clone().into_vec(), &scene.bin, false, mover);
    let jobs = revert.jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].sources, [scene.d.join("პროექტი")], "as one folder");
    assert_eq!(jobs[0].destination, scene.c);
    goes_back_and_forth(&scene, &before, summary.steps);
}

#[test]
fn a_moved_folder_keeps_its_dates_through_undo() {
    let scene = scene();
    let project = project(&scene.c);
    let written = fs::metadata(&project).unwrap().last_write_time();
    std::thread::sleep(Duration::from_millis(20));
    let steps = transfer(&scene, &job(Transfer::Move, &[&project], &scene.d), &[]).steps;
    // A new file keeps the folder from going back as one.
    let new = scene.d.join("პროექტი").join("ახალი.txt");
    write(&new, "mine");
    let undone = revert(&scene, steps);
    assert_eq!(reasons(&undone), [said("პროექტი", Reason::NotEmpty)]);
    assert_eq!(read(&project.join("სია.xlsx")), "list");
    assert_eq!(fs::metadata(&project).unwrap().last_write_time(), written);
    assert_eq!(read(&new), "mine", "not the operation's: it stays");
}

#[test]
fn moves_from_two_folders_are_one_transfer_back() {
    let scene = scene();
    let (a, b) = (scene.c.join("a"), scene.c.join("b").join("deep"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    let (one, two) = (a.join("ერთი.txt"), b.join("ორი.txt"));
    write(&one, "1");
    write(&two, "2");
    let before = tree(&scene);
    let steps = transfer(&scene, &job(Transfer::Move, &[&one, &two], &scene.d), &[]).steps;
    let jobs = Revert::begin_with(steps.clone().into_vec(), &scene.bin, false, mover).jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].destination, scene.c);
    assert_eq!(jobs[0].target(0), two);
    assert_eq!(jobs[0].target(1), one);
    goes_back_and_forth(&scene, &before, steps);
}

#[test]
fn a_copy_goes_to_the_recycle_bin_as_one_folder() {
    let scene = scene();
    let project = project(&scene.c);
    let before = tree(&scene);
    let summary = transfer(&scene, &job(Transfer::Copy, &[&project], &scene.d), &[]);
    let undone = revert(&scene, summary.steps);
    assert_eq!(undone.skipped, []);
    assert_eq!(tree(&scene), before);
    assert_eq!(
        scene.bin.items().len(),
        1,
        "the folder whole, not file by file"
    );
    assert_eq!(
        undone.count,
        Count {
            files: 2,
            folders: 3
        }
    );
    let redone = revert(&scene, undone.done);
    assert_eq!(redone.skipped, []);
    assert_eq!(
        read(&scene.d.join("პროექტი").join("ნახაზები").join("გეგმა.dwg")),
        "plan"
    );
}

#[test]
fn undoing_a_copy_leaves_what_the_user_changed_or_added() {
    let scene = scene();
    let project = project(&scene.c);
    let steps = transfer(&scene, &job(Transfer::Copy, &[&project], &scene.d), &[]).steps;
    let copy = scene.d.join("პროექტი");
    write(&copy.join("სია.xlsx"), "a longer list");
    write(&copy.join("ნახაზები").join("ჩემი.dwg"), "mine");

    let undone = revert(&scene, steps);
    assert_eq!(
        reasons(&undone),
        [
            said("ნახაზები", Reason::NotEmpty),
            said("სია.xlsx", Reason::Changed),
        ]
    );
    assert_eq!(read(&copy.join("სია.xlsx")), "a longer list");
    assert_eq!(read(&copy.join("ნახაზები").join("ჩემი.dwg")), "mine");
    assert!(!copy.join("ნახაზები").join("გეგმა.dwg").exists());
    assert!(!copy.join("ცარიელი").exists());
    assert_eq!(undone.left, [], "they will never be taken back");
}

#[test]
fn undoing_a_merge_takes_only_what_came() {
    let scene = scene();
    let project = project(&scene.c);
    let there = scene.d.join("პროექტი");
    fs::create_dir(&there).unwrap();
    write(&there.join("ძველი.txt"), "old");
    write(&there.join("სია.xlsx"), "theirs");
    let before = tree(&scene);
    for kind in [Transfer::Copy, Transfer::Move] {
        let steps = transfer(
            &scene,
            &job(kind, &[&project], &scene.d),
            &[Choice::Merge, Choice::Replace],
        )
        .steps;
        assert_eq!(read(&there.join("სია.xlsx")), "list");
        goes_back_and_forth(&scene, &before, steps);
    }
}

#[test]
fn folders_of_two_volumes_that_merged_go_back_to_each() {
    let scene = scene();
    let (a, b) = (scene.c.join("a").join("გ"), scene.d.join("გ"));
    let to = scene.c.join("to");
    for folder in [&a, &b, &to] {
        fs::create_dir_all(folder).unwrap();
    }
    write(&a.join("ერთი.txt"), "1");
    write(&b.join("ორი.txt"), "2");
    let before = tree(&scene);
    let steps = transfer(
        &scene,
        &job(Transfer::Move, &[&a, &b], &to),
        &[Choice::Merge],
    )
    .steps;
    assert_eq!(read(&to.join("გ").join("ორი.txt")), "2");
    goes_back_and_forth(&scene, &before, steps.clone());

    // While the transfer back is not done, the folder waits too.
    let steps = transfer(
        &scene,
        &job(Transfer::Move, &[&a, &b], &to),
        &[Choice::Merge],
    )
    .steps;
    let revert = Revert::begin_with(steps.into_vec(), &scene.bin, false, mover);
    let undone = revert.finish(Steps::new(), &scene.bin);
    assert_eq!(reasons(&undone), [said("ორი.txt", Reason::NotMoved)]);
    assert!(to.join("გ").join("ერთი.txt").exists());
    let again = revert_with(&scene, undone.left, false);
    assert_eq!(again.skipped, []);
    assert_eq!(tree(&scene), before);
}

#[test]
fn undoing_a_merge_within_a_volume_makes_the_emptied_folder_again() {
    let scene = scene();
    let project = project(&scene.c);
    let to = scene.c.join("to");
    fs::create_dir_all(to.join("პროექტი").join("ნახაზები")).unwrap();
    write(&to.join("პროექტი").join("სია.xlsx"), "theirs");
    let before = tree(&scene);
    let steps = transfer(
        &scene,
        &job(Transfer::Move, &[&project], &to),
        &[Choice::Merge, Choice::Replace],
    )
    .steps;
    assert!(!project.exists());
    goes_back_and_forth(&scene, &before, steps);
}

#[test]
fn the_record_has_the_names_the_items_really_got() {
    let scene = scene();
    let (a, b) = (scene.c.join("a.txt"), scene.c.join("b.txt"));
    write(&a, "new a");
    write(&b, "new b");
    write(&scene.d.join("a.txt"), "old a");
    write(&scene.d.join("b.txt"), "old b");
    let before = tree(&scene);
    for kind in [Transfer::Copy, Transfer::Move] {
        let summary = transfer(
            &scene,
            &job(kind, &[&a, &b], &scene.d),
            &[Choice::KeepBoth, Choice::Skip],
        );
        assert_eq!((summary.files, summary.skipped), (1, 1));
        assert_eq!(summary.steps.as_slice().len(), 1, "nothing for the skipped");
        assert_eq!(read(&scene.d.join("a (2).txt")), "new a");
        goes_back_and_forth(&scene, &before, summary.steps);
    }
}

#[test]
fn a_skipped_copy_is_no_operation() {
    let scene = scene();
    let a = scene.c.join("a.txt");
    write(&a, "new");
    write(&scene.d.join("a.txt"), "old");
    let summary = transfer(
        &scene,
        &job(Transfer::Copy, &[&a], &scene.d),
        &[Choice::Skip],
    );
    assert!(summary.steps.is_empty());
}

#[test]
fn a_cancelled_copy_is_undone_for_what_it_finished() {
    let scene = scene();
    let project = project(&scene.c);
    let before = tree(&scene);
    for after in 0..8 {
        let control = Control::new();
        let mut events = 0;
        let summary = run_with(
            &job(Transfer::Copy, &[&project], &scene.d),
            options(),
            &control,
            &scene.bin,
            &mut |event| {
                if matches!(event, Event::Progress(_)) {
                    events += 1;
                    if events > after {
                        control.cancel();
                    }
                }
            },
        )
        .unwrap();
        let undone = revert(&scene, summary.steps);
        assert_eq!(undone.skipped, []);
        assert_eq!(tree(&scene), before, "cancelled after {after}");
    }
}

#[test]
fn a_move_with_a_locked_file_is_undone_with_its_retry() {
    let scene = scene();
    let project = project(&scene.c);
    let before = tree(&scene);
    let locked = project.join("ნახაზები").join("გეგმა.dwg");
    let held = lock(&locked);
    let mut summary = transfer(&scene, &job(Transfer::Move, &[&project], &scene.d), &[]);
    assert_eq!(summary.failed.len(), 1);
    let mut steps = std::mem::take(&mut summary.steps);

    // As far as it came.
    let undone = revert(&scene, steps);
    assert_eq!(undone.skipped, []);
    assert!(project.join("სია.xlsx").exists());
    assert!(!scene.d.join("პროექტი").exists());
    let redone = revert(&scene, undone.done);
    assert_eq!(redone.skipped, []);
    assert!(!project.join("სია.xlsx").exists());
    assert!(locked.exists());
    steps = redone.done;
    drop(held);

    let again = retry(&summary, &Control::new(), &scene.bin, |_| {}).unwrap();
    assert_eq!(again.failed, []);
    steps.append(again.steps);
    goes_back_and_forth(&scene, &before, steps);
}

#[test]
fn a_copy_whose_original_stayed_goes_to_the_recycle_bin() {
    let scene = scene();
    let file = scene.c.join("held.txt");
    write(&file, "x");
    let before = tree(&scene);
    // It may be read, but not deleted.
    let held = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&file)
        .unwrap();
    let summary = transfer(&scene, &job(Transfer::Move, &[&file], &scene.d), &[]);
    assert!(summary.failed[0].copied);
    let first = summary.steps.clone();
    let undone = revert(&scene, first);
    assert_eq!(undone.skipped, []);
    assert_eq!(tree(&scene), before, "the original was never touched");
    let mut steps = revert(&scene, undone.done).done;
    drop(held);

    // A Retry removes the original: one move, from where it was.
    let again = retry(&summary, &Control::new(), &scene.bin, |_| {}).unwrap();
    steps.append(again.steps);
    assert_eq!(steps.as_slice().len(), 1);
    goes_back_and_forth(&scene, &before, steps);
}

#[test]
fn a_replaced_file_comes_back() {
    let scene = scene();
    let new = scene.c.join("ნახაზი.dwg");
    write(&new, "new");
    write(&scene.d.join("ნახაზი.dwg"), "old");
    let before = tree(&scene);
    for kind in [Transfer::Copy, Transfer::Move] {
        let steps = transfer(&scene, &job(kind, &[&new], &scene.d), &[Choice::Replace]).steps;
        assert_eq!(
            steps.count(),
            Count {
                files: 1,
                folders: 0
            },
            "the replaced file isn't counted"
        );
        goes_back_and_forth(&scene, &before, steps);
    }
}

#[test]
fn files_of_one_name_that_replaced_each_other_all_come_back() {
    let scene = scene();
    let folders = ["a", "b", "g"].map(|name| scene.c.join(name));
    let files = folders.each_ref().map(|folder| {
        fs::create_dir(folder).unwrap();
        let file = folder.join("ერთი.txt");
        write(&file, &folder.to_string_lossy());
        file
    });
    let sources = files.each_ref().map(PathBuf::as_path);
    let before = tree(&scene);
    let near = scene.c.join("a").join("to");
    for to in [&near, &scene.d] {
        fs::create_dir_all(to).unwrap();
        let before = tree(&scene);
        for kind in [Transfer::Copy, Transfer::Move] {
            let steps = transfer(
                &scene,
                &job(kind, &sources, to),
                &[Choice::Replace, Choice::Replace],
            )
            .steps;
            assert_eq!(read(&to.join("ერთი.txt")), folders[2].to_string_lossy());
            goes_back_and_forth(&scene, &before, steps);
        }
    }
    fs::remove_dir(near).unwrap();
    assert_eq!(tree(&scene), before);
}

#[test]
fn a_replaced_file_stays_in_the_bin_while_its_name_is_used() {
    let scene = scene();
    let new = scene.c.join("a.txt");
    write(&new, "new");
    let there = scene.d.join("a.txt");
    write(&there, "old");
    let steps = transfer(
        &scene,
        &job(Transfer::Copy, &[&new], &scene.d),
        &[Choice::Replace],
    )
    .steps;
    write(&there, "edited since");
    let undone = revert(&scene, steps);
    assert_eq!(
        reasons(&undone),
        [said("a.txt", Reason::Changed)],
        "said once"
    );
    assert_eq!(read(&there), "edited since");
}

/// Sends `paths` to the test's Recycle Bin, as Del does.
fn delete(scene: &Scene, paths: &[&Path]) -> Steps {
    let mut steps = Steps::new();
    for path in paths {
        let was = Print::of(path);
        steps.recycled(path, was, scene.bin.send(path).unwrap(), false);
    }
    steps
}

#[test]
fn a_delete_goes_back_with_everything_in_it() {
    let scene = scene();
    let project = project(&scene.c);
    let file = scene.c.join("ა.txt");
    write(&file, "a");
    let before = tree(&scene);
    let steps = delete(&scene, &[&project, &file]);
    assert_eq!(
        steps.count(),
        Count {
            files: 1,
            folders: 1
        }
    );
    goes_back_and_forth(&scene, &before, steps);
}

#[test]
fn a_delete_goes_back_into_a_folder_that_is_gone() {
    let scene = scene();
    let project = project(&scene.c);
    let file = project.join("ნახაზები").join("გეგმა.dwg");
    let steps = delete(&scene, &[&file]);
    fs::remove_dir_all(&project).unwrap();
    let undone = revert(&scene, steps);
    assert_eq!(undone.skipped, []);
    assert_eq!(read(&file), "plan");
    assert_eq!(
        undone.count,
        Count {
            files: 1,
            folders: 0
        }
    );
    // Redo takes the folders it had to make too.
    let redone = revert(&scene, undone.done);
    assert_eq!(redone.skipped, []);
    assert!(!project.exists());
}

#[test]
fn a_deleted_file_does_not_replace_one_that_took_its_name() {
    let scene = scene();
    let file = scene.c.join("a.txt");
    write(&file, "old");
    let steps = delete(&scene, &[&file]);
    write(&file, "new");
    let undone = revert(&scene, steps);
    assert_eq!(reasons(&undone), [said("a.txt", Reason::NameTaken)]);
    assert_eq!(read(&file), "new");
    assert_eq!(undone.count, Count::default());
    assert!(undone.done.is_empty());
}

#[test]
fn a_file_gone_from_the_recycle_bin_is_said() {
    let scene = scene();
    let (file, unknown) = (scene.c.join("a.txt"), scene.c.join("b.txt"));
    write(&file, "a");
    let mut steps = delete(&scene, &[&file]);
    steps.recycled(&unknown, None, None, false);
    for item in scene.bin.items() {
        fs::remove_file(item).unwrap();
    }
    let undone = revert(&scene, steps);
    assert_eq!(
        reasons(&undone),
        [
            said("a.txt", Reason::NotInBin),
            said("b.txt", Reason::NotInBin)
        ]
    );
}

#[test]
fn a_new_folder_goes_only_while_it_is_empty() {
    let scene = scene();
    let before = tree(&scene);
    let folder = scene.c.join(create_folder(&scene.c, "ახალი").unwrap());
    let mut steps = Steps::new();
    steps.made_folder(&folder, None, false);
    goes_back_and_forth(&scene, &before, steps);

    create_folder(&scene.c, "ახალი").unwrap();
    let mut steps = Steps::new();
    steps.made_folder(&folder, None, false);
    write(&folder.join("a.txt"), "a");
    let undone = revert(&scene, steps);
    assert_eq!(reasons(&undone), [said("ახალი", Reason::NotEmpty)]);
    assert!(folder.join("a.txt").exists());
}

#[test]
fn a_new_folder_is_not_made_again_over_another_item() {
    let scene = scene();
    let folder = scene.c.join(create_folder(&scene.c, "New folder").unwrap());
    let mut steps = Steps::new();
    steps.made_folder(&folder, None, false);
    let undone = revert(&scene, steps).done;
    fs::create_dir(&folder).unwrap();
    let redone = revert(&scene, undone);
    assert_eq!(reasons(&redone), [said("New folder", Reason::NameTaken)]);
    assert!(redone.done.is_empty());
}

#[test]
fn a_new_file_goes_only_while_it_is_empty() {
    let scene = scene();
    let before = tree(&scene);
    let file = scene.c.join("ახალი.txt");
    write(&file, "");
    let mut steps = Steps::new();
    steps.made_file(&file);
    let undone = revert(&scene, steps.clone());
    assert_eq!(undone.skipped, []);
    assert_eq!(tree(&scene), before);
    let redone = revert(&scene, undone.done);
    assert_eq!(redone.skipped, []);
    assert_eq!(read(&file), "");

    write(&file, "text");
    let undone = revert(&scene, redone.done);
    assert_eq!(reasons(&undone), [said("ახალი.txt", Reason::Changed)]);
    assert_eq!(read(&file), "text");
}

#[test]
fn attributes_go_back_and_leave_the_others() {
    let scene = scene();
    let (file, hidden) = (scene.c.join("ა.txt"), scene.c.join("ბ.txt"));
    write(&file, "a");
    write(&hidden, "b");
    let change = |read_only, hidden| AttributeChange { read_only, hidden };
    set_attributes(&hidden, change(None, Some(true))).unwrap();
    let before = tree(&scene);
    let mut steps = Steps::new();
    for path in [&file, &hidden] {
        let changed = set_attributes(path, change(Some(true), Some(true))).unwrap();
        steps.attributes(&changed.unwrap());
    }
    goes_back_and_forth(&scene, &before, steps);
}

#[test]
fn an_item_that_changed_is_left_with_the_reason() {
    let scene = scene();
    let to = scene.c.join("to");
    fs::create_dir(&to).unwrap();
    let names = ["ა.txt", "ბ.txt", "გ.txt", "დ.txt"];
    let files: Vec<PathBuf> = names.iter().map(|name| scene.c.join(name)).collect();
    for file in &files {
        write(file, "same");
    }
    let sources: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
    let steps = transfer(&scene, &job(Transfer::Move, &sources, &to), &[]).steps;

    write(&to.join("ა.txt"), "written to");
    // The same size and date, another file.
    let other = to.join("other");
    fs::copy(to.join("ბ.txt"), &other).unwrap();
    fs::remove_file(to.join("ბ.txt")).unwrap();
    fs::rename(&other, to.join("ბ.txt")).unwrap();
    fs::remove_file(to.join("გ.txt")).unwrap();

    let undone = revert(&scene, steps);
    assert_eq!(
        reasons(&undone),
        [
            said("ა.txt", Reason::Changed),
            said("ბ.txt", Reason::Changed),
            said("გ.txt", Reason::Gone),
        ]
    );
    assert_eq!(
        undone.count,
        Count {
            files: 1,
            folders: 0
        }
    );
    assert_eq!(read(&files[3]), "same");
    assert_eq!(read(&to.join("ა.txt")), "written to");
}

#[test]
fn a_locked_item_stays_on_the_list_for_the_next_undo() {
    let scene = scene();
    let (a, b) = (scene.c.join("ა.dwg"), scene.c.join("ბ.dwg"));
    write(&a, "a");
    write(&b, "b");
    let to = scene.c.join("to");
    fs::create_dir(&to).unwrap();
    let before = tree(&scene);
    let steps = transfer(&scene, &job(Transfer::Move, &[&a, &b], &to), &[]).steps;
    let held = lock(&to.join("ა.dwg"));
    let undone = revert(&scene, steps);
    assert!(matches!(
        &undone.skipped[..],
        [Skip { reason: Reason::Failed { error }, .. }]
            if matches!(error.code, ErrorCode::InUse { .. })
    ));
    assert_eq!(undone.left.len(), 1);
    assert!(b.exists());
    drop(held);
    let again = revert_with(&scene, undone.left, false);
    assert_eq!(again.skipped, []);
    assert_eq!(tree(&scene), before);
}

#[test]
fn a_locked_copy_keeps_its_replaced_file_and_folder_waiting() {
    let scene = scene();
    let project = project(&scene.c);
    let steps = transfer(&scene, &job(Transfer::Copy, &[&project], &scene.d), &[]).steps;
    let copy = scene.d.join("პროექტი");
    let held = lock(&copy.join("სია.xlsx"));
    let undone = revert(&scene, steps);
    assert_eq!(undone.skipped.len(), 1, "{:?}", undone.skipped);
    drop(held);
    let again = revert_with(&scene, undone.left, false);
    assert_eq!(again.skipped, []);
    assert!(!copy.exists());
}

#[test]
fn copies_the_recycle_bin_can_not_take_are_deleted_only_when_asked() {
    let scene = scene();
    let project = project(&scene.c);
    let usb = scene.d.join("no bin");
    fs::create_dir(&usb).unwrap();
    let before = tree(&scene);
    let steps = transfer(&scene, &job(Transfer::Copy, &[&project], &usb), &[]).steps;
    let after = tree(&scene);
    let undone = revert(&scene, steps);
    assert_eq!(reasons(&undone), [said("პროექტი", Reason::NoRecycleBin)]);
    assert_eq!(tree(&scene), after, "nothing is gone");
    let undone = revert_with(&scene, undone.left, true);
    assert_eq!(undone.skipped, []);
    assert_eq!(undone.count.files, 2);
    assert!(undone.done.is_empty(), "there is no Redo for that");
    assert_eq!(tree(&scene), before);
}

#[test]
fn long_georgian_paths_go_back() {
    let scene = scene();
    let mut deep = scene.c.clone();
    while deep.as_os_str().len() < 400 {
        deep.push("ძალიან გრძელი საქაღალდის სახელი");
    }
    fs::create_dir_all(&deep).unwrap();
    let project = project(&deep);
    let before = tree(&scene);
    let steps = transfer(&scene, &job(Transfer::Move, &[&project], &scene.d), &[]).steps;
    goes_back_and_forth(&scene, &before, steps);
    let steps = delete(&scene, &[&project]);
    goes_back_and_forth(&scene, &before, steps);
}

/// A history over the scene's Recycle Bin, and what it reports.
fn history(scene: &Scene) -> (History, mpsc::Receiver<Notice>) {
    let (sender, notices) = mpsc::channel();
    let history = History::with(
        scene.bin.clone(),
        move |notice| {
            let _ = sender.send(notice);
        },
        mover,
    );
    (history, notices)
}

fn no_queue(_: Job, _: u32) {
    panic!("nothing for the queue");
}

fn done(result: UndoResult) -> Undone {
    match result {
        UndoResult::Done { undone } => undone,
        other => panic!("not done: {other:?}"),
    }
}

fn record_rename(history: &History, from: &Path, name: &str) -> PathBuf {
    let (to, steps) = renamed(from, name);
    history
        .record(Kind::Rename, from, Some(&to), steps)
        .unwrap();
    to
}

#[test]
fn undo_goes_back_through_the_operations_and_redo_forward() {
    let scene = scene();
    let (history, notices) = history(&scene);
    assert_eq!(
        history.undo(Direction::Undo, None, false, no_queue),
        UndoResult::Nothing
    );
    let one = scene.c.join("1");
    write(&one, "x");
    let two = record_rename(&history, &one, "2");
    let three = record_rename(&history, &two, "3");
    assert!(matches!(notices.recv().unwrap(), Notice::Changed(state)
        if state.undo.is_some() && state.redo.is_none()));

    let undone = done(history.undo(Direction::Undo, None, false, no_queue));
    assert_eq!(
        (undone.kind, undone.files, undone.redo),
        (Kind::Rename, 1, false)
    );
    assert!(two.exists());
    done(history.undo(Direction::Undo, None, false, no_queue));
    assert!(one.exists());
    assert_eq!(history.state().undo, None);
    let redone = done(history.undo(Direction::Redo, None, false, no_queue));
    assert!(redone.redo);
    assert!(two.exists());
    done(history.undo(Direction::Redo, None, false, no_queue));
    assert!(three.exists());
    assert_eq!(history.state().redo, None);
    assert_eq!(history.state().undo.unwrap().id, 2);

    // A new operation ends what could be redone.
    done(history.undo(Direction::Undo, None, false, no_queue));
    record_rename(&history, &two, "4");
    assert_eq!(history.state().redo, None);
}

#[test]
fn any_operation_can_be_undone_by_its_id() {
    let scene = scene();
    let (history, _notices) = history(&scene);
    let (a, b) = (scene.c.join("a"), scene.c.join("b"));
    write(&a, "a");
    write(&b, "b");
    record_rename(&history, &a, "a2");
    record_rename(&history, &b, "b2");
    let entries = history.entries();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].source, a);
    assert_eq!(entries[0].destination, Some(scene.c.join("a2")));
    assert!(entries[0].at > 0);
    done(history.undo(Direction::Undo, Some(entries[0].id), false, no_queue));
    assert!(a.exists());
    assert!(scene.c.join("b2").exists());
    assert_eq!(
        history.undo(Direction::Undo, Some(entries[0].id), false, no_queue),
        UndoResult::Nothing,
        "it isn't on the list any more"
    );
}

#[test]
fn the_last_fifty_operations_are_kept() {
    let scene = scene();
    let (history, _notices) = history(&scene);
    let mut path = scene.c.join("0");
    write(&path, "x");
    for n in 1..=KEPT + 2 {
        path = record_rename(&history, &path, &n.to_string());
    }
    let entries = history.entries();
    assert_eq!(entries.len(), KEPT);
    assert_eq!(entries[0].id, 3);
    assert_eq!(
        history.record(Kind::Copy, &path, None, Steps::new()),
        None,
        "nothing done, nothing kept"
    );
    assert_eq!(history.entries().len(), KEPT);
}

#[test]
fn a_retry_belongs_to_its_transfer() {
    let scene = scene();
    let (history, _notices) = history(&scene);
    let (a, b) = (scene.c.join("a"), scene.c.join("b"));
    write(&a, "a");
    write(&b, "b");
    let before = tree(&scene);
    let both = job(Transfer::Copy, &[&a, &b], &scene.d);
    let first = transfer(&scene, &job(Transfer::Copy, &[&a], &scene.d), &[]);
    let second = transfer(&scene, &job(Transfer::Copy, &[&b], &scene.d), &[]);
    let id = history.record_transfer(7, &both, first.steps);
    record_rename(&history, &scene.d.join("a"), "c");
    assert_eq!(history.record_transfer(7, &both, second.steps), id);
    assert_eq!(history.state().undo.unwrap().files, 2);
    // The rename came between: its file has another name now.
    let undone = done(history.undo(Direction::Undo, None, false, no_queue));
    assert_eq!((undone.files, undone.skipped), (1, 1));
    done(history.undo(Direction::Undo, None, false, no_queue));
    assert_ne!(tree(&scene), before);
    assert!(scene.d.join("a").exists());
}

#[test]
fn a_locked_operation_can_be_undone_again() {
    let scene = scene();
    let (history, _notices) = history(&scene);
    let one = scene.c.join("1");
    write(&one, "x");
    let two = record_rename(&history, &one, "2");
    let held = lock(&two);
    let undone = done(history.undo(Direction::Undo, None, false, no_queue));
    assert_eq!((undone.files, undone.skipped), (0, 1));
    assert_eq!(history.state().redo, None, "nothing was done");
    drop(held);
    let undone = done(history.undo(Direction::Undo, None, false, no_queue));
    assert_eq!((undone.files, undone.skipped), (1, 0));
    assert!(one.exists());
}

fn later(notices: &mpsc::Receiver<Notice>) -> Undone {
    loop {
        let notice = notices.recv_timeout(Duration::from_secs(10)).unwrap();
        if let Notice::Reverted {
            undone,
            later: true,
            ..
        } = notice
        {
            return undone;
        }
    }
}

#[test]
fn a_move_across_volumes_is_undone_once_its_transfer_ends() {
    let scene = scene();
    let (history, notices) = history(&scene);
    let project = project(&scene.c);
    let before = tree(&scene);
    let there = job(Transfer::Move, &[&project], &scene.d);
    let moved = transfer(&scene, &there, &[]);
    history.record_transfer(1, &there, moved.steps).unwrap();
    let after = tree(&scene);

    for (direction, expected) in [(Direction::Undo, &before), (Direction::Redo, &after)] {
        let queued = history.undo(direction, None, false, |job, undoing| {
            // It may end before `enqueue` returns.
            let summary = transfer(&scene, &job, &[]);
            history.transfer_ended(undoing, summary.steps);
        });
        assert_eq!(queued, UndoResult::Queued);
        let undone = later(&notices);
        assert_eq!((undone.files, undone.skipped), (2, 0));
        assert_eq!(undone.redo, direction == Direction::Redo);
        assert_eq!(&tree(&scene), expected);
    }
    assert_eq!(history.state().redo, None);
    assert_eq!(history.state().undo.unwrap().id, 1);
}

#[test]
fn a_transfer_back_that_was_cancelled_leaves_the_rest_to_undo() {
    let scene = scene();
    let (history, notices) = history(&scene);
    let project = project(&scene.c);
    let before = tree(&scene);
    let there = job(Transfer::Move, &[&project], &scene.d);
    let moved = transfer(&scene, &there, &[]);
    history.record_transfer(1, &there, moved.steps).unwrap();

    history.undo(Direction::Undo, None, false, |job, undoing| {
        let control = Control::new();
        let mut files = 0;
        let summary = run_with(&job, options(), &control, &scene.bin, &mut |event| {
            if matches!(event, Event::Writing(_)) {
                files += 1;
                if files == 2 {
                    control.cancel();
                }
            }
        })
        .unwrap();
        assert_eq!(summary.status, Status::Cancelled);
        history.transfer_ended(undoing, summary.steps);
    });
    let undone = later(&notices);
    assert_eq!((undone.files, undone.skipped), (1, 1));
    assert!(matches!(undone.skips[0].reason, Reason::NotMoved));
    assert!(history.state().redo.is_some());

    let rest = history.undo(Direction::Undo, None, false, |job, undoing| {
        let summary = transfer(&scene, &job, &[]);
        history.transfer_ended(undoing, summary.steps);
    });
    assert_eq!(rest, UndoResult::Queued);
    assert_eq!(later(&notices).skipped, 0);
    assert_eq!(tree(&scene), before);
    assert_eq!(history.state().undo, None);
    // Redo has both parts.
    assert_eq!(history.state().redo.unwrap().files, 2);
}

#[test]
fn a_file_waits_for_the_one_that_took_its_old_place() {
    let scene = scene();
    let (first, other) = (scene.c.join("გ"), scene.d.join("გ"));
    for (folder, content) in [(&first, "c"), (&other, "d")] {
        fs::create_dir(folder).unwrap();
        write(&folder.join("b.dwg"), content);
    }
    let before = tree(&scene);
    // The second one merges into the folder that the first came out of.
    let both = job(Transfer::Move, &[&first.join("b.dwg"), &other], &scene.c);
    let steps = transfer(&scene, &both, &[Choice::Merge]).steps;
    assert_eq!(read(&scene.c.join("b.dwg")), "c");
    assert_eq!(read(&first.join("b.dwg")), "d");
    goes_back_and_forth(&scene, &before, steps.clone());

    // While that one can't leave, the first stays too, for the next Undo.
    let steps = transfer(&scene, &both, &[Choice::Merge]).steps;
    let held = lock(&first.join("b.dwg"));
    let begun = Revert::begin_with(steps.into_vec(), &scene.bin, false, mover);
    let jobs = begun.jobs();
    let moved = transfer(&scene, &jobs[0], &[]).steps;
    let undone = begun.finish(moved, &scene.bin);
    assert_eq!(reasons(&undone), [said("b.dwg", Reason::NotMoved)]);
    assert_eq!(undone.left.len(), 2);
    drop(held);
    assert_eq!(revert_with(&scene, undone.left, false).skipped, []);
    assert_eq!(tree(&scene), before);
}

#[test]
fn an_empty_folder_leaves_the_moved_folder_it_was_merged_into() {
    let scene = scene();
    let (folder, other) = (scene.c.join("გ"), scene.d.join("გ"));
    fs::create_dir_all(other.join("ცარიელი")).unwrap();
    fs::create_dir(&folder).unwrap();
    write(&folder.join("b.dwg"), "b");
    let to = scene.c.join("to");
    fs::create_dir(&to).unwrap();
    let before = tree(&scene);
    let both = job(Transfer::Move, &[&folder, &other], &to);
    let steps = transfer(&scene, &both, &[Choice::Merge]).steps;
    assert!(to.join("გ").join("ცარიელი").exists());
    goes_back_and_forth(&scene, &before, steps);
}

#[test]
fn a_file_replaced_in_a_moved_folder_comes_back_with_it() {
    let scene = scene();
    let (folder, near, far) = (
        scene.c.join("გ"),
        scene.c.join("near").join("გ"),
        scene.d.join("გ"),
    );
    for folder in [&folder, &near, &far] {
        fs::create_dir_all(folder).unwrap();
        write(&folder.join("b.dwg"), &folder.to_string_lossy());
    }
    let to = scene.c.join("to");
    fs::create_dir(&to).unwrap();
    let before = tree(&scene);
    // The folder goes back at once, or only when the queue has taken the other file out of it.
    for other in [&near, &far] {
        let steps = transfer(
            &scene,
            &job(Transfer::Move, &[&folder, other], &to),
            &[Choice::Merge, Choice::Replace],
        )
        .steps;
        assert_eq!(read(&to.join("გ").join("b.dwg")), other.to_string_lossy());
        goes_back_and_forth(&scene, &before, steps);
    }
}

#[test]
fn a_file_moved_twice_in_one_operation_is_still_the_one_that_was_copied() {
    let scene = scene();
    let (history, _notices) = history(&scene);
    let record = |steps| history.record(Kind::Move, &scene.c, None, steps);
    let undo = || done(history.undo(Direction::Undo, None, false, no_queue));
    let (copied, folder) = (scene.c.join("d"), scene.c.join("გ"));
    let place = folder.join("d").join("ა.txt");
    fs::create_dir_all(folder.join("d")).unwrap();
    write(&place, "first");
    let copy = job(Transfer::Copy, &[&folder.join("d")], &scene.c);
    record(transfer(&scene, &copy, &[]).steps);
    write(&place, "changed since, so not the same");
    let changed = tree(&scene);

    // `d` merges into `გ\d` and replaces the file there, which is the next one to move.
    let both = job(Transfer::Move, &[&copied, &place], &folder);
    record(transfer(&scene, &both, &[Choice::Merge, Choice::Replace]).steps);
    assert_eq!(read(&folder.join("ა.txt")), "first");
    assert!(!place.exists());

    assert_eq!(undo().skips, []);
    assert_eq!(tree(&scene), changed);
    assert_eq!(undo().skips, [], "the copy goes");
    assert!(!copied.exists());
}

#[test]
fn a_file_moved_twice_and_then_replaced_comes_back() {
    let scene = scene();
    let (a, b, to) = (scene.c.join("a"), scene.c.join("b"), scene.c.join("to"));
    for folder in [&a, &b, &to] {
        fs::create_dir_all(folder.join("d")).unwrap();
        write(&folder.join("d").join("ა.txt"), &folder.to_string_lossy());
    }
    let before = tree(&scene);
    let sources = [
        a.join("d"),
        to.join("d").join("ა.txt"),
        b.join("d").join("ა.txt"),
    ];
    let moving = job(
        Transfer::Move,
        &sources.each_ref().map(PathBuf::as_path),
        &to,
    );
    let steps = transfer(
        &scene,
        &moving,
        &[Choice::Merge, Choice::Replace, Choice::Replace],
    )
    .steps;
    assert_eq!(read(&to.join("ა.txt")), b.to_string_lossy());
    goes_back_and_forth(&scene, &before, steps);
}

#[test]
fn a_file_moved_onto_itself_after_another_replaced_it() {
    let scene = scene();
    let folder = scene.c.join("d");
    fs::create_dir(&folder).unwrap();
    let (first, own, other) = (
        scene.c.join("ა.txt"),
        folder.join("ა.txt"),
        scene.d.join("ა.txt"),
    );
    write(&first, "1");
    write(&own, "333");
    write(&other, "4444");
    let before = tree(&scene);
    let all = job(Transfer::Move, &[&first, &own, &other], &folder);
    let steps = transfer(&scene, &all, &[Choice::Replace; 3]).steps;
    assert_eq!(read(&own), "4444");
    goes_back_and_forth(&scene, &before, steps);
}

#[test]
fn names_that_differ_only_in_case_are_one_item() {
    let scene = scene();
    let (folder, other) = (scene.c.join("გ"), scene.d.join("გ"));
    for (folder, name, content) in [(&folder, "B.DWG", "c"), (&other, "b.dwg", "d")] {
        fs::create_dir(folder).unwrap();
        write(&folder.join(name), content);
    }
    let before = tree(&scene);
    let both = job(Transfer::Move, &[&folder.join("B.DWG"), &other], &scene.c);
    let steps = transfer(&scene, &both, &[Choice::Merge]).steps;
    goes_back_and_forth(&scene, &before, steps);

    let path = Path::new(r"\\?\C:\Საქმე\ნახაზი İ.DWG");
    assert_eq!(folded(path), Path::new(r"\\?\c:\Საქმე\ნახაზი İ.dwg"));
}

#[test]
fn an_item_on_its_way_back_keeps_the_operations_before_waiting() {
    let scene = scene();
    let (history, notices) = history(&scene);
    let (old, other) = (scene.c.join("ძველი.dwg"), scene.c.join("other"));
    write(&old, "drawing");
    write(&other, "x");
    let before = tree(&scene);
    record_rename(&history, &other, "other 2");
    let other_renamed = history.state().undo.unwrap().id;
    let new = record_rename(&history, &old, "ახალი.dwg");
    let there = job(Transfer::Move, &[&new], &scene.d);
    let moved = transfer(&scene, &there, &[]);
    history.record_transfer(1, &there, moved.steps).unwrap();

    let queued = std::cell::RefCell::new(None);
    let result = history.undo(Direction::Undo, None, false, |job, undoing| {
        queued.replace(Some((job, undoing)));
    });
    assert_eq!(result, UndoResult::Queued);
    assert_eq!(
        history.undo(Direction::Undo, None, false, no_queue),
        UndoResult::Busy,
        "the rename is about the item the queue is moving"
    );
    // One about something else can go ahead.
    done(history.undo(Direction::Undo, Some(other_renamed), false, no_queue));

    let (job, undoing) = queued.take().unwrap();
    history.transfer_ended(undoing, transfer(&scene, &job, &[]).steps);
    assert_eq!(later(&notices).skipped, 0);
    // The file came back as another one, and the rename knows it.
    let undone = done(history.undo(Direction::Undo, None, false, no_queue));
    assert_eq!((undone.files, undone.skipped), (1, 0));
    assert_eq!(tree(&scene), before);
}

#[test]
fn items_moved_back_on_a_second_try_join_their_operation() {
    let scene = scene();
    let (history, notices) = history(&scene);
    let (a, b) = (scene.c.join("ა.dwg"), scene.c.join("ბ.dwg"));
    write(&a, "a");
    write(&b, "b");
    let before = tree(&scene);
    let there = job(Transfer::Move, &[&a, &b], &scene.d);
    let moved = transfer(&scene, &there, &[]);
    history.record_transfer(1, &there, moved.steps).unwrap();
    let after = tree(&scene);

    let held = lock(&scene.d.join("ა.dwg"));
    let failed = std::cell::RefCell::new(None);
    history.undo(Direction::Undo, None, false, |job, undoing| {
        let mut summary = transfer(&scene, &job, &[]);
        history.transfer_ended(undoing, std::mem::take(&mut summary.steps));
        failed.replace(Some((summary, undoing)));
    });
    let undone = later(&notices);
    assert_eq!((undone.files, undone.skipped), (1, 1));
    assert_eq!(history.state().undo.unwrap().files, 1);
    drop(held);

    // Retry in the transfer panel.
    let (summary, undoing) = failed.take().unwrap();
    let again = retry(&summary, &Control::new(), &scene.bin, |_| {}).unwrap();
    history.transfer_ended(undoing, again.steps);
    let undone = later(&notices);
    assert_eq!((undone.files, undone.skipped, undone.redo), (1, 0, false));
    assert_eq!(tree(&scene), before);
    assert_eq!(history.state().undo, None, "nothing of it is left to undo");
    assert_eq!(history.state().redo.unwrap().files, 2);

    history.undo(Direction::Redo, None, false, |job, undoing| {
        history.transfer_ended(undoing, transfer(&scene, &job, &[]).steps);
    });
    assert_eq!(later(&notices).files, 2);
    assert_eq!(tree(&scene), after);
}

#[test]
fn copies_the_user_keeps_do_not_hold_up_the_operations_before() {
    let scene = scene();
    let (history, _notices) = history(&scene);
    let old = scene.c.join("a");
    write(&old, "a");
    let file = record_rename(&history, &old, "b");
    let usb = scene.d.join("no bin");
    fs::create_dir(&usb).unwrap();
    let there = job(Transfer::Copy, &[&file], &usb);
    let copied = transfer(&scene, &there, &[]);
    let id = history.record_transfer(1, &there, copied.steps).unwrap();

    let undone = done(history.undo(Direction::Undo, None, false, no_queue));
    assert_eq!((undone.files, undone.no_recycle_bin), (0, 1));
    assert_eq!(history.state().undo.unwrap().id, id, "until the user says");
    history.leave(Direction::Undo, id);
    assert_ne!(history.state().undo.unwrap().id, id);
    done(history.undo(Direction::Undo, None, false, no_queue));
    assert!(old.exists());
    assert_eq!(history.state().undo, None);

    // It can still be asked for by itself.
    let undone = done(history.undo(Direction::Undo, Some(id), true, no_queue));
    assert_eq!((undone.files, undone.skipped), (1, 0));
    assert!(!usb.join("b").exists());
}

mod random {
    //! Random operations, undone one after another and then redone.

    use proptest::prelude::*;
    use proptest::test_runner::TestCaseError;

    use super::*;

    const NAMES: [&str; 5] = ["ა.txt", "b.dwg", "გ", "d", "B.DWG"];

    #[derive(Debug, Clone)]
    enum Op {
        Transfer {
            moving: bool,
            items: Vec<prop::sample::Index>,
            to: prop::sample::Index,
            answers: Vec<(prop::sample::Index, bool)>,
            /// Cancels it at this file.
            cancel: Option<u8>,
        },
        Rename(prop::sample::Index, usize),
        Delete(Vec<prop::sample::Index>),
        NewFolder(prop::sample::Index, usize),
        NewFile(prop::sample::Index, usize),
        Attributes(prop::sample::Index, Option<bool>, Option<bool>),
    }

    fn op() -> impl Strategy<Value = Op> {
        let index = any::<prop::sample::Index>;
        let some = move || prop::collection::vec(index(), 1..4);
        prop_oneof![
            4 => (
                any::<bool>(),
                some(),
                index(),
                prop::collection::vec((index(), any::<bool>()), 1..5),
                prop::option::weighted(0.2, 0..4_u8),
            )
                .prop_map(|(moving, items, to, answers, cancel)| Op::Transfer {
                    moving, items, to, answers, cancel
                }),
            2 => (index(), 0..NAMES.len()).prop_map(|(item, name)| Op::Rename(item, name)),
            2 => some().prop_map(Op::Delete),
            1 => (index(), 0..NAMES.len()).prop_map(|(folder, name)| Op::NewFolder(folder, name)),
            1 => (index(), 0..NAMES.len()).prop_map(|(folder, name)| Op::NewFile(folder, name)),
            1 => (index(), any::<Option<bool>>(), any::<Option<bool>>())
                .prop_map(|(item, read_only, hidden)| Op::Attributes(item, read_only, hidden)),
        ]
    }

    /// Everything there is, in a fixed order: the items, and the folders to put things in.
    fn items(scene: &Scene) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let found = tree(scene);
        let paths = |folders: bool| {
            found
                .iter()
                .filter(move |(_, (content, ..))| !folders || content.is_none())
                .map(|(name, _)| scene.root.join(name))
        };
        let mut folders = vec![scene.c.clone(), scene.d.clone()];
        folders.extend(paths(true));
        (paths(false).collect(), folders)
    }

    /// Picks items, none of them inside another.
    fn pick(all: &[PathBuf], picks: &[prop::sample::Index]) -> Vec<PathBuf> {
        let mut picked: Vec<PathBuf> = picks.iter().map(|pick| pick.get(all).clone()).collect();
        picked.sort();
        picked.dedup_by(|inner, outer| inner.starts_with(&*outer));
        picked
    }

    /// Does `op` as Jerry does and returns what it did.
    fn run(scene: &Scene, op: &Op) -> Steps {
        let (all, folders) = items(scene);
        let mut steps = Steps::new();
        match op {
            Op::NewFolder(folder, name) => {
                let folder = folder.get(&folders);
                let name = create_folder(folder, NAMES[*name]).unwrap();
                steps.made_folder(&folder.join(name), None, false);
            }
            Op::NewFile(folder, name) => {
                let file = folder.get(&folders).join(NAMES[*name]);
                if File::create_new(&file).is_ok() {
                    steps.made_file(&file);
                }
            }
            _ if all.is_empty() => {}
            Op::Transfer {
                moving,
                items,
                to,
                answers,
                cancel,
            } => {
                let sources = pick(&all, items);
                let sources: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
                let kind = if *moving {
                    Transfer::Move
                } else {
                    Transfer::Copy
                };
                let control = Control::new();
                let mut answers = answers.iter().cycle();
                let mut files = 0;
                let summary = run_with(
                    &job(kind, &sources, to.get(&folders)),
                    options(),
                    &control,
                    &scene.bin,
                    &mut |event| match event {
                        Event::Conflict(conflict) => {
                            let (choice, all) = answers.next().unwrap();
                            control.answer(Answer {
                                choice: *choice.get(conflict.choices),
                                all: *all,
                            });
                        }
                        Event::Writing(_) => {
                            files += 1;
                            if cancel.is_some_and(|at| files > at) {
                                control.cancel();
                            }
                        }
                        _ => {}
                    },
                );
                // It may not start: a folder into itself.
                if let Ok(summary) = summary {
                    steps = summary.steps;
                }
            }
            Op::Rename(item, name) => {
                let item = item.get(&all);
                let was = Print::of(item);
                match rename(item, NAMES[*name]) {
                    Ok(to) if to != *item => steps.moved(item, was, &to),
                    _ => {}
                }
            }
            Op::Delete(items) => {
                for item in pick(&all, items) {
                    let was = Print::of(&item);
                    steps.recycled(&item, was, scene.bin.send(&item).unwrap(), false);
                }
            }
            Op::Attributes(item, read_only, hidden) => {
                let change = AttributeChange {
                    read_only: *read_only,
                    hidden: *hidden,
                };
                if let Some(changed) = set_attributes(item.get(&all), change).unwrap() {
                    steps.attributes(&changed);
                }
            }
        }
        steps
    }

    /// Undoes or redoes one operation, which leaves nothing as it is and the `expected` tree.
    fn goes(
        scene: &Scene,
        (history, notices): &(History, mpsc::Receiver<Notice>),
        direction: Direction,
        expected: &BTreeMap<String, Seen>,
        op: &Op,
    ) -> Result<(), TestCaseError> {
        let result = history.undo(direction, None, false, |job, undoing| {
            let summary = transfer(scene, &job, &[]);
            history.transfer_ended(undoing, summary.steps);
        });
        let undone = match result {
            UndoResult::Queued => later(notices),
            result => done(result),
        };
        prop_assert_eq!(&undone.skips, &[], "{:?} of {:?}", direction, op);
        prop_assert_eq!(&tree(scene), expected, "{:?} of {:?}", direction, op);
        Ok(())
    }

    proptest! {
        // Each case is a few hundred file operations. More of them: PROPTEST_CASES.
        #![proptest_config(ProptestConfig {
            cases: std::env::var("PROPTEST_CASES").map_or(24, |_| ProptestConfig::default().cases),
            max_shrink_iters: 200,
            ..ProptestConfig::default()
        })]

        #[test]
        fn operations_and_their_undo_leave_the_original_tree(
            ops in prop::collection::vec(op(), 1..8),
        ) {
            let scene = scene();
            let inner = scene.c.join("გ").join("d");
            fs::create_dir_all(&inner).unwrap();
            fs::create_dir(scene.d.join("გ")).unwrap();
            for (file, content) in [
                (scene.c.join("ა.txt"), "1"),
                (scene.c.join("გ").join("b.dwg"), "22"),
                (inner.join("ა.txt"), "333"),
                (scene.d.join("ა.txt"), "4444"),
                (scene.d.join("გ").join("b.dwg"), "55555"),
            ] {
                write(&file, content);
            }

            let history = history(&scene);
            let mut trees = vec![tree(&scene)];
            let mut done = Vec::new();
            for op in &ops {
                let steps = run(&scene, op);
                let now = tree(&scene);
                if steps.is_empty() {
                    prop_assert_eq!(Some(&now), trees.last(), "{:?} did something", op);
                    continue;
                }
                trees.push(now);
                done.push(op);
                history.0.record(Kind::Move, &scene.c, None, steps);
            }

            for _ in 0..2 {
                for (index, op) in done.iter().enumerate().rev() {
                    goes(&scene, &history, Direction::Undo, &trees[index], op)?;
                }
                for (index, op) in done.iter().enumerate() {
                    goes(&scene, &history, Direction::Redo, &trees[index + 1], op)?;
                }
            }
        }
    }
}
