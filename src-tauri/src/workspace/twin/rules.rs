//! Communication Rules Matrix (`comm_rule`) and Autopilot settings (`twin_settings`),
//! with deterministic priority matching across channels, chats, emails, domains, and fallback DMs.

use crate::workspace::models::Record;
use crate::workspace::twin::pack::SkillSourcePref;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

pub const DEFAULT_SETTLE_SECS: u16 = 60;
pub const MIN_SETTLE_SECS: u16 = 15;
pub const MAX_SETTLE_SECS: u16 = 300;
pub const DEFAULT_CONFIDENCE_THRESHOLD: f32 = 0.85;
pub const DEFAULT_PLAYBOOK: &str = "auto";
pub const DEFAULT_MAX_AUTO_SENDS_PER_HOUR: u16 = 10;
pub const DEFAULT_MAX_AUTO_SENDS_PER_DAY: u16 = 30;
pub const MAX_AUTO_SENDS_CAP_LIMIT: u16 = 500;

fn default_enabled() -> bool {
    true
}

fn default_playbook() -> String {
    DEFAULT_PLAYBOOK.to_string()
}

fn default_settle_secs() -> u16 {
    DEFAULT_SETTLE_SECS
}

fn default_confidence_threshold() -> f32 {
    DEFAULT_CONFIDENCE_THRESHOLD
}

fn clamp_settle_secs(secs: i64) -> u16 {
    secs.clamp(i64::from(MIN_SETTLE_SECS), i64::from(MAX_SETTLE_SECS)) as u16
}

fn clamp_confidence_threshold(threshold: f32) -> f32 {
    if threshold.is_nan() {
        DEFAULT_CONFIDENCE_THRESHOLD
    } else {
        threshold.clamp(0.0, 1.0)
    }
}

fn deserialize_settle_secs<'de, D>(deserializer: D) -> std::result::Result<u16, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<i64>::deserialize(deserializer)?;
    Ok(opt.map_or(DEFAULT_SETTLE_SECS, clamp_settle_secs))
}

fn deserialize_confidence_threshold<'de, D>(deserializer: D) -> std::result::Result<f32, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<f32>::deserialize(deserializer)?;
    Ok(opt.map_or(DEFAULT_CONFIDENCE_THRESHOLD, clamp_confidence_threshold))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Dm,
    Group,
    Channel,
    Mail,
    FallbackDm,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelevanceMode {
    #[default]
    Direct,
    MentionOnly,
    MentionOrName,
    SmartTopic,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionMode {
    Auto,
    #[default]
    Draft,
    Digest,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryShape {
    #[default]
    PlaybookDefault,
    Single,
    Burst,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommRule {
    #[serde(default)]
    pub id: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub target_kind: TargetKind,
    #[serde(default)]
    pub target_ref: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub relevance: RelevanceMode,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default = "default_playbook")]
    pub playbook: String,
    #[serde(default)]
    pub mode: ActionMode,
    #[serde(
        default = "default_settle_secs",
        deserialize_with = "deserialize_settle_secs"
    )]
    pub settle_secs: u16,
    #[serde(default)]
    pub delivery_shape: DeliveryShape,
    #[serde(
        default = "default_confidence_threshold",
        deserialize_with = "deserialize_confidence_threshold"
    )]
    pub confidence_threshold: f32,
}

impl CommRule {
    pub fn normalized(mut self) -> Self {
        self.id = self.id.trim().to_string();
        self.target_ref = self.target_ref.trim().to_string();
        if self.target_kind == TargetKind::Channel {
            self.target_ref = strip_channel_prefix(&self.target_ref).to_string();
        } else if self.target_kind == TargetKind::FallbackDm && self.target_ref.is_empty() {
            self.target_ref = "*".to_string();
        }
        self.label = self.label.trim().to_string();
        self.topics = self
            .topics
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let pb = self.playbook.trim();
        self.playbook = if pb.is_empty() {
            DEFAULT_PLAYBOOK.to_string()
        } else {
            pb.to_string()
        };
        self.settle_secs = self.settle_secs.clamp(MIN_SETTLE_SECS, MAX_SETTLE_SECS);
        self.confidence_threshold = clamp_confidence_threshold(self.confidence_threshold);
        self
    }

    pub fn from_record(r: &Record) -> Option<Self> {
        if !r.kind.is_empty() && r.kind != super::KIND_COMM_RULE {
            return None;
        }
        let mut rule: Self = serde_json::from_value(r.data.clone()).ok()?;
        if rule.id.trim().is_empty() {
            rule.id = r.id.clone();
        }
        if rule.target_kind == TargetKind::Channel && rule.target_ref.trim().is_empty() {
            if let (Some(team), Some(chan)) = (
                r.data["teamId"].as_str().map(str::trim),
                r.data["channelId"].as_str().map(str::trim),
            ) {
                if !team.is_empty() && !chan.is_empty() {
                    rule.target_ref = format!("{team}:{chan}");
                }
            }
        }
        Some(rule.normalized())
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self.clone().normalized()).unwrap_or_else(|_| json!({}))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AutopilotSettings {
    pub armed: bool,
    pub pause_in_calls: bool,
    pub quiet_hours: Option<(String, String)>,
    pub name_aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_pref: Option<SkillSourcePref>,
    /// When Autopilot was last armed; the Twin answers nothing that arrived before it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub armed_at: Option<i64>,
    /// Bumped when arming or a rule's mode changes, so a send already under way stops at its
    /// next line (`Core::gate_and_dispatch`).
    #[serde(skip_serializing_if = "is_zero")]
    pub send_revision: u64,
    /// Optional override for total auto-replies per hour across all rules (default 10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_auto_sends_per_hour: Option<u16>,
    /// Optional override for total auto-replies per 24 hours across all rules (default 30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_auto_sends_per_day: Option<u16>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl AutopilotSettings {
    pub fn hourly_auto_send_cap(&self) -> usize {
        usize::from(
            self.max_auto_sends_per_hour
                .unwrap_or(DEFAULT_MAX_AUTO_SENDS_PER_HOUR)
                .clamp(1, MAX_AUTO_SENDS_CAP_LIMIT),
        )
    }

    pub fn daily_auto_send_cap(&self) -> usize {
        usize::from(
            self.max_auto_sends_per_day
                .unwrap_or(DEFAULT_MAX_AUTO_SENDS_PER_DAY)
                .clamp(1, MAX_AUTO_SENDS_CAP_LIMIT),
        )
    }

    pub fn from_record(r: &Record) -> Option<Self> {
        if !r.kind.is_empty() && r.kind != super::KIND_TWIN_SETTINGS {
            return None;
        }
        let mut settings: Self = serde_json::from_value(r.data.clone()).ok()?;
        settings.name_aliases = settings
            .name_aliases
            .into_iter()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
            .collect();
        settings.quiet_hours = settings.quiet_hours.and_then(|(start, end)| {
            let s = start.trim().to_string();
            let e = end.trim().to_string();
            if s.is_empty() || e.is_empty() {
                None
            } else {
                Some((s, e))
            }
        });
        settings.max_auto_sends_per_hour = settings
            .max_auto_sends_per_hour
            .map(|n| n.clamp(1, MAX_AUTO_SENDS_CAP_LIMIT));
        settings.max_auto_sends_per_day = settings
            .max_auto_sends_per_day
            .map(|n| n.clamp(1, MAX_AUTO_SENDS_CAP_LIMIT));
        Some(settings)
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

#[derive(Debug)]
struct MessageSurface {
    is_channel: bool,
    is_mail: bool,
    explicit_group: bool,
    explicit_dm: bool,
    is_generic_chat: bool,
    channel_pair: Option<(String, String)>,
    raw_source_lower: String,
    chat_ids: Vec<String>,
    sender_emails: Vec<String>,
    sender_ids: Vec<String>,
}

fn strip_ascii_prefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .and_then(|_| s.get(prefix.len()..))
}

fn strip_channel_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    strip_ascii_prefix(trimmed, "channel:").map_or(trimmed, str::trim)
}

fn parse_channel_pair(raw: &str) -> Option<(String, String)> {
    let rest = strip_channel_prefix(raw);
    let (team, chan) = rest.split_once(':')?;
    let team = team.trim();
    let chan = chan.trim();
    if team.is_empty() || chan.is_empty() {
        return None;
    }
    Some((team.to_lowercase(), chan.to_lowercase()))
}

fn parse_channel_conversation_pair(raw: &str) -> Option<(String, String)> {
    let rest = strip_ascii_prefix(raw.trim(), "channel:")?.trim();
    let (team, after_team) = rest.split_once(':')?;
    let (chan, root_id) = after_team.rsplit_once(':')?;
    let team = team.trim();
    let chan = chan.trim();
    if team.is_empty() || chan.is_empty() || root_id.trim().is_empty() {
        return None;
    }
    Some((team.to_lowercase(), chan.to_lowercase()))
}

fn normalize_chat_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "*"
        || trimmed.eq_ignore_ascii_case("local")
        || trimmed.eq_ignore_ascii_case("mail")
        || trimmed.starts_with("mail:")
        || trimmed.starts_with("channel:")
    {
        return None;
    }
    let stripped = trimmed
        .strip_prefix("chat:")
        .or_else(|| trimmed.strip_prefix("group:"))
        .unwrap_or(trimmed)
        .trim();
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_lowercase())
    }
}

pub(crate) fn extract_sender_emails_and_names(data: &Value) -> (Vec<String>, Vec<String>) {
    let mut emails = Vec::new();
    let mut names = Vec::new();

    let mut push_email = |s: &str| {
        let e = s.trim().trim_matches(['<', '>']).trim().to_lowercase();
        if e.contains('@') && !e.starts_with('@') && !emails.contains(&e) {
            emails.push(e);
        }
    };

    let mut push_name = |s: &str| {
        let n = s.trim().to_lowercase();
        if !n.is_empty() && !names.contains(&n) {
            names.push(n);
        }
    };

    for key in ["fromAddress", "senderEmail"] {
        if let Some(s) = data[key].as_str() {
            push_email(s);
        }
    }
    if let Some(s) = data["from"]["emailAddress"]["address"].as_str() {
        push_email(s);
    }
    if let Some(s) = data["from"]["user"]["email"].as_str() {
        push_email(s);
    }

    if let Some(from_str) = data["from"].as_str() {
        let trimmed = from_str.trim();
        if let (Some(lt), Some(gt)) = (trimmed.find('<'), trimmed.rfind('>')) {
            if lt < gt {
                let display = trimmed[..lt].trim().trim_matches('"');
                let addr = &trimmed[lt + 1..gt];
                push_name(display);
                push_email(addr);
            }
        } else if trimmed.contains('@') && !trimmed.contains(' ') {
            push_email(trimmed);
        } else {
            push_name(trimmed);
        }
    }

    for key in ["senderName", "fromName"] {
        if let Some(s) = data[key].as_str() {
            push_name(s);
        }
    }
    if let Some(s) = data["from"]["emailAddress"]["name"].as_str() {
        push_name(s);
    }
    if let Some(s) = data["from"]["user"]["displayName"].as_str() {
        push_name(s);
    }

    (emails, names)
}

fn inspect_message(message: &Record) -> MessageSurface {
    let data = &message.data;
    let source = message.source.trim();
    let raw_source_lower = source.to_lowercase();
    let channel_field = data["channel"].as_str().unwrap_or("").trim();
    let chat_kind = data["chatKind"].as_str().unwrap_or("").trim();
    let chat_type = data["chatType"].as_str().unwrap_or("").trim();
    let team_id = data["teamId"].as_str().unwrap_or("").trim();
    let channel_id = data["channelId"].as_str().unwrap_or("").trim();

    let is_channel = source.starts_with("channel:")
        || matches!(chat_kind, "team_channel" | "channel")
        || chat_type == "channel"
        || (!team_id.is_empty() && !channel_id.is_empty());

    let is_mail = !is_channel
        && (channel_field == "mail"
            || source == "mail"
            || source.starts_with("mail:")
            || (channel_field != "chat"
                && !source.starts_with("chat:")
                && !source.starts_with("group:")
                && (data.get("fromAddress").is_some()
                    || data.get("to").is_some()
                    || data.get("cc").is_some())));

    let explicit_group = !is_channel
        && !is_mail
        && (matches!(chat_type, "group" | "meeting")
            || matches!(chat_kind, "group" | "meeting")
            || source.starts_with("group:"));

    let explicit_dm = !is_channel
        && !is_mail
        && !explicit_group
        && (matches!(chat_type, "oneOnOne" | "dm" | "direct")
            || matches!(chat_kind, "oneOnOne" | "dm" | "direct"));

    let is_generic_chat = !is_channel
        && !is_mail
        && !explicit_group
        && !explicit_dm
        && chat_type.is_empty()
        && chat_kind.is_empty()
        && (channel_field == "chat"
            || source.starts_with("chat:")
            || data["chatId"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
            || data["conversationId"]
                .as_str()
                .is_some_and(|s| s.trim().starts_with("chat:")));

    let channel_pair = if !team_id.is_empty() && !channel_id.is_empty() {
        Some((team_id.to_lowercase(), channel_id.to_lowercase()))
    } else {
        parse_channel_pair(source).or_else(|| {
            data["conversationId"]
                .as_str()
                .and_then(parse_channel_conversation_pair)
        })
    };

    let mut chat_ids = Vec::new();
    let mut push_chat_id = |raw: &str| {
        if let Some(norm) = normalize_chat_id(raw) {
            if !chat_ids.contains(&norm) {
                chat_ids.push(norm);
            }
        }
    };
    if !is_channel && !is_mail {
        if let Some(cid) = data["chatId"].as_str() {
            push_chat_id(cid);
        }
        push_chat_id(source);
        if let Some(conv) = data["conversationId"].as_str() {
            push_chat_id(conv);
        }
    }

    let (sender_emails, _sender_names) = extract_sender_emails_and_names(data);
    let sender_ids = extract_sender_ids(data);

    MessageSurface {
        is_channel,
        is_mail,
        explicit_group,
        explicit_dm,
        is_generic_chat,
        channel_pair,
        raw_source_lower,
        chat_ids,
        sender_emails,
        sender_ids,
    }
}

fn extract_sender_ids(data: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    let mut push_id = |s: &str| {
        let trimmed = s.trim();
        let norm = strip_ascii_prefix(trimmed, "user:")
            .map_or(trimmed, str::trim)
            .to_lowercase();
        if !norm.is_empty() && !ids.contains(&norm) {
            ids.push(norm);
        }
    };
    for key in ["fromId", "senderId"] {
        if let Some(s) = data[key].as_str() {
            push_id(s);
        }
    }
    if let Some(s) = data["from"]["user"]["id"].as_str() {
        push_id(s);
    }
    ids
}

fn parse_domain_pattern(target_ref: &str) -> Option<String> {
    let trimmed = target_ref.trim().to_lowercase();
    let after_star = trimmed.strip_prefix('*').unwrap_or(&trimmed);
    let domain = after_star.strip_prefix('@')?.trim();
    if domain.is_empty() || domain.contains('@') || domain.contains(' ') {
        None
    } else {
        Some(domain.to_string())
    }
}

/// Resolves the highest-priority enabled [`CommRule`] matching `message`:
/// 1. Exact channel (`TargetKind::Channel` matching `teamId:channelId` or `channel:<team>:<chan>`).
/// 2. Exact chat / group / DM thread ID (`TargetKind::Dm` or `TargetKind::Group`).
/// 3. Exact sender email (`TargetKind::Mail` or `TargetKind::Dm`) or Microsoft user ID
///    (`TargetKind::Dm`); display names are kept only for display and never match.
/// 4. Email domain pattern (`TargetKind::Mail` with `@domain` or `*@domain`).
/// 5. `TargetKind::FallbackDm` for unlisted `1:1` DMs.
///
/// Disabled rules (`enabled == false`) are skipped; an enabled rule with `mode == ActionMode::Off`
/// wins at its priority tier so specific threads/senders can override lower-priority fallbacks.
pub fn match_rule<'a>(rules: &'a [CommRule], message: &Record) -> Option<&'a CommRule> {
    let surface = inspect_message(message);

    // 1. Exact channel match
    if surface.is_channel {
        for rule in rules
            .iter()
            .filter(|r| r.enabled && r.target_kind == TargetKind::Channel)
        {
            let ref_trimmed = rule.target_ref.trim();
            if ref_trimmed.is_empty() {
                continue;
            }
            if ref_trimmed.to_lowercase() == surface.raw_source_lower {
                return Some(rule);
            }
            if let (Some(rule_pair), Some(msg_pair)) = (
                parse_channel_pair(ref_trimmed),
                surface.channel_pair.as_ref(),
            ) {
                if &rule_pair == msg_pair {
                    return Some(rule);
                }
            }
        }
        return None;
    }

    // 2. Exact chat / group / DM thread ID
    if !surface.is_mail && !surface.chat_ids.is_empty() {
        for rule in rules.iter().filter(|r| r.enabled) {
            let kind_ok = match rule.target_kind {
                TargetKind::Group => surface.explicit_group || surface.is_generic_chat,
                TargetKind::Dm => surface.explicit_dm || surface.is_generic_chat,
                _ => false,
            };
            if !kind_ok {
                continue;
            }
            if let Some(rule_chat_id) = normalize_chat_id(&rule.target_ref) {
                if surface.chat_ids.contains(&rule_chat_id) {
                    return Some(rule);
                }
            }
        }
    }

    // 3. Exact sender email (`Mail` or `Dm`) or Microsoft user ID (`Dm`), never display name
    for rule in rules.iter().filter(|r| r.enabled) {
        let kind_ok = match rule.target_kind {
            TargetKind::Mail => surface.is_mail,
            TargetKind::Dm => surface.explicit_dm || surface.is_generic_chat,
            _ => false,
        };
        if !kind_ok {
            continue;
        }
        let target = rule.target_ref.trim().to_lowercase();
        if target.is_empty()
            || target == "*"
            || target.starts_with('@')
            || target.starts_with("*@")
            || target.starts_with("chat:")
            || target.starts_with("group:")
            || target.starts_with("channel:")
        {
            continue;
        }
        let uid = strip_ascii_prefix(&target, "user:").map_or(target.as_str(), str::trim);
        let by_id = rule.target_kind == TargetKind::Dm
            && !uid.is_empty()
            && surface.sender_ids.iter().any(|id| id == uid);
        if surface.sender_emails.contains(&target) || by_id {
            return Some(rule);
        }
    }

    // 4. Email domain pattern (`@acme.com` or `*@acme.com`)
    if surface.is_mail {
        for rule in rules
            .iter()
            .filter(|r| r.enabled && r.target_kind == TargetKind::Mail)
        {
            if let Some(domain) = parse_domain_pattern(&rule.target_ref) {
                let matched = surface.sender_emails.iter().any(|email| {
                    email
                        .rsplit_once('@')
                        .is_some_and(|(_, sender_domain)| sender_domain == domain)
                });
                if matched {
                    return Some(rule);
                }
            }
        }
    }

    // 5. FallbackDm for unlisted 1:1 chats
    if surface.explicit_dm || surface.is_generic_chat {
        if let Some(rule) = rules
            .iter()
            .find(|r| r.enabled && r.target_kind == TargetKind::FallbackDm)
        {
            return Some(rule);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::twin::{KIND_COMM_RULE, KIND_TWIN_SETTINGS};
    use std::path::PathBuf;

    fn sample_record(id: &str, kind: &str, source: &str, data: Value) -> Record {
        Record {
            id: id.into(),
            kind: kind.into(),
            connection_id: Some("conn-1".into()),
            workspace_id: Some("personal".into()),
            source: source.into(),
            revision: "1".into(),
            updated_at: 1_765_000_000,
            data,
        }
    }

    fn make_rule(
        id: &str,
        enabled: bool,
        target_kind: TargetKind,
        target_ref: &str,
        mode: ActionMode,
    ) -> CommRule {
        CommRule {
            id: id.into(),
            enabled,
            target_kind,
            target_ref: target_ref.into(),
            label: id.into(),
            relevance: RelevanceMode::Direct,
            topics: Vec::new(),
            playbook: DEFAULT_PLAYBOOK.into(),
            mode,
            settle_secs: DEFAULT_SETTLE_SECS,
            delivery_shape: DeliveryShape::PlaybookDefault,
            confidence_threshold: DEFAULT_CONFIDENCE_THRESHOLD,
        }
    }

    #[test]
    fn comm_rule_serde_defaults_and_clamping_roundtrip() {
        let minimal = sample_record(
            "rule-min",
            KIND_COMM_RULE,
            "local",
            json!({
                "targetKind": "dm",
                "targetRef": "chat-peer-1",
            }),
        );
        let parsed = CommRule::from_record(&minimal).expect("valid minimal comm_rule");
        assert_eq!(parsed.id, "rule-min");
        assert!(parsed.enabled);
        assert_eq!(parsed.target_kind, TargetKind::Dm);
        assert_eq!(parsed.target_ref, "chat-peer-1");
        assert_eq!(parsed.relevance, RelevanceMode::Direct);
        assert_eq!(parsed.playbook, "auto");
        assert_eq!(parsed.mode, ActionMode::Draft);
        assert_eq!(parsed.settle_secs, 60);
        assert_eq!(parsed.delivery_shape, DeliveryShape::PlaybookDefault);
        assert!((parsed.confidence_threshold - 0.85).abs() < f32::EPSILON);

        let low = serde_json::from_value::<CommRule>(json!({
            "id": "r-low",
            "targetKind": "channel",
            "targetRef": "team-1:chan-1",
            "settleSecs": 3,
            "confidenceThreshold": -0.25
        }))
        .unwrap();
        assert_eq!(low.settle_secs, 15);
        assert!((low.confidence_threshold - 0.0).abs() < f32::EPSILON);

        let high = serde_json::from_value::<CommRule>(json!({
            "id": "r-high",
            "targetKind": "mail",
            "targetRef": "@acme.example",
            "settleSecs": 900,
            "confidenceThreshold": 1.4
        }))
        .unwrap();
        assert_eq!(high.settle_secs, 300);
        assert!((high.confidence_threshold - 1.0).abs() < f32::EPSILON);

        let serialized = high.to_value();
        assert_eq!(serialized["targetKind"], "mail");
        assert_eq!(serialized["settleSecs"], 300);
        assert_eq!(serialized["deliveryShape"], "playbook_default");

        let wrong_kind = sample_record(
            "other",
            "message",
            "local",
            json!({"targetKind": "dm", "targetRef": "x"}),
        );
        assert!(CommRule::from_record(&wrong_kind).is_none());
    }

    #[test]
    fn autopilot_settings_serde_includes_optional_skill_pref() {
        let rec = sample_record(
            "settings",
            KIND_TWIN_SETTINGS,
            "local",
            json!({
                "armed": true,
                "pauseInCalls": true,
                "quietHours": ["22:00", "08:00"],
                "nameAliases": ["Maxim", "Максим"],
                "skillPref": {
                    "mode": "standalone",
                    "extraDirs": ["/tmp/ref-docs"],
                    "syncClaudeHome": true
                }
            }),
        );
        let settings = AutopilotSettings::from_record(&rec).expect("valid twin_settings");
        assert!(settings.armed);
        assert!(settings.pause_in_calls);
        assert_eq!(
            settings.quiet_hours,
            Some(("22:00".to_string(), "08:00".to_string()))
        );
        assert_eq!(settings.name_aliases, vec!["Maxim", "Максим"]);
        let pref = settings.skill_pref.as_ref().expect("skill_pref present");
        assert_eq!(pref.extra_dirs, vec![PathBuf::from("/tmp/ref-docs")]);
        assert!(pref.sync_claude_home);

        let out = settings.to_value();
        assert_eq!(out["armed"], true);
        assert_eq!(out["pauseInCalls"], true);
        assert_eq!(out["skillPref"]["syncClaudeHome"], true);
    }

    /// `twin-rule-cases.json`: rule records and messages with the rule `match_rule` picks, and
    /// records with whether `CommRule::from_record` reads them, for `twin-model.test.mjs`.
    /// Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[test]
    fn contract_fixtures_hold_the_twin_rule_cases() {
        let rule = |id: &str, at: i64, data: Value| {
            let mut data = data;
            data["id"] = id.into();
            let mut rec = sample_record(id, KIND_COMM_RULE, "local", data);
            rec.updated_at = at;
            rec
        };
        let rules = vec![
            rule(
                "fallback-dm",
                100,
                json!({"targetKind": "fallback_dm", "targetRef": "*", "mode": "draft"}),
            ),
            rule(
                "mail-domain",
                110,
                json!({"targetKind": "mail", "targetRef": "*@partner.example", "mode": "digest"}),
            ),
            rule(
                "mail-sender",
                120,
                json!({"targetKind": "mail", "targetRef": "cto@partner.example", "mode": "auto"}),
            ),
            rule(
                "mail-by-name",
                125,
                json!({"targetKind": "mail", "targetRef": "Priya Shah", "mode": "auto"}),
            ),
            rule(
                "dm-sender-name",
                130,
                json!({"targetKind": "dm", "targetRef": "Robin Hale", "label": "Robin Hale", "mode": "draft"}),
            ),
            rule(
                "dm-sender-id",
                135,
                json!({"targetKind": "dm", "targetRef": "aad-user-robin", "label": "Robin Hale", "mode": "draft"}),
            ),
            rule(
                "dm-thread",
                140,
                json!({"targetKind": "dm", "targetRef": "19:vip-thread", "mode": "auto"}),
            ),
            rule(
                "group-thread",
                150,
                json!({"targetKind": "group", "targetRef": "chat:19:squad-group", "mode": "auto"}),
            ),
            rule(
                "chan-eng",
                160,
                json!({"targetKind": "channel", "targetRef": "channel:team-core:19:arch@thread.tacv2", "mode": "auto"}),
            ),
            rule(
                "disabled-vip",
                170,
                json!({"targetKind": "dm", "targetRef": "vip@acme.example", "enabled": false}),
            ),
            rule(
                "muted-peer",
                180,
                json!({"targetKind": "dm", "targetRef": "muted@acme.example", "mode": "off"}),
            ),
            rule(
                "unreadable-mode",
                190,
                json!({"targetKind": "dm", "targetRef": "muted@acme.example", "mode": null}),
            ),
        ];
        let msg = |id: &str, source: &str, data: Value| sample_record(id, "message", source, data);
        let chan = json!({"channel": "chat", "chatKind": "team_channel", "teamId": "team-core", "from": "Robin Hale"});
        let with = |base: &Value, extra: Value| {
            let mut v = base.clone();
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let messages = vec![
            msg(
                "chan-arch",
                "channel:team-core:19:arch@thread.tacv2",
                with(&chan, json!({"channelId": "19:arch@thread.tacv2"})),
            ),
            msg(
                "chan-other",
                "channel:team-core:19:other@thread.tacv2",
                with(&chan, json!({"channelId": "19:other@thread.tacv2"})),
            ),
            msg(
                "dm-vip",
                "chat:19:vip-thread",
                json!({"channel": "chat", "chatType": "oneOnOne", "chatId": "19:vip-thread", "from": "Robin Hale"}),
            ),
            msg(
                "group-squad",
                "chat:19:squad-group",
                json!({"channel": "chat", "chatType": "group", "chatId": "19:squad-group", "from": "Robin Hale"}),
            ),
            msg(
                "dm-robin-name-only",
                "chat:19:other",
                json!({"channel": "chat", "chatType": "oneOnOne", "from": "robin HALE", "fromId": "aad-user-impersonator"}),
            ),
            msg(
                "dm-robin-id",
                "chat:19:other",
                json!({"channel": "chat", "chatType": "oneOnOne", "from": "Robin (Renamed)", "fromId": "AAD-USER-ROBIN"}),
            ),
            msg(
                "group-crowd",
                "chat:19:crowd",
                json!({"channel": "chat", "chatType": "group", "from": "Robin Hale"}),
            ),
            msg(
                "mail-cto",
                "mail:inbox",
                json!({"channel": "mail", "from": "Chief", "fromAddress": "CTO@partner.example"}),
            ),
            msg(
                "mail-dana",
                "mail:inbox",
                json!({"channel": "mail", "from": "\"Dana Sterling\" <dana@partner.example>"}),
            ),
            msg(
                "mail-fake-priya",
                "mail:inbox",
                json!({"channel": "mail", "from": "Priya Shah", "fromAddress": "priya@outsider.example"}),
            ),
            msg(
                "mail-ann",
                "mail:inbox",
                json!({"channel": "mail", "from": "Ann", "fromAddress": "ann@elsewhere.example"}),
            ),
            msg(
                "dm-quinn",
                "chat:19:someone",
                json!({"channel": "chat", "chatType": "oneOnOne", "from": "Quinn Ashby"}),
            ),
            msg(
                "dm-unknown-type",
                "chat:19:someone",
                json!({"channel": "chat", "chatType": "unknownFutureValue", "from": "Quinn Ashby"}),
            ),
            msg(
                "dm-disabled-vip",
                "chat:19:x",
                json!({"channel": "chat", "chatKind": "oneOnOne", "senderEmail": "vip@acme.example", "from": "Peer"}),
            ),
            msg(
                "dm-muted",
                "chat:19:y",
                json!({"channel": "chat", "chatKind": "oneOnOne", "senderEmail": "muted@acme.example", "from": "Peer"}),
            ),
        ];
        let mut newest_first = rules.clone();
        newest_first.sort_by_key(|r| std::cmp::Reverse(r.updated_at));
        let parsed: Vec<CommRule> = newest_first
            .iter()
            .filter_map(CommRule::from_record)
            .collect();
        let message_cases: Vec<Value> = messages
            .iter()
            .map(
                |m| json!({"message": m, "expected": match_rule(&parsed, m).map(|r| r.id.clone())}),
            )
            .collect();

        let dm = |id: &str, extra: Value| {
            rule(
                id,
                200,
                with(
                    &json!({"targetKind": "dm", "targetRef": "chat:19:a"}),
                    extra,
                ),
            )
        };
        let candidates = vec![
            dm("ok-minimal", json!({})),
            dm("mode-null", json!({"mode": null})),
            dm("enabled-null", json!({"enabled": null})),
            dm("relevance-unknown", json!({"relevance": "loud"})),
            dm("shape-unknown", json!({"deliveryShape": "triple"})),
            dm("settle-float", json!({"settleSecs": 60.5})),
            dm("settle-string", json!({"settleSecs": "60"})),
            dm("settle-null", json!({"settleSecs": null})),
            dm("threshold-null", json!({"confidenceThreshold": null})),
            dm("threshold-int", json!({"confidenceThreshold": 1})),
            dm("threshold-string", json!({"confidenceThreshold": "0.9"})),
            dm("topics-null", json!({"topics": null})),
            dm("topics-numbers", json!({"topics": [1]})),
            dm("label-null", json!({"label": null})),
            rule(
                "kind-unknown",
                200,
                json!({"targetKind": "fax", "targetRef": "x"}),
            ),
            rule("kind-missing", 200, json!({"targetRef": "x"})),
        ];
        let record_cases: Vec<Value> = candidates
            .iter()
            .map(|r| json!({"record": r, "readable": CommRule::from_record(r).is_some()}))
            .collect();

        // What the cases pin down.
        let expected = |id: &str| {
            message_cases
                .iter()
                .find(|c| c["message"]["id"] == id)
                .unwrap()["expected"]
                .clone()
        };
        assert_eq!(expected("chan-arch"), "chan-eng");
        assert_eq!(expected("mail-fake-priya"), Value::Null);
        assert_eq!(expected("dm-robin-name-only"), "fallback-dm");
        assert_eq!(expected("dm-robin-id"), "dm-sender-id");
        assert_eq!(expected("dm-muted"), "muted-peer");
        let readable = |id: &str| {
            record_cases
                .iter()
                .find(|c| c["record"]["id"] == id)
                .unwrap()["readable"]
                .clone()
        };
        assert_eq!(readable("mode-null"), false);
        assert_eq!(readable("settle-float"), false);
        assert_eq!(readable("settle-null"), true);

        crate::plugins::testkit::contract_fixture(
            "twin-rule-cases.json",
            &json!({"rules": rules, "messages": message_cases, "records": record_cases}),
        );
    }

    #[test]
    fn a_mail_rule_matches_the_address_never_a_display_name_anyone_can_type() {
        let rules = vec![
            make_rule(
                "by-address",
                true,
                TargetKind::Mail,
                "priya.shah@example.test",
                ActionMode::Auto,
            ),
            make_rule(
                "by-name",
                true,
                TargetKind::Mail,
                "Priya Shah",
                ActionMode::Auto,
            ),
        ];
        let mail = |from: &str, address: &str| {
            sample_record(
                "m-1",
                "message",
                "mail:inbox",
                json!({"channel": "mail", "from": from, "fromAddress": address, "text": "Budget?"}),
            )
        };
        // An outsider who calls themselves Priya Shah matches no rule.
        assert_eq!(
            match_rule(&rules, &mail("Priya Shah", "priya@outsider.example")),
            None
        );
        // Priya's own address matches the address rule.
        assert_eq!(
            match_rule(&rules, &mail("Priya Shah", "Priya.Shah@example.test"))
                .map(|r| r.id.as_str()),
            Some("by-address")
        );
    }

    #[test]
    fn match_rule_resolves_strict_priority_order() {
        let rules = vec![
            make_rule(
                "fallback-dm",
                true,
                TargetKind::FallbackDm,
                "*",
                ActionMode::Draft,
            ),
            make_rule(
                "mail-domain",
                true,
                TargetKind::Mail,
                "*@partner.example",
                ActionMode::Digest,
            ),
            make_rule(
                "mail-sender",
                true,
                TargetKind::Mail,
                "cto@partner.example",
                ActionMode::Auto,
            ),
            make_rule(
                "dm-sender-name-ignored",
                true,
                TargetKind::Dm,
                "Олексій Коваленко",
                ActionMode::Auto,
            ),
            make_rule(
                "dm-sender-id",
                true,
                TargetKind::Dm,
                "aad-oleksii-1",
                ActionMode::Draft,
            ),
            make_rule(
                "dm-thread",
                true,
                TargetKind::Dm,
                "19:vip-thread",
                ActionMode::Auto,
            ),
            make_rule(
                "group-thread",
                true,
                TargetKind::Group,
                "chat:19:squad-group",
                ActionMode::Auto,
            ),
            make_rule(
                "chan-eng",
                true,
                TargetKind::Channel,
                "team-core:chan-arch",
                ActionMode::Auto,
            ),
        ];

        // 1. Exact channel match wins via source or teamId:channelId
        let chan_msg = sample_record(
            "m-chan",
            "message",
            "channel:team-core:chan-arch",
            json!({
                "channel": "chat",
                "chatKind": "team_channel",
                "teamId": "team-core",
                "channelId": "chan-arch",
                "from": "Олексій Коваленко",
                "text": "Architecture sync?"
            }),
        );
        assert_eq!(
            match_rule(&rules, &chan_msg).map(|r| r.id.as_str()),
            Some("chan-eng")
        );

        // 2. Exact DM thread ID beats sender display name and FallbackDm
        let dm_vip = sample_record(
            "m-dm-vip",
            "message",
            "chat:19:vip-thread",
            json!({
                "channel": "chat",
                "chatType": "oneOnOne",
                "chatId": "19:vip-thread",
                "conversationId": "chat:19:vip-thread",
                "from": "Олексій Коваленко",
                "text": "Quick question"
            }),
        );
        assert_eq!(
            match_rule(&rules, &dm_vip).map(|r| r.id.as_str()),
            Some("dm-thread")
        );

        // 2b. Exact Group thread ID matches group chat; unlisted group chat does NOT hit FallbackDm or Dm sender
        let group_msg = sample_record(
            "m-grp",
            "message",
            "chat:19:squad-group",
            json!({
                "channel": "chat",
                "chatType": "group",
                "chatId": "19:squad-group",
                "from": "Олексій Коваленко",
                "text": "Sprint status?"
            }),
        );
        assert_eq!(
            match_rule(&rules, &group_msg).map(|r| r.id.as_str()),
            Some("group-thread")
        );

        let unlisted_group = sample_record(
            "m-grp-other",
            "message",
            "chat:19:other-group",
            json!({
                "channel": "chat",
                "chatType": "group",
                "chatId": "19:other-group",
                "from": "Олексій Коваленко",
                "text": "Anyone around?"
            }),
        );
        assert_eq!(match_rule(&rules, &unlisted_group), None);

        // 3. Microsoft user ID (case-insensitive) beats FallbackDm on unlisted 1:1 DM,
        // while a peer sharing only the display name never matches another person's rule.
        let dm_sender = sample_record(
            "m-dm-sender",
            "message",
            "chat:19:other-dm",
            json!({
                "channel": "chat",
                "chatType": "oneOnOne",
                "chatId": "19:other-dm",
                "from": "Олексій (інше ім'я)",
                "fromId": "AAD-OLEKSII-1",
                "text": "Привіт"
            }),
        );
        assert_eq!(
            match_rule(&rules, &dm_sender).map(|r| r.id.as_str()),
            Some("dm-sender-id")
        );

        let dm_same_name_stranger = sample_record(
            "m-dm-same-name",
            "message",
            "chat:19:stranger-dm",
            json!({
                "channel": "chat",
                "chatType": "oneOnOne",
                "chatId": "19:stranger-dm",
                "from": "Олексій Коваленко",
                "fromId": "aad-stranger-99",
                "text": "Привіт"
            }),
        );
        assert_eq!(
            match_rule(&rules, &dm_same_name_stranger).map(|r| r.id.as_str()),
            Some("fallback-dm")
        );

        // 3b & 4. Mail exact sender beats @domain rule; other sender at domain hits @domain rule
        let mail_exact = sample_record(
            "m-mail-1",
            "message",
            "mail:inbox",
            json!({
                "channel": "mail",
                "from": "Partner CTO",
                "fromAddress": "CTO@partner.example",
                "title": "Q4 roadmap",
                "text": "Please review"
            }),
        );
        assert_eq!(
            match_rule(&rules, &mail_exact).map(|r| r.id.as_str()),
            Some("mail-sender")
        );

        let mail_domain = sample_record(
            "m-mail-2",
            "message",
            "mail:inbox",
            json!({
                "channel": "mail",
                "from": "Analyst",
                "fromAddress": "analyst@partner.example",
                "title": "Metrics",
                "text": "Attached"
            }),
        );
        assert_eq!(
            match_rule(&rules, &mail_domain).map(|r| r.id.as_str()),
            Some("mail-domain")
        );

        // 5. Unlisted 1:1 DM falls back to FallbackDm, whereas unlisted mail does not
        let dm_unlisted = sample_record(
            "m-dm-unlisted",
            "message",
            "chat:19:new-peer",
            json!({
                "channel": "chat",
                "chatType": "oneOnOne",
                "chatId": "19:new-peer",
                "from": "Taylor Reed",
                "text": "Hey!"
            }),
        );
        assert_eq!(
            match_rule(&rules, &dm_unlisted).map(|r| r.id.as_str()),
            Some("fallback-dm")
        );

        let mail_unlisted = sample_record(
            "m-mail-unlisted",
            "message",
            "mail:inbox",
            json!({
                "channel": "mail",
                "from": "Stranger",
                "fromAddress": "hello@other.example",
                "title": "Cold outreach",
                "text": "Hi"
            }),
        );
        assert_eq!(match_rule(&rules, &mail_unlisted), None);
    }

    #[test]
    fn match_rule_skips_disabled_rules_but_honors_enabled_off_override() {
        let rules = vec![
            make_rule(
                "fallback-dm",
                true,
                TargetKind::FallbackDm,
                "*",
                ActionMode::Draft,
            ),
            make_rule(
                "disabled-vip",
                false,
                TargetKind::Dm,
                "vip@acme.example",
                ActionMode::Auto,
            ),
            make_rule(
                "muted-peer",
                true,
                TargetKind::Dm,
                "muted@acme.example",
                ActionMode::Off,
            ),
        ];

        let vip_dm = sample_record(
            "m-vip",
            "message",
            "chat:19:vip",
            json!({
                "channel": "chat",
                "chatKind": "oneOnOne",
                "senderEmail": "vip@acme.example",
                "from": "VIP Peer",
                "text": "Ping"
            }),
        );
        // Disabled rule is skipped -> lands on FallbackDm
        assert_eq!(
            match_rule(&rules, &vip_dm).map(|r| r.id.as_str()),
            Some("fallback-dm")
        );

        let muted_dm = sample_record(
            "m-muted",
            "message",
            "chat:19:muted",
            json!({
                "channel": "chat",
                "chatKind": "oneOnOne",
                "senderEmail": "muted@acme.example",
                "from": "Muted Peer",
                "text": "Ping"
            }),
        );
        // Enabled rule with ActionMode::Off overrides FallbackDm
        let matched = match_rule(&rules, &muted_dm).expect("matched muted rule");
        assert_eq!(matched.id, "muted-peer");
        assert_eq!(matched.mode, ActionMode::Off);
    }

    #[test]
    fn match_rule_parses_channel_prefix_and_rfc_angle_bracket_senders() {
        let rules = vec![
            make_rule(
                "chan-prefixed",
                true,
                TargetKind::Channel,
                "channel:team-ops:chan-incidents",
                ActionMode::Auto,
            ),
            make_rule(
                "mail-at-domain",
                true,
                TargetKind::Mail,
                "@client.example",
                ActionMode::Draft,
            ),
        ];

        let chan_from_conv = sample_record(
            "m-ch-conv",
            "message",
            "channel:team-ops:chan-incidents",
            json!({
                "channel": "chat",
                "chatKind": "team_channel",
                "conversationId": "channel:team-ops:chan-incidents:root-42",
                "text": "Incident bridge"
            }),
        );
        assert_eq!(
            match_rule(&rules, &chan_from_conv).map(|r| r.id.as_str()),
            Some("chan-prefixed")
        );

        let rfc_from_mail = sample_record(
            "m-rfc",
            "message",
            "mail:inbox",
            json!({
                "channel": "mail",
                "from": "\"Dana Sterling\" <dana.sterling@client.example>",
                "title": "Contract review",
                "text": "Please check section 4."
            }),
        );
        assert_eq!(
            match_rule(&rules, &rfc_from_mail).map(|r| r.id.as_str()),
            Some("mail-at-domain")
        );
    }

    #[test]
    fn match_rule_preserves_tacv2_channel_ids_and_fails_closed_on_unknown_chat_type() {
        let team_id = "00000000-0000-0000-0000-000000000001";
        let chan_a = "19:aaa111@thread.tacv2";
        let chan_b = "19:bbb222@thread.tacv2";

        let normalized_rule = make_rule(
            "chan-tacv2",
            true,
            TargetKind::Channel,
            &format!("channel:{team_id}:{chan_a}"),
            ActionMode::Auto,
        )
        .normalized();
        assert_eq!(normalized_rule.target_ref, format!("{team_id}:{chan_a}"));
        assert_eq!(
            crate::workspace::graph::parse_channel_ref(&normalized_rule.target_ref),
            Some((team_id.to_string(), chan_a.to_string()))
        );

        let rules = vec![
            normalized_rule,
            make_rule(
                "dm-sender",
                true,
                TargetKind::Dm,
                "aad-taylor-1",
                ActionMode::Auto,
            ),
            make_rule(
                "fallback-dm",
                true,
                TargetKind::FallbackDm,
                "*",
                ActionMode::Draft,
            ),
        ];

        // Exact match via source = "channel:<teamId>:19:aaa111@thread.tacv2"
        let msg_chan_a = sample_record(
            "m-tacv2-a",
            "message",
            &format!("channel:{team_id}:{chan_a}"),
            json!({
                "channel": "chat",
                "chatKind": "team_channel",
                "conversationId": format!("channel:{team_id}:{chan_a}:1765000000"),
                "from": "Taylor Reed",
                "text": "Deploy status?"
            }),
        );
        assert_eq!(
            match_rule(&rules, &msg_chan_a).map(|r| r.id.as_str()),
            Some("chan-tacv2")
        );

        // ConversationId fallback when source has no pair
        let msg_chan_a_conv_only = sample_record(
            "m-tacv2-conv",
            "message",
            "",
            json!({
                "channel": "chat",
                "chatKind": "team_channel",
                "conversationId": format!("channel:{team_id}:{chan_a}:1765000099"),
                "from": "Taylor Reed",
                "text": "Thread reply?"
            }),
        );
        assert_eq!(
            match_rule(&rules, &msg_chan_a_conv_only).map(|r| r.id.as_str()),
            Some("chan-tacv2")
        );

        // Sibling channel `19:bbb222@thread.tacv2` in the same team MUST NOT collide on `19`
        let msg_chan_b = sample_record(
            "m-tacv2-b",
            "message",
            &format!("channel:{team_id}:{chan_b}"),
            json!({
                "channel": "chat",
                "chatKind": "team_channel",
                "teamId": team_id,
                "channelId": chan_b,
                "conversationId": format!("channel:{team_id}:{chan_b}:1765000000"),
                "from": "Taylor Reed",
                "text": "Unwatched channel post"
            }),
        );
        assert_eq!(match_rule(&rules, &msg_chan_b), None);

        // Explicit unknown Graph `chatType` ("unknownFutureValue") fails closed (never hits Dm sender or FallbackDm)
        let unknown_chat = sample_record(
            "m-unknown-chat",
            "message",
            "chat:19:future-chat",
            json!({
                "channel": "chat",
                "chatType": "unknownFutureValue",
                "chatId": "19:future-chat",
                "from": "Taylor Reed",
                "fromId": "aad-taylor-1",
                "text": "Hello from unknown chatType"
            }),
        );
        assert_eq!(match_rule(&rules, &unknown_chat), None);

        // Multi-byte UTF-8 regression: byte index 8 (`"channel:".len()`) inside a Cyrillic codepoint
        // must never panic in `CommRule::normalized`, `parse_channel_pair`, or `parse_channel_conversation_pair`.
        let utf8_rule = make_rule(
            "chan-utf8",
            true,
            TargetKind::Channel,
            "1проєкт:general",
            ActionMode::Auto,
        )
        .normalized();
        assert_eq!(utf8_rule.target_ref, "1проєкт:general");
        let utf8_chan_msg = sample_record(
            "m-utf8-chan",
            "message",
            "1проєкт:general",
            json!({
                "channel": "chat",
                "chatKind": "team_channel",
                "conversationId": "1пошта-тред",
                "from": "Taylor Reed",
                "text": "UTF-8 boundary check"
            }),
        );
        assert_eq!(
            match_rule(std::slice::from_ref(&utf8_rule), &utf8_chan_msg).map(|r| r.id.as_str()),
            Some("chan-utf8")
        );
        let utf8_non_matching = sample_record(
            "m-utf8-other",
            "message",
            "1пошта-тред",
            json!({
                "channel": "chat",
                "chatKind": "team_channel",
                "conversationId": "1проєкт:general",
                "from": "Taylor Reed",
                "text": "No channel: prefix on conversationId"
            }),
        );
        assert_eq!(
            match_rule(std::slice::from_ref(&utf8_rule), &utf8_non_matching),
            None
        );
    }
}
