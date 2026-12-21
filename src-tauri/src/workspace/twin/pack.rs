//! Dual-Path Skill Pack Manager for Mature Automations & Reply Twin:
//! - `KnowledgeVault`: mounts a granted Knowledge (`obsidian` / `uses.knowledge`) vault
//!   with playbooks under `<vault>/skills/twin-communicator/`.
//! - `Standalone`: manages `<data_root>/skills/reply-twin/` with `SKILL.md`, `context/*.md`,
//!   `playbooks/*.md`, and optional sync to `<home>/.claude/skills/reply-twin/`.

use crate::plugins::manifest::{manifest_path, parse_manifest};
use crate::plugins::registry::{PluginPaths, Registry};
use crate::plugins::services::claude::refuse_redirecting;
use crate::plugins::services::fs::granted_roots;
use crate::storage::location::write_atomic;
use crate::workspace::models::{now, Result, WorkspaceError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_MARKDOWN_BYTES: usize = 256 * 1024;
const SKILL_MD_MAX_BYTES: u64 = 64 * 1024;
const SOURCE_EXCERPT_MAX_BYTES: u64 = 16 * 1024;
const SOURCE_EXCERPT_MAX_CHARS: usize = 4_000;
const STANDALONE_SKILL_SUBDIRS: &[&str] = &["skills", "reply-twin"];
const CLAUDE_HOME_SKILL_SUBDIRS: &[&str] = &[".claude", "skills", "reply-twin"];
const LEDGER_FILE: &str = ".connect-ledger.json";

const DEFAULT_SKILL_MD: &str = "---\n\
name: reply-twin\n\
description: Draft and evaluate replies in the workspace owner's authentic voice using local context and audience playbooks.\n\
---\n\
# Reply Twin Skill\n\
\n\
Use this skill to answer inbound chats, channels, and emails accurately in the owner's voice:\n\
\n\
1. Read `context/about-me.md` for role, working style, languages, and personal red-lines.\n\
2. Read `context/projects-and-faqs.md` and any attached `--add-dir` reference folders for verified facts.\n\
3. Load the matching audience playbook under `playbooks/*.md` and follow its tone, language, and delivery shape.\n\
4. Never invent commitments, dates, budgets, or unverified claims; lower confidence and hold for approval whenever facts are missing or a red-line applies.\n";

const DEFAULT_ABOUT_ME_MD: &str = "# About Me & Red-Lines\n\
\n\
## Role & Responsibilities\n\
- Describe your role, team, and core areas of ownership here.\n\
\n\
## Communication Preferences\n\
- Preferred languages and tone per audience.\n\
- Working hours and response expectations.\n\
\n\
## Personal Red-Lines (Always Hold for Approval)\n\
- Budget, pricing, or headcount commitments.\n\
- Binding external deadlines or legal/HR matters.\n\
- Any question where local context has a gap or contradiction.\n";

const DEFAULT_PROJECTS_FAQS_MD: &str = "# Projects & FAQs\n\
\n\
## Active Projects\n\
- Add current initiatives, owners, status links, and milestones.\n\
\n\
## Common Questions & Standard Answers\n\
- Add recurring questions and canonical answers with reference links.\n";

const DEFAULT_PB_CLOSE_TEAMMATES: &str = "---\n\
name: Close Teammates\n\
audience: Direct peers and engineering squad DMs\n\
language: match_sender\n\
delivery: burst_short\n\
confidence_threshold: 0.85\n\
---\n\
# Close Teammates\n\
\n\
- Match the sender's language naturally.\n\
- Put the direct answer or link in the first line without corporate filler.\n\
- Prefer short, conversational lines over long multi-paragraph blocks.\n";

const DEFAULT_PB_PROJECT_CHANNELS: &str = "---\n\
name: Project Channels\n\
audience: Group chats and team channels\n\
language: match_sender\n\
delivery: single\n\
confidence_threshold: 0.88\n\
---\n\
# Project Channels\n\
\n\
- Lead with concrete status, root cause, or reference links.\n\
- Keep replies scannable and strictly scoped to owned topics.\n\
- Skip pure acknowledgements or side chatter not directed at the owner.\n";

const DEFAULT_PB_FORMAL_STAKEHOLDERS: &str = "---\n\
name: Formal Stakeholders\n\
audience: Cross-team leadership, stakeholders, and email threads\n\
language: en\n\
delivery: email_plain\n\
confidence_threshold: 0.92\n\
---\n\
# Formal Stakeholders\n\
\n\
- Use clear, structured prose with explicit context and next steps.\n\
- Cite verified metrics or documents only; hold for review if any detail is uncertain.\n";

const STANDALONE_CONTEXT_SPECS: &[(&str, &str, &str, &str)] = &[
    (
        "about-me",
        "About Me & Red-Lines",
        "about-me.md",
        DEFAULT_ABOUT_ME_MD,
    ),
    (
        "projects-and-faqs",
        "Projects & FAQs",
        "projects-and-faqs.md",
        DEFAULT_PROJECTS_FAQS_MD,
    ),
];

const DEFAULT_PLAYBOOKS: &[(&str, &str)] = &[
    ("close-teammates", DEFAULT_PB_CLOSE_TEAMMATES),
    ("formal-stakeholders", DEFAULT_PB_FORMAL_STAKEHOLDERS),
    ("project-channels", DEFAULT_PB_PROJECT_CHANNELS),
];

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SkillMode {
    KnowledgeVault,
    #[default]
    Standalone,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct SkillSourcePref {
    pub mode: Option<SkillMode>,
    pub vault_root: Option<PathBuf>,
    pub extra_dirs: Vec<PathBuf>,
    pub sync_claude_home: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookMeta {
    pub slug: String,
    pub name: String,
    pub audience: String,
    pub language: String,
    pub delivery: String,
    pub confidence_threshold: f32,
    #[serde(default)]
    pub source_ref: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookDoc {
    pub slug: String,
    pub name: String,
    pub audience: String,
    pub language: String,
    pub delivery: String,
    pub confidence_threshold: f32,
    #[serde(default)]
    pub source_ref: Option<String>,
    pub markdown: String,
    #[serde(default)]
    pub resolved_source_excerpt: Option<String>,
}

impl PlaybookDoc {
    pub fn meta(&self) -> PlaybookMeta {
        PlaybookMeta {
            slug: self.slug.clone(),
            name: self.name.clone(),
            audience: self.audience.clone(),
            language: self.language.clone(),
            delivery: self.delivery.clone(),
            confidence_threshold: self.confidence_threshold,
            source_ref: self.source_ref.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextDoc {
    pub key: String,
    pub title: String,
    pub markdown: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOrigin {
    /// Written by Connect and unchanged on disk since Connect's last write.
    ConnectUnmodified,
    /// Written by Connect earlier, then modified (or deleted) outside Connect.
    UserModified,
    /// Never written by Connect.
    UserCreated,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackWriteRecord {
    pub sha256: String,
    pub written_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct PackWriteLedger {
    pub version: u32,
    pub files: BTreeMap<String, PackWriteRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkillPackStatus {
    pub mode: SkillMode,
    pub root: PathBuf,
    pub skill_dir: PathBuf,
    pub primary_available: bool,
    pub extra_dirs: Vec<PathBuf>,
    pub active_extra_dirs: Vec<PathBuf>,
    pub warnings: Vec<String>,
    pub playbooks: Vec<PlaybookDoc>,
    pub context_files: Vec<ContextDoc>,
    pub has_kb_script: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub managed_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modified_files: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawFrontmatter {
    name: Option<String>,
    audience: Option<String>,
    language: Option<String>,
    delivery: Option<String>,
    #[serde(alias = "confidenceThreshold")]
    confidence_threshold: Option<f32>,
    #[serde(alias = "sourceRef")]
    source_ref: Option<String>,
}

/// Validates playbook slugs against `^[a-z0-9][a-z0-9-]{0,63}$`.
pub fn valid_slug(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    (1..=64).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn require_valid_slug(slug: &str) -> Result<()> {
    if valid_slug(slug) {
        Ok(())
    } else {
        Err(WorkspaceError::new(
            "invalid_input",
            format!(
                "Invalid playbook slug \"{slug}\": use 1-64 lowercase letters, digits, or hyphens starting with a letter or digit."
            ),
        ))
    }
}

/// A folder path as one canonical string (its real path, or the real path of its nearest existing
/// ancestor joined with the rest), so Knowledge folder picks and the Twin's vault compare equal.
pub fn canonical_folder(raw: &str) -> String {
    canonicalize_with_existing_ancestor(Path::new(raw))
        .to_string_lossy()
        .into_owned()
}

/// Discovers granted vault folders from enabled Knowledge plugins (`id` is `"knowledge"` or
/// `"obsidian"`, or manifest `uses.knowledge` is declared), each as its canonical path.
pub fn discover_knowledge_vaults(data_root: &Path, private_root: &Path) -> Vec<PathBuf> {
    let paths = PluginPaths::new(data_root, private_root);
    let Ok(reg) = Registry::load(&paths) else {
        return Vec::new();
    };
    let mut vaults = Vec::new();
    for (id, inst) in &reg.installed {
        if !inst.enabled {
            continue;
        }
        let pkg_dir = paths.installed().join(id).join(&inst.version);
        if !is_knowledge_plugin(id, &pkg_dir) {
            continue;
        }
        for root_str in granted_roots(&paths, id) {
            if root_str.is_empty() {
                continue;
            }
            let pb = canonicalize_with_existing_ancestor(Path::new(&root_str));
            if !vaults.contains(&pb) {
                vaults.push(pb);
            }
        }
    }
    vaults
}

fn is_knowledge_plugin(id: &str, pkg_dir: &Path) -> bool {
    if matches!(id, "knowledge" | "obsidian") {
        return true;
    }
    if let Ok(m) = parse_manifest(pkg_dir) {
        return m.uses.contains_key("knowledge");
    }
    std::fs::read_to_string(manifest_path(pkg_dir))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("uses")?.as_object().cloned())
        .is_some_and(|u| u.contains_key("knowledge"))
}

/// Folders that hold keys, tokens and tool settings, refused wherever they appear in a vault or
/// reference folder's path.
pub(super) const SENSITIVE_DOT_DIRS: &[&str] = &[
    ".ssh",
    ".aws",
    ".azure",
    ".gnupg",
    ".password-store",
    ".netrc",
    ".codemie",
    ".claude",
    ".config",
    ".kube",
    ".docker",
];

/// Under the home folder, app data, keychains and browser profiles: refused, except the cloud
/// drives macOS keeps inside it (iCloud Drive, and OneDrive, Dropbox and others), which hold the
/// person's own files.
const SENSITIVE_HOME_DIRS: &[&str] = &["Library"];
const SYNCED_DRIVES_IN_HOME: &[&str] = &["Library/Mobile Documents", "Library/CloudStorage"];

pub(super) fn canonicalize_with_existing_ancestor(p: &Path) -> PathBuf {
    if let Ok(c) = dunce::canonicalize(p) {
        return c;
    }
    for anc in p.ancestors() {
        if let Ok(canon_anc) = dunce::canonicalize(anc) {
            if let Ok(rel) = p.strip_prefix(anc) {
                return canon_anc.join(rel);
            }
        }
    }
    p.to_path_buf()
}

pub(super) fn has_sensitive_dot_dir(p: &Path) -> bool {
    p.components().any(|c| match c {
        Component::Normal(os) => os
            .to_str()
            .is_some_and(|s| SENSITIVE_DOT_DIRS.iter().any(|d| s.eq_ignore_ascii_case(d))),
        _ => false,
    })
}

fn overlaps_private_root(canon_dir: &Path, canon_private: Option<&Path>) -> bool {
    canon_private.is_some_and(|cp| canon_dir.starts_with(cp) || cp.starts_with(canon_dir))
}

pub(super) fn overlaps_home_root(canon_dir: &Path, canon_home: &Path) -> bool {
    canon_dir == canon_home || canon_home.starts_with(canon_dir)
}

pub(super) fn find_overlapping_home_dot_dir(
    canon_dir: &Path,
    canon_home: &Path,
) -> Option<&'static str> {
    let in_synced_drive = SYNCED_DRIVES_IN_HOME
        .iter()
        .any(|d| canon_dir.starts_with(canon_home.join(d)));
    for &dot in SENSITIVE_DOT_DIRS.iter().chain(SENSITIVE_HOME_DIRS) {
        if in_synced_drive && SENSITIVE_HOME_DIRS.contains(&dot) {
            continue;
        }
        let dot_dir = canon_home.join(dot);
        if canon_dir.starts_with(&dot_dir) {
            return Some(dot);
        }
        if let Ok(canon_dot) = dunce::canonicalize(&dot_dir) {
            if canon_dir.starts_with(&canon_dot) || canon_dot.starts_with(canon_dir) {
                return Some(dot);
            }
        }
    }
    None
}

fn is_forbidden_skill_dir(
    canon_dir: &Path,
    canon_private: Option<&Path>,
    canon_home: Option<&Path>,
) -> bool {
    overlaps_private_root(canon_dir, canon_private)
        || has_sensitive_dot_dir(canon_dir)
        || canon_home.is_some_and(|ch| {
            overlaps_home_root(canon_dir, ch)
                || find_overlapping_home_dot_dir(canon_dir, ch).is_some()
        })
}

fn filter_extra_dirs(
    extra_dirs: &[PathBuf],
    canon_private: Option<&Path>,
    canon_home: Option<&Path>,
) -> (Vec<PathBuf>, Vec<String>) {
    let mut active = Vec::new();
    let mut warnings = Vec::new();
    for dir in extra_dirs {
        if !dir.is_absolute() {
            warnings.push(format!(
                "Reference folder is not an absolute path and was skipped: {}",
                dir.display()
            ));
            continue;
        }
        match dunce::canonicalize(dir) {
            Ok(canon) if canon.is_dir() => {
                if is_forbidden_skill_dir(&canon, canon_private, canon_home) {
                    warnings.push(format!(
                        "Reference folder overlaps private or credential storage and was skipped: {}",
                        dir.display()
                    ));
                    continue;
                }
                if refuse_redirecting(&canon).is_err() {
                    warnings.push(format!(
                        "Reference folder contains redirecting Claude settings and was skipped: {}",
                        dir.display()
                    ));
                    continue;
                }
                if !active.contains(&canon) {
                    active.push(canon);
                }
            }
            _ => warnings.push(format!(
                "Reference folder is missing or unmounted and was skipped: {}",
                dir.display()
            )),
        }
    }
    (active, warnings)
}

#[cfg(test)]
pub fn resolve_pack(
    data_root: &Path,
    private_root: &Path,
    preferred: Option<&SkillSourcePref>,
) -> Result<SkillPackStatus> {
    resolve_pack_with_home(data_root, private_root, None, preferred)
}

/// The reference folders a run may mount beside its Knowledge folder picks: absolute, present,
/// canonical, away from private or credential storage and free of redirecting Claude settings,
/// the same filter the Twin's pack applies to its extra folders.
pub fn usable_extra_dirs(
    dirs: &[String],
    private_root: &Path,
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let canon_private = (!private_root.as_os_str().is_empty())
        .then(|| canonicalize_with_existing_ancestor(private_root));
    let canon_home = home
        .filter(|h| !h.as_os_str().is_empty())
        .map(canonicalize_with_existing_ancestor);
    let dirs: Vec<PathBuf> = dirs
        .iter()
        .map(|d| PathBuf::from(d.trim()))
        .filter(|d| !d.as_os_str().is_empty())
        .collect();
    filter_extra_dirs(&dirs, canon_private.as_deref(), canon_home.as_deref()).0
}

pub fn resolve_pack_with_home(
    data_root: &Path,
    private_root: &Path,
    home: Option<&Path>,
    preferred: Option<&SkillSourcePref>,
) -> Result<SkillPackStatus> {
    let canon_private = (!private_root.as_os_str().is_empty())
        .then(|| canonicalize_with_existing_ancestor(private_root));
    let canon_home = home
        .filter(|h| !h.as_os_str().is_empty())
        .map(canonicalize_with_existing_ancestor);
    let extra_dirs = preferred.map(|p| p.extra_dirs.clone()).unwrap_or_default();
    let (active_extra_dirs, mut warnings) =
        filter_extra_dirs(&extra_dirs, canon_private.as_deref(), canon_home.as_deref());

    let pref_mode = preferred.and_then(|p| p.mode);
    let pref_vault = preferred
        .and_then(|p| p.vault_root.clone())
        .filter(|p| !p.as_os_str().is_empty());

    match (pref_mode, pref_vault) {
        (Some(SkillMode::Standalone), _) => Ok(load_standalone_status(
            data_root,
            extra_dirs,
            active_extra_dirs,
            warnings,
        )),
        (Some(SkillMode::KnowledgeVault), Some(vault_root)) | (None, Some(vault_root)) => {
            Ok(load_vault_status(
                &vault_root,
                canon_private.as_deref(),
                canon_home.as_deref(),
                extra_dirs,
                active_extra_dirs,
                warnings,
            ))
        }
        (Some(SkillMode::KnowledgeVault), None) => {
            let discovered = discover_knowledge_vaults(data_root, private_root);
            if let Some(chosen) = choose_discovered_vault(
                &discovered,
                canon_private.as_deref(),
                canon_home.as_deref(),
            ) {
                Ok(load_vault_status(
                    &chosen,
                    canon_private.as_deref(),
                    canon_home.as_deref(),
                    extra_dirs,
                    active_extra_dirs,
                    warnings,
                ))
            } else {
                warnings.insert(0, "No granted Knowledge plugin vault was found.".into());
                Ok(SkillPackStatus {
                    mode: SkillMode::KnowledgeVault,
                    root: PathBuf::new(),
                    skill_dir: PathBuf::new(),
                    primary_available: false,
                    extra_dirs,
                    active_extra_dirs,
                    warnings,
                    playbooks: Vec::new(),
                    context_files: Vec::new(),
                    has_kb_script: false,
                    managed_files: Vec::new(),
                    modified_files: Vec::new(),
                })
            }
        }
        (None, None) => {
            let discovered = discover_knowledge_vaults(data_root, private_root);
            if let Some(existing_vault) =
                choose_existing_vault(&discovered, canon_private.as_deref(), canon_home.as_deref())
            {
                return Ok(load_vault_status(
                    &existing_vault,
                    canon_private.as_deref(),
                    canon_home.as_deref(),
                    extra_dirs,
                    active_extra_dirs,
                    warnings,
                ));
            }
            let standalone = load_standalone_status(
                data_root,
                extra_dirs.clone(),
                active_extra_dirs.clone(),
                warnings.clone(),
            );
            if standalone.primary_available || discovered.is_empty() {
                return Ok(standalone);
            }
            Ok(load_vault_status(
                &discovered[0],
                canon_private.as_deref(),
                canon_home.as_deref(),
                extra_dirs,
                active_extra_dirs,
                warnings,
            ))
        }
    }
}

fn choose_existing_vault(
    candidates: &[PathBuf],
    canon_private: Option<&Path>,
    canon_home: Option<&Path>,
) -> Option<PathBuf> {
    let existing: Vec<PathBuf> = candidates
        .iter()
        .filter_map(|p| dunce::canonicalize(p).ok())
        .filter(|p| p.is_dir() && !is_forbidden_skill_dir(p, canon_private, canon_home))
        .collect();
    existing
        .iter()
        .find(|p| p.join("knowledge").is_dir() || p.join("skills/twin-communicator").is_dir())
        .or_else(|| existing.first())
        .cloned()
}

fn choose_discovered_vault(
    candidates: &[PathBuf],
    canon_private: Option<&Path>,
    canon_home: Option<&Path>,
) -> Option<PathBuf> {
    choose_existing_vault(candidates, canon_private, canon_home)
        .or_else(|| candidates.first().cloned())
}

fn load_vault_status(
    vault_root: &Path,
    canon_private: Option<&Path>,
    canon_home: Option<&Path>,
    extra_dirs: Vec<PathBuf>,
    active_extra_dirs: Vec<PathBuf>,
    mut warnings: Vec<String>,
) -> SkillPackStatus {
    let canon = dunce::canonicalize(vault_root).ok().filter(|p| p.is_dir());
    let Some(canon_root) = canon else {
        warnings.insert(
            0,
            format!(
                "Knowledge vault is missing or unmounted: {}",
                vault_root.display()
            ),
        );
        return SkillPackStatus {
            mode: SkillMode::KnowledgeVault,
            root: vault_root.to_path_buf(),
            skill_dir: vault_root.join("skills/twin-communicator"),
            primary_available: false,
            extra_dirs,
            active_extra_dirs,
            warnings,
            playbooks: Vec::new(),
            context_files: Vec::new(),
            has_kb_script: false,
            managed_files: Vec::new(),
            modified_files: Vec::new(),
        };
    };
    if is_forbidden_skill_dir(&canon_root, canon_private, canon_home) {
        warnings.insert(
            0,
            format!(
                "Knowledge vault overlaps Connect private or credential storage and was blocked: {}",
                vault_root.display()
            ),
        );
        return SkillPackStatus {
            mode: SkillMode::KnowledgeVault,
            root: vault_root.to_path_buf(),
            skill_dir: vault_root.join("skills/twin-communicator"),
            primary_available: false,
            extra_dirs,
            active_extra_dirs,
            warnings,
            playbooks: Vec::new(),
            context_files: Vec::new(),
            has_kb_script: false,
            managed_files: Vec::new(),
            modified_files: Vec::new(),
        };
    }

    let skill_dir = canon_root.join("skills/twin-communicator");
    let playbooks = load_playbooks_for_status(&canon_root, &skill_dir, &mut warnings);
    let has_kb_script = matches!(
        ensure_existing_inside(&canon_root, Path::new("scripts/kb.py")),
        Ok(Some(p)) if p.is_file()
    );
    let (managed_files, modified_files) = inspect_ledger_status(&skill_dir);

    SkillPackStatus {
        mode: SkillMode::KnowledgeVault,
        root: canon_root,
        skill_dir,
        primary_available: true,
        extra_dirs,
        active_extra_dirs,
        warnings,
        playbooks,
        context_files: Vec::new(),
        has_kb_script,
        managed_files,
        modified_files,
    }
}

fn load_standalone_status(
    data_root: &Path,
    extra_dirs: Vec<PathBuf>,
    active_extra_dirs: Vec<PathBuf>,
    mut warnings: Vec<String>,
) -> SkillPackStatus {
    let base_data = dunce::canonicalize(data_root).unwrap_or_else(|_| data_root.to_path_buf());
    let raw_root = base_data.join("skills/reply-twin");
    let canon = dunce::canonicalize(&raw_root)
        .ok()
        .filter(|p| p.is_dir() && p.starts_with(&base_data));
    let Some(canon_root) = canon else {
        return SkillPackStatus {
            mode: SkillMode::Standalone,
            root: raw_root.clone(),
            skill_dir: raw_root,
            primary_available: false,
            extra_dirs,
            active_extra_dirs,
            warnings,
            playbooks: Vec::new(),
            context_files: Vec::new(),
            has_kb_script: false,
            managed_files: Vec::new(),
            modified_files: Vec::new(),
        };
    };

    let primary_available = matches!(
        ensure_existing_inside(&canon_root, Path::new("SKILL.md")),
        Ok(Some(p)) if p.is_file()
    );
    let playbooks = load_playbooks_for_status(&canon_root, &canon_root, &mut warnings);
    let context_files = load_standalone_contexts(&canon_root, &mut warnings);
    let (managed_files, modified_files) = inspect_ledger_status(&canon_root);

    SkillPackStatus {
        mode: SkillMode::Standalone,
        skill_dir: canon_root.clone(),
        root: canon_root,
        primary_available,
        extra_dirs,
        active_extra_dirs,
        warnings,
        playbooks,
        context_files,
        has_kb_script: false,
        managed_files,
        modified_files,
    }
}

pub fn scaffold_standalone_pack(
    data_root: &Path,
    home: Option<&Path>,
    sync_claude_home: bool,
) -> Result<SkillPackStatus> {
    let canon_data = ensure_base_dir(data_root)?;
    write_if_missing_recorded(
        &canon_data,
        STANDALONE_SKILL_SUBDIRS,
        STANDALONE_SKILL_SUBDIRS,
        "SKILL.md",
        "SKILL.md",
        DEFAULT_SKILL_MD.as_bytes(),
    )?;
    for (_, _, file_name, default_md) in STANDALONE_CONTEXT_SPECS {
        let rel = format!("context/{file_name}");
        write_if_missing_recorded(
            &canon_data,
            STANDALONE_SKILL_SUBDIRS,
            &["skills", "reply-twin", "context"],
            file_name,
            &rel,
            default_md.as_bytes(),
        )?;
    }
    for (slug, default_md) in DEFAULT_PLAYBOOKS {
        let file_name = format!("{slug}.md");
        let rel = format!("playbooks/{file_name}");
        write_if_missing_recorded(
            &canon_data,
            STANDALONE_SKILL_SUBDIRS,
            &["skills", "reply-twin", "playbooks"],
            &file_name,
            &rel,
            default_md.as_bytes(),
        )?;
    }

    let mut status = load_standalone_status(&canon_data, Vec::new(), Vec::new(), Vec::new());
    if sync_claude_home {
        match home {
            Some(home_dir) => {
                let sync_warnings = sync_standalone_to_claude_home(&status.root, home_dir)?;
                status.warnings.extend(sync_warnings);
            }
            None => status.warnings.push(
                "Cannot sync skill to ~/.claude/skills: home folder was not provided.".into(),
            ),
        }
    }
    Ok(status)
}

pub(super) fn sync_standalone_to_claude_home(
    canon_standalone_root: &Path,
    home_dir: &Path,
) -> Result<Vec<String>> {
    let canon_home = ensure_base_dir(home_dir)?;
    let mut warnings = Vec::new();
    let sync_one = |subdirs: &[&str],
                    file_name: &str,
                    rel_key: &str,
                    bytes: &[u8],
                    warnings: &mut Vec<String>|
     -> Result<()> {
        let dst = prepare_write_target(&canon_home, subdirs, file_name)?;
        let new_sha = sha256_hex(bytes);
        if let Ok(existing) = std::fs::read(&dst) {
            let existing_sha = sha256_hex(&existing);
            if existing_sha == new_sha {
                record_pack_write(&canon_home, CLAUDE_HOME_SKILL_SUBDIRS, rel_key, bytes)?;
                return Ok(());
            }
            let claude_skill_dir = canon_home.join(".claude/skills/reply-twin");
            if inspect_file_origin(&claude_skill_dir, rel_key, &existing)
                != FileOrigin::ConnectUnmodified
            {
                let skill = if cfg!(windows) {
                    r"%USERPROFILE%\.claude\skills\reply-twin"
                } else {
                    "~/.claude/skills/reply-twin"
                };
                warnings.push(format!(
                    "Skipped syncing {rel_key} to {skill} because it was created or edited outside Connect."
                ));
                return Ok(());
            }
        }
        write_atomic(&dst, bytes)?;
        record_pack_write(&canon_home, CLAUDE_HOME_SKILL_SUBDIRS, rel_key, bytes)?;
        Ok(())
    };

    if let Some(skill_path) = ensure_existing_inside(canon_standalone_root, Path::new("SKILL.md"))?
    {
        let bytes = std::fs::read(&skill_path)?;
        sync_one(
            CLAUDE_HOME_SKILL_SUBDIRS,
            "SKILL.md",
            "SKILL.md",
            &bytes,
            &mut warnings,
        )?;
    }
    for (_, _, file_name, _) in STANDALONE_CONTEXT_SPECS {
        let rel = Path::new("context").join(file_name);
        if let Some(src) = ensure_existing_inside(canon_standalone_root, &rel)? {
            if src.is_file() {
                let bytes = std::fs::read(&src)?;
                let rel_key = format!("context/{file_name}");
                sync_one(
                    &[".claude", "skills", "reply-twin", "context"],
                    file_name,
                    &rel_key,
                    &bytes,
                    &mut warnings,
                )?;
            }
        }
    }
    if let Some(pb_dir) = ensure_existing_inside(canon_standalone_root, Path::new("playbooks"))? {
        if pb_dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&pb_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let Some(slug) = name.strip_suffix(".md") else {
                        continue;
                    };
                    if !valid_slug(slug) {
                        continue;
                    }
                    let rel = Path::new("playbooks").join(&name);
                    if let Some(src) = ensure_existing_inside(canon_standalone_root, &rel)? {
                        if src.is_file() {
                            let bytes = std::fs::read(&src)?;
                            let rel_key = format!("playbooks/{name}");
                            sync_one(
                                &[".claude", "skills", "reply-twin", "playbooks"],
                                &name,
                                &rel_key,
                                &bytes,
                                &mut warnings,
                            )?;
                        }
                    }
                }
            }
        }
    }
    Ok(warnings)
}

/// Why a pack cannot be used at all.
#[derive(Clone, Debug, PartialEq)]
pub enum UnavailableReason {
    /// The pack root is not granted or not a folder on disk.
    Missing,
    /// The folder's own Claude settings reroute Claude (`refuse_redirecting`).
    Redirecting,
    /// The folder is there but cannot be read.
    Error(String),
}

/// The one answer to "may this pack be used?" for drafts, the Twin and automations.
#[derive(Clone, Debug, PartialEq)]
pub enum PackReadiness {
    /// Usable and holds something to follow: a SKILL.md, a playbook or a context note.
    Ready,
    /// Usable, but holds nothing to follow yet.
    Empty,
    Unavailable(UnavailableReason),
}

pub fn readiness(pack: &SkillPackStatus) -> PackReadiness {
    if !pack.primary_available || !pack.root.is_dir() {
        return PackReadiness::Unavailable(UnavailableReason::Missing);
    }
    if refuse_redirecting(&pack.root).is_err() {
        return PackReadiness::Unavailable(UnavailableReason::Redirecting);
    }
    if let Err(e) = std::fs::read_dir(&pack.root) {
        return PackReadiness::Unavailable(UnavailableReason::Error(e.to_string()));
    }
    if !pack.playbooks.is_empty() || !pack.context_files.is_empty() || read_skill_md(pack).is_some()
    {
        PackReadiness::Ready
    } else {
        PackReadiness::Empty
    }
}

/// Whether a manual Draft with AI uses this pack (spec 5.2, `draftSkillReady` in
/// `skill_pack_status`): [`PackReadiness::Ready`]. A granted vault without a Reply skill is not
/// enough, and a pack whose folder reroutes Claude is refused.
pub fn ready_for_drafts(pack: &SkillPackStatus) -> bool {
    matches!(readiness(pack), PackReadiness::Ready)
}

/// Where a playbook lives inside the pack root, as Claude may cite it.
pub fn playbook_path(pack: &SkillPackStatus, slug: &str) -> String {
    match pack.mode {
        SkillMode::KnowledgeVault => format!("skills/twin-communicator/playbooks/{slug}.md"),
        SkillMode::Standalone => format!("playbooks/{slug}.md"),
    }
}

/// Where a standalone context file lives inside the pack root; `None` for an unknown key.
pub fn context_path(key: &str) -> Option<String> {
    STANDALONE_CONTEXT_SPECS
        .iter()
        .find(|(k, ..)| *k == key)
        .map(|(_, _, file_name, _)| format!("context/{file_name}"))
}

pub fn read_playbook(pack: &SkillPackStatus, slug: &str) -> Result<PlaybookDoc> {
    require_valid_slug(slug)?;
    let canon_root = dunce::canonicalize(&pack.root).map_err(|_| {
        WorkspaceError::new("permission_required", "Skill pack root is unavailable.")
    })?;
    if pack.mode == SkillMode::Standalone {
        ensure_standalone_root_shape(&canon_root)?;
    }
    let rel_pb = PathBuf::from(playbook_path(pack, slug));
    let Some(real_pb) = ensure_existing_inside(&canon_root, &rel_pb)? else {
        return Err(WorkspaceError::new(
            "not_found",
            format!("Playbook \"{slug}\" was not found."),
        ));
    };
    if !real_pb.is_file() {
        return Err(WorkspaceError::new(
            "not_found",
            format!("Playbook \"{slug}\" is not a file."),
        ));
    }
    let markdown = std::fs::read_to_string(&real_pb)?;
    let meta = parse_playbook_meta(slug, &markdown);
    let resolved_source_excerpt = match meta.source_ref.as_deref() {
        Some(sr) => resolve_source_ref(&canon_root, sr)?,
        None => None,
    };
    Ok(PlaybookDoc {
        slug: meta.slug,
        name: meta.name,
        audience: meta.audience,
        language: meta.language,
        delivery: meta.delivery,
        confidence_threshold: meta.confidence_threshold,
        source_ref: meta.source_ref,
        markdown,
        resolved_source_excerpt,
    })
}

/// The pack's own `SKILL.md` (the user's Reply Twin skill) and its path inside the pack root:
/// `skills/twin-communicator/SKILL.md` in a vault, `SKILL.md` in a standalone pack. Read through
/// the same containment checks as playbooks, so a path or symlink leaving the root is refused;
/// a missing, empty or refused file is `None`. At most 64 KB are read.
pub fn read_skill_md(pack: &SkillPackStatus) -> Option<(String, String)> {
    let canon_root = dunce::canonicalize(&pack.root).ok()?;
    let rel = match pack.mode {
        SkillMode::KnowledgeVault => "skills/twin-communicator/SKILL.md",
        SkillMode::Standalone => {
            ensure_standalone_root_shape(&canon_root).ok()?;
            "SKILL.md"
        }
    };
    let real = ensure_existing_inside(&canon_root, Path::new(rel)).ok()??;
    if !real.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    std::fs::File::open(&real)
        .ok()?
        .take(SKILL_MD_MAX_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    let markdown = String::from_utf8_lossy(&buf).trim().to_string();
    (!markdown.is_empty()).then(|| (rel.to_string(), markdown))
}

pub fn save_playbook(pack: &SkillPackStatus, slug: &str, markdown: &str) -> Result<PlaybookMeta> {
    require_valid_slug(slug)?;
    if markdown.len() > MAX_MARKDOWN_BYTES {
        return Err(WorkspaceError::new(
            "invalid_input",
            "Playbook markdown exceeds the 256 KB limit.",
        ));
    }
    let canon_root = dunce::canonicalize(&pack.root).map_err(|_| {
        WorkspaceError::new("permission_required", "Skill pack root is unavailable.")
    })?;
    let expected_skill_dir = match pack.mode {
        SkillMode::KnowledgeVault => canon_root.join("skills/twin-communicator"),
        SkillMode::Standalone => {
            ensure_standalone_root_shape(&canon_root)?;
            canon_root.clone()
        }
    };
    if let Ok(canon_pack_skill) = dunce::canonicalize(&pack.skill_dir) {
        if canon_pack_skill != expected_skill_dir {
            return Err(WorkspaceError::new(
                "permission_required",
                "Skill directory lies outside the allowed skill pack boundary.",
            ));
        }
    }

    let meta = parse_playbook_meta(slug, markdown);
    if let Some(sr) = meta.source_ref.as_deref() {
        let _ = resolve_source_ref(&canon_root, sr)?;
    }

    let file_name = format!("{slug}.md");
    let (skill_subdirs, subdirs): (&[&str], &[&str]) = match pack.mode {
        SkillMode::KnowledgeVault => (
            &["skills", "twin-communicator"],
            &["skills", "twin-communicator", "playbooks"],
        ),
        SkillMode::Standalone => (&[], &["playbooks"]),
    };
    let target = prepare_write_target(&canon_root, subdirs, &file_name)?;
    write_atomic(&target, markdown.as_bytes())?;
    let rel_key = format!("playbooks/{file_name}");
    record_pack_write(&canon_root, skill_subdirs, &rel_key, markdown.as_bytes())?;
    Ok(meta)
}

pub fn save_standalone_context(data_root: &Path, file_key: &str, markdown: &str) -> Result<()> {
    if markdown.len() > MAX_MARKDOWN_BYTES {
        return Err(WorkspaceError::new(
            "invalid_input",
            "Context file exceeds the 256 KB limit.",
        ));
    }
    let Some((_, _, file_name, _)) = STANDALONE_CONTEXT_SPECS
        .iter()
        .find(|(k, _, _, _)| *k == file_key)
    else {
        return Err(WorkspaceError::new(
            "invalid_input",
            format!("Unknown standalone context key \"{file_key}\"."),
        ));
    };
    let canon_data = ensure_base_dir(data_root)?;
    let target =
        prepare_write_target(&canon_data, &["skills", "reply-twin", "context"], file_name)?;
    write_atomic(&target, markdown.as_bytes())?;
    let rel_key = format!("context/{file_name}");
    record_pack_write(
        &canon_data,
        STANDALONE_SKILL_SUBDIRS,
        &rel_key,
        markdown.as_bytes(),
    )?;
    Ok(())
}

fn ensure_standalone_root_shape(canon_root: &Path) -> Result<()> {
    let valid = canon_root.file_name().is_some_and(|n| n == "reply-twin")
        && canon_root
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n == "skills");
    if valid {
        Ok(())
    } else {
        Err(WorkspaceError::new(
            "permission_required",
            "Standalone skill root must be <data_root>/skills/reply-twin.",
        ))
    }
}

fn ensure_base_dir(dir: &Path) -> Result<PathBuf> {
    if !dir.is_absolute() {
        return Err(WorkspaceError::new(
            "invalid_input",
            "Path must be absolute.",
        ));
    }
    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(WorkspaceError::new(
                "permission_required",
                "Base directory may not be a symbolic link.",
            ));
        }
    } else {
        std::fs::create_dir_all(dir)?;
    }
    dunce::canonicalize(dir)
        .map_err(|_| WorkspaceError::new("permission_required", "Base directory is unavailable."))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn read_pack_ledger(skill_dir: &Path) -> PackWriteLedger {
    let Ok(canon_skill) = dunce::canonicalize(skill_dir) else {
        return PackWriteLedger::default();
    };
    let Ok(Some(ledger_path)) = ensure_existing_inside(&canon_skill, Path::new(LEDGER_FILE)) else {
        return PackWriteLedger::default();
    };
    std::fs::read_to_string(ledger_path)
        .ok()
        .and_then(|s| serde_json::from_str::<PackWriteLedger>(&s).ok())
        .unwrap_or_default()
}

/// Reports whether `rel_path` inside `skill_dir` was written by Connect and left untouched,
/// written by Connect then edited externally, or created outside Connect.
pub fn inspect_file_origin(skill_dir: &Path, rel_path: &str, current_bytes: &[u8]) -> FileOrigin {
    let ledger = read_pack_ledger(skill_dir);
    let Some(entry) = ledger.files.get(rel_path) else {
        return FileOrigin::UserCreated;
    };
    if entry.sha256 == sha256_hex(current_bytes) {
        FileOrigin::ConnectUnmodified
    } else {
        FileOrigin::UserModified
    }
}

fn inspect_ledger_status(skill_dir: &Path) -> (Vec<String>, Vec<String>) {
    let Ok(canon_skill) = dunce::canonicalize(skill_dir) else {
        return (Vec::new(), Vec::new());
    };
    let ledger = read_pack_ledger(&canon_skill);
    if ledger.files.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut managed = Vec::with_capacity(ledger.files.len());
    let mut modified = Vec::new();
    for (rel, entry) in &ledger.files {
        managed.push(rel.clone());
        let matches_disk = match ensure_existing_inside(&canon_skill, Path::new(rel)) {
            Ok(Some(path)) if path.is_file() => std::fs::read(&path)
                .ok()
                .is_some_and(|bytes| sha256_hex(&bytes) == entry.sha256),
            _ => false,
        };
        if !matches_disk {
            modified.push(rel.clone());
        }
    }
    (managed, modified)
}

fn record_pack_write(
    canon_base: &Path,
    skill_subdirs: &[&str],
    rel_key: &str,
    bytes: &[u8],
) -> Result<()> {
    let ledger_target = prepare_write_target(canon_base, skill_subdirs, LEDGER_FILE)?;
    let mut skill_dir = canon_base.to_path_buf();
    for seg in skill_subdirs {
        skill_dir.push(seg);
    }
    let mut ledger = read_pack_ledger(&skill_dir);
    ledger.version = 1;
    ledger.files.insert(
        rel_key.to_string(),
        PackWriteRecord {
            sha256: sha256_hex(bytes),
            written_at: now(),
        },
    );
    let encoded = serde_json::to_vec_pretty(&ledger)
        .map_err(|_| WorkspaceError::new("storage", "Could not serialize skill pack ledger."))?;
    write_atomic(&ledger_target, &encoded)?;
    Ok(())
}

fn write_if_missing_recorded(
    canon_base: &Path,
    skill_subdirs: &[&str],
    subdirs: &[&str],
    file_name: &str,
    rel_key: &str,
    bytes: &[u8],
) -> Result<()> {
    let target = prepare_write_target(canon_base, subdirs, file_name)?;
    if std::fs::symlink_metadata(&target).is_err() {
        write_atomic(&target, bytes)?;
        record_pack_write(canon_base, skill_subdirs, rel_key, bytes)?;
    }
    Ok(())
}

/// Ensures every directory in `subdirs` under `canon_base` is a real directory (never a symlink)
/// and that `file_name` inside it is not a symlink or directory.
fn prepare_write_target(canon_base: &Path, subdirs: &[&str], file_name: &str) -> Result<PathBuf> {
    let mut cur = canon_base.to_path_buf();
    for seg in subdirs {
        cur.push(seg);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(WorkspaceError::new(
                        "permission_required",
                        "Refusing to write through a symbolic link.",
                    ));
                }
                if !meta.is_dir() {
                    return Err(WorkspaceError::new(
                        "invalid_input",
                        format!("\"{}\" is not a directory.", cur.display()),
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&cur)?;
            }
            Err(e) => return Err(WorkspaceError::from(e)),
        }
        let canon_cur = dunce::canonicalize(&cur).map_err(|_| {
            WorkspaceError::new("permission_required", "Failed to verify target directory.")
        })?;
        if !canon_cur.starts_with(canon_base) {
            return Err(WorkspaceError::new(
                "permission_required",
                "Target directory escapes the skill pack boundary.",
            ));
        }
    }

    let target = cur.join(file_name);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err(WorkspaceError::new(
                "permission_required",
                "Refusing to overwrite a symbolic link.",
            ));
        }
        if meta.is_dir() {
            return Err(WorkspaceError::new(
                "invalid_input",
                "Target file path is an existing directory.",
            ));
        }
    }
    Ok(target)
}

/// Resolves `rel` inside `canon_base` for reads, verifying every path component and rejecting any
/// symlink or traversal that escapes `canon_base` with `permission_required`.
fn ensure_existing_inside(canon_base: &Path, rel: &Path) -> Result<Option<PathBuf>> {
    if rel.as_os_str().is_empty()
        || rel.is_absolute()
        || rel.components().any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(WorkspaceError::new(
            "permission_required",
            "Relative path may not traverse outside the skill pack root.",
        ));
    }
    let mut cur = canon_base.to_path_buf();
    for comp in rel.components() {
        let Component::Normal(part) = comp else {
            return Err(WorkspaceError::new(
                "permission_required",
                "Invalid path component.",
            ));
        };
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(WorkspaceError::from(e)),
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let real = dunce::canonicalize(&cur).map_err(|_| {
                        WorkspaceError::new(
                            "permission_required",
                            "Symbolic link points to an inaccessible or external target.",
                        )
                    })?;
                    if !real.starts_with(canon_base) {
                        return Err(WorkspaceError::new(
                            "permission_required",
                            "Symbolic link escapes the skill pack root.",
                        ));
                    }
                    cur = real;
                }
            }
        }
    }
    let real = dunce::canonicalize(&cur).map_err(|_| {
        WorkspaceError::new(
            "permission_required",
            "Resolved path is inaccessible or escapes the skill pack root.",
        )
    })?;
    if !real.starts_with(canon_base) {
        return Err(WorkspaceError::new(
            "permission_required",
            "Resolved path escapes the skill pack root.",
        ));
    }
    Ok(Some(real))
}

fn resolve_source_ref(canon_root: &Path, raw_ref: &str) -> Result<Option<String>> {
    let trimmed = raw_ref.trim().trim_start_matches("./");
    if trimmed.is_empty() {
        return Ok(None);
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(WorkspaceError::new(
            "permission_required",
            "Playbook source_ref may not point outside the skill pack root.",
        ));
    }
    if let Some(found) = ensure_existing_inside(canon_root, rel)? {
        if found.is_file() {
            return read_excerpt(&found).map(Some);
        }
    }
    let kn_rel = Path::new("knowledge").join(rel);
    if let Some(found) = ensure_existing_inside(canon_root, &kn_rel)? {
        if found.is_file() {
            return read_excerpt(&found).map(Some);
        }
    }
    Ok(None)
}

fn read_excerpt(path: &Path) -> Result<String> {
    let mut buf = Vec::new();
    let file = std::fs::File::open(path)?;
    file.take(SOURCE_EXCERPT_MAX_BYTES).read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf);
    let excerpt: String = text.trim().chars().take(SOURCE_EXCERPT_MAX_CHARS).collect();
    Ok(excerpt)
}

fn load_playbooks_for_status(
    canon_root: &Path,
    skill_dir: &Path,
    warnings: &mut Vec<String>,
) -> Vec<PlaybookDoc> {
    let rel_pb_dir = if skill_dir == canon_root {
        Path::new("playbooks")
    } else {
        Path::new("skills/twin-communicator/playbooks")
    };
    let pb_dir = match ensure_existing_inside(canon_root, rel_pb_dir) {
        Ok(Some(dir)) if dir.is_dir() => dir,
        Ok(_) => return Vec::new(),
        Err(e) => {
            warnings.push(format!("Skipped playbooks directory: {}", e.message));
            return Vec::new();
        }
    };
    let Ok(entries) = std::fs::read_dir(&pb_dir) else {
        return Vec::new();
    };
    let mut slugs: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".md").map(str::to_string)
        })
        .collect();
    slugs.sort();

    let dummy_pack = SkillPackStatus {
        mode: if skill_dir == canon_root {
            SkillMode::Standalone
        } else {
            SkillMode::KnowledgeVault
        },
        root: canon_root.to_path_buf(),
        skill_dir: skill_dir.to_path_buf(),
        primary_available: true,
        extra_dirs: Vec::new(),
        active_extra_dirs: Vec::new(),
        warnings: Vec::new(),
        playbooks: Vec::new(),
        context_files: Vec::new(),
        has_kb_script: false,
        managed_files: Vec::new(),
        modified_files: Vec::new(),
    };

    let mut out = Vec::new();
    for slug in slugs {
        match read_playbook(&dummy_pack, &slug) {
            Ok(doc) => out.push(doc),
            Err(e) => warnings.push(format!("Skipped playbook \"{slug}\": {}", e.message)),
        }
    }
    out
}

fn load_standalone_contexts(canon_root: &Path, warnings: &mut Vec<String>) -> Vec<ContextDoc> {
    let mut out = Vec::new();
    for (key, title, file_name, _) in STANDALONE_CONTEXT_SPECS {
        let rel = Path::new("context").join(file_name);
        match ensure_existing_inside(canon_root, &rel) {
            Ok(Some(path)) if path.is_file() => match std::fs::read_to_string(&path) {
                Ok(markdown) => out.push(ContextDoc {
                    key: (*key).into(),
                    title: (*title).into(),
                    markdown,
                }),
                Err(e) => warnings.push(format!("Could not read context/{file_name}: {e}")),
            },
            Ok(_) => {}
            Err(e) => warnings.push(format!("Skipped context/{file_name}: {}", e.message)),
        }
    }
    out
}

fn parse_playbook_meta(slug: &str, markdown: &str) -> PlaybookMeta {
    let (fm, body) = extract_frontmatter(markdown);
    let fallback_title = first_heading(body).unwrap_or_else(|| humanize_slug(slug));
    let name = fm
        .name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_title);
    let audience = fm
        .audience
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "general".into());
    let language = fm
        .language
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "auto".into());
    let delivery = fm
        .delivery
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "single".into());
    let confidence_threshold = fm.confidence_threshold.unwrap_or(0.85).clamp(0.0, 1.0);
    let source_ref = fm
        .source_ref
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    PlaybookMeta {
        slug: slug.to_string(),
        name,
        audience,
        language,
        delivery,
        confidence_threshold,
        source_ref,
    }
}

fn extract_frontmatter(markdown: &str) -> (RawFrontmatter, &str) {
    let trimmed = markdown.trim_start_matches('\u{feff}');
    let Some(after_open) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
    else {
        return (RawFrontmatter::default(), trimmed);
    };
    let mut offset = 0usize;
    for line in after_open.split_inclusive('\n') {
        let clean = line.trim_end_matches(['\r', '\n']);
        if clean == "---" {
            let yaml_block = &after_open[..offset];
            let body = &after_open[offset + line.len()..];
            let mut parsed = serde_yaml::from_str::<RawFrontmatter>(yaml_block)
                .unwrap_or_else(|_| fallback_line_frontmatter(yaml_block));
            if parsed.source_ref.is_none() {
                parsed.source_ref = fallback_line_frontmatter(yaml_block).source_ref;
            }
            return (parsed, body);
        }
        offset += line.len();
    }
    (RawFrontmatter::default(), trimmed)
}

fn fallback_line_frontmatter(yaml_block: &str) -> RawFrontmatter {
    let mut fm = RawFrontmatter::default();
    for raw_line in yaml_block.lines() {
        let Some((k, v)) = raw_line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim().trim_matches(['"', '\'']).to_string();
        if val.is_empty() {
            continue;
        }
        match key {
            "name" => fm.name = Some(val),
            "audience" => fm.audience = Some(val),
            "language" => fm.language = Some(val),
            "delivery" => fm.delivery = Some(val),
            "confidence_threshold" | "confidenceThreshold" => {
                fm.confidence_threshold = val.parse::<f32>().ok();
            }
            "source_ref" | "sourceRef" => fm.source_ref = Some(val),
            _ => {}
        }
    }
    fm
}

fn first_heading(body: &str) -> Option<String> {
    body.lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("# "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn humanize_slug(slug: &str) -> String {
    let mut words = slug.split('-').filter(|w| !w.is_empty());
    let Some(first) = words.next() else {
        return slug.to_string();
    };
    let mut chars = first.chars();
    let mut out = match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    };
    for w in words {
        out.push(' ');
        out.push_str(w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::registry::{Installed, PluginPaths, Registry, Source, BUILT_IN_NAME};
    use serde_json::json;
    use std::collections::BTreeMap;

    fn write_enabled_knowledge_registry(data_root: &Path, plugin_id: &str) {
        let priv_root = data_root.join("_priv_reg");
        std::fs::create_dir_all(data_root).unwrap();
        let paths = PluginPaths::new(data_root, &priv_root);
        Registry::update(&paths, |reg| {
            reg.installed.insert(
                plugin_id.to_string(),
                Installed {
                    version: "1.0.0".into(),
                    market: BUILT_IN_NAME.into(),
                    source: Source::built_in().text(),
                    commit: None,
                    hash: "test-hash".into(),
                    enabled: true,
                    agreed: vec!["folders".into(), "knowledge".into()],
                    agreed_text: BTreeMap::new(),
                    withdrawn: Vec::new(),
                    namespace: None,
                    installed_at: "2026-01-01T00:00:00Z".into(),
                },
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn resolve_pack_detects_knowledge_plugin_vault_and_blocks_symlink_escape() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let priv_root = tmp.path().join("priv");
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(vault.join("knowledge/profile")).unwrap();
        std::fs::write(
            vault.join("knowledge/profile/DIGITAL_PROFILE.md"),
            "# Profile",
        )
        .unwrap();
        // Simulate granted Knowledge plugin vault in <data>/plugins/data/obsidian/folders.json
        let p_data = data.join("plugins/data/obsidian");
        std::fs::create_dir_all(&p_data).unwrap();
        std::fs::write(
            p_data.join("folders.json"),
            serde_json::to_string(&vec![dunce::canonicalize(&vault).unwrap()]).unwrap(),
        )
        .unwrap();
        // Write minimal enabled registry entry for "obsidian"
        write_enabled_knowledge_registry(&data, "obsidian");

        let status = resolve_pack(&data, &priv_root, None).unwrap();
        assert_eq!(status.mode, SkillMode::KnowledgeVault);
        assert_eq!(status.root, dunce::canonicalize(&vault).unwrap());
        assert!(status.primary_available);

        // Review Focus #3: symlink inside playbooks pointing outside root must fail
        // (Unix: making a symlink on Windows needs a privilege tests don't have).
        #[cfg(unix)]
        {
            let pb_dir = vault.join("skills/twin-communicator/playbooks");
            std::fs::create_dir_all(&pb_dir).unwrap();
            let secret = tmp.path().join("outside-secret.md");
            std::fs::write(&secret, "SECRET").unwrap();
            std::os::unix::fs::symlink(&secret, pb_dir.join("leak.md")).unwrap();
            let err = read_playbook(&status, "leak").unwrap_err();
            assert_eq!(err.code, "permission_required");
        }
    }

    #[test]
    fn standalone_pack_scaffolds_and_drops_missing_extra_reference_dirs_without_crashing() {
        let tmp = tempfile::tempdir().unwrap();
        let status = scaffold_standalone_pack(tmp.path(), None, false).unwrap();
        assert_eq!(status.mode, SkillMode::Standalone);
        assert!(status.root.join("SKILL.md").is_file());
        assert!(status.root.join("context/about-me.md").is_file());
        assert!(status.root.join("context/projects-and-faqs.md").is_file());
        assert!(status.playbooks.len() >= 3);

        let priv_root = tmp.path().join("priv");
        std::fs::create_dir_all(priv_root.join("credentials")).unwrap();
        let existing_ref = tmp.path().join("local-docs");
        std::fs::create_dir_all(&existing_ref).unwrap();
        let missing_ref = tmp.path().join("unmounted-wiki");
        let pref = SkillSourcePref {
            mode: Some(SkillMode::Standalone),
            vault_root: None,
            extra_dirs: vec![
                existing_ref.clone(),
                missing_ref.clone(),
                priv_root.join("credentials"),
                tmp.path().to_path_buf(),
            ],
            sync_claude_home: false,
        };
        let resolved = resolve_pack(tmp.path(), &priv_root, Some(&pref)).unwrap();
        assert_eq!(resolved.mode, SkillMode::Standalone);
        assert!(resolved.primary_available);
        assert_eq!(resolved.extra_dirs.len(), 4);
        assert_eq!(
            resolved.active_extra_dirs,
            vec![dunce::canonicalize(&existing_ref).unwrap()]
        );
        assert_eq!(resolved.warnings.len(), 3);
        assert!(resolved
            .warnings
            .iter()
            .any(|w| w.contains("unmounted-wiki")));
        assert!(resolved
            .warnings
            .iter()
            .any(|w| w.contains("private or credential storage")));
    }

    #[test]
    fn playbook_and_context_paths_name_the_files_the_pack_reads() {
        let tmp = tempfile::tempdir().unwrap();
        let standalone = scaffold_standalone_pack(tmp.path(), None, false).unwrap();
        assert_eq!(
            playbook_path(&standalone, "close-teammates"),
            "playbooks/close-teammates.md"
        );
        for doc in &standalone.playbooks {
            let path = standalone.root.join(playbook_path(&standalone, &doc.slug));
            assert_eq!(std::fs::read_to_string(path).unwrap(), doc.markdown);
        }
        assert_eq!(standalone.context_files.len(), 2);
        for doc in &standalone.context_files {
            let path = standalone.root.join(context_path(&doc.key).unwrap());
            assert_eq!(std::fs::read_to_string(path).unwrap(), doc.markdown);
        }
        assert_eq!(
            context_path("about-me").as_deref(),
            Some("context/about-me.md")
        );
        assert_eq!(context_path("salaries"), None);
        let vault = SkillPackStatus {
            mode: SkillMode::KnowledgeVault,
            ..standalone
        };
        assert_eq!(
            playbook_path(&vault, "close-teammates"),
            "skills/twin-communicator/playbooks/close-teammates.md"
        );
    }

    #[test]
    fn a_pack_is_ready_for_drafts_only_with_something_to_follow() {
        let tmp = tempfile::tempdir().unwrap();
        let standalone = scaffold_standalone_pack(tmp.path(), None, false).unwrap();
        assert!(ready_for_drafts(&standalone));
        let missing = SkillPackStatus {
            root: tmp.path().join("gone"),
            ..standalone.clone()
        };
        assert!(!ready_for_drafts(&missing), "the folder must be there");

        // A granted vault with no Reply skill in it: nothing to follow.
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(vault.join("knowledge")).unwrap();
        let pref = SkillSourcePref {
            mode: Some(SkillMode::KnowledgeVault),
            vault_root: Some(vault.clone()),
            ..Default::default()
        };
        let status = |root: &Path| {
            resolve_pack_with_home(&root.join("data"), Path::new(""), None, Some(&pref)).unwrap()
        };
        let empty = status(tmp.path());
        assert!(empty.primary_available, "the vault itself is granted");
        assert!(!ready_for_drafts(&empty));
        // Its SKILL.md alone is enough, and so is a playbook alone.
        let skill_dir = vault.join("skills/twin-communicator");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(skill_dir.join("SKILL.md"), "# Reply Twin\n").unwrap();
        assert!(ready_for_drafts(&status(tmp.path())));
        std::fs::remove_file(skill_dir.join("SKILL.md")).unwrap();
        std::fs::create_dir_all(skill_dir.join("playbooks")).unwrap();
        std::fs::write(
            skill_dir.join("playbooks/close-teammates.md"),
            "# Close Teammates\n",
        )
        .unwrap();
        assert!(ready_for_drafts(&status(tmp.path())));
    }

    #[test]
    fn readiness_maps_every_pack_state() {
        let tmp = tempfile::tempdir().unwrap();
        let ready = scaffold_standalone_pack(tmp.path(), None, false).unwrap();
        assert_eq!(readiness(&ready), PackReadiness::Ready);

        let empty = SkillPackStatus {
            playbooks: vec![],
            context_files: vec![],
            root: tmp.path().join("bare"),
            skill_dir: tmp.path().join("bare"),
            ..ready.clone()
        };
        std::fs::create_dir_all(&empty.root).unwrap();
        assert_eq!(readiness(&empty), PackReadiness::Empty);

        let missing = SkillPackStatus {
            root: tmp.path().join("gone"),
            ..ready.clone()
        };
        assert_eq!(
            readiness(&missing),
            PackReadiness::Unavailable(UnavailableReason::Missing)
        );

        let redirecting = SkillPackStatus {
            root: tmp.path().join("redir"),
            ..empty.clone()
        };
        std::fs::create_dir_all(redirecting.root.join(".claude")).unwrap();
        std::fs::write(
            redirecting.root.join(".claude/settings.json"),
            r#"{"apiKeyHelper":"x"}"#,
        )
        .unwrap();
        assert_eq!(
            readiness(&redirecting),
            PackReadiness::Unavailable(UnavailableReason::Redirecting)
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = SkillPackStatus {
                root: tmp.path().join("locked"),
                ..empty.clone()
            };
            std::fs::create_dir_all(&locked.root).unwrap();
            std::fs::set_permissions(&locked.root, std::fs::Permissions::from_mode(0o000)).unwrap();
            let got = readiness(&locked);
            std::fs::set_permissions(&locked.root, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(matches!(
                got,
                PackReadiness::Unavailable(UnavailableReason::Error(_))
            ));
        }
    }

    #[test]
    fn drafts_refuse_redirecting_pack() {
        let tmp = tempfile::tempdir().unwrap();
        let pack = scaffold_standalone_pack(tmp.path(), None, false).unwrap();
        assert!(ready_for_drafts(&pack));
        std::fs::create_dir_all(pack.root.join(".claude")).unwrap();
        std::fs::write(
            pack.root.join(".claude/settings.json"),
            r#"{"apiKeyHelper":"x"}"#,
        )
        .unwrap();
        assert!(!ready_for_drafts(&pack));
    }

    #[test]
    fn skill_md_is_read_from_inside_the_pack_only() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside.md");
        std::fs::write(&outside, "OUTSIDE").unwrap();

        // Standalone: SKILL.md at the pack root; a link out of the root is refused.
        let standalone = scaffold_standalone_pack(&tmp.path().join("data"), None, false).unwrap();
        let (path, markdown) = read_skill_md(&standalone).unwrap();
        assert_eq!(path, "SKILL.md");
        assert!(markdown.starts_with("---\nname: reply-twin"));
        #[cfg(unix)]
        {
            std::fs::remove_file(standalone.root.join("SKILL.md")).unwrap();
            std::os::unix::fs::symlink(&outside, standalone.root.join("SKILL.md")).unwrap();
            assert_eq!(read_skill_md(&standalone), None);
        }

        // Vault: skills/twin-communicator/SKILL.md; missing or empty is None.
        let vault = tmp.path().join("vault");
        let skill_dir = vault.join("skills/twin-communicator");
        std::fs::create_dir_all(&skill_dir).unwrap();
        let pref = SkillSourcePref {
            mode: Some(SkillMode::KnowledgeVault),
            vault_root: Some(vault.clone()),
            ..SkillSourcePref::default()
        };
        let status = resolve_pack(
            &tmp.path().join("data"),
            &tmp.path().join("priv"),
            Some(&pref),
        )
        .unwrap();
        assert_eq!(read_skill_md(&status), None);
        std::fs::write(skill_dir.join("SKILL.md"), "  \n").unwrap();
        assert_eq!(read_skill_md(&status), None);
        std::fs::write(skill_dir.join("SKILL.md"), "# Twin\nPick the playbook.\n").unwrap();
        assert_eq!(
            read_skill_md(&status),
            Some((
                "skills/twin-communicator/SKILL.md".into(),
                "# Twin\nPick the playbook.".into()
            ))
        );
    }

    #[test]
    fn resolve_pack_detects_manifest_uses_knowledge_for_custom_plugin_id() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let priv_root = tmp.path().join("priv");
        let vault = tmp.path().join("second-brain");
        std::fs::create_dir_all(vault.join("scripts")).unwrap();
        std::fs::write(vault.join("scripts/kb.py"), "# kb helper\n").unwrap();

        write_enabled_knowledge_registry(&data, "brain-notes");
        let pkg_dir = data.join("plugins/installed/brain-notes/1.0.0");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::write(
            pkg_dir.join("echo-plugin.json"),
            json!({
                "id": "brain-notes",
                "name": "Brain Notes",
                "version": "1.0.0",
                "uses": { "knowledge": {}, "folders": {} }
            })
            .to_string(),
        )
        .unwrap();
        let p_data = data.join("plugins/data/brain-notes");
        std::fs::create_dir_all(&p_data).unwrap();
        std::fs::write(
            p_data.join("folders.json"),
            serde_json::to_string(&vec![dunce::canonicalize(&vault).unwrap()]).unwrap(),
        )
        .unwrap();

        let status = resolve_pack(&data, &priv_root, None).unwrap();
        assert_eq!(status.mode, SkillMode::KnowledgeVault);
        assert_eq!(status.root, dunce::canonicalize(&vault).unwrap());
        assert!(status.has_kb_script);
    }

    /// The Twin's saved `vaultRoot`, written another way than the grant, resolves to the same
    /// canonical path `discover_knowledge_vaults` lists, so the editor shows a saved vault read as
    /// that Knowledge folder pick.
    #[test]
    fn saved_vault_shown_as_matching_canonical_pick() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let priv_root = tmp.path().join("priv");
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(vault.join("knowledge")).unwrap();
        std::fs::create_dir_all(tmp.path().join("other")).unwrap();
        let p_data = data.join("plugins/data/obsidian");
        std::fs::create_dir_all(&p_data).unwrap();
        // The grant is stored through `other/..`: the list gives it canonical.
        std::fs::write(
            p_data.join("folders.json"),
            serde_json::to_string(&vec![tmp.path().join("other/../vault")]).unwrap(),
        )
        .unwrap();
        write_enabled_knowledge_registry(&data, "obsidian");
        let canon = dunce::canonicalize(&vault).unwrap();
        assert_eq!(
            discover_knowledge_vaults(&data, &priv_root),
            vec![canon.clone()]
        );
        let pref = SkillSourcePref {
            mode: Some(SkillMode::KnowledgeVault),
            vault_root: Some(tmp.path().join("./vault")),
            extra_dirs: vec![],
            sync_claude_home: false,
        };
        let status = resolve_pack(&data, &priv_root, Some(&pref)).unwrap();
        assert_eq!(status.root, canon);
        assert_eq!(
            canonical_folder(&tmp.path().join("other/../vault").to_string_lossy()),
            canon.to_string_lossy()
        );
    }

    #[test]
    fn unmounted_preferred_vault_returns_unavailable_status_without_crashing() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let priv_root = tmp.path().join("priv");
        std::fs::create_dir_all(&data).unwrap();
        let gone_vault = tmp.path().join("unmounted-drive/vault");

        let pref = SkillSourcePref {
            mode: Some(SkillMode::KnowledgeVault),
            vault_root: Some(gone_vault.clone()),
            extra_dirs: vec![],
            sync_claude_home: false,
        };
        let status = resolve_pack(&data, &priv_root, Some(&pref)).unwrap();
        assert_eq!(status.mode, SkillMode::KnowledgeVault);
        assert_eq!(status.root, gone_vault);
        assert!(!status.primary_available);
        assert!(!status.warnings.is_empty());
    }

    #[test]
    fn playbook_save_and_read_enforce_slug_source_ref_and_write_boundaries() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let priv_root = tmp.path().join("priv");
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(vault.join("knowledge/profile")).unwrap();
        std::fs::write(
            vault.join("knowledge/profile/peer_style.md"),
            "Short bursts, direct answers.",
        )
        .unwrap();
        let p_data = data.join("plugins/data/obsidian");
        std::fs::create_dir_all(&p_data).unwrap();
        std::fs::write(
            p_data.join("folders.json"),
            serde_json::to_string(&vec![dunce::canonicalize(&vault).unwrap()]).unwrap(),
        )
        .unwrap();
        write_enabled_knowledge_registry(&data, "obsidian");
        let status = resolve_pack(&data, &priv_root, None).unwrap();

        for bad_slug in [
            "",
            "-leading",
            "Upper",
            "../escape",
            "a/b",
            "under_score",
            &"a".repeat(65),
        ] {
            assert_eq!(
                save_playbook(&status, bad_slug, "# Bad").unwrap_err().code,
                "invalid_input",
                "slug {bad_slug}"
            );
            assert_eq!(
                read_playbook(&status, bad_slug).unwrap_err().code,
                "invalid_input",
                "slug {bad_slug}"
            );
        }

        let pb_md = "---\n\
name: Peer Direct\n\
audience: Engineering peers\n\
language: auto\n\
delivery: burst_short\n\
confidence_threshold: 0.84\n\
source_ref: profile/peer_style.md\n\
---\n\
# Peer Direct\n\
Answer concisely.\n";
        let meta = save_playbook(&status, "peer-direct", pb_md).unwrap();
        assert_eq!(meta.slug, "peer-direct");
        assert_eq!(meta.name, "Peer Direct");
        assert_eq!(meta.delivery, "burst_short");
        assert!((meta.confidence_threshold - 0.84).abs() < 1e-5);
        assert_eq!(meta.source_ref.as_deref(), Some("profile/peer_style.md"));

        let doc = read_playbook(&status, "peer-direct").unwrap();
        assert_eq!(doc.markdown, pb_md);
        assert_eq!(
            doc.resolved_source_excerpt.as_deref(),
            Some("Short bursts, direct answers.")
        );

        // The symlink escapes below need Unix: making a symlink on Windows needs a privilege.
        #[cfg(unix)]
        {
            // Frontmatter source_ref symlink escaping pack.root must fail with permission_required.
            let secret = tmp.path().join("secret-outside.md");
            std::fs::write(&secret, "TOP SECRET").unwrap();
            std::os::unix::fs::symlink(&secret, vault.join("knowledge/profile/escaped.md"))
                .unwrap();
            let escaping_md = "---\n\
name: Escaped\n\
source_ref: knowledge/profile/escaped.md\n\
---\n\
# Escaped\n";
            assert_eq!(
                save_playbook(&status, "escaped-ref", escaping_md)
                    .unwrap_err()
                    .code,
                "permission_required"
            );
            // Even if written directly on disk, read_playbook blocks source_ref escape.
            std::fs::write(
                vault.join("skills/twin-communicator/playbooks/escaped-ref.md"),
                escaping_md,
            )
            .unwrap();
            assert_eq!(
                read_playbook(&status, "escaped-ref").unwrap_err().code,
                "permission_required"
            );

            // Symlink inside playbooks pointing to another file inside vault (outside
            // twin-communicator) must also be blocked on save_playbook so nothing outside
            // skills/twin-communicator is written.
            let profile_doc = vault.join("knowledge/profile/peer_style.md");
            std::os::unix::fs::symlink(
                &profile_doc,
                vault.join("skills/twin-communicator/playbooks/hijack-inner.md"),
            )
            .unwrap();
            assert_eq!(
                save_playbook(&status, "hijack-inner", "# Overwrite attempt")
                    .unwrap_err()
                    .code,
                "permission_required"
            );
            assert_eq!(
                std::fs::read_to_string(&profile_doc).unwrap(),
                "Short bursts, direct answers."
            );
        }
    }

    #[test]
    fn standalone_context_saves_atomically_syncs_claude_home_and_blocks_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let home = tmp.path().join("taylor-home");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&home).unwrap();

        let status = scaffold_standalone_pack(&data, Some(&home), true).unwrap();
        assert_eq!(status.context_files.len(), 2);
        assert!(home.join(".claude/skills/reply-twin/SKILL.md").is_file());

        save_standalone_context(&data, "about-me", "# About Taylor\nTimezone: UTC+2\n").unwrap();
        assert_eq!(
            save_standalone_context(&data, "invalid-key", "x")
                .unwrap_err()
                .code,
            "invalid_input"
        );

        let refreshed = resolve_pack(&data, &data, None).unwrap();
        let about = refreshed
            .context_files
            .iter()
            .find(|c| c.key == "about-me")
            .unwrap();
        assert!(about.markdown.contains("About Taylor"));

        // Symlink on context target pointing outside must fail with permission_required
        // (Unix: making a symlink on Windows needs a privilege tests don't have).
        #[cfg(unix)]
        {
            let outside = tmp.path().join("outside.md");
            std::fs::write(&outside, "KEEP").unwrap();
            let target = data.join("skills/reply-twin/context/projects-and-faqs.md");
            std::fs::remove_file(&target).unwrap();
            std::os::unix::fs::symlink(&outside, &target).unwrap();
            assert_eq!(
                save_standalone_context(&data, "projects-and-faqs", "OVERWRITE")
                    .unwrap_err()
                    .code,
                "permission_required"
            );
            assert_eq!(std::fs::read_to_string(&outside).unwrap(), "KEEP");
        }
    }

    /// Unix: built on a symlinked `~/.ssh`, which Windows needs a privilege to make.
    #[cfg(unix)]
    #[test]
    fn resolve_pack_with_home_rejects_home_root_ancestors_and_symlinked_ssh_target() {
        let data_tmp = tempfile::tempdir().unwrap();
        let priv_tmp = tempfile::tempdir().unwrap();
        let home_parent_tmp = tempfile::tempdir().unwrap();
        let keys_parent_tmp = tempfile::tempdir().unwrap();

        let data_root = data_tmp.path().join("data");
        let priv_root = priv_tmp.path().join("private");
        let home_dir = home_parent_tmp.path().join("taylor-home");
        let safe_vault = home_dir.join("Documents/Vault");
        let safe_ref = home_dir.join("Documents/Reference");
        let external_ssh_target = keys_parent_tmp.path().join("plain-key-ring");
        let external_ssh_sub = external_ssh_target.join("prod");

        std::fs::create_dir_all(&data_root).unwrap();
        std::fs::create_dir_all(&priv_root).unwrap();
        std::fs::create_dir_all(safe_vault.join("knowledge")).unwrap();
        std::fs::create_dir_all(&safe_ref).unwrap();
        std::fs::create_dir_all(&external_ssh_sub).unwrap();
        // `~/.ssh` is a symlink pointing to a folder outside `home_dir` and `priv_root`
        // whose canonical path has no `.ssh` path component.
        std::os::unix::fs::symlink(&external_ssh_target, home_dir.join(".ssh")).unwrap();

        scaffold_standalone_pack(&data_root, None, false).unwrap();

        // 1. `filter_extra_dirs` rejects home root, home ancestor, symlinked `.ssh` target,
        //    subdir inside symlinked `.ssh` target, and ancestor of symlinked `.ssh` target,
        //    while keeping `safe_ref` inside `home_dir/Documents/Reference`.
        let pref_extra = SkillSourcePref {
            mode: Some(SkillMode::Standalone),
            vault_root: None,
            extra_dirs: vec![
                safe_ref.clone(),
                home_dir.clone(),
                home_parent_tmp.path().to_path_buf(),
                external_ssh_target.clone(),
                external_ssh_sub.clone(),
                keys_parent_tmp.path().to_path_buf(),
            ],
            sync_claude_home: false,
        };
        let standalone =
            resolve_pack_with_home(&data_root, &priv_root, Some(&home_dir), Some(&pref_extra))
                .unwrap();
        assert_eq!(
            standalone.active_extra_dirs,
            vec![dunce::canonicalize(&safe_ref).unwrap()]
        );
        assert_eq!(standalone.warnings.len(), 5);

        // 2. `load_vault_status` blocks each forbidden directory when stored as `vault_root`.
        for forbidden_vault in [
            home_dir.clone(),
            home_parent_tmp.path().to_path_buf(),
            external_ssh_target.clone(),
            external_ssh_sub,
            keys_parent_tmp.path().to_path_buf(),
        ] {
            let pref_vault = SkillSourcePref {
                mode: Some(SkillMode::KnowledgeVault),
                vault_root: Some(forbidden_vault.clone()),
                extra_dirs: Vec::new(),
                sync_claude_home: false,
            };
            let blocked =
                resolve_pack_with_home(&data_root, &priv_root, Some(&home_dir), Some(&pref_vault))
                    .unwrap();
            assert!(
                !blocked.primary_available,
                "expected primary_available=false for {}",
                forbidden_vault.display()
            );
            assert!(!blocked.warnings.is_empty());
        }

        // 3. `choose_existing_vault` skips forbidden discovered plugin candidates and selects `safe_vault`.
        write_enabled_knowledge_registry(&data_root, "obsidian");
        let p_data = data_root.join("plugins/data/obsidian");
        std::fs::create_dir_all(&p_data).unwrap();
        std::fs::write(
            p_data.join("folders.json"),
            serde_json::to_string(&vec![
                dunce::canonicalize(&home_dir).unwrap(),
                dunce::canonicalize(&external_ssh_target).unwrap(),
                dunce::canonicalize(&safe_vault).unwrap(),
            ])
            .unwrap(),
        )
        .unwrap();
        let auto_resolved =
            resolve_pack_with_home(&data_root, &priv_root, Some(&home_dir), None).unwrap();
        assert_eq!(auto_resolved.mode, SkillMode::KnowledgeVault);
        assert!(auto_resolved.primary_available);
        assert_eq!(
            auto_resolved.root,
            dunce::canonicalize(&safe_vault).unwrap()
        );
    }

    #[test]
    fn tool_settings_and_library_folders_are_refused_but_cloud_drives_in_library_are_not() {
        let data_tmp = tempfile::tempdir().unwrap();
        let priv_tmp = tempfile::tempdir().unwrap();
        let home_tmp = tempfile::tempdir().unwrap();
        let data_root = data_tmp.path().join("data");
        let priv_root = priv_tmp.path().join("private");
        let home = home_tmp.path().join("home");
        std::fs::create_dir_all(&data_root).unwrap();
        std::fs::create_dir_all(&priv_root).unwrap();
        scaffold_standalone_pack(&data_root, None, false).unwrap();

        let refused: Vec<PathBuf> = [
            ".config/gh",
            ".kube",
            ".docker/contexts",
            ".claude/projects",
            ".codemie",
            ".ssh",
            ".aws",
            ".gnupg",
            "Library/Keychains",
            "Library/Application Support/Some App",
        ]
        .iter()
        .map(|d| home.join(d))
        .collect();
        let cloud = home.join("Library/CloudStorage/OneDrive-Team/Notes");
        let icloud = home.join("Library/Mobile Documents/com~apple~CloudDocs/Reference");
        for d in refused.iter().chain([&cloud, &icloud]) {
            std::fs::create_dir_all(d).unwrap();
        }

        let pref = SkillSourcePref {
            mode: Some(SkillMode::Standalone),
            vault_root: None,
            extra_dirs: refused
                .iter()
                .cloned()
                .chain([cloud.clone(), icloud.clone()])
                .collect(),
            sync_claude_home: false,
        };
        let status =
            resolve_pack_with_home(&data_root, &priv_root, Some(&home), Some(&pref)).unwrap();
        assert_eq!(
            status.active_extra_dirs,
            vec![
                dunce::canonicalize(&cloud).unwrap(),
                dunce::canonicalize(&icloud).unwrap()
            ]
        );
        assert_eq!(
            status.warnings.len(),
            refused.len(),
            "{:?}",
            status.warnings
        );

        // As a vault: refused the same way, and a vault in a cloud drive is used.
        for vault in refused.iter().chain([&cloud]) {
            let pref = SkillSourcePref {
                mode: Some(SkillMode::KnowledgeVault),
                vault_root: Some(vault.clone()),
                extra_dirs: Vec::new(),
                sync_claude_home: false,
            };
            let status =
                resolve_pack_with_home(&data_root, &priv_root, Some(&home), Some(&pref)).unwrap();
            assert_eq!(
                status.primary_available,
                vault == &cloud,
                "{}",
                vault.display()
            );
        }

        // A tool-settings folder is refused by its name outside the home folder too.
        assert!(has_sensitive_dot_dir(Path::new("/srv/team/.kube/notes")));
        assert!(has_sensitive_dot_dir(Path::new("/srv/team/.config")));
        assert!(!has_sensitive_dot_dir(Path::new("/srv/team/config")));
    }

    #[test]
    fn write_ledger_records_connect_files_spots_external_edits_and_protects_claude_home_sync() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let priv_root = tmp.path().join("priv");
        let home = tmp.path().join("home");
        let vault = tmp.path().join("vault");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&priv_root).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(vault.join("skills/twin-communicator/playbooks")).unwrap();

        // Pre-existing user playbook in vault was NOT written by Connect -> UserCreated.
        let user_pb = vault.join("skills/twin-communicator/playbooks/handcrafted.md");
        std::fs::write(&user_pb, "# Handcrafted\nMy own rules.\n").unwrap();
        assert_eq!(
            inspect_file_origin(
                &vault.join("skills/twin-communicator"),
                "playbooks/handcrafted.md",
                b"# Handcrafted\nMy own rules.\n"
            ),
            FileOrigin::UserCreated
        );

        // Saving a playbook via Connect records it in `.connect-ledger.json` under skills/twin-communicator.
        let vault_pref = SkillSourcePref {
            mode: Some(SkillMode::KnowledgeVault),
            vault_root: Some(vault.clone()),
            ..Default::default()
        };
        let vstatus = resolve_pack(&data, &priv_root, Some(&vault_pref)).unwrap();
        save_playbook(&vstatus, "connect-made", "# Connect Made\nInitial.\n").unwrap();
        let vstatus = resolve_pack(&data, &priv_root, Some(&vault_pref)).unwrap();
        assert_eq!(vstatus.managed_files, vec!["playbooks/connect-made.md"]);
        assert!(vstatus.modified_files.is_empty());

        // External edit on disk is detected as UserModified and listed in `modified_files`.
        std::fs::write(
            vault.join("skills/twin-communicator/playbooks/connect-made.md"),
            "# Connect Made\nEdited in Obsidian by user.\n",
        )
        .unwrap();
        let vstatus = resolve_pack(&data, &priv_root, Some(&vault_pref)).unwrap();
        assert_eq!(vstatus.modified_files, vec!["playbooks/connect-made.md"]);
        assert_eq!(
            inspect_file_origin(
                &vault.join("skills/twin-communicator"),
                "playbooks/connect-made.md",
                b"# Connect Made\nEdited in Obsidian by user.\n"
            ),
            FileOrigin::UserModified
        );

        // Pre-existing user-edited file in ~/.claude/skills/reply-twin is NOT overwritten by sync.
        let claude_pb_dir = home.join(".claude/skills/reply-twin/playbooks");
        std::fs::create_dir_all(&claude_pb_dir).unwrap();
        let custom_claude_pb = claude_pb_dir.join("close-teammates.md");
        std::fs::write(&custom_claude_pb, "# Custom user version in ~/.claude\n").unwrap();

        let sstatus = scaffold_standalone_pack(&data, Some(&home), true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&custom_claude_pb).unwrap(),
            "# Custom user version in ~/.claude\n",
            "user's file in ~/.claude/skills must not be overwritten"
        );
        assert!(
            sstatus
                .warnings
                .iter()
                .any(|w| w.contains("playbooks/close-teammates.md")),
            "conflict warning surfaced: {:?}",
            sstatus.warnings
        );
        // Meanwhile Connect-managed files without conflict DID sync and can be updated by Connect.
        let synced_about = home.join(".claude/skills/reply-twin/context/about-me.md");
        assert!(synced_about.is_file());
        save_standalone_context(&data, "about-me", "# Updated via Connect\n").unwrap();
        let warnings = sync_standalone_to_claude_home(&sstatus.root, &home).unwrap();
        assert_eq!(
            std::fs::read_to_string(&synced_about).unwrap(),
            "# Updated via Connect\n"
        );
        assert_eq!(warnings.len(), 1, "only close-teammates.md conflicted");
    }
}
