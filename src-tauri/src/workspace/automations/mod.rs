//! Automations (DESIGN 6.6). `rules` holds the model and the pure decisions (validation,
//! schedule times, event matching); `engine` holds persistence, the job queue and the
//! operations; `context` builds what a run reads and `run` executes and delivers it.
pub(in crate::workspace) mod approval;
mod briefing;
pub(in crate::workspace) mod chats;
mod checks;
mod context;
mod coverage;
mod describe;
mod engine;
mod help_write;
mod known;
mod library;
mod meaning;
mod mention;
mod patterns;
mod preview;
mod relevance;
mod rules;
mod run;
mod settled;
mod tracked;
mod trial;

pub use engine::ROUND_TICKS;
pub(in crate::workspace) use engine::{hold_automation_sends, workflows_off};
pub(in crate::workspace) use known::KnownPerson;
pub(in crate::workspace) use meaning::{shown_use as meaning_use, JOB_MEANING_JUDGE};
pub(in crate::workspace) use mention::reply_html;
pub(in crate::workspace) use preview::Pages as PreviewPages;
pub(in crate::workspace) use rules::{
    Automation, CatalogChannel, ChannelSelector, Mention, Outcome,
};
pub(in crate::workspace) use run::current_workflow_rule;
#[cfg(test)]
pub(in crate::workspace) use tracked::current_stage;
pub(in crate::workspace) use tracked::{
    current_stage_flagged, hours_in_effect, list_tracked, tracked_deadline, tracked_owner,
    StageKind, TrackedItem,
};
