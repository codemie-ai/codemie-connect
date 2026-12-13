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
}
