//! The user's voice on manual drafts: the layer list (Settings › Replies › Your voice) and,
//! later, the asks, merge, rendering, examples and cleanup built on it.
pub(crate) mod ask;
#[allow(dead_code)] // rendered into the ask by the next task
pub(crate) mod examples;
pub(crate) mod layers;
