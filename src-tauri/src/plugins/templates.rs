//! Templates a plugin lists in its manifest (`templates`, plugin-templates design §2): JSON files
//! read as data and checked, never run. Each file is one automation template or one note
//! template. A bad file is a [`Problem`] that hides only itself; a bad list hides them all; neither
//! stops the plugin. Only the listed fields count, and an automation template holds exactly what
//! the editor would save from it (`toAutomation` in the window, then `Automation::normalize`),
//! checked by today's `validate` with a stand-in sender.
use super::install;
use super::manifest::{parse_manifest, template_file, Manifest, MANIFEST_FILE};
use super::registry::{PluginPaths, Registry};
use crate::workspace::automations::{validate, Automation, Deliver, EventKind, ReadSet, Trigger};
use crate::workspace::meetings::templates::{
    self as notes, built_in, BuiltIn, Template, BLURB_MAX, BUILT_INS, NAME_MAX, PROMPT_MAX,
};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

/// What every plugin template's full id starts with.
pub(crate) const PREFIX: &str = "plugin.";
/// The most templates a plugin may list.
pub(crate) const MAX_TEMPLATES: usize = 20;
/// The largest template file, checked before it is read.
pub(crate) const MAX_BYTES: u64 = 256 * 1024;

/// `plugin.<plugin>.<id>`: neither part holds a dot, so it never clashes with another plugin's,
/// the person's own or `plugin:<id>` (a tab drawn by plugin code).
pub(crate) fn full_id(plugin: &str, id: &str) -> String {
    format!("{PREFIX}{plugin}.{id}")
}

/// An automation template, offered in Automations › Templates (the snapshot's
/// `automationTemplates`, hence `pub`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationTemplate {
    pub(crate) id: String,
    pub(crate) plugin_id: String,
    pub(crate) plugin_name: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) automation: AutomationBody,
}

/// What Use template fills the editor with: the values the editor would save.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AutomationBody {
    pub(crate) name: String,
    pub(crate) trigger: Trigger,
    pub(crate) read: ReadSet,
    pub(crate) prompt: String,
    pub(crate) deliver: Deliver,
    pub(crate) catch_up: bool,
}

/// Why a template can't be offered: the file as the manifest lists it (`echo-plugin.json` for a
/// bad list) and a plain sentence.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Problem {
    pub(crate) file: String,
    pub(crate) reason: String,
}

/// A plugin's templates after checking: what can be offered, and the problems, in list order.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Checked {
    pub(crate) automations: Vec<AutomationTemplate>,
    pub(crate) notes: Vec<Template>,
    pub(crate) problems: Vec<Problem>,
}

/// The templates Connect offers from plugins: those of every plugin that is on, whose installed
/// manifest can be read and passes today's checks (`install::admit`). Each list is sorted by
/// plugin name, then template name (ignoring case), then id.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Active {
    pub(crate) automations: Vec<AutomationTemplate>,
    pub(crate) notes: Vec<Template>,
}

/// Reads the templates of the plugins that are on. Only a registry that can't be read is an
/// error; any other plugin that can't be used is left out with a log line.
pub(crate) fn active(paths: &PluginPaths) -> crate::workspace::models::Result<Active> {
    let reg = Registry::load(paths)?;
    let mut out = Active::default();
    for (id, p) in reg.installed.iter().filter(|(_, p)| p.enabled) {
        let Some(dir) = install::installed_dir(paths, id, p) else {
            log::warn!("plugin {id}: its templates aren't offered: its version can't be found");
            continue;
        };
        let m = match parse_manifest(&dir) {
            Ok(m) => m,
            Err(e) => {
                log::warn!("plugin {id}: its templates aren't offered: {e}");
                continue;
            }
        };
        if let Err(e) = install::admit(&m, id) {
            log::warn!("plugin {id}: its templates aren't offered: {}", e.message);
            continue;
        }
        let checked = check(&dir, &m);
        out.automations.extend(checked.automations);
        out.notes.extend(checked.notes);
    }
    let key = |plugin: &str, name: &str, id: &str| {
        (plugin.to_lowercase(), name.to_lowercase(), id.to_string())
    };
    out.automations
        .sort_by_cached_key(|t| key(&t.plugin_name, &t.name, &t.id));
    out.notes
        .sort_by_cached_key(|t| key(t.plugin_name.as_deref().unwrap_or(""), &t.name, &t.id));
    Ok(out)
}

/// One file read: its place in the list, its path as listed and its object.
struct Found {
    at: usize,
    file: String,
    object: Map<String, Value>,
}

/// The id, name and description both kinds have.
struct Head {
    id: String,
    name: String,
    description: String,
}

/// Reads and checks the templates the plugin in `dir` lists. Reads every file, then hides every
/// template whose id another one shares, then checks the note templates and last the automation
/// templates, whose meeting summary may name one of those notes.
pub(crate) fn check(dir: &Path, m: &Manifest) -> Checked {
    let mut out = Checked::default();
    let Some(listed) = m.templates.as_ref().filter(|v| !v.is_null()) else {
        return out;
    };
    let paths: Option<Vec<&str>> = listed
        .as_array()
        .filter(|list| list.len() <= MAX_TEMPLATES)
        .and_then(|list| list.iter().map(Value::as_str).collect());
    let Some(paths) = paths else {
        out.problems.push(Problem {
            file: MANIFEST_FILE.into(),
            reason: format!(
                "\"templates\" must list up to {MAX_TEMPLATES} template files by their paths, so none of its templates are offered."
            ),
        });
        return out;
    };
    let mut problems: Vec<(usize, Problem)> = Vec::new();
    let mut found: Vec<Found> = Vec::new();
    for (at, file) in paths.into_iter().enumerate() {
        match read_object(dir, file) {
            Ok(object) => found.push(Found {
                at,
                file: file.into(),
                object,
            }),
            Err(reason) => problems.push((at, problem(file, reason))),
        }
    }

    let id_of = |f: &Found| {
        f.object
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let mut uses: HashMap<String, usize> = HashMap::new();
    for id in found.iter().filter_map(id_of) {
        *uses.entry(id).or_default() += 1;
    }
    found.retain(|f| match id_of(f).filter(|id| uses[id] > 1) {
        Some(id) => {
            let reason = format!(
                "Another template in this plugin has the id {} too.",
                quoted(&id)
            );
            problems.push((f.at, problem(&f.file, reason)));
            false
        }
        None => true,
    });

    let mut automations: Vec<&Found> = Vec::new();
    for f in &found {
        let kind = f.object.get("type").and_then(Value::as_str);
        let result = match kind {
            Some("note") => note_of(&f.object, m).map(|t| out.notes.push(t)),
            Some("automation") => {
                automations.push(f);
                Ok(())
            }
            _ => Err("Its type isn't one Connect knows (automation or note).".to_string()),
        };
        if let Err(reason) = result {
            problems.push((f.at, problem(&f.file, reason)));
        }
    }
    let mut usable: Vec<Template> = BUILT_INS.iter().map(BuiltIn::template).collect();
    usable.extend(out.notes.iter().cloned());
    for f in automations {
        match automation_of(&f.object, m, &usable) {
            Ok(t) => out.automations.push(t),
            Err(reason) => problems.push((f.at, problem(&f.file, reason))),
        }
    }
    problems.sort_by_key(|(at, _)| *at);
    out.problems = problems.into_iter().map(|(_, p)| p).collect();
    out
}

/// What a plugin's page says about the plugin in `dir`: whether it has code (a `main` or a
/// `client`), and its templates as checked. Without both its folder and its manifest it lists no
/// templates and counts as having code, so a page never says a plugin it couldn't read has none.
pub(crate) fn on_page(dir: Option<&Path>, m: Option<&Manifest>) -> (bool, Checked) {
    match (dir, m) {
        (Some(dir), Some(m)) => (m.main.is_some() || m.client.is_some(), check(dir, m)),
        _ => (true, Checked::default()),
    }
}

fn problem(file: &str, reason: impl Into<String>) -> Problem {
    Problem {
        file: file.into(),
        reason: reason.into(),
    }
}

/// The file's JSON object: a file inside the plugin, no larger than [`MAX_BYTES`] (checked
/// before reading, and never more read), UTF-8 and JSON.
fn read_object(dir: &Path, file: &str) -> Result<Map<String, Value>, String> {
    let path = template_file(dir, file).map_err(|_| "It isn't a file inside the plugin.")?;
    let too_large = || format!("It is larger than {} KB.", MAX_BYTES / 1024);
    let unreadable = |_| "It can't be read.".to_string();
    let f = std::fs::File::open(&path).map_err(unreadable)?;
    if f.metadata().map_err(unreadable)?.len() > MAX_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    f.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_large());
    }
    let text = String::from_utf8(bytes).map_err(|_| "It isn't UTF-8 text.")?;
    match serde_json::from_str(&text) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err("It must hold one JSON object.".into()),
        Err(e) => Err(format!("It isn't valid JSON ({e}).")),
    }
}

/// Text of at most `max` characters, trimmed, as the editors save it (no NUL); absent is empty.
fn text(o: &Map<String, Value>, key: &str, max: usize, message: &str) -> Result<String, String> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(v) => v
            .as_str()
            .map(str::trim)
            .filter(|s| s.chars().count() <= max && !s.contains('\0'))
            .map(str::to_string)
            .ok_or_else(|| message.to_string()),
    }
}

fn head(o: &Map<String, Value>) -> Result<Head, String> {
    let id = o
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| super::valid_id(id))
        .ok_or("Give it an id of a-z, 0-9 and - (2 to 41 characters).")?;
    let name_message = format!("Name it in 1 to {NAME_MAX} characters.");
    let name = text(o, "name", NAME_MAX, &name_message)?;
    if name.is_empty() {
        return Err(name_message);
    }
    let description = text(
        o,
        "description",
        BLURB_MAX,
        &format!("Keep its description to {BLURB_MAX} characters."),
    )?;
    Ok(Head {
        id: id.into(),
        name,
        description,
    })
}

/// Its settings object (`note` or `automation`).
fn part<'a>(o: &'a Map<String, Value>, key: &str) -> Result<&'a Map<String, Value>, String> {
    o.get(key)
        .and_then(Value::as_object)
        .ok_or_else(|| format!("Its \"{key}\" settings are missing."))
}

/// A note template with today's limits and defaults, of kind `plugin`.
fn note_of(o: &Map<String, Value>, m: &Manifest) -> Result<Template, String> {
    let head = head(o)?;
    if built_in(&head.id).is_some() {
        return Err(format!(
            "Its id \"{}\" is a built-in note template's.",
            head.id
        ));
    }
    let n = part(o, "note")?;
    let prompt = text(
        n,
        "prompt",
        PROMPT_MAX,
        "Keep the instructions to 50,000 characters.",
    )?;
    if prompt.is_empty() {
        return Err("Write the template's instructions in \"prompt\".".into());
    }
    let mut t = Template {
        id: full_id(&m.id, &head.id),
        name: head.name,
        kind: "plugin".into(),
        blurb: head.description,
        prompt,
        plugin_id: Some(m.id.clone()),
        plugin_name: Some(m.name.clone()),
        ..Template::default()
    };
    if let Some(v) = given(n, "sections") {
        t.sections = notes::sections_from(v).ok_or(
            "Its sections must be up to 20 names of letters and digits, each starting with a letter.",
        )?;
    }
    if let Some(v) = given(n, "extractTasks") {
        t.extract_tasks = v
            .as_bool()
            .ok_or("\"extractTasks\" must be true or false.")?;
    }
    let color = text(n, "color", 7, "Give its colour as #RRGGBB.")?;
    if !color.is_empty() {
        if !notes::valid_color(&color) {
            return Err("Give its colour as #RRGGBB.".into());
        }
        t.color = color;
    }
    let icon = text(n, "icon", 30, "Name its icon with a-z, 0-9 and -.")?;
    if !icon.is_empty() {
        if !notes::valid_icon(&icon) {
            return Err("Name its icon with a-z, 0-9 and -.".into());
        }
        t.icon = icon;
    }
    Ok(t)
}

/// `Some(value)` unless it is absent or null.
fn given<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    o.get(key).filter(|v| !v.is_null())
}

/// An automation template as the editor would save it: `toAutomation` (the window) then
/// `Automation::normalize`, checked by `validate`. A delivery the editor would drop on save is a
/// problem rather than dropped; senders are left for the person to fill in.
fn automation_of(
    o: &Map<String, Value>,
    m: &Manifest,
    usable: &[Template],
) -> Result<AutomationTemplate, String> {
    let head = head(o)?;
    let a = part(o, "automation")?;
    let mut trigger = trigger_of(a)?;
    let mut read: ReadSet = match given(a, "read") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| {
            "Its \"read\" settings must be switches (true or false) and a number of days."
        })?,
        None => ReadSet::default(),
    };
    let mut deliver: Deliver = match given(a, "deliver") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| {
            "Its \"deliver\" settings must be switches (true or false) and a note template's id."
        })?,
        None => Deliver::default(),
    };
    let prompt = match given(a, "prompt") {
        Some(v) => v
            .as_str()
            .ok_or("Its \"prompt\" must be text.")?
            .to_string(),
        None => String::new(),
    };
    let catch_up = match given(a, "catchUp") {
        Some(v) => v.as_bool().ok_or("\"catchUp\" must be true or false.")?,
        None => false,
    };

    let event = match &mut trigger {
        Trigger::Event {
            event,
            senders,
            keywords,
        } => {
            senders.clear();
            *keywords = keywords
                .iter()
                .flat_map(|k| k.split([',', ';', '\n']))
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect();
            Some(*event)
        }
        Trigger::Schedule { days, .. } => {
            days.sort_unstable();
            days.dedup();
            None
        }
    };
    let summary = event == Some(EventKind::MeetingReady);
    if summary {
        read = ReadSet::default();
        deliver.meeting_summary = deliver.meeting_summary.filter(|id| !id.is_empty());
        if let Some(id) = deliver.meeting_summary.take() {
            deliver.meeting_summary = Some(summary_template(&id, m, usable)?);
        }
    } else {
        let message = matches!(
            event,
            Some(EventKind::MailFrom | EventKind::ChatFrom | EventKind::Critical)
        );
        let replies = matches!(event, Some(EventKind::MailFrom | EventKind::ChatFrom));
        read.trigger_conversation =
            event.is_some() && (read.trigger_conversation || (replies && deliver.draft_reply));
        read.mail_from_sender_days = if message && read.mail_from_sender_days > 0 {
            7
        } else {
            0
        };
    }
    let mut automation = Automation {
        name: head.name.clone(),
        trigger,
        read,
        prompt,
        deliver,
        catch_up: event.is_none() && catch_up,
        ..Automation::default()
    };
    automation.normalize();

    let mut stand_in = automation.clone();
    if let Trigger::Event { event, senders, .. } = &mut stand_in.trigger {
        match event {
            EventKind::MailFrom => senders.push("example.com".into()),
            EventKind::ChatFrom => senders.push("Ann Lee".into()),
            _ => {}
        }
    }
    validate(&stand_in, usable).map_err(|e| e.message)?;
    let d = &automation.deliver;
    if summary && (d.today || d.notify || d.draft_reply) {
        return Err(
            "A meeting summary makes only its document: it can't also deliver to Today, notify or draft a reply."
                .into(),
        );
    }

    Ok(AutomationTemplate {
        id: full_id(&m.id, &head.id),
        plugin_id: m.id.clone(),
        plugin_name: m.name.clone(),
        name: head.name,
        description: head.description,
        automation: AutomationBody {
            name: automation.name,
            trigger: automation.trigger,
            read: automation.read,
            prompt: automation.prompt,
            deliver: automation.deliver,
            catch_up: automation.catch_up,
        },
    })
}

/// The trigger as the editor reads it: a schedule's missing (or null) days or time are the
/// editor's weekdays at 09:00; an event's senders are dropped before reading, so their type
/// can't matter.
fn trigger_of(a: &Map<String, Value>) -> Result<Trigger, String> {
    let unknown = "Its trigger isn't one Connect knows (a schedule or an event).";
    let t = a.get("trigger").and_then(Value::as_object).ok_or(unknown)?;
    match t.get("kind").and_then(Value::as_str) {
        Some("schedule") => {
            let bad_days = "Its schedule's days must be numbers from 1 (Monday) to 7 (Sunday).";
            // Only days left out take the editor's weekdays; any other type is a problem.
            let days = match t.get("days") {
                None | Some(Value::Null) => vec![1, 2, 3, 4, 5],
                Some(v @ Value::Array(_)) => {
                    serde_json::from_value(v.clone()).map_err(|_| bad_days)?
                }
                Some(_) => return Err(bad_days.into()),
            };
            let time = match t.get("time") {
                None | Some(Value::Null | Value::Bool(false)) => "09:00".to_string(),
                Some(Value::String(s)) if s.is_empty() => "09:00".to_string(),
                Some(Value::String(s)) => s.clone(),
                Some(_) => return Err("Enter its time as HH:MM, for example 08:45.".into()),
            };
            Ok(Trigger::Schedule { days, time })
        }
        Some("event") => {
            let event = t.get("event").cloned().unwrap_or(Value::Null);
            serde_json::from_value::<EventKind>(event)
                .map_err(|_| "Its event isn't one Connect knows.")?;
            let mut t = t.clone();
            t.remove("senders");
            serde_json::from_value(Value::Object(t))
                .map_err(|_| "Its keywords must be a list of words.".to_string())
        }
        _ => Err(unknown.into()),
    }
}

/// A meeting summary's template: a built-in's id stays, a checked note of this plugin's becomes
/// its full id. Anything else, including a full id (another plugin's or its own: a note of its
/// own is named by its short id, Ruling TP5), is a problem.
fn summary_template(id: &str, m: &Manifest, usable: &[Template]) -> Result<String, String> {
    if built_in(id).is_some() {
        return Ok(id.into());
    }
    if let Some(short) = id.strip_prefix(&full_id(&m.id, "")) {
        return Err(format!(
            "Its meeting summary names {}: name this plugin's note template by its short id, {}.",
            quoted(id),
            quoted(short)
        ));
    }
    let full = full_id(&m.id, id);
    if super::valid_id(id) && usable.iter().any(|t| t.id == full) {
        return Ok(full);
    }
    Err(format!(
        "Its meeting summary names {}, which is neither a built-in note template nor one of this plugin's.",
        quoted(id)
    ))
}

/// A value from the file, quoted for a reason: its first 100 characters.
fn quoted(value: &str) -> String {
    let shown: String = value.chars().take(100).collect();
    let more = if shown.len() < value.len() { "…" } else { "" };
    format!("\"{shown}{more}\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::manifest::{parse_manifest, MANIFEST_FILE};
    use crate::plugins::testkit;
    use crate::workspace::meetings::templates::Template;
    use serde_json::{json, Value};
    use std::path::{Path, PathBuf};

    /// The `people` plugin, named `People templates`, with no code and these template files, in
    /// `<temp>/people` (so `../` reaches a folder of the test's own).
    fn plugin(files: &[(&str, Value)]) -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("people");
        testkit::write_plain(
            &dir,
            json!({"id": "people", "name": "People templates", "version": "1.0.0", "main": "main.js"}),
        );
        testkit::write_templates(&dir, files);
        (tmp, dir)
    }

    fn check_dir(dir: &Path) -> Checked {
        check(dir, &parse_manifest(dir).unwrap())
    }

    fn checked(files: &[(&str, Value)]) -> Checked {
        let (_tmp, dir) = plugin(files);
        check_dir(&dir)
    }

    fn auto(id: &str, body: Value) -> Value {
        json!({"type": "automation", "id": id, "name": format!("Auto {id}"), "automation": body})
    }

    fn note(id: &str, body: Value) -> Value {
        json!({"type": "note", "id": id, "name": format!("Note {id}"), "note": body})
    }

    fn good_note() -> Value {
        note("good", json!({"prompt": "Notes from {{transcript}}"}))
    }

    /// A schedule that reads the calendar and delivers to Today.
    fn schedule() -> Value {
        json!({"trigger": {"kind": "schedule", "days": [1, 2, 3, 4, 5], "time": "08:00"},
            "read": {"calendarToday": true}, "prompt": "Plan my day.", "deliver": {"today": true}})
    }

    fn summary(template: &str) -> Value {
        json!({"trigger": {"kind": "event", "event": "meeting_ready"},
            "deliver": {"meetingSummary": template}})
    }

    fn ids<T>(list: &[T], id: impl Fn(&T) -> &str) -> Vec<String> {
        list.iter().map(|t| id(t).to_string()).collect()
    }

    fn note_ids(c: &Checked) -> Vec<String> {
        ids(&c.notes, |t| t.id.as_str())
    }

    fn auto_ids(c: &Checked) -> Vec<String> {
        ids(&c.automations, |t| t.id.as_str())
    }

    fn problem_files(c: &Checked) -> Vec<String> {
        ids(&c.problems, |p| p.file.as_str())
    }

    /// The only automation, as JSON.
    fn body(c: &Checked) -> Value {
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!(c.automations.len(), 1);
        serde_json::to_value(&c.automations[0].automation).unwrap()
    }

    #[test]
    fn reads_both_kinds_with_full_ids_and_only_the_listed_fields() {
        let c = checked(&[
            (
                "templates/hr.json",
                json!({"type": "automation", "id": "hr", "name": " HR replies ", "category": "HR",
                "automation": {"trigger": {"kind": "event", "event": "mail_from", "senders": 5, "keywords": ["leave, holiday"]},
                    "read": {"triggerConversation": true, "mailFromSenderDays": 3}, "prompt": "Use the first rule that fits.",
                    "deliver": {"today": true, "draftReply": true, "createTasks": true, "send": true}, "catchUp": true,
                    "ai": {"profile": "x"}, "capUsd": "free", "enabled": false, "template": "inbox-triage"}}),
            ),
            (
                "templates/feedback.json",
                json!({"type": "note", "id": "feedback", "name": "1:1 feedback",
                "note": {"prompt": "Write feedback from {{transcript}}", "extractTasks": false, "skillPath": "/tmp/SKILL.md"}}),
            ),
        ]);
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        let a = &c.automations[0];
        assert_eq!(
            (a.id.as_str(), a.name.as_str(), a.plugin_name.as_str()),
            ("plugin.people.hr", "HR replies", "People templates")
        );
        assert_eq!(
            (a.plugin_id.as_str(), a.description.as_str()),
            ("people", "")
        );
        assert_eq!(
            serde_json::to_value(&a.automation).unwrap(),
            json!({
                "name": "HR replies",
                "trigger": {"kind": "event", "event": "mail_from", "senders": [], "keywords": ["leave", "holiday"]},
                "read": {"calendarToday": false, "needsReply": false, "triggerConversation": true,
                    "mailFromSenderDays": 7, "commitmentsNotes": false, "recentMessages": false},
                "prompt": "Use the first rule that fits.",
                "deliver": {"today": true, "notify": false, "draftReply": true, "createTasks": true, "meetingSummary": null},
                "catchUp": false})
        );
        let n = &c.notes[0];
        assert_eq!(
            (n.id.as_str(), n.kind.as_str(), n.extract_tasks),
            ("plugin.people.feedback", "plugin", false)
        );
        assert_eq!(
            (&n.skill_path, n.plugin_id.as_deref()),
            (&None, Some("people"))
        );
        assert_eq!(n.plugin_name.as_deref(), Some("People templates"));
        // The window sees the plugin in camelCase; the record body never holds it.
        let shown = serde_json::to_value(n).unwrap();
        assert_eq!(
            (&shown["pluginId"], &shown["pluginName"]),
            (&json!("people"), &json!("People templates"))
        );
        assert!(n.body().get("pluginId").is_none());
        assert_eq!(full_id("people", "hr"), "plugin.people.hr");
        assert_eq!(PREFIX, "plugin.");
    }

    #[test]
    fn one_bad_file_hides_only_itself() {
        let long_name = "n".repeat(81);
        let long_description = "d".repeat(301);
        // (path as listed, what is there instead of a good template)
        type Setup = Box<dyn Fn(&Path, &Path)>;
        let json_at = |text: Value| -> Setup {
            Box::new(move |file: &Path, _: &Path| {
                std::fs::write(file, text.to_string()).unwrap();
            })
        };
        let cases: Vec<(&str, Setup)> = vec![
            (
                "templates/missing.json",
                Box::new(|file: &Path, _: &Path| std::fs::remove_file(file).unwrap()),
            ),
            // A real template, just outside the plugin folder.
            ("../out.json", json_at(note("out", json!({"prompt": "x"})))),
            #[cfg(unix)]
            (
                "templates/link.json",
                Box::new(|file: &Path, outside: &Path| {
                    let target = outside.join("outside.json");
                    std::fs::write(&target, note("link", json!({"prompt": "x"})).to_string())
                        .unwrap();
                    std::fs::remove_file(file).unwrap();
                    std::os::unix::fs::symlink(&target, file).unwrap();
                }),
            ),
            (
                "templates/folder.json",
                Box::new(|file: &Path, _: &Path| {
                    std::fs::remove_file(file).unwrap();
                    std::fs::create_dir(file).unwrap();
                }),
            ),
            (
                "templates/broken.json",
                Box::new(|file: &Path, _: &Path| std::fs::write(file, "{\"type\": ").unwrap()),
            ),
            ("templates/list.json", json_at(json!([good_note()]))),
            (
                "templates/latin1.json",
                Box::new(|file: &Path, _: &Path| {
                    let mut bytes = br#"{"type": "note", "id": "latin", "name": "Caf"#.to_vec();
                    bytes.extend([0xE9]);
                    bytes.extend(br#"", "note": {"prompt": "x"}}"#);
                    std::fs::write(file, bytes).unwrap();
                }),
            ),
            (
                "templates/theme.json",
                json_at(json!({"type": "theme", "id": "dark", "name": "Dark"})),
            ),
            (
                "templates/webhook.json",
                json_at(auto(
                    "hook",
                    json!({"trigger": {"kind": "webhook"}, "prompt": "x", "deliver": {"today": true}}),
                )),
            ),
            (
                "templates/file-added.json",
                json_at(auto(
                    "files",
                    json!({"trigger": {"kind": "event", "event": "file_added"}, "prompt": "x", "deliver": {"today": true}}),
                )),
            ),
            (
                "templates/bad-id.json",
                json_at(note("Bad.Id", json!({"prompt": "x"}))),
            ),
            (
                "templates/no-name.json",
                json_at(
                    json!({"type": "note", "id": "blank", "name": "  ", "note": {"prompt": "x"}}),
                ),
            ),
            (
                "templates/long-name.json",
                json_at(
                    json!({"type": "note", "id": "long", "name": long_name, "note": {"prompt": "x"}}),
                ),
            ),
            (
                "templates/long-description.json",
                json_at(json!({"type": "note", "id": "wordy", "name": "Wordy",
                    "description": long_description, "note": {"prompt": "x"}})),
            ),
            (
                "templates/no-prompt.json",
                json_at(note("quiet", json!({"sections": ["summary"]}))),
            ),
            (
                "templates/built-in.json",
                json_at(note("meeting-notes", json!({"prompt": "x"}))),
            ),
        ];
        // What each reason is about, so no case passes for another reason.
        let about = |rel: &str| match rel.rsplit('/').next().unwrap() {
            "missing.json" | "out.json" | "link.json" | "folder.json" => "inside the plugin",
            "broken.json" => "valid JSON",
            "list.json" => "one JSON object",
            "latin1.json" => "UTF-8",
            "theme.json" => "type",
            "webhook.json" => "trigger",
            "file-added.json" => "event",
            "bad-id.json" => "id of a-z",
            "no-name.json" | "long-name.json" => "Name it",
            "long-description.json" => "description",
            "no-prompt.json" => "instructions",
            "built-in.json" => "built-in",
            other => panic!("{other}"),
        };
        for (rel, setup) in cases {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("people");
            testkit::write_plain(
                &dir,
                json!({"id": "people", "name": "People templates", "version": "1.0.0"}),
            );
            testkit::write_templates(
                &dir,
                &[
                    ("templates/good.json", good_note()),
                    (rel, json!({"placeholder": true})),
                ],
            );
            setup(&dir.join(rel), tmp.path());
            let c = check_dir(&dir);
            assert_eq!(note_ids(&c), ["plugin.people.good"], "{rel}");
            assert!(c.automations.is_empty(), "{rel}");
            assert_eq!(problem_files(&c), [rel], "{rel}");
            let reason = &c.problems[0].reason;
            assert!(reason.contains(about(rel)), "{rel}: {reason}");
            assert!(!reason.is_empty(), "{rel}");
            assert!(
                !reason.contains(tmp.path().to_str().unwrap()) && !reason.contains("/private/"),
                "{rel}: {reason}"
            );
        }
    }

    #[test]
    fn size_is_checked_before_reading() {
        let mut text = good_note().to_string();
        text.push_str(&" ".repeat(MAX_BYTES as usize - text.len()));
        assert_eq!(text.len(), 262_144);
        let (_tmp, dir) = plugin(&[("templates/good.json", json!(null))]);
        std::fs::write(dir.join("templates/good.json"), &text).unwrap();
        let c = check_dir(&dir);
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!(note_ids(&c), ["plugin.people.good"]);

        let big = std::fs::File::create(dir.join("templates/good.json")).unwrap();
        big.set_len(262_145).unwrap();
        let c = check_dir(&dir);
        assert!(c.notes.is_empty());
        assert_eq!(problem_files(&c), ["templates/good.json"]);
        assert!(
            c.problems[0].reason.contains("256 KB"),
            "{}",
            c.problems[0].reason
        );
    }

    #[test]
    fn a_bad_list_offers_nothing_but_the_manifest_still_parses() {
        let many: Vec<(String, Value)> = (0..21)
            .map(|i| {
                (
                    format!("templates/t{i}.json"),
                    note(&format!("t{i}"), json!({"prompt": "x"})),
                )
            })
            .collect();
        let many: Vec<(&str, Value)> = many.iter().map(|(p, v)| (p.as_str(), v.clone())).collect();
        let (_tmp, full) = plugin(&many);
        assert_eq!(
            parse_manifest(&full)
                .unwrap()
                .templates
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            21
        );
        let listed_21 = check_dir(&full);
        for (what, c) in [
            ("21 paths", listed_21),
            ("x", with_list(json!("x"))),
            ("[1]", with_list(json!([1]))),
        ] {
            assert!(c.automations.is_empty() && c.notes.is_empty(), "{what}");
            assert_eq!(problem_files(&c), [MANIFEST_FILE], "{what}");
        }
        assert_eq!(with_list(json!(null)), Checked::default());
        let tmp = tempfile::tempdir().unwrap();
        testkit::write_plain(
            tmp.path(),
            json!({"id": "people", "name": "People templates", "version": "1.0.0"}),
        );
        assert_eq!(check_dir(tmp.path()), Checked::default());
    }

    /// The plugin with `templates` set to this, as written.
    fn with_list(list: Value) -> Checked {
        let tmp = tempfile::tempdir().unwrap();
        testkit::write_plain(
            tmp.path(),
            json!({"id": "people", "name": "People templates", "version": "1.0.0", "templates": list}),
        );
        let m = parse_manifest(tmp.path()).unwrap();
        check(tmp.path(), &m)
    }

    #[test]
    fn a_shared_id_hides_every_template_with_it() {
        let files = [
            ("templates/a.json", auto("same", schedule())),
            ("templates/b.json", note("same", json!({"prompt": "x"}))),
            ("templates/c.json", good_note()),
        ];
        let c = checked(&files);
        assert_eq!(note_ids(&c), ["plugin.people.good"]);
        assert!(c.automations.is_empty());
        assert_eq!(problem_files(&c), ["templates/a.json", "templates/b.json"]);
        let mut reversed = files.clone();
        reversed.reverse();
        let r = checked(&reversed);
        assert_eq!(note_ids(&r), ["plugin.people.good"]);
        assert!(r.automations.is_empty());
        assert_eq!(problem_files(&r), ["templates/b.json", "templates/a.json"]);
        // The same file listed twice.
        let (_tmp, dir) = plugin(&[("templates/twice.json", good_note())]);
        let mut m = parse_manifest(&dir).unwrap();
        m.templates = Some(json!(["templates/twice.json", "templates/twice.json"]));
        let c = check(&dir, &m);
        assert!(c.notes.is_empty());
        assert_eq!(c.problems.len(), 2);
    }

    #[test]
    fn options_the_editor_would_drop_are_problems() {
        let with = |f: &dyn Fn(&mut Value)| {
            let mut a = schedule();
            f(&mut a);
            checked(&[("templates/a.json", auto("plan", a))])
        };
        let fine = with(&|_| {});
        assert!(fine.problems.is_empty(), "{:?}", fine.problems);
        let reply_on_schedule = with(&|a| a["deliver"]["draftReply"] = json!(true));
        let tasks_from_nothing = with(&|a| a["deliver"]["createTasks"] = json!(true));
        let tasks_from_replies = with(&|a| {
            a["deliver"]["createTasks"] = json!(true);
            a["read"]["needsReply"] = json!(true);
        });
        assert!(
            tasks_from_replies.problems.is_empty(),
            "{:?}",
            tasks_from_replies.problems
        );
        assert_eq!(auto_ids(&tasks_from_replies), ["plugin.people.plan"]);
        for (what, c) in [
            ("draftReply", reply_on_schedule),
            ("createTasks", tasks_from_nothing),
        ] {
            assert!(c.automations.is_empty(), "{what}");
            assert_eq!(problem_files(&c), ["templates/a.json"], "{what}");
            let about = if what == "draftReply" {
                "Reply drafts"
            } else {
                "Tasks are made"
            };
            assert!(c.problems[0].reason.contains(about), "{:?}", c.problems);
        }
        let plain = checked(&[("templates/s.json", auto("recap", summary("formal-summary")))]);
        assert!(plain.problems.is_empty(), "{:?}", plain.problems);
        for delivery in ["today", "notify", "draftReply"] {
            let mut s = summary("formal-summary");
            s["deliver"][delivery] = json!(true);
            let c = checked(&[("templates/s.json", auto("recap", s))]);
            assert!(c.automations.is_empty(), "{delivery}");
            assert_eq!(problem_files(&c), ["templates/s.json"], "{delivery}");
            let about = if delivery == "draftReply" {
                "Reply drafts"
            } else {
                "only its document"
            };
            assert!(c.problems[0].reason.contains(about), "{:?}", c.problems);
        }
        // A meeting summary on any other trigger is dropped by the editor too.
        let c = with(&|a| a["deliver"]["meetingSummary"] = json!("formal-summary"));
        assert_eq!(problem_files(&c), ["templates/a.json"]);
        assert!(
            c.problems[0].reason.contains("transcript is ready"),
            "{:?}",
            c.problems
        );
    }

    #[test]
    fn values_match_what_the_editor_saves() {
        let one = |a: Value| body(&checked(&[("templates/a.json", auto("plan", a))]));
        // A schedule: sorted, unique days; nothing of a message is read; catch-up kept.
        let s = one(
            json!({"trigger": {"kind": "schedule", "days": [5, 1, 5, 3], "time": "07:30"},
            "read": {"triggerConversation": true, "mailFromSenderDays": 5, "calendarToday": true},
            "prompt": " Plan. ", "deliver": {"today": true}, "catchUp": true}),
        );
        assert_eq!(
            s["trigger"],
            json!({"kind": "schedule", "days": [1, 3, 5], "time": "07:30"})
        );
        assert_eq!(
            (
                &s["read"]["triggerConversation"],
                &s["read"]["mailFromSenderDays"]
            ),
            (&json!(false), &json!(0))
        );
        assert_eq!(
            (&s["catchUp"], &s["prompt"]),
            (&json!(true), &json!("Plan."))
        );
        // A schedule with no days or time gets the editor's weekdays at 09:00.
        let s = one(
            json!({"trigger": {"kind": "schedule"}, "prompt": "x", "deliver": {"today": true}}),
        );
        assert_eq!(
            s["trigger"],
            json!({"kind": "schedule", "days": [1, 2, 3, 4, 5], "time": "09:00"})
        );
        // A reply draft reads the conversation it answers, for mail and Teams alike.
        for event in ["mail_from", "chat_from"] {
            let b = one(
                json!({"trigger": {"kind": "event", "event": event, "keywords": ["a; b\nA", " "]},
                "read": {"mailFromSenderDays": 0}, "prompt": "x",
                "deliver": {"draftReply": true}, "catchUp": true}),
            );
            assert_eq!(b["read"]["triggerConversation"], json!(true), "{event}");
            assert_eq!(b["read"]["mailFromSenderDays"], json!(0), "{event}");
            assert_eq!(b["trigger"]["keywords"], json!(["a", "b"]), "{event}");
            assert_eq!(b["trigger"]["senders"], json!([]), "{event}");
            // An event gets no catch-up.
            assert_eq!(b["catchUp"], json!(false), "{event}");
        }
        // Meetings and critical messages keep no senders; mail from the sender is read only for
        // a message.
        for event in ["meeting_ended", "critical"] {
            let b = one(
                json!({"trigger": {"kind": "event", "event": event, "senders": ["ann@example.com"]},
                "read": {"mailFromSenderDays": 3}, "prompt": "x", "deliver": {"notify": true}, "catchUp": true}),
            );
            assert_eq!(b["trigger"]["senders"], json!([]), "{event}");
            assert_eq!(b["catchUp"], json!(false), "{event}");
            let days = if event == "critical" { 7 } else { 0 };
            assert_eq!(b["read"]["mailFromSenderDays"], json!(days), "{event}");
        }
        // A summary reads nothing, whatever the file says.
        let b = one(
            json!({"trigger": {"kind": "event", "event": "meeting_ready", "keywords": ["sync"]},
            "read": {"calendarToday": true}, "deliver": {"meetingSummary": "formal-summary"}, "catchUp": true}),
        );
        assert_eq!(
            b["read"],
            serde_json::to_value(crate::workspace::automations::ReadSet::default()).unwrap()
        );
        assert_eq!(b["trigger"]["keywords"], json!(["sync"]));
        assert_eq!(b["catchUp"], json!(false));
    }

    #[test]
    fn a_summary_names_a_built_in_or_a_valid_note_of_its_own() {
        let feedback = note(
            "feedback",
            json!({"prompt": "Feedback from {{transcript}}"}),
        );
        let c = checked(&[("templates/s.json", auto("recap", summary("formal-summary")))]);
        assert_eq!(
            body(&c)["deliver"]["meetingSummary"],
            json!("formal-summary")
        );
        for files in [
            [
                ("templates/s.json", auto("recap", summary("feedback"))),
                ("templates/f.json", feedback.clone()),
            ],
            [
                ("templates/f.json", feedback.clone()),
                ("templates/s.json", auto("recap", summary("feedback"))),
            ],
        ] {
            let c = checked(&files);
            assert_eq!(
                body(&c)["deliver"]["meetingSummary"],
                json!("plugin.people.feedback")
            );
            assert_eq!(note_ids(&c), ["plugin.people.feedback"]);
        }
        for (what, files) in [
            (
                "unknown",
                vec![("templates/s.json", auto("recap", summary("nope")))],
            ),
            (
                "bad note",
                vec![
                    ("templates/s.json", auto("recap", summary("broken"))),
                    ("templates/n.json", note("broken", json!({}))),
                ],
            ),
            (
                "another plugin's",
                vec![(
                    "templates/s.json",
                    auto("recap", summary("plugin.other.feedback")),
                )],
            ),
            (
                "shared",
                vec![
                    ("templates/s.json", auto("recap", summary("twin"))),
                    ("templates/n1.json", note("twin", json!({"prompt": "x"}))),
                    ("templates/n2.json", note("twin", json!({"prompt": "y"}))),
                ],
            ),
        ] {
            let c = checked(&files);
            assert!(c.automations.is_empty(), "{what}");
            assert!(
                problem_files(&c).contains(&"templates/s.json".to_string()),
                "{what}"
            );
            assert_eq!(c.problems.len(), files.len(), "{what}: {:?}", c.problems);
            let own = c
                .problems
                .iter()
                .find(|p| p.file == "templates/s.json")
                .unwrap();
            assert!(
                own.reason.contains("meeting summary names"),
                "{what}: {}",
                own.reason
            );
        }
        // Its own note by the full id stays refused (Ruling TP5), and the reason says to use
        // the short id.
        let c = checked(&[
            (
                "templates/s.json",
                auto("recap", summary("plugin.people.feedback")),
            ),
            ("templates/f.json", feedback),
        ]);
        assert!(c.automations.is_empty());
        assert_eq!(note_ids(&c), ["plugin.people.feedback"]);
        assert_eq!(problem_files(&c), ["templates/s.json"]);
        assert_eq!(
            c.problems[0].reason,
            "Its meeting summary names \"plugin.people.feedback\": name this plugin's note template by its short id, \"feedback\"."
        );
    }

    #[test]
    fn a_schedules_days_of_another_type_are_a_problem() {
        for days in [json!("1,3"), json!(5), json!(true), json!({"1": true})] {
            let mut a = schedule();
            a["trigger"]["days"] = days.clone();
            let c = checked(&[("templates/a.json", auto("plan", a))]);
            assert!(c.automations.is_empty(), "{days}");
            assert_eq!(problem_files(&c), ["templates/a.json"], "{days}");
            assert_eq!(
                c.problems[0].reason,
                "Its schedule's days must be numbers from 1 (Monday) to 7 (Sunday).",
                "{days}"
            );
        }
        // Only absent or null days take the editor's weekdays.
        let mut a = schedule();
        a["trigger"]["days"] = Value::Null;
        let b = body(&checked(&[("templates/a.json", auto("plan", a))]));
        assert_eq!(b["trigger"]["days"], json!([1, 2, 3, 4, 5]));
    }

    #[test]
    fn limits_match_saving_your_own() {
        let sections: Vec<String> = (0..21).map(|i| format!("s{i}")).collect();
        for (what, file) in [
            (
                "color",
                note("limit", json!({"prompt": "x", "color": "red"})),
            ),
            ("icon", note("limit", json!({"prompt": "x", "icon": "A B"}))),
            (
                "sections",
                note("limit", json!({"prompt": "x", "sections": sections})),
            ),
            (
                "note prompt",
                note("limit", json!({"prompt": "p".repeat(50_001)})),
            ),
            (
                "automation prompt",
                auto("limit", {
                    let mut a = schedule();
                    a["prompt"] = json!("p".repeat(4_001));
                    a
                }),
            ),
        ] {
            let c = checked(&[("templates/n.json", file)]);
            assert!(c.notes.is_empty() && c.automations.is_empty(), "{what}");
            assert_eq!(problem_files(&c), ["templates/n.json"], "{what}");
            let about = match what {
                "color" => "colour",
                "icon" => "icon",
                "sections" => "sections",
                "note prompt" => "50,000",
                _ => "4,000",
            };
            assert!(
                c.problems[0].reason.contains(about),
                "{what}: {:?}",
                c.problems
            );
        }
        // At the limits, and with every optional field missing.
        let c = checked(&[
            (
                "templates/full.json",
                json!({"type": "note", "id": "full", "name": "Full", "description": " About it ",
                    "note": {"prompt": "p".repeat(50_000), "sections": ["summary", "summary", "actions"],
                        "color": "#A1B2C3", "icon": "list-2", "extractTasks": true}}),
            ),
            (
                "templates/bare.json",
                note("bare", json!({"prompt": " Recap {{transcript}} "})),
            ),
        ]);
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        assert_eq!(
            (
                c.notes[0].blurb.as_str(),
                &c.notes[0].sections,
                c.notes[0].color.as_str(),
                c.notes[0].icon.as_str()
            ),
            (
                "About it",
                &vec!["summary".to_string(), "actions".to_string()],
                "#A1B2C3",
                "list-2"
            )
        );
        assert_eq!(
            c.notes[1],
            Template {
                id: "plugin.people.bare".into(),
                name: "Note bare".into(),
                kind: "plugin".into(),
                prompt: "Recap {{transcript}}".into(),
                plugin_id: Some("people".into()),
                plugin_name: Some("People templates".into()),
                ..Template::default()
            }
        );
    }
}
