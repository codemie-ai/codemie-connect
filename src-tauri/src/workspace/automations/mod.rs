//! Automations (DESIGN 6.6). `rules` holds the model and the pure decisions (validation,
//! schedule times, event matching); `engine` holds persistence, the job queue and the
//! operations; `context` builds what a run reads and `run` executes and delivers it.
pub(in crate::workspace) mod chats;
mod checks;
mod context;
mod coverage;
mod engine;
mod known;
mod mention;
mod rules;
mod run;

pub(in crate::workspace) use engine::hold_automation_sends;
pub use engine::ROUND_TICKS;
#[allow(unused_imports)] // consumed by the `automation_describe` AI builder op, task 4
pub(in crate::workspace) use known::KnownPerson;
pub(in crate::workspace) use mention::reply_html;
pub(in crate::workspace) use rules::{Mention, Outcome};
pub(in crate::workspace) use run::current_workflow_rule;
