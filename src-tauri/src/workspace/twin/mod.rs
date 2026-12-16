//! Mature Automations & Reply Twin subsystem: Dual-Path voice/skill pack discovery
//! (`pack`), communication rules, approvals, activity audit log, and catch-up digests.

pub mod digest;
pub mod engine;
pub mod pack;
pub mod rules;
pub mod selection;
pub mod triage;

pub const KIND_COMM_RULE: &str = "comm_rule";
pub const KIND_TWIN_SETTINGS: &str = "twin_settings";
pub const KIND_TWIN_APPROVAL: &str = "twin_approval";
pub const KIND_TWIN_ACTIVITY: &str = "twin_activity";
pub const KIND_TWIN_DIGEST: &str = "twin_digest";
pub const KIND_TWIN_STATE: &str = "twin_state";
pub const JOB_TWIN_REPLY: &str = "twin_reply";
/// A held reply drafted again for everyone on the thread after its approval switched to reply-all.
pub const JOB_TWIN_REDRAFT: &str = "twin_redraft";
