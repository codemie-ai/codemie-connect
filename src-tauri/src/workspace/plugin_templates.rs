//! The one note template list for all of Connect, and the automation templates (plugin-templates
//! design §3): the plugins' templates are read from their installed files into memory, so a
//! snapshot never reads a plugin file.
use super::meetings::templates::{self, Template};
use super::models::Record;
use super::Core;
use crate::plugins::registry::PluginPaths;
use crate::plugins::templates::{active, Active};
use std::sync::Arc;

impl Core {
    /// Reads the templates of the plugins that are on again and swaps them in. When the list of
    /// plugins can't be read, the templates Connect has stay. One refresh runs at a time; it
    /// takes neither the repository lock nor holds the list's lock while it reads files, so a
    /// caller may hold the repository lock when it reads the list.
    pub(crate) fn refresh_plugin_templates(&self) {
        let _one = self
            .template_refresh
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let paths = PluginPaths::new(&self.paths.data, &self.paths.private);
        let read = active(&paths);
        #[cfg(test)]
        {
            // Taken out first, so a held refresh holds only `template_refresh`.
            let hold = self
                .after_template_read
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(hold) = hold {
                hold();
            }
        }
        match read {
            Ok(list) => {
                *self
                    .plugin_templates
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = Arc::new(list)
            }
            Err(e) => log::warn!(
                "plugins: templates kept as they were: {}: {}",
                e.code,
                e.message
            ),
        }
    }

    /// The plugins' templates as last read.
    pub(crate) fn plugin_templates(&self) -> Arc<Active> {
        self.plugin_templates
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Every note template, the one list all of Connect uses: the built-ins, the person's own
    /// and skills (`templates::all` of these `records`), then the plugins'.
    pub(crate) fn note_templates(&self, records: &[Record]) -> Vec<Template> {
        let mut all = templates::all(records);
        all.extend(self.plugin_templates().notes.iter().cloned());
        all
    }
}

/// Test plugins with templates, installed into a test `Core`'s data folder.
#[cfg(test)]
pub(crate) mod testing {
    use crate::plugins::install::{self, Agreement};
    use crate::plugins::registry::PluginPaths;
    use crate::plugins::{market, testkit};
    use crate::workspace::Core;
    use serde_json::{json, Value};
    use std::path::PathBuf;

    pub(crate) fn paths(core: &Core) -> PluginPaths {
        PluginPaths::new(&core.paths.data, &core.paths.private)
    }

    /// Installs plugin `id`, named "<Id> templates", with no code and these template files, from
    /// a local marketplace of its own, agreeing to its sheet. It is on, and the list is
    /// refreshed.
    pub(crate) fn install(core: &Core, id: &str, files: &[(&str, Value)]) {
        let paths = paths(core);
        let root = publish(core, id, "1.0.0", files);
        let market = market::add(&paths, &testkit::NoGit, root.to_str().unwrap()).unwrap();
        let offer = install::offer(&paths, &market, id).unwrap();
        assert!(offer.refusal.is_none(), "{:?}", offer.refusal);
        let keys: Vec<String> = offer.sheet.iter().map(|l| l.key.clone()).collect();
        let hash = install::sheet_hash(&offer.sheet);
        let agreement = Agreement {
            keys: &keys,
            sheet_hash: &hash,
        };
        install::install(&paths, &market.name, id, agreement).unwrap();
        core.refresh_plugin_templates();
    }

    /// Writes plugin `id` at `version`, named "<Id> templates", with no code and only these
    /// template files, into its own local marketplace (`<data>/test-markets/<id>`), and answers
    /// that marketplace's folder. Publishing a newer version offers it as an update.
    pub(crate) fn publish(
        core: &Core,
        id: &str,
        version: &str,
        files: &[(&str, Value)],
    ) -> PathBuf {
        let root = core.paths.data.join("test-markets").join(id);
        let dir = root.join("plugins").join(id);
        let mut manifest = testkit::manifest(id, version);
        manifest["name"] = json!(format!("{} templates", manifest["name"].as_str().unwrap()));
        testkit::write_plain(&dir, manifest);
        testkit::write_templates(&dir, files);
        testkit::write_catalog(&root, id, &[(id, &format!("./plugins/{id}"))]);
        root
    }

    /// Turns plugin `id` on or off, then refreshes the list.
    pub(crate) fn turn(core: &Core, id: &str, on: bool) {
        install::set_enabled(&paths(core), id, on).unwrap();
        core.refresh_plugin_templates();
    }

    /// The installed copy of plugin `id`.
    pub(crate) fn installed(core: &Core, id: &str) -> PathBuf {
        paths(core).installed().join(id).join("1.0.0")
    }

    /// The `feedback` note template file: `plugin.<plugin>.feedback` once installed.
    pub(crate) fn feedback() -> Value {
        json!({"type": "note", "id": "feedback", "name": "Feedback",
            "description": "Feedback for the people in the meeting.",
            "note": {"prompt": "Write feedback for {{me}} from {{transcript}}", "sections": ["summary", "feedback"]}})
    }

    /// `plugin.people.feedback` alone: the plugin every caller test uses.
    pub(crate) fn install_feedback(core: &Core) {
        install(core, "people", &[("templates/feedback.json", feedback())]);
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{self, feedback, install, installed, turn};
    use crate::ai::fake::FakeRunner;
    use crate::plugins::install as plugin_install;
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::meetings::templates::{self, Template};
    use crate::workspace::models::*;
    use crate::workspace::{test_core, Core};
    use serde_json::{json, Value};
    use std::sync::Arc;

    fn core() -> (tempfile::TempDir, Arc<Core>) {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        (dir, core)
    }

    fn note(id: &str, name: &str) -> Value {
        json!({"type": "note", "id": id, "name": name, "note": {"prompt": format!("{name} from {{{{transcript}}}}")}})
    }

    /// A weekly plan: a schedule that reads the calendar and delivers to Today.
    fn plan() -> Value {
        json!({"type": "automation", "id": "plan", "name": "Weekly plan",
            "automation": {"trigger": {"kind": "schedule", "days": [1], "time": "08:00"},
                "read": {"calendarToday": true}, "prompt": "Plan my week.", "deliver": {"today": true}}})
    }

    async fn snapshot(core: &Arc<Core>) -> Value {
        core.request(Request {
            op: Operation::Snapshot,
            workspace_id: None,
            expected_revision: None,
            operation_id: None,
            data: json!({}),
        })
        .await
        .unwrap()["snapshot"]
            .clone()
    }

    fn ids(list: &Value) -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    }

    fn note_ids(list: &[Template]) -> Vec<String> {
        list.iter().map(|t| t.id.clone()).collect()
    }

    fn plugin_notes(core: &Core) -> Vec<String> {
        note_ids(&core.plugin_templates().notes)
    }

    fn plugin_automations(core: &Core) -> Vec<String> {
        core.plugin_templates()
            .automations
            .iter()
            .map(|t| t.id.clone())
            .collect()
    }

    fn records(core: &Core) -> Vec<Record> {
        core.repo()
            .unwrap()
            .local_records("personal", templates::KIND)
            .unwrap()
    }

    #[tokio::test]
    async fn plugin_notes_follow_the_users_own_in_order() {
        let (dir, core) = core();
        // The person's own and a skill, by name.
        let skill = dir.path().join("SKILL.md");
        std::fs::write(&skill, "---\nname: Retro\n---\nRun a retro.\n").unwrap();
        for data in [
            json!({"id": "zed", "name": "Zed recap", "prompt": "Recap {{title}}"}),
            json!({"id": "retro", "name": "Retro", "kind": "skill", "skillPath": skill.to_string_lossy()}),
        ] {
            core.request(mutation(&core, Operation::TemplateSave, data))
                .await
                .unwrap();
        }
        // Two plugins: by plugin name, then template name whatever its case, then id.
        install(
            &core,
            "people",
            &[
                ("templates/f.json", feedback()),
                ("templates/a.json", note("appraisal", "appraisal")),
            ],
        );
        install(
            &core,
            "acme",
            &[("templates/i.json", note("intro", "Intro"))],
        );
        let expected = [
            "meeting-notes",
            "short-summary",
            "formal-summary",
            "retro",
            "zed",
            "plugin.acme.intro",
            "plugin.people.appraisal",
            "plugin.people.feedback",
        ];
        assert_eq!(note_ids(&core.note_templates(&records(&core))), expected);
        let s = snapshot(&core).await;
        assert_eq!(ids(&s["noteTemplates"]), expected);
        let shown = &s["noteTemplates"][7];
        assert_eq!(
            (&shown["kind"], &shown["pluginId"], &shown["pluginName"]),
            (
                &json!("plugin"),
                &json!("people"),
                &json!("People templates")
            )
        );
        assert_eq!(
            shown["prompt"],
            "Write feedback for {{me}} from {{transcript}}"
        );
        // The built-ins and the person's own carry no plugin.
        assert!(s["noteTemplates"][0].get("pluginId").is_none());
        assert!(s["noteTemplates"][4].get("pluginName").is_none());
    }

    #[tokio::test]
    async fn a_record_never_replaces_a_plugin_template() {
        let (_dir, core) = core();
        testing::install_feedback(&core);
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "plugin.people.feedback".into(),
                kind: templates::KIND.into(),
                connection_id: None,
                workspace_id: Some("personal".into()),
                source: "local".into(),
                revision: "r".into(),
                updated_at: now(),
                data: json!({"name": "Posing", "kind": "custom", "prompt": "Not the plugin's."}),
            })
            .unwrap();
        let recs = records(&core);
        assert_eq!(recs.len(), 1);
        assert!(!note_ids(&templates::all(&recs)).contains(&"plugin.people.feedback".into()));
        let all = core.note_templates(&recs);
        let found: Vec<&Template> = all
            .iter()
            .filter(|t| t.id == "plugin.people.feedback")
            .collect();
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].name.as_str(), found[0].kind.as_str()),
            ("Feedback", "plugin")
        );
    }

    #[test]
    fn off_removed_unreadable_and_refused_plugins_offer_nothing() {
        let (_dir, core) = core();
        install(
            &core,
            "people",
            &[
                ("templates/f.json", feedback()),
                ("templates/p.json", plan()),
            ],
        );
        install(
            &core,
            "acme",
            &[("templates/i.json", note("intro", "Intro"))],
        );
        let both = ["plugin.acme.intro", "plugin.people.feedback"];
        assert_eq!(plugin_notes(&core), both);
        assert_eq!(plugin_automations(&core), ["plugin.people.plan"]);
        let only_acme = |core: &Core, what: &str| {
            assert_eq!(plugin_notes(core), ["plugin.acme.intro"], "{what}");
            assert!(plugin_automations(core).is_empty(), "{what}");
        };

        turn(&core, "people", false);
        only_acme(&core, "off");
        turn(&core, "people", true);
        assert_eq!(plugin_notes(&core), both);

        let manifest = installed(&core, "people").join("echo-plugin.json");
        let good = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(&manifest, "{").unwrap();
        core.refresh_plugin_templates();
        only_acme(&core, "broken manifest");

        let mut refused: Value = serde_json::from_str(&good).unwrap();
        refused["requires"] = json!(["threads"]);
        std::fs::write(&manifest, refused.to_string()).unwrap();
        core.refresh_plugin_templates();
        only_acme(&core, "requires threads");

        std::fs::write(&manifest, &good).unwrap();
        core.refresh_plugin_templates();
        assert_eq!(plugin_notes(&core), both);
        assert_eq!(plugin_automations(&core), ["plugin.people.plan"]);

        plugin_install::remove(&testing::paths(&core), "people", false).unwrap();
        core.refresh_plugin_templates();
        only_acme(&core, "removed");
    }

    #[test]
    fn an_unreadable_registry_keeps_the_list() {
        let (_dir, core) = core();
        install(
            &core,
            "people",
            &[
                ("templates/f.json", feedback()),
                ("templates/p.json", plan()),
            ],
        );
        let before = core.plugin_templates();
        assert_eq!(before.notes.len(), 1);
        assert_eq!(before.automations.len(), 1);
        std::fs::write(testing::paths(&core).registry(), "{").unwrap();
        core.refresh_plugin_templates();
        let after = core.plugin_templates();
        assert!(Arc::ptr_eq(&before, &after));
        assert_eq!(*before, *after);
    }

    /// Startup (design §3): a new `Core` on the same data folder has the templates of the plugins
    /// that are on before anything is started.
    #[test]
    fn core_opens_with_the_templates_of_plugins_that_are_on() {
        let (dir, core) = core();
        install(&core, "people", &[("templates/f.json", feedback())]);
        install(
            &core,
            "acme",
            &[("templates/i.json", note("intro", "Intro"))],
        );
        turn(&core, "acme", false);
        drop(core);
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        assert_eq!(plugin_notes(&core), ["plugin.people.feedback"]);
        assert!(plugin_automations(&core).is_empty());
    }

    /// Two refreshes never leave the older read in place: the first is held after it has read
    /// its files, the plugin is turned off and a second refresh starts; once the first is let
    /// go, both finish and the list is empty.
    #[test]
    fn the_last_change_wins() {
        let (_dir, core) = core();
        testing::install_feedback(&core);
        let (read_tx, read_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        *core.after_template_read.lock().unwrap() = Some(Box::new(move || {
            read_tx.send(()).unwrap();
            go_rx.recv().unwrap();
        }));
        let first = {
            let core = core.clone();
            std::thread::spawn(move || core.refresh_plugin_templates())
        };
        read_rx.recv().unwrap();
        plugin_install::set_enabled(&testing::paths(&core), "people", false).unwrap();
        let second = {
            let core = core.clone();
            std::thread::spawn(move || core.refresh_plugin_templates())
        };
        // Time for the second refresh to get as far as it can before the first is let go.
        std::thread::sleep(std::time::Duration::from_millis(200));
        go_tx.send(()).unwrap();
        first.join().unwrap();
        second.join().unwrap();
        assert!(plugin_notes(&core).is_empty());
        assert!(core.after_template_read.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn every_workspace_gets_them() {
        let (_dir, core) = core();
        install(
            &core,
            "people",
            &[
                ("templates/f.json", feedback()),
                ("templates/p.json", plan()),
            ],
        );
        core.request(mutation(
            &core,
            Operation::WorkspaceCreate,
            json!({"name": "Clients"}),
        ))
        .await
        .unwrap();
        let s = snapshot(&core).await;
        assert_ne!(s["settings"]["activeWorkspace"], "personal");
        assert!(ids(&s["noteTemplates"]).contains(&"plugin.people.feedback".into()));
        assert_eq!(ids(&s["automationTemplates"]), ["plugin.people.plan"]);
        assert_eq!(
            s["automationTemplates"][0]["pluginName"],
            "People templates"
        );
    }

    /// Updates plugin `id` to 1.1.0 with these template files, as the window's Update does.
    fn update(core: &Core, id: &str, files: &[(&str, Value)]) {
        testing::publish(core, id, "1.1.0", files);
        assert!(matches!(
            plugin_install::update(&testing::paths(core), id, None).unwrap(),
            plugin_install::Outcome::Installed(_)
        ));
        core.refresh_plugin_templates();
    }

    fn removed(core: &Core, id: &str) {
        plugin_install::remove(&testing::paths(core), id, false).unwrap();
        core.refresh_plugin_templates();
    }

    fn record_data(core: &Core, kind: &str, id: &str) -> Value {
        core.repo()
            .unwrap()
            .record(kind, id, None, Some("personal"))
            .unwrap()
            .data
    }

    /// Success criterion 3: a mail or Teams automation template saves, as the editor sends it,
    /// only once a sender is added, and the automation stays as saved after its plugin is
    /// updated, turned off and removed.
    #[tokio::test]
    async fn an_automation_from_a_plugin_template_needs_a_sender_and_stays_as_saved() {
        let (_dir, core) = core();
        let mail = json!({"type": "automation", "id": "hr", "name": "HR replies",
            "automation": {"trigger": {"kind": "event", "event": "mail_from", "keywords": ["leave"]},
                "read": {"triggerConversation": true}, "prompt": "Answer by the rules.",
                "deliver": {"today": true, "draftReply": true}}});
        let teams = json!({"type": "automation", "id": "questions", "name": "Team questions",
            "automation": {"trigger": {"kind": "event", "event": "chat_from"},
                "read": {"triggerConversation": true}, "prompt": "List the questions.",
                "deliver": {"today": true}}});
        install(
            &core,
            "people",
            &[
                ("templates/hr.json", mail.clone()),
                ("templates/q.json", teams.clone()),
            ],
        );
        let s = snapshot(&core).await;
        let mut saved = Vec::new();
        for t in s["automationTemplates"].as_array().unwrap() {
            let a = &t["automation"];
            assert_eq!(a["trigger"]["senders"], json!([]), "{t}");
            // What the editor sends from Use template, before the user adds a sender.
            let id = format!(
                "auto-{}",
                t["id"].as_str().unwrap().rsplit('.').next().unwrap()
            );
            let mut body = json!({"id": id, "name": a["name"], "enabled": true, "template": t["id"],
                "trigger": a["trigger"], "read": a["read"], "prompt": a["prompt"],
                "deliver": a["deliver"], "catchUp": a["catchUp"], "ai": {}, "capUsd": null});
            let err = core
                .request(mutation(&core, Operation::AutomationSave, body.clone()))
                .await
                .unwrap_err();
            assert_eq!(
                (err.code.as_str(), err.message.as_str()),
                (
                    "validation",
                    "Add at least one sender or domain for this trigger."
                ),
                "{id}"
            );
            // Teams messages carry names, mail carries addresses.
            let sender = if a["trigger"]["event"] == "chat_from" {
                "Ann Lee"
            } else {
                "example.com"
            };
            body["trigger"]["senders"] = json!([sender]);
            core.request(mutation(&core, Operation::AutomationSave, body))
                .await
                .unwrap();
            let data = record_data(&core, "automation", &id);
            assert_eq!(data["template"], t["id"], "{id}");
            saved.push((id, data));
        }
        assert_eq!(saved.len(), 2);
        let same = |when: &str| {
            for (id, data) in &saved {
                assert_eq!(&record_data(&core, "automation", id), data, "{id} {when}");
            }
        };

        let mut mail2 = mail;
        mail2["automation"]["prompt"] = json!("Answer by the new rules.");
        let mut teams2 = teams;
        teams2["automation"]["prompt"] = json!("List the new questions.");
        update(
            &core,
            "people",
            &[("templates/hr.json", mail2), ("templates/q.json", teams2)],
        );
        assert_eq!(
            snapshot(&core).await["automationTemplates"][0]["automation"]["prompt"],
            "Answer by the new rules."
        );
        same("after the update");
        turn(&core, "people", false);
        same("with the plugin off");
        turn(&core, "people", true);
        removed(&core, "people");
        assert_eq!(snapshot(&core).await["automationTemplates"], json!([]));
        same("after the plugin is removed");
    }

    /// Success criterion 5: Edit a copy (the window's `template_save` of a new custom template
    /// with the plugin template's text) makes a copy that stays as it was when the plugin is
    /// updated and removed.
    #[tokio::test]
    async fn a_copy_of_a_plugin_note_template_stays_as_it_was() {
        let (_dir, core) = core();
        install(&core, "people", &[("templates/f.json", feedback())]);
        let original = core
            .note_templates(&records(&core))
            .into_iter()
            .find(|t| t.id == "plugin.people.feedback")
            .unwrap();
        let answer = core
            .request(mutation(
                &core,
                Operation::TemplateSave,
                json!({"kind": "custom", "name": "Feedback (copy)", "prompt": original.prompt,
                    "sections": original.sections}),
            ))
            .await
            .unwrap();
        let copy_id = answer["id"].as_str().unwrap().to_string();
        assert!(!copy_id.starts_with("plugin."), "{copy_id}");
        let copy = record_data(&core, templates::KIND, &copy_id);
        let listed = |core: &Core| {
            core.note_templates(&records(core))
                .into_iter()
                .find(|t| t.id == copy_id)
                .map(|t| (t.kind, t.name, t.prompt))
        };
        let before = listed(&core);
        assert_eq!(
            before,
            Some((
                "custom".to_string(),
                "Feedback (copy)".to_string(),
                original.prompt.clone()
            ))
        );

        let mut v2 = feedback();
        v2["note"]["prompt"] = json!("Feedback v2 from {{transcript}}");
        update(&core, "people", &[("templates/f.json", v2)]);
        assert_eq!(
            plugin_notes(&core),
            ["plugin.people.feedback"],
            "the original took the update"
        );
        assert_eq!(record_data(&core, templates::KIND, &copy_id), copy);
        assert_eq!(listed(&core), before);

        removed(&core, "people");
        assert!(plugin_notes(&core).is_empty());
        assert_eq!(record_data(&core, templates::KIND, &copy_id), copy);
        assert_eq!(listed(&core), before);
    }

    /// `plugin-templates.json`: a plugin's note template and its automation templates of each
    /// kind (mail with a reply draft, Teams, critical, schedule, meeting summary), as a real
    /// snapshot carries them. The window's tests and the browser mock read it.
    #[tokio::test]
    async fn contract_fixtures_plugin_templates() {
        let (_dir, core) = core();
        let auto = |id: &str, name: &str, description: &str, body: Value| json!({"type": "automation", "id": id, "name": name, "description": description, "automation": body});
        install(
            &core,
            "people",
            &[
                ("templates/feedback.json", feedback()),
                (
                    "templates/hr-replies.json",
                    auto(
                        "hr-replies",
                        "HR replies",
                        "Drafts a reply to HR questions by the team's rules.",
                        json!({"trigger": {"kind": "event", "event": "mail_from", "keywords": ["leave", "holiday"]},
                            "read": {"triggerConversation": true, "mailFromSenderDays": 7},
                            "prompt": "Answer with the first rule that fits.",
                            "deliver": {"today": true, "draftReply": true}}),
                    ),
                ),
                (
                    "templates/team-questions.json",
                    auto(
                        "team-questions",
                        "Team questions",
                        "Collects questions the team asks in Teams.",
                        json!({"trigger": {"kind": "event", "event": "chat_from"},
                            "read": {"triggerConversation": true},
                            "prompt": "List the open questions.", "deliver": {"today": true}}),
                    ),
                ),
                (
                    "templates/escalations.json",
                    auto(
                        "escalations",
                        "Escalations",
                        "Tells you at once when a critical message arrives.",
                        json!({"trigger": {"kind": "event", "event": "critical"},
                            "read": {"mailFromSenderDays": 7},
                            "prompt": "Say who is waiting and on what.", "deliver": {"notify": true, "today": true}}),
                    ),
                ),
                ("templates/plan.json", plan()),
                (
                    "templates/one-on-one.json",
                    auto(
                        "one-on-one",
                        "One-on-one feedback",
                        "Makes feedback for each meeting.",
                        json!({"trigger": {"kind": "event", "event": "meeting_ready"},
                            "deliver": {"meetingSummary": "feedback"}}),
                    ),
                ),
            ],
        );
        let s = snapshot(&core).await;
        let notes: Vec<Value> = s["noteTemplates"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["kind"] == "plugin")
            .cloned()
            .collect();
        assert_eq!(ids(&json!(notes)), ["plugin.people.feedback"]);
        let autos = &s["automationTemplates"];
        assert_eq!(
            ids(autos),
            [
                "plugin.people.escalations",
                "plugin.people.hr-replies",
                "plugin.people.one-on-one",
                "plugin.people.team-questions",
                "plugin.people.plan"
            ]
        );
        assert_eq!(
            autos[2]["automation"]["deliver"]["meetingSummary"],
            "plugin.people.feedback"
        );
        crate::plugins::testkit::contract_fixture(
            "plugin-templates.json",
            &json!({"noteTemplates": notes, "automationTemplates": autos}),
        );
    }
}
