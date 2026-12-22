//! User-chosen data folder: the location pointer, target validation, moving the data, the old
//! copy a move leaves, and the commands Settings and the recovery page use.

pub mod commands;
mod folders;
pub mod location;
pub mod migrate;
pub mod old_copy;

pub(crate) use folders::rename_folder;
