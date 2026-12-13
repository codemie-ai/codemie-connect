//! The count beside the menu bar icon: `Settings.menuBar` switches, the counter sources summed
//! into one total, and the display rules for the tray title and tooltip.

use super::models::{Result, WorkspaceError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::models::*;
    use crate::workspace::test_core;
    use serde_json::json;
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
}
