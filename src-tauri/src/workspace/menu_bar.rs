//! The count beside the menu bar icon: `Settings.menuBar` switches, the counter sources summed
//! into one total, and the display rules for the tray title and tooltip.

use super::models::{now, Record, Result, WorkspaceError};
use super::repository::{record_selected, source_permitted, CHAT_LANES};
use super::{inbox, poisoned, Core};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The id the tray icon is built with (`setup_tray`), so the recount can find it.
pub const TRAY_ID: &str = "main";
/// A recount slower than this is logged.
const SLOW_MS: u128 = 250;

/// Settings › General › Menu bar: whether the count shows at all, and which sources are off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MenuBarSettings {
    pub show: bool,
    /// Source ids left out of the total; an id no source registers is ignored.
    pub off: Vec<String>,
}
impl Default for MenuBarSettings {
    fn default() -> Self {
        Self {
            show: true,
            off: Vec::new(),
        }
    }
}
impl MenuBarSettings {
    /// Applies a `settings_update` `menuBar` object; a refused value changes nothing.
    pub fn apply(&mut self, data: &Value) -> Result<()> {
        let invalid = |message: &str| WorkspaceError::new("validation", message);
        let fields = data
            .as_object()
            .ok_or_else(|| invalid("Send the menu bar settings as an object."))?;
        let mut next = self.clone();
        if let Some(v) = fields.get("show") {
            next.show = v
                .as_bool()
                .ok_or_else(|| invalid("Turn the menu bar count on or off."))?;
        }
        if let Some(v) = fields.get("off") {
            next.off = v
                .as_array()
                .and_then(|ids| {
                    ids.iter()
                        .map(|id| id.as_str().map(String::from))
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or_else(|| invalid("List the menu bar sources to leave out by id."))?;
        }
        *self = next;
        Ok(())
    }
    pub fn is_on(&self, id: &str) -> bool {
        !self.off.iter().any(|o| o == id)
    }
}

/// The Inbox source: its "needs you" count, as the Inbox list shows it.
pub const INBOX: &str = "inbox";

/// The tasks source: the task provider's open tasks due today or overdue.
pub const TASKS: &str = "tasks";

/// A source's count; `Unknown` (no account yet, a failed read) adds nothing to the total.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Count {
    Unknown,
    Known(u32),
}

/// The counter sources behind the menu bar total, in registration order.
#[derive(Debug, Default)]
pub struct Sources(Vec<(String, String, Count)>);
impl Sources {
    /// Adds a source that starts `Unknown`; registering an id again changes nothing.
    pub fn register(&mut self, id: &str, label: &str) {
        if !self.0.iter().any(|(i, ..)| i == id) {
            self.0.push((id.into(), label.into(), Count::Unknown));
        }
    }
    /// Records a source's count; an id never registered is ignored.
    pub fn report(&mut self, id: &str, count: Count) {
        if let Some(source) = self.0.iter_mut().find(|(i, ..)| i == id) {
            source.2 = count;
        }
    }
    /// The sum of the known counts of the sources that are on.
    pub fn total(&self, s: &MenuBarSettings) -> u32 {
        self.0
            .iter()
            .filter(|(id, ..)| s.is_on(id))
            .map(|(.., count)| match count {
                Count::Known(n) => *n,
                Count::Unknown => 0,
            })
            .sum()
    }
}

/// What the tray shows: the text beside the icon (none hides it) and the tooltip.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub title: Option<String>,
    pub tooltip: String,
}

/// The tooltip with what the recorder is doing first (`recording::tray::tray_tooltip`):
/// "CodeMie Connect: ● Recording · Weekly sync · since 10:02 · 3 need you".
pub fn tooltip_with(d: &Display, recording: Option<&str>) -> String {
    match (recording, &d.title) {
        (None, _) => d.tooltip.clone(),
        (Some(r), None) => r.to_string(),
        (Some(r), Some(_)) => format!("{r} · {}", d.tooltip),
    }
}

/// The tray text for `total`: nothing at zero or with the count switched off, "99+" above 99.
pub fn display(total: u32, s: &MenuBarSettings) -> Display {
    if !s.show || total == 0 {
        return Display {
            title: None,
            tooltip: "CodeMie Connect".into(),
        };
    }
    Display {
        title: Some(if total > 99 {
            "99+".into()
        } else {
            total.to_string()
        }),
        tooltip: format!("{total} need you"),
    }
}

impl Core {
    /// Counts the active workspace's Inbox "needs you" messages from the stored records (not
    /// the snapshot) and updates the tray. Unknown while no account is shown, and while the count
    /// or its Inbox source is off: then no mail is read (turning it on emits a change, which
    /// recounts).
    pub(crate) fn recount_menu_bar(&self) -> Result<()> {
        let started = std::time::Instant::now();
        let work = {
            let r = self.repo()?;
            let wanted = {
                let s = r.settings()?.menu_bar;
                s.show && s.is_on(INBOX)
            };
            let scope = r.snapshot_scope()?;
            match scope.visible {
                Some(_) if !wanted => None,
                None => None,
                Some(c) => {
                    let w = scope.active;
                    let mut records = r.provider_records(&c.id, "message")?;
                    records.extend(r.workspace_decisions(&c.id, &w.id)?);
                    if let Ok(lanes) = r.record("catalog", CHAT_LANES, Some(&c.id), None) {
                        records.push(lanes);
                    } else if let Ok(chats) = r.record("catalog", "chats", Some(&c.id), None) {
                        records.push(chats);
                    }
                    let inputs =
                        inbox::load_inputs(&r, &w, &c, inbox::has_channel_messages_in(&records))?;
                    Some((w, c, records, inputs))
                }
            }
        };
        let tasks = self.menu_bar_tasks_count()?;
        let count = match work {
            None => Count::Unknown,
            Some((w, c, mut records, inputs)) => {
                inbox::project_in_memory(&w, &c, &mut records, None, &inputs);
                let messages: Vec<Record> = records
                    .into_iter()
                    .filter(|m| record_selected(m, &w) && source_permitted(m, &c))
                    .collect();
                let count = inbox::attention_count(&messages, now()).total();
                let ms = started.elapsed().as_millis();
                let first = self
                    .menu_bar_shown
                    .lock()
                    .map_err(|_| poisoned())?
                    .is_none();
                if first || ms > SLOW_MS {
                    eprintln!(
                        "menu bar: recount took {ms} ms over {} messages",
                        messages.len()
                    );
                }
                Count::Known(count)
            }
        };
        self.menu_bar
            .lock()
            .map_err(|_| poisoned())?
            .report(INBOX, count);
        self.menu_bar
            .lock()
            .map_err(|_| poisoned())?
            .report(TASKS, tasks);
        self.render_menu_bar()
    }

    /// The task provider's open tasks due today or overdue (workspace zone), while its list is
    /// chosen and read (whichever workspace is active) and the count and the Tasks source are on.
    /// Unknown otherwise.
    fn menu_bar_tasks_count(&self) -> Result<Count> {
        let r = self.repo()?;
        let s = r.settings()?;
        if !s.menu_bar.show || !s.menu_bar.is_on(TASKS) {
            return Ok(Count::Unknown);
        }
        // As Today shows it: a task completed or moved in Connect counts as it is now.
        let Some(tasks) = self.provider_tasks_shown(&r) else {
            return Ok(Count::Unknown);
        };
        drop(r);
        let zone: chrono_tz::Tz = s.time_zone.parse().unwrap_or(chrono_tz::UTC);
        let today = chrono::Utc::now()
            .with_timezone(&zone)
            .format("%Y-%m-%d")
            .to_string();
        let due = tasks
            .iter()
            .filter(|t| {
                crate::workspace::tasks::is_open(t)
                    && t["due"].as_str().is_some_and(|d| d <= today.as_str())
            })
            .count();
        Ok(Count::Known(due as u32))
    }

    /// The tray text for the current total and the menu bar settings.
    pub(crate) fn menu_bar_display(&self) -> Result<Display> {
        let settings = self.repo()?.settings()?.menu_bar;
        let total = self
            .menu_bar
            .lock()
            .map_err(|_| poisoned())?
            .total(&settings);
        Ok(display(total, &settings))
    }

    /// Puts the total on the tray, only when the text changed since the tray last took it. Text
    /// the tray did not take (not built yet, a failed set) is not remembered, so the next round
    /// tries again. The tooltip says what the recorder is doing first. The recount and the
    /// recorder's tray thread both draw here, so the text is read inside `menu_bar_shown`: the
    /// last to draw has read the newest state. Nothing waits on `menu_bar_shown` while holding
    /// the repository, the count or `tray_tip`.
    pub(super) fn render_menu_bar(&self) -> Result<()> {
        let mut shown = self.menu_bar_shown.lock().map_err(|_| poisoned())?;
        let mut next = self.menu_bar_display()?;
        let recording = self
            .recorder
            .tray_tip
            .lock()
            .map_err(|_| poisoned())?
            .clone();
        next.tooltip = tooltip_with(&next, recording.as_deref());
        if shown.as_ref() == Some(&next) {
            return Ok(());
        }
        let Some(tray) = self.app.as_ref().and_then(|a| a.tray_by_id(TRAY_ID)) else {
            return Ok(());
        };
        let titled = tray.set_title(next.title.as_deref()).is_ok();
        if tray.set_tooltip(Some(next.tooltip.as_str())).is_ok() && titled {
            *shown = Some(next);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::models::*;
    use crate::workspace::test_core;
    use serde_json::{json, Value};
    use std::sync::Arc;

    fn core(dir: &std::path::Path) -> Arc<crate::workspace::Core> {
        test_core(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        )
    }

    #[tokio::test]
    async fn settings_update_persists_the_menu_bar_source_switches() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let req = mutation(
            &core,
            Operation::SettingsUpdate,
            json!({"menuBar": {"off": ["inbox"]}}),
        );
        core.request(req).await.unwrap();
        let s = core.repo().unwrap().settings().unwrap();
        assert_eq!(s.menu_bar.off, vec!["inbox".to_string()]);
        assert!(s.menu_bar.show);
        assert!(!s.menu_bar.is_on("inbox"));
    }

    #[tokio::test]
    async fn settings_update_persists_the_menu_bar_show_switch() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let req = mutation(
            &core,
            Operation::SettingsUpdate,
            json!({"menuBar": {"show": false}}),
        );
        core.request(req).await.unwrap();
        assert!(!core.repo().unwrap().settings().unwrap().menu_bar.show);
    }

    #[test]
    fn settings_stored_before_the_menu_bar_existed_read_as_on() {
        let old: Settings = serde_json::from_str(r#"{"syncDays":7,"theme":"dark"}"#).unwrap();
        assert_eq!(old.menu_bar, MenuBarSettings::default());
        assert!(old.menu_bar.show);
        assert!(old.menu_bar.off.is_empty());
        assert!(old.menu_bar.is_on("inbox"));
    }

    #[tokio::test]
    async fn settings_update_refuses_a_bad_menu_bar_value_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        for bad in [
            json!({"theme": "dark", "menuBar": {"show": "x"}}),
            json!({"theme": "dark", "menuBar": {"off": "inbox"}}),
            json!({"theme": "dark", "menuBar": {"off": [1]}}),
            json!({"theme": "dark", "menuBar": "on"}),
        ] {
            let req = mutation(&core, Operation::SettingsUpdate, bad);
            assert_eq!(core.request(req).await.unwrap_err().code, "validation");
        }
        let s = core.repo().unwrap().settings().unwrap();
        assert_eq!(s.theme, "system", "a refused update changes nothing");
        assert_eq!(s.menu_bar, MenuBarSettings::default());
    }

    fn settings(show: bool, off: &[&str]) -> MenuBarSettings {
        MenuBarSettings {
            show,
            off: off.iter().map(|s| s.to_string()).collect(),
        }
    }
    fn sources(inbox: Count, test: Count) -> Sources {
        let mut s = Sources::default();
        s.register(INBOX, "Inbox: needs you");
        s.register("test", "Test source");
        s.report(INBOX, inbox);
        s.report("test", test);
        s
    }

    #[test]
    fn the_total_sums_the_sources_that_are_on() {
        let s = sources(Count::Known(3), Count::Known(2));
        assert_eq!(s.total(&settings(true, &[])), 5);
        assert_eq!(s.total(&settings(true, &["test"])), 3);
    }

    #[test]
    fn an_unknown_inbox_adds_nothing_and_shows_no_title() {
        let mut s = Sources::default();
        s.register(INBOX, "Inbox: needs you");
        assert_eq!(s.total(&settings(true, &[])), 0);
        assert_eq!(display(0, &settings(true, &[])).title, None);
    }

    #[test]
    fn zero_shows_no_title_and_the_default_tooltip() {
        assert_eq!(
            display(0, &settings(true, &[])),
            Display {
                title: None,
                tooltip: "CodeMie Connect".into()
            }
        );
    }

    #[test]
    fn above_99_reads_99_plus_and_the_tooltip_keeps_the_exact_count() {
        let d = display(142, &settings(true, &[]));
        assert_eq!(d.title.as_deref(), Some("99+"));
        assert_eq!(d.tooltip, "142 need you");
        assert_eq!(
            display(99, &settings(true, &[])).title.as_deref(),
            Some("99")
        );
    }

    #[test]
    fn show_off_hides_the_count() {
        assert_eq!(
            display(5, &settings(false, &[])),
            Display {
                title: None,
                tooltip: "CodeMie Connect".into()
            }
        );
    }

    #[test]
    fn the_tooltip_says_what_the_recorder_does_before_the_count() {
        let rec = "CodeMie Connect: ● Recording · Weekly sync · since 10:02";
        let count = display(3, &settings(true, &[]));
        let none = display(0, &settings(true, &[]));
        assert_eq!(tooltip_with(&count, None), "3 need you");
        assert_eq!(tooltip_with(&none, None), "CodeMie Connect");
        assert_eq!(tooltip_with(&none, Some(rec)), rec);
        assert_eq!(
            tooltip_with(&count, Some(rec)),
            format!("{rec} · 3 need you")
        );
    }

    #[test]
    fn every_source_off_shows_no_title() {
        let off = settings(true, &[INBOX, "test"]);
        let s = sources(Count::Known(3), Count::Known(2));
        assert_eq!(display(s.total(&off), &off).title, None);
    }

    #[test]
    fn an_unregistered_id_left_out_changes_nothing() {
        let s = sources(Count::Known(3), Count::Known(2));
        assert_eq!(s.total(&settings(true, &["ghost"])), 5);
    }

    #[test]
    fn re_registering_keeps_the_count_and_unregistered_reports_are_ignored() {
        let mut s = sources(Count::Known(3), Count::Unknown);
        s.register(INBOX, "Inbox: needs you");
        s.report("ghost", Count::Known(9));
        assert_eq!(s.total(&settings(true, &[])), 3);
    }

    #[test]
    fn equal_inputs_give_an_equal_display() {
        let on = settings(true, &[]);
        assert_eq!(display(7, &on), display(7, &on));
        assert_ne!(display(7, &on), display(8, &on));
    }

    const ACCT: &str = "acct-menu-bar";

    /// The signed-in account, bound to `personal` with every source, reading `enabled`.
    fn connect(core: &crate::workspace::Core, enabled: &[&str]) {
        let mut r = core.repo().unwrap();
        r.save_connection(&Connection {
            id: ACCT.into(),
            account_key: ACCT.into(),
            display_name: "Taylor Morgan".into(),
            email: "taylor@example.test".into(),
            user_id: "me-1".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into(), "Chat.Read".into()],
            enabled: enabled.iter().map(|s| s.to_string()).collect(),
            status: "connected".into(),
            ..Default::default()
        })
        .unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some(ACCT.into());
        r.settings_update(&s).unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.connection_id = Some(ACCT.into());
        w.sources = json!({"all": true});
        r.save_workspace(&w).unwrap();
    }
    /// A synced message, put in `lane` by the user's own decision.
    fn message(core: &crate::workspace::Core, id: &str, source: &str, lane: &str, data: Value) {
        let mut r = core.repo().unwrap();
        let mut body = json!({"title": "Hello", "text": "Hello", "at": 100, "isMine": false});
        for (k, v) in data.as_object().unwrap() {
            body[k] = v.clone();
        }
        r.put_record(&Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some(ACCT.into()),
            workspace_id: None,
            source: source.into(),
            revision: "1".into(),
            updated_at: 1,
            data: body,
        })
        .unwrap();
        r.put_record(&Record {
            id: id.into(),
            kind: "decision".into(),
            connection_id: Some(ACCT.into()),
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "1".into(),
            updated_at: 1,
            data: json!({"lane": lane}),
        })
        .unwrap();
    }
    fn inbox_count(core: &crate::workspace::Core) -> Count {
        let sources = core.menu_bar.lock().unwrap();
        sources.0.iter().find(|(id, ..)| id == INBOX).unwrap().2
    }

    #[test]
    fn recount_counts_the_active_workspace_inbox() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        connect(&core, &["mail", "chats"]);
        message(
            &core,
            "m-reply",
            "mail:inbox",
            "reply",
            json!({"channel": "mail"}),
        );
        message(
            &core,
            "m-chat",
            "chat:c-1",
            "reply",
            json!({"channel": "chat", "conversationId": "c-1"}),
        );
        message(
            &core,
            "m-critical",
            "mail:inbox",
            "critical",
            json!({"channel": "mail"}),
        );
        message(
            &core,
            "m-fyi",
            "mail:inbox",
            "fyi",
            json!({"channel": "mail"}),
        );
        core.recount_menu_bar().unwrap();
        assert_eq!(inbox_count(&core), Count::Known(3));
        assert_eq!(
            core.menu_bar_display().unwrap(),
            Display {
                title: Some("3".into()),
                tooltip: "3 need you".into()
            }
        );
    }

    #[test]
    fn recount_reads_no_mail_while_the_count_or_its_inbox_source_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        connect(&core, &["mail"]);
        message(
            &core,
            "m-reply",
            "mail:inbox",
            "reply",
            json!({"channel": "mail"}),
        );
        let set = |show: bool, off: &[&str]| {
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.menu_bar = settings(show, off);
            r.settings_update(&s).unwrap();
        };
        set(false, &[]);
        core.recount_menu_bar().unwrap();
        assert_eq!(inbox_count(&core), Count::Unknown, "the count is off");
        set(true, &[INBOX]);
        core.recount_menu_bar().unwrap();
        assert_eq!(
            inbox_count(&core),
            Count::Unknown,
            "the Inbox source is off"
        );
        set(true, &[]);
        core.recount_menu_bar().unwrap();
        assert_eq!(
            inbox_count(&core),
            Count::Known(1),
            "on again, counted again"
        );
    }

    #[test]
    fn recount_leaves_out_a_source_the_account_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        connect(&core, &["mail"]);
        message(
            &core,
            "m-reply",
            "mail:inbox",
            "reply",
            json!({"channel": "mail"}),
        );
        message(
            &core,
            "m-chat",
            "chat:c-1",
            "reply",
            json!({"channel": "chat", "conversationId": "c-1"}),
        );
        core.recount_menu_bar().unwrap();
        assert_eq!(inbox_count(&core), Count::Known(1), "chats are off");
    }

    fn tasks_count(core: &crate::workspace::Core) -> Count {
        let sources = core.menu_bar.lock().unwrap();
        sources.0.iter().find(|(id, ..)| id == TASKS).unwrap().2
    }

    /// Chooses the provider and applies one good read of tasks due yesterday, today, tomorrow
    /// and never, and one done yesterday.
    fn read_provider_tasks(core: &Arc<crate::workspace::Core>) {
        use crate::workspace::task_provider::tests::{read, Fake};
        core.set_plugin_caller(Fake::new("todo"));
        let zone: chrono_tz::Tz = {
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.meetings.task_list = "provider".into();
            r.settings_update(&s).unwrap();
            s.time_zone.parse().unwrap_or(chrono_tz::UTC)
        };
        let today = chrono::Utc::now().with_timezone(&zone).date_naive();
        let day = |d: i64| {
            (today + chrono::Duration::days(d))
                .format("%Y-%m-%d")
                .to_string()
        };
        let list = json!([
            {"id": "a", "text": "Yesterday", "due": day(-1)},
            {"id": "b", "text": "Today", "due": day(0)},
            {"id": "c", "text": "Tomorrow", "due": day(1)},
            {"id": "d", "text": "Undated"},
            {"id": "e", "text": "Paid", "due": day(-1), "done": true, "completedAt": "2026-12-17T10:00:00Z"},
        ]);
        read(core, 0, now(), Ok(list));
    }

    #[test]
    fn tasks_source_counts_due_or_overdue_provider_tasks() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        read_provider_tasks(&core);
        core.recount_menu_bar().unwrap();
        assert_eq!(
            tasks_count(&core),
            Count::Known(2),
            "future, undated and done tasks are left out"
        );
    }

    #[test]
    fn tasks_source_counts_provider_tasks_with_another_workspace_active() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        {
            let mut r = core.repo().unwrap();
            let mut work = r.workspace("personal").unwrap();
            work.id = "work".into();
            work.name = "Work".into();
            work.is_default = false;
            r.save_workspace(&work).unwrap();
            let mut s = r.settings().unwrap();
            s.active_workspace = "work".into();
            r.settings_update(&s).unwrap();
        }
        read_provider_tasks(&core);
        assert_eq!(core.provider_tasks(), None, "not in use outside personal");
        core.recount_menu_bar().unwrap();
        assert_eq!(
            tasks_count(&core),
            Count::Known(2),
            "the personal provider list counts whatever workspace is active"
        );
    }

    #[test]
    fn tasks_source_unknown_without_provider() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        connect(&core, &["mail"]);
        message(
            &core,
            "m-reply",
            "mail:inbox",
            "reply",
            json!({"channel": "mail"}),
        );
        core.recount_menu_bar().unwrap();
        assert_eq!(tasks_count(&core), Count::Unknown);
        assert_eq!(inbox_count(&core), Count::Known(1));
        let total = core.menu_bar.lock().unwrap().total(&settings(true, &[]));
        assert_eq!(total, 1, "the total is the Inbox's alone");
    }

    #[test]
    fn tasks_source_off_reports_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        read_provider_tasks(&core);
        let set = |show: bool, off: &[&str]| {
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.menu_bar = settings(show, off);
            r.settings_update(&s).unwrap();
        };
        set(true, &[TASKS]);
        core.recount_menu_bar().unwrap();
        assert_eq!(tasks_count(&core), Count::Unknown, "the source is off");
        set(false, &[]);
        core.recount_menu_bar().unwrap();
        assert_eq!(tasks_count(&core), Count::Unknown, "the count is off");
        set(true, &[]);
        core.recount_menu_bar().unwrap();
        assert_eq!(tasks_count(&core), Count::Known(2));
    }

    #[test]
    fn a_render_that_reaches_no_tray_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        connect(&core, &["mail", "chats"]);
        message(
            &core,
            "m-reply",
            "mail:inbox",
            "reply",
            json!({"channel": "mail"}),
        );
        core.recount_menu_bar().unwrap();
        assert_eq!(
            *core.menu_bar_shown.lock().unwrap(),
            None,
            "text the tray never took is not cached, so the next round draws it"
        );
    }

    #[tokio::test]
    async fn the_background_round_recounts_after_a_change() {
        use std::sync::atomic::Ordering::SeqCst;
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        connect(&core, &["mail", "chats"]);
        message(
            &core,
            "m-1",
            "mail:inbox",
            "reply",
            json!({"channel": "mail"}),
        );
        // Tick 1 is off every periodic round, so only the dirty flag can trigger a recount.
        let round = |core: &Arc<crate::workspace::Core>| {
            let (mut last_sync, mut ticks) = (now(), 1);
            core.background_round(&mut last_sync, &mut ticks);
        };
        round(&core);
        assert_eq!(
            inbox_count(&core),
            Count::Known(1),
            "the first round counts"
        );
        assert!(
            !core.menu_bar_dirty.load(SeqCst),
            "the round consumes the flag"
        );

        message(
            &core,
            "m-2",
            "mail:inbox",
            "reply",
            json!({"channel": "mail"}),
        );
        round(&core);
        assert_eq!(inbox_count(&core), Count::Known(1), "no change, no recount");

        core.emit("workspace:changed");
        round(&core);
        assert_eq!(inbox_count(&core), Count::Known(2));
        assert!(!core.menu_bar_dirty.load(SeqCst));

        let req = mutation(
            &core,
            Operation::SettingsUpdate,
            json!({"menuBar": {"show": false}}),
        );
        core.request(req).await.unwrap();
        assert!(
            core.menu_bar_dirty.load(SeqCst),
            "a settings change marks it"
        );
        round(&core);
        assert!(!core.menu_bar_dirty.load(SeqCst));
        assert_eq!(core.menu_bar_display().unwrap().title, None);
    }

    #[test]
    fn recount_without_an_account_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        core.recount_menu_bar().unwrap();
        assert_eq!(inbox_count(&core), Count::Unknown);
        assert_eq!(core.menu_bar_display().unwrap().title, None);
    }

    #[test]
    fn emit_changed_marks_the_menu_bar_dirty() {
        use std::sync::atomic::Ordering::SeqCst;
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        assert!(core.menu_bar_dirty.load(SeqCst), "the first round counts");
        core.menu_bar_dirty.store(false, SeqCst);
        core.emit("workspace:quit-request");
        assert!(!core.menu_bar_dirty.load(SeqCst));
        core.emit("workspace:changed");
        assert!(core.menu_bar_dirty.load(SeqCst));
    }
}
