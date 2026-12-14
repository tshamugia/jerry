//! What a drop on a folder does (PRD «Drag & Drop», #59): the action the keys ask for, and the
//! drops that make no sense (a folder onto itself or into itself, a move to where the files already
//! are). Plain rules: the drag itself is `jerry_win::drop`'s, the files go through the transfer
//! queue, and its planner looks at the real paths once more (`IntoItself`, also through a
//! junction) before it touches anything. The shortcuts of an Alt drop are
//! [`shortcut`](crate::shortcut)'s.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::delete::{is_within, takes_system_folder};
use crate::volume;

/// What a drop does with the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DropAction {
    Copy,
    Move,
    /// Makes shortcuts (`.lnk`) to them.
    Link,
}

/// The modifier keys held during a drag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Modifiers {
    /// The action these keys ask for, as in Explorer: Ctrl copies, Shift moves, Alt (or
    /// Ctrl+Shift) makes shortcuts. `None`: the target decides.
    fn forced(self) -> Option<DropAction> {
        if self.alt || (self.ctrl && self.shift) {
            Some(DropAction::Link)
        } else if self.ctrl {
            Some(DropAction::Copy)
        } else if self.shift {
            Some(DropAction::Move)
        } else {
            None
        }
    }
}

/// Some of the three actions: what a drag source allows, or what a drop on a target could do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Actions {
    pub copy: bool,
    pub moves: bool,
    pub link: bool,
}

impl Actions {
    pub const ALL: Self = Self {
        copy: true,
        moves: true,
        link: true,
    };

    pub fn has(self, action: DropAction) -> bool {
        match action {
            DropAction::Copy => self.copy,
            DropAction::Move => self.moves,
            DropAction::Link => self.link,
        }
    }

    pub fn any(self) -> bool {
        self.copy || self.moves || self.link
    }

    fn and(self, other: Self) -> Self {
        Self {
            copy: self.copy && other.copy,
            moves: self.moves && other.moves,
            link: self.link && other.link,
        }
    }
}

/// The files of a drag, as the rules see them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sources {
    /// Long paths, as core keeps them.
    paths: Vec<PathBuf>,
    /// The volumes they are on; empty if one can't be told.
    volumes: Vec<PathBuf>,
    /// One is a drive or share root: it has no name to copy it under.
    root: bool,
    /// Moving them takes a system folder along (data safety rule 6).
    system: bool,
}

impl Sources {
    /// Looks at the dragged `paths` (long paths). `system` are Windows' system folders
    /// (`jerry_win::folders::system_folders`).
    ///
    /// Blocking IO: the volume of every folder they are in.
    pub fn read(paths: Vec<PathBuf>, system: &[PathBuf]) -> Self {
        let mut folders: Vec<&Path> = Vec::new();
        for path in &paths {
            // The items of one drag mostly share their folder: compare with the last one first.
            let folder = path.parent().unwrap_or(path);
            if folders.last() != Some(&folder) && !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        let mut volumes: Vec<PathBuf> = Vec::new();
        for folder in folders {
            match volume::root(folder) {
                Ok(root) if volumes.iter().any(|known| volume::same_root(known, &root)) => {}
                Ok(root) => volumes.push(root),
                Err(error) => {
                    tracing::debug!(code = ?error.code, "can't tell a dragged file's volume");
                    volumes.clear();
                    break;
                }
            }
        }
        Self {
            root: paths.iter().any(|path| path.file_name().is_none()),
            system: paths.iter().any(|path| takes_system_folder(path, system)),
            volumes,
            paths,
        }
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// How they sit to the folder `target` (a long path).
    ///
    /// Blocking IO: the volume of `target`.
    pub fn fit(&self, target: &Path) -> Fit {
        let same_volume = !self.volumes.is_empty()
            && volume::root(target).is_ok_and(|root| {
                self.volumes
                    .iter()
                    .all(|volume| volume::same_root(volume, &root))
            });
        Fit {
            same_volume,
            into_itself: self.paths.iter().any(|path| is_within(target, path)),
            all_there: self.paths.iter().all(|path| is_in(path, target)),
        }
    }

    /// What a drop on a target with this `fit` could do, with `allowed` by the drag's source.
    pub fn possible(&self, fit: Fit, allowed: Actions) -> Actions {
        if self.paths.is_empty() || self.root || fit.into_itself {
            return Actions::default();
        }
        allowed.and(Actions {
            copy: true,
            moves: !fit.all_there && !self.system,
            link: true,
        })
    }

    /// What a move into `target` moves: the files that aren't there already (a selection of
    /// search results can mix both).
    pub fn to_move(&self, target: &Path) -> Vec<PathBuf> {
        self.paths
            .iter()
            .filter(|path| !is_in(path, target))
            .cloned()
            .collect()
    }
}

/// How a drag's files sit to a target folder ([`Sources::fit`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fit {
    /// All of them are on the target's volume.
    pub same_volume: bool,
    /// The target is one of them, or inside one.
    pub into_itself: bool,
    /// All of them are in the target already.
    pub all_there: bool,
}

/// What a drop does with `keys` held (PRD): the action they ask for, or without any the Windows
/// rule, a move on the same volume and a copy to another one. `None` refuses the drop: the keys
/// ask for something that isn't `possible`, or the move Windows' rule wants has nothing to move or
/// takes a system folder. Only a source that doesn't let its files be moved (`allowed`: an app that
/// offers a copy of its own file) turns that rule's move into a copy.
pub fn drop_action(
    keys: Modifiers,
    same_volume: bool,
    possible: Actions,
    allowed: Actions,
) -> Option<DropAction> {
    let wanted = keys.forced().unwrap_or(if same_volume && allowed.moves {
        DropAction::Move
    } else if allowed.copy {
        DropAction::Copy
    } else if allowed.moves {
        DropAction::Move
    } else {
        DropAction::Link
    });
    possible.has(wanted).then_some(wanted)
}

/// Whether the item at `path` is in `folder` itself, as Windows compares paths.
fn is_in(path: &Path, folder: &Path) -> bool {
    path.parent()
        .is_some_and(|parent| is_within(parent, folder) && is_within(folder, parent))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::long_path;

    const NONE: Modifiers = Modifiers {
        ctrl: false,
        shift: false,
        alt: false,
    };
    const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..NONE
    };
    const ALT: Modifiers = Modifiers { alt: true, ..NONE };
    const COPY_ONLY: Actions = Actions {
        copy: true,
        moves: false,
        link: false,
    };

    fn sources(paths: &[&str]) -> Sources {
        Sources {
            paths: paths.iter().map(PathBuf::from).collect(),
            ..Sources::default()
        }
    }

    /// `fit` without asking Windows about volumes.
    fn fit(sources: &Sources, target: &str) -> Fit {
        sources.fit(Path::new(target))
    }

    #[test]
    fn the_keys_choose_and_without_them_the_volume_does() {
        let all = Actions::ALL;
        let cases = [
            (NONE, true, DropAction::Move),
            (NONE, false, DropAction::Copy),
            (CTRL, true, DropAction::Copy),
            (CTRL, false, DropAction::Copy),
            (SHIFT, true, DropAction::Move),
            (SHIFT, false, DropAction::Move),
            (ALT, true, DropAction::Link),
            (ALT, false, DropAction::Link),
            (
                Modifiers {
                    ctrl: true,
                    shift: true,
                    alt: false,
                },
                true,
                DropAction::Link,
            ),
            // Alt wins over the others, as in Explorer.
            (
                Modifiers {
                    ctrl: true,
                    shift: false,
                    alt: true,
                },
                true,
                DropAction::Link,
            ),
        ];
        for (keys, same_volume, expected) in cases {
            assert_eq!(
                drop_action(keys, same_volume, all, all),
                Some(expected),
                "{keys:?}, same volume: {same_volume}"
            );
        }
    }

    #[test]
    fn a_source_that_only_gives_copies_is_never_moved_from() {
        // Its default becomes a copy, also on the same volume; asking for a move is refused.
        assert_eq!(
            drop_action(NONE, true, COPY_ONLY, COPY_ONLY),
            Some(DropAction::Copy)
        );
        assert_eq!(drop_action(SHIFT, true, COPY_ONLY, COPY_ONLY), None);
        assert_eq!(drop_action(ALT, true, COPY_ONLY, COPY_ONLY), None);
        let nothing = Actions::default();
        assert_eq!(drop_action(NONE, true, nothing, nothing), None);
    }

    #[test]
    fn a_folder_never_goes_onto_or_into_itself() {
        let folder = sources(&[r"\\?\C:\Work\ნახაზები", r"\\?\C:\Work\b.txt"]);
        for target in [
            r"\\?\C:\Work\ნახაზები",
            r"\\?\C:\work\ნახაზები\2026",
            r"\\?\C:\WORK\ნახაზები\2026\ძველი",
        ] {
            let fit = fit(&folder, target);
            assert!(fit.into_itself, "{target}");
            let possible = folder.possible(fit, Actions::ALL);
            assert!(!possible.any(), "{target}");
            for keys in [NONE, CTRL, SHIFT, ALT] {
                assert_eq!(drop_action(keys, true, possible, Actions::ALL), None);
            }
        }
        // A name that only starts the same is another folder.
        assert!(!fit(&folder, r"\\?\C:\Work\ნახაზები 2").into_itself);
        assert!(!fit(&folder, r"\\?\C:\Work").into_itself);
    }

    #[test]
    fn a_move_to_where_they_are_is_refused_and_a_copy_is_not() {
        let here = sources(&[r"\\?\C:\Work\a.txt", r"\\?\C:\work\b.txt"]);
        let at = fit(&here, r"\\?\C:\Work");
        assert!(at.all_there);
        let possible = here.possible(at, Actions::ALL);
        assert_eq!(drop_action(NONE, true, possible, Actions::ALL), None);
        assert_eq!(drop_action(SHIFT, true, possible, Actions::ALL), None);
        assert_eq!(
            drop_action(CTRL, true, possible, Actions::ALL),
            Some(DropAction::Copy)
        );
        assert_eq!(
            drop_action(ALT, true, possible, Actions::ALL),
            Some(DropAction::Link)
        );
        // A subfolder of theirs is another place.
        assert!(!fit(&here, r"\\?\C:\Work\Archive").all_there);
    }

    #[test]
    fn a_move_takes_only_what_isnt_there_yet() {
        let mixed = sources(&[r"\\?\C:\Work\a.txt", r"\\?\C:\Other\b.txt"]);
        let target = Path::new(r"\\?\C:\Work");
        assert!(!mixed.fit(target).all_there);
        assert_eq!(
            mixed.to_move(target),
            [PathBuf::from(r"\\?\C:\Other\b.txt")]
        );
    }

    #[test]
    fn drives_and_system_folders() {
        // A drive has no name to copy it under.
        let drive = sources(&[r"\\?\D:\"]);
        let drive = Sources::read(drive.paths, &[]);
        assert!(
            !drive
                .possible(fit(&drive, r"\\?\C:\Work"), Actions::ALL)
                .any()
        );

        // A system folder can be copied, and linked to, but never moved by a drop.
        let windows = PathBuf::from(r"\\?\C:\Windows");
        let system = Sources::read(vec![windows.clone()], std::slice::from_ref(&windows));
        let possible = system.possible(fit(&system, r"\\?\C:\Work"), Actions::ALL);
        assert!(possible.copy && possible.link && !possible.moves);
        assert_eq!(
            drop_action(NONE, true, possible, Actions::ALL),
            None,
            "not turned into a copy of all of Windows either"
        );
        assert!(
            !Sources::default()
                .possible(Fit::default(), Actions::ALL)
                .any()
        );
    }

    #[test]
    fn files_in_one_temp_folder_are_on_its_volume() {
        let dir = tempfile::tempdir().expect("temp folder");
        let folder = long_path(&dir.path().join("არქივი")).expect("long path");
        std::fs::create_dir(&folder).expect("mkdir");
        let files = ["ა.txt", "b.txt"].map(|name| {
            let path = long_path(&dir.path().join(name)).expect("long path");
            std::fs::write(&path, "x").expect("write");
            path
        });
        let sources = Sources::read(files.to_vec(), &[]);
        assert_eq!(sources.volumes.len(), 1);
        let into = sources.fit(&folder);
        assert_eq!(
            into,
            Fit {
                same_volume: true,
                into_itself: false,
                all_there: false
            }
        );
        // A target on no volume at all isn't the same one: never a surprise move.
        assert!(!sources.fit(Path::new(r"\\?\Q:\nowhere")).same_volume);
    }
}
