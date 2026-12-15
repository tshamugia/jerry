//! Jerry's file core: listing, sorting, watcher, transfers, undo, search, rename, ZIP and storage,
//! folder sizes and attributes.
//!
//! Plain Win32 file APIs only. No COM, no Tauri, no UI: everything here is testable on temp
//! folders. Shell capabilities come in through traits that `jerry-win` implements.

pub mod address;
pub mod attributes;
pub mod create;
pub mod delete;
pub mod drives;
pub mod drop;
pub mod error;
pub mod favorites;
pub mod file_id;
pub mod history;
pub mod job;
pub mod listing;
pub mod name;
pub mod path;
pub mod rename;
pub mod search;
pub mod session;
pub mod settings;
pub mod shortcut;
pub mod size;
pub mod sort;
pub mod space;
pub mod storage;
pub mod synth;
pub mod transfer;
pub mod volume;
pub mod watcher;

pub use error::{ErrorCode, JerryError};

/// Version of the core crate (the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_workspace() {
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
        assert!(!VERSION.is_empty());
    }
}
