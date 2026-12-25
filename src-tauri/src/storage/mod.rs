//! User-chosen data folder: the location pointer, target validation, moving the data, the old
//! copy a move leaves, and the commands Settings and the recovery page use.

pub mod commands;
mod folders;
pub mod location;
pub mod migrate;
pub mod old_copy;

#[cfg(all(test, unix))]
pub(crate) use folders::FLUSH_FAILURE;
pub(crate) use folders::{flush_file, rename_folder};
