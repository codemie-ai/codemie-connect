//! The part of the user's Reply skill pack a reply run is given, already capped: one value that
//! the Twin's `twin` prompt section and a manual draft's built-in voice layer both render.

use crate::workspace::prompts;
use crate::workspace::twin::pack::{self, SkillPackStatus};
use crate::workspace::twin::rules::{CommRule, DeliveryShape, TargetKind, DEFAULT_PLAYBOOK};

/// A pack's `SKILL.md` in a reply input; a full skill of a few pages fits.
pub const SKILL_MD_MAX_CHARS: usize = 12_000;
const PINNED_PLAYBOOK_MAX_CHARS: usize = 8_000;
const AVAILABLE_PLAYBOOKS_MAX: usize = 12;
const AVAILABLE_PLAYBOOK_MAX_CHARS: usize = 3_000;
const CONTEXT_FILES_MAX: usize = 6;
const CONTEXT_FILE_MAX_CHARS: usize = 4_000;

/// The pack's own `SKILL.md` and its relative path inside the pack root.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillInstructions {
    pub path: String,
    pub markdown: String,
}

/// A context file: the user's notes about themselves and their work.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextFile {
    pub key: String,
    /// Relative path inside the pack root; `None` for a key the standalone pack does not know.
    pub path: Option<String>,
    pub title: String,
    pub markdown: String,
}

/// A playbook offered to the run, with its relative path inside the pack root.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaybookPreview {
    pub slug: String,
    pub path: String,
    pub name: String,
    pub audience: String,
    pub language: String,
    pub delivery: String,
    pub markdown: String,
}

/// The playbook the matched rule pins, with the excerpt its `source_ref` names.
#[derive(Clone, Debug, PartialEq)]
pub struct PinnedPlaybook {
    pub playbook: PlaybookPreview,
    pub source_excerpt: Option<String>,
}

/// What the matched communication rule says about the reply.
#[derive(Clone, Debug, PartialEq)]
pub struct RuleMeta {
    pub id: String,
    pub target_kind: TargetKind,
    pub delivery_shape: DeliveryShape,
    pub confidence_threshold: f32,
    pub playbook_preference: String,
}

/// The capped pack selection for one reply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackSelection {
    pub skill_md: Option<SkillInstructions>,
    pub context_files: Vec<ContextFile>,
    pub pinned: Option<PinnedPlaybook>,
    pub available: Vec<PlaybookPreview>,
    pub rule_meta: Option<RuleMeta>,
    /// The `<kb_hits>` block from the pack's `kb.py`, passed through as given.
    pub kb_hits: Option<String>,
}

impl PackSelection {
    /// The rule's playbook preference, `auto` without a rule.
    pub fn playbook_preference(&self) -> &str {
        self.rule_meta
            .as_ref()
            .map_or(DEFAULT_PLAYBOOK, |m| m.playbook_preference.as_str())
    }
}

/// What `rule` says about the reply; `None` without a rule.
pub fn rule_meta(rule: Option<&CommRule>) -> Option<RuleMeta> {
    rule.map(|r| RuleMeta {
        id: r.id.clone(),
        target_kind: r.target_kind,
        delivery_shape: r.delivery_shape,
        confidence_threshold: r.confidence_threshold,
        playbook_preference: r.playbook.clone(),
    })
}

fn preview(pack: &SkillPackStatus, pb: &pack::PlaybookDoc, cap: usize) -> PlaybookPreview {
    PlaybookPreview {
        slug: pb.slug.clone(),
        path: pack::playbook_path(pack, &pb.slug),
        name: pb.name.clone(),
        audience: pb.audience.clone(),
        language: pb.language.clone(),
        delivery: pb.delivery.clone(),
        markdown: prompts::cap_chars(&pb.markdown, cap),
    }
}

/// Selects from a usable pack what a reply run is given: the playbook `rule` pins (read from
/// disk, else the pack's loaded copy), the first 12 playbooks, the first 6 context files and
/// `SKILL.md`, each capped, with `rule`'s metadata and `kb_hits` as given.
pub fn select_pack(
    pack: &SkillPackStatus,
    rule: Option<&CommRule>,
    kb_hits: Option<String>,
) -> PackSelection {
    let preference = rule.map_or(DEFAULT_PLAYBOOK, |r| r.playbook.as_str());
    let pinned = if preference != DEFAULT_PLAYBOOK {
        pack::read_playbook(pack, preference)
            .ok()
            .or_else(|| {
                pack.playbooks
                    .iter()
                    .find(|p| p.slug == preference)
                    .cloned()
            })
            .map(|pb| PinnedPlaybook {
                playbook: preview(pack, &pb, PINNED_PLAYBOOK_MAX_CHARS),
                source_excerpt: pb.resolved_source_excerpt,
            })
    } else {
        None
    };
    let available = pack
        .playbooks
        .iter()
        .take(AVAILABLE_PLAYBOOKS_MAX)
        .map(|pb| preview(pack, pb, AVAILABLE_PLAYBOOK_MAX_CHARS))
        .collect();
    let context_files = pack
        .context_files
        .iter()
        .take(CONTEXT_FILES_MAX)
        .map(|cf| ContextFile {
            key: cf.key.clone(),
            path: pack::context_path(&cf.key),
            title: cf.title.clone(),
            markdown: prompts::cap_chars(&cf.markdown, CONTEXT_FILE_MAX_CHARS),
        })
        .collect();
    let skill_md = pack::read_skill_md(pack).map(|(path, markdown)| SkillInstructions {
        path,
        markdown: prompts::cap_chars(&markdown, SKILL_MD_MAX_CHARS),
    });
    PackSelection {
        skill_md,
        context_files,
        pinned,
        available,
        rule_meta: rule_meta(rule),
        kb_hits,
    }
}
