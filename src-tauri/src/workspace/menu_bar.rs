//! The count beside the menu bar icon: `Settings.menuBar` switches, the counter sources (the
//! Inbox split into critical and needs reply, and tasks due), and the display rules for the tray
//! title and tooltip.

use super::models::{now, Record, Result, WorkspaceError};
use super::repository::{record_selected, source_permitted, CHAT_LANES};
use super::{inbox, poisoned, Core};
use crate::recording::tray::{item, recorder_rows, Item, TrayState};
use crate::recording::RecorderState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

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

/// The counter sources behind the menu bar total, in registration order, and the Inbox count
/// split into critical and needs reply.
#[derive(Debug, Default)]
pub struct Sources(Vec<(String, String, Count)>, Option<inbox::Attention>);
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
    /// Records the Inbox split; the Inbox source reports its total.
    pub fn report_split(&mut self, a: inbox::Attention) {
        self.1 = Some(a);
        self.report(INBOX, Count::Known(a.total()));
    }
    /// The Inbox split, `None` while the Inbox count is Unknown.
    pub fn split(&self) -> Option<inbox::Attention> {
        match self.count(INBOX) {
            Count::Known(_) => self.1,
            Count::Unknown => None,
        }
    }
    /// A source's count; `Unknown` for an id never registered.
    pub fn count(&self, id: &str) -> Count {
        self.0
            .iter()
            .find(|(i, ..)| i == id)
            .map_or(Count::Unknown, |(.., count)| *count)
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

/// "1 task" or "N tasks".
fn tasks_word(n: u32) -> String {
    format!("{n} task{}", if n == 1 { "" } else { "s" })
}

/// The tray text: the Inbox and the tasks apart ("94 · 3 tasks", "99+" above 99) and the
/// tooltip with the Inbox split. A part that is zero (in the title), switched off or Unknown is
/// left out; nothing left, or the count switched off, shows no title.
pub fn display(sources: &Sources, s: &MenuBarSettings) -> Display {
    let none = Display {
        title: None,
        tooltip: "CodeMie Connect".into(),
    };
    if !s.show {
        return none;
    }
    let split = sources.split().filter(|_| s.is_on(INBOX));
    let tasks = match sources.count(TASKS) {
        Count::Known(n) if s.is_on(TASKS) && n > 0 => Some(n),
        _ => None,
    };
    let mut title = Vec::new();
    let mut tip = Vec::new();
    if let Some(a) = split {
        let n = a.total();
        if n > 0 {
            title.push(if n > 99 { "99+".into() } else { n.to_string() });
            tip.push(format!(
                "{n} in Inbox need you ({} critical + {} needs reply)",
                a.critical, a.reply
            ));
        } else {
            tip.push("Inbox: nothing needs you".into());
        }
    }
    if let Some(n) = tasks {
        title.push(tasks_word(n));
        tip.push(format!("{} due today or overdue", tasks_word(n)));
    }
    if tip.is_empty() {
        return none;
    }
    Display {
        title: (!title.is_empty()).then(|| title.join(" · ")),
        tooltip: tip.join(" · "),
    }
}

/// What the tray menu's count rows are drawn from: the menu bar settings, the Inbox split
/// (`None` while Unknown) and the tasks count.
#[derive(Debug, Clone, PartialEq)]
pub struct CountRows {
    pub settings: MenuBarSettings,
    pub split: Option<inbox::Attention>,
    pub tasks: Count,
}

/// The whole tray menu: the count rows (Inbox with Critical and Needs reply under it, then tasks),
/// a separator, the recorder's rows, a separator, then Open and Quit. Rows follow `show` and the
/// per-source off list; a known count shows its number, zero included, an Unknown one none.
pub fn tray_menu(rows: &CountRows, rec: &TrayState) -> Vec<Item> {
    let row = |id: &str, label: &str, n: Option<u32>| -> Item {
        let label = match n {
            Some(n) => format!("{label}  {n}"),
            None => label.to_string(),
        };
        item(id, &label, true)
    };
    let s = &rows.settings;
    let mut counts = Vec::new();
    if s.show && s.is_on(INBOX) {
        let a = rows.split;
        counts.push(row("inbox:open", "Inbox: needs you", a.map(|a| a.total())));
        counts.push(row("inbox:critical", "    Critical", a.map(|a| a.critical)));
        counts.push(row("inbox:reply", "    Needs reply", a.map(|a| a.reply)));
    }
    if s.show && s.is_on(TASKS) {
        let n = match rows.tasks {
            Count::Known(n) => Some(n),
            Count::Unknown => None,
        };
        counts.push(row("tasks:due", "Tasks due today or overdue", n));
    }
    let mut items = Vec::new();
    for group in [counts, recorder_rows(rec)] {
        if !group.is_empty() {
            items.extend(group);
            items.push(item("-", "", false));
        }
    }
    let recording = matches!(rec.recorder, RecorderState::Recording { .. });
    items.push(item("show", "Open CodeMie Connect", true));
    items.push(item(
        "quit",
        if recording {
            "Quit (saves the recording)"
        } else {
            "Quit CodeMie Connect"
        },
        true,
    ));
    items
}

/// The window's open target for the tray row `id` (`workspace:notification-open`): Inbox on
/// Critical or Needs reply, the header row on Critical while it has unseen items (no lane while
/// the count is Unknown), or Tasks with the Due filter "today". `None` for any other id.
pub fn tray_open_payload(id: &str, split: Option<inbox::Attention>) -> Option<Value> {
    let inbox = |lane: &str| json!({"route": "inbox", "lane": lane});
    Some(match id {
        "inbox:critical" => inbox("critical"),
        "inbox:reply" => inbox("reply"),
        "inbox:open" => match split {
            Some(a) if a.critical > 0 => inbox("critical"),
            Some(_) => inbox("reply"),
            None => json!({"route": "inbox"}),
        },
        "tasks:due" => json!({"route": "tasks", "due": "today"}),
        _ => return None,
    })
}

/// Open tasks due on or before `today` ("YYYY-MM-DD"), as the Tasks Due filter "today"
/// (`isDueTodayOrOverdue`, ui/workspace/tasks-model.js) keeps them; kept equal by
/// `ui/test/fixtures/tasks-due-today.json`.
pub fn due_today_or_overdue(tasks: &[Value], today: &str) -> u32 {
    tasks
        .iter()
        .filter(|t| {
            crate::workspace::tasks::is_open(t)
                && t["due"].as_str().is_some_and(|d| is_day(d) && d <= today)
        })
        .count() as u32
}

/// A "YYYY-MM-DD" day, as the Tasks Due filter's `DATE` accepts it.
fn is_day(d: &str) -> bool {
    let b = d.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

impl Core {
    /// What the tray menu's count rows show now. Settings are read first and the repository
    /// released; the counts come from the `menu_bar` mutex alone.
    pub(super) fn count_rows(&self) -> Result<CountRows> {
        let settings = self.repo()?.settings()?.menu_bar;
        let sources = self.menu_bar.lock().map_err(|_| poisoned())?;
        Ok(CountRows {
            settings,
            split: sources.split(),
            tasks: sources.count(TASKS),
        })
    }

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
            None => None,
            Some((w, c, mut records, inputs)) => {
                inbox::project_in_memory(&w, &c, &mut records, None, &inputs);
                let messages: Vec<Record> = records
                    .into_iter()
                    .filter(|m| record_selected(m, &w) && source_permitted(m, &c))
                    .collect();
                let count = inbox::attention_count(&messages, now());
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
                Some(count)
            }
        };
        {
            let mut sources = self.menu_bar.lock().map_err(|_| poisoned())?;
            match count {
                Some(a) => sources.report_split(a),
                None => sources.report(INBOX, Count::Unknown),
            }
        }
        self.menu_bar
            .lock()
            .map_err(|_| poisoned())?
            .report(TASKS, tasks);
        self.render_menu_bar()
    }

    /// Open tasks due today or overdue (workspace zone) on the list Tasks shows: the task
    /// provider's once it is chosen and read (whichever workspace is active), else Connect's own
    /// tasks of the personal workspace. Unknown while the count or the Tasks source is off.
    fn menu_bar_tasks_count(&self) -> Result<Count> {
        let r = self.repo()?;
        let s = r.settings()?;
        if !s.menu_bar.show || !s.menu_bar.is_on(TASKS) {
            return Ok(Count::Unknown);
        }
        // As Tasks shows it: the provider's list once read (a task completed or moved in Connect
        // counts as it is now), else Connect's own tasks.
        let tasks = match self.provider_tasks_shown(&r) {
            Some(tasks) => tasks,
            None => r
                .local_records("personal", crate::workspace::tasks::KIND)?
                .into_iter()
                .map(|t| t.data)
                .collect(),
        };
        drop(r);
        let zone: chrono_tz::Tz = s.time_zone.parse().unwrap_or(chrono_tz::UTC);
        let today = chrono::Utc::now()
            .with_timezone(&zone)
            .format("%Y-%m-%d")
            .to_string();
        Ok(Count::Known(due_today_or_overdue(&tasks, &today)))
    }

    /// The tray text for the current counts and the menu bar settings.
    pub(crate) fn menu_bar_display(&self) -> Result<Display> {
        let settings = self.repo()?.settings()?.menu_bar;
        let sources = self.menu_bar.lock().map_err(|_| poisoned())?;
        Ok(display(&sources, &settings))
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

    fn split(critical: u32, reply: u32) -> inbox::Attention {
        inbox::Attention { critical, reply }
    }
    /// Inbox and Tasks registered as `mod.rs` does, Inbox with `split`, Tasks with `tasks`.
    fn both(inbox: Option<inbox::Attention>, tasks: Count) -> Sources {
        let mut s = Sources::default();
        s.register(INBOX, "Inbox: needs you");
        s.register(TASKS, "Tasks due today or overdue");
        if let Some(a) = inbox {
            s.report_split(a);
        }
        s.report(TASKS, tasks);
        s
    }

    #[test]
    fn an_unknown_inbox_adds_nothing_and_shows_no_title() {
        let mut s = Sources::default();
        s.register(INBOX, "Inbox: needs you");
        assert_eq!(s.split(), None);
        assert_eq!(s.count(INBOX), Count::Unknown);
        assert_eq!(display(&s, &settings(true, &[])).title, None);
    }

    #[test]
    fn report_split_reports_the_inbox_total() {
        let s = both(Some(split(93, 1)), Count::Unknown);
        assert_eq!(s.count(INBOX), Count::Known(94));
        assert_eq!(s.split(), Some(split(93, 1)));
        assert_eq!(s.count("ghost"), Count::Unknown);
        let mut gone = s;
        gone.report(INBOX, Count::Unknown);
        assert_eq!(gone.split(), None, "no split while the Inbox is Unknown");
    }

    #[test]
    fn both_sources_on_show_inbox_and_tasks_apart() {
        let d = display(
            &both(Some(split(93, 1)), Count::Known(3)),
            &settings(true, &[]),
        );
        assert_eq!(d.title.as_deref(), Some("94 · 3 tasks"));
        assert_eq!(
            d.tooltip,
            "94 in Inbox need you (93 critical + 1 needs reply) · 3 tasks due today or overdue"
        );
    }

    #[test]
    fn tasks_off_shows_the_inbox_alone() {
        let d = display(
            &both(Some(split(93, 1)), Count::Known(3)),
            &settings(true, &[TASKS]),
        );
        assert_eq!(d.title.as_deref(), Some("94"));
        assert_eq!(
            d.tooltip,
            "94 in Inbox need you (93 critical + 1 needs reply)"
        );
    }

    #[test]
    fn above_99_reads_99_plus_and_the_tooltip_keeps_the_exact_split() {
        let d = display(
            &both(Some(split(100, 20)), Count::Known(1)),
            &settings(true, &[]),
        );
        assert_eq!(d.title.as_deref(), Some("99+ · 1 task"));
        assert_eq!(
            d.tooltip,
            "120 in Inbox need you (100 critical + 20 needs reply) · 1 task due today or overdue"
        );
        let at_99 = display(
            &both(Some(split(0, 99)), Count::Unknown),
            &settings(true, &[]),
        );
        assert_eq!(at_99.title.as_deref(), Some("99"));
    }

    #[test]
    fn an_empty_inbox_with_tasks_due_shows_the_tasks() {
        let d = display(
            &both(Some(split(0, 0)), Count::Known(3)),
            &settings(true, &[]),
        );
        assert_eq!(d.title.as_deref(), Some("3 tasks"));
        assert_eq!(
            d.tooltip,
            "Inbox: nothing needs you · 3 tasks due today or overdue"
        );
    }

    #[test]
    fn the_inbox_source_off_never_says_need_you() {
        let mut s = both(None, Count::Known(3));
        s.report(INBOX, Count::Unknown);
        let d = display(&s, &settings(true, &[INBOX]));
        assert_eq!(d.title.as_deref(), Some("3 tasks"));
        assert_eq!(d.tooltip, "3 tasks due today or overdue");
        assert!(!d.tooltip.contains("need you"));
        // Even with a count left from before it was turned off.
        let stale = display(
            &both(Some(split(2, 2)), Count::Known(3)),
            &settings(true, &[INBOX]),
        );
        assert!(!stale.tooltip.contains("need you"), "{}", stale.tooltip);
        assert_eq!(stale.title.as_deref(), Some("3 tasks"));
    }

    #[test]
    fn unknown_tasks_leave_no_tasks_part() {
        let d = display(
            &both(Some(split(1, 2)), Count::Unknown),
            &settings(true, &[]),
        );
        assert_eq!(d.title.as_deref(), Some("3"));
        assert_eq!(
            d.tooltip,
            "3 in Inbox need you (1 critical + 2 needs reply)"
        );
        assert!(!d.tooltip.contains("task"));
    }

    #[test]
    fn nothing_known_shows_no_title_and_the_default_tooltip() {
        assert_eq!(
            display(&both(None, Count::Unknown), &settings(true, &[])),
            Display {
                title: None,
                tooltip: "CodeMie Connect".into()
            }
        );
        let zero = display(
            &both(Some(split(0, 0)), Count::Known(0)),
            &settings(true, &[]),
        );
        assert_eq!(zero.title, None);
        assert_eq!(zero.tooltip, "Inbox: nothing needs you");
    }

    #[test]
    fn show_off_hides_the_count() {
        assert_eq!(
            display(
                &both(Some(split(2, 3)), Count::Known(1)),
                &settings(false, &[])
            ),
            Display {
                title: None,
                tooltip: "CodeMie Connect".into()
            }
        );
    }

    #[test]
    fn the_tooltip_says_what_the_recorder_does_before_the_count() {
        let rec = "CodeMie Connect: ● Recording · Weekly sync · since 10:02";
        let count = display(
            &both(Some(split(1, 2)), Count::Unknown),
            &settings(true, &[]),
        );
        let none = display(&both(None, Count::Unknown), &settings(true, &[]));
        let need = "3 in Inbox need you (1 critical + 2 needs reply)";
        assert_eq!(tooltip_with(&count, None), need);
        assert_eq!(tooltip_with(&none, None), "CodeMie Connect");
        assert_eq!(tooltip_with(&none, Some(rec)), rec);
        assert_eq!(tooltip_with(&count, Some(rec)), format!("{rec} · {need}"));
    }

    #[test]
    fn every_source_off_shows_no_title() {
        let off = settings(true, &[INBOX, TASKS]);
        let d = display(&both(Some(split(3, 0)), Count::Known(2)), &off);
        assert_eq!(d.title, None);
        assert_eq!(d.tooltip, "CodeMie Connect");
    }

    #[test]
    fn an_unregistered_id_left_out_changes_nothing() {
        let s = both(Some(split(3, 0)), Count::Known(2));
        assert_eq!(
            display(&s, &settings(true, &["ghost"])),
            display(&s, &settings(true, &[]))
        );
    }

    #[test]
    fn re_registering_keeps_the_count_and_unregistered_reports_are_ignored() {
        let mut s = sources(Count::Known(3), Count::Unknown);
        s.register(INBOX, "Inbox: needs you");
        s.report("ghost", Count::Known(9));
        assert_eq!(s.count(INBOX), Count::Known(3));
        assert_eq!(s.count("ghost"), Count::Unknown);
    }

    #[test]
    fn equal_inputs_give_an_equal_display() {
        let on = settings(true, &[]);
        let a = both(Some(split(3, 4)), Count::Unknown);
        assert_eq!(display(&a, &on), display(&a, &on));
        assert_ne!(
            display(&a, &on),
            display(&both(Some(split(3, 5)), Count::Unknown), &on)
        );
    }

    mod tray_rows {
        use super::*;
        use crate::recording::tray::{Item, TrayState};
        use crate::recording::{ArmBy, LiveState, RecorderState};

        fn it(id: &str, label: &str) -> Item {
            (id.into(), label.into(), true)
        }
        fn sep() -> Item {
            ("-".into(), String::new(), false)
        }
        fn rec(on: bool, recorder: RecorderState) -> TrayState {
            TrayState {
                on,
                recorder,
                in_call: false,
                title: "Weekly sync".into(),
                since: "10:02".into(),
                upcoming: Vec::new(),
            }
        }
        fn off() -> TrayState {
            rec(false, RecorderState::default())
        }
        fn rows(
            settings: MenuBarSettings,
            split: Option<inbox::Attention>,
            tasks: Count,
        ) -> CountRows {
            CountRows {
                settings,
                split,
                tasks,
            }
        }
        fn open_quit() -> [Item; 2] {
            [
                it("show", "Open CodeMie Connect"),
                it("quit", "Quit CodeMie Connect"),
            ]
        }

        #[test]
        fn both_sources_on_list_the_inbox_split_then_tasks() {
            let menu = tray_menu(
                &rows(settings(true, &[]), Some(split(93, 1)), Count::Known(3)),
                &off(),
            );
            let mut want = vec![
                it("inbox:open", "Inbox: needs you  94"),
                it("inbox:critical", "    Critical  93"),
                it("inbox:reply", "    Needs reply  1"),
                it("tasks:due", "Tasks due today or overdue  3"),
                sep(),
            ];
            want.extend(open_quit());
            assert_eq!(menu, want);
        }

        #[test]
        fn rows_follow_show_and_the_per_source_off_list() {
            let tasks_off = tray_menu(
                &rows(settings(true, &[TASKS]), Some(split(1, 2)), Count::Known(3)),
                &off(),
            );
            assert!(!tasks_off.iter().any(|i| i.0 == "tasks:due"));
            assert_eq!(tasks_off[0], it("inbox:open", "Inbox: needs you  3"));
            let inbox_off = tray_menu(
                &rows(settings(true, &[INBOX]), Some(split(1, 2)), Count::Known(3)),
                &off(),
            );
            assert!(!inbox_off.iter().any(|i| i.0.starts_with("inbox:")));
            assert_eq!(
                inbox_off[0],
                it("tasks:due", "Tasks due today or overdue  3")
            );
            let hidden = tray_menu(
                &rows(settings(false, &[]), Some(split(1, 2)), Count::Known(3)),
                &off(),
            );
            assert_eq!(
                hidden,
                open_quit().to_vec(),
                "the count off: Open and Quit alone"
            );
        }

        #[test]
        fn a_known_zero_shows_0_and_an_unknown_source_shows_no_number() {
            let zero = tray_menu(
                &rows(settings(true, &[]), Some(split(0, 0)), Count::Known(0)),
                &off(),
            );
            assert_eq!(zero[0], it("inbox:open", "Inbox: needs you  0"));
            assert_eq!(zero[1], it("inbox:critical", "    Critical  0"));
            assert_eq!(zero[2], it("inbox:reply", "    Needs reply  0"));
            assert_eq!(zero[3], it("tasks:due", "Tasks due today or overdue  0"));
            let unknown = tray_menu(&rows(settings(true, &[]), None, Count::Unknown), &off());
            assert_eq!(
                unknown[..4],
                [
                    it("inbox:open", "Inbox: needs you"),
                    it("inbox:critical", "    Critical"),
                    it("inbox:reply", "    Needs reply"),
                    it("tasks:due", "Tasks due today or overdue"),
                ]
            );
            assert!(!unknown.iter().any(|i| i.1.ends_with(" 0")), "never 0");
        }

        #[test]
        fn recorder_rows_sit_between_the_counts_and_open_quit() {
            let recording = RecorderState::Recording {
                stamp: "2026-12-11_100200".into(),
                meeting_id: "ev-0".into(),
                since: 1_765_447_320,
                live: LiveState::Live,
                by: ArmBy::Record,
            };
            let menu = tray_menu(
                &rows(settings(true, &[INBOX]), None, Count::Known(2)),
                &rec(true, recording),
            );
            assert_eq!(
                menu,
                vec![
                    it("tasks:due", "Tasks due today or overdue  2"),
                    sep(),
                    (
                        "status".into(),
                        "● Recording · Weekly sync · since 10:02".into(),
                        false
                    ),
                    it("rec:stop", "Stop recording"),
                    sep(),
                    it("show", "Open CodeMie Connect"),
                    it("quit", "Quit (saves the recording)"),
                ]
            );
            // No count rows: the recorder's rows lead, with one separator before Open.
            let idle = tray_menu(
                &rows(settings(false, &[]), None, Count::Unknown),
                &rec(true, RecorderState::default()),
            );
            assert_eq!(idle[0].0, "rec:record_any");
            assert_eq!(idle.iter().filter(|i| i.0 == "-").count(), 1);
        }

        #[test]
        fn count_rows_with_only_different_counts_compare_unequal() {
            let a = rows(settings(true, &[]), Some(split(1, 2)), Count::Known(3));
            assert_eq!(a, a.clone());
            assert_ne!(
                a,
                rows(settings(true, &[]), Some(split(1, 3)), Count::Known(3))
            );
            assert_ne!(
                a,
                rows(settings(true, &[]), Some(split(1, 2)), Count::Known(4))
            );
            assert_ne!(a, rows(settings(true, &[]), None, Count::Known(3)));
        }
    }

    #[test]
    fn tray_open_payload_names_the_lane_or_the_due_filter() {
        let a = Some(split(2, 3));
        assert_eq!(
            tray_open_payload("inbox:critical", a),
            Some(json!({"route": "inbox", "lane": "critical"}))
        );
        assert_eq!(
            tray_open_payload("inbox:reply", a),
            Some(json!({"route": "inbox", "lane": "reply"}))
        );
        assert_eq!(
            tray_open_payload("inbox:open", a),
            Some(json!({"route": "inbox", "lane": "critical"})),
            "Critical while it has unseen items"
        );
        assert_eq!(
            tray_open_payload("inbox:open", Some(split(0, 3))),
            Some(json!({"route": "inbox", "lane": "reply"}))
        );
        assert_eq!(
            tray_open_payload("inbox:open", None),
            Some(json!({"route": "inbox"})),
            "Unknown: the Inbox, no lane"
        );
        assert_eq!(
            tray_open_payload("tasks:due", None),
            Some(json!({"route": "tasks", "due": "today"}))
        );
        for other in ["show", "quit", "rec:stop", "inbox:", "tasks:other"] {
            assert_eq!(tray_open_payload(other, a), None, "{other}");
        }
    }

    #[test]
    fn due_today_or_overdue_matches_the_shared_fixture() {
        let doc: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../ui/test/fixtures/tasks-due-today.json"
        )))
        .unwrap();
        let tasks = doc["tasks"].as_array().unwrap();
        let today = doc["today"].as_str().unwrap();
        assert_eq!(
            due_today_or_overdue(tasks, today),
            doc["expectedIds"].as_array().unwrap().len() as u32
        );
        let each: Vec<&str> = tasks
            .iter()
            .filter(|t| due_today_or_overdue(std::slice::from_ref(*t), today) == 1)
            .map(|t| t["id"].as_str().unwrap())
            .collect();
        let want: Vec<&str> = doc["expectedIds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(each, want);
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
            core.menu_bar.lock().unwrap().split(),
            Some(inbox::Attention {
                critical: 1,
                reply: 2
            })
        );
        assert_eq!(
            core.menu_bar_display().unwrap(),
            Display {
                title: Some("3".into()),
                tooltip: "3 in Inbox need you (1 critical + 2 needs reply)".into()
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

    /// Connect's own tasks (the task list is not the provider): due yesterday, today, tomorrow,
    /// never, an empty due, and one done yesterday.
    fn local_tasks(core: &crate::workspace::Core) {
        let zone: chrono_tz::Tz = core
            .repo()
            .unwrap()
            .settings()
            .unwrap()
            .time_zone
            .parse()
            .unwrap_or(chrono_tz::UTC);
        let today = chrono::Utc::now().with_timezone(&zone).date_naive();
        let day = |d: i64| {
            (today + chrono::Duration::days(d))
                .format("%Y-%m-%d")
                .to_string()
        };
        let mut r = core.repo().unwrap();
        for (id, body) in [
            (
                "a",
                json!({"text": "Yesterday", "status": "todo", "due": day(-1)}),
            ),
            (
                "b",
                json!({"text": "Today", "status": "doing", "due": day(0)}),
            ),
            (
                "c",
                json!({"text": "Tomorrow", "status": "todo", "due": day(1)}),
            ),
            ("d", json!({"text": "Undated", "status": "todo"})),
            (
                "e",
                json!({"text": "Empty due", "status": "todo", "due": ""}),
            ),
            (
                "f",
                json!({"text": "Paid", "status": "done", "due": day(-1)}),
            ),
        ] {
            r.put_record(&Record {
                id: id.into(),
                kind: crate::workspace::tasks::KIND.into(),
                connection_id: Some(String::new()),
                workspace_id: Some("personal".into()),
                source: "local".into(),
                revision: "1".into(),
                updated_at: 1,
                data: body,
            })
            .unwrap();
        }
    }

    #[test]
    fn tasks_source_counts_connect_tasks_when_no_provider_is_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        local_tasks(&core);
        core.recount_menu_bar().unwrap();
        assert_eq!(
            tasks_count(&core),
            Count::Known(2),
            "future, undated, empty-due and done tasks are left out"
        );
    }

    #[test]
    fn due_today_or_overdue_needs_a_date() {
        let tasks = [
            json!({"status": "todo", "due": ""}),
            json!({"status": "todo", "due": "soon"}),
            json!({"status": "todo", "due": "2026-12-01"}),
        ];
        assert_eq!(due_today_or_overdue(&tasks, "2026-12-22"), 1);
    }

    #[test]
    fn tasks_source_counts_connect_tasks_while_the_chosen_provider_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        local_tasks(&core);
        {
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.meetings.task_list = "provider".into();
            r.settings_update(&s).unwrap();
        }
        core.recount_menu_bar().unwrap();
        assert_eq!(
            tasks_count(&core),
            Count::Known(2),
            "Tasks shows Connect's own tasks until the provider is read"
        );
    }

    #[test]
    fn tasks_source_without_tasks_counts_none() {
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
        assert_eq!(tasks_count(&core), Count::Known(0));
        assert_eq!(inbox_count(&core), Count::Known(1));
        let title = core.menu_bar_display().unwrap().title;
        assert_eq!(title.as_deref(), Some("1"), "the Inbox's alone");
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
