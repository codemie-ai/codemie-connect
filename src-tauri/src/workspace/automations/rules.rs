//! Automations (DESIGN 6.6): the model, its validation, when a run is due and which new
//! messages or ended meetings start one. A due run is queued as an `automation_run` job.
use super::library::{self, LibraryEntry};
#[cfg(test)]
use super::patterns::PatternField;
use super::patterns::{all_hold, Matcher, PatternFilter, MAX_PATTERNS, MAX_PATTERN_CHARS};
use super::tracked::{self, Track};
use crate::workspace::models::*;
use crate::workspace::twin::triage::{matches_name_alias, relevance_text_for_message};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub const NAME_MAX: usize = 80;
pub const PROMPT_MAX: usize = 4000;
pub const COOLDOWN_SECS: i64 = 600;
pub const HOURLY_CAP: usize = 30;
pub const CATCH_UP_SECS: i64 = 12 * 3600;
/// How long a transcript that became ready still starts the automations held back from it:
/// time for a dozen of them, one per cooldown.
pub const TRANSCRIPT_OFFER_SECS: i64 = 2 * 3600;
/// How long `fired_source_at` and `seen_transcript_at` retain inactive entries before age pruning.
pub const TRACKING_RETENTION_SECS: i64 = 14 * 86_400;
/// After an unanswered wait ends, the message may still start the run for this long, so a
/// 15-second round or a short sleep that skips the exact minute does not miss it.
pub const UNANSWERED_GRACE_SECS: i64 = 3600;

/// How old an unanswered message may be and still start a run with a `mins`-minute wait:
/// 12 hours (CATCH_UP_SECS), or the wait plus the grace hour when that is longer.
pub fn unanswered_look_back(mins: u16) -> i64 {
    (i64::from(mins) * 60 + UNANSWERED_GRACE_SECS).max(CATCH_UP_SECS)
}
/// A scheduled time this recent, while Connect was open, is an ordinary run; later is missed.
pub use crate::workspace::schedules::ON_TIME_SECS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Automation {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// What it should do in the user's own words, as the setup screen shows it; nothing reads it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub trigger: Trigger,
    pub read: ReadSet,
    pub prompt: String,
    pub ai: Route,
    pub cap_usd: Option<f64>,
    pub deliver: Deliver,
    pub catch_up: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// When non-empty, the Decide step picks one of these per mail instead of today's single
    /// reply; the record's old reply fields (`writeReplyMode`, `postTarget`, `draftReply`,
    /// `report`) may not be set at the same time (`validate`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outcomes: Vec<Outcome>,
    /// Plugin checks the Decide step may consult, at most 3, unique, and allowed only when
    /// `outcomes` is non-empty (`validate`) (spec `2026-12-15-workflow-check-role` Design 3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckRef>,
    /// Library checks (inline, or a saved set by id), allowed only when `outcomes` is non-empty
    /// (`validate`); `library::resolve` expands the sets at run time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub library_checks: Vec<LibraryEntry>,
    /// The Track block: conversations this workflow matches become tracked items with
    /// stages. Allowed on mail, chat and channel message triggers only (`validate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Track>,
    /// Match by meaning: a message that passed the trigger's filters waits until the meaning
    /// judge has judged it against this. Mail, chat and channel triggers only (`validate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meaning: Option<Meaning>,
    /// The relevance step: a scheduled flow that reads chats or channels keeps only the posts
    /// that match this, stored on its run as `kept[]` (`relevance::validate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relevance: Option<Relevance>,
    /// A scheduled flow's composed briefing: ordered sections, each from a saved flow's items
    /// or one built-in read (`validate_briefing`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub briefing: Option<Briefing>,
}

/// `automation.briefing`: 1 to [`BRIEFING_SECTIONS_MAX`] sections, in the order shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Briefing {
    pub sections: Vec<Section>,
}
pub const DESCRIPTION_MAX: usize = 4_000;
pub const BRIEFING_SECTIONS_MAX: usize = 10;
pub const SECTION_TITLE_MAX: usize = 60;

/// One briefing section: a stable id, a title and where its items come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub id: String,
    pub title: String,
    pub source: SectionSource,
}

/// A section's source: the items of a saved flow (checked for shape only), or one read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SectionSource {
    Flow { flow: String },
    Read { read: BriefRead },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BriefRead {
    NeedsReply,
    TasksDue,
    Fyi,
    Chats,
}

/// `automation.relevance`: what matters in the chats and channels the flow reads, whether its
/// kept posts also show in the Inbox, and whether a kept post that needs an answer is tracked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Relevance {
    pub description: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inbox_fyi: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub track_needs_answer: bool,
}
pub const RELEVANCE_DESCRIPTION_MAX: usize = 1000;

/// `automation.meaning`: what a matching message is about, with up to
/// [`MEANING_EXAMPLES_MAX`] examples. Its version ([`super::meaning::version`]) is these two.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Meaning {
    pub description: String,
    pub examples: Vec<String>,
}
pub const MEANING_DESCRIPTION_MAX: usize = 500;
pub const MEANING_EXAMPLES_MAX: usize = 5;
pub const MEANING_EXAMPLE_MAX: usize = 500;

/// One plugin check the Decide step may consult for an outcome workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckRef {
    pub plugin: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Trigger {
    /// ISO weekdays (1 = Monday ... 7 = Sunday) and a local `HH:MM` in the settings time zone,
    /// with optional intra-day interval (`every_mins`) through `window_end`.
    #[serde(rename_all = "camelCase")]
    Schedule {
        days: Vec<u8>,
        time: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        every_mins: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window_end: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Event {
        event: EventKind,
        #[serde(default)]
        senders: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        channels: Vec<String>,
        /// Name rules: channels of the chosen teams whose name matches (`trigger.channelPatterns`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        channel_patterns: Vec<ChannelPattern>,
        #[serde(default)]
        keywords: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unanswered_mins: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_mins: Option<u16>,
        /// A message trigger's surface (`dm`, `group`, `channel` or `mail`, as the spec's
        /// 1:1 DM, Group Chat, Team Channel and Outlook), or `task_overdue`'s owner (`mine`,
        /// `theirs` or `delegated`). `None` is any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        /// A message trigger fires only for a message that @mentions the user or names them
        /// (the Twin's `mentionsMe` and its name aliases).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mention_or_name: bool,
        /// Narrows a mail trigger to messages addressed to one of the user's addresses
        /// (`to`) or also Cc (`to_or_cc`); valid only when `event` is `mail_from`.
        #[serde(default, skip_serializing_if = "RecipientFilter::is_default")]
        recipient_filter: RecipientFilter,
        /// Narrows keyword matching to the mail subject only; valid only when `event` is
        /// `mail_from`.
        #[serde(default, skip_serializing_if = "KeywordScope::is_default")]
        keyword_scope: KeywordScope,
        /// Regex filters on subject, body or sender, all of which must hold with the keywords
        /// (`trigger.patterns`); valid only on a mail, chat or channel trigger.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        patterns: Vec<PatternFilter>,
    },
    Manual,
}

/// How a channel name rule compares its text with a channel's name (case ignored, text literal).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternMatch {
    StartsWith,
    EndsWith,
    Contains,
    Is,
}

/// `trigger.channelPatterns[i]`: the channels of `teams` whose name matches `text`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelPattern {
    pub teams: Vec<String>,
    #[serde(rename = "match")]
    pub kind: PatternMatch,
    pub text: String,
}

/// One channel of the Teams channel catalog, as the selector resolves names against it.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogChannel {
    pub team_id: String,
    pub channel_id: String,
    pub name: String,
    /// The team's display name, for a saved `Team · #Channel` title.
    pub team_name: String,
}

/// Which Teams channels a trigger covers: its `channels` entries (exact `team:channel` picks,
/// team-only entries and plain channel names) and its name rules. The one place that compares
/// channel names, for run-time matching and the watched set.
#[derive(Debug, Clone, Copy)]
pub struct ChannelSelector<'a> {
    channels: &'a [String],
    patterns: &'a [ChannelPattern],
}

/// A `channels` entry without its optional `channel:` prefix.
fn channel_entry(entry: &str) -> &str {
    let e = entry.trim();
    e.strip_prefix("channel:").unwrap_or(e).trim()
}

impl ChannelPattern {
    fn names(&self, name: &str) -> bool {
        let name = name.trim().to_lowercase();
        let text = self.text.trim().to_lowercase();
        match self.kind {
            PatternMatch::StartsWith => name.starts_with(&text),
            PatternMatch::EndsWith => name.ends_with(&text),
            PatternMatch::Contains => name.contains(&text),
            PatternMatch::Is => name == text,
        }
    }
    fn in_team(&self, team: &str) -> bool {
        self.teams
            .iter()
            .any(|t| t.trim().eq_ignore_ascii_case(team.trim()))
    }
}

impl ChannelSelector<'_> {
    pub fn from_trigger(t: &Trigger) -> ChannelSelector<'_> {
        match t {
            Trigger::Event {
                channels,
                channel_patterns,
                ..
            } => ChannelSelector {
                channels,
                patterns: channel_patterns,
            },
            _ => ChannelSelector {
                channels: &[],
                patterns: &[],
            },
        }
    }

    /// Whether a post in `team`/`channel` named `name` (its message titled `title`) is one this
    /// trigger watches. With no entries and no name rules it covers every channel; with name
    /// rules only, only theirs.
    pub fn covers(&self, team: &str, channel: &str, name: &str, title: &str) -> bool {
        if self.channels.is_empty() && self.patterns.is_empty() {
            return true;
        }
        let team = team.trim().to_lowercase();
        let cref = format!("{team}:{}", channel.trim().to_lowercase());
        let name_l = name.trim().to_lowercase();
        let title_l = title.trim().to_lowercase();
        let by_entry = self.channels.iter().any(|entry| {
            let target = channel_entry(entry).to_lowercase();
            !target.is_empty()
                && (cref == target || team == target || name_l == target || title_l == target)
        });
        by_entry
            || self
                .patterns
                .iter()
                .any(|p| p.in_team(&team) && p.names(name))
    }

    /// Whether resolving needs the channel catalog: any name rule, plain name or team-only entry.
    pub fn needs_catalog(&self) -> bool {
        !self.patterns.is_empty()
            || self
                .channels
                .iter()
                .any(|e| !channel_entry(e).is_empty() && !channel_entry(e).contains(':'))
    }

    /// The `(team, channel)` pairs this trigger watches in `catalog`: exact picks first, then
    /// team-only entries, plain names and name rules, without duplicates. A plain name resolves
    /// only when exactly one catalogued channel has it, or exactly one within the picked teams.
    pub fn resolve(&self, catalog: &[CatalogChannel]) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut push = |pair: (String, String)| {
            if !out.contains(&pair) {
                out.push(pair);
            }
        };
        let picks: Vec<(String, String)> = self
            .channels
            .iter()
            .filter_map(|e| crate::workspace::graph::parse_channel_ref(channel_entry(e)))
            .collect();
        for p in &picks {
            push(p.clone());
        }
        let pair = |c: &CatalogChannel| (c.team_id.clone(), c.channel_id.clone());
        for entry in self.channels.iter().map(|e| channel_entry(e)) {
            if entry.is_empty() || entry.contains(':') {
                continue;
            }
            // A saved `Team · #Channel` title names the channel by team and channel name.
            if let Some((team_name, channel_name)) = entry.split_once(" · #") {
                let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
                catalog
                    .iter()
                    .filter(|c| same(&c.team_name, team_name) && same(&c.name, channel_name))
                    .for_each(|c| push(pair(c)));
                continue;
            }
            let team_channels: Vec<&CatalogChannel> = catalog
                .iter()
                .filter(|c| c.team_id.trim().eq_ignore_ascii_case(entry))
                .collect();
            if !team_channels.is_empty() {
                team_channels.into_iter().for_each(|c| push(pair(c)));
                continue;
            }
            let named: Vec<&CatalogChannel> = catalog
                .iter()
                .filter(|c| c.name.trim().to_lowercase() == entry.to_lowercase())
                .collect();
            let in_picked: Vec<&&CatalogChannel> = named
                .iter()
                .filter(|c| {
                    picks
                        .iter()
                        .any(|(t, _)| t.eq_ignore_ascii_case(c.team_id.trim()))
                })
                .collect();
            if named.len() == 1 {
                push(pair(named[0]));
            } else if in_picked.len() == 1 {
                push(pair(in_picked[0]));
            }
        }
        for p in self.patterns {
            catalog
                .iter()
                .filter(|c| p.in_team(&c.team_id) && p.names(&c.name))
                .for_each(|c| push(pair(c)));
        }
        out
    }
}

/// `trigger.recipientFilter`: which of the user's addresses must appear, and where, for a mail
/// trigger to fire. Valid only on a `mail_from` trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecipientFilter {
    #[default]
    Anywhere,
    To,
    ToOrCc,
}

impl RecipientFilter {
    fn is_default(&self) -> bool {
        matches!(self, RecipientFilter::Anywhere)
    }
}

/// `trigger.keywordScope`: what text a mail trigger's keywords match against. Valid only on a
/// `mail_from` trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum KeywordScope {
    #[default]
    SubjectAndBody,
    Subject,
}

impl KeywordScope {
    fn is_default(&self) -> bool {
        matches!(self, KeywordScope::SubjectAndBody)
    }
}

/// A stored `trigger.channels` entry: text, or a `{teamId, channelId}` object saved by older
/// versions, read as the `team:channel` pick it names.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawChannelEntry {
    Text(String),
    #[serde(rename_all = "camelCase")]
    Pair {
        team_id: String,
        channel_id: String,
    },
}

impl From<RawChannelEntry> for String {
    fn from(entry: RawChannelEntry) -> String {
        match entry {
            RawChannelEntry::Text(text) => text,
            RawChannelEntry::Pair {
                team_id,
                channel_id,
            } => format!("{team_id}:{channel_id}"),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RawTrigger {
    #[serde(rename_all = "camelCase")]
    Schedule {
        #[serde(default)]
        days: Vec<u8>,
        #[serde(default)]
        time: String,
        #[serde(default, alias = "every_mins")]
        every_mins: Option<u16>,
        #[serde(default, alias = "every_hours")]
        every_hours: Option<u16>,
        #[serde(default, alias = "window_end")]
        window_end: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Event {
        event: EventKind,
        #[serde(default)]
        senders: Vec<String>,
        #[serde(default)]
        channels: Vec<RawChannelEntry>,
        #[serde(default, alias = "channel_patterns")]
        channel_patterns: Vec<ChannelPattern>,
        #[serde(default)]
        keywords: Vec<String>,
        #[serde(default, alias = "unanswered_mins")]
        unanswered_mins: Option<u16>,
        #[serde(default, alias = "before_mins")]
        before_mins: Option<u16>,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default, alias = "mention_or_name")]
        mention_or_name: bool,
        #[serde(default, alias = "recipient_filter")]
        recipient_filter: RecipientFilter,
        #[serde(default, alias = "keyword_scope")]
        keyword_scope: KeywordScope,
        #[serde(default)]
        patterns: Vec<PatternFilter>,
    },
    Manual,
}

impl<'de> Deserialize<'de> for Trigger {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        match RawTrigger::deserialize(deserializer)? {
            RawTrigger::Schedule {
                days,
                time,
                every_mins,
                every_hours,
                window_end,
            } => Ok(Trigger::Schedule {
                days,
                time,
                every_mins: every_mins.or_else(|| every_hours.map(|h| h.saturating_mul(60))),
                window_end: window_end.filter(|s| !s.trim().is_empty()),
            }),
            RawTrigger::Event {
                event,
                senders,
                channels,
                channel_patterns,
                keywords,
                unanswered_mins,
                before_mins,
                scope,
                mention_or_name,
                recipient_filter,
                keyword_scope,
                patterns,
            } => Ok(Trigger::Event {
                event,
                senders,
                channels: channels.into_iter().map(String::from).collect(),
                channel_patterns,
                keywords,
                unanswered_mins,
                before_mins,
                scope: scope.filter(|s| !s.trim().is_empty()),
                mention_or_name,
                recipient_filter,
                keyword_scope,
                patterns,
            }),
            RawTrigger::Manual => Ok(Trigger::Manual),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    MailFrom,
    ChatFrom,
    ChannelMessage,
    Critical,
    MeetingSoon,
    MeetingEnded,
    MeetingTranscriptReady,
    MessageFlagged,
    TaskOverdue,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReadSet {
    pub calendar_today: bool,
    pub calendar_week: bool,
    pub calendar_prep: bool,
    pub needs_reply: bool,
    pub waiting: bool,
    pub overnight_messages: bool,
    pub trigger_conversation: bool,
    pub mail_from_sender_days: u8,
    pub commitments_notes: bool,
    pub tasks_due: bool,
    pub tasks_completed_days: u8,
    pub twin_activity: bool,
    pub knowledge_vault: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_ref_dirs: Vec<String>,
    /// Folders enabled Knowledge plugins grant, picked by the user, as canonical paths: the first
    /// is the run's folder, the rest its extra folders, all read-only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knowledge_folders: Vec<String>,
    /// Teams chats (chat ids) read in full for the period, from Microsoft as the run starts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<String>,
    /// Teams channels (exact `team:channel` refs) read in full for the period, with `chats`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<String>,
    /// How many days of `chats` and `channels` the run reads, 1 to 7 (0 reads one).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub chats_days: u8,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// At most this many chosen chats, read for at most this many days.
pub const MAX_CHATS: usize = 20;
pub const MAX_CHAT_DAYS: u8 = 7;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Deliver {
    pub report: bool,
    pub today: bool,
    pub notify: bool,
    pub draft_reply: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_reply_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_target: Option<String>,
    pub create_tasks: bool,
    pub stage_vault_note: bool,
}

/// The person an outcome's reply @mentions, named only here (never from the mail or the run).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mention {
    pub name: String,
    pub email: String,
}

/// One branch the Decide step may pick for a mail trigger, in place of today's single reply.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Outcome {
    /// Stable, so later steps (checks, the editor) can reference this outcome.
    pub id: String,
    pub name: String,
    /// What Decide matches this outcome against.
    pub when: String,
    pub reply_instruction: String,
    /// `ask_approval` or `auto_confident` (`validate`).
    pub send_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention: Option<Mention>,
    /// The outcome approves a request: it cannot send on its own (`validate`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approves_request: bool,
    /// Choosing the outcome adds a task that follows the tracked conversation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub add_task: bool,
    /// The Track stage the user's first own message at or after the approved reply's
    /// `replySentAt` moves the item to, in place of `onMyReply` (`tracked::apply_messages`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_to: Option<String>,
}

impl Default for Trigger {
    fn default() -> Self {
        Trigger::Schedule {
            days: Vec::new(),
            time: String::new(),
            every_mins: None,
            window_end: None,
        }
    }
}
impl Default for Automation {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            description: String::new(),
            trigger: Trigger::default(),
            read: ReadSet::default(),
            prompt: String::new(),
            ai: Route::default(),
            cap_usd: None,
            deliver: Deliver::default(),
            catch_up: false,
            template_id: None,
            category: None,
            outcomes: Vec::new(),
            checks: Vec::new(),
            library_checks: Vec::new(),
            track: None,
            meaning: None,
            relevance: None,
            briefing: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skip {
    pub automation_id: String,
    pub source_id: String,
    pub reason: String,
    pub at: i64,
}

/// Persisted as the `automation_state` record.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    /// False until the first sync round has been taken as the baseline.
    pub initialized: bool,
    /// The account whose cache `seen_messages` describes; another account starts a new baseline.
    pub connection_id: Option<String>,
    pub seen_messages: Vec<String>,
    #[serde(default)]
    pub seen_flagged: Vec<String>,
    #[serde(default)]
    pub transcripts_initialized: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen_transcripts: Vec<String>,
    /// Seen meeting transcripts mapped to when Connect first observed them ready (pruned by age).
    #[serde(default)]
    pub seen_transcript_at: BTreeMap<String, i64>,
    /// Transcripts that became ready in the last [`TRANSCRIPT_OFFER_SECS`], by meeting id, with
    /// when Connect saw them ready: each round offers them again, so an automation held back
    /// from one starts for it later.
    #[serde(default)]
    pub transcripts_ready_at: BTreeMap<String, i64>,
    pub last_meeting_check: Option<i64>,
    /// The latest scheduled time each schedule automation has been handled for.
    pub last_slot: BTreeMap<String, i64>,
    pub fired: BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fired_sources: Vec<String>,
    /// `(automation_id:source_id)` pairs mapped to last active/fired timestamp (pruned by age).
    #[serde(default)]
    pub fired_source_at: BTreeMap<String, i64>,
    pub runs: Vec<i64>,
    pub skipped: Vec<Skip>,
    /// Matched messages a flow has not started for yet, by flow id. A `Cooldown` entry is a
    /// workflow with outcomes held back by the cooldown, a run in progress or the hourly cap:
    /// each round offers it again. A `Meaning` entry waits for its meaning judgment, and a
    /// release puts it back into the sync round. Both go after [`TRACKING_RETENTION_SECS`].
    /// `Cooldown` entries are stored under the old `heldBack` key in its old shape, `Meaning`
    /// entries under `pending` ([`pending_wire`]).
    #[serde(flatten, with = "pending_wire")]
    pub pending: BTreeMap<String, Vec<Pending>>,
    /// For workflows with outcomes: the last event run per `(automation_id:conversation_key)`,
    /// so the cooldown holds back only the same conversation (pruned after the cooldown).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fired_conversation: BTreeMap<String, i64>,
    /// For workflows with outcomes: mails whose full text a run could not read, by
    /// `(automation_id:source_id)`, with when. Each gets one more run; a second unreadable run
    /// gives up (pruned after [`TRACKING_RETENTION_SECS`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unread_retry: BTreeMap<String, i64>,
    /// Meaning batches that failed, by flow id: the next batch waits 1, 5, then 15 minutes,
    /// and from the second failure on it is half the size (`meaning::plan`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meaning_retry: BTreeMap<String, MeaningRetry>,
    /// This hour's meaning judgments, for the hourly cap; pruning a judgment leaves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meaning_hour: Option<MeaningHour>,
    /// Automations with a queued or running run; filled from the job queue, never stored.
    #[serde(skip)]
    pub in_progress: BTreeSet<String>,
}

/// The stored shape of a `Cooldown` pending entry, under `heldBack` by `(flow_id:source_id)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldBack {
    /// When it was first held back.
    pub at: i64,
    /// Its conversation key, for the per-conversation cooldown.
    pub conversation: String,
    /// The flow id, written only when it holds a `:`: the key then cannot be split at its first
    /// `:`. An entry of a flow id without one keeps the old shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<String>,
}

/// A flow's failed meaning batches in a row and when the last one failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeaningRetry {
    pub failures: u32,
    pub at: i64,
}

/// How many meaning judgments were made in the clock hour starting at `hour`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeaningHour {
    pub hour: i64,
    pub used: usize,
}

/// Why a matched message waits in [`State::pending`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PendingReason {
    /// Held back by the cooldown, a run in progress or the hourly cap.
    Cooldown,
    /// Waiting for its meaning judgment.
    Meaning,
}

/// A matched message one flow has not started for yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub source_id: String,
    pub reason: PendingReason,
    /// When it started waiting.
    pub since: i64,
    /// The flow's meaning version it waits under; another version drops it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Its conversation key, for the per-conversation cooldown (empty: unknown).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub conversation: String,
}

/// [`State::pending`] on disk: `Cooldown` entries under `heldBack` exactly as before, `Meaning`
/// entries under `pending`, each key only when it has entries. An old State saves unchanged.
mod pending_wire {
    use super::{HeldBack, Pending, PendingReason};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    #[derive(Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    struct Wire {
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        held_back: BTreeMap<String, HeldBack>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        pending: BTreeMap<String, Vec<Pending>>,
    }

    pub fn serialize<S: Serializer>(
        pending: &BTreeMap<String, Vec<Pending>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        let mut wire = Wire::default();
        for (flow, entries) in pending {
            for p in entries {
                if p.reason == PendingReason::Cooldown {
                    wire.held_back.insert(
                        format!("{flow}:{}", p.source_id),
                        HeldBack {
                            at: p.since,
                            conversation: p.conversation.clone(),
                            flow: flow.contains(':').then(|| flow.clone()),
                        },
                    );
                } else {
                    wire.pending
                        .entry(flow.clone())
                        .or_default()
                        .push(p.clone());
                }
            }
        }
        wire.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<BTreeMap<String, Vec<Pending>>, D::Error> {
        let wire = Wire::deserialize(d)?;
        let mut out = wire.pending;
        for (key, h) in wire.held_back {
            let split = match &h.flow {
                Some(f) => key
                    .strip_prefix(f.as_str())
                    .and_then(|rest| rest.strip_prefix(':'))
                    .map(|source| (f.as_str(), source)),
                None => key.split_once(':'),
            };
            let Some((flow, source)) = split else {
                continue;
            };
            out.entry(flow.into()).or_default().push(Pending {
                source_id: source.into(),
                reason: PendingReason::Cooldown,
                since: h.at,
                version: None,
                conversation: h.conversation,
            });
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Default)]
pub struct MessageIn {
    pub id: String,
    pub channel: String,
    pub is_channel: bool,
    pub channel_ref: String,
    pub channel_name: String,
    pub from_address: String,
    /// The sender's Teams id (`fromId`); `None` for mail or when the record has none.
    pub from_id: Option<String>,
    pub from_name: String,
    pub title: String,
    pub text: String,
    /// The mail message's To addresses, lower-cased (empty for a non-mail message).
    pub to: Vec<String>,
    /// The mail message's Cc addresses, lower-cased (empty for a non-mail message).
    pub cc: Vec<String>,
    pub is_mine: bool,
    pub flagged: bool,
    pub at: i64,
    /// The conversation key (`prompts::conversation_key`); empty means the message is its
    /// own conversation.
    pub conversation: String,
    /// Where it arrived, as a trigger's `scope` names it: `dm`, `group`, `channel`, `mail`,
    /// or empty when the record does not say.
    pub surface: String,
    /// Teams says the message @mentions the user.
    pub mentions_me: bool,
    /// What a name match reads (the Twin's relevance text: subject and text).
    pub mention_text: String,
    /// The Teams message shows a picture.
    pub has_pictures: bool,
}
#[derive(Debug, Clone)]
pub struct MeetingIn {
    pub id: String,
    pub title: String,
}
#[derive(Debug, Clone)]
pub struct UpcomingMeetingIn {
    pub id: String,
    pub title: String,
    pub start: i64,
}
#[derive(Debug, Clone)]
pub struct TaskIn {
    pub id: String,
    pub text: String,
    pub is_mine: bool,
}

#[derive(Default)]
pub struct EventBatch<'a> {
    pub new_messages: &'a [MessageIn],
    pub unanswered_messages: &'a [MessageIn],
    pub newly_flagged: &'a [MessageIn],
    pub critical_ids: Option<&'a HashSet<String>>,
    pub upcoming_events: &'a [UpcomingMeetingIn],
    pub ended_meetings: &'a [MeetingIn],
    pub ready_transcripts: &'a [MeetingIn],
    pub overdue_tasks: &'a [TaskIn],
    /// The user's names for `mentionOrName` (Autopilot's aliases, first and display name).
    pub me_aliases: &'a [String],
    /// The signed-in account's own addresses (`graph::my_addresses`), for a mail trigger's
    /// `recipientFilter`. Empty (e.g. signed out) makes `To`/`ToOrCc` match nothing.
    pub me_addresses: &'a [String],
    /// Conversation keys whose tracked item does not end the round in a needs-us stage: a
    /// tracking flow drops their sources on every offer path (new, held back, unanswered).
    pub skip_conversations: Option<&'a HashSet<String>>,
    /// `flow_id:source_id` of the messages still waiting for their meaning judgment
    /// ([`State::waiting`]): that flow neither opens a tracked item nor runs for them.
    pub waiting: Option<&'a HashSet<String>>,
    /// Messages put back into this round from the pending set, each with the flows a judgment
    /// released it for: only those flows are offered it.
    pub released: Option<&'a HashMap<String, HashSet<String>>>,
}

impl EventBatch<'_> {
    /// Whether flow `flow` is offered message `source` in this batch.
    pub fn offers(&self, flow: &str, source: &str) -> bool {
        let waiting = self
            .waiting
            .is_some_and(|w| w.contains(&format!("{flow}:{source}")));
        let for_others = self
            .released
            .and_then(|r| r.get(source))
            .is_some_and(|flows| !flows.contains(flow));
        !waiting && !for_others
    }
    /// Whether flow `a` may take `source` in this batch: it is offered ([`Self::offers`]), and a
    /// flow that matches by meaning takes only a message a judgment released for it.
    pub fn admits(&self, a: &Automation, source: &str) -> bool {
        self.offers(&a.id, source) && (a.meaning.is_none() || self.released_for(&a.id, source))
    }
    /// Whether a judgment put `source` back into this batch for flow `flow`.
    pub fn released_for(&self, flow: &str, source: &str) -> bool {
        self.released
            .and_then(|r| r.get(source))
            .is_some_and(|flows| flows.contains(flow))
    }
    /// Whether `source` is a message put back from the pending set, not one new this round.
    pub fn is_released(&self, source: &str) -> bool {
        self.released.is_some_and(|r| r.contains_key(source))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Due {
    Now,
    CatchUp,
    No,
}

pub(super) fn invalid(message: impl Into<String>) -> WorkspaceError {
    WorkspaceError::new("validation", message)
}
/// A validation sentence about one field of the editor (`name`, `days`, `senders`, ...).
pub(super) fn invalid_at(field: &str, message: impl Into<String>) -> WorkspaceError {
    let mut e = invalid(message);
    e.field = Some(field.into());
    e
}

impl Automation {
    /// Trims and de-duplicates what the editor sends so matching and validation see clean values.
    pub fn normalize(&mut self) {
        self.name = self.name.trim().to_string();
        if let Some(m) = &mut self.meaning {
            m.description = m.description.trim().to_string();
            for e in &mut m.examples {
                *e = e.trim().to_string();
            }
        }
        self.prompt = self.prompt.trim().to_string();
        if let Some(t) = &mut self.track {
            t.normalize();
        }
        self.template_id = self
            .template_id
            .take()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.category = self
            .category
            .take()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());
        self.deliver.write_reply_mode = self
            .deliver
            .write_reply_mode
            .take()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.deliver.post_target = self
            .deliver
            .post_target
            .take()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.read.extra_ref_dirs = self
            .read
            .extra_ref_dirs
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let mut seen_folders = HashSet::new();
        self.read.knowledge_folders = std::mem::take(&mut self.read.knowledge_folders)
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| crate::workspace::twin::pack::canonical_folder(&s))
            .filter(|s| seen_folders.insert(s.clone()))
            .collect();
        let mut seen = HashSet::new();
        self.read.chats = std::mem::take(&mut self.read.chats)
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && seen.insert(s.clone()))
            .collect();
        let mut seen_channels = HashSet::new();
        self.read.channels = std::mem::take(&mut self.read.channels)
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && seen_channels.insert(s.clone()))
            .collect();
        if self.read.chats.is_empty() && self.read.channels.is_empty() {
            self.read.chats_days = 0;
        } else if self.read.chats_days == 0 {
            self.read.chats_days = 1;
        }
        match &mut self.trigger {
            Trigger::Schedule { window_end, .. } => {
                *window_end = window_end
                    .take()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
            Trigger::Event {
                senders,
                channels,
                channel_patterns,
                keywords,
                scope,
                patterns,
                ..
            } => {
                for f in patterns.iter_mut() {
                    f.pattern = f.pattern.trim().to_string();
                }
                for p in channel_patterns.iter_mut() {
                    p.text = p.text.trim().to_string();
                    p.teams = p
                        .teams
                        .iter()
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())
                        .collect();
                }
                for list in [senders, channels, keywords] {
                    let mut seen = HashSet::new();
                    *list = list
                        .iter()
                        .map(|v| v.trim().to_string())
                        .filter(|v| !v.is_empty() && seen.insert(v.to_lowercase()))
                        .collect();
                }
                *scope = scope
                    .take()
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty());
            }
            Trigger::Manual => {}
        }
        for o in &mut self.outcomes {
            o.id = o.id.trim().to_string();
            o.name = o.name.trim().to_string();
            o.when = o.when.trim().to_string();
            o.reply_instruction = o.reply_instruction.trim().to_string();
            o.send_mode = o.send_mode.trim().to_string();
            if let Some(m) = &mut o.mention {
                m.name = m.name.trim().to_string();
                m.email = m.email.trim().to_string();
            }
        }
    }
    /// Reply drafts and reply actions apply when a message started the run.
    pub fn replies_to_message(&self) -> bool {
        matches!(self.trigger, Trigger::Event { event, .. } if is_message_event(event))
    }
    /// Whether a run does anything with Claude: the prompt is set, or a delivery option or an
    /// outcome is. A flow that only tracks and marks has none and never starts a run.
    /// Whether the briefing has a Group chats section, the only part Claude writes.
    pub fn briefing_needs_claude(&self) -> bool {
        self.briefing.as_ref().is_some_and(|b| {
            b.sections.iter().any(|s| {
                matches!(
                    s.source,
                    SectionSource::Read {
                        read: BriefRead::Chats
                    }
                )
            })
        })
    }
    pub fn runs_claude(&self) -> bool {
        let d = &self.deliver;
        !self.prompt.trim().is_empty()
            || self.has_outcomes()
            || d.report
            || d.today
            || d.notify
            || d.draft_reply
            || d.write_reply_mode.is_some()
            || d.post_target.is_some()
            || d.create_tasks
            || d.stage_vault_note
    }
    /// The outcomes the Decide step may pick from; empty for a record with today's single reply.
    pub fn outcomes(&self) -> &[Outcome] {
        &self.outcomes
    }
    /// Whether this record uses outcomes instead of the implicit default outcome.
    pub fn has_outcomes(&self) -> bool {
        !self.outcomes.is_empty()
    }
    /// The send mode for `outcome_id`, or the implicit default outcome's mode (the record's
    /// `writeReplyMode`) when there are no outcomes. `None` when outcomes exist but `outcome_id`
    /// names none of them.
    pub fn send_mode_for(&self, outcome_id: Option<&str>) -> Option<&str> {
        if self.outcomes.is_empty() {
            return self.deliver.write_reply_mode.as_deref();
        }
        outcome_id
            .and_then(|id| self.outcomes.iter().find(|o| o.id == id))
            .map(|o| o.send_mode.as_str())
    }
}

/// The events a message starts.
fn is_message_event(event: EventKind) -> bool {
    matches!(
        event,
        EventKind::MailFrom
            | EventKind::ChatFrom
            | EventKind::ChannelMessage
            | EventKind::Critical
            | EventKind::MessageFlagged
    )
}

/// The `scope` values a trigger takes: where a message arrives (§5.4.1: `dm` is a 1:1 chat,
/// `group` a group or meeting chat, `channel` a team channel, `mail` Outlook), as far as its
/// event can see it, or whose overdue task it is.
fn scopes_for(event: EventKind) -> &'static [&'static str] {
    match event {
        EventKind::MailFrom => &["mail"],
        EventKind::ChatFrom => &["dm", "group"],
        EventKind::ChannelMessage => &["channel"],
        EventKind::Critical | EventKind::MessageFlagged => &["dm", "group", "channel", "mail"],
        EventKind::TaskOverdue => &["mine", "theirs", "delegated"],
        EventKind::MeetingSoon | EventKind::MeetingEnded | EventKind::MeetingTranscriptReady => &[],
    }
}

fn valid_time(time: &str) -> bool {
    let b = time.as_bytes();
    b.len() == 5 && b[2] == b':' && chrono::NaiveTime::parse_from_str(time, "%H:%M").is_ok()
}

fn valid_domain(domain: &str) -> bool {
    domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn valid_sender(entry: &str, allow_name: bool) -> bool {
    if let Some(domain) = entry.strip_prefix('@') {
        return valid_domain(domain);
    }
    if let Some((local, domain)) = entry.split_once('@') {
        return !local.is_empty() && !local.contains(char::is_whitespace) && valid_domain(domain);
    }
    if valid_domain(entry) {
        return true;
    }
    // A Teams chat message carries a display name rather than an address.
    allow_name && entry.chars().count() <= 100
}

/// One not-yet-resolved slot of a draft `validate_tolerating` may wave through: `field` names
/// the record field (`senders`, `outcomes`, `chats`, `checks`), `index` its position in that
/// list, and `part` the specific per-slot check within it (for example `mention`), when the
/// field has more than one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub field: String,
    pub index: Option<usize>,
    pub part: Option<String>,
}

/// An outcome id as Claude is shown it and must answer it: short, and nothing the prompt's
/// clean-up would change.
fn valid_outcome_id(id: &str) -> bool {
    (1..=80).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Whether `skip` waves through the check named `(field, index, part)`.
fn slot_skipped(skip: &[Slot], field: &str, index: usize, part: Option<&str>) -> bool {
    skip.iter()
        .any(|s| s.field == field && s.index == Some(index) && s.part.as_deref() == part)
}

/// `automation.meaning`: a new mail, chat or channel message trigger only, a description of 1 to
/// 500 characters and at most 5 non-empty examples.
fn validate_meaning(a: &Automation) -> Result<()> {
    let Some(m) = &a.meaning else {
        return Ok(());
    };
    let on_message = matches!(
        &a.trigger,
        Trigger::Event {
            event: EventKind::MailFrom | EventKind::ChatFrom | EventKind::ChannelMessage,
            unanswered_mins: None,
            ..
        }
    );
    if !on_message {
        return Err(invalid_at(
            "meaning",
            "Match by meaning works on a new mail, chat or channel message trigger only.",
        ));
    }
    let description = m.description.trim();
    if description.is_empty()
        || description.chars().count() > MEANING_DESCRIPTION_MAX
        || description.contains('\0')
    {
        return Err(invalid_at(
            "meaning.description",
            format!("Describe the meaning to match (up to {MEANING_DESCRIPTION_MAX} characters)."),
        ));
    }
    if m.examples.len() > MEANING_EXAMPLES_MAX
        || m.examples.iter().any(|e| {
            let e = e.trim();
            e.is_empty() || e.chars().count() > MEANING_EXAMPLE_MAX || e.contains('\0')
        })
    {
        return Err(invalid_at(
            "meaning.examples",
            format!(
                "Give up to {MEANING_EXAMPLES_MAX} examples, each up to {MEANING_EXAMPLE_MAX} characters."
            ),
        ));
    }
    Ok(())
}

/// `automation.briefing`: a scheduled flow, 1 to 10 sections with their own ids and titles of
/// 1 to 60 characters, flow ids of the usual shape (never looked up), and no read of its own
/// beyond Teams chats and channels (the section sources are its only reads).
fn validate_briefing(a: &Automation) -> Result<()> {
    let Some(b) = &a.briefing else {
        return Ok(());
    };
    if !matches!(a.trigger, Trigger::Schedule { .. }) {
        return Err(invalid_at(
            "briefing",
            "A briefing works on a scheduled flow.",
        ));
    }
    if !(1..=BRIEFING_SECTIONS_MAX).contains(&b.sections.len()) {
        return Err(invalid_at(
            "briefing.sections",
            format!("Add 1 to {BRIEFING_SECTIONS_MAX} sections to the briefing."),
        ));
    }
    let id_shape = |id: &str| {
        !id.is_empty()
            && id.len() <= 100
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    };
    let mut seen = HashSet::new();
    for (i, s) in b.sections.iter().enumerate() {
        if !id_shape(&s.id) || !seen.insert(s.id.as_str()) {
            return Err(invalid_at(
                &format!("briefing.sections[{i}].id"),
                "Each section needs its own id.",
            ));
        }
        let len = s.title.trim().chars().count();
        if !(1..=SECTION_TITLE_MAX).contains(&len) || s.title.contains('\0') {
            return Err(invalid_at(
                &format!("briefing.sections[{i}].title"),
                format!("Section titles are 1 to {SECTION_TITLE_MAX} characters."),
            ));
        }
        if let SectionSource::Flow { flow } = &s.source {
            if !id_shape(flow) {
                return Err(invalid_at(
                    &format!("briefing.sections[{i}].source"),
                    "Choose a flow for the section.",
                ));
            }
        }
    }
    let r = &a.read;
    let other = if r.calendar_today || r.calendar_week || r.calendar_prep {
        Some("read.calendar")
    } else if r.needs_reply {
        Some("read.needsReply")
    } else if r.waiting {
        Some("read.waiting")
    } else if r.overnight_messages {
        Some("read.overnightMessages")
    } else if r.trigger_conversation {
        Some("read.triggerConversation")
    } else if r.mail_from_sender_days > 0 {
        Some("read.mailFromSenderDays")
    } else if r.commitments_notes {
        Some("read.commitmentsNotes")
    } else if r.tasks_due {
        Some("read.tasksDue")
    } else if r.tasks_completed_days > 0 {
        Some("read.tasksCompletedDays")
    } else if r.twin_activity {
        Some("read.twinActivity")
    } else if reads_private_folders(a) {
        Some("read.knowledgeFolders")
    } else {
        None
    };
    if let Some(field) = other {
        return Err(invalid_at(
            field,
            "A briefing reads only through its sections. Remove this read.",
        ));
    }
    Ok(())
}

/// Whether the flow reads private folders (the old vault, reference folders or Knowledge folder
/// picks): such a flow never sends on its own. `validate` and the Describe rebuild both ask this.
pub fn reads_private_folders(a: &Automation) -> bool {
    a.read.knowledge_vault
        || !a.read.extra_ref_dirs.is_empty()
        || !a.read.knowledge_folders.is_empty()
}

pub fn validate(a: &Automation) -> Result<()> {
    validate_tolerating(a, &[])
}

/// `validate`, but the checks named in `skip` (a draft's known-unresolved slots) are waved
/// through instead of failing; every other rule still applies.
pub fn validate_tolerating(a: &Automation, skip: &[Slot]) -> Result<()> {
    let name = a.name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.contains('\0') {
        return Err(invalid_at(
            "name",
            format!("Give the automation a name (up to {NAME_MAX} characters)."),
        ));
    }
    let prompt = a.prompt.trim();
    if prompt.is_empty()
        && (a.runs_claude() || a.track.is_none())
        && !(a.briefing.is_some() && !a.briefing_needs_claude())
    {
        return Err(invalid_at(
            "prompt",
            "Write the instructions for the automation.",
        ));
    }
    if prompt.chars().count() > PROMPT_MAX || prompt.contains('\0') {
        return Err(invalid_at(
            "prompt",
            "Instructions can be up to 4,000 characters.",
        ));
    }
    if a.description.chars().count() > DESCRIPTION_MAX || a.description.contains('\0') {
        return Err(invalid_at(
            "description",
            "The description can be up to 4,000 characters.",
        ));
    }
    if let Some(cat) = &a.category {
        if !matches!(cat.as_str(), "daily" | "weekly" | "meeting" | "custom") {
            return Err(invalid_at(
                "category",
                "Choose daily, weekly, meeting, or custom for the category.",
            ));
        }
    }
    match &a.trigger {
        Trigger::Schedule {
            days,
            time,
            every_mins,
            window_end,
        } => {
            if days.is_empty() {
                return Err(invalid_at(
                    "days",
                    "Choose at least one day for the schedule.",
                ));
            }
            if days.iter().any(|d| !(1..=7).contains(d)) {
                return Err(invalid_at(
                    "days",
                    "Days run from Monday (1) to Sunday (7).",
                ));
            }
            if !valid_time(time) {
                return Err(invalid_at(
                    "time",
                    "Enter the time as HH:MM, for example 08:45.",
                ));
            }
            if let Some(mins) = every_mins {
                if !(15..=720).contains(mins) {
                    return Err(invalid_at(
                        "everyMins",
                        "Choose an interval between 15 and 720 minutes.",
                    ));
                }
            }
            if let Some(end) = window_end {
                if !valid_time(end) {
                    return Err(invalid_at(
                        "windowEnd",
                        "Enter the end time as HH:MM, for example 19:00.",
                    ));
                }
                let Ok(start_t) = chrono::NaiveTime::parse_from_str(time, "%H:%M") else {
                    return Err(invalid_at(
                        "time",
                        "Enter the time as HH:MM, for example 08:45.",
                    ));
                };
                let Ok(end_t) = chrono::NaiveTime::parse_from_str(end, "%H:%M") else {
                    return Err(invalid_at(
                        "windowEnd",
                        "Enter the end time as HH:MM, for example 19:00.",
                    ));
                };
                if end_t < start_t {
                    return Err(invalid_at(
                        "windowEnd",
                        "End time must be at or after the start time.",
                    ));
                }
            }
        }
        Trigger::Event {
            event,
            senders,
            channels,
            channel_patterns,
            keywords,
            unanswered_mins,
            before_mins,
            scope,
            mention_or_name,
            recipient_filter,
            keyword_scope,
            patterns,
        } => {
            let from_people = matches!(event, EventKind::MailFrom | EventKind::ChatFrom);
            // An empty list is waved through when its first slot is known to be unresolved.
            if from_people && senders.is_empty() && !slot_skipped(skip, "senders", 0, None) {
                return Err(invalid_at(
                    "senders",
                    "Add at least one sender or domain for this trigger.",
                ));
            }
            if senders.len() > 50 {
                return Err(invalid_at("senders", "Use up to 50 senders."));
            }
            for (i, s) in senders.iter().enumerate() {
                if slot_skipped(skip, "senders", i, None) {
                    continue;
                }
                match event {
                    // Teams records carry the sender's display name and no address, so only a
                    // name can ever match a Teams message.
                    EventKind::ChatFrom if s.contains('@') || valid_domain(s) => {
                        return Err(invalid_at(
                            "senders",
                            "Teams messages carry names, not addresses. Enter the name as Teams shows it, for example Ann Lee.",
                        ));
                    }
                    EventKind::ChatFrom if s.chars().count() > 100 => {
                        return Err(invalid_at(
                            "senders",
                            format!("\"{s}\" is longer than a name as Teams shows it."),
                        ));
                    }
                    EventKind::MailFrom if !valid_sender(s, false) => {
                        return Err(invalid_at(
                            "senders",
                            format!(
                                "\"{s}\" is not an email address or a domain such as epam.com."
                            ),
                        ));
                    }
                    EventKind::Critical | EventKind::ChannelMessage | EventKind::MessageFlagged
                        if !valid_sender(s, true) =>
                    {
                        return Err(invalid_at(
                            "senders",
                            format!(
                                "\"{s}\" is not an email address, a domain such as epam.com or a name as Teams shows it."
                            ),
                        ));
                    }
                    _ => {}
                }
            }
            if channels.len() > 50 || channels.iter().any(|c| c.chars().count() > 200) {
                return Err(invalid_at(
                    "channels",
                    "Use up to 50 channels of at most 200 characters.",
                ));
            }
            for (i, p) in channel_patterns.iter().enumerate() {
                if p.teams.iter().all(|t| t.trim().is_empty()) {
                    return Err(invalid_at(
                        &format!("trigger.channelPatterns[{i}].teams"),
                        "Choose at least one team for the channel name rule.",
                    ));
                }
                let len = p.text.trim().chars().count();
                if !(1..=100).contains(&len) || p.text.contains('\0') {
                    return Err(invalid_at(
                        &format!("trigger.channelPatterns[{i}].text"),
                        "Enter the channel name text, 1 to 100 characters.",
                    ));
                }
            }
            if keywords.len() > 20 || keywords.iter().any(|k| k.chars().count() > 60) {
                return Err(invalid_at(
                    "keywords",
                    "Use up to 20 keywords of at most 60 characters.",
                ));
            }
            // Waits stay within 12 hours; each one still has its grace hour after it ends
            // (`unanswered_look_back`).
            if let Some(mins) = unanswered_mins {
                if !(5..=720).contains(mins) {
                    return Err(invalid_at(
                        "unansweredMins",
                        "Choose an unanswered wait time between 5 and 720 minutes (12 hours).",
                    ));
                }
            }
            if let Some(mins) = before_mins {
                if !(1..=240).contains(mins) {
                    return Err(invalid_at(
                        "beforeMins",
                        "Choose a meeting lead time between 1 and 240 minutes.",
                    ));
                }
            }
            if let Some(sc) = scope {
                let allowed = scopes_for(*event);
                if !allowed.contains(&sc.as_str()) {
                    return Err(invalid_at(
                        "scope",
                        if allowed.is_empty() {
                            "This trigger has no scope to choose.".to_string()
                        } else {
                            format!("Choose the trigger's scope: {}.", allowed.join(", "))
                        },
                    ));
                }
            }
            if !patterns.is_empty() {
                if !matches!(
                    event,
                    EventKind::MailFrom | EventKind::ChatFrom | EventKind::ChannelMessage
                ) {
                    return Err(invalid_at(
                        "trigger.patterns",
                        "Pattern filters are only available on an email, chat or channel trigger.",
                    ));
                }
                if patterns.len() > MAX_PATTERNS {
                    return Err(invalid_at(
                        "trigger.patterns",
                        format!("Use up to {MAX_PATTERNS} pattern filters."),
                    ));
                }
                for (i, f) in patterns.iter().enumerate() {
                    let field = format!("trigger.patterns[{i}].pattern");
                    let len = f.pattern.trim().chars().count();
                    if !(1..=MAX_PATTERN_CHARS).contains(&len) {
                        return Err(invalid_at(
                            &field,
                            format!("Enter the pattern, 1 to {MAX_PATTERN_CHARS} characters."),
                        ));
                    }
                    if let Err(e) = Matcher::compile(&f.pattern) {
                        return Err(invalid_at(&field, e.message));
                    }
                }
            }
            if *mention_or_name && !is_message_event(*event) {
                return Err(invalid_at(
                    "mentionOrName",
                    "Only a message trigger can wait for an @mention or your name.",
                ));
            }
            if !matches!(event, EventKind::MailFrom)
                && (!recipient_filter.is_default() || !keyword_scope.is_default())
            {
                return Err(invalid_at(
                    if recipient_filter.is_default() {
                        "keywordScope"
                    } else {
                        "recipientFilter"
                    },
                    "Recipient filter and keyword scope are only available on an email trigger.",
                ));
            }
        }
        Trigger::Manual => {}
    }
    tracked::validate(a)?;
    validate_meaning(a)?;
    super::relevance::validate(a)?;
    validate_briefing(a)?;
    let channel_flow = !a.read.channels.is_empty()
        || matches!(&a.trigger, Trigger::Event { channel_patterns, .. } if !channel_patterns.is_empty());
    if channel_flow {
        if a.deliver.write_reply_mode.as_deref() == Some("auto_confident") {
            return Err(invalid_at(
                "deliver.writeReplyMode",
                "A flow that involves channels cannot send replies on its own. Choose ask_approval or draft_only.",
            ));
        }
        for (i, o) in a.outcomes().iter().enumerate() {
            if !matches!(o.send_mode.as_str(), "ask_approval" | "draft_only") {
                return Err(invalid_at(
                    &format!("outcomes[{i}].sendMode"),
                    "A flow that involves channels must ask for approval or only draft the reply.",
                ));
            }
        }
    }
    if a.has_outcomes() {
        if a.deliver.write_reply_mode.is_some()
            || a.deliver.post_target.is_some()
            || a.deliver.draft_reply
            || a.deliver.report
        {
            return Err(invalid_at(
                "outcomes.0",
                "An automation with outcomes cannot also use reply mode, post target, draft reply, or report.",
            ));
        }
        let mail = matches!(
            &a.trigger,
            Trigger::Event {
                event: EventKind::MailFrom,
                ..
            }
        );
        if !mail {
            return Err(invalid_at(
                "outcomes",
                "Outcomes need an email trigger, because their reply answers the mail.",
            ));
        }
        let mut seen_ids = HashSet::new();
        for (i, o) in a.outcomes().iter().enumerate() {
            // "none" is how a run says that no outcome was chosen.
            if !valid_outcome_id(&o.id) || o.id == "none" {
                return Err(invalid_at(
                    &format!("outcomes.{i}"),
                    "An outcome's id is 1 to 80 letters, digits, \"-\" or \"_\", and not \"none\".",
                ));
            }
            for (part, value, message) in [
                ("name", &o.name, "Give the outcome a name."),
                ("when", &o.when, "Say when the outcome applies."),
                (
                    "reply",
                    &o.reply_instruction,
                    "Say what the outcome's reply should say.",
                ),
            ] {
                if value.trim().is_empty() && !slot_skipped(skip, "outcomes", i, Some(part)) {
                    return Err(invalid_at(&format!("outcomes[{i}].{part}"), message));
                }
            }
            if !seen_ids.insert(o.id.as_str()) {
                return Err(invalid_at(
                    &format!("outcomes.{i}"),
                    format!("Outcome id \"{}\" is used more than once.", o.id),
                ));
            }
            if !matches!(o.send_mode.as_str(), "ask_approval" | "auto_confident") {
                return Err(invalid_at(
                    &format!("outcomes[{i}].sendMode"),
                    "Choose ask_approval or auto_confident for the outcome's send mode.",
                ));
            }
            if o.send_mode == "auto_confident" {
                let why = if o.approves_request {
                    Some("An outcome that approves a request cannot send on its own.")
                } else if reads_private_folders(a) {
                    Some("A flow that reads the knowledge vault, Knowledge folders or reference folders cannot send on its own.")
                } else {
                    None
                };
                if let Some(why) = why {
                    return Err(invalid_at(&format!("outcomes[{i}].sendMode"), why));
                }
            }
            if let Some(stage) = &o.move_to {
                let why = match &a.track {
                    None => Some("Moving the item needs the Track step.".to_string()),
                    Some(t) if !t.stages.iter().any(|s| &s.id == stage) => Some(format!(
                        "\"{stage}\" is not a stage of this flow's Track step."
                    )),
                    Some(_) => None,
                };
                if let Some(why) = why {
                    return Err(invalid_at(&format!("outcomes[{i}].moveTo"), why));
                }
            }
            if o.add_task && a.track.is_none() {
                return Err(invalid_at(
                    &format!("outcomes[{i}].addTask"),
                    "Adding a task needs the Track step, because the tracked item completes it.",
                ));
            }
            if !slot_skipped(skip, "outcomes", i, Some("mention")) {
                if let Some(m) = &o.mention {
                    if crate::workspace::actions::address(&m.email).is_err() {
                        return Err(invalid_at(
                            &format!("outcomes.{i}"),
                            format!(
                                "\"{}\" is not a valid email address for the outcome's mention.",
                                m.email
                            ),
                        ));
                    }
                    // The reply's "@name" becomes the mention: a bare "@" would match any address.
                    if m.name.trim().is_empty() {
                        return Err(invalid_at(
                            &format!("outcomes.{i}"),
                            "The outcome's mention needs the person's name.",
                        ));
                    }
                }
            }
        }
    }
    if !a.checks.is_empty() && !a.has_outcomes() {
        return Err(invalid_at(
            "checks",
            "Checks are only available on a workflow with outcomes.",
        ));
    }
    if a.checks.len() > 3 {
        return Err(invalid_at("checks", "Choose at most 3 checks."));
    }
    {
        let mut seen_checks = HashSet::new();
        let mut seen_ids = HashSet::new();
        for (i, c) in a.checks.iter().enumerate() {
            if slot_skipped(skip, "checks", i, None) {
                continue;
            }
            if !seen_checks.insert((c.plugin.as_str(), c.id.as_str())) {
                return Err(invalid_at(
                    "checks",
                    format!("Check \"{}:{}\" is used more than once.", c.plugin, c.id),
                ));
            }
            // The extract run and the Call step key a check's value by its id alone.
            if !seen_ids.insert(c.id.as_str()) {
                return Err(invalid_at(
                    "checks",
                    format!(
                        "Two plugins offer a check called \"{}\": choose only one of them.",
                        c.id
                    ),
                ));
            }
        }
    }
    if !a.library_checks.is_empty() && !a.has_outcomes() {
        return Err(invalid_at(
            "libraryChecks",
            "Checks are only available on a workflow with outcomes.",
        ));
    }
    {
        // Ids are unique across the plugin checks and the inline library checks; a set's
        // checks are compared on save, where the sets can be read (`library::validate_saved`).
        let mut seen_ids: HashSet<&str> = a.checks.iter().map(|c| c.id.as_str()).collect();
        for (i, entry) in a.library_checks.iter().enumerate() {
            match entry {
                LibraryEntry::Set { set } => {
                    if set.trim().is_empty() {
                        return Err(invalid_at(
                            &format!("libraryChecks[{i}].set"),
                            "Choose a check set.",
                        ));
                    }
                }
                LibraryEntry::Check(c) => {
                    library::validate_check(i, c)?;
                    if !seen_ids.insert(c.id.as_str()) {
                        return Err(invalid_at(
                            &format!("libraryChecks[{i}].id"),
                            format!("Two checks are called \"{}\": give each its own id.", c.id),
                        ));
                    }
                }
            }
        }
    }
    if a.deliver.draft_reply && !a.replies_to_message() {
        return Err(invalid_at(
            "deliver",
            "Reply drafts are only available when the trigger is an email or a chat message.",
        ));
    }
    if let Some(mode) = &a.deliver.write_reply_mode {
        if !matches!(
            mode.as_str(),
            "auto_confident" | "ask_approval" | "draft_only"
        ) {
            return Err(invalid_at(
                "deliver",
                "Choose auto_confident, ask_approval, or draft_only for reply actions.",
            ));
        }
        if !a.replies_to_message() && a.deliver.post_target.is_none() {
            return Err(invalid_at(
                "deliver",
                "Reply actions are only available when the trigger is a message.",
            ));
        }
    }
    if a.deliver.create_tasks && !a.deliver.report {
        return Err(invalid_at(
            "deliver",
            "Tasks are made from a report's suggested tasks. Turn on the report to create tasks.",
        ));
    }
    if let Some(target) = &a.deliver.post_target {
        if target.chars().count() > 500 || target.contains('\0') {
            return Err(invalid_at(
                "postTarget",
                "Choose a valid chat or channel target.",
            ));
        }
        // The run posts where the target says; one it could not read fails here, not at run time.
        if let Err(e) = super::run::parse_post_target_surface(target, 0) {
            return Err(invalid_at("postTarget", e.message));
        }
    }
    if a.read.mail_from_sender_days > 30 {
        return Err(invalid_at(
            "read",
            "Read the sender's mail from the last 1 to 30 days.",
        ));
    }
    if a.read.tasks_completed_days > 90 {
        return Err(invalid_at(
            "read",
            "Read completed tasks from the last 1 to 90 days.",
        ));
    }
    if a.read.extra_ref_dirs.len() + a.read.knowledge_folders.len() > 20 {
        let field = if a.read.knowledge_folders.is_empty() {
            "read"
        } else {
            "read.knowledgeFolders"
        };
        return Err(invalid_at(
            field,
            "Attach at most 20 Knowledge and reference folders.",
        ));
    }
    if a.read.chats.len() + a.read.channels.len() > MAX_CHATS {
        let field = if a.read.channels.is_empty() {
            "read"
        } else {
            "read.channels"
        };
        return Err(invalid_at(
            field,
            "Choose at most 20 Teams chats and channels to read.",
        ));
    }
    for (i, c) in a.read.channels.iter().enumerate() {
        if slot_skipped(skip, "channels", i, None) {
            continue;
        }
        if c.chars().count() > 400 || crate::workspace::graph::parse_channel_ref(c).is_none() {
            return Err(invalid_at(
                &format!("read.channels[{i}]"),
                "Choose the Teams channels from the list.",
            ));
        }
    }
    // A chat id is one path segment of Microsoft's chat URL.
    for (i, id) in a.read.chats.iter().enumerate() {
        if slot_skipped(skip, "chats", i, None) {
            continue;
        }
        if id.chars().count() > 300 || id.contains(['/', '\\', '?', '#', '\0']) || id.contains("..")
        {
            return Err(invalid_at("read", "Choose the Teams chats from the list."));
        }
    }
    if a.read.chats_days > MAX_CHAT_DAYS {
        return Err(invalid_at(
            "read",
            "Read the chosen chats from the last 1 to 7 days.",
        ));
    }
    if let Some(cap) = a.cap_usd {
        if !(0.01..=100.0).contains(&cap) {
            return Err(invalid_at(
                "capUsd",
                "The cost cap must be between 0.01 and 100 US dollars.",
            ));
        }
    }
    Ok(())
}

/// The next scheduled time after `after` (unix seconds) in the zone; `None` for event/manual
/// automations or an unusable zone or time.
pub fn next_run(a: &Automation, after: i64, zone: &str) -> Option<i64> {
    let Trigger::Schedule {
        days,
        time,
        every_mins,
        window_end,
    } = &a.trigger
    else {
        return None;
    };
    if let Some(mins) = every_mins {
        let end = window_end.as_deref().unwrap_or("23:59");
        crate::workspace::schedules::next_interval_occurrence(zone, time, end, *mins, days, after)
            .ok()
    } else {
        crate::workspace::schedules::next_occurrence_on(zone, time, days, after).ok()
    }
}

/// The latest scheduled time in `(last_run, now]`; several missed times collapse into it.
/// Looks back at most three days.
pub fn latest_slot(a: &Automation, last_run: i64, now: i64, zone: &str) -> Option<i64> {
    if let Trigger::Schedule {
        days,
        time,
        every_mins: Some(mins),
        window_end,
    } = &a.trigger
    {
        let end = window_end.as_deref().unwrap_or("23:59");
        return crate::workspace::schedules::due_interval_slot(
            zone,
            days,
            time,
            end,
            *mins,
            Some(last_run),
            now,
        )
        .ok()
        .flatten()
        .map(|(slot, _)| slot);
    }
    let mut cursor = last_run.max(now - 3 * 86400);
    let mut latest = None;
    for _ in 0..16 {
        match next_run(a, cursor, zone) {
            Some(t) if t <= now => {
                latest = Some(t);
                cursor = t;
            }
            _ => break,
        }
    }
    latest
}

/// `last_run` is the latest scheduled time already handled (or when the automation was
/// enabled). A time that came while Connect was open is `Now`; one that came while it was
/// closed (or the computer slept through it) is `CatchUp` when allowed and at most 12 hours
/// old. The caller records the slot it acted on, so a second call can never ask for another
/// catch-up. Fixed times and intervals follow this one rule; [`latest_slot`] coalesces the
/// interval slots missed in a sleep into the latest one.
pub fn due(a: &Automation, last_run: i64, now: i64, zone: &str, app_started_at: i64) -> Due {
    let Some(slot) = latest_slot(a, last_run, now, zone) else {
        return Due::No;
    };
    if slot >= app_started_at && now - slot <= ON_TIME_SECS {
        Due::Now
    } else if a.catch_up && now - slot <= CATCH_UP_SECS {
        Due::CatchUp
    } else {
        Due::No
    }
}

impl State {
    /// Takes `connection_id` as the account the cache belongs to. A different account's cache
    /// is all new to Connect, so it becomes the baseline again instead of a backlog of runs.
    pub fn follow_account(&mut self, connection_id: &str) {
        if self.connection_id.as_deref() != Some(connection_id) {
            self.initialized = false;
            self.seen_messages.clear();
            self.seen_flagged.clear();
            self.transcripts_initialized = false;
            self.seen_transcripts.clear();
            self.seen_transcript_at.clear();
            self.transcripts_ready_at.clear();
            self.pending.clear();
            self.connection_id = Some(connection_id.into());
        }
    }
    /// Why a run must not start now, if it must not.
    pub fn refusal(&self, id: &str, event: bool, now: i64) -> Option<&'static str> {
        let cooling = event && self.fired.get(id).is_some_and(|t| now - t < COOLDOWN_SECS);
        self.refusal_with(id, cooling, now)
    }
    /// [`Self::refusal`] for an event run of a workflow with outcomes: the cooldown holds back
    /// only the same conversation.
    fn conversation_refusal(&self, id: &str, conversation: &str, now: i64) -> Option<&'static str> {
        let cooling = self
            .fired_conversation
            .get(&format!("{id}:{conversation}"))
            .is_some_and(|t| now - t < COOLDOWN_SECS);
        self.refusal_with(id, cooling, now)
    }
    fn refusal_with(&self, id: &str, cooling: bool, now: i64) -> Option<&'static str> {
        if self.in_progress.contains(id) {
            Some("An earlier run of this automation is still in progress.")
        } else if cooling {
            Some("This automation already ran in the last 10 minutes.")
        } else if self.runs.iter().filter(|t| now - **t < 3600).count() >= HOURLY_CAP {
            Some("Connect already started 30 automation runs this hour.")
        } else {
            None
        }
    }
    pub fn started(&mut self, id: &str, now: i64) {
        self.runs.retain(|t| now - *t < 3600);
        self.runs.push(now);
        self.fired.insert(id.into(), now);
        self.in_progress.insert(id.into());
    }
    /// Drops everything remembered about a deleted automation.
    pub fn forget(&mut self, id: &str) {
        self.last_slot.remove(id);
        self.fired.remove(id);
        self.in_progress.remove(id);
        let prefix = format!("{id}:");
        self.fired_sources.retain(|k| !k.starts_with(&prefix));
        self.fired_source_at.retain(|k, _| !k.starts_with(&prefix));
        self.pending.remove(id);
        self.meaning_retry.remove(id);
        self.fired_conversation
            .retain(|k, _| !k.starts_with(&prefix));
        self.unread_retry.retain(|k, _| !k.starts_with(&prefix));
        self.skipped.retain(|s| s.automation_id != id);
    }
    pub fn skip(&mut self, id: &str, source: &str, reason: &str, now: i64) {
        self.skipped.push(Skip {
            automation_id: id.into(),
            source_id: source.into(),
            reason: reason.into(),
            at: now,
        });
        if self.skipped.len() > 100 {
            self.skipped.remove(0);
        }
    }
    fn has_fired_source(&self, key: &str) -> bool {
        self.fired_source_at.contains_key(key) || self.fired_sources.iter().any(|k| k == key)
    }
    fn remember_source(&mut self, key: String, now: i64) {
        self.fired_source_at.insert(key, now);
    }
    /// Migrates legacy `fired_sources`, refreshes timestamps for still-active state-derived
    /// sources (such as open overdue tasks so they never re-fire), and prunes expired entries.
    pub fn prune_fired_sources(&mut self, active_sources: &HashSet<&str>, now: i64) {
        for legacy in self.fired_sources.drain(..) {
            self.fired_source_at.entry(legacy).or_insert(now);
        }
        for (key, at) in &mut self.fired_source_at {
            if let Some((_, src)) = key.split_once(':') {
                if active_sources.contains(src) && now > *at {
                    *at = now;
                }
            }
        }
        self.fired_source_at
            .retain(|_, at| now - *at <= TRACKING_RETENTION_SECS);
        self.retain_pending(|_, p| now - p.since <= TRACKING_RETENTION_SECS);
        self.fired_conversation
            .retain(|_, at| now - *at < COOLDOWN_SECS);
        self.unread_retry
            .retain(|_, at| now - *at <= TRACKING_RETENTION_SECS);
    }
    /// A run of workflow `id` could not read the full text of mail `source`. The first time it
    /// is held back to be offered again on the next round (its conversation's cooldown lifted,
    /// since nothing was decided) and `true`; the second time `false`: it is given up.
    pub fn offer_unread_again(
        &mut self,
        id: &str,
        source: &str,
        conversation: &str,
        now: i64,
    ) -> bool {
        let key = format!("{id}:{source}");
        if self.unread_retry.contains_key(&key) {
            return false;
        }
        self.unread_retry.insert(key.clone(), now);
        self.fired_source_at.remove(&key);
        self.fired_sources.retain(|k| *k != key);
        self.fired_conversation
            .remove(&format!("{id}:{conversation}"));
        self.hold(id, source, conversation, now);
        true
    }
    /// The job key of the event run of `id` for `source`. The one more run of an unreadable
    /// mail gets its own, since the first run's job keeps the plain key.
    pub fn run_key(&self, id: &str, source: &str) -> String {
        let key = format!("automation:{id}:event:{source}");
        if self.unread_retry.contains_key(&format!("{id}:{source}")) {
            format!("{key}:retry")
        } else {
            key
        }
    }
    /// Starts the event run of a workflow with outcomes for `source` in `conversation`: the
    /// source is run (never offered again) and the conversation cools down.
    fn started_in_conversation(&mut self, id: &str, key: String, conversation: &str, now: i64) {
        self.unhold(id, &key[id.len() + 1..]);
        self.remember_source(key, now);
        self.fired_conversation
            .insert(format!("{id}:{conversation}"), now);
        self.started(id, now);
    }
    /// The pending entry of flow `id` for `source`, of either reason.
    pub(super) fn pending_of(&self, id: &str, source: &str) -> Option<&Pending> {
        self.pending.get(id)?.iter().find(|p| p.source_id == source)
    }
    /// Holds `source` back for flow `id` (reason `Cooldown`), replacing what it waited for.
    fn hold(&mut self, id: &str, source: &str, conversation: &str, now: i64) {
        self.unhold(id, source);
        self.pending.entry(id.into()).or_default().push(Pending {
            source_id: source.into(),
            reason: PendingReason::Cooldown,
            since: now,
            version: None,
            conversation: conversation.into(),
        });
    }
    fn unhold(&mut self, id: &str, source: &str) {
        self.retain_pending(|flow, p| !(flow == id && p.source_id == source));
    }
    fn retain_pending(&mut self, mut keep: impl FnMut(&str, &Pending) -> bool) {
        for (flow, entries) in &mut self.pending {
            entries.retain(|p| keep(flow, p));
        }
        self.pending.retain(|_, entries| !entries.is_empty());
    }
    /// Whether some entry is held back by the cooldown, so a round without new messages offers it.
    pub fn has_held_back(&self) -> bool {
        self.pending
            .values()
            .flatten()
            .any(|p| p.reason == PendingReason::Cooldown)
    }
    /// The `(flow_id, source_id)` of the `Meaning` entries a judgment released as a match
    /// (`judged(flow_id, source_id) == Some(true)`), oldest first. Changes nothing.
    pub fn released(&self, judged: &dyn Fn(&str, &str) -> Option<bool>) -> Vec<(String, String)> {
        let mut out: Vec<(i64, String, String)> = self
            .pending
            .iter()
            .flat_map(|(flow, entries)| entries.iter().map(move |p| (flow, p)))
            .filter(|(flow, p)| {
                p.reason == PendingReason::Meaning && judged(flow, &p.source_id) == Some(true)
            })
            .map(|(flow, p)| (p.since, flow.clone(), p.source_id.clone()))
            .collect();
        out.sort();
        out.into_iter().map(|(_, f, s)| (f, s)).collect()
    }
    /// Takes the judged `Meaning` entries out: a `Some(true)` is returned (see [`Self::released`])
    /// for the round to offer again, a `Some(false)` is dropped, a `None` keeps waiting.
    pub fn settle_judged(
        &mut self,
        judged: &dyn Fn(&str, &str) -> Option<bool>,
    ) -> Vec<(String, String)> {
        let out = self.released(judged);
        self.retain_pending(|flow, p| {
            p.reason != PendingReason::Meaning || judged(flow, &p.source_id).is_none()
        });
        out
    }
    /// `flow_id:source_id` of the `Meaning` entries still waiting ([`EventBatch::waiting`]).
    pub fn waiting(&self) -> HashSet<String> {
        self.pending
            .iter()
            .flat_map(|(flow, entries)| {
                entries
                    .iter()
                    .filter(|p| p.reason == PendingReason::Meaning)
                    .map(move |p| format!("{flow}:{}", p.source_id))
            })
            .collect()
    }
    /// Drops the pending entries whose flow is gone, and the `Meaning` entries whose message
    /// left the cache (`cached`), whose flow is switched off or whose version is not the flow's
    /// current meaning version (`version_of`). A `Cooldown` entry is kept as the old `heldBack`
    /// was: only the retention, a delete and another account drop it. Returns `(flow, source)`
    /// of each entry dropped.
    pub fn prune_pending(
        &mut self,
        flows: &[Automation],
        version_of: &dyn Fn(&Automation) -> Option<String>,
        cached: &HashSet<String>,
    ) -> Vec<(String, String)> {
        let mut dropped = Vec::new();
        self.retain_pending(|flow, p| {
            let keep = match flows.iter().find(|a| a.id == flow) {
                None => false,
                Some(_) if p.reason == PendingReason::Cooldown => true,
                Some(a) => a.enabled && cached.contains(&p.source_id) && p.version == version_of(a),
            };
            if !keep {
                dropped.push((flow.to_string(), p.source_id.clone()));
            }
            keep
        });
        dropped
    }
    /// Migrates legacy `seen_transcripts` and prunes entries older than [`TRACKING_RETENTION_SECS`].
    pub fn prune_seen_transcripts(&mut self, now: i64) {
        for legacy in self.seen_transcripts.drain(..) {
            self.seen_transcript_at.entry(legacy).or_insert(now);
        }
        self.seen_transcript_at
            .retain(|_, at| now - *at <= TRACKING_RETENTION_SECS);
    }
}

fn words(text: &str) -> String {
    let mut out = String::from(" ");
    for w in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        out.push_str(w);
        out.push(' ');
    }
    out
}

/// Case-insensitive whole-word match of any keyword; no keywords matches everything.
pub(super) fn keywords_match(keywords: &[String], text: &str) -> bool {
    if keywords.is_empty() {
        return true;
    }
    let hay = words(text);
    keywords.iter().any(|k| {
        let k = words(k);
        !k.trim().is_empty() && hay.contains(&k)
    })
}

/// Whether `m` @mentions the user or names them (`aliases`): the `mention_or_name` filter and
/// the Track step's `mentionsAtOnce` switch.
pub fn mentions_me(m: &MessageIn, aliases: &[String]) -> bool {
    m.mentions_me || matches_name_alias(&m.mention_text, aliases)
}

fn sender_matches(senders: &[String], m: &MessageIn, chat: bool) -> bool {
    let address = m.from_address.trim().to_lowercase();
    let domain = address.rsplit_once('@').map(|(_, d)| d).unwrap_or("");
    senders.iter().any(|entry| {
        let entry = entry.trim().to_lowercase();
        if let Some(d) = entry.strip_prefix('@') {
            domain == d || domain.ends_with(&format!(".{d}"))
        } else if entry.contains('@') {
            address == entry
        } else if entry.contains('.') && !entry.contains(' ') {
            domain == entry || domain.ends_with(&format!(".{entry}"))
        } else {
            chat && !m.from_name.is_empty() && m.from_name.trim().to_lowercase() == entry
        }
    })
}

/// Whether any of `addresses` is one of `me`, compared as lower-cased sets.
fn any_address_in(addresses: &[String], me: &[String]) -> bool {
    addresses.iter().any(|a| {
        let a = a.trim().to_lowercase();
        me.iter().any(|m| m.trim().to_lowercase() == a)
    })
}

/// Whether a mail message satisfies `trigger.recipientFilter`: `anywhere` always does; `to`
/// needs one of `me` in To; `to_or_cc` also accepts Cc. Empty `me` makes `to`/`to_or_cc` match
/// nothing (spec Behaviour 1).
fn recipient_matches(filter: RecipientFilter, m: &MessageIn, me: &[String]) -> bool {
    match filter {
        RecipientFilter::Anywhere => true,
        RecipientFilter::To => any_address_in(&m.to, me),
        RecipientFilter::ToOrCc => any_address_in(&m.to, me) || any_address_in(&m.cc, me),
    }
}

#[allow(clippy::too_many_arguments)]
fn message_matches(
    event: EventKind,
    senders: &[String],
    any_sender: bool,
    channels: &ChannelSelector,
    keywords: &[String],
    recipient_filter: RecipientFilter,
    keyword_scope: KeywordScope,
    patterns: &[PatternFilter],
    me: &[String],
    m: &MessageIn,
    critical: &HashSet<String>,
) -> bool {
    if m.is_mine {
        return false;
    }
    let kind_ok = match event {
        EventKind::MailFrom => {
            !m.is_channel && m.channel == "mail" && sender_matches(senders, m, false)
        }
        EventKind::ChatFrom => {
            !m.is_channel && m.channel == "chat" && (any_sender || sender_matches(senders, m, true))
        }
        EventKind::ChannelMessage => {
            m.is_channel
                && {
                    let (team, chan) = m.channel_ref.split_once(':').unwrap_or(("", ""));
                    channels.covers(team, chan, &m.channel_name, &m.title)
                }
                && (senders.is_empty() || sender_matches(senders, m, true))
        }
        // A name in "Only from" matches Teams items by display name; mail is matched by address.
        EventKind::Critical => {
            critical.contains(&m.id)
                && (senders.is_empty() || sender_matches(senders, m, m.channel == "chat"))
        }
        EventKind::MessageFlagged => {
            m.flagged && (senders.is_empty() || sender_matches(senders, m, m.channel == "chat"))
        }
        EventKind::MeetingSoon
        | EventKind::MeetingEnded
        | EventKind::MeetingTranscriptReady
        | EventKind::TaskOverdue => false,
    };
    // `keywordScope: subject` matches keywords against the mail subject only; the default
    // scope keeps matching subject and body (spec Behaviour 2).
    let haystack = match keyword_scope {
        KeywordScope::Subject => m.title.clone(),
        KeywordScope::SubjectAndBody => format!("{} {}", m.title, m.text),
    };
    kind_ok
        && recipient_matches(recipient_filter, m, me)
        && keywords_match(keywords, &haystack)
        && all_hold(patterns, m)
}

/// Whether `a`'s message trigger takes `m`: its event, senders and keywords, where the message
/// arrived, and (when asked) an @mention or the user's name. Not the unanswered wait.
pub(super) fn trigger_fires(
    a: &Automation,
    selector: &ChannelSelector,
    batch: &EventBatch<'_>,
    critical: &HashSet<String>,
    m: &MessageIn,
) -> bool {
    let Trigger::Event {
        event,
        senders,
        keywords,
        scope,
        mention_or_name,
        recipient_filter,
        keyword_scope,
        patterns,
        ..
    } = &a.trigger
    else {
        return false;
    };
    // An @mention of the user opens or moves a tracked item whatever the senders and keywords
    // say (`mentionsAtOnce`); the channel selector and the surface still apply.
    let at_once =
        a.track.as_ref().is_some_and(|t| t.mentions_at_once) && mentions_me(m, batch.me_aliases);
    message_matches(
        *event,
        if at_once { &[] } else { senders },
        at_once,
        selector,
        if at_once { &[] } else { keywords },
        *recipient_filter,
        *keyword_scope,
        patterns,
        batch.me_addresses,
        m,
        critical,
    ) && scope.as_deref().is_none_or(|s| s == m.surface)
        && (!*mention_or_name || mentions_me(m, batch.me_aliases))
}

/// Whether tracking flow `a` opens an item on new message `m`: the trigger takes it.
pub fn opens_tracked(a: &Automation, batch: &EventBatch<'_>, m: &MessageIn) -> bool {
    let empty = HashSet::new();
    a.track.is_some()
        && batch.admits(a, &m.id)
        && trigger_fires(
            a,
            &ChannelSelector::from_trigger(&a.trigger),
            batch,
            batch.critical_ids.unwrap_or(&empty),
            m,
        )
}

/// A message's conversation key; a message with none is its own conversation.
pub(super) fn conversation_or_id(m: &MessageIn) -> &str {
    if m.conversation.is_empty() {
        &m.id
    } else {
        &m.conversation
    }
}

/// Seconds after which a channel post starts no run: an old thread's first post arrives as new
/// with the reply that woke the thread. Tracking still reads it.
const CHANNEL_RUN_MAX_AGE: i64 = 14 * 86_400;

/// Evaluates all 5-family event triggers against an [`EventBatch`] with duplicate prevention,
/// cooldown, overlap guard, and hourly cap.
pub fn match_event_batch(
    automations: &[Automation],
    batch: &EventBatch<'_>,
    state: &mut State,
    now: i64,
) -> Vec<(String, String)> {
    let mut active_state_sources: HashSet<&str> = HashSet::new();
    for t in batch.overdue_tasks {
        active_state_sources.insert(t.id.as_str());
    }
    for ev in batch.upcoming_events {
        active_state_sources.insert(ev.id.as_str());
    }
    for m in batch.ready_transcripts {
        active_state_sources.insert(m.id.as_str());
    }
    for m in batch.unanswered_messages {
        active_state_sources.insert(m.id.as_str());
    }
    state.prune_fired_sources(&active_state_sources, now);

    let empty_critical = HashSet::new();
    let critical_set = batch.critical_ids.unwrap_or(&empty_critical);
    let empty_skip = HashSet::new();
    let skip = batch.skip_conversations.unwrap_or(&empty_skip);
    let mut out = Vec::new();
    // A flow that only tracks and marks never starts a run.
    for a in automations.iter().filter(|a| a.enabled && a.runs_claude()) {
        let selector = ChannelSelector::from_trigger(&a.trigger);
        let Trigger::Event {
            event,
            keywords,
            unanswered_mins,
            before_mins,
            scope,
            ..
        } = &a.trigger
        else {
            continue;
        };
        // A tracking flow runs only for a conversation whose item ends the round needing us:
        // the others are dropped on every offer path, before any cooldown, cap or hold-back.
        let dropped = |conversation: &str| a.track.is_some() && skip.contains(conversation);
        let message_fires = |m: &MessageIn| {
            batch.admits(a, &m.id)
                && !(m.is_channel && m.at > 0 && now - m.at > CHANNEL_RUN_MAX_AGE)
                && !dropped(conversation_or_id(m))
                && trigger_fires(a, &selector, batch, critical_set, m)
        };
        // An unanswered wait has ended, and not so long ago that the message is past its look-back.
        let waited = |m: &MessageIn, mins: u16| {
            let age = now - m.at;
            age >= i64::from(mins) * 60 && age <= unanswered_look_back(mins)
        };
        let sources: Vec<&str> = match event {
            EventKind::MeetingEnded => batch
                .ended_meetings
                .iter()
                .filter(|m| keywords_match(keywords, &m.title))
                .map(|m| m.id.as_str())
                .collect(),
            EventKind::MeetingSoon => {
                let lead_secs = i64::from(before_mins.unwrap_or(15)) * 60;
                batch
                    .upcoming_events
                    .iter()
                    .filter(|ev| {
                        ev.start > now
                            && ev.start <= now + lead_secs
                            && keywords_match(keywords, &ev.title)
                    })
                    .map(|ev| ev.id.as_str())
                    .collect()
            }
            EventKind::MeetingTranscriptReady => batch
                .ready_transcripts
                .iter()
                .filter(|m| keywords_match(keywords, &m.title))
                .map(|m| m.id.as_str())
                .collect(),
            EventKind::TaskOverdue => batch
                .overdue_tasks
                .iter()
                .filter(|t| {
                    let scope_ok = match scope.as_deref() {
                        Some("mine") => t.is_mine,
                        Some("theirs" | "delegated") => !t.is_mine,
                        _ => true,
                    };
                    scope_ok && keywords_match(keywords, &t.text)
                })
                .map(|t| t.id.as_str())
                .collect(),
            EventKind::MessageFlagged => {
                if let Some(wait_mins) = unanswered_mins {
                    batch
                        .unanswered_messages
                        .iter()
                        .filter(|m| waited(m, *wait_mins) && message_fires(m))
                        .map(|m| m.id.as_str())
                        .collect()
                } else {
                    let mut seen = HashSet::new();
                    batch
                        .newly_flagged
                        .iter()
                        .chain(batch.new_messages.iter().filter(|m| m.flagged))
                        .filter(|m| seen.insert(m.id.as_str()) && message_fires(m))
                        .map(|m| m.id.as_str())
                        .collect()
                }
            }
            EventKind::MailFrom
            | EventKind::ChatFrom
            | EventKind::ChannelMessage
            | EventKind::Critical => {
                if let Some(wait_mins) = unanswered_mins {
                    batch
                        .unanswered_messages
                        .iter()
                        .filter(|m| waited(m, *wait_mins) && message_fires(m))
                        .map(|m| m.id.as_str())
                        .collect()
                } else {
                    batch
                        .new_messages
                        .iter()
                        .filter(|m| message_fires(m))
                        .map(|m| m.id.as_str())
                        .collect()
                }
            }
        };
        // A trigger read from how things are (an overdue task, a meeting about to start, a
        // ready transcript, a message still unanswered) offers its source every round while it
        // qualifies: one held back (by the cooldown, a run in progress or the hourly cap) starts
        // in a later round. A new or newly flagged message is offered once, and is dropped when
        // held back.
        let from_state = unanswered_mins.is_some()
            || matches!(
                event,
                EventKind::TaskOverdue | EventKind::MeetingSoon | EventKind::MeetingTranscriptReady
            );
        // A workflow with outcomes cools down per conversation, and a new message it holds
        // back is kept and offered again every round (oldest first) instead of being dropped,
        // until it starts or the tracking retention ends (spec Behaviour 3 and 4).
        if a.has_outcomes() {
            let conversation_of = |source: &str| {
                batch
                    .new_messages
                    .iter()
                    .chain(batch.newly_flagged)
                    .chain(batch.unanswered_messages)
                    .find(|m| m.id == source)
                    .map(|m| m.conversation.as_str())
                    .filter(|c| !c.is_empty())
                    .unwrap_or(source)
                    .to_string()
            };
            let mut held: Vec<Pending> = state
                .pending
                .get(&a.id)
                .into_iter()
                .flatten()
                .filter(|p| p.reason == PendingReason::Cooldown)
                .cloned()
                .collect();
            held.sort_by(|a, b| (a.since, &a.source_id).cmp(&(b.since, &b.source_id)));
            for h in held {
                let key = format!("{}:{}", a.id, h.source_id);
                if state.has_fired_source(&key) || dropped(&h.conversation) {
                    state.unhold(&a.id, &h.source_id);
                    continue;
                }
                if state
                    .conversation_refusal(&a.id, &h.conversation, now)
                    .is_some()
                {
                    continue;
                }
                state.started_in_conversation(&a.id, key, &h.conversation, now);
                out.push((a.id.clone(), h.source_id));
            }
            for source in sources {
                let key = format!("{}:{source}", a.id);
                if state.has_fired_source(&key) || state.pending_of(&a.id, source).is_some() {
                    continue;
                }
                let conversation = conversation_of(source);
                if let Some(reason) = state.conversation_refusal(&a.id, &conversation, now) {
                    let noted = from_state
                        && state
                            .skipped
                            .iter()
                            .any(|s| s.automation_id == a.id && s.source_id == source);
                    if !noted {
                        state.skip(&a.id, source, reason, now);
                    }
                    if !from_state {
                        state.hold(&a.id, source, &conversation, now);
                    }
                    continue;
                }
                state.started_in_conversation(&a.id, key, &conversation, now);
                out.push((a.id.clone(), source.to_string()));
            }
            continue;
        }
        for source in sources {
            let key = format!("{}:{source}", a.id);
            if state.has_fired_source(&key) {
                continue;
            }
            if !from_state {
                state.remember_source(key.clone(), now);
            }
            if let Some(reason) = state.refusal(&a.id, true, now) {
                let noted = from_state
                    && state
                        .skipped
                        .iter()
                        .any(|s| s.automation_id == a.id && s.source_id == source);
                if !noted {
                    state.skip(&a.id, source, reason, now);
                }
                continue;
            }
            if from_state {
                state.remember_source(key, now);
            }
            state.started(&a.id, now);
            out.push((a.id.clone(), source.to_string()));
        }
    }
    out
}

/// The (automation id, source id) pairs that start a run for the new messages and ended
/// meetings. Each pair fires once; an automation is held back while a run is in progress, for
/// ten minutes after its last event run, and when 30 runs started within the hour. A held-back
/// match is recorded in `state.skipped` and not queued.
#[cfg(test)]
pub fn match_events(
    automations: &[Automation],
    new_messages: &[MessageIn],
    ended_meetings: &[MeetingIn],
    critical_ids: &HashSet<String>,
    state: &mut State,
    now: i64,
) -> Vec<(String, String)> {
    match_event_batch(
        automations,
        &EventBatch {
            new_messages,
            ended_meetings,
            critical_ids: Some(critical_ids),
            ..EventBatch::default()
        },
        state,
        now,
    )
}

/// The lower-cased addresses of a Graph recipient array (`toRecipients`/`ccRecipients` shape:
/// `[{"emailAddress": {"address": ...}}, ...]`), as stored on the mail record's `to`/`cc`.
fn mail_addresses(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["emailAddress"]["address"].as_str())
        .map(|a| a.trim().to_lowercase())
        .filter(|a| !a.is_empty())
        .collect()
}

impl MessageIn {
    pub fn from_record(r: &Record) -> Self {
        let text = |k: &str| r.data[k].as_str().unwrap_or("").to_string();
        let is_channel = crate::workspace::twin::engine::is_channel_message(r);
        let channel_ref = if let Some(stripped) = r.source.trim().strip_prefix("channel:") {
            stripped.to_string()
        } else {
            let team = r.data["teamId"].as_str().unwrap_or("").trim();
            let chan = r.data["channelId"].as_str().unwrap_or("").trim();
            if !team.is_empty() && !chan.is_empty() {
                format!("{team}:{chan}")
            } else {
                String::new()
            }
        };
        let channel_name = r.data["channelName"]
            .as_str()
            .or_else(|| r.data["title"].as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let channel = text("channel");
        let surface = if is_channel {
            "channel"
        } else if channel == "mail" {
            "mail"
        } else {
            match r.data["chatType"].as_str() {
                Some("oneOnOne") => "dm",
                Some("group" | "meeting") => "group",
                _ => "",
            }
        };
        Self {
            id: r.id.clone(),
            channel,
            is_channel,
            channel_ref,
            channel_name,
            from_address: text("fromAddress"),
            from_id: r.data["fromId"]
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(String::from),
            from_name: text("from"),
            title: text("title"),
            text: text("text"),
            to: mail_addresses(&r.data["to"]),
            cc: mail_addresses(&r.data["cc"]),
            is_mine: r.data["isMine"] == true,
            flagged: r.data["flagged"] == true,
            at: r.data["at"].as_i64().unwrap_or(0),
            conversation: crate::workspace::prompts::conversation_key(r),
            surface: surface.into(),
            mentions_me: r.data["mentionsMe"] == true,
            mention_text: relevance_text_for_message(r),
            has_pictures: r.data["pictures"].as_array().is_some_and(|p| !p.is_empty()),
        }
    }
}

fn active_calendar_event(e: &Record) -> bool {
    let d = &e.data;
    let declined = d["response"]
        .as_str()
        .is_some_and(|r| r.eq_ignore_ascii_case("declined"));
    d["allDay"] != true && d["cancelled"] != true && !declined
}

/// Calendar events whose start falls in `(now, now + max_lead_secs]`: not all-day, cancelled or declined.
pub fn upcoming_meetings(
    events: &[Record],
    now: i64,
    max_lead_secs: i64,
) -> Vec<UpcomingMeetingIn> {
    events
        .iter()
        .filter(|e| active_calendar_event(e))
        .filter_map(|e| {
            let d = &e.data;
            let start = crate::workspace::graph::timestamp(d["start"].as_str().unwrap_or(""));
            (start > now && start <= now + max_lead_secs).then(|| UpcomingMeetingIn {
                id: e.id.clone(),
                title: d["title"].as_str().unwrap_or("").to_string(),
                start,
            })
        })
        .collect()
}

/// Calendar events whose end passed in `(last_check, now]`: not all-day, not cancelled and not
/// declined.
pub fn ended_meetings(events: &[Record], last_check: i64, now: i64) -> Vec<MeetingIn> {
    events
        .iter()
        .filter(|e| active_calendar_event(e))
        .filter_map(|e| {
            let d = &e.data;
            let end = crate::workspace::graph::timestamp(d["end"].as_str().unwrap_or(""));
            (end > last_check && end <= now).then(|| MeetingIn {
                id: e.id.clone(),
                title: d["title"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::automations::tracked::{Event as TrackEvent, Person, Stage, StageKind};
    use chrono::DateTime;

    fn ts(v: &str) -> i64 {
        DateTime::parse_from_rfc3339(v).unwrap().timestamp()
    }
    fn schedule(days: &[u8], time: &str) -> Automation {
        Automation {
            id: "a1".into(),
            name: "Morning brief".into(),
            prompt: "Summarise my day.".into(),
            trigger: Trigger::Schedule {
                days: days.to_vec(),
                time: time.into(),
                every_mins: None,
                window_end: None,
            },
            deliver: Deliver {
                today: true,
                ..Deliver::default()
            },
            catch_up: true,
            ..Automation::default()
        }
    }
    #[test]
    fn a_description_is_kept_and_left_out_when_empty() {
        let mut a = event("e", EventKind::ChannelMessage, &[], &[]);
        assert!(serde_json::to_value(&a)
            .unwrap()
            .get("description")
            .is_none());
        a.description = "Show me who waits.".into();
        assert!(validate(&a).is_ok());
        let back: Automation = serde_json::from_value(serde_json::to_value(&a).unwrap()).unwrap();
        assert_eq!(back.description, a.description);
        a.description = "x".repeat(DESCRIPTION_MAX + 1);
        assert_eq!(
            validate(&a).unwrap_err().field.as_deref(),
            Some("description")
        );
    }

    fn event(id: &str, kind: EventKind, senders: &[&str], keywords: &[&str]) -> Automation {
        Automation {
            id: id.into(),
            name: format!("Event {id}"),
            prompt: "Prepare a reply.".into(),
            trigger: Trigger::Event {
                event: kind,
                senders: senders.iter().map(|s| s.to_string()).collect(),
                channels: Vec::new(),
                channel_patterns: Vec::new(),
                keywords: keywords.iter().map(|s| s.to_string()).collect(),
                unanswered_mins: None,
                before_mins: None,
                scope: None,
                mention_or_name: false,
                recipient_filter: RecipientFilter::default(),
                keyword_scope: KeywordScope::default(),
                patterns: Vec::new(),
            },
            ..Automation::default()
        }
    }
    fn mail(id: &str, from: &str, title: &str, text: &str) -> MessageIn {
        MessageIn {
            id: id.into(),
            channel: "mail".into(),
            from_address: from.into(),
            title: title.into(),
            text: text.into(),
            ..MessageIn::default()
        }
    }
    fn message(error: Result<()>) -> String {
        error.unwrap_err().message
    }

    #[test]
    fn validate_rejects_bad_time_empty_days_long_prompt_and_draft_on_schedule() {
        assert!(validate(&schedule(&[1, 2, 3], "08:45")).is_ok());
        assert_eq!(
            message(validate(&schedule(&[1], "25:00"))),
            "Enter the time as HH:MM, for example 08:45."
        );
        assert_eq!(
            message(validate(&schedule(&[1], "8:45"))),
            "Enter the time as HH:MM, for example 08:45."
        );
        assert_eq!(
            message(validate(&schedule(&[], "08:45"))),
            "Choose at least one day for the schedule."
        );
        assert_eq!(
            message(validate(&schedule(&[0, 8], "08:45"))),
            "Days run from Monday (1) to Sunday (7)."
        );
        let mut long = schedule(&[1], "08:45");
        long.prompt = "x".repeat(4001);
        assert_eq!(
            message(validate(&long)),
            "Instructions can be up to 4,000 characters."
        );
        long.prompt = "x".repeat(4000);
        assert!(validate(&long).is_ok());
        let mut draft = schedule(&[1], "08:45");
        draft.deliver.draft_reply = true;
        assert_eq!(
            message(validate(&draft)),
            "Reply drafts are only available when the trigger is an email or a chat message."
        );
        let mut unnamed = schedule(&[1], "08:45");
        unnamed.name = " ".into();
        assert_eq!(
            message(validate(&unnamed)),
            "Give the automation a name (up to 80 characters)."
        );
        // Event rules.
        assert_eq!(
            message(validate(&event("e", EventKind::MailFrom, &[], &[]))),
            "Add at least one sender or domain for this trigger."
        );
        assert_eq!(
            message(validate(&event(
                "e",
                EventKind::MailFrom,
                &["not an address"],
                &[]
            ))),
            "\"not an address\" is not an email address or a domain such as epam.com."
        );
        assert!(validate(&event(
            "e",
            EventKind::MailFrom,
            &["@epam.com", "ann@x.org"],
            &[]
        ))
        .is_ok());
        let mut reply = event("e", EventKind::ChatFrom, &["Ann Lee"], &[]);
        reply.deliver.draft_reply = true;
        assert!(validate(&reply).is_ok());
        let mut capped = event("e", EventKind::Critical, &[], &[]);
        capped.cap_usd = Some(0.0);
        assert_eq!(
            message(validate(&capped)),
            "The cost cap must be between 0.01 and 100 US dollars."
        );
    }

    #[test]
    fn validate_caps_the_unanswered_wait_at_12_hours() {
        let waiting = |mins: u16| {
            let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
            if let Trigger::Event {
                unanswered_mins, ..
            } = &mut a.trigger
            {
                *unanswered_mins = Some(mins);
            }
            validate(&a)
        };
        assert!(waiting(5).is_ok());
        assert!(waiting(720).is_ok());
        for mins in [4, 721, 10_080] {
            let err = waiting(mins).unwrap_err();
            assert_eq!(err.field.as_deref(), Some("unansweredMins"), "{mins}");
            assert_eq!(
                err.message,
                "Choose an unanswered wait time between 5 and 720 minutes (12 hours)."
            );
        }
    }

    #[test]
    fn validate_reads_the_post_target_when_the_automation_is_saved() {
        let mut a = schedule(&[1], "08:45");
        for good in [
            "channel:8a7c9d2e-1f3b-4c5d-9e6f-0a1b2c3d4e5f:19:abc123@thread.tacv2:1700000000000",
            "chat:19:abc123@thread.v2",
        ] {
            a.deliver.post_target = Some(good.into());
            assert!(validate(&a).is_ok(), "{good}");
        }
        for bad in [
            "channel:8a7c9d2e-1f3b-4c5d-9e6f-0a1b2c3d4e5f:19:abc123@thread.tacv2",
            "channel:team-only",
            "chat:",
        ] {
            a.deliver.post_target = Some(bad.into());
            let err = validate(&a).unwrap_err();
            assert_eq!(err.field.as_deref(), Some("postTarget"), "{bad}");
        }
        a.deliver.post_target = Some("channel:team-only".into());
        assert_eq!(
            validate(&a).unwrap_err().message,
            "Name a channel thread as channel:<team>:<channel>:<message>. A workflow replies in a \
             thread; it can't start a new channel post."
        );
    }

    #[test]
    fn validate_rejects_create_tasks_without_a_report() {
        let mut tasks_only = schedule(&[1], "08:45");
        tasks_only.deliver.create_tasks = true;
        let err = validate(&tasks_only).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("deliver"));
        assert_eq!(
            err.message,
            "Tasks are made from a report's suggested tasks. Turn on the report to create tasks."
        );
        tasks_only.deliver.report = true;
        assert!(validate(&tasks_only).is_ok());
    }

    fn outcome(id: &str, send_mode: &str, mention: Option<Mention>) -> Outcome {
        Outcome {
            id: id.into(),
            name: format!("Outcome {id}"),
            when: "the mail asks for a budget increase".into(),
            reply_instruction: "Say we will look into it.".into(),
            send_mode: send_mode.into(),
            mention,
            ..Outcome::default()
        }
    }

    #[test]
    fn validate_rejects_recipient_filter_and_keyword_scope_on_a_non_mail_trigger() {
        let mut chat = event("e", EventKind::ChatFrom, &["Ann Lee"], &[]);
        let Trigger::Event {
            recipient_filter, ..
        } = &mut chat.trigger
        else {
            panic!("expected event trigger");
        };
        *recipient_filter = RecipientFilter::To;
        let err = validate(&chat).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("recipientFilter"));

        let mut chat2 = event("e2", EventKind::ChatFrom, &["Ann Lee"], &[]);
        let Trigger::Event { keyword_scope, .. } = &mut chat2.trigger else {
            panic!("expected event trigger");
        };
        *keyword_scope = KeywordScope::Subject;
        assert_eq!(
            validate(&chat2).unwrap_err().field.as_deref(),
            Some("keywordScope")
        );

        // Valid on a mail_from trigger.
        let mut mail_trigger = event("e3", EventKind::MailFrom, &["@example.org"], &[]);
        let Trigger::Event {
            recipient_filter,
            keyword_scope,
            ..
        } = &mut mail_trigger.trigger
        else {
            panic!("expected event trigger");
        };
        *recipient_filter = RecipientFilter::ToOrCc;
        *keyword_scope = KeywordScope::Subject;
        assert!(validate(&mail_trigger).is_ok());
    }

    fn with_patterns(mut a: Automation, list: Vec<PatternFilter>) -> Automation {
        let Trigger::Event { patterns, .. } = &mut a.trigger else {
            panic!("expected event trigger");
        };
        *patterns = list;
        a
    }
    fn filter(field: PatternField, pattern: &str, negate: bool) -> PatternFilter {
        PatternFilter {
            field,
            pattern: pattern.into(),
            negate,
        }
    }
    fn fires_for(a: &Automation, m: &MessageIn) -> bool {
        !match_event_batch(
            std::slice::from_ref(a),
            &EventBatch {
                new_messages: std::slice::from_ref(m),
                ..EventBatch::default()
            },
            &mut State::default(),
            100,
        )
        .is_empty()
    }

    #[test]
    fn pattern_filters_all_must_hold_with_keywords() {
        let m = mail("m1", "ann@example.test", "Invoice 42 overdue", "pay now");
        let a = |list| {
            with_patterns(
                event(
                    "e",
                    EventKind::MailFrom,
                    &["ann@example.test"],
                    &["invoice"],
                ),
                list,
            )
        };
        assert!(fires_for(&a(vec![]), &m));
        assert!(fires_for(
            &a(vec![
                filter(PatternField::Subject, r"invoice \d+", false),
                filter(PatternField::Body, "pay", false),
                filter(PatternField::Sender, "^ann@", false),
            ]),
            &m
        ));
        // One failing filter rejects, as does a keyword miss with every filter holding.
        assert!(!fires_for(
            &a(vec![
                filter(PatternField::Subject, r"invoice \d+", false),
                filter(PatternField::Body, "refund", false),
            ]),
            &m
        ));
        let no_keyword = with_patterns(
            event("e", EventKind::MailFrom, &["ann@example.test"], &["budget"]),
            vec![filter(PatternField::Subject, "invoice", false)],
        );
        assert!(!fires_for(&no_keyword, &m));
    }

    #[test]
    fn negated_filter_rejects_match() {
        let m = mail("m1", "ann@example.test", "Newsletter: weekly", "hi");
        let a = with_patterns(
            event("e", EventKind::MailFrom, &["ann@example.test"], &[]),
            vec![filter(PatternField::Subject, "newsletter", true)],
        );
        assert!(!fires_for(&a, &m));
        let other = mail("m2", "ann@example.test", "Budget", "hi");
        assert!(fires_for(&a, &other));
    }

    #[test]
    fn filters_ignore_case() {
        let m = mail("m1", "Ann@Example.test", "URGENT: Deploy", "Body TEXT");
        let a = with_patterns(
            event("e", EventKind::MailFrom, &["ann@example.test"], &[]),
            vec![
                filter(PatternField::Subject, "urgent", false),
                filter(PatternField::Body, "body text", false),
                filter(PatternField::Sender, "ann@EXAMPLE", false),
            ],
        );
        assert!(fires_for(&a, &m));
    }

    #[test]
    fn invalid_pattern_refused_naming_trigger_patterns() {
        let a = with_patterns(
            event("e", EventKind::MailFrom, &["@example.org"], &[]),
            vec![
                filter(PatternField::Subject, "ok", false),
                filter(PatternField::Body, "(unclosed", false),
            ],
        );
        assert_eq!(
            validate(&a).unwrap_err().field.as_deref(),
            Some("trigger.patterns[1].pattern")
        );
        let blank = with_patterns(
            event("e", EventKind::MailFrom, &["@example.org"], &[]),
            vec![filter(PatternField::Body, "", false)],
        );
        assert_eq!(
            validate(&blank).unwrap_err().field.as_deref(),
            Some("trigger.patterns[0].pattern")
        );
    }

    #[test]
    fn patterns_on_non_message_trigger_refused() {
        for kind in [
            EventKind::MeetingSoon,
            EventKind::MeetingEnded,
            EventKind::MeetingTranscriptReady,
            EventKind::TaskOverdue,
            EventKind::Critical,
            EventKind::MessageFlagged,
        ] {
            let a = with_patterns(
                event("e", kind, &[], &[]),
                vec![filter(PatternField::Subject, "x", false)],
            );
            assert_eq!(
                validate(&a).unwrap_err().field.as_deref(),
                Some("trigger.patterns"),
                "{kind:?}"
            );
        }
        for kind in [
            EventKind::MailFrom,
            EventKind::ChatFrom,
            EventKind::ChannelMessage,
        ] {
            let mut a = with_patterns(
                event("e", kind, &["@example.org"], &[]),
                vec![filter(PatternField::Subject, "x", false)],
            );
            if kind == EventKind::ChatFrom {
                a = with_patterns(
                    event("e", kind, &["Ann Lee"], &[]),
                    vec![filter(PatternField::Subject, "x", false)],
                );
            }
            if kind == EventKind::ChannelMessage {
                a = with_patterns(
                    event("e", kind, &[], &[]),
                    vec![filter(PatternField::Subject, "x", false)],
                );
            }
            assert!(
                validate(&a).is_ok()
                    || validate(&a).unwrap_err().field.as_deref() != Some("trigger.patterns"),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn more_than_10_patterns_refused() {
        let many = |n: usize| {
            with_patterns(
                event("e", EventKind::MailFrom, &["@example.org"], &[]),
                (0..n)
                    .map(|i| filter(PatternField::Subject, &format!("p{i}"), false))
                    .collect(),
            )
        };
        assert!(validate(&many(10)).is_ok());
        assert_eq!(
            validate(&many(11)).unwrap_err().field.as_deref(),
            Some("trigger.patterns")
        );
    }

    #[test]
    fn compiled_size_limit_refused() {
        let a = with_patterns(
            event("e", EventKind::MailFrom, &["@example.org"], &[]),
            vec![filter(PatternField::Body, "(a{100}){100}{100}", false)],
        );
        assert_eq!(
            validate(&a).unwrap_err().field.as_deref(),
            Some("trigger.patterns[0].pattern")
        );
    }

    /// Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[test]
    fn contract_fixtures_match_the_pattern_filters_shape() {
        let mut a = with_patterns(
            event("auto-patterns", EventKind::MailFrom, &["@example.org"], &[]),
            vec![
                filter(PatternField::Subject, r"invoice \d+", false),
                filter(PatternField::Sender, "no-?reply", true),
            ],
        );
        a.name = "Invoices".into();
        validate(&a).unwrap();
        crate::plugins::testkit::contract_fixture(
            "automation-patterns.json",
            &serde_json::json!({"automation": {"data": serde_json::to_value(&a).unwrap()}}),
        );
    }

    #[test]
    fn patterns_serialize_only_when_set_and_negate_only_when_true() {
        let plain = serde_json::to_value(event("e", EventKind::MailFrom, &["@x.org"], &[]).trigger)
            .unwrap();
        assert!(plain.get("patterns").is_none());
        let t = with_patterns(
            event("e", EventKind::MailFrom, &["@x.org"], &[]),
            vec![
                filter(PatternField::Subject, "a", false),
                filter(PatternField::Sender, "b", true),
            ],
        )
        .trigger;
        let v = serde_json::to_value(&t).unwrap();
        assert_eq!(
            v["patterns"],
            serde_json::json!([
                {"field": "subject", "pattern": "a"},
                {"field": "sender", "pattern": "b", "negate": true}
            ])
        );
        assert_eq!(serde_json::from_value::<Trigger>(v).unwrap(), t);
    }

    #[test]
    fn validate_rejects_a_send_mode_other_than_ask_approval_or_auto_confident() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "draft_only", None)];
        let err = validate(&a).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("outcomes[0].sendMode"));

        a.outcomes = vec![outcome("o1", "ask_approval", None)];
        assert!(validate(&a).is_ok());
    }

    #[test]
    fn validate_rejects_a_mention_email_that_fails_the_address_check() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome(
            "o1",
            "ask_approval",
            Some(Mention {
                name: "Ann Lee".into(),
                email: "not-an-address".into(),
            }),
        )];
        let err = validate(&a).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("outcomes.0"));

        a.outcomes = vec![outcome(
            "o1",
            "ask_approval",
            Some(Mention {
                name: "Ann Lee".into(),
                email: "ann@example.org".into(),
            }),
        )];
        assert!(validate(&a).is_ok());
    }

    #[test]
    fn validate_rejects_outcomes_alongside_the_old_reply_fields() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "ask_approval", None)];

        let mut write_mode = a.clone();
        write_mode.deliver.write_reply_mode = Some("ask_approval".into());
        assert_eq!(
            validate(&write_mode).unwrap_err().field.as_deref(),
            Some("outcomes.0")
        );

        let mut post_target = a.clone();
        post_target.deliver.post_target = Some("chat:19:team".into());
        assert_eq!(
            validate(&post_target).unwrap_err().field.as_deref(),
            Some("outcomes.0")
        );

        let mut draft_reply = a.clone();
        draft_reply.deliver.draft_reply = true;
        assert_eq!(
            validate(&draft_reply).unwrap_err().field.as_deref(),
            Some("outcomes.0")
        );

        let mut report = a.clone();
        report.deliver.report = true;
        assert_eq!(
            validate(&report).unwrap_err().field.as_deref(),
            Some("outcomes.0")
        );

        assert!(validate(&a).is_ok());
    }

    #[test]
    fn validate_rejects_duplicate_outcome_ids() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![
            outcome("o1", "ask_approval", None),
            outcome("o1", "ask_approval", None),
        ];
        let err = validate(&a).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("outcomes.1"));

        a.outcomes = vec![
            outcome("o1", "ask_approval", None),
            outcome("o2", "ask_approval", None),
        ];
        assert!(validate(&a).is_ok());
    }

    fn check(plugin: &str, id: &str) -> CheckRef {
        CheckRef {
            plugin: plugin.into(),
            id: id.into(),
        }
    }

    #[test]
    fn validate_checks() {
        // Checks on a workflow with no outcomes are refused.
        let mut no_outcomes = schedule(&[1], "08:45");
        no_outcomes.checks = vec![check("ready", "project_exists")];
        let err = validate(&no_outcomes).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("checks"));

        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "ask_approval", None)];

        // More than 3 checks is refused.
        a.checks = vec![
            check("ready", "a"),
            check("ready", "b"),
            check("ready", "c"),
            check("ready", "d"),
        ];
        assert_eq!(validate(&a).unwrap_err().field.as_deref(), Some("checks"));

        // A duplicate {plugin, id} is refused.
        a.checks = vec![check("ready", "a"), check("ready", "a")];
        assert_eq!(validate(&a).unwrap_err().field.as_deref(), Some("checks"));

        // The same check id from two plugins is refused: the extract run and the Call step key
        // values by check id, so both would get one value.
        a.checks = vec![check("ready", "a"), check("other", "a")];
        let err = validate(&a).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("checks"));
        assert!(err.message.contains("\"a\""), "{}", err.message);

        // 3 unique checks on an outcome workflow are accepted.
        a.checks = vec![
            check("ready", "a"),
            check("ready", "b"),
            check("other", "c"),
        ];
        assert!(validate(&a).is_ok());
    }

    fn library(v: serde_json::Value) -> Vec<super::super::library::LibraryEntry> {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn library_only_on_outcome_workflows() {
        use serde_json::json;
        let checks = json!([{"id": "cc", "name": "Cost center", "kind": "field",
            "label": "Cost center"}]);
        let mut no_outcomes = schedule(&[1], "08:45");
        no_outcomes.library_checks = library(checks.clone());
        let err = validate(&no_outcomes).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("libraryChecks"));
        let mut sets_only = schedule(&[1], "08:45");
        sets_only.library_checks = library(json!([{"set": "set-1"}]));
        assert_eq!(
            validate(&sets_only).unwrap_err().field.as_deref(),
            Some("libraryChecks")
        );

        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "ask_approval", None)];
        a.library_checks = library(checks);
        validate(&a).unwrap();
        // Absent when empty: an old record serializes as before.
        let mut plain = a.clone();
        plain.library_checks.clear();
        assert!(serde_json::to_value(&plain)
            .unwrap()
            .get("libraryChecks")
            .is_none());

        // Each kind names the field it is missing.
        for (c, field) in [
            (
                json!({"id": "p", "name": "P", "kind": "pattern", "field": "body", "pattern": "("}),
                "libraryChecks[0].pattern",
            ),
            (
                json!({"id": "p", "name": "P", "kind": "pattern", "field": "sender", "pattern": "x"}),
                "libraryChecks[0].field",
            ),
            (
                json!({"id": "f", "name": "F", "kind": "field", "label": " "}),
                "libraryChecks[0].label",
            ),
            (
                json!({"id": "d", "name": "D", "kind": "pii", "pii": []}),
                "libraryChecks[0].pii",
            ),
            (
                json!({"id": "c", "name": "C", "kind": "custom", "instruction": ""}),
                "libraryChecks[0].instruction",
            ),
            (
                json!({"id": "", "name": "C", "kind": "custom", "instruction": "x"}),
                "libraryChecks[0].id",
            ),
            (
                json!({"id": "c", "name": "", "kind": "custom", "instruction": "x"}),
                "libraryChecks[0].name",
            ),
            (json!({"set": ""}), "libraryChecks[0].set"),
        ] {
            a.library_checks = library(json!([c]));
            assert_eq!(
                validate(&a).unwrap_err().field.as_deref(),
                Some(field),
                "{c}"
            );
        }
    }

    #[test]
    fn ids_unique_across_plugin_and_library() {
        use serde_json::json;
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "ask_approval", None)];
        a.checks = vec![check("projects", "exists")];
        a.library_checks = library(json!([
            {"id": "exists", "name": "Exists", "kind": "custom", "instruction": "x"}]));
        let err = validate(&a).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("libraryChecks[0].id"));
        a.library_checks = library(json!([
            {"id": "cc", "name": "A", "kind": "custom", "instruction": "x"},
            {"id": "cc", "name": "B", "kind": "custom", "instruction": "y"}]));
        let err = validate(&a).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("libraryChecks[1].id"));
        a.library_checks = library(json!([
            {"id": "cc", "name": "A", "kind": "custom", "instruction": "x"},
            {"id": "dd", "name": "B", "kind": "custom", "instruction": "y"}]));
        validate(&a).unwrap();
    }

    #[test]
    fn outcome_errors_name_their_index() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![
            outcome("o1", "ask_approval", None),
            outcome(
                "o2",
                "ask_approval",
                Some(Mention {
                    name: "Ann Lee".into(),
                    email: "not-an-address".into(),
                }),
            ),
        ];
        let err = validate(&a).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("outcomes.1"));
    }

    fn flag_field(a: &Automation) -> Option<String> {
        validate(a).unwrap_err().field
    }

    #[test]
    fn outcome_auto_refused_when_approves_request() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![
            outcome("o1", "ask_approval", None),
            Outcome {
                approves_request: true,
                ..outcome("o2", "auto_confident", None)
            },
        ];
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes[1].sendMode"));
        a.outcomes[1].send_mode = "ask_approval".into();
        assert!(validate(&a).is_ok());
    }

    #[test]
    fn outcome_auto_refused_on_non_mail_trigger() {
        let mut a = event("e", EventKind::ChatFrom, &["Ann Lee"], &[]);
        a.outcomes = vec![outcome("o1", "auto_confident", None)];
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes"));
        // Outcomes answer a mail: asking first makes no difference.
        a.outcomes[0].send_mode = "ask_approval".into();
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes"));
        a.trigger = Trigger::Manual;
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes"));
    }

    #[test]
    fn an_outcome_needs_its_texts_a_safe_id_and_a_named_mention() {
        let with = |change: &dyn Fn(&mut Outcome)| {
            let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
            let mut o = outcome("o1", "ask_approval", None);
            change(&mut o);
            a.outcomes = vec![o];
            validate(&a).err().and_then(|e| e.field)
        };
        assert_eq!(with(&|_| ()), None);
        for id in ["", "none", "a b", "<x>", &"a".repeat(81)] {
            assert_eq!(
                with(&|o| o.id = id.into()).as_deref(),
                Some("outcomes.0"),
                "{id}"
            );
        }
        assert_eq!(
            with(&|o| o.name = " ".into()).as_deref(),
            Some("outcomes[0].name")
        );
        assert_eq!(
            with(&|o| o.when = String::new()).as_deref(),
            Some("outcomes[0].when")
        );
        assert_eq!(
            with(&|o| o.reply_instruction = String::new()).as_deref(),
            Some("outcomes[0].reply")
        );
        assert_eq!(
            with(&|o| {
                o.mention = Some(Mention {
                    name: " ".into(),
                    email: "ann@example.org".into(),
                })
            })
            .as_deref(),
            Some("outcomes.0")
        );
    }

    #[test]
    fn outcome_auto_refused_on_channel_flow() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "auto_confident", None)];
        a.read.channels = vec!["team:chan".into()];
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes[0].sendMode"));
    }

    #[test]
    fn outcome_auto_refused_with_knowledge_vault() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "auto_confident", None)];
        assert!(validate(&a).is_ok());
        a.read.knowledge_vault = true;
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes[0].sendMode"));
    }

    #[test]
    fn outcome_auto_refused_with_extra_ref_dirs() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "auto_confident", None)];
        a.read.extra_ref_dirs = vec!["/tmp/refs".into()];
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes[0].sendMode"));
    }

    #[test]
    fn picks_block_send_automatically() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "auto_confident", None)];
        assert!(validate(&a).is_ok());
        a.read.knowledge_folders = vec!["/vaults/notes".into()];
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes[0].sendMode"));
        assert!(validate(&a)
            .unwrap_err()
            .message
            .contains("Knowledge folders"));
    }

    /// One predicate says whether a flow reads private folders: the old vault, reference folders
    /// or Knowledge folder picks. `validate` refuses "Send automatically" exactly when it holds.
    #[test]
    fn reads_private_folders_shared_by_validate_and_lay_over() {
        let mut base = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        base.outcomes = vec![outcome("o1", "auto_confident", None)];
        assert!(!reads_private_folders(&base));
        assert!(validate(&base).is_ok());
        let mut vault = base.clone();
        vault.read.knowledge_vault = true;
        let mut extra = base.clone();
        extra.read.extra_ref_dirs = vec!["/tmp/refs".into()];
        let mut picks = base.clone();
        picks.read.knowledge_folders = vec!["/vaults/notes".into()];
        for a in [vault, extra, picks] {
            assert!(reads_private_folders(&a));
            assert_eq!(flag_field(&a).as_deref(), Some("outcomes[0].sendMode"));
        }
    }

    /// Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[test]
    fn contract_fixtures_match_the_knowledge_folders_shape() {
        let mut a = schedule(&[1, 2, 3, 4, 5], "09:00");
        a.id = "auto-knowledge".into();
        a.name = "Notes digest".into();
        a.read.calendar_today = true;
        a.read.knowledge_folders = vec!["/vaults/notes".into(), "/vaults/team".into()];
        validate(&a).unwrap();
        crate::plugins::testkit::contract_fixture(
            "automation-knowledge-folders.json",
            &serde_json::json!({"automation": {"data": serde_json::to_value(&a).unwrap()}}),
        );
    }

    #[test]
    fn picks_plus_extra_ref_dirs_limit_20() {
        let mut a = schedule(&[1], "09:00");
        a.read.extra_ref_dirs = (0..15).map(|i| format!("/refs/{i}")).collect();
        a.read.knowledge_folders = (0..5).map(|i| format!("/vaults/{i}")).collect();
        assert!(validate(&a).is_ok());
        a.read.knowledge_folders.push("/vaults/5".into());
        assert_eq!(flag_field(&a).as_deref(), Some("read.knowledgeFolders"));
    }

    #[test]
    fn picks_stored_canonical() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("vault")).unwrap();
        std::fs::create_dir_all(tmp.path().join("other")).unwrap();
        let canon = dunce::canonicalize(tmp.path().join("vault"))
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let mut a = schedule(&[1], "09:00");
        a.read.knowledge_folders = vec![
            format!("  {}  ", tmp.path().join("other/../vault").display()),
            canon.clone(),
            " ".into(),
        ];
        a.normalize();
        assert_eq!(a.read.knowledge_folders, vec![canon]);
        // Empty, the key is left out, so an old record saves byte-identical.
        let mut old = schedule(&[1], "09:00");
        old.normalize();
        assert!(serde_json::to_value(&old).unwrap()["read"]
            .get("knowledgeFolders")
            .is_none());
    }

    #[test]
    fn add_task_refused_without_track() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![Outcome {
            add_task: true,
            ..outcome("o1", "ask_approval", None)
        }];
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes[0].addTask"));
        a.track = Some(track());
        assert!(validate(&a).is_ok());
    }

    fn section(id: &str, title: &str, source: SectionSource) -> Section {
        Section {
            id: id.into(),
            title: title.into(),
            source,
        }
    }
    fn briefing_flow(sections: Vec<Section>) -> Automation {
        let mut a = schedule(&[1, 2, 3, 4, 5], "08:00");
        a.prompt = String::new();
        a.briefing = Some(Briefing { sections });
        a
    }
    fn needs_reply_section() -> Section {
        section(
            "s1",
            "Needs reply",
            SectionSource::Read {
                read: BriefRead::NeedsReply,
            },
        )
    }

    #[test]
    fn briefing_section_limits_name_field() {
        let mut a = briefing_flow(vec![needs_reply_section()]);
        assert!(validate(&a).is_ok());
        a.briefing = Some(Briefing { sections: vec![] });
        assert_eq!(flag_field(&a).as_deref(), Some("briefing.sections"));
        let many = (0..11)
            .map(|i| {
                section(
                    &format!("s{i}"),
                    "T",
                    SectionSource::Read {
                        read: BriefRead::Fyi,
                    },
                )
            })
            .collect();
        a.briefing = Some(Briefing { sections: many });
        assert_eq!(flag_field(&a).as_deref(), Some("briefing.sections"));
        for title in ["", &"x".repeat(61)] {
            a.briefing = Some(Briefing {
                sections: vec![section(
                    "s1",
                    title,
                    SectionSource::Read {
                        read: BriefRead::Fyi,
                    },
                )],
            });
            assert_eq!(
                flag_field(&a).as_deref(),
                Some("briefing.sections[0].title")
            );
        }
        a.briefing = Some(Briefing {
            sections: vec![
                needs_reply_section(),
                section(
                    "s1",
                    "Again",
                    SectionSource::Read {
                        read: BriefRead::Fyi,
                    },
                ),
            ],
        });
        assert_eq!(flag_field(&a).as_deref(), Some("briefing.sections[1].id"));
    }

    #[test]
    fn briefing_rejects_other_reads() {
        let mut a = briefing_flow(vec![needs_reply_section()]);
        a.read.calendar_today = true;
        assert_eq!(flag_field(&a).as_deref(), Some("read.calendar"));
        a.read.calendar_today = false;
        a.read.chats = vec!["19:chat".into()];
        a.read.channels = vec!["t:c".into()];
        assert!(validate(&a).is_ok());
    }

    #[test]
    fn briefing_needs_a_schedule_trigger() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.briefing = Some(Briefing {
            sections: vec![needs_reply_section()],
        });
        assert_eq!(flag_field(&a).as_deref(), Some("briefing"));
    }

    #[test]
    fn briefing_without_chats_saves_without_prompt() {
        let mut a = briefing_flow(vec![
            needs_reply_section(),
            section(
                "s2",
                "Budget",
                SectionSource::Flow {
                    flow: "auto-1".into(),
                },
            ),
        ]);
        assert!(!a.briefing_needs_claude());
        assert!(validate(&a).is_ok());
        a.briefing.as_mut().unwrap().sections.push(section(
            "s3",
            "Group chats",
            SectionSource::Read {
                read: BriefRead::Chats,
            },
        ));
        assert!(a.briefing_needs_claude());
        assert_eq!(flag_field(&a).as_deref(), Some("prompt"));
        a.prompt = "Summarise the chats.".into();
        assert!(validate(&a).is_ok());
    }

    #[test]
    fn briefing_flow_id_shape_only() {
        let mut a = briefing_flow(vec![section(
            "s1",
            "Gone",
            SectionSource::Flow {
                flow: "never-saved".into(),
            },
        )]);
        assert!(validate(&a).is_ok());
        a.briefing.as_mut().unwrap().sections[0].source = SectionSource::Flow {
            flow: "bad id!".into(),
        };
        assert_eq!(
            flag_field(&a).as_deref(),
            Some("briefing.sections[0].source")
        );
    }

    #[test]
    fn briefing_does_not_change_runs_claude_and_serializes_only_when_set() {
        let a = briefing_flow(vec![needs_reply_section()]);
        assert!(a.runs_claude()); // today delivery
        let plain = schedule(&[1], "09:00");
        assert!(serde_json::to_value(&plain)
            .unwrap()
            .get("briefing")
            .is_none());
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(
            v["briefing"]["sections"][0]["source"],
            serde_json::json!({"read": "needsReply"})
        );
        let back: Automation = serde_json::from_value(v).unwrap();
        assert_eq!(back, a);
        let f: SectionSource = serde_json::from_value(serde_json::json!({"flow": "x"})).unwrap();
        assert_eq!(f, SectionSource::Flow { flow: "x".into() });
    }

    #[test]
    fn contract_fixtures_match_the_briefing_shape() {
        let mut a = briefing_flow(vec![
            section(
                "s0",
                "Critical",
                SectionSource::Flow {
                    flow: "auto-budget".into(),
                },
            ),
            needs_reply_section(),
            section(
                "s3",
                "Tasks due",
                SectionSource::Read {
                    read: BriefRead::TasksDue,
                },
            ),
            section(
                "s4",
                "FYI",
                SectionSource::Read {
                    read: BriefRead::Fyi,
                },
            ),
        ]);
        a.id = "auto-briefing".into();
        a.name = "Morning briefing".into();
        validate(&a).unwrap();
        crate::plugins::testkit::contract_fixture(
            "automation-briefing.json",
            &serde_json::json!({"automation": {"data": serde_json::to_value(&a).unwrap()}}),
        );
    }

    /// `editor-precheck-cases.json`: for each rule the editor's pre-check mirrors, a record at
    /// the rule's edge that the save path accepts and one just past it that it refuses (one
    /// defect each), with the field the refusal names. Records are in `toAutomation`'s shape.
    /// Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[test]
    fn contract_fixtures_hold_the_editor_precheck_cases() {
        use serde_json::{json, Value};
        fn set(mut v: Value, path: &str, x: Value) -> Value {
            let (parent, key) = path.rsplit_once('/').unwrap();
            let target = v.pointer_mut(parent).unwrap().as_object_mut().unwrap();
            target.insert(key.into(), x);
            v
        }
        fn list(n: usize, f: impl Fn(usize) -> Value) -> Value {
            Value::from((0..n).map(f).collect::<Vec<_>>())
        }
        let text = |n: usize| Value::from("a".repeat(n));
        let words = |n: usize, p: &str| list(n, |i| Value::from(format!("{p}{i}")));
        let record = |trigger: Value| {
            json!({
                "id": "", "name": "Flow", "enabled": true, "trigger": trigger,
                "read": {
                    "calendarToday": false, "calendarWeek": false, "calendarPrep": false,
                    "needsReply": false, "waiting": false, "overnightMessages": false,
                    "triggerConversation": false, "mailFromSenderDays": 0,
                    "commitmentsNotes": false, "tasksDue": false, "tasksCompletedDays": 0,
                    "twinActivity": false, "knowledgeVault": false,
                },
                "prompt": "Do the work.", "ai": {"profile": null, "model": null}, "capUsd": null,
                "deliver": {
                    "report": false, "today": false, "notify": false, "draftReply": false,
                    "createTasks": false, "stageVaultNote": false,
                },
                "catchUp": false,
            })
        };
        let event = |event: &str, senders: Value| json!({"kind": "event", "event": event, "senders": senders, "keywords": []});
        let schedule =
            record(json!({"kind": "schedule", "days": [1, 2, 3, 4, 5], "time": "08:45"}));
        let interval = record(json!({
            "kind": "schedule", "days": [1], "time": "08:00", "everyMins": 60, "windowEnd": "18:00",
        }));
        let mail = record(event("mail_from", json!(["@example.org"])));
        let chat = record(event("chat_from", json!(["Ann Lee"])));
        let channel = record(set(
            event("channel_message", json!([])),
            "/channels",
            json!(["team-core:19:arch"]),
        ));
        let meeting = record(set(
            event("meeting_soon", json!([])),
            "/beforeMins",
            json!(15),
        ));
        let stage = |id: &str, kind: &str| json!({"id": id, "label": id, "kind": kind});
        let stages = |middle: usize| {
            let mut s = vec![stage("n", "needs_us")];
            s.extend((0..middle).map(|i| stage(&format!("w{i}"), "waiting")));
            s.push(stage("d", "done"));
            Value::from(s)
        };
        let track = set(mail.clone(), "/track", json!({"stages": stages(1)}));
        let section = |i: usize| json!({"id": format!("s{i}"), "title": "Needs reply", "source": {"read": "needsReply"}});
        let briefing = set(
            set(schedule.clone(), "/prompt", json!("")),
            "/briefing",
            json!({"sections": [section(0)]}),
        );
        let outcome = |add_task: bool| {
            let o = json!({
                "id": "o1", "name": "Approve", "when": "A request", "replyInstruction": "Approve it.",
                "sendMode": "ask_approval",
            });
            if add_task {
                set(o, "/addTask", json!(true))
            } else {
                o
            }
        };
        let with_outcome = set(mail.clone(), "/outcomes", json!([outcome(false)]));
        let checks = |n: usize| list(n, |i| json!({"plugin": "p", "id": format!("c{i}")}));
        let pattern = |p: Value| json!({"field": "subject", "pattern": p});
        let channel_rule = |teams: Value, t: Value| {
            set(
                channel.clone(),
                "/trigger/channelPatterns",
                json!([{"teams": teams, "match": "contains", "text": t}]),
            )
        };
        let person =
            |i: usize| json!({"name": format!("P{i}"), "address": format!("p{i}@example.org")});
        let folders = |n: usize| list(n, |i| Value::from(format!("/connect-precheck/folder-{i}")));
        let read_chats = |base: &Value, chats: usize, channels: usize| {
            let mut v = set(base.clone(), "/read/chatsDays", json!(1));
            if chats > 0 {
                v = set(v, "/read/chats", words(chats, "19:chat-"));
            }
            if channels > 0 {
                v = set(v, "/read/channels", words(channels, "team-core:19:ch-"));
            }
            v
        };

        let cases: Vec<(&str, Value, Option<&str>)> = vec![
            ("name.max", set(schedule.clone(), "/name", text(80)), None),
            (
                "name.over",
                set(schedule.clone(), "/name", text(81)),
                Some("name"),
            ),
            (
                "name.blank",
                set(schedule.clone(), "/name", json!("   ")),
                Some("name"),
            ),
            (
                "prompt.max",
                set(schedule.clone(), "/prompt", text(4000)),
                None,
            ),
            (
                "prompt.over",
                set(schedule.clone(), "/prompt", text(4001)),
                Some("prompt"),
            ),
            (
                "prompt.blank",
                set(schedule.clone(), "/prompt", json!("  ")),
                Some("prompt"),
            ),
            (
                "prompt.optionalWithTrack",
                set(track.clone(), "/prompt", json!("")),
                None,
            ),
            ("prompt.optionalInBriefing", briefing.clone(), None),
            (
                "prompt.requiredForBriefingChats",
                set(
                    briefing.clone(),
                    "/briefing/sections/0/source",
                    json!({"read": "chats"}),
                ),
                Some("prompt"),
            ),
            (
                "days.edge",
                set(schedule.clone(), "/trigger/days", json!([1, 7])),
                None,
            ),
            (
                "days.none",
                set(schedule.clone(), "/trigger/days", json!([])),
                Some("days"),
            ),
            (
                "days.over",
                set(schedule.clone(), "/trigger/days", json!([8])),
                Some("days"),
            ),
            (
                "time.edge",
                set(schedule.clone(), "/trigger/time", json!("23:59")),
                None,
            ),
            (
                "time.over",
                set(schedule.clone(), "/trigger/time", json!("24:00")),
                Some("time"),
            ),
            (
                "time.short",
                set(schedule.clone(), "/trigger/time", json!("8:45")),
                Some("time"),
            ),
            (
                "time.empty",
                set(schedule.clone(), "/trigger/time", json!("")),
                Some("time"),
            ),
            (
                "everyMins.min",
                set(interval.clone(), "/trigger/everyMins", json!(15)),
                None,
            ),
            (
                "everyMins.below",
                set(interval.clone(), "/trigger/everyMins", json!(14)),
                Some("everyMins"),
            ),
            (
                "everyMins.max",
                set(interval.clone(), "/trigger/everyMins", json!(720)),
                None,
            ),
            (
                "everyMins.above",
                set(interval.clone(), "/trigger/everyMins", json!(721)),
                Some("everyMins"),
            ),
            (
                "windowEnd.equal",
                set(interval.clone(), "/trigger/windowEnd", json!("08:00")),
                None,
            ),
            (
                "windowEnd.before",
                set(interval.clone(), "/trigger/windowEnd", json!("07:59")),
                Some("windowEnd"),
            ),
            (
                "windowEnd.bad",
                set(interval.clone(), "/trigger/windowEnd", json!("25:00")),
                Some("windowEnd"),
            ),
            (
                "senders.mail.address",
                set(mail.clone(), "/trigger/senders", json!(["ann@example.org"])),
                None,
            ),
            (
                "senders.mail.none",
                set(mail.clone(), "/trigger/senders", json!([])),
                Some("senders"),
            ),
            (
                "senders.mail.bad",
                set(mail.clone(), "/trigger/senders", json!(["ann"])),
                Some("senders"),
            ),
            (
                "senders.max",
                set(
                    mail.clone(),
                    "/trigger/senders",
                    list(50, |i| Value::from(format!("u{i}@example.org"))),
                ),
                None,
            ),
            (
                "senders.over",
                set(
                    mail.clone(),
                    "/trigger/senders",
                    list(51, |i| Value::from(format!("u{i}@example.org"))),
                ),
                Some("senders"),
            ),
            (
                "senders.chat.none",
                set(chat.clone(), "/trigger/senders", json!([])),
                Some("senders"),
            ),
            (
                "senders.chat.address",
                set(chat.clone(), "/trigger/senders", json!(["ann@example.org"])),
                Some("senders"),
            ),
            (
                "senders.chat.domain",
                set(chat.clone(), "/trigger/senders", json!(["example.org"])),
                Some("senders"),
            ),
            (
                "senders.chat.nameMax",
                set(chat.clone(), "/trigger/senders", json!([text(100)])),
                None,
            ),
            (
                "senders.chat.nameOver",
                set(chat.clone(), "/trigger/senders", json!([text(101)])),
                Some("senders"),
            ),
            (
                "senders.channel.nameMax",
                set(channel.clone(), "/trigger/senders", json!([text(100)])),
                None,
            ),
            (
                "senders.channel.nameOver",
                set(channel.clone(), "/trigger/senders", json!([text(101)])),
                Some("senders"),
            ),
            (
                "channels.max",
                set(
                    channel.clone(),
                    "/trigger/channels",
                    words(50, "team-core:c"),
                ),
                None,
            ),
            (
                "channels.over",
                set(
                    channel.clone(),
                    "/trigger/channels",
                    words(51, "team-core:c"),
                ),
                Some("channels"),
            ),
            (
                "channels.entryMax",
                set(channel.clone(), "/trigger/channels", json!([text(200)])),
                None,
            ),
            (
                "channels.entryOver",
                set(channel.clone(), "/trigger/channels", json!([text(201)])),
                Some("channels"),
            ),
            (
                "channelPatterns.edge",
                channel_rule(json!(["team-core"]), text(100)),
                None,
            ),
            (
                "channelPatterns.noTeams",
                channel_rule(json!([]), json!("eng")),
                Some("trigger.channelPatterns[0].teams"),
            ),
            (
                "channelPatterns.textOver",
                channel_rule(json!(["team-core"]), text(101)),
                Some("trigger.channelPatterns[0].text"),
            ),
            (
                "channelPatterns.textEmpty",
                channel_rule(json!(["team-core"]), json!("")),
                Some("trigger.channelPatterns[0].text"),
            ),
            (
                "keywords.max",
                set(mail.clone(), "/trigger/keywords", words(20, "k")),
                None,
            ),
            (
                "keywords.over",
                set(mail.clone(), "/trigger/keywords", words(21, "k")),
                Some("keywords"),
            ),
            (
                "keywords.entryMax",
                set(mail.clone(), "/trigger/keywords", json!([text(60)])),
                None,
            ),
            (
                "keywords.entryOver",
                set(mail.clone(), "/trigger/keywords", json!([text(61)])),
                Some("keywords"),
            ),
            (
                "unansweredMins.min",
                set(mail.clone(), "/trigger/unansweredMins", json!(5)),
                None,
            ),
            (
                "unansweredMins.below",
                set(mail.clone(), "/trigger/unansweredMins", json!(4)),
                Some("unansweredMins"),
            ),
            (
                "unansweredMins.max",
                set(mail.clone(), "/trigger/unansweredMins", json!(720)),
                None,
            ),
            (
                "unansweredMins.above",
                set(mail.clone(), "/trigger/unansweredMins", json!(721)),
                Some("unansweredMins"),
            ),
            (
                "beforeMins.min",
                set(meeting.clone(), "/trigger/beforeMins", json!(1)),
                None,
            ),
            (
                "beforeMins.below",
                set(meeting.clone(), "/trigger/beforeMins", json!(0)),
                Some("beforeMins"),
            ),
            (
                "beforeMins.max",
                set(meeting.clone(), "/trigger/beforeMins", json!(240)),
                None,
            ),
            (
                "beforeMins.above",
                set(meeting.clone(), "/trigger/beforeMins", json!(241)),
                Some("beforeMins"),
            ),
            (
                "patterns.max",
                set(
                    mail.clone(),
                    "/trigger/patterns",
                    list(10, |i| pattern(format!("p{i}").into())),
                ),
                None,
            ),
            (
                "patterns.over",
                set(
                    mail.clone(),
                    "/trigger/patterns",
                    list(11, |i| pattern(format!("p{i}").into())),
                ),
                Some("trigger.patterns"),
            ),
            (
                "patterns.textMax",
                set(
                    mail.clone(),
                    "/trigger/patterns",
                    json!([pattern(text(200))]),
                ),
                None,
            ),
            (
                "patterns.textOver",
                set(
                    mail.clone(),
                    "/trigger/patterns",
                    json!([pattern(text(201))]),
                ),
                Some("trigger.patterns[0].pattern"),
            ),
            (
                "meaning.descriptionMax",
                set(
                    mail.clone(),
                    "/meaning",
                    json!({"description": text(500), "examples": []}),
                ),
                None,
            ),
            (
                "meaning.descriptionOver",
                set(
                    mail.clone(),
                    "/meaning",
                    json!({"description": text(501), "examples": []}),
                ),
                Some("meaning.description"),
            ),
            (
                "meaning.descriptionBlank",
                set(
                    mail.clone(),
                    "/meaning",
                    json!({"description": "  ", "examples": []}),
                ),
                Some("meaning.description"),
            ),
            (
                "meaning.examplesMax",
                set(
                    mail.clone(),
                    "/meaning",
                    json!({"description": "Budget asks", "examples": list(5, |_| text(500))}),
                ),
                None,
            ),
            (
                "meaning.examplesOver",
                set(
                    mail.clone(),
                    "/meaning",
                    json!({"description": "Budget asks", "examples": words(6, "e")}),
                ),
                Some("meaning.examples"),
            ),
            (
                "meaning.exampleOver",
                set(
                    mail.clone(),
                    "/meaning",
                    json!({"description": "Budget asks", "examples": [text(501)]}),
                ),
                Some("meaning.examples"),
            ),
            (
                "briefing.sectionsMax",
                set(briefing.clone(), "/briefing/sections", list(10, section)),
                None,
            ),
            (
                "briefing.sectionsOver",
                set(briefing.clone(), "/briefing/sections", list(11, section)),
                Some("briefing.sections"),
            ),
            (
                "briefing.sectionsNone",
                set(briefing.clone(), "/briefing/sections", json!([])),
                Some("briefing.sections"),
            ),
            (
                "briefing.titleMax",
                set(briefing.clone(), "/briefing/sections/0/title", text(60)),
                None,
            ),
            (
                "briefing.titleOver",
                set(briefing.clone(), "/briefing/sections/0/title", text(61)),
                Some("briefing.sections[0].title"),
            ),
            (
                "briefing.titleBlank",
                set(briefing.clone(), "/briefing/sections/0/title", json!("")),
                Some("briefing.sections[0].title"),
            ),
            (
                "briefing.sourceFlow",
                set(
                    briefing.clone(),
                    "/briefing/sections/0/source",
                    json!({"flow": "auto-budget"}),
                ),
                None,
            ),
            (
                "briefing.sourceFlowEmpty",
                set(
                    briefing.clone(),
                    "/briefing/sections/0/source",
                    json!({"flow": ""}),
                ),
                Some("briefing.sections[0].source"),
            ),
            (
                "outcomes.addTaskWithTrack",
                set(track.clone(), "/outcomes", json!([outcome(true)])),
                None,
            ),
            (
                "outcomes.addTaskWithoutTrack",
                set(mail.clone(), "/outcomes", json!([outcome(true)])),
                Some("outcomes[0].addTask"),
            ),
            (
                "outcomes.notMail",
                set(schedule.clone(), "/outcomes", json!([outcome(false)])),
                Some("outcomes"),
            ),
            (
                "outcomes.nameBlank",
                set(with_outcome.clone(), "/outcomes/0/name", json!("  ")),
                Some("outcomes[0].name"),
            ),
            (
                "outcomes.whenBlank",
                set(with_outcome.clone(), "/outcomes/0/when", json!("")),
                Some("outcomes[0].when"),
            ),
            (
                "outcomes.replyBlank",
                set(
                    with_outcome.clone(),
                    "/outcomes/0/replyInstruction",
                    json!(""),
                ),
                Some("outcomes[0].reply"),
            ),
            (
                "checks.max",
                set(with_outcome.clone(), "/checks", checks(3)),
                None,
            ),
            (
                "checks.over",
                set(with_outcome.clone(), "/checks", checks(4)),
                Some("checks"),
            ),
            (
                "libraryChecks.set",
                set(
                    with_outcome.clone(),
                    "/libraryChecks",
                    json!([{"set": "set-1"}]),
                ),
                None,
            ),
            (
                "libraryChecks.setEmpty",
                set(with_outcome.clone(), "/libraryChecks", json!([{"set": ""}])),
                Some("libraryChecks[0].set"),
            ),
            (
                "read.senderDaysMax",
                set(mail.clone(), "/read/mailFromSenderDays", json!(30)),
                None,
            ),
            (
                "read.senderDaysOver",
                set(mail.clone(), "/read/mailFromSenderDays", json!(31)),
                Some("read"),
            ),
            (
                "read.completedDaysMax",
                set(schedule.clone(), "/read/tasksCompletedDays", json!(90)),
                None,
            ),
            (
                "read.completedDaysOver",
                set(schedule.clone(), "/read/tasksCompletedDays", json!(91)),
                Some("read"),
            ),
            (
                "read.foldersMax",
                set(schedule.clone(), "/read/extraRefDirs", folders(20)),
                None,
            ),
            (
                "read.foldersOver",
                set(schedule.clone(), "/read/extraRefDirs", folders(21)),
                Some("read"),
            ),
            (
                "read.knowledgeFoldersOver",
                set(schedule.clone(), "/read/knowledgeFolders", folders(21)),
                Some("read.knowledgeFolders"),
            ),
            ("read.chatsMax", read_chats(&schedule, 20, 0), None),
            ("read.chatsOver", read_chats(&schedule, 21, 0), Some("read")),
            (
                "read.chatsAndChannelsMax",
                read_chats(&schedule, 10, 10),
                None,
            ),
            (
                "read.chatsAndChannelsOver",
                read_chats(&schedule, 11, 10),
                Some("read.channels"),
            ),
            (
                "capUsd.min",
                set(schedule.clone(), "/capUsd", json!(0.01)),
                None,
            ),
            (
                "capUsd.below",
                set(schedule.clone(), "/capUsd", json!(0.009)),
                Some("capUsd"),
            ),
            (
                "capUsd.max",
                set(schedule.clone(), "/capUsd", json!(100.0)),
                None,
            ),
            (
                "capUsd.above",
                set(schedule.clone(), "/capUsd", json!(100.01)),
                Some("capUsd"),
            ),
            (
                "track.stagesMin",
                set(track.clone(), "/track/stages", stages(0)),
                None,
            ),
            (
                "track.stagesOne",
                set(
                    track.clone(),
                    "/track/stages",
                    json!([stage("n", "needs_us")]),
                ),
                Some("track.stages"),
            ),
            (
                "track.stagesMax",
                set(track.clone(), "/track/stages", stages(6)),
                None,
            ),
            (
                "track.stagesOver",
                set(track.clone(), "/track/stages", stages(7)),
                Some("track.stages"),
            ),
            (
                "track.stagesNoDone",
                set(
                    track.clone(),
                    "/track/stages",
                    json!([stage("n", "needs_us"), stage("w", "waiting")]),
                ),
                Some("track.stages"),
            ),
            (
                "track.stagesNoNeedsUs",
                set(
                    track.clone(),
                    "/track/stages",
                    json!([stage("w", "waiting"), stage("d", "done")]),
                ),
                Some("track.stages"),
            ),
            (
                "track.labelMax",
                set(track.clone(), "/track/stages/0/label", text(40)),
                None,
            ),
            (
                "track.labelOver",
                set(track.clone(), "/track/stages/0/label", text(41)),
                Some("track.stages"),
            ),
            (
                "track.labelBlank",
                set(track.clone(), "/track/stages/0/label", json!("  ")),
                Some("track.stages"),
            ),
            (
                "track.closingPhrasesMax",
                set(track.clone(), "/track/closingPhrases", words(10, "done ")),
                None,
            ),
            (
                "track.closingPhrasesOver",
                set(track.clone(), "/track/closingPhrases", words(11, "done ")),
                Some("track.closingPhrases"),
            ),
            (
                "track.closingPhraseMax",
                set(track.clone(), "/track/closingPhrases", json!([text(100)])),
                None,
            ),
            (
                "track.closingPhraseOver",
                set(track.clone(), "/track/closingPhrases", json!([text(101)])),
                Some("track.closingPhrases"),
            ),
            (
                "track.ourSideMax",
                set(track.clone(), "/track/ourSide", list(20, person)),
                None,
            ),
            (
                "track.ourSideOver",
                set(track.clone(), "/track/ourSide", list(21, person)),
                Some("track.ourSide"),
            ),
            (
                "track.limitMinsMin",
                set(track.clone(), "/track/limitMins", json!(15)),
                None,
            ),
            (
                "track.limitMinsBelow",
                set(track.clone(), "/track/limitMins", json!(14)),
                Some("track.limitMins"),
            ),
            (
                "track.limitMinsMax",
                set(track.clone(), "/track/limitMins", json!(2400)),
                None,
            ),
            (
                "track.limitMinsAbove",
                set(track.clone(), "/track/limitMins", json!(2401)),
                Some("track.limitMins"),
            ),
        ];

        let mut seen = HashSet::new();
        let fixture: Vec<Value> = cases
            .into_iter()
            .map(|(rule, record, field)| {
                assert!(seen.insert(rule), "{rule} is listed twice");
                // The save path (`engine.rs` AutomationSave): deserialise, normalise, validate.
                let mut a: Automation = serde_json::from_value(record.clone())
                    .unwrap_or_else(|e| panic!("{rule}: the record does not deserialise: {e}"));
                a.normalize();
                match validate(&a) {
                    Ok(()) => {
                        assert_eq!(field, None, "{rule}: the core accepted it");
                        json!({"rule": rule, "record": record, "accepted": true, "field": null})
                    }
                    Err(e) => {
                        assert_eq!(e.field.as_deref(), field, "{rule}: {}", e.message);
                        json!({
                            "rule": rule, "record": record, "accepted": false,
                            "field": field, "message": e.message,
                        })
                    }
                }
            })
            .collect();
        crate::plugins::testkit::contract_fixture(
            "editor-precheck-cases.json",
            &Value::from(fixture),
        );
    }

    #[test]
    fn move_to_unknown_stage_names_field() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.track = Some(track());
        a.outcomes = vec![Outcome {
            move_to: Some("gone".into()),
            ..outcome("o1", "ask_approval", None)
        }];
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes[0].moveTo"));
        a.outcomes[0].move_to = Some("waiting".into());
        assert!(validate(&a).is_ok());
    }

    #[test]
    fn move_to_without_track_names_field() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![Outcome {
            move_to: Some("waiting".into()),
            ..outcome("o1", "ask_approval", None)
        }];
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes[0].moveTo"));
    }

    #[test]
    fn outcome_unknown_send_mode_refused() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![outcome("o1", "send_now", None)];
        assert_eq!(flag_field(&a).as_deref(), Some("outcomes[0].sendMode"));
    }

    #[test]
    fn outcome_without_new_fields_round_trips_byte_identical() {
        let old = r#"{"id":"o1","name":"Approve","when":"w","replyInstruction":"r","sendMode":"ask_approval"}"#;
        let o: Outcome = serde_json::from_str(old).unwrap();
        assert!(!o.approves_request && !o.add_task);
        assert_eq!(serde_json::to_string(&o).unwrap(), old);
        let new = Outcome {
            approves_request: true,
            add_task: true,
            ..o
        };
        let json = serde_json::to_value(&new).unwrap();
        assert_eq!(json["approvesRequest"], true);
        assert_eq!(json["addTask"], true);
    }

    #[test]
    fn tolerating_a_mention_still_checks_later_rules() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        a.outcomes = vec![
            outcome("o1", "ask_approval", None),
            outcome(
                "o2",
                "ask_approval",
                Some(Mention {
                    name: "Ann Lee".into(),
                    email: String::new(),
                }),
            ),
        ];
        a.checks = vec![
            check("ready", "a"),
            check("ready", "b"),
            check("ready", "c"),
            check("ready", "d"),
        ];
        let skip = [Slot {
            field: "outcomes".into(),
            index: Some(1),
            part: Some("mention".into()),
        }];
        let err = validate_tolerating(&a, &skip).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("checks"));
    }

    #[test]
    fn send_mode_for_reads_the_implicit_default_outcome_or_the_named_outcome() {
        let mut a = event("e", EventKind::MailFrom, &["@example.org"], &[]);
        // No outcomes: the implicit default outcome is the record's writeReplyMode.
        assert_eq!(a.send_mode_for(None), None);
        assert!(!a.has_outcomes());
        a.deliver.write_reply_mode = Some("ask_approval".into());
        assert_eq!(a.send_mode_for(None), Some("ask_approval"));
        assert_eq!(a.send_mode_for(Some("whatever")), Some("ask_approval"));

        // With outcomes: the named outcome's mode, or none for an id that matches none.
        a.deliver.write_reply_mode = None;
        a.outcomes = vec![
            outcome("o1", "ask_approval", None),
            outcome("o2", "ask_approval", None),
        ];
        assert!(a.has_outcomes());
        assert_eq!(a.outcomes().len(), 2);
        assert_eq!(a.send_mode_for(Some("o2")), Some("ask_approval"));
        assert_eq!(a.send_mode_for(Some("missing")), None);
        assert_eq!(a.send_mode_for(None), None);
    }

    #[test]
    fn a_record_without_the_new_fields_round_trips_unchanged() {
        let old = serde_json::json!({
            "id": "a1", "name": "Budget replies", "enabled": true,
            "trigger": {"kind": "event", "event": "mail_from", "senders": ["@example.org"]},
            "prompt": "Draft a reply.",
            "deliver": {"writeReplyMode": "ask_approval"}
        });
        let parsed: Automation = serde_json::from_value(old.clone()).unwrap();
        assert!(!parsed.has_outcomes());
        assert!(parsed.checks.is_empty());
        let Trigger::Event {
            recipient_filter,
            keyword_scope,
            ..
        } = &parsed.trigger
        else {
            panic!("expected event trigger");
        };
        assert!(recipient_filter.is_default());
        assert!(keyword_scope.is_default());
        let reserialized = serde_json::to_value(&parsed).unwrap();
        assert_eq!(reserialized["trigger"].get("recipientFilter"), None);
        assert_eq!(reserialized["trigger"].get("keywordScope"), None);
        assert_eq!(reserialized.get("outcomes"), None);
        assert_eq!(reserialized.get("checks"), None);
    }

    #[test]
    fn next_run_respects_zone_and_dst() {
        let weekdays = schedule(&[1, 2, 3, 4, 5], "08:45");
        // Friday evening in Berlin (CET): the next run is Monday 08:45 CEST, after the clocks change.
        let friday = ts("2026-03-27T20:00:00Z");
        assert_eq!(
            next_run(&weekdays, friday, "Europe/Berlin"),
            Some(ts("2026-03-30T06:45:00Z"))
        );
        // The same wall time in Kyiv and in UTC is a different instant.
        assert_eq!(
            next_run(&weekdays, friday, "Europe/Kyiv"),
            Some(ts("2026-03-30T05:45:00Z"))
        );
        assert_eq!(
            next_run(&weekdays, friday, "UTC"),
            Some(ts("2026-03-30T08:45:00Z"))
        );
        // Before the clocks change the offset is +1.
        assert_eq!(
            next_run(&weekdays, ts("2026-03-26T12:00:00Z"), "Europe/Berlin"),
            Some(ts("2026-03-27T07:45:00Z"))
        );
        // A single chosen day.
        let sunday = schedule(&[7], "16:00");
        assert_eq!(
            next_run(&sunday, ts("2026-03-26T12:00:00Z"), "UTC"),
            Some(ts("2026-03-29T16:00:00Z"))
        );
        // An event automation never has a next run; a bad zone has none either.
        assert_eq!(
            next_run(&event("e", EventKind::Critical, &[], &[]), 0, "UTC"),
            None
        );
        assert_eq!(next_run(&weekdays, friday, "Nowhere/Land"), None);
    }

    #[test]
    fn catch_up_runs_once_within_12h_and_never_twice() {
        let a = schedule(&[1, 2, 3, 4, 5], "08:45");
        let slot = ts("2026-03-24T08:45:00Z"); // Tuesday
        let yesterday = ts("2026-03-23T08:45:00Z");
        // Connect was closed at 08:45 and opened at 10:00: one catch-up.
        let started = ts("2026-03-24T10:00:00Z");
        let now = ts("2026-03-24T10:01:00Z");
        assert_eq!(due(&a, yesterday, now, "UTC", started), Due::CatchUp);
        assert_eq!(latest_slot(&a, yesterday, now, "UTC"), Some(slot));
        // The slot was handled: no second catch-up, now or later in the same launch.
        assert_eq!(due(&a, slot, now, "UTC", started), Due::No);
        assert_eq!(
            due(&a, slot, ts("2026-03-24T20:00:00Z"), "UTC", started),
            Due::No
        );
        // Several missed days collapse to the latest slot, once.
        let long_closed = ts("2026-03-20T08:45:00Z");
        assert_eq!(due(&a, long_closed, now, "UTC", started), Due::CatchUp);
        assert_eq!(latest_slot(&a, long_closed, now, "UTC"), Some(slot));
        // More than 12 hours late: skipped.
        let evening = ts("2026-03-24T22:00:00Z");
        assert_eq!(due(&a, yesterday, evening, "UTC", evening), Due::No);
        // Catch up switched off: skipped.
        let mut off = a.clone();
        off.catch_up = false;
        assert_eq!(due(&off, yesterday, now, "UTC", started), Due::No);
        // Connect was open when the time came: a normal run, even with catch up off.
        let open = ts("2026-03-24T07:00:00Z");
        assert_eq!(
            due(&off, yesterday, ts("2026-03-24T08:45:30Z"), "UTC", open),
            Due::Now
        );
        // Not due yet.
        assert_eq!(
            due(&a, yesterday, ts("2026-03-24T08:00:00Z"), "UTC", open),
            Due::No
        );
    }

    #[test]
    fn event_match_by_sender_domain_and_keyword() {
        let automations = vec![
            event("by-domain", EventKind::MailFrom, &["epam.com"], &[]),
            event(
                "by-at-domain",
                EventKind::MailFrom,
                &["@EPAM.com"],
                &["invoice"],
            ),
            event("by-address", EventKind::MailFrom, &["Ann@Example.org"], &[]),
            event(
                "chat",
                EventKind::ChatFrom,
                &["ann.lee@epam.com", "Bob Stone"],
                &[],
            ),
        ];
        let mut state = State::default();
        let mut mine = mail("m-own", "me@epam.com", "Invoice", "");
        mine.is_mine = true;
        let mut chat = mail("c1", "", "", "hello");
        chat.channel = "chat".into();
        chat.from_name = "bob stone".into();
        let messages = vec![
            mail(
                "m1",
                "Pat@Mail.EPAM.com",
                "Hello",
                "Please see the attached invoice-2026 today.",
            ),
            mail("m2", "ann@example.org", "Hi", "no keyword"),
            mail(
                "m3",
                "carol@epam.com",
                "Invoices",
                "plural is not the whole word",
            ),
            mail("m4", "dan@other.com", "Invoice", "from nobody we know"),
            mine,
            chat,
        ];
        let got = match_events(
            &automations,
            &messages,
            &[],
            &HashSet::new(),
            &mut state,
            1_000,
        );
        // by-domain also matches carol's and pat's mail, but its 10 minute cooldown keeps the second.
        assert!(got.contains(&("by-domain".into(), "m1".into())));
        assert!(got.contains(&("by-at-domain".into(), "m1".into())));
        assert!(got.contains(&("by-address".into(), "m2".into())));
        assert!(got.contains(&("chat".into(), "c1".into())));
        assert!(!got.iter().any(|(a, s)| a == "by-at-domain" && s != "m1"));
        assert!(!got.iter().any(|(_, s)| s == "m-own" || s == "m4"));
        // A chat automation never fires on mail, a mail automation never on chat.
        assert!(!got.iter().any(|(a, s)| a == "chat" && s != "c1"));
        assert!(!got.iter().any(|(a, s)| a != "chat" && s == "c1"));
    }

    #[test]
    fn from_record_lower_cases_to_and_cc_addresses() {
        let addr = |a: &str| serde_json::json!({"emailAddress": {"address": a}});
        let m = MessageIn::from_record(&Record {
            id: "m1".into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "mail".into(),
            revision: "v1".into(),
            updated_at: 1,
            data: serde_json::json!({
                "channel": "mail",
                "fromAddress": "sender@example.test",
                "title": "Hi",
                "text": "body",
                "to": [addr("ME@Example.TEST"), addr("Other@Example.test")],
                "cc": [addr("CC@Example.test")],
                "at": 10,
            }),
        });
        assert_eq!(
            m.to,
            vec![
                "me@example.test".to_string(),
                "other@example.test".to_string()
            ]
        );
        assert_eq!(m.cc, vec!["cc@example.test".to_string()]);
    }

    #[test]
    fn mail_trigger_recipient_filter_narrows_by_to_or_cc_case_insensitively() {
        let addr = |a: &str| serde_json::json!({"emailAddress": {"address": a}});
        let mail_record = |id: &str, to: &[&str], cc: &[&str]| {
            MessageIn::from_record(&Record {
                id: id.into(),
                kind: "message".into(),
                connection_id: Some("acct".into()),
                workspace_id: None,
                source: "mail".into(),
                revision: "v1".into(),
                updated_at: 1,
                data: serde_json::json!({
                    "channel": "mail",
                    "fromAddress": "sender@example.test",
                    "title": "Hello",
                    "text": "body",
                    "to": to.iter().map(|a| addr(a)).collect::<Vec<_>>(),
                    "cc": cc.iter().map(|a| addr(a)).collect::<Vec<_>>(),
                    "at": 10,
                }),
            })
        };
        let trigger_with = |filter: RecipientFilter| {
            let mut a = event("e", EventKind::MailFrom, &["sender@example.test"], &[]);
            let Trigger::Event {
                recipient_filter, ..
            } = &mut a.trigger
            else {
                panic!("expected event trigger");
            };
            *recipient_filter = filter;
            a
        };
        let fires = |filter: RecipientFilter, m: &MessageIn, me: &[String]| {
            !match_event_batch(
                &[trigger_with(filter)],
                &EventBatch {
                    new_messages: std::slice::from_ref(m),
                    me_addresses: me,
                    ..EventBatch::default()
                },
                &mut State::default(),
                100,
            )
            .is_empty()
        };

        // AC1: the user only in Cc.
        let cc_only = mail_record("m1", &[], &["me@example.test"]);
        let me = vec!["me@example.test".to_string()];
        assert!(!fires(RecipientFilter::To, &cc_only, &me), "To: no match");
        assert!(
            fires(RecipientFilter::ToOrCc, &cc_only, &me),
            "ToOrCc: match"
        );
        assert!(
            fires(RecipientFilter::Anywhere, &cc_only, &me),
            "Anywhere: match"
        );

        // An alias (the second of the user's addresses) in To matches `To`.
        let alias_to = mail_record("m2", &["alias@example.test"], &[]);
        let me_with_alias = vec![
            "me@example.test".to_string(),
            "alias@example.test".to_string(),
        ];
        assert!(fires(RecipientFilter::To, &alias_to, &me_with_alias));

        // A mixed-case address in To still matches `To`.
        let mixed_case_to = mail_record("m3", &["ME@Example.TEST"], &[]);
        assert!(fires(RecipientFilter::To, &mixed_case_to, &me));

        // Empty `me` (signed out): `To`/`ToOrCc` match nothing.
        assert!(!fires(RecipientFilter::To, &alias_to, &[]));
        assert!(!fires(RecipientFilter::ToOrCc, &cc_only, &[]));
    }

    #[test]
    fn mail_trigger_keyword_scope_subject_matches_the_subject_only() {
        let mail_record = |id: &str, subject: &str, body: &str| {
            let mut m = mail("ignored", "sender@example.test", subject, body);
            m.id = id.into();
            m
        };
        let trigger_with = |scope: KeywordScope| {
            let mut a = event(
                "e",
                EventKind::MailFrom,
                &["sender@example.test"],
                &["budget"],
            );
            let Trigger::Event { keyword_scope, .. } = &mut a.trigger else {
                panic!("expected event trigger");
            };
            *keyword_scope = scope;
            a
        };
        let fires = |scope: KeywordScope, m: &MessageIn| {
            !match_event_batch(
                &[trigger_with(scope)],
                &EventBatch {
                    new_messages: std::slice::from_ref(m),
                    ..EventBatch::default()
                },
                &mut State::default(),
                100,
            )
            .is_empty()
        };

        let body_only = mail_record("m1", "Hello", "Let's discuss the budget numbers");
        let subject_only = mail_record("m2", "Budget request", "no keyword here");

        // AC2: "budget" in body only.
        assert!(
            !fires(KeywordScope::Subject, &body_only),
            "Subject: no match"
        );
        assert!(
            fires(KeywordScope::Subject, &subject_only),
            "Subject: match"
        );
        // The default scope keeps matching the body.
        assert!(fires(KeywordScope::SubjectAndBody, &body_only));
    }

    #[test]
    fn teams_sender_rules_take_names_because_teams_messages_carry_no_address() {
        let teams_only =
            "Teams messages carry names, not addresses. Enter the name as Teams shows it, for example Ann Lee.";
        for entry in ["ann@epam.com", "@epam.com", "epam.com"] {
            assert_eq!(
                message(validate(&event("e", EventKind::ChatFrom, &[entry], &[]))),
                teams_only,
                "{entry}"
            );
        }
        assert!(validate(&event("e", EventKind::ChatFrom, &["Ann Lee"], &[])).is_ok());
        // "Only from" on the critical trigger takes addresses, domains and Teams names.
        assert!(validate(&event(
            "e",
            EventKind::Critical,
            &["Ann Lee", "ann@epam.com", "@epam.com"],
            &[]
        ))
        .is_ok());
        assert_eq!(
            message(validate(&event(
                "e",
                EventKind::Critical,
                &[&"x".repeat(101)],
                &[]
            ))),
            format!(
                "\"{}\" is not an email address, a domain such as epam.com or a name as Teams shows it.",
                "x".repeat(101)
            )
        );

        // A Teams record has a display name and no address (graph.rs stores `from` and `fromId`).
        let teams = MessageIn::from_record(&Record {
            id: "c1".into(),
            kind: "message".into(),
            connection_id: None,
            workspace_id: None,
            source: "graph".into(),
            revision: "1".into(),
            updated_at: 0,
            data: serde_json::json!({ "channel": "chat", "from": "Ann Lee", "fromId": "u-1", "text": "prod is down" }),
        });
        assert_eq!(teams.from_address, "");
        // Anyone can put "Ann Lee" on an email, so a name never matches mail.
        let mut boss_mail = mail("m1", "boss@epam.com", "Outage", "prod is down");
        boss_mail.from_name = "Ann Lee".into();
        let automations = vec![
            event("chat", EventKind::ChatFrom, &["ann lee"], &[]),
            event("crit-name", EventKind::Critical, &["Ann Lee"], &[]),
            event("crit-address", EventKind::Critical, &["boss@epam.com"], &[]),
        ];
        let critical: HashSet<String> = ["c1".to_string(), "m1".to_string()].into();
        let mut state = State::default();
        let got = match_events(
            &automations,
            &[teams, boss_mail],
            &[],
            &critical,
            &mut state,
            1_000,
        );
        assert!(got.contains(&("chat".into(), "c1".into())));
        assert!(got.contains(&("crit-name".into(), "c1".into())));
        assert!(got.contains(&("crit-address".into(), "m1".into())));
        // A name matches Teams items only; an address never matches a Teams item.
        assert!(!got.contains(&("crit-name".into(), "m1".into())));
        assert!(!got.contains(&("crit-address".into(), "c1".into())));
    }

    #[test]
    fn critical_and_meeting_ended_triggers_fire_once() {
        let automations = vec![
            event("crit", EventKind::Critical, &[], &[]),
            event("meet", EventKind::MeetingEnded, &[], &[]),
        ];
        let mut state = State::default();
        let messages = vec![
            mail("m1", "boss@epam.com", "Outage", "prod is down"),
            mail("m2", "x@epam.com", "FYI", "nothing urgent"),
        ];
        let critical: HashSet<String> = ["m1".to_string()].into();
        let meetings = vec![MeetingIn {
            id: "ev1".into(),
            title: "Standup".into(),
        }];
        let first = match_events(
            &automations,
            &messages,
            &meetings,
            &critical,
            &mut state,
            1_000,
        );
        assert_eq!(
            first,
            vec![
                ("crit".to_string(), "m1".to_string()),
                ("meet".to_string(), "ev1".to_string())
            ]
        );
        // The same inputs again, well after the cooldown, start nothing.
        let again = match_events(
            &automations,
            &messages,
            &meetings,
            &critical,
            &mut state,
            5_000,
        );
        assert!(again.is_empty());
    }

    #[test]
    fn cooldown_and_hourly_cap_are_enforced() {
        let a = vec![event("e", EventKind::MailFrom, &["epam.com"], &[])];
        let mut state = State::default();
        let first = match_events(
            &a,
            &[mail("m1", "a@epam.com", "", "")],
            &[],
            &HashSet::new(),
            &mut state,
            1_000,
        );
        assert_eq!(first.len(), 1);
        state.in_progress.clear();
        // Within 10 minutes: skipped with a recorded reason.
        let second = match_events(
            &a,
            &[mail("m2", "a@epam.com", "", "")],
            &[],
            &HashSet::new(),
            &mut state,
            1_000 + 599,
        );
        assert!(second.is_empty());
        assert_eq!(
            state.skipped.last().unwrap().reason,
            "This automation already ran in the last 10 minutes."
        );
        assert_eq!(state.skipped.last().unwrap().source_id, "m2");
        // After the cooldown it runs again.
        let third = match_events(
            &a,
            &[mail("m3", "a@epam.com", "", "")],
            &[],
            &HashSet::new(),
            &mut state,
            1_000 + 600,
        );
        assert_eq!(third, vec![("e".to_string(), "m3".to_string())]);

        // 30 runs an hour over many automations; the 31st waits for the hour to pass.
        let many: Vec<Automation> = (0..40)
            .map(|i| event(&format!("x{i}"), EventKind::MailFrom, &["cap.com"], &[]))
            .collect();
        let mut state = State::default();
        let msg = [mail("c1", "a@cap.com", "", "")];
        let got = match_events(&many, &msg, &[], &HashSet::new(), &mut state, 10_000);
        assert_eq!(got.len(), HOURLY_CAP);
        assert!(state
            .skipped
            .iter()
            .any(|s| s.reason == "Connect already started 30 automation runs this hour."));
        state.in_progress.clear();
        let later = match_events(
            &many,
            &[mail("c2", "a@cap.com", "", "")],
            &[],
            &HashSet::new(),
            &mut state,
            10_000 + 3_601,
        );
        assert_eq!(later.len(), HOURLY_CAP);
    }

    #[test]
    fn no_overlap_while_run_in_progress() {
        let a = vec![event("e", EventKind::MailFrom, &["epam.com"], &[])];
        let mut state = State::default();
        state.in_progress.insert("e".into());
        let got = match_events(
            &a,
            &[mail("m1", "a@epam.com", "", "")],
            &[],
            &HashSet::new(),
            &mut state,
            1_000,
        );
        assert!(got.is_empty());
        assert_eq!(
            state.skipped.last().unwrap().reason,
            "An earlier run of this automation is still in progress."
        );
        // Once it finishes the next message runs; the skipped one is not queued behind it.
        state.in_progress.clear();
        let next = match_events(
            &a,
            &[mail("m2", "a@epam.com", "", "")],
            &[],
            &HashSet::new(),
            &mut state,
            5_000,
        );
        assert_eq!(next, vec![("e".to_string(), "m2".to_string())]);
    }

    #[test]
    fn a_long_sleep_with_the_app_open_is_a_missed_slot_not_an_on_time_run() {
        let mut a = schedule(&[1, 2, 3, 4, 5], "08:45");
        let slot = ts("2026-03-24T08:45:00Z");
        let yesterday = ts("2026-03-23T08:45:00Z");
        let started = ts("2026-03-24T07:00:00Z"); // open before the slot
        let woke = ts("2026-03-24T19:45:00Z"); // the computer slept for 11 h
        a.catch_up = false;
        assert_eq!(due(&a, yesterday, woke, "UTC", started), Due::No);
        a.catch_up = true;
        assert_eq!(due(&a, yesterday, woke, "UTC", started), Due::CatchUp);
        assert_eq!(due(&a, slot, woke, "UTC", started), Due::No);
        // Over 12 h late is skipped even with catch up on.
        assert_eq!(
            due(&a, yesterday, ts("2026-03-24T21:00:00Z"), "UTC", started),
            Due::No
        );
        // Within 15 minutes it is still on time.
        assert_eq!(
            due(&a, yesterday, ts("2026-03-24T08:59:00Z"), "UTC", started),
            Due::Now
        );
    }

    #[test]
    fn dst_gap_runs_after_the_gap_and_a_fold_runs_once() {
        let daily = schedule(&[1, 2, 3, 4, 5, 6, 7], "02:30");
        // 2026-03-29 02:30 does not exist in Berlin: the run moves to 03:00 CEST.
        let gap = next_run(&daily, ts("2026-03-28T12:00:00Z"), "Europe/Berlin").unwrap();
        assert_eq!(gap, ts("2026-03-29T01:00:00Z"));
        // 2026-10-25 02:30 happens twice: the first one counts, and the next run is a day later.
        let fold = next_run(&daily, ts("2026-10-24T12:00:00Z"), "Europe/Berlin").unwrap();
        assert_eq!(fold, ts("2026-10-25T00:30:00Z"));
        assert_eq!(
            next_run(&daily, fold, "Europe/Berlin"),
            Some(ts("2026-10-26T01:30:00Z"))
        );
    }

    #[test]
    fn v1_saved_automation_json_deserializes_with_intact_defaults() {
        let old = serde_json::json!({
            "id": "a1", "name": "Morning brief", "enabled": true,
            "trigger": {"kind": "schedule", "days": [1,2,3,4,5], "time": "08:45"},
            "read": {"calendarToday": true, "needsReply": true},
            "prompt": "Brief me.", "deliver": {"today": true}
        });
        let parsed: Automation = serde_json::from_value(old).unwrap();
        assert_eq!(parsed.name, "Morning brief");
        assert!(parsed.deliver.today);

        // Also verify v2 schedule everyHours normalization & 5-family triggers deserialize:
        let v2 = serde_json::json!({
            "id": "a2", "name": "Intra-day check", "enabled": true,
            "trigger": {"kind": "schedule", "days": [1,2,3,4,5], "time": "09:00", "everyHours": 2, "windowEnd": "19:00"},
            "read": {"overnightMessages": true, "twinActivity": true, "tasksCompletedDays": 7, "knowledgeVault": true},
            "prompt": "Check updates.",
            "deliver": {"report": true, "createTasks": true, "stageVaultNote": true}
        });
        let parsed_v2: Automation = serde_json::from_value(v2).unwrap();
        let Trigger::Schedule { ref days, .. } = parsed_v2.trigger else {
            panic!("expected schedule");
        };
        assert_eq!(days, &[1, 2, 3, 4, 5]);
        let reserialized = serde_json::to_value(&parsed_v2).unwrap();
        assert_eq!(reserialized["trigger"]["everyMins"], 120);
        assert_eq!(reserialized["trigger"]["windowEnd"], "19:00");
        assert_eq!(reserialized["deliver"]["report"], true);
        assert_eq!(reserialized["read"]["knowledgeVault"], true);

        for ev in [
            "channel_message",
            "meeting_soon",
            "meeting_transcript_ready",
            "message_flagged",
            "task_overdue",
        ] {
            let parsed_ev: EventKind = serde_json::from_value(serde_json::json!(ev)).unwrap();
            assert_eq!(serde_json::to_value(parsed_ev).unwrap(), ev);
        }
        let manual: Trigger =
            serde_json::from_value(serde_json::json!({"kind": "manual"})).unwrap();
        assert_eq!(
            serde_json::to_value(manual).unwrap(),
            serde_json::json!({"kind": "manual"})
        );
    }

    #[test]
    fn five_family_event_triggers_match_without_duplicates() {
        let automations = vec![
            Automation {
                id: "chan".into(),
                name: "Channel release".into(),
                prompt: "Check release thread.".into(),
                trigger: Trigger::Event {
                    event: EventKind::ChannelMessage,
                    senders: Vec::new(),
                    channels: vec!["team-eng:chan-rel".into()],
                    channel_patterns: Vec::new(),
                    keywords: vec!["deploy".into()],
                    unanswered_mins: None,
                    before_mins: None,
                    scope: None,
                    mention_or_name: false,
                    recipient_filter: RecipientFilter::default(),
                    keyword_scope: KeywordScope::default(),
                    patterns: Vec::new(),
                },
                ..Automation::default()
            },
            Automation {
                id: "soon".into(),
                name: "Prep 15m before".into(),
                prompt: "Prep me.".into(),
                trigger: Trigger::Event {
                    event: EventKind::MeetingSoon,
                    senders: Vec::new(),
                    channels: Vec::new(),
                    channel_patterns: Vec::new(),
                    keywords: vec!["architecture".into()],
                    unanswered_mins: None,
                    before_mins: None, // default 15 mins
                    scope: None,
                    mention_or_name: false,
                    recipient_filter: RecipientFilter::default(),
                    keyword_scope: KeywordScope::default(),
                    patterns: Vec::new(),
                },
                ..Automation::default()
            },
            Automation {
                id: "transcript".into(),
                name: "Transcript ready".into(),
                prompt: "Extract action items.".into(),
                trigger: Trigger::Event {
                    event: EventKind::MeetingTranscriptReady,
                    senders: Vec::new(),
                    channels: Vec::new(),
                    channel_patterns: Vec::new(),
                    keywords: Vec::new(),
                    unanswered_mins: None,
                    before_mins: None,
                    scope: None,
                    mention_or_name: false,
                    recipient_filter: RecipientFilter::default(),
                    keyword_scope: KeywordScope::default(),
                    patterns: Vec::new(),
                },
                ..Automation::default()
            },
            Automation {
                id: "flagged".into(),
                name: "Flagged follow-up".into(),
                prompt: "Follow up.".into(),
                trigger: Trigger::Event {
                    event: EventKind::MessageFlagged,
                    senders: Vec::new(),
                    channels: Vec::new(),
                    channel_patterns: Vec::new(),
                    keywords: Vec::new(),
                    unanswered_mins: None,
                    before_mins: None,
                    scope: None,
                    mention_or_name: false,
                    recipient_filter: RecipientFilter::default(),
                    keyword_scope: KeywordScope::default(),
                    patterns: Vec::new(),
                },
                ..Automation::default()
            },
            Automation {
                id: "overdue".into(),
                name: "Overdue mine".into(),
                prompt: "Nudge overdue task.".into(),
                trigger: Trigger::Event {
                    event: EventKind::TaskOverdue,
                    senders: Vec::new(),
                    channels: Vec::new(),
                    channel_patterns: Vec::new(),
                    keywords: Vec::new(),
                    unanswered_mins: None,
                    before_mins: None,
                    scope: Some("mine".into()),
                    mention_or_name: false,
                    recipient_filter: RecipientFilter::default(),
                    keyword_scope: KeywordScope::default(),
                    patterns: Vec::new(),
                },
                ..Automation::default()
            },
        ];
        let now = 10_000;
        let chan_msg = MessageIn {
            id: "cm-1".into(),
            channel: "chat".into(),
            is_channel: true,
            channel_ref: "team-eng:chan-rel".into(),
            channel_name: "Release".into(),
            from_name: "Jordan Lee".into(),
            title: "Release".into(),
            text: "Ready to deploy v2.4?".into(),
            at: now - 10,
            ..MessageIn::default()
        };
        let flagged_msg = MessageIn {
            id: "fm-1".into(),
            channel: "mail".into(),
            from_address: "priya@example.test".into(),
            title: "Roadmap".into(),
            text: "Please check section 3".into(),
            flagged: true,
            at: now - 60,
            ..MessageIn::default()
        };
        let batch = EventBatch {
            new_messages: &[chan_msg],
            newly_flagged: &[flagged_msg],
            upcoming_events: &[
                UpcomingMeetingIn {
                    id: "ev-soon".into(),
                    title: "Architecture review".into(),
                    start: now + 12 * 60, // within default 15m
                },
                UpcomingMeetingIn {
                    id: "ev-far".into(),
                    title: "Architecture deep dive".into(),
                    start: now + 40 * 60, // outside 15m
                },
            ],
            ready_transcripts: &[MeetingIn {
                id: "mtg-ready".into(),
                title: "Sprint sync".into(),
            }],
            overdue_tasks: &[
                TaskIn {
                    id: "t-mine".into(),
                    text: "Send Q4 roadmap".into(),
                    is_mine: true,
                },
                TaskIn {
                    id: "t-other".into(),
                    text: "Someone else's task".into(),
                    is_mine: false,
                },
            ],
            ..EventBatch::default()
        };
        let mut state = State::default();
        let fired = match_event_batch(&automations, &batch, &mut state, now);
        assert_eq!(
            fired,
            vec![
                ("chan".to_string(), "cm-1".to_string()),
                ("soon".to_string(), "ev-soon".to_string()),
                ("transcript".to_string(), "mtg-ready".to_string()),
                ("flagged".to_string(), "fm-1".to_string()),
                ("overdue".to_string(), "t-mine".to_string()),
            ]
        );
        // Second evaluation with identical events fires nothing (duplicate guard).
        state.in_progress.clear();
        assert!(match_event_batch(&automations, &batch, &mut state, now + 1200).is_empty());
    }

    #[test]
    fn tasks_overdue_together_each_start_a_run_once_the_cooldown_lets_them() {
        let overdue = [event("overdue", EventKind::TaskOverdue, &[], &[])];
        let task = |id: &str| TaskIn {
            id: id.into(),
            text: "Send the plan".into(),
            is_mine: true,
        };
        let tasks = [task("t-1"), task("t-2")];
        let batch = EventBatch {
            overdue_tasks: &tasks,
            ..EventBatch::default()
        };
        let pair = |source: &str| vec![("overdue".to_string(), source.to_string())];
        let mut state = State::default();
        // Midnight: both become overdue in the same round. One starts; the other waits.
        let now = 100_000;
        assert_eq!(
            match_event_batch(&overdue, &batch, &mut state, now),
            pair("t-1")
        );
        // The run ends; the cooldown still holds the second back, noted once.
        state.in_progress.clear();
        assert!(match_event_batch(&overdue, &batch, &mut state, now + 15).is_empty());
        assert!(match_event_batch(&overdue, &batch, &mut state, now + 30).is_empty());
        let held: Vec<&str> = state.skipped.iter().map(|s| s.source_id.as_str()).collect();
        assert_eq!(held, ["t-2"]);
        // After the cooldown it starts, and neither starts again.
        assert_eq!(
            match_event_batch(&overdue, &batch, &mut state, now + COOLDOWN_SECS),
            pair("t-2")
        );
        state.in_progress.clear();
        let later = now + 3 * COOLDOWN_SECS;
        assert!(match_event_batch(&overdue, &batch, &mut state, later).is_empty());

        // A new message held back by the cooldown is not offered again: it is dropped.
        let from = [event("from", EventKind::MailFrom, &["@example.test"], &[])];
        let burst = [
            mail("m-1", "ann@example.test", "Plan", "one"),
            mail("m-2", "ann@example.test", "Plan", "two"),
        ];
        let mut state = State::default();
        assert_eq!(
            match_events(&from, &burst, &[], &HashSet::new(), &mut state, now),
            vec![("from".to_string(), "m-1".to_string())]
        );
        state.in_progress.clear();
        assert!(match_events(&from, &burst, &[], &HashSet::new(), &mut state, later).is_empty());
    }

    /// One message of each §5.4.1 surface, all critical: a 1:1 chat, a group chat, a team
    /// channel post and an Outlook mail.
    fn surfaces() -> Vec<MessageIn> {
        let rec = |id: &str, source: &str, data: serde_json::Value| Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: source.into(),
            revision: "v1".into(),
            updated_at: 1,
            data,
        };
        [
            rec(
                "dm",
                "chat:19:dm",
                serde_json::json!({"channel": "chat", "chatType": "oneOnOne", "chatId": "19:dm",
                    "from": "Sam Okafor", "title": "Sam Okafor", "text": "Can you check the rollout?", "at": 10}),
            ),
            rec(
                "group",
                "chat:19:group",
                serde_json::json!({"channel": "chat", "chatType": "group", "chatId": "19:group",
                    "from": "Sam Okafor", "title": "Launch crew", "text": "Can you check the rollout?", "at": 10}),
            ),
            rec(
                "channel",
                "channel:team-eng:chan-rel",
                serde_json::json!({"channel": "chat", "chatKind": "team_channel", "chatType": "channel",
                    "teamId": "team-eng", "channelId": "chan-rel", "from": "Sam Okafor",
                    "title": "Release", "text": "Can you check the rollout?", "at": 10}),
            ),
            rec(
                "mail",
                "mail:inbox",
                serde_json::json!({"channel": "mail", "from": "Sam Okafor", "fromAddress": "sam@example.org",
                    "title": "Rollout", "text": "Can you check the rollout?", "at": 10}),
            ),
        ]
        .iter()
        .map(MessageIn::from_record)
        .collect()
    }

    fn scoped(kind: EventKind, senders: &[&str], scope: Option<&str>) -> Automation {
        let mut a = event("e", kind, senders, &[]);
        if let Trigger::Event { scope: s, .. } = &mut a.trigger {
            *s = scope.map(String::from);
        }
        a
    }

    /// The messages that start `a`, each on its own (so the cooldown after one run holds back
    /// none of the others).
    fn fired(a: &Automation, messages: &[MessageIn]) -> Vec<String> {
        let critical: HashSet<String> = messages.iter().map(|m| m.id.clone()).collect();
        messages
            .iter()
            .flat_map(|m| {
                match_events(
                    std::slice::from_ref(a),
                    std::slice::from_ref(m),
                    &[],
                    &critical,
                    &mut State::default(),
                    1_000,
                )
            })
            .map(|(_, source)| source)
            .collect()
    }

    #[test]
    fn message_triggers_match_only_their_scope() {
        let all = surfaces();
        for (scope, want) in [
            (None, vec!["dm", "group", "channel", "mail"]),
            (Some("dm"), vec!["dm"]),
            (Some("group"), vec!["group"]),
            (Some("channel"), vec!["channel"]),
            (Some("mail"), vec!["mail"]),
        ] {
            let a = scoped(EventKind::Critical, &[], scope);
            assert!(validate(&a).is_ok(), "{scope:?}");
            assert_eq!(fired(&a, &all), want, "critical scoped to {scope:?}");
        }
        let group_only = scoped(EventKind::ChatFrom, &["Sam Okafor"], Some("group"));
        assert_eq!(fired(&group_only, &all), vec!["group"]);
        let dm_only = scoped(EventKind::ChatFrom, &["Sam Okafor"], Some("dm"));
        assert_eq!(fired(&dm_only, &all), vec!["dm"]);

        // A scope must fit its trigger; task_overdue keeps its own values.
        for (kind, senders, scope) in [
            (EventKind::MailFrom, &["@example.org"][..], "mail"),
            (EventKind::ChatFrom, &["Sam Okafor"][..], "dm"),
            (EventKind::ChatFrom, &["Sam Okafor"][..], "group"),
            (EventKind::ChannelMessage, &[][..], "channel"),
            (EventKind::MessageFlagged, &[][..], "mail"),
            (EventKind::TaskOverdue, &[][..], "mine"),
            (EventKind::TaskOverdue, &[][..], "delegated"),
        ] {
            assert!(
                validate(&scoped(kind, senders, Some(scope))).is_ok(),
                "{kind:?} {scope}"
            );
        }
        for (kind, senders, scope) in [
            (EventKind::MailFrom, &["@example.org"][..], "dm"),
            (EventKind::ChatFrom, &["Sam Okafor"][..], "channel"),
            (EventKind::ChatFrom, &["Sam Okafor"][..], "mail"),
            (EventKind::ChannelMessage, &[][..], "group"),
            (EventKind::Critical, &[][..], "everywhere"),
            (EventKind::TaskOverdue, &[][..], "dm"),
            (EventKind::MeetingEnded, &[][..], "dm"),
        ] {
            let err = validate(&scoped(kind, senders, Some(scope))).unwrap_err();
            assert_eq!(err.field.as_deref(), Some("scope"), "{kind:?} {scope}");
        }
    }

    #[test]
    fn a_mention_or_name_filter_needs_an_at_mention_or_the_users_name() {
        let parse = |trigger: serde_json::Value| -> Automation {
            serde_json::from_value(serde_json::json!({"id": "m", "name": "Mentions",
                "enabled": true, "prompt": "Prepare a reply.", "trigger": trigger}))
            .unwrap()
        };
        let a = parse(serde_json::json!({"kind": "event", "event": "chat_from",
            "senders": ["Sam Okafor"], "scope": "group", "mentionOrName": true}));
        assert!(validate(&a).is_ok());
        assert_eq!(
            serde_json::to_value(&a).unwrap()["trigger"]["mentionOrName"],
            true
        );
        let unfiltered = parse(serde_json::json!({"kind": "event", "event": "chat_from",
            "senders": ["Sam Okafor"], "scope": "group"}));
        assert!(
            serde_json::to_value(&unfiltered).unwrap()["trigger"]
                .get("mentionOrName")
                .is_none(),
            "left out when off"
        );

        let group = |id: &str, text: &str, mentions_me: bool| {
            MessageIn::from_record(&Record {
                id: id.into(),
                kind: "message".into(),
                connection_id: Some("acct".into()),
                workspace_id: None,
                source: "chat:19:group".into(),
                revision: "v1".into(),
                updated_at: 1,
                data: serde_json::json!({"channel": "chat", "chatType": "group",
                    "chatId": "19:group", "from": "Sam Okafor", "title": "Launch crew",
                    "text": text, "mentionsMe": mentions_me, "at": 10}),
            })
        };
        let messages = [
            group("plain", "Lunch is here", false),
            group("at", "Can you check the rollout?", true),
            group("name", "Taylor, can you check the rollout?", false),
            group("link", "Notes: https://example.org/taylor/notes", false),
        ];
        let aliases = vec!["Taylor".to_string()];
        let fired_with = |a: &Automation| -> Vec<String> {
            messages
                .iter()
                .flat_map(|m| {
                    match_event_batch(
                        std::slice::from_ref(a),
                        &EventBatch {
                            new_messages: std::slice::from_ref(m),
                            me_aliases: &aliases,
                            ..EventBatch::default()
                        },
                        &mut State::default(),
                        1_000,
                    )
                })
                .map(|(_, source)| source)
                .collect()
        };
        assert_eq!(fired_with(&a), vec!["at", "name"]);
        assert_eq!(fired_with(&unfiltered), vec!["plain", "at", "name", "link"]);

        // Only message triggers take the filter.
        let meeting = parse(
            serde_json::json!({"kind": "event", "event": "meeting_ended",
            "mentionOrName": true}),
        );
        let err = validate(&meeting).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("mentionOrName"));
    }

    #[test]
    fn tracking_lists_prune_stale_entries_by_age_without_refiring_still_open_overdue_tasks() {
        let mut state = State {
            fired_sources: vec!["auto-1:legacy-msg".into(), "auto-1:task-open".into()],
            seen_transcripts: vec!["mtg-old".into(), "mtg-recent".into()],
            ..State::default()
        };
        let t0 = 1_700_000_000;
        let overdue = [TaskIn {
            id: "task-open".into(),
            text: "Ship release".into(),
            is_mine: true,
        }];
        let a = Automation {
            id: "auto-1".into(),
            name: "Overdue".into(),
            enabled: true,
            trigger: Trigger::Event {
                event: EventKind::TaskOverdue,
                senders: vec![],
                channels: vec![],
                channel_patterns: Vec::new(),
                keywords: vec![],
                unanswered_mins: None,
                before_mins: None,
                scope: None,
                mention_or_name: false,
                recipient_filter: RecipientFilter::default(),
                keyword_scope: KeywordScope::default(),
                patterns: Vec::new(),
            },
            prompt: "Check".into(),
            ..Automation::default()
        };

        // Migrates legacy lists into timestamped maps at t0.
        assert!(match_event_batch(
            std::slice::from_ref(&a),
            &EventBatch {
                overdue_tasks: &overdue,
                ..EventBatch::default()
            },
            &mut state,
            t0,
        )
        .is_empty());
        state.prune_seen_transcripts(t0);
        assert!(state.fired_sources.is_empty());
        assert!(state.seen_transcripts.is_empty());
        // Age `mtg-old` back before t0 so after retention only `mtg-recent` updated later stays.
        state.seen_transcript_at.insert("mtg-old".into(), t0);

        // Advance 10 days: `task-open` is still overdue so its timestamp refreshes; `mtg-recent` seen now.
        let t1 = t0 + 10 * 86_400;
        state.seen_transcript_at.insert("mtg-recent".into(), t1);
        assert!(match_event_batch(
            std::slice::from_ref(&a),
            &EventBatch {
                overdue_tasks: &overdue,
                ..EventBatch::default()
            },
            &mut state,
            t1,
        )
        .is_empty());

        // Advance past 14d from t0 (16d after t0, 6d after t1):
        // - `auto-1:legacy-msg` and `mtg-old` are pruned by age.
        // - `auto-1:task-open` stays and NEVER re-fires while `task-open` remains open!
        let t2 = t0 + 16 * 86_400;
        assert!(match_event_batch(
            std::slice::from_ref(&a),
            &EventBatch {
                overdue_tasks: &overdue,
                ..EventBatch::default()
            },
            &mut state,
            t2,
        )
        .is_empty());
        state.prune_seen_transcripts(t2);
        assert!(!state.fired_source_at.contains_key("auto-1:legacy-msg"));
        assert!(state.fired_source_at.contains_key("auto-1:task-open"));
        assert!(!state.seen_transcript_at.contains_key("mtg-old"));
        assert!(state.seen_transcript_at.contains_key("mtg-recent"));
    }

    /// A mail workflow with outcomes (`budget` mail from example.test).
    fn outcome_workflow() -> Automation {
        let mut a = event(
            "budget",
            EventKind::MailFrom,
            &["@example.test"],
            &["budget"],
        );
        a.outcomes = vec![outcome("approve", "ask_approval", None)];
        a
    }
    fn mail_in(id: &str, conversation: &str) -> MessageIn {
        MessageIn {
            conversation: conversation.into(),
            ..mail(id, "ann@example.test", "Budget request", "Please approve.")
        }
    }
    fn offered(
        a: &[Automation],
        messages: &[MessageIn],
        state: &mut State,
        now: i64,
    ) -> Vec<String> {
        match_event_batch(
            a,
            &EventBatch {
                new_messages: messages,
                ..EventBatch::default()
            },
            state,
            now,
        )
        .into_iter()
        .map(|(_, source)| source)
        .collect()
    }

    #[test]
    fn mail_record_carries_its_conversation_key() {
        let m = MessageIn::from_record(&Record {
            id: "m-1".into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "mail".into(),
            revision: "v1".into(),
            updated_at: 1,
            data: serde_json::json!({"channel": "mail", "conversationId": "conv-1"}),
        });
        assert_eq!(m.conversation, "mail:conv-1");
    }

    #[test]
    fn outcome_workflow_offers_two_mails_of_one_round_from_different_conversations() {
        let a = [outcome_workflow()];
        let mut state = State::default();
        let now = 100_000;
        let round = [mail_in("m-1", "mail:c1"), mail_in("m-2", "mail:c2")];
        // The first starts; the second is held back by the run in progress, not dropped.
        assert_eq!(offered(&a, &round, &mut state, now), ["m-1"]);
        // Still running: the second stays held back.
        assert!(offered(&a, &[], &mut state, now + 15).is_empty());
        // The first run ends: the second is offered on the next round with no cooldown
        // wait, because it is another conversation.
        state.in_progress.clear();
        assert_eq!(offered(&a, &[], &mut state, now + 30), ["m-2"]);
        state.in_progress.clear();
        assert!(offered(&a, &round, &mut state, now + 45).is_empty());
        // Held back once: noted once.
        let held: Vec<&str> = state.skipped.iter().map(|s| s.source_id.as_str()).collect();
        assert_eq!(held, ["m-2"]);
    }

    #[test]
    fn outcome_workflow_cools_down_per_conversation_then_offers_the_follow_up() {
        let a = [outcome_workflow()];
        let mut state = State::default();
        let now = 100_000;
        assert_eq!(
            offered(&a, &[mail_in("m-1", "mail:c1")], &mut state, now),
            ["m-1"]
        );
        state.in_progress.clear();
        // A follow-up in the same thread within 10 minutes is held back.
        assert!(offered(&a, &[mail_in("m-2", "mail:c1")], &mut state, now + 60).is_empty());
        // Another thread is not.
        assert_eq!(
            offered(&a, &[mail_in("m-3", "mail:c2")], &mut state, now + 90),
            ["m-3"]
        );
        state.in_progress.clear();
        assert!(offered(&a, &[], &mut state, now + COOLDOWN_SECS - 1).is_empty());
        // After the cooldown the follow-up is offered.
        assert_eq!(offered(&a, &[], &mut state, now + COOLDOWN_SECS), ["m-2"]);
    }

    #[test]
    fn outcome_workflow_drops_a_held_back_mail_after_the_retention() {
        let a = [outcome_workflow()];
        let mut state = State::default();
        let now = 100_000;
        state.in_progress.insert("budget".into());
        assert!(offered(&a, &[mail_in("m-1", "mail:c1")], &mut state, now).is_empty());
        assert!(!state.pending.is_empty());
        state.in_progress.clear();
        let later = now + TRACKING_RETENTION_SECS + 1;
        assert!(offered(&a, &[], &mut state, later).is_empty());
        assert!(state.pending.is_empty());
    }

    #[test]
    fn outcome_workflow_never_offers_a_run_mail_again_after_a_restart() {
        let a = [outcome_workflow()];
        let mut state = State::default();
        let now = 100_000;
        let round = [mail_in("m-1", "mail:c1"), mail_in("m-2", "mail:c2")];
        assert_eq!(offered(&a, &round, &mut state, now), ["m-1"]);
        // Restart: the state is saved and loaded; nothing is in progress any more.
        let saved = serde_json::to_value(&state).unwrap();
        let mut state: State = serde_json::from_value(saved).unwrap();
        assert!(state.in_progress.is_empty());
        // The held-back mail survived; the one already run is never offered again.
        assert_eq!(offered(&a, &round, &mut state, now + 30), ["m-2"]);
        let saved = serde_json::to_value(&state).unwrap();
        let mut state: State = serde_json::from_value(saved).unwrap();
        let later = now + 3 * COOLDOWN_SECS;
        assert!(offered(&a, &round, &mut state, later).is_empty());
        assert!(state.pending.is_empty());
    }

    #[test]
    fn held_back_mail_is_cleared_by_forget_and_by_another_account() {
        let a = [outcome_workflow()];
        let mut state = State::default();
        state.in_progress.insert("budget".into());
        offered(&a, &[mail_in("m-1", "mail:c1")], &mut state, 100_000);
        assert_eq!(pending_count(&state), 1);
        state.forget("budget");
        assert!(state.pending.is_empty());
        state.in_progress.insert("budget".into());
        offered(&a, &[mail_in("m-2", "mail:c1")], &mut state, 100_000);
        assert_eq!(pending_count(&state), 1);
        state.connection_id = Some("acct-1".into());
        state.follow_account("acct-2");
        assert!(state.pending.is_empty());
    }

    fn pending_count(state: &State) -> usize {
        state.pending.values().map(Vec::len).sum()
    }
    fn meaning(source: &str, since: i64, version: Option<&str>) -> Pending {
        Pending {
            source_id: source.into(),
            reason: PendingReason::Meaning,
            since,
            version: version.map(String::from),
            conversation: String::new(),
        }
    }

    #[test]
    fn old_held_back_state_loads_as_cooldown_pending() {
        let state: State = serde_json::from_value(serde_json::json!({
            "heldBack": {"budget:m-1": {"at": 5, "conversation": "mail:c1"}}
        }))
        .unwrap();
        assert_eq!(
            state.pending.get("budget"),
            Some(&vec![Pending {
                source_id: "m-1".into(),
                reason: PendingReason::Cooldown,
                since: 5,
                version: None,
                conversation: "mail:c1".into(),
            }])
        );
    }

    #[test]
    fn old_held_back_state_round_trips_byte_identical() {
        let old = r#"{"initialized":true,"connectionId":"acct","seenMessages":["m-1","m-2"],"seenFlagged":[],"transcriptsInitialized":false,"seenTranscriptAt":{},"transcriptsReadyAt":{},"lastMeetingCheck":null,"lastSlot":{},"fired":{"budget":9},"firedSourceAt":{"budget:m-0":9},"runs":[9],"skipped":[],"heldBack":{"budget:m-1":{"at":5,"conversation":"mail:c1"},"other:m-2":{"at":6,"conversation":"m-2"}},"firedConversation":{"budget:mail:c0":9},"unreadRetry":{"budget:m-0":9}}"#;
        let state: State = serde_json::from_str(old).unwrap();
        assert_eq!(pending_count(&state), 2);
        assert_eq!(serde_json::to_string(&state).unwrap(), old);
        // Without any held-back entry neither key is written.
        let empty = serde_json::to_value(State::default()).unwrap();
        assert!(empty.get("heldBack").is_none() && empty.get("pending").is_none());
    }

    #[test]
    fn held_back_flow_id_with_colon_loads_under_its_flow() {
        let mut state = State::default();
        let held = |source: &str| Pending {
            source_id: source.into(),
            reason: PendingReason::Cooldown,
            since: 5,
            version: None,
            conversation: "mail:c1".into(),
        };
        state.pending.insert("a:b".into(), vec![held("s:1")]);
        state.pending.insert("plain".into(), vec![held("m:2")]);
        let v = serde_json::to_value(&state).unwrap();
        // A flow id without a colon keeps the old shape exactly.
        assert_eq!(
            v["heldBack"]["plain:m:2"],
            serde_json::json!({"at": 5, "conversation": "mail:c1"})
        );
        let back: State = serde_json::from_value(v).unwrap();
        assert_eq!(back.pending, state.pending);
    }

    #[test]
    fn meaning_pending_is_written_under_pending_and_loads_back() {
        let mut state = State::default();
        state
            .pending
            .insert("budget".into(), vec![meaning("m-1", 5, Some("v1"))]);
        let v = serde_json::to_value(&state).unwrap();
        assert!(v.get("heldBack").is_none());
        assert_eq!(
            v["pending"],
            serde_json::json!({"budget": [{"sourceId": "m-1", "reason": "meaning", "since": 5, "version": "v1"}]})
        );
        let back: State = serde_json::from_value(v).unwrap();
        assert_eq!(back.pending, state.pending);
    }

    #[test]
    fn released_lets_a_yes_through_drops_a_no_and_keeps_the_unjudged() {
        let mut state = State::default();
        state.pending.insert(
            "budget".into(),
            vec![
                meaning("yes", 1, None),
                meaning("no", 2, None),
                meaning("later", 3, None),
            ],
        );
        let judged = |_: &str, s: &str| match s {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        };
        assert_eq!(
            state.released(&judged),
            [("budget".to_string(), "yes".to_string())]
        );
        assert_eq!(pending_count(&state), 3, "released only looks");
        assert_eq!(
            state.settle_judged(&judged),
            [("budget".to_string(), "yes".to_string())]
        );
        assert_eq!(state.pending["budget"], [meaning("later", 3, None)]);
        assert!(state.waiting().contains("budget:later"));
    }

    /// A held-back (cooldown) entry is kept as the old `heldBack` was: through a flow switched
    /// off and a message that left the cache, dropped only by the retention, delete and another
    /// account. A dropped waiting entry is returned, so its mail can go back to the rule.
    #[test]
    fn held_back_entries_survive_flow_off_and_cache_and_prune_returns_what_it_drops() {
        let mut off = outcome_workflow();
        off.enabled = false;
        let cooldown = Pending {
            reason: PendingReason::Cooldown,
            ..meaning("held", 1, None)
        };
        let mut state = State::default();
        state.pending.insert(
            "budget".into(),
            vec![cooldown.clone(), meaning("waiting", 1, None)],
        );
        let dropped = state.prune_pending(&[off], &|_| None, &HashSet::new());
        assert_eq!(state.pending["budget"], [cooldown]);
        assert_eq!(dropped, [("budget".to_string(), "waiting".to_string())]);
        // Deleted, it goes with its flow.
        let dropped = state.prune_pending(&[], &|_| None, &HashSet::new());
        assert!(state.pending.is_empty());
        assert_eq!(dropped, [("budget".to_string(), "held".to_string())]);
    }

    #[test]
    fn pending_dropped_on_prune_disable_delete_version_change_account_change() {
        let on = outcome_workflow();
        let mut off = outcome_workflow();
        off.id = "off".into();
        off.enabled = false;
        let flows = [on.clone(), off];
        let version_of = |a: &Automation| (a.id == "budget").then(|| "v2".to_string());
        let mut state = State::default();
        state.pending.insert(
            "budget".into(),
            vec![
                meaning("kept", 1, Some("v2")),
                meaning("old-version", 1, Some("v1")),
                meaning("pruned", 1, Some("v2")),
            ],
        );
        state
            .pending
            .insert("off".into(), vec![meaning("kept", 1, None)]);
        state
            .pending
            .insert("deleted".into(), vec![meaning("kept", 1, None)]);
        let cached: HashSet<String> = ["kept".to_string(), "old-version".to_string()].into();
        state.prune_pending(&flows, &version_of, &cached);
        assert_eq!(
            state.pending.keys().collect::<Vec<_>>(),
            ["budget"],
            "switched off and deleted flows lose theirs"
        );
        assert_eq!(state.pending["budget"], [meaning("kept", 1, Some("v2"))]);
        // The retention prunes a waiting entry as it prunes a held-back one.
        state.prune_fired_sources(&HashSet::new(), 1 + TRACKING_RETENTION_SECS + 1);
        assert!(state.pending.is_empty());
        // Deleting the flow and another account drop it too.
        state
            .pending
            .insert("budget".into(), vec![meaning("kept", 1, None)]);
        state.forget("budget");
        assert!(state.pending.is_empty());
        state
            .pending
            .insert("budget".into(), vec![meaning("kept", 1, None)]);
        state.connection_id = Some("acct-1".into());
        state.follow_account("acct-2");
        assert!(state.pending.is_empty());
    }

    #[test]
    fn a_waiting_message_never_starts_its_flow() {
        let a = [outcome_workflow()];
        let mut state = State::default();
        state
            .pending
            .insert("budget".into(), vec![meaning("m-1", 100_000, None)]);
        let waiting = state.waiting();
        let fired = match_event_batch(
            &a,
            &EventBatch {
                new_messages: &[mail_in("m-1", "mail:c1")],
                waiting: Some(&waiting),
                ..EventBatch::default()
            },
            &mut state,
            100_000,
        );
        assert!(fired.is_empty());
        assert!(state.runs.is_empty() && state.skipped.is_empty());
        assert_eq!(state.pending["budget"], [meaning("m-1", 100_000, None)]);
    }

    /// Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[test]
    fn contract_fixtures_automation_state_pending() {
        let state: State = serde_json::from_value(serde_json::json!({
            "initialized": true,
            "connectionId": "acct",
            "seenMessages": ["m-1", "m-2"],
            "heldBack": {"budget:m-2": {"at": 1765000100, "conversation": "mail:c2"}},
            "pending": {"budget": [{"sourceId": "m-1", "reason": "meaning", "since": 1765000000, "version": "v1"}]}
        }))
        .unwrap();
        crate::plugins::testkit::contract_fixture(
            "automation-state-pending.json",
            &serde_json::to_value(&state).unwrap(),
        );
    }

    #[test]
    fn an_unreadable_mail_is_offered_once_more_then_given_up() {
        let a = [outcome_workflow()];
        let mut state = State::default();
        let now = 100_000;
        assert_eq!(
            offered(&a, &[mail_in("m-1", "mail:c1")], &mut state, now),
            ["m-1"]
        );
        assert_eq!(
            state.run_key("budget", "m-1"),
            "automation:budget:event:m-1"
        );
        state.in_progress.clear();
        // The run could not read it: one more try, on the next round, cooldown or not.
        assert!(state.offer_unread_again("budget", "m-1", "mail:c1", now + 5));
        let saved = serde_json::to_value(&state).unwrap();
        let mut state: State = serde_json::from_value(saved).unwrap();
        assert_eq!(offered(&a, &[], &mut state, now + 15), ["m-1"]);
        // The retry is its own run.
        assert_eq!(
            state.run_key("budget", "m-1"),
            "automation:budget:event:m-1:retry"
        );
        state.in_progress.clear();
        // Unreadable again: given up, never offered again.
        assert!(!state.offer_unread_again("budget", "m-1", "mail:c1", now + 30));
        assert!(offered(&a, &[], &mut state, now + 45).is_empty());
        assert!(offered(&a, &[], &mut state, now + 3 * COOLDOWN_SECS).is_empty());
        // Cleared with the automation, and out of saved state for everyone else.
        state.forget("budget");
        assert!(serde_json::to_value(&state)
            .unwrap()
            .get("unreadRetry")
            .is_none());
    }

    fn channel_trigger(channels: &[&str], patterns: Vec<ChannelPattern>) -> Trigger {
        Trigger::Event {
            event: EventKind::ChannelMessage,
            senders: Vec::new(),
            channels: channels.iter().map(|s| s.to_string()).collect(),
            channel_patterns: patterns,
            keywords: Vec::new(),
            unanswered_mins: None,
            before_mins: None,
            scope: None,
            mention_or_name: false,
            recipient_filter: RecipientFilter::default(),
            keyword_scope: KeywordScope::default(),
            patterns: Vec::new(),
        }
    }
    fn pattern(teams: &[&str], kind: PatternMatch, text: &str) -> ChannelPattern {
        ChannelPattern {
            teams: teams.iter().map(|s| s.to_string()).collect(),
            kind,
            text: text.into(),
        }
    }
    fn cat(team: &str, channel: &str, name: &str) -> CatalogChannel {
        CatalogChannel {
            team_id: team.into(),
            channel_id: channel.into(),
            name: name.into(),
            team_name: String::new(),
        }
    }

    #[test]
    fn only_name_rules_never_cover_other_channels() {
        let t = channel_trigger(
            &[],
            vec![pattern(&["T"], PatternMatch::EndsWith, "support")],
        );
        let sel = ChannelSelector::from_trigger(&t);
        assert!(sel.covers("T", "c1", "Acme Support", ""));
        assert!(!sel.covers("T", "c2", "General", ""));
        assert!(!sel.covers("U", "c3", "x-support", ""));
        assert!(sel.needs_catalog());
    }

    #[test]
    fn name_rules_compare_ignoring_case_by_each_match_kind() {
        let covers = |kind: PatternMatch, text: &str, name: &str| {
            let t = channel_trigger(&[], vec![pattern(&["t"], kind, text)]);
            ChannelSelector::from_trigger(&t).covers("T", "c", name, "")
        };
        assert!(covers(PatternMatch::StartsWith, "acme", "ACME Support"));
        assert!(!covers(PatternMatch::StartsWith, "support", "ACME Support"));
        assert!(covers(PatternMatch::Contains, "me su", "Acme Support"));
        assert!(covers(PatternMatch::Is, "acme support", "Acme Support"));
        assert!(!covers(PatternMatch::Is, "acme", "Acme Support"));
        // Literal text: no wildcards.
        assert!(!covers(PatternMatch::Contains, "a*", "Acme"));
    }

    #[test]
    fn empty_selector_covers_everything() {
        let t = channel_trigger(&[], vec![]);
        let sel = ChannelSelector::from_trigger(&t);
        assert!(sel.covers("T", "c1", "General", ""));
        assert!(!sel.needs_catalog());
        assert!(sel.resolve(&[cat("T", "c1", "General")]).is_empty());
    }

    #[test]
    fn legacy_channel_entries_load_and_match_as_before() {
        // Saved before name rules: a `{teamId, channelId}` object and the `Team · #Channel` title.
        let t: Trigger = serde_json::from_value(serde_json::json!({"kind": "event",
            "event": "channel_message",
            "channels": [{"teamId": "T", "channelId": "c1"}, "Team · #Release"]}))
        .unwrap();
        let sel = ChannelSelector::from_trigger(&t);
        assert!(sel.covers("T", "c1", "General", "Team · #General"));
        assert!(sel.covers("U", "r1", "Release", "team · #release"));
        assert!(!sel.covers("U", "r2", "Release", "Other · #Release"));
        let mut named = cat("U", "r1", "Release");
        named.team_name = "Team".into();
        let mut other = cat("V", "r2", "Release");
        other.team_name = "Other".into();
        assert_eq!(
            sel.resolve(&[other, named]),
            vec![
                ("T".to_string(), "c1".to_string()),
                ("U".into(), "r1".into())
            ]
        );
        assert!(sel.needs_catalog());
    }

    #[test]
    fn channel_entries_keep_their_pick_team_and_name_meaning() {
        let t = channel_trigger(&["T:c1", "Team2", "channel:Release"], vec![]);
        let sel = ChannelSelector::from_trigger(&t);
        assert!(sel.covers("t", "C1", "x", ""));
        assert!(sel.covers("team2", "anything", "x", ""));
        assert!(sel.covers("Z", "z", "release", ""));
        assert!(!sel.covers("T", "c2", "General", ""));
        assert!(sel.needs_catalog());
        let only_picks = channel_trigger(&["T:c1"], vec![]);
        assert!(!ChannelSelector::from_trigger(&only_picks).needs_catalog());
    }

    #[test]
    fn plain_name_resolves_only_when_unique_or_in_picked_teams() {
        let catalog = [
            cat("T", "c1", "General"),
            cat("U", "c2", "General"),
            cat("T", "c9", "Ops"),
            cat("U", "c3", "Acme Support"),
            cat("T", "c4", "acme-support"),
        ];
        let t = channel_trigger(&["general"], vec![]);
        assert!(ChannelSelector::from_trigger(&t)
            .resolve(&catalog)
            .is_empty());
        let t = channel_trigger(&["general", "T:c9"], vec![]);
        assert_eq!(
            ChannelSelector::from_trigger(&t).resolve(&catalog),
            vec![
                ("T".to_string(), "c9".to_string()),
                ("T".to_string(), "c1".to_string())
            ]
        );
        let t = channel_trigger(&["ops"], vec![]);
        assert_eq!(
            ChannelSelector::from_trigger(&t).resolve(&catalog),
            vec![("T".to_string(), "c9".to_string())]
        );
        // A team-only entry covers every catalogued channel of that team.
        let t = channel_trigger(&["U"], vec![]);
        assert_eq!(
            ChannelSelector::from_trigger(&t).resolve(&catalog),
            vec![
                ("U".to_string(), "c2".to_string()),
                ("U".to_string(), "c3".to_string())
            ]
        );
        // A name rule resolves only within its teams.
        let t = channel_trigger(
            &[],
            vec![pattern(&["U"], PatternMatch::EndsWith, "SUPPORT")],
        );
        assert_eq!(
            ChannelSelector::from_trigger(&t).resolve(&catalog),
            vec![("U".to_string(), "c3".to_string())]
        );
    }

    #[test]
    fn mention_bypasses_keywords_and_senders_not_channel() {
        let mut a = event(
            "mn",
            EventKind::ChannelMessage,
            &["Sam Okafor"],
            &["rollout"],
        );
        a.trigger = Trigger::Event {
            event: EventKind::ChannelMessage,
            senders: vec!["Sam Okafor".into()],
            channels: vec!["T:c1".into()],
            channel_patterns: Vec::new(),
            keywords: vec!["rollout".into()],
            unanswered_mins: None,
            before_mins: None,
            scope: None,
            mention_or_name: false,
            recipient_filter: RecipientFilter::default(),
            keyword_scope: KeywordScope::default(),
            patterns: Vec::new(),
        };
        a.track = Some(Track {
            mentions_at_once: true,
            ..Track::default()
        });
        let post = |cref: &str, from: &str, text: &str, mentions: bool| MessageIn {
            id: format!("{cref}-{from}"),
            channel: "chat".into(),
            is_channel: true,
            channel_ref: cref.into(),
            from_name: from.into(),
            text: text.into(),
            mention_text: text.into(),
            mentions_me: mentions,
            ..MessageIn::default()
        };
        let aliases = vec!["Taylor".to_string()];
        let batch = EventBatch {
            me_aliases: &aliases,
            ..EventBatch::default()
        };
        // Other sender, no keyword, but an @mention: opens on the watched channel.
        assert!(opens_tracked(
            &a,
            &batch,
            &post("T:c1", "Lee", "ping", true)
        ));
        assert!(opens_tracked(
            &a,
            &batch,
            &post("T:c1", "Lee", "Taylor, ping", false)
        ));
        // No mention: the filters still apply.
        assert!(!opens_tracked(
            &a,
            &batch,
            &post("T:c1", "Lee", "ping", false)
        ));
        // Another channel: the selector still applies.
        assert!(!opens_tracked(
            &a,
            &batch,
            &post("T:c2", "Lee", "ping", true)
        ));
        // Switch off: a mention does not bypass.
        a.track.as_mut().unwrap().mentions_at_once = false;
        assert!(!opens_tracked(
            &a,
            &batch,
            &post("T:c1", "Lee", "ping", true)
        ));
        // A chat trigger with senders: the bypass does not need the sender list.
        let mut c = event("c", EventKind::ChatFrom, &["Sam Okafor"], &["rollout"]);
        c.track = Some(Track {
            mentions_at_once: true,
            ..Track::default()
        });
        let dm = MessageIn {
            id: "d".into(),
            channel: "chat".into(),
            from_name: "Lee".into(),
            text: "hi".into(),
            mentions_me: true,
            ..MessageIn::default()
        };
        assert!(opens_tracked(&c, &batch, &dm));
    }

    #[test]
    fn an_old_channel_post_starts_no_run() {
        let mut a = event("old", EventKind::ChannelMessage, &[], &[]);
        a.trigger = channel_trigger(&["T:c1"], vec![]);
        let now = 100 * 86_400;
        let fired = |at: i64| {
            let posts = [MessageIn {
                id: "m".into(),
                channel: "chat".into(),
                is_channel: true,
                channel_ref: "T:c1".into(),
                at,
                ..MessageIn::default()
            }];
            let batch = EventBatch {
                new_messages: &posts,
                ..EventBatch::default()
            };
            match_event_batch(std::slice::from_ref(&a), &batch, &mut State::default(), now).len()
        };
        assert_eq!(fired(now - 60), 1);
        assert_eq!(fired(now - 15 * 86_400), 0);
    }

    #[test]
    fn channel_message_trigger_fires_only_on_name_rule_channels() {
        let mut a = event("np", EventKind::ChannelMessage, &[], &[]);
        a.trigger = channel_trigger(
            &[],
            vec![pattern(&["T"], PatternMatch::EndsWith, "support")],
        );
        let post = |cref: &str, name: &str| MessageIn {
            id: format!("{cref}-m"),
            channel: "chat".into(),
            is_channel: true,
            channel_ref: cref.into(),
            channel_name: name.into(),
            ..MessageIn::default()
        };
        let hit = post("T:c1", "Acme Support");
        let miss = post("T:c2", "General");
        assert!(message_matches(
            EventKind::ChannelMessage,
            &[],
            false,
            &ChannelSelector::from_trigger(&a.trigger),
            &[],
            RecipientFilter::default(),
            KeywordScope::default(),
            &[],
            &[],
            &hit,
            &HashSet::new(),
        ));
        assert!(!message_matches(
            EventKind::ChannelMessage,
            &[],
            false,
            &ChannelSelector::from_trigger(&a.trigger),
            &[],
            RecipientFilter::default(),
            KeywordScope::default(),
            &[],
            &[],
            &miss,
            &HashSet::new(),
        ));
    }

    #[test]
    fn read_channels_must_be_team_channel_refs_and_count_toward_the_twenty_cap() {
        let mut a = event("v", EventKind::MailFrom, &["@example.org"], &[]);
        a.read.channels = vec!["t1:c1".into(), "no-colon".into()];
        a.read.chats_days = 1;
        assert_eq!(
            validate(&a).unwrap_err().field.as_deref(),
            Some("read.channels[1]")
        );
        a.read.channels = vec!["bad".into()];
        assert_eq!(
            validate(&a).unwrap_err().field.as_deref(),
            Some("read.channels[0]")
        );
        a.read.channels = (0..5).map(|i| format!("t:c{i}")).collect();
        a.read.chats = (0..16).map(|i| format!("chat{i}")).collect();
        assert_eq!(
            validate(&a).unwrap_err().field.as_deref(),
            Some("read.channels")
        );
        a.read.chats.truncate(15);
        assert!(validate(&a).is_ok());
    }

    #[test]
    fn chats_days_normalises_to_one_when_only_channels_are_chosen() {
        let mut a = event("v", EventKind::MailFrom, &["@example.org"], &[]);
        a.read.channels = vec![" t:c ".into(), "t:c".into(), " ".into()];
        a.normalize();
        assert_eq!(a.read.channels, vec!["t:c".to_string()]);
        assert_eq!(a.read.chats_days, 1);
        a.read.channels.clear();
        a.normalize();
        assert_eq!(a.read.chats_days, 0);
        let v = serde_json::to_value(&a.read).unwrap();
        assert!(v.get("channels").is_none());
    }

    #[test]
    fn channel_flows_refuse_auto_confident_and_sends_beyond_approval() {
        let mut a = event("v", EventKind::MailFrom, &["@example.org"], &[]);
        a.read.channels = vec!["t:c".into()];
        a.read.chats_days = 1;
        a.deliver.write_reply_mode = Some("auto_confident".into());
        assert_eq!(
            validate(&a).unwrap_err().field.as_deref(),
            Some("deliver.writeReplyMode")
        );
        a.deliver.write_reply_mode = Some("draft_only".into());
        assert!(validate(&a).is_ok());

        let mut b = event("v", EventKind::ChannelMessage, &[], &[]);
        b.trigger = channel_trigger(&[], vec![pattern(&["T"], PatternMatch::Is, "ok")]);
        b.deliver.write_reply_mode = Some("auto_confident".into());
        assert_eq!(
            validate(&b).unwrap_err().field.as_deref(),
            Some("deliver.writeReplyMode")
        );

        let mut c = event("v", EventKind::MailFrom, &["@example.org"], &[]);
        c.read.channels = vec!["t:c".into()];
        c.read.chats_days = 1;
        c.outcomes = vec![
            outcome("o1", "ask_approval", None),
            outcome("o2", "auto_confident", None),
        ];
        assert_eq!(
            validate(&c).unwrap_err().field.as_deref(),
            Some("outcomes[1].sendMode")
        );
        c.outcomes = vec![outcome("o1", "ask_approval", None)];
        assert!(validate(&c).is_ok());
    }

    #[test]
    fn validate_rejects_bad_channel_patterns() {
        let check = |p: ChannelPattern| {
            let mut a = event("v", EventKind::ChannelMessage, &[], &[]);
            a.trigger = channel_trigger(&[], vec![pattern(&["T"], PatternMatch::Is, "ok"), p]);
            validate(&a).err().and_then(|e| e.field)
        };
        assert_eq!(
            check(pattern(&[], PatternMatch::Is, "x")).as_deref(),
            Some("trigger.channelPatterns[1].teams")
        );
        assert_eq!(
            check(pattern(&["T"], PatternMatch::Is, "  ")).as_deref(),
            Some("trigger.channelPatterns[1].text")
        );
        assert_eq!(
            check(pattern(&["T"], PatternMatch::Is, &"a".repeat(101))).as_deref(),
            Some("trigger.channelPatterns[1].text")
        );
        assert_eq!(
            check(pattern(&["T"], PatternMatch::Is, &"a".repeat(100))),
            None
        );
    }

    #[test]
    fn channel_patterns_round_trip_as_camel_case_and_skip_when_empty() {
        let t = channel_trigger(&[], vec![pattern(&["T"], PatternMatch::StartsWith, "acme")]);
        let v = serde_json::to_value(&t).unwrap();
        assert_eq!(
            v["channelPatterns"],
            serde_json::json!([{"teams": ["T"], "match": "starts_with", "text": "acme"}])
        );
        assert_eq!(serde_json::from_value::<Trigger>(v).unwrap(), t);
        let empty = serde_json::to_value(channel_trigger(&[], vec![])).unwrap();
        assert!(empty.get("channelPatterns").is_none());
    }
    fn stage(id: &str, kind: StageKind) -> Stage {
        Stage {
            id: id.into(),
            label: id.into(),
            kind,
        }
    }
    fn track() -> Track {
        Track {
            stages: vec![
                stage("needs", StageKind::NeedsUs),
                stage("waiting", StageKind::Waiting),
                stage("set", StageKind::Done),
            ],
            ..Track::default()
        }
    }
    fn tracked_mail() -> Automation {
        Automation {
            track: Some(track()),
            prompt: String::new(),
            ..event("t", EventKind::MailFrom, &["a@example.test"], &[])
        }
    }
    fn field(a: &Automation) -> String {
        validate(a).unwrap_err().field.unwrap_or_default()
    }

    #[test]
    fn track_validation_names_field() {
        assert!(validate(&tracked_mail()).is_ok());
        let edit = |f: &dyn Fn(&mut Track)| {
            let mut a = tracked_mail();
            f(a.track.as_mut().unwrap());
            field(&a)
        };
        assert_eq!(edit(&|t| t.stages.truncate(1)), "track.stages");
        assert_eq!(edit(&|t| t.stages.truncate(2)), "track.stages");
        assert_eq!(
            edit(&|t| t.stages.retain(|s| s.kind != StageKind::NeedsUs)),
            "track.stages"
        );
        assert_eq!(edit(&|t| t.stages[1].id = "needs".into()), "track.stages");
        assert_eq!(
            edit(&|t| t.stages[1].label = "x".repeat(41)),
            "track.stages"
        );
        assert_eq!(edit(&|t| t.stages[1].label = " ".into()), "track.stages");
        let many: Vec<Stage> = (0..9)
            .map(|i| stage(&format!("s{i}"), StageKind::Waiting))
            .collect();
        assert_eq!(edit(&|t| t.stages.extend(many.clone())), "track.stages");
        assert_eq!(
            edit(&|t| t.on_my_reply = Some("nope".into())),
            "track.onMyReply"
        );
        assert_eq!(
            edit(&|t| t.on_their_reply = Some("nope".into())),
            "track.onTheirReply"
        );
        assert_eq!(
            edit(&|t| t.on_our_side_reply = Some("nope".into())),
            "track.onOurSideReply"
        );
        assert_eq!(
            edit(&|t| t.on_closing_phrase = Some("nope".into())),
            "track.onClosingPhrase"
        );
        assert_eq!(
            edit(&|t| t.closing_phrases = vec!["set".into(); 11]),
            "track.closingPhrases"
        );
        assert_eq!(
            edit(&|t| t.closing_phrases = vec!["x".repeat(101)]),
            "track.closingPhrases"
        );
        assert_eq!(
            edit(&|t| t.closing_phrases = vec![" ".into()]),
            "track.closingPhrases"
        );
        assert_eq!(
            edit(&|t| t.our_side = vec![Person::default(); 21]),
            "track.ourSide"
        );
        let critical = Automation {
            track: Some(track()),
            ..event("c", EventKind::Critical, &[], &[])
        };
        assert_eq!(field(&critical), "track");
        let mut scheduled = schedule(&[1], "08:45");
        scheduled.track = Some(track());
        assert_eq!(field(&scheduled), "track");
    }

    #[test]
    fn track_only_saves_without_prompt() {
        let a = tracked_mail();
        assert!(!a.runs_claude());
        assert!(validate(&a).is_ok());
        // Claude steps bring the prompt requirement back.
        let mut with_delivery = tracked_mail();
        with_delivery.deliver.notify = true;
        assert!(with_delivery.runs_claude());
        assert_eq!(field(&with_delivery), "prompt");
        let mut with_prompt = tracked_mail();
        with_prompt.prompt = "Say hi.".into();
        assert!(with_prompt.runs_claude());
        assert!(validate(&with_prompt).is_ok());
        // An untracked workflow still needs its prompt.
        let mut plain = event("p", EventKind::MailFrom, &["a@example.test"], &[]);
        plain.prompt = String::new();
        assert_eq!(field(&plain), "prompt");
    }

    #[test]
    fn old_record_round_trips_byte_identical() {
        let old = serde_json::to_string(&event(
            "o",
            EventKind::MailFrom,
            &["a@example.test"],
            &["budget"],
        ))
        .unwrap();
        assert!(!old.contains("track"), "{old}");
        let parsed: Automation = serde_json::from_str(&old).unwrap();
        assert!(parsed.track.is_none());
        assert_eq!(serde_json::to_string(&parsed).unwrap(), old);
        // A tracked record keeps its fields in camelCase and round-trips too.
        let mut tracked = parsed.clone();
        tracked.track = Some(track());
        let text = serde_json::to_string(&tracked).unwrap();
        assert!(text.contains("\"kind\":\"needs_us\""), "{text}");
        assert!(!text.contains("onMyReply"), "{text}");
        assert_eq!(serde_json::from_str::<Automation>(&text).unwrap(), tracked);
    }

    #[test]
    fn transition_defaults_pick_first_of_kind() {
        let mut t = track();
        t.stages.insert(1, stage("also-needs", StageKind::NeedsUs));
        t.stages.push(stage("waiting-2", StageKind::Waiting));
        assert_eq!(t.target(TrackEvent::Theirs, None).id, "needs");
        assert_eq!(t.target(TrackEvent::Mine, None).id, "waiting");
        assert_eq!(t.target(TrackEvent::OurSide, None).id, "set");
        assert_eq!(t.target(TrackEvent::Closing, None).id, "set");
        t.on_their_reply = Some("also-needs".into());
        t.on_my_reply = Some("waiting-2".into());
        t.on_our_side_reply = Some("set".into());
        t.on_closing_phrase = Some("waiting".into());
        assert_eq!(t.target(TrackEvent::Theirs, None).id, "also-needs");
        assert_eq!(t.target(TrackEvent::Mine, None).id, "waiting-2");
        assert_eq!(t.target(TrackEvent::OurSide, None).id, "set");
        assert_eq!(t.target(TrackEvent::Closing, None).id, "waiting");
        // No waiting stage: my reply settles on the first done stage.
        let mut no_wait = track();
        no_wait.stages.retain(|s| s.kind != StageKind::Waiting);
        assert_eq!(no_wait.target(TrackEvent::Mine, None).id, "set");
    }

    /// `tracked_mail` with a prompt and outcomes, matching mail from example.test.
    fn tracked_outcome_flow() -> Automation {
        Automation {
            track: Some(track()),
            ..outcome_workflow()
        }
    }

    #[test]
    fn closing_phrase_drops_held_back_source_without_cooldown() {
        let a = [tracked_outcome_flow()];
        let mut state = State::default();
        let now = 100_000;
        state.in_progress.insert("budget".into());
        let round = [mail_in("m-1", "mail:c1")];
        assert!(offered(&a, &round, &mut state, now).is_empty());
        assert!(
            !state.pending.is_empty(),
            "held back while the run is going"
        );
        state.in_progress.clear();
        // A closing phrase left the item done: the held-back source is dropped, not started.
        let skip: HashSet<String> = ["mail:c1".to_string()].into();
        let fired = match_event_batch(
            &a,
            &EventBatch {
                skip_conversations: Some(&skip),
                ..EventBatch::default()
            },
            &mut state,
            now + 30,
        );
        assert!(fired.is_empty());
        assert!(state.pending.is_empty());
        assert!(state.fired_conversation.is_empty(), "no cooldown counted");
        assert!(state.runs.is_empty(), "no cap counted");
    }

    #[test]
    fn unanswered_reoffer_skipped_when_waiting() {
        let mut a = tracked_mail();
        a.prompt = "Remind me.".into();
        if let Trigger::Event {
            unanswered_mins, ..
        } = &mut a.trigger
        {
            *unanswered_mins = Some(30);
        }
        let now = 100_000;
        let m = MessageIn {
            at: now - 31 * 60,
            conversation: "mail:c1".into(),
            ..mail("m-1", "a@example.test", "Hi", "Where is it")
        };
        let skip: HashSet<String> = ["mail:c1".to_string()].into();
        let unanswered = [m];
        let batch = EventBatch {
            unanswered_messages: &unanswered,
            skip_conversations: Some(&skip),
            ..EventBatch::default()
        };
        let mut state = State::default();
        assert!(match_event_batch(&[a.clone()], &batch, &mut state, now).is_empty());
        assert!(state.skipped.is_empty() && state.runs.is_empty());
        // Untracked, the same flow re-offers it as today.
        a.track = None;
        assert_eq!(
            match_event_batch(&[a], &batch, &mut state, now).len(),
            1,
            "an untracked flow ignores the skip set"
        );
    }

    #[test]
    fn track_only_flow_never_offers_a_run() {
        let a = tracked_mail();
        let mut state = State::default();
        let m = [mail("m-1", "a@example.test", "Hi", "Hello")];
        assert!(offered(&[a], &m, &mut state, 100_000).is_empty());
        assert!(state.runs.is_empty());
    }
}
