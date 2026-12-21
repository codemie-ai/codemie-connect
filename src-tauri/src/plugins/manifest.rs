//! `plugin.json`, or Echo's `echo-plugin.json` (DESIGN 7.1, PLUGIN-ENGINE.md §3): the manifest
//! of a plugin, read and checked without running anything. Parsing never judges `uses`, the engine
//! range or `requires`: the permission sheet (`capabilities::sheet`) and `check_compat` do, so a
//! package can still be listed and described when Connect can't install it. The manifest's `echo`
//! (the Echo version it needs) is compared with the Echo plugin API Connect provides
//! (`ECHO_COMPAT`); a range Connect can't read is Echo's own business and ignored.
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

/// The manifest's file name inside a plugin folder.
pub const MANIFEST_FILE: &str = "plugin.json";
/// The name Echo's plugins (and older Connect ones) use, read when a folder has no `plugin.json`.
pub const ECHO_MANIFEST_FILE: &str = "echo-plugin.json";

/// A plugin folder's manifest: its `plugin.json`, or `echo-plugin.json` when it has none.
pub fn manifest_path(dir: &Path) -> PathBuf {
    let own = dir.join(MANIFEST_FILE);
    if own.symlink_metadata().is_ok() {
        own
    } else {
        dir.join(ECHO_MANIFEST_FILE)
    }
}
/// The plugin engine Connect provides (PLUGIN-ENGINE.md §9), as `ctx.host.engine` reports it.
pub const ENGINE: &str = "1.0";
/// The Echo release whose plugin API Connect provides: a plugin made for a newer Echo is listed
/// as needing a newer Connect instead of installing and failing.
pub const ECHO_COMPAT: &str = "0.10.7";
/// The optional features (`requires`, PLUGIN-ENGINE.md §6) Connect has.
const FEATURES: [&str; 6] = [
    "work",
    "deliver",
    "deliver_provider",
    "echo",
    "reply_context",
    "tasks_provider",
];
/// The roles a plugin can fill for Connect (`provides`): each needs its feature in `requires`
/// and, when it has one, its key in `uses`.
const ROLES: [(&str, &str, Option<&str>); 2] = [
    ("reply-context", "reply_context", Some("replyContext")),
    ("tasks", "tasks_provider", None),
];
const SETTING_KINDS: [&str; 4] = ["string", "bool", "folder", "secret"];
/// The kinds of widget Echo draws (and Connect's Today draws) for a plugin.
pub const WIDGET_KINDS: [&str; 8] = [
    "stat", "stats", "chart", "list", "status", "card", "table", "page",
];

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ManifestError {
    #[error("no {MANIFEST_FILE} could be read: {0}")]
    Unreadable(String),
    #[error("{MANIFEST_FILE} isn't valid: {0}")]
    Invalid(String),
    #[error("its id \"{0}\" isn't a plain name (a-z, 0-9, -)")]
    BadId(String),
    #[error("{0} isn't a file inside the plugin")]
    MissingFile(String),
    #[error("widget \"{id}\" has a kind Connect doesn't draw ({kind}; {})", WIDGET_KINDS.join(", "))]
    BadWidgetKind { id: String, kind: String },
    #[error("it needs plugin engine {needs}, and Connect provides engine {ENGINE}")]
    Incompatible { needs: String },
    #[error("it needs {}, which Connect doesn't have", .0.join(" and "))]
    Lacking(Vec<String>),
    #[error("needs a newer Connect: it is made for Echo {needs}, and Connect gives plugins what Echo {ECHO_COMPAT} does")]
    NeedsNewerConnect { needs: String },
    #[error("needs {0}, which Connect doesn't know")]
    UnknownKey(String),
    #[error("\"{key}\" is asked for in a way Connect can't read: {why}")]
    BadValue { key: String, why: String },
}

#[derive(Debug, Clone, Deserialize)]
pub struct SettingDef {
    pub key: String,
    pub label: String,
    /// `string`, `bool`, `folder` or `secret`.
    #[serde(rename = "type", default = "string_kind")]
    pub kind: String,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub help: Option<String>,
}

fn string_kind() -> String {
    "string".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetParamDef {
    pub key: String,
    #[serde(default)]
    pub label: String,
    /// `choice`, `bool`, `thread` or `client`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WidgetDef {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub about: String,
    pub kind: String,
    #[serde(default)]
    pub sizes: Vec<String>,
    #[serde(default)]
    pub heights: Vec<u8>,
    #[serde(default)]
    pub refresh: Option<u64>,
    #[serde(default)]
    pub params: Vec<WidgetParamDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardItemDef {
    pub widget: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u8>,
    #[serde(default)]
    pub row: bool,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardDef {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(rename = "for", default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<String>,
    pub items: Vec<DashboardItemDef>,
}

/// Its part for Claude in Echo. Connect keeps the line and ignores the rest (agent is unsupported).
#[derive(Debug, Clone, Deserialize)]
pub struct AgentDef {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub prefix: Option<String>,
}

/// Connect's own part of a manifest, which Echo doesn't read: the Connect it needs and the Connect
/// features it turns on (`plugins::features`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConnectBlock {
    #[serde(default)]
    pub min: Option<String>,
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: Version,
    /// The plugin engine it needs (`>=1.0` when it doesn't say).
    pub engine: VersionReq,
    /// The Echo it is made for, when it says so in a way Connect can read.
    pub echo: Option<VersionReq>,
    /// The optional features it can't work without.
    pub requires: Vec<String>,
    /// The roles it fills for Connect (`reply-context`, `tasks`): each is checked against `ROLES`
    /// by `check_compat`, and `tasks` gates `tasks.provide`.
    pub provides: Vec<String>,
    pub summary: String,
    pub uses: Map<String, Value>,
    pub settings: Vec<SettingDef>,
    pub main: Option<String>,
    pub client: Option<String>,
    pub widgets: Vec<WidgetDef>,
    pub dashboards: Vec<DashboardDef>,
    pub skills: Vec<String>,
    pub agent: Option<AgentDef>,
    pub icon: Option<String>,
    pub connect: Option<ConnectBlock>,
}

/// The file as written; every field Echo defines, checked afterwards.
#[derive(Deserialize)]
struct Raw {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    echo: Option<Value>,
    #[serde(default)]
    requires: Vec<String>,
    #[serde(default)]
    provides: Vec<String>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    uses: Map<String, Value>,
    #[serde(default)]
    settings: Vec<SettingDef>,
    #[serde(default)]
    main: Option<String>,
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    widgets: Vec<WidgetDef>,
    #[serde(default)]
    dashboards: Vec<DashboardDef>,
    #[serde(default)]
    skills: Vec<String>,
    #[serde(default)]
    agent: Option<AgentDef>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    connect: Option<ConnectBlock>,
}

/// A range as manifests write it: `>=1.1`, or a bare `1.1` meaning the same; anything else is a
/// semver range.
fn parse_min_req(field: &str, text: &str) -> Result<VersionReq, ManifestError> {
    let t = text.trim();
    let mut bare = t.strip_prefix(">=").unwrap_or(t).trim().to_string();
    // A bare "0.9" or "1" is a minimum too, not semver's caret range.
    if !bare.is_empty()
        && bare.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && bare.matches('.').count() < 2
    {
        for _ in bare.matches('.').count()..2 {
            bare.push_str(".0");
        }
    }
    if let Ok(v) = Version::parse(&bare) {
        return Ok(VersionReq {
            comparators: vec![semver::Comparator {
                op: semver::Op::GreaterEq,
                major: v.major,
                minor: Some(v.minor),
                patch: Some(v.patch),
                pre: v.pre,
            }],
        });
    }
    VersionReq::parse(t).map_err(|e| ManifestError::Invalid(format!("{field} \"{text}\": {e}")))
}

/// What a manifest path must be.
#[derive(Clone, Copy, PartialEq)]
enum Entry {
    File,
    Folder,
}

/// A path the manifest names (`main`, `client`, `icon`, a skill): relative, inside the plugin
/// folder (no `..`, no symlink out) and an existing file or folder as asked.
fn inside_plugin(dir: &Path, rel: &str, want: Entry) -> Result<(), ManifestError> {
    let missing = || ManifestError::MissingFile(rel.to_string());
    let p = Path::new(rel.trim_start_matches("./").trim_end_matches('/'));
    if rel.is_empty()
        || p.as_os_str().is_empty()
        || p.is_absolute()
        || p.components().any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(missing());
    }
    let root = std::fs::canonicalize(dir).map_err(|_| missing())?;
    let found = std::fs::canonicalize(dir.join(p)).map_err(|_| missing())?;
    let right_kind = match want {
        Entry::File => found.is_file(),
        Entry::Folder => found.is_dir(),
    };
    if found.starts_with(&root) && right_kind {
        Ok(())
    } else {
        Err(missing())
    }
}

/// The most skills a plugin may ship (Echo's `MAX_SKILLS`).
const MAX_SKILLS: usize = 10;

/// Read and check `<dir>/plugin.json` (or `echo-plugin.json`, `manifest_path`).
pub fn parse_manifest(dir: &Path) -> Result<Manifest, ManifestError> {
    let text = std::fs::read_to_string(manifest_path(dir))
        .map_err(|e| ManifestError::Unreadable(e.to_string()))?;
    let mut raw: Raw =
        serde_json::from_str(&text).map_err(|e| ManifestError::Invalid(e.to_string()))?;
    if !super::valid_id(&raw.id) {
        return Err(ManifestError::BadId(raw.id));
    }
    if raw.name.trim().is_empty() || raw.name.chars().count() > 60 {
        return Err(ManifestError::Invalid(
            "its name must be 1-60 characters".into(),
        ));
    }
    let version = Version::parse(&raw.version).map_err(|_| {
        ManifestError::Invalid(format!("its version \"{}\" isn't like 1.2.3", raw.version))
    })?;
    let engine = parse_min_req("engine", raw.engine.as_deref().unwrap_or("1.0"))?;
    if raw.requires.len() > 16 || raw.requires.iter().any(|f| !is_feature(f)) {
        return Err(ManifestError::Invalid(
            "\"requires\" lists at most 16 feature names (a-z, _)".into(),
        ));
    }
    if raw.provides.len() > 8
        || raw.provides.iter().any(|r| {
            !(1..=40).contains(&r.len()) || !r.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        })
    {
        return Err(ManifestError::Invalid(
            "\"provides\" lists at most 8 role names (a-z, -)".into(),
        ));
    }
    let has_dashboards = !raw.dashboards.is_empty();
    for w in &mut raw.widgets {
        if !WIDGET_KINDS.contains(&w.kind.as_str()) {
            return Err(ManifestError::BadWidgetKind {
                id: w.id.clone(),
                kind: w.kind.clone(),
            });
        }
        for p in &mut w.params {
            if p.label.trim().is_empty() {
                p.label = p.key.clone();
            }
        }
        if has_dashboards {
            validate_widget_params(w)?;
        }
    }
    validate_dashboards(&raw.dashboards, &raw.widgets)?;
    for s in &raw.settings {
        if !SETTING_KINDS.contains(&s.kind.as_str()) {
            return Err(ManifestError::Invalid(format!(
                "setting \"{}\" has a type Connect doesn't know ({})",
                s.key,
                SETTING_KINDS.join(", ")
            )));
        }
    }
    if raw.skills.len() > MAX_SKILLS {
        return Err(ManifestError::Invalid(format!(
            "it ships more than {MAX_SKILLS} skills"
        )));
    }
    for f in raw.main.iter().chain(&raw.client).chain(&raw.icon) {
        inside_plugin(dir, f, Entry::File)?;
    }
    for f in &raw.skills {
        inside_plugin(dir, f, Entry::Folder)?;
    }
    Ok(Manifest {
        id: raw.id,
        name: raw.name,
        version,
        engine,
        echo: raw
            .echo
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|t| parse_min_req("echo", t).ok()),
        requires: raw.requires,
        provides: raw.provides,
        summary: raw.summary,
        uses: raw.uses,
        settings: raw.settings,
        main: raw.main,
        client: raw.client,
        widgets: raw.widgets,
        dashboards: raw.dashboards,
        skills: raw.skills,
        agent: raw.agent,
        icon: raw.icon,
        connect: raw.connect,
    })
}

fn is_plain_slug(s: &str, max: usize, allow_underscore: bool) -> bool {
    (1..=max).contains(&s.len())
        && s.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || b == b'-'
                || (allow_underscore && b == b'_')
        })
}

fn is_param_key(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Checks whether `val` is a valid value for declared parameter `def`.
pub fn param_value_ok(def: &WidgetParamDef, val: &Value) -> bool {
    match def.kind.as_str() {
        "choice" => val
            .as_str()
            .is_some_and(|s| def.options.iter().any(|o| o == s)),
        "bool" => val.is_boolean(),
        "thread" | "client" => val
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 80 && !s.chars().any(char::is_control)),
        _ => false,
    }
}

fn validate_widget_params(w: &WidgetDef) -> Result<(), ManifestError> {
    if w.params.len() > 6 {
        return Err(ManifestError::Invalid(format!(
            "widget \"{}\" declares more than 6 params",
            w.id
        )));
    }
    let mut keys = HashSet::new();
    let mut thread_count = 0usize;
    let mut client_count = 0usize;
    for p in &w.params {
        if !is_param_key(&p.key) {
            return Err(ManifestError::Invalid(format!(
                "widget \"{}\" param key \"{}\" isn't valid",
                w.id, p.key
            )));
        }
        if !keys.insert(p.key.as_str()) {
            return Err(ManifestError::Invalid(format!(
                "widget \"{}\" repeats param \"{}\"",
                w.id, p.key
            )));
        }
        let label_len = p.label.chars().count();
        if p.label.trim().is_empty() || label_len > 40 {
            return Err(ManifestError::Invalid(format!(
                "widget \"{}\" param \"{}\" label must be 1-40 characters",
                w.id, p.key
            )));
        }
        match p.kind.as_str() {
            "choice" => {
                if !(1..=12).contains(&p.options.len())
                    || p.options
                        .iter()
                        .any(|o| o.trim().is_empty() || o.chars().count() > 40)
                {
                    return Err(ManifestError::Invalid(format!(
                        "widget \"{}\" choice param \"{}\" needs 1-12 options (1-40 chars)",
                        w.id, p.key
                    )));
                }
                if let Some(def) = &p.default {
                    if !param_value_ok(p, def) {
                        return Err(ManifestError::Invalid(format!(
                            "widget \"{}\" param \"{}\" default isn't one of its options",
                            w.id, p.key
                        )));
                    }
                }
            }
            "bool" => {
                if !p.options.is_empty() {
                    return Err(ManifestError::Invalid(format!(
                        "widget \"{}\" bool param \"{}\" takes no options",
                        w.id, p.key
                    )));
                }
                if let Some(def) = &p.default {
                    if !def.is_boolean() {
                        return Err(ManifestError::Invalid(format!(
                            "widget \"{}\" bool param \"{}\" default must be true or false",
                            w.id, p.key
                        )));
                    }
                }
            }
            "thread" => {
                thread_count += 1;
                if thread_count > 1 || !p.options.is_empty() || p.default.is_some() {
                    return Err(ManifestError::Invalid(format!(
                        "widget \"{}\" has an invalid thread param",
                        w.id
                    )));
                }
            }
            "client" => {
                client_count += 1;
                if client_count > 1 || !p.options.is_empty() || p.default.is_some() {
                    return Err(ManifestError::Invalid(format!(
                        "widget \"{}\" has an invalid client param",
                        w.id
                    )));
                }
            }
            other => {
                return Err(ManifestError::Invalid(format!(
                    "widget \"{}\" param \"{}\" has unknown type \"{other}\"",
                    w.id, p.key
                )));
            }
        }
    }
    Ok(())
}

fn validate_dashboards(
    dashboards: &[DashboardDef],
    widgets: &[WidgetDef],
) -> Result<(), ManifestError> {
    if dashboards.len() > 6 {
        return Err(ManifestError::Invalid(
            "it declares more than 6 dashboards".into(),
        ));
    }
    let mut ids = HashSet::new();
    for d in dashboards {
        if !is_plain_slug(&d.id, 40, false) {
            return Err(ManifestError::Invalid(format!(
                "dashboard id \"{}\" isn't valid",
                d.id
            )));
        }
        if !ids.insert(d.id.as_str()) {
            return Err(ManifestError::Invalid(format!(
                "dashboard \"{}\" is declared twice",
                d.id
            )));
        }
        if !matches!(d.kind.as_str(), "client" | "thread") {
            return Err(ManifestError::Invalid(format!(
                "dashboard \"{}\" kind must be client or thread",
                d.id
            )));
        }
        if d.name.trim().is_empty() || d.name.chars().count() > 40 {
            return Err(ManifestError::Invalid(format!(
                "dashboard \"{}\" name must be 1-40 characters",
                d.id
            )));
        }
        if d.about.chars().count() > 160 {
            return Err(ManifestError::Invalid(format!(
                "dashboard \"{}\" about is over 160 characters",
                d.id
            )));
        }
        if d.kind == "client" && !d.stages.is_empty() {
            return Err(ManifestError::Invalid(format!(
                "client dashboard \"{}\" cannot set \"for\"",
                d.id
            )));
        }
        if d.stages
            .iter()
            .any(|s| !matches!(s.as_str(), "pursuit" | "delivery" | "closed"))
        {
            return Err(ManifestError::Invalid(format!(
                "dashboard \"{}\" lists an unknown stage in \"for\"",
                d.id
            )));
        }
        if !(1..=24).contains(&d.items.len()) {
            return Err(ManifestError::Invalid(format!(
                "dashboard \"{}\" must list 1-24 items",
                d.id
            )));
        }
        let mut seen_items = HashSet::new();
        for item in &d.items {
            if !seen_items.insert(item.widget.as_str()) {
                return Err(ManifestError::Invalid(format!(
                    "dashboard \"{}\" lists widget \"{}\" twice",
                    d.id, item.widget
                )));
            }
            if let Some(sz) = &item.size {
                if !matches!(sz.as_str(), "S" | "M" | "L") {
                    return Err(ManifestError::Invalid(format!(
                        "dashboard \"{}\" item \"{}\" has invalid size \"{sz}\"",
                        d.id, item.widget
                    )));
                }
            }
            if let Some(h) = item.height {
                if !matches!(h, 1 | 2) {
                    return Err(ManifestError::Invalid(format!(
                        "dashboard \"{}\" item \"{}\" has invalid height {h}",
                        d.id, item.widget
                    )));
                }
            }
            if item.params.contains_key("thread") || item.params.contains_key("client") {
                return Err(ManifestError::Invalid(format!(
                    "dashboard \"{}\" item \"{}\" cannot set thread or client in params",
                    d.id, item.widget
                )));
            }
            if let Some(rest) = item.widget.strip_prefix("plugin:") {
                let Some((other_plugin, other_widget)) = rest.split_once(':') else {
                    return Err(ManifestError::Invalid(format!(
                        "dashboard \"{}\" item \"{}\" isn't plugin:<id>:<widget>",
                        d.id, item.widget
                    )));
                };
                if !super::valid_id(other_plugin) || !is_plain_slug(other_widget, 64, true) {
                    return Err(ManifestError::Invalid(format!(
                        "dashboard \"{}\" item \"{}\" has an invalid plugin widget reference",
                        d.id, item.widget
                    )));
                }
            } else {
                let Some(w) = widgets.iter().find(|w| w.id == item.widget) else {
                    return Err(ManifestError::Invalid(format!(
                        "dashboard \"{}\" names unknown widget \"{}\"",
                        d.id, item.widget
                    )));
                };
                if let Some(sz) = &item.size {
                    if (w.kind == "table" && sz == "S")
                        || (!w.sizes.is_empty() && !w.sizes.contains(sz))
                    {
                        return Err(ManifestError::Invalid(format!(
                            "dashboard \"{}\" item \"{}\" doesn't take size \"{sz}\"",
                            d.id, item.widget
                        )));
                    }
                }
                if item.height == Some(2) && !w.heights.contains(&2) {
                    return Err(ManifestError::Invalid(format!(
                        "dashboard \"{}\" item \"{}\" doesn't take height 2",
                        d.id, item.widget
                    )));
                }
                for (pk, pv) in &item.params {
                    let Some(pdef) = w.params.iter().find(|p| &p.key == pk) else {
                        return Err(ManifestError::Invalid(format!(
                            "dashboard \"{}\" item \"{}\" sets unknown param \"{pk}\"",
                            d.id, item.widget
                        )));
                    };
                    if !param_value_ok(pdef, pv) {
                        return Err(ManifestError::Invalid(format!(
                            "dashboard \"{}\" item \"{}\" sets invalid value for \"{pk}\"",
                            d.id, item.widget
                        )));
                    }
                }
            }
        }
    }
    Ok(())
}

fn is_feature(f: &str) -> bool {
    (1..=40).contains(&f.len()) && f.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

/// Refuses a plugin whose engine range excludes Connect's engine (`ENGINE`), whose `echo` range
/// excludes the Echo API Connect provides (`ECHO_COMPAT`), or that requires a feature Connect
/// lacks (PLUGIN-ENGINE.md §3, §6).
pub fn check_compat(m: &Manifest) -> Result<(), ManifestError> {
    let have = Version::parse(&format!("{ENGINE}.0")).expect("ENGINE is a version");
    if !m.engine.matches(&have) {
        return Err(ManifestError::Incompatible {
            needs: m.engine.to_string(),
        });
    }
    let echo = Version::parse(ECHO_COMPAT).expect("ECHO_COMPAT is a version");
    if let Some(needs) = m.echo.as_ref().filter(|r| !r.matches(&echo)) {
        return Err(ManifestError::NeedsNewerConnect {
            needs: needs.to_string(),
        });
    }
    // Anything else (`threads`, `slots`, `scripts`, `sessions`, `channel`, or a name from a
    // newer spec) is a feature Connect lacks.
    let missing: Vec<String> = m
        .requires
        .iter()
        .filter(|f| !FEATURES.contains(&f.as_str()))
        .cloned()
        .collect();
    if !missing.is_empty() {
        return Err(ManifestError::Lacking(missing));
    }
    for (role, feature, key) in ROLES {
        if !m.provides.iter().any(|r| r == role) {
            continue;
        }
        let has_feature = m.requires.iter().any(|f| f == feature);
        if has_feature && key.is_none_or(|k| m.uses.contains_key(k)) {
            continue;
        }
        let uses = key
            .map(|k| format!(" and uses \"{k}\""))
            .unwrap_or_default();
        return Err(ManifestError::Invalid(format!(
            "providing \"{role}\" needs requires \"{feature}\"{uses}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(dir: &Path, manifest: Value) {
        std::fs::write(dir.join(MANIFEST_FILE), manifest.to_string()).unwrap();
    }

    fn base() -> Value {
        json!({
            "id": "hello", "name": "Hello", "version": "1.2.3", "echo": ">=0.9.9",
            "summary": "Says hello", "main": "main.js", "client": "client.js", "icon": "icon.svg",
            "uses": {"network": {"hosts": ["api.example.com"]}},
            "settings": [{"key": "who", "label": "Who", "type": "string"}],
            "widgets": [{"id": "w", "label": "W", "kind": "stat"}],
            "skills": ["skills/a"], "agent": {"summary": "x", "prefix": "hi"}
        })
    }

    fn package(manifest: Value) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for f in ["main.js", "client.js", "icon.svg"] {
            std::fs::write(d.path().join(f), "").unwrap();
        }
        std::fs::create_dir_all(d.path().join("skills/a")).unwrap();
        write(d.path(), manifest);
        d
    }

    #[test]
    fn parse_valid_and_reject_bad_id_missing_entry_bad_widget_kind() {
        let d = package(base());
        let m = parse_manifest(d.path()).unwrap();
        assert_eq!(
            (m.id.as_str(), m.version.to_string()),
            ("hello", "1.2.3".into())
        );
        assert_eq!(m.main.as_deref(), Some("main.js"));
        assert_eq!(m.widgets[0].kind, "stat");
        assert_eq!(m.settings[0].kind, "string");
        assert_eq!(m.agent.unwrap().prefix.as_deref(), Some("hi"));
        assert!(m.uses.contains_key("network"));

        for id in ["Hello", "a", "1x", "-x", "a.b", "x/y"] {
            let mut j = base();
            j["id"] = json!(id);
            let d = package(j);
            assert_eq!(
                parse_manifest(d.path()).unwrap_err(),
                ManifestError::BadId(id.into())
            );
        }
        // Entry files must exist and stay inside the folder.
        for (field, path) in [
            ("main", "gone.js"),
            ("client", "../outside.js"),
            ("main", "/etc/hosts"),
            ("icon", "sub/../../x.svg"),
        ] {
            let mut j = base();
            j[field] = json!(path);
            let d = package(j);
            assert_eq!(
                parse_manifest(d.path()).unwrap_err(),
                ManifestError::MissingFile(path.into()),
                "{field} {path}"
            );
        }
        let mut j = base();
        j["widgets"] = json!([{"id": "w", "label": "W", "kind": "gauge"}]);
        let d = package(j);
        let e = parse_manifest(d.path()).unwrap_err();
        assert!(matches!(e, ManifestError::BadWidgetKind { ref kind, .. } if kind == "gauge"));
        assert!(e.to_string().contains("stat, stats, chart"));
        for kind in WIDGET_KINDS {
            let mut j = base();
            j["widgets"] = json!([{"id": "w", "label": "W", "kind": kind}]);
            assert!(parse_manifest(package(j).path()).is_ok(), "{kind}");
        }
        // Echo's file name is read when there is no plugin.json; plugin.json wins over it.
        let both = tempfile::tempdir().unwrap();
        let named = |id: &str| json!({"id": id, "name": "Hello", "version": "1.0.0"}).to_string();
        std::fs::write(both.path().join(ECHO_MANIFEST_FILE), named("from-echo")).unwrap();
        assert_eq!(parse_manifest(both.path()).unwrap().id, "from-echo");
        std::fs::write(both.path().join(MANIFEST_FILE), named("own")).unwrap();
        assert_eq!(parse_manifest(both.path()).unwrap().id, "own");

        // No manifest, not JSON, a bad version.
        let empty = tempfile::tempdir().unwrap();
        assert!(matches!(
            parse_manifest(empty.path()),
            Err(ManifestError::Unreadable(_))
        ));
        std::fs::write(empty.path().join(MANIFEST_FILE), "{").unwrap();
        assert!(matches!(
            parse_manifest(empty.path()),
            Err(ManifestError::Invalid(_))
        ));
        let mut j = base();
        j["version"] = json!("one");
        assert!(matches!(
            parse_manifest(package(j).path()),
            Err(ManifestError::Invalid(_))
        ));
    }

    #[test]
    fn entries_skills_settings_and_versions_are_checked() {
        // `./main.js` is fine; a folder is not a file; skills are folders inside the plugin.
        let mut j = base();
        j["main"] = json!("./main.js");
        assert!(parse_manifest(package(j).path()).is_ok());
        let mut j = base();
        j["main"] = json!("skills");
        let d = package(j);
        assert_eq!(
            parse_manifest(d.path()).unwrap_err(),
            ManifestError::MissingFile("skills".into())
        );
        let mut j = base();
        j["skills"] = json!(["skills/a"]);
        let d = package(j);
        assert!(parse_manifest(d.path()).is_ok());
        std::fs::remove_dir(d.path().join("skills/a")).unwrap();
        assert_eq!(
            parse_manifest(d.path()).unwrap_err(),
            ManifestError::MissingFile("skills/a".into())
        );
        for bad in ["../x", "/etc", "skills/../../x", "main.js"] {
            let mut j = base();
            j["skills"] = json!([bad]);
            let d = package(j);
            assert_eq!(
                parse_manifest(d.path()).unwrap_err(),
                ManifestError::MissingFile(bad.into()),
                "{bad}"
            );
        }
        let mut j = base();
        j["skills"] = json!((0..11).map(|i| format!("s{i}")).collect::<Vec<_>>());
        assert!(matches!(
            parse_manifest(package(j).path()),
            Err(ManifestError::Invalid(_))
        ));
        // A skill folder that is a symlink out of the plugin.
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            let mut j = base();
            j["skills"] = json!(["skills/a"]);
            let d = package(j);
            std::fs::remove_dir(d.path().join("skills/a")).unwrap();
            std::os::unix::fs::symlink(outside.path(), d.path().join("skills/a")).unwrap();
            assert_eq!(
                parse_manifest(d.path()).unwrap_err(),
                ManifestError::MissingFile("skills/a".into())
            );
        }
        // Setting types.
        for kind in ["string", "bool", "folder", "secret"] {
            let mut j = base();
            j["settings"] = json!([{"key": "k", "label": "K", "type": kind}]);
            assert!(parse_manifest(package(j).path()).is_ok(), "{kind}");
        }
        let mut j = base();
        j["settings"] = json!([{"key": "k", "label": "K", "type": "color"}]);
        assert!(matches!(
            parse_manifest(package(j).path()),
            Err(ManifestError::Invalid(_))
        ));
        // A bare version is a minimum, whatever its length.
        for (text, shown) in [
            ("0.9", ">=0.9.0"),
            ("1", ">=1.0.0"),
            ("0.9.9", ">=0.9.9"),
            (">=0.9", ">=0.9.0"),
        ] {
            assert_eq!(
                parse_min_req("engine", text).unwrap().to_string(),
                shown,
                "{text}"
            );
        }
        assert!(parse_min_req("engine", "0.10")
            .unwrap()
            .matches(&Version::parse("0.11.0").unwrap()));
    }

    #[test]
    fn a_symlink_out_of_the_folder_is_not_an_entry_file() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("evil.js"), "").unwrap();
        let d = package(base());
        std::fs::remove_file(d.path().join("main.js")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path().join("evil.js"), d.path().join("main.js"))
            .unwrap();
        #[cfg(unix)]
        assert_eq!(
            parse_manifest(d.path()).unwrap_err(),
            ManifestError::MissingFile("main.js".into())
        );
    }

    #[test]
    fn engine_range_requires_and_echo_range_are_checked() {
        let with = |field: &str, v: Value| {
            let mut j = base();
            j[field] = v;
            let d = package(j);
            parse_manifest(d.path()).and_then(|m| check_compat(&m))
        };
        for ok in [">=1.0", "1.0", "1", "^1", ">=0.9, <2", "1.0.0"] {
            assert!(with("engine", json!(ok)).is_ok(), "{ok}");
        }
        for (bad, shown) in [(">=1.1", ">=1.1.0"), ("2", ">=2.0.0"), ("<1.0.0", "<1.0.0")] {
            let e = with("engine", json!(bad)).unwrap_err();
            assert_eq!(
                e,
                ManifestError::Incompatible {
                    needs: shown.into()
                },
                "{bad}"
            );
            assert_eq!(
                e.to_string(),
                format!("it needs plugin engine {shown}, and Connect provides engine 1.0")
            );
        }
        // No engine: 1.0 will do.
        let mut j = base();
        j.as_object_mut().unwrap().remove("engine");
        assert!(check_compat(&parse_manifest(package(j).path()).unwrap()).is_ok());
        // `echo`: a range Connect's Echo API (ECHO_COMPAT) meets passes, one above it needs a newer
        // Connect, and one that isn't a version is Echo's own business (ignored).
        for echo in [">=0.9.13", ">=0.10.1", ">=0.10.7", "0.10", "not a version"] {
            assert!(with("echo", json!(echo)).is_ok(), "{echo}");
        }
        for (echo, shown) in [
            (">=0.10.8", ">=0.10.8"),
            (">=0.11.0", ">=0.11.0"),
            ("99.0.0", ">=99.0.0"),
        ] {
            let e = with("echo", json!(echo)).unwrap_err();
            assert_eq!(
                e,
                ManifestError::NeedsNewerConnect {
                    needs: shown.into()
                }
            );
            assert_eq!(
                e.to_string(),
                format!(
                    "needs a newer Connect: it is made for Echo {shown}, and Connect gives plugins what Echo {ECHO_COMPAT} does"
                )
            );
        }
        assert!(matches!(
            with("engine", json!("soon")),
            Err(ManifestError::Invalid(_))
        ));
        // Features Connect has pass; any other is named.
        assert!(with("requires", json!(["work", "deliver", "echo"])).is_ok());
        let e = with("requires", json!(["work", "threads", "slots"])).unwrap_err();
        assert_eq!(
            e.to_string(),
            "it needs threads and slots, which Connect doesn't have"
        );
        assert!(matches!(
            with("requires", json!(["Threads!"])),
            Err(ManifestError::Invalid(_))
        ));
    }

    #[test]
    fn provides_reply_context_needs_requires_and_uses() {
        let with = |provides: Value, requires: Value, uses: Value| {
            let mut j = base();
            j["provides"] = provides;
            j["requires"] = requires;
            j["uses"] = uses;
            let d = package(j);
            parse_manifest(d.path()).and_then(|m| check_compat(&m))
        };
        let rc = json!(["reply-context"]);
        let req = json!(["reply_context"]);
        let uses = json!({"replyContext": true});
        assert!(with(rc.clone(), req.clone(), uses.clone()).is_ok());
        assert_eq!(
            with(rc.clone(), json!([]), uses.clone()).unwrap_err(),
            ManifestError::Invalid(
                "providing \"reply-context\" needs requires \"reply_context\" and uses \"replyContext\""
                    .into()
            )
        );
        assert!(matches!(
            with(rc.clone(), req.clone(), json!({})),
            Err(ManifestError::Invalid(_))
        ));
        assert!(matches!(
            with(json!(["Bad_Role"]), req.clone(), uses.clone()),
            Err(ManifestError::Invalid(_))
        ));
        let nine: Vec<String> = (0..9)
            .map(|i| format!("role-{}", "a".repeat(i + 1)))
            .collect();
        assert!(matches!(
            with(json!(nine), req.clone(), uses.clone()),
            Err(ManifestError::Invalid(_))
        ));
        // The old feature name stays unknown.
        assert_eq!(
            with(json!([]), json!(["reply_context_provider"]), json!({})).unwrap_err(),
            ManifestError::Lacking(vec!["reply_context_provider".into()])
        );
        // Another role needs nothing.
        assert!(with(json!(["other"]), json!([]), json!({})).is_ok());
    }

    fn provides_tasks(requires: Value) -> Result<(), ManifestError> {
        let mut j = base();
        j["provides"] = json!(["tasks"]);
        j["requires"] = requires;
        let d = package(j);
        parse_manifest(d.path()).and_then(|m| check_compat(&m))
    }

    #[test]
    fn provides_tasks_needs_requires_tasks_provider() {
        assert_eq!(
            provides_tasks(json!([])).unwrap_err(),
            ManifestError::Invalid("providing \"tasks\" needs requires \"tasks_provider\"".into())
        );
    }

    #[test]
    fn requires_tasks_provider_is_a_feature_connect_has() {
        assert_eq!(provides_tasks(json!(["tasks_provider"])), Ok(()));
    }

    #[test]
    fn parses_dashboards_and_widget_params_and_validates_limits() {
        let mut good = base();
        good["widgets"] = json!([
            {
                "id": "stages",
                "label": "Stages",
                "kind": "chart",
                "sizes": ["S", "M"],
                "params": [
                    {"key": "by", "label": "By", "type": "choice", "options": ["stage", "status"], "default": "stage"},
                    {"key": "thread", "label": "Thread", "type": "thread"},
                    {"key": "client", "label": "Client", "type": "client"}
                ]
            },
            {
                "id": "attention",
                "label": "Attention",
                "kind": "table",
                "sizes": ["M", "L"],
                "heights": [1, 2],
                "params": [
                    {"key": "urgent", "label": "Urgent", "type": "bool", "default": false},
                    {"key": "level", "label": "Level", "type": "choice", "options": ["all", "high"], "default": "all"},
                    {"key": "thread", "label": "Thread", "type": "thread"}
                ]
            }
        ]);
        good["dashboards"] = json!([
            {
                "id": "board-client",
                "kind": "client",
                "name": "Overview",
                "about": "Client board",
                "items": [
                    {"widget": "stages", "size": "M", "row": true},
                    {"widget": "attention", "size": "L", "height": 2, "row": true, "params": {"level": "high"}}
                ]
            },
            {
                "id": "board-thread",
                "kind": "thread",
                "name": "Overview",
                "for": ["delivery"],
                "items": [
                    {"widget": "stages", "size": "S", "row": true},
                    {"widget": "plugin:sibling-plugin:timeoff", "size": "M"}
                ]
            }
        ]);
        let m = parse_manifest(package(good.clone()).path()).unwrap();
        assert_eq!(m.dashboards.len(), 2);
        assert_eq!(m.dashboards[0].id, "board-client");
        assert_eq!(m.dashboards[0].items[1].height, Some(2));
        assert_eq!(
            m.dashboards[0].items[1].params.get("level"),
            Some(&json!("high"))
        );
        assert_eq!(m.widgets[0].params.len(), 3);
        assert_eq!(m.widgets[0].params[0].options, vec!["stage", "status"]);

        let bad_cases = [
            // Duplicate dashboard id
            {
                let mut j = good.clone();
                j["dashboards"][1]["id"] = json!("board-client");
                j
            },
            // Unknown own widget
            {
                let mut j = good.clone();
                j["dashboards"][0]["items"] = json!([{"widget": "missing"}]);
                j
            },
            // Table widget at disallowed S size
            {
                let mut j = good.clone();
                j["dashboards"][0]["items"] = json!([{"widget": "attention", "size": "S"}]);
                j
            },
            // thread param inside dashboard item params
            {
                let mut j = good.clone();
                j["dashboards"][0]["items"] =
                    json!([{"widget": "stages", "params": {"thread": "t1"}}]);
                j
            },
            // Invalid choice value in dashboard item params
            {
                let mut j = good.clone();
                j["dashboards"][0]["items"] =
                    json!([{"widget": "stages", "params": {"by": "nope"}}]);
                j
            },
            // Invalid choice default on widget
            {
                let mut j = good.clone();
                j["widgets"][0]["params"][0]["default"] = json!("nope");
                j
            },
            // `for` on a client dashboard
            {
                let mut j = good.clone();
                j["dashboards"][0]["for"] = json!(["delivery"]);
                j
            },
        ];
        for (idx, bad) in bad_cases.into_iter().enumerate() {
            let res = parse_manifest(package(bad).path());
            assert!(
                matches!(res, Err(ManifestError::Invalid(_))),
                "case {idx} should fail: {res:?}"
            );
        }

        // Legacy widget params that omit `label` or use camelCase keys keep loading cleanly.
        let mut legacy = base();
        legacy["widgets"] = json!([{
            "id": "prs",
            "label": "Pull requests",
            "kind": "list",
            "params": [
                {"key": "showPRs", "type": "bool", "default": true}
            ]
        }]);
        let parsed = parse_manifest(package(legacy).path()).unwrap();
        assert_eq!(parsed.widgets[0].params[0].key, "showPRs");
        assert_eq!(parsed.widgets[0].params[0].label, "showPRs");
    }
}
