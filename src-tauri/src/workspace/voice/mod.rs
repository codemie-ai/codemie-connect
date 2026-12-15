//! The user's voice on manual drafts: the layer list (Settings › Replies › Your voice) and,
//! later, the asks, merge, rendering, examples and cleanup built on it.
pub(crate) mod ask;
#[allow(dead_code)] // the draft path that runs the cleanup lands in a later task
pub(crate) mod cleanup;
#[allow(dead_code)] // rendered into the ask by the next task
pub(crate) mod examples;
pub(crate) mod layers;
#[allow(dead_code)] // the draft path that merges the layers lands in a later task
pub(crate) mod merge;
#[allow(dead_code)] // the draft path that renders the merge lands in a later task
pub(crate) mod render;
