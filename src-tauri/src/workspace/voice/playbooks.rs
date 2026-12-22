//! `playbooks` (read-only): the plugin playbooks the rule editor's picker offers, grouped by
//! plugin. Only plugins with at least one on, non-private layer are listed, at most
//! [`MAX_ENTRIES`] entries in all, display fields only. The catalogue is for display and
//! selection: a run uses the answer's own values.
//!
//! Core caches each plugin's listing ([`CachedPlaybooks`]) and serves it cache-first. A read
//! with `opened: true` (the picker opened) asks again when the cached listing is older than
//! [`FRESH`]; a plugin reload forgets the cache. Each listing call has its own deadline,
//! [`LISTING_DEADLINE`], so opening the picker never holds a reply's gather for long.
use super::super::models::{Request, Result};
use super::super::reply_context::validate::PlaybookItem;
use super::super::Core;
use super::layers::{read_layers, LayerKey};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// The most entries the answer holds, over all plugins.
pub(crate) const MAX_ENTRIES: usize = 50;
/// A cached listing this young is served even when the picker opens.
pub(crate) const FRESH: Duration = Duration::from_secs(5 * 60);
/// Each plugin's listing call is given this long.
pub(crate) const LISTING_DEADLINE: Duration = Duration::from_secs(1);

/// One plugin's listing as last asked.
#[derive(Debug, Clone)]
pub(crate) struct CachedPlaybooks {
    /// The plugin's install identity when it was asked: a reinstall or update asks again.
    pub install: String,
    pub at: Instant,
    pub items: Vec<PlaybookItem>,
}

impl Core {
    /// `playbooks`: `[{plugin, entries: [{slug, name, audience, language, delivery,
    /// confidenceThreshold}]}]`.
    /// `opened: true` (the picker opened) asks again for a listing cached longer than [`FRESH`];
    /// a plain read serves whatever is cached. A plugin with nothing cached is asked either way.
    pub(in crate::workspace) async fn plugin_playbooks(&self, req: &Request) -> Result<Value> {
        let wid = self.voice_workspace(req)?;
        let opened = req.data["opened"].as_bool() == Some(true);
        let listing = self.reply_source_listing().await;
        let layers = read_layers(&*self.repo()?, &wid, &listing);
        // Top layer first: a plugin is listed once, where its first on, open layer ranks.
        let mut plugins: Vec<(String, String)> = Vec::new();
        for l in layers.iter().filter(|l| l.on && !l.private) {
            let LayerKey::Source { plugin, .. } = &l.key else {
                continue;
            };
            if plugins.iter().any(|(p, _)| p == plugin) {
                continue;
            }
            let install = listing
                .iter()
                .find(|s| &s.plugin == plugin)
                .map(|s| s.install.clone())
                .unwrap_or_default();
            plugins.push((plugin.clone(), install));
        }
        let caller = self.plugin_caller.get().cloned();
        let lists = plugins.into_iter().map(|(plugin, install)| {
            let cached = self
                .playbooks_cache
                .lock()
                .ok()
                .and_then(|c| c.get(&plugin).cloned())
                .filter(|c| c.install == install);
            let caller = caller.clone();
            async move {
                if let Some(c) = cached
                    .as_ref()
                    .filter(|c| !opened || c.at.elapsed() < FRESH)
                {
                    return (plugin, c.items.clone(), None);
                }
                let asked = match caller {
                    Some(caller) => {
                        let deadline = Instant::now() + LISTING_DEADLINE;
                        // A backstop only: the host answers Timeout at the deadline itself.
                        let backstop = LISTING_DEADLINE + Duration::from_millis(50);
                        match tokio::time::timeout(
                            backstop,
                            caller.list_playbooks(&plugin, deadline),
                        )
                        .await
                        {
                            Ok(Ok(items)) => Some(items),
                            Ok(Err(e)) => {
                                log::info!("playbooks: {plugin} not listed: {e:?}");
                                None
                            }
                            Err(_) => {
                                log::info!("playbooks: {plugin} not listed by its deadline");
                                None
                            }
                        }
                    }
                    None => None,
                };
                match asked {
                    Some(items) => {
                        let fresh = CachedPlaybooks {
                            install,
                            at: Instant::now(),
                            items: items.clone(),
                        };
                        (plugin, items, Some(fresh))
                    }
                    // Not answered: the older listing, if any, still serves.
                    None => (plugin, cached.map(|c| c.items).unwrap_or_default(), None),
                }
            }
        });
        let answered = futures_util::future::join_all(lists).await;
        let mut out = Vec::new();
        let mut room = MAX_ENTRIES;
        for (plugin, items, fresh) in answered {
            if let Some(fresh) = fresh {
                if let Ok(mut cache) = self.playbooks_cache.lock() {
                    cache.insert(plugin.clone(), fresh);
                }
            }
            let entries: Vec<Value> = items.iter().take(room).map(entry).collect();
            room -= entries.len();
            if !entries.is_empty() {
                out.push(json!({"plugin": plugin, "entries": entries}));
            }
        }
        Ok(Value::Array(out))
    }

    /// A plugin reload: every cached listing is asked again on its next read.
    pub(crate) fn forget_plugin_playbooks(&self) {
        if let Ok(mut cache) = self.playbooks_cache.lock() {
            cache.clear();
        }
    }
}

/// One entry as the window gets it: display fields only.
fn entry(p: &PlaybookItem) -> Value {
    json!({
        "slug": p.slug,
        "name": p.name,
        "audience": p.audience,
        "language": p.language,
        "delivery": p.delivery,
        "confidenceThreshold": p.confidence_threshold,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::models::Operation;
    use crate::workspace::plugin_data::{AskError, PluginCaller, ReplySourceInfo};
    use crate::workspace::reply_context::{SourceUse, Status, UseFor};
    use crate::workspace::test_core;
    use crate::workspace::voice::layers::set_layers;
    use futures_util::future::BoxFuture;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio_util::sync::CancellationToken;

    const W: &str = "personal";

    /// A plugin host: a source listing, playbook listings by plugin, and one worker per host
    /// shared by listings and source asks (as a plugin's single runtime is).
    #[derive(Default)]
    struct Host {
        sources: Vec<ReplySourceInfo>,
        playbooks: HashMap<String, Vec<PlaybookItem>>,
        asked: Mutex<Vec<String>>,
        /// A listing takes the worker and holds it until its deadline.
        hang: AtomicBool,
        worker: Arc<tokio::sync::Mutex<()>>,
    }

    impl Host {
        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl PluginCaller for Host {
        fn call_plugin(&self, _: &str, _: &str, _: Value) -> BoxFuture<'static, Result2<Value>> {
            Box::pin(async { Err("unused".into()) })
        }

        fn reply_sources(&self) -> Vec<ReplySourceInfo> {
            self.sources.clone()
        }

        fn ask_reply_source(
            &self,
            _: &str,
            _: &str,
            _: Value,
            deadline: Instant,
        ) -> BoxFuture<'static, std::result::Result<Value, AskError>> {
            let worker = self.worker.clone();
            Box::pin(async move {
                let dl = tokio::time::Instant::from_std(deadline);
                match tokio::time::timeout_at(dl, worker.lock_owned()).await {
                    Ok(_guard) => Ok(json!({"style": "Short."})),
                    Err(_) => Err(AskError::Timeout),
                }
            })
        }

        fn list_playbooks(
            &self,
            plugin: &str,
            deadline: Instant,
        ) -> BoxFuture<'static, std::result::Result<Vec<PlaybookItem>, AskError>> {
            self.asked.lock().unwrap().push(plugin.to_string());
            let items = self.playbooks.get(plugin).cloned().unwrap_or_default();
            let hang = self.hang.load(Ordering::SeqCst);
            let worker = self.worker.clone();
            Box::pin(async move {
                let dl = tokio::time::Instant::from_std(deadline);
                let Ok(_guard) = tokio::time::timeout_at(dl, worker.lock_owned()).await else {
                    return Err(AskError::Timeout);
                };
                if hang {
                    tokio::time::sleep_until(dl).await;
                    return Err(AskError::Timeout);
                }
                Ok(items)
            })
        }
    }

    type Result2<T> = std::result::Result<T, String>;

    fn source(plugin: &str, private: bool) -> ReplySourceInfo {
        ReplySourceInfo {
            plugin: plugin.into(),
            source: "s".into(),
            name: format!("{plugin} notes"),
            private: Some(private),
            install: format!("2026-12-01T09:00:00Z@1.0.0-{plugin}"),
        }
    }

    fn items(plugin: &str, n: usize) -> Vec<PlaybookItem> {
        (0..n)
            .map(|i| PlaybookItem {
                slug: format!("{plugin}-{i}"),
                name: format!("{plugin} playbook {i}"),
                audience: Some("team".into()),
                language: Some("en".into()),
                delivery: Some("single".into()),
                confidence_threshold: Some(0.9),
            })
            .collect()
    }

    /// A core whose layer list holds `on` sources turned on and the rest off.
    fn core_with(host: Arc<Host>, on: &[&str]) -> (tempfile::TempDir, Arc<Core>) {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
        let layers: Vec<Value> = host
            .sources
            .iter()
            .map(|s| {
                json!({"key": "source", "plugin": s.plugin, "source": s.source,
                    "on": on.contains(&s.plugin.as_str()), "useFor": "everyone"})
            })
            .collect();
        set_layers(
            &mut core.repo().unwrap(),
            W,
            &host.sources,
            &json!({"layers": layers}),
        )
        .unwrap();
        core.set_plugin_caller(host);
        (dir, core)
    }

    async fn read(core: &Arc<Core>, opened: bool) -> Value {
        core.request(Request {
            op: Operation::Playbooks,
            workspace_id: Some(W.into()),
            expected_revision: None,
            operation_id: None,
            data: json!({"opened": opened}),
        })
        .await
        .unwrap()
    }

    fn groups(answer: &Value) -> Vec<(String, usize)> {
        answer
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                (
                    g["plugin"].as_str().unwrap().to_string(),
                    g["entries"].as_array().unwrap().len(),
                )
            })
            .collect()
    }

    fn host(sources: Vec<ReplySourceInfo>, lists: &[(&str, usize)]) -> Host {
        Host {
            sources,
            playbooks: lists
                .iter()
                .map(|(p, n)| (p.to_string(), items(p, *n)))
                .collect(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn playbooks_filters_off_and_private_layers_and_caps_50() {
        let h = Arc::new(host(
            vec![
                source("a", false),
                source("b", false),
                source("c", false),
                source("d", true),
            ],
            &[("a", 30), ("b", 30), ("c", 5), ("d", 5)],
        ));
        let (_d, core) = core_with(h.clone(), &["a", "b", "d"]);
        let answer = read(&core, true).await;
        assert_eq!(groups(&answer), [("a".into(), 30), ("b".into(), 20)]);
        let mut asked = h.asked();
        asked.sort();
        assert_eq!(asked, ["a", "b"], "off and private layers are never asked");
        let entry = answer[0]["entries"][0].as_object().unwrap();
        let mut keys: Vec<&str> = entry.keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "audience",
                "confidenceThreshold",
                "delivery",
                "language",
                "name",
                "slug"
            ]
        );
        assert_eq!(answer[0]["entries"][0]["slug"], "a-0");
        assert_eq!(answer[0]["entries"][0]["confidenceThreshold"], 0.9);
    }

    #[tokio::test]
    async fn playbooks_serves_fresh_cache_without_plugin_call() {
        let h = Arc::new(host(vec![source("a", false)], &[("a", 2)]));
        let (_d, core) = core_with(h.clone(), &["a"]);
        let first = read(&core, false).await;
        assert_eq!(h.asked(), ["a"]);
        let second = read(&core, true).await;
        assert_eq!(h.asked(), ["a"], "a fresh cache is served without asking");
        assert_eq!(first, second);
        assert_eq!(groups(&second), [("a".into(), 2)]);
    }

    fn age(core: &Core) {
        for c in core.playbooks_cache.lock().unwrap().values_mut() {
            c.at = Instant::now() - FRESH - Duration::from_secs(1);
        }
    }

    #[tokio::test]
    async fn playbooks_open_refreshes_stale_cache_and_reload_forgets() {
        let h = Arc::new(host(vec![source("a", false)], &[("a", 2)]));
        let (_d, core) = core_with(h.clone(), &["a"]);
        read(&core, false).await;
        age(&core);
        assert_eq!(groups(&read(&core, false).await), [("a".into(), 2)]);
        assert_eq!(h.asked().len(), 1, "a plain read serves a stale cache");
        read(&core, true).await;
        assert_eq!(
            h.asked().len(),
            2,
            "opening the picker refreshes a stale cache"
        );
        core.forget_plugin_playbooks();
        read(&core, false).await;
        assert_eq!(h.asked().len(), 3, "a reload forgets the cache");
    }

    #[tokio::test]
    async fn playbooks_listing_deadline_does_not_delay_gather() {
        let h = Arc::new(host(vec![source("a", false)], &[("a", 3)]));
        let (_d, core) = core_with(h.clone(), &["a"]);
        read(&core, false).await;
        age(&core);
        h.hang.store(true, Ordering::SeqCst);
        let picker = {
            let core = core.clone();
            tokio::spawn(async move {
                let start = Instant::now();
                let answer = read(&core, true).await;
                (answer, start.elapsed())
            })
        };
        tokio::time::sleep(Duration::from_millis(100)).await;
        let start = Instant::now();
        let gathered = core
            .gather_reply_context(
                json!({"channel": "mail", "text": "Can you approve?"}),
                vec![SourceUse {
                    plugin: "a".into(),
                    source: "s".into(),
                    private: false,
                    use_for: UseFor::Everyone,
                }],
                crate::workspace::reply_context::internal::Recipients::Mail {
                    domains: vec!["a.test".into()],
                    own_domain: None,
                },
                &CancellationToken::new(),
            )
            .await;
        let gather_took = start.elapsed();
        let (answer, listing_took) = picker.await.unwrap();
        assert!(
            listing_took <= LISTING_DEADLINE + Duration::from_millis(300),
            "{listing_took:?}"
        );
        assert_eq!(
            groups(&answer),
            [("a".into(), 3)],
            "a listing past its deadline serves the cache"
        );
        assert!(
            matches!(gathered.sources[0].status, Status::Answered { .. }),
            "{:?}",
            gathered.sources
        );
        assert!(
            gather_took < Duration::from_millis(3_500),
            "{gather_took:?}"
        );
    }

    /// The `playbooks` answer the rule editor's picker builds on. Regenerate with
    /// `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[tokio::test]
    async fn contract_fixtures_match_the_real_playbooks() {
        let mut styler = items("styler", 2);
        styler[1].audience = None;
        styler[1].language = None;
        styler[1].delivery = Some("burst".into());
        styler[1].confidence_threshold = None;
        let h = Arc::new(Host {
            sources: vec![source("styler", false), source("notes", false)],
            playbooks: [
                ("styler".to_string(), styler),
                ("notes".to_string(), items("notes", 1)),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        });
        let (_d, core) = core_with(h, &["styler", "notes"]);
        let answer = read(&core, true).await;
        let text = answer.to_string();
        assert!(!text.contains("install") && !text.contains("@1.0.0"));
        assert_eq!(groups(&answer), [("styler".into(), 2), ("notes".into(), 1)]);
        crate::plugins::testkit::contract_fixture("plugin-playbooks.json", &answer);
    }
}
