//! The voice layer list: one local record per workspace (`KIND_VOICE_LAYERS`, id `"layers"`),
//! joined with the live listing of reply-context sources by the one reader, [`read_layers`].
//! Settings and the draft read the list only through it; only `voice_layers_set` writes it.
//!
//! The reader writes nothing. A source entry reads off, with a banner, whenever its plugin or
//! source is missing from the listing, or it was reinstalled (its stored install time differs;
//! an update keeps it) or its private value differs from the listing's. Saving the list stores
//! both again from the listing.
use super::super::models::{id, now, Record, Request, Result, WorkspaceError};
use super::super::plugin_data::ReplySourceInfo;
use super::super::reply_context::UseFor;
use super::super::repository::Repository;
use super::super::Core;
use serde_json::{json, Map, Value};

pub const KIND_VOICE_LAYERS: &str = "voice_layers";

/// Whether two install identities (`<installed_at>@<version>`) are one install: an update keeps
/// `installed_at` and changes only the version, so it keeps the layer on; a reinstall does not.
fn same_install(a: &str, b: &str) -> bool {
    let when = |s: &str| s.split('@').next().unwrap_or_default().to_string();
    when(a) == when(b)
}

const RECORD_ID: &str = "layers";
const PERSONAL: &str = "personal";
/// The most rows a saved list may hold.
const MAX_ENTRIES: usize = 200;

const BUILTIN_NAME: &str = "Reply skill (folder)";
const EXAMPLES_NAME: &str = "Your messages";
const DEFAULTS_NAME: &str = "Connect defaults";

/// Which layer a row is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerKey {
    /// The Reply skill (folder).
    Builtin,
    /// One source of a reply-context plugin.
    Source { plugin: String, source: String },
    /// Your messages.
    Examples,
    /// Connect defaults.
    Defaults,
}

/// One row of the list, as read now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub key: LayerKey,
    pub name: String,
    pub on: bool,
    pub private: bool,
    pub use_for: UseFor,
    pub banner: bool,
    /// 1 is the top.
    pub rank: usize,
}

impl Layer {
    /// The row as the window gets it (no install identity, no secret).
    fn to_value(&self) -> Value {
        let mut v = json!({
            "key": key_name(&self.key),
            "name": self.name,
            "on": self.on,
            "private": self.private,
            "useFor": use_for_name(self.use_for),
            "banner": self.banner,
            "rank": self.rank,
        });
        if let LayerKey::Source { plugin, source } = &self.key {
            v["plugin"] = plugin.as_str().into();
            v["source"] = source.as_str().into();
        }
        v
    }
}

fn key_name(key: &LayerKey) -> &'static str {
    match key {
        LayerKey::Builtin => "builtin",
        LayerKey::Source { .. } => "source",
        LayerKey::Examples => "examples",
        LayerKey::Defaults => "defaults",
    }
}

fn use_for_name(u: UseFor) -> &'static str {
    match u {
        UseFor::Organisation => "organisation",
        UseFor::Everyone => "everyone",
    }
}

/// A stored Use for; anything but `everyone` is the organisation.
fn use_for_of(v: &Value) -> UseFor {
    match v.as_str() {
        Some("everyone") => UseFor::Everyone,
        _ => UseFor::Organisation,
    }
}

/// One stored row above the fixed bottom layers.
#[derive(Debug, Clone)]
struct Entry {
    key: LayerKey,
    name: String,
    on: bool,
    /// The private value seen when it was saved (`None`: unknown, so private).
    private: Option<bool>,
    install: String,
    use_for: UseFor,
}

/// The stored list.
#[derive(Debug, Clone)]
struct Stored {
    /// The built-in layer and the sources, top first.
    entries: Vec<Entry>,
    examples_on: bool,
    /// The user opened the list: Your messages shows no banner.
    seen: bool,
}

impl Default for Stored {
    fn default() -> Self {
        Stored {
            entries: vec![Entry {
                key: LayerKey::Builtin,
                name: BUILTIN_NAME.into(),
                on: true,
                private: Some(false),
                install: String::new(),
                use_for: UseFor::Organisation,
            }],
            examples_on: false,
            seen: false,
        }
    }
}

impl Stored {
    fn parse(data: &Value) -> std::result::Result<Stored, String> {
        let list = data["layers"]
            .as_array()
            .ok_or("the layer list is not a list")?;
        let mut out = Stored {
            entries: Vec::new(),
            examples_on: false,
            seen: data["seen"].as_bool() == Some(true),
        };
        for item in list {
            let on = item["on"].as_bool() == Some(true);
            let key = match item["key"].as_str() {
                Some("builtin") => LayerKey::Builtin,
                Some("source") => {
                    let (Some(plugin), Some(source)) =
                        (item["plugin"].as_str(), item["source"].as_str())
                    else {
                        return Err("a source row has no plugin or source".into());
                    };
                    LayerKey::Source {
                        plugin: plugin.into(),
                        source: source.into(),
                    }
                }
                Some("examples") => {
                    out.examples_on = on;
                    continue;
                }
                Some("defaults") => continue,
                _ => return Err("a row of an unknown kind".into()),
            };
            if out.entries.iter().any(|e| e.key == key) {
                continue;
            }
            out.entries.push(Entry {
                name: item["name"].as_str().unwrap_or_default().to_string(),
                on,
                private: item["private"].as_bool(),
                install: item["install"].as_str().unwrap_or_default().to_string(),
                use_for: use_for_of(&item["useFor"]),
                key,
            });
        }
        Ok(out)
    }

    fn to_value(&self) -> Value {
        let mut layers: Vec<Value> = self
            .entries
            .iter()
            .map(|e| {
                let mut v = json!({"key": key_name(&e.key), "on": e.on});
                if let LayerKey::Source { plugin, source } = &e.key {
                    v["plugin"] = plugin.as_str().into();
                    v["source"] = source.as_str().into();
                    v["name"] = e.name.as_str().into();
                    v["install"] = e.install.as_str().into();
                    v["useFor"] = use_for_name(e.use_for).into();
                    if let Some(p) = e.private {
                        v["private"] = p.into();
                    }
                }
                v
            })
            .collect();
        layers.push(json!({"key": "examples", "on": self.examples_on}));
        layers.push(json!({"key": "defaults", "on": true}));
        json!({"layers": layers, "seen": self.seen})
    }
}

fn listed<'a>(
    listing: &'a [ReplySourceInfo],
    plugin: &str,
    source: &str,
) -> Option<&'a ReplySourceInfo> {
    listing
        .iter()
        .find(|s| s.plugin == plugin && s.source == source)
}

/// Unknown privacy counts as private.
fn private_of(p: Option<bool>) -> bool {
    p.unwrap_or(true)
}

/// Joins `stored` with `listing`.
fn join(stored: &Stored, listing: &[ReplySourceInfo]) -> Vec<Layer> {
    let mut out: Vec<Layer> = Vec::new();
    for e in &stored.entries {
        let layer = match &e.key {
            LayerKey::Builtin => Layer {
                key: LayerKey::Builtin,
                name: BUILTIN_NAME.into(),
                on: e.on,
                private: false,
                use_for: UseFor::Organisation,
                banner: false,
                rank: 0,
            },
            LayerKey::Source { plugin, source } => {
                let live = listed(listing, plugin, source);
                let current = live.is_some_and(|s| {
                    same_install(&s.install, &e.install)
                        && private_of(s.private) == private_of(e.private)
                });
                Layer {
                    key: e.key.clone(),
                    name: live.map_or_else(
                        || {
                            if e.name.is_empty() {
                                source.clone()
                            } else {
                                e.name.clone()
                            }
                        },
                        |s| s.name.clone(),
                    ),
                    on: current && e.on,
                    private: live.is_none_or(|s| private_of(s.private)),
                    use_for: e.use_for,
                    banner: !current,
                    rank: 0,
                }
            }
            LayerKey::Examples | LayerKey::Defaults => continue,
        };
        out.push(layer);
    }
    if !out.iter().any(|l| l.key == LayerKey::Builtin) {
        out.insert(0, join(&Stored::default(), &[]).remove(0));
    }
    for s in listing {
        let key = LayerKey::Source {
            plugin: s.plugin.clone(),
            source: s.source.clone(),
        };
        if out.iter().any(|l| l.key == key) {
            continue;
        }
        out.push(Layer {
            key,
            name: s.name.clone(),
            on: false,
            private: private_of(s.private),
            use_for: UseFor::Organisation,
            banner: true,
            rank: 0,
        });
    }
    out.push(Layer {
        key: LayerKey::Examples,
        name: EXAMPLES_NAME.into(),
        on: stored.examples_on,
        private: false,
        use_for: UseFor::Organisation,
        banner: !stored.seen,
        rank: 0,
    });
    out.push(Layer {
        key: LayerKey::Defaults,
        name: DEFAULTS_NAME.into(),
        on: true,
        private: false,
        use_for: UseFor::Organisation,
        banner: false,
        rank: 0,
    });
    distinct_names(&mut out);
    for (i, l) in out.iter_mut().enumerate() {
        l.rank = i + 1;
    }
    out
}

/// A name that cannot stand for a core layer: the core names, with or without their
/// parenthesised part, compared without case.
fn reserved(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    [BUILTIN_NAME, EXAMPLES_NAME, DEFAULTS_NAME, "Reply skill"]
        .iter()
        .any(|r| n == r.to_lowercase())
}

/// Plugin-supplied display names are the `from` of facts, the citation source and the
/// provenance name, so a source may not borrow a core layer's name or another source's: it is
/// renamed with its plugin (then its source, then a number), on every read and write.
fn distinct_names(layers: &mut [Layer]) {
    let mut taken: Vec<String> = layers
        .iter()
        .filter(|l| !matches!(l.key, LayerKey::Source { .. }))
        .map(|l| l.name.to_lowercase())
        .collect();
    for l in layers.iter_mut() {
        let LayerKey::Source { plugin, source } = &l.key else {
            continue;
        };
        let clash = |n: &str| reserved(n) || taken.contains(&n.trim().to_lowercase());
        if clash(&l.name) {
            let base = l.name.trim().to_string();
            let mut next = format!("{base} ({plugin})");
            if clash(&next) {
                next = format!("{base} ({plugin}: {source})");
            }
            let mut n = 2;
            while clash(&next) {
                next = format!("{base} ({plugin}: {source}) {n}");
                n += 1;
            }
            l.name = next;
        }
        taken.push(l.name.trim().to_lowercase());
    }
}

/// The stored list, `None` when there is none.
fn load(repo: &Repository, wid: &str) -> std::result::Result<Option<Stored>, String> {
    let records = repo
        .local_records(wid, KIND_VOICE_LAYERS)
        .map_err(|e| e.message)?;
    match records.iter().find(|r| r.id == RECORD_ID) {
        None => Ok(None),
        Some(r) => Stored::parse(&r.data).map(Some),
    }
}

/// The list for `wid`, joined with `listing`. An absent or unreadable list reads as the
/// defaults (an unreadable one is logged).
pub fn read_layers(repo: &Repository, wid: &str, listing: &[ReplySourceInfo]) -> Vec<Layer> {
    let (layers, warning) = read_layers_noted(repo, wid, listing);
    if let Some(w) = warning {
        log::warn!("voice: {w}");
    }
    layers
}

/// [`read_layers`], with why the stored list was not used, if it wasn't.
fn read_layers_noted(
    repo: &Repository,
    wid: &str,
    listing: &[ReplySourceInfo],
) -> (Vec<Layer>, Option<String>) {
    match load(repo, wid) {
        Ok(stored) => (join(&stored.unwrap_or_default(), listing), None),
        Err(why) => (
            join(&Stored::default(), listing),
            Some(format!(
                "the layer list of workspace {wid} is unreadable ({why}); using the defaults"
            )),
        ),
    }
}

fn invalid(message: &str) -> WorkspaceError {
    let mut e = WorkspaceError::new("validation", message);
    e.field = Some("layers".into());
    e
}

fn text<'a>(item: &'a Map<String, Value>, field: &str) -> Result<&'a str> {
    item.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 200 && !s.contains('\0'))
        .ok_or_else(|| invalid("Each source row needs its plugin and source."))
}

/// Saves the list from a `voice_layers_set` payload: the order of the built-in layer and the
/// sources, each row's on/off and Use for, and `seen`. Each source's private value and install
/// identity are taken from `listing` now. Connect defaults can't be turned off.
pub(crate) fn set_layers(
    repo: &mut Repository,
    wid: &str,
    listing: &[ReplySourceInfo],
    payload: &Value,
) -> Result<()> {
    let list = payload["layers"]
        .as_array()
        .ok_or_else(|| invalid("Send the layer list."))?;
    if list.len() > MAX_ENTRIES {
        return Err(invalid("The layer list is too long."));
    }
    let prior = load(repo, wid).ok().flatten().unwrap_or_default();
    let mut next = Stored {
        entries: Vec::new(),
        examples_on: prior.examples_on,
        seen: prior.seen || payload["seen"].as_bool() == Some(true),
    };
    for item in list {
        let item = item
            .as_object()
            .ok_or_else(|| invalid("Each layer row is an object."))?;
        let on = match item.get("on") {
            None => None,
            Some(v) => Some(
                v.as_bool()
                    .ok_or_else(|| invalid("A layer is on or off."))?,
            ),
        };
        let use_for = match item.get("useFor").and_then(Value::as_str) {
            None if item.get("useFor").is_none_or(Value::is_null) => UseFor::Organisation,
            Some("organisation") => UseFor::Organisation,
            Some("everyone") => UseFor::Everyone,
            _ => return Err(invalid("Use for is organisation or everyone.")),
        };
        let entry = match item.get("key").and_then(Value::as_str) {
            Some("builtin") => Entry {
                key: LayerKey::Builtin,
                name: BUILTIN_NAME.into(),
                on: on.unwrap_or(true),
                private: Some(false),
                install: String::new(),
                use_for: UseFor::Organisation,
            },
            Some("source") => {
                let (plugin, source) = (text(item, "plugin")?, text(item, "source")?);
                let key = LayerKey::Source {
                    plugin: plugin.into(),
                    source: source.into(),
                };
                match listed(listing, plugin, source) {
                    Some(s) => Entry {
                        key,
                        name: s.name.clone(),
                        on: on.unwrap_or(false),
                        private: Some(private_of(s.private)),
                        install: s.install.clone(),
                        use_for,
                    },
                    // Not listed now (uninstalled, or the listing could not be read): kept in
                    // place with what it was stored as, so it reads on again once it is listed
                    // unchanged; a reinstall or private change still turns it off.
                    None => {
                        let was = prior.entries.iter().find(|e| e.key == key);
                        Entry {
                            name: was.map(|e| e.name.clone()).unwrap_or_default(),
                            on: on.unwrap_or(false),
                            private: was.and_then(|e| e.private),
                            install: was.map(|e| e.install.clone()).unwrap_or_default(),
                            key,
                            use_for,
                        }
                    }
                }
            }
            Some("examples") => {
                next.examples_on = on.unwrap_or(next.examples_on);
                continue;
            }
            Some("defaults") => {
                if on == Some(false) {
                    return Err(invalid("Connect defaults are always on."));
                }
                continue;
            }
            _ => return Err(invalid("Unknown layer.")),
        };
        if next.entries.iter().any(|e| e.key == entry.key) {
            return Err(invalid("A layer is listed twice."));
        }
        next.entries.push(entry);
    }
    if !next.entries.iter().any(|e| e.key == LayerKey::Builtin) {
        next.entries.insert(0, Stored::default().entries.remove(0));
    }
    // Opened: every source listed now has been seen, so a new one left out is stored off.
    if payload["seen"].as_bool() == Some(true) {
        for s in listing {
            let key = LayerKey::Source {
                plugin: s.plugin.clone(),
                source: s.source.clone(),
            };
            if !next.entries.iter().any(|e| e.key == key) {
                next.entries.push(Entry {
                    key,
                    name: s.name.clone(),
                    on: false,
                    private: Some(private_of(s.private)),
                    install: s.install.clone(),
                    use_for: UseFor::Organisation,
                });
            }
        }
    }
    for old in repo.local_records(wid, KIND_VOICE_LAYERS)? {
        if old.id != RECORD_ID {
            repo.delete_local(KIND_VOICE_LAYERS, &old.id, wid)?;
        }
    }
    repo.put_record(&Record {
        id: RECORD_ID.into(),
        kind: KIND_VOICE_LAYERS.into(),
        connection_id: None,
        workspace_id: Some(wid.to_string()),
        source: "local".into(),
        revision: id(),
        updated_at: now(),
        data: next.to_value(),
    })
}

/// The answer of `voice_layers` and `voice_layers_set`.
fn layers_value(layers: &[Layer]) -> Value {
    json!({"layers": layers.iter().map(Layer::to_value).collect::<Vec<_>>()})
}

impl Core {
    /// The live listing of reply sources (none without a plugin host).
    /// It reads the plugin registry from disk: off the async thread.
    pub(in crate::workspace) async fn reply_source_listing(&self) -> Vec<ReplySourceInfo> {
        let Some(c) = self.plugin_caller.get().cloned() else {
            return Vec::new();
        };
        tokio::task::spawn_blocking(move || c.reply_sources())
            .await
            .unwrap_or_default()
    }

    pub(super) fn voice_workspace(&self, req: &Request) -> Result<String> {
        let w = self
            .repo()?
            .workspace(req.workspace_id.as_deref().unwrap_or(PERSONAL))?;
        if w.archived {
            return Err(WorkspaceError::new(
                "archived",
                "Restore this workspace before changing it.",
            ));
        }
        Ok(w.id)
    }

    /// `voice_layers` (read-only): the layer list as Settings › Replies › Your voice shows it.
    pub(in crate::workspace) async fn voice_layers(&self, req: &Request) -> Result<Value> {
        let wid = self.voice_workspace(req)?;
        let listing = self.reply_source_listing().await;
        Ok(layers_value(&read_layers(&*self.repo()?, &wid, &listing)))
    }

    /// `voice_layers_set`: saves the order, on/off, Use for and `seen`; answers the list read
    /// back.
    pub(in crate::workspace) async fn voice_layers_set(&self, req: &Request) -> Result<Value> {
        let wid = self.voice_workspace(req)?;
        let listing = self.reply_source_listing().await;
        let mut r = self.repo()?;
        set_layers(&mut r, &wid, &listing, &req.data)?;
        Ok(layers_value(&read_layers(&r, &wid, &listing)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::models::{id, now, Record};
    use crate::workspace::test_core;
    use serde_json::json;
    use std::sync::Arc;

    const W: &str = "personal";

    fn info(plugin: &str, source: &str, private: Option<bool>, install: &str) -> ReplySourceInfo {
        ReplySourceInfo {
            plugin: plugin.into(),
            source: source.into(),
            name: format!("{plugin} {source}"),
            private,
            install: install.into(),
        }
    }

    fn src(plugin: &str, source: &str) -> LayerKey {
        LayerKey::Source {
            plugin: plugin.into(),
            source: source.into(),
        }
    }

    fn keys(layers: &[Layer]) -> Vec<LayerKey> {
        layers.iter().map(|l| l.key.clone()).collect()
    }

    fn find<'a>(layers: &'a [Layer], key: &LayerKey) -> &'a Layer {
        layers.iter().find(|l| &l.key == key).expect("layer listed")
    }

    fn core() -> (tempfile::TempDir, Arc<crate::workspace::Core>) {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
        (dir, core)
    }

    fn put(core: &crate::workspace::Core, data: Value) {
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "layers".into(),
                kind: KIND_VOICE_LAYERS.into(),
                connection_id: None,
                workspace_id: Some(W.into()),
                source: "local".into(),
                revision: id(),
                updated_at: now(),
                data,
            })
            .unwrap();
    }

    fn set(
        core: &crate::workspace::Core,
        listing: &[ReplySourceInfo],
        payload: Value,
    ) -> Result<()> {
        set_layers(&mut core.repo().unwrap(), W, listing, &payload)
    }

    fn read(core: &crate::workspace::Core, listing: &[ReplySourceInfo]) -> Vec<Layer> {
        read_layers(&core.repo().unwrap(), W, listing)
    }

    fn assert_defaults(layers: &[Layer]) {
        assert_eq!(
            keys(layers),
            vec![LayerKey::Builtin, LayerKey::Examples, LayerKey::Defaults]
        );
        let b = &layers[0];
        assert!(b.on && !b.banner && b.rank == 1);
        assert_eq!(b.name, "Reply skill (folder)");
        let e = &layers[1];
        assert!(!e.on && e.banner && e.rank == 2);
        assert_eq!(e.name, "Your messages");
        let d = &layers[2];
        assert!(d.on && !d.banner && d.rank == 3);
        assert_eq!(d.name, "Connect defaults");
    }

    #[test]
    fn absent_list_reads_as_defaults() {
        let (_d, core) = core();
        assert_defaults(&read(&core, &[]));
    }

    #[test]
    fn unreadable_list_reads_as_defaults_and_logs() {
        let (_d, core) = core();
        put(&core, json!({"layers": "not a list"}));
        let (layers, warning) = read_layers_noted(&core.repo().unwrap(), W, &[]);
        assert_defaults(&layers);
        assert!(warning.is_some_and(|w| w.contains("unreadable")));
        // An entry the reader doesn't know fails the whole list closed too.
        put(
            &core,
            json!({"layers": [{"key": "builtin", "on": false}, {"key": "?"}]}),
        );
        let (layers, warning) = read_layers_noted(&core.repo().unwrap(), W, &[]);
        assert_defaults(&layers);
        assert!(warning.is_some());
    }

    #[test]
    fn new_source_is_off_at_bottom_with_banner() {
        let (_d, core) = core();
        let a = info("p", "a", Some(false), "t1@1.0");
        set(
            &core,
            std::slice::from_ref(&a),
            json!({"layers": [
                {"key": "source", "plugin": "p", "source": "a", "on": true},
                {"key": "builtin", "on": true},
            ]}),
        )
        .unwrap();
        let b = info("q", "b", Some(false), "t2@1.0");
        let layers = read(&core, &[b.clone(), a]);
        assert_eq!(
            keys(&layers),
            vec![
                src("p", "a"),
                LayerKey::Builtin,
                src("q", "b"),
                LayerKey::Examples,
                LayerKey::Defaults
            ]
        );
        let new = find(&layers, &src("q", "b"));
        assert!(!new.on && new.banner);
        assert_eq!(new.name, "q b");
        assert!(find(&layers, &src("p", "a")).on);
        assert!(!find(&layers, &src("p", "a")).banner);
        assert_eq!(
            layers.iter().map(|l| l.rank).collect::<Vec<_>>(),
            vec![1, 2, 3, 4, 5]
        );
    }

    #[test]
    fn private_flip_resets_to_off() {
        let (_d, core) = core();
        let a = info("p", "a", Some(false), "t1@1.0");
        set(
            &core,
            &[a],
            json!({"layers": [{"key": "source", "plugin": "p", "source": "a", "on": true}]}),
        )
        .unwrap();
        let flipped = info("p", "a", Some(true), "t1@1.0");
        let l = find(&read(&core, &[flipped]), &src("p", "a")).clone();
        assert!(!l.on && l.banner && l.private);
    }

    #[test]
    fn uninstalled_plugin_entry_resets_to_off() {
        let (_d, core) = core();
        let a = info("p", "a", Some(false), "t1@1.0");
        set(
            &core,
            &[a],
            json!({"layers": [{"key": "source", "plugin": "p", "source": "a", "on": true}]}),
        )
        .unwrap();
        let layers = read(&core, &[]);
        let l = find(&layers, &src("p", "a"));
        assert!(
            !l.on && l.banner && l.private,
            "absent from the listing counts as private"
        );
        assert_eq!(l.name, "p a", "the stored name is shown");
    }

    #[test]
    fn reinstalled_plugin_entry_resets_to_off() {
        let (_d, core) = core();
        let a = info("p", "a", Some(false), "t1@1.0");
        set(
            &core,
            &[a],
            json!({"layers": [{"key": "source", "plugin": "p", "source": "a", "on": true}]}),
        )
        .unwrap();
        let again = info("p", "a", Some(false), "t9@1.0");
        for _ in 0..2 {
            let l = find(&read(&core, std::slice::from_ref(&again)), &src("p", "a")).clone();
            assert!(!l.on && l.banner, "off until the user saves the list");
        }
    }

    #[test]
    fn updated_plugin_entry_stays_on() {
        let (_d, core) = core();
        let a = info("p", "a", Some(false), "t1@1.0");
        set(
            &core,
            &[a],
            json!({"layers": [{"key": "source", "plugin": "p", "source": "a", "on": true}]}),
        )
        .unwrap();
        // An update keeps the install time; only the version changes.
        let updated = info("p", "a", Some(false), "t1@1.1");
        let l = find(&read(&core, std::slice::from_ref(&updated)), &src("p", "a")).clone();
        assert!(l.on && !l.banner, "an update is not a reinstall");
    }

    #[test]
    fn set_refreshes_private_and_install_from_listing() {
        let (_d, core) = core();
        let a = info("p", "a", Some(false), "t1@1.0");
        let on = json!({"layers": [{"key": "source", "plugin": "p", "source": "a", "on": true}]});
        set(&core, &[a], on.clone()).unwrap();
        let now_listed = info("p", "a", Some(true), "t2@2.0");
        assert!(
            !find(
                &read(&core, std::slice::from_ref(&now_listed)),
                &src("p", "a")
            )
            .on
        );
        set(&core, std::slice::from_ref(&now_listed), on).unwrap();
        let l = find(&read(&core, &[now_listed]), &src("p", "a")).clone();
        assert!(l.on && !l.banner && l.private);
    }

    #[test]
    fn unknown_privacy_counts_as_private() {
        let (_d, core) = core();
        let a = info("p", "a", None, "t1@1.0");
        set(
            &core,
            std::slice::from_ref(&a),
            json!({"layers": [{"key": "source", "plugin": "p", "source": "a", "on": true}]}),
        )
        .unwrap();
        let l = find(&read(&core, &[a]), &src("p", "a")).clone();
        assert!(
            l.private && l.on,
            "unknown stays private and matches what was stored"
        );
        // A stored entry with no private value is private: a public listing differs from it.
        put(
            &core,
            json!({"layers": [{"key": "source", "plugin": "p", "source": "a", "on": true, "install": "t1@1.0"}]}),
        );
        let public = info("p", "a", Some(false), "t1@1.0");
        let l = find(&read(&core, &[public]), &src("p", "a")).clone();
        assert!(!l.on && l.banner);
    }

    #[test]
    fn missing_use_for_reads_as_organisation() {
        let (_d, core) = core();
        let a = info("p", "a", Some(true), "t1@1.0");
        put(
            &core,
            json!({"layers": [{"key": "source", "plugin": "p", "source": "a", "on": true,
            "private": true, "install": "t1@1.0"}]}),
        );
        assert_eq!(
            find(&read(&core, std::slice::from_ref(&a)), &src("p", "a")).use_for,
            UseFor::Organisation
        );
        put(
            &core,
            json!({"layers": [{"key": "source", "plugin": "p", "source": "a", "on": true,
            "private": true, "install": "t1@1.0", "useFor": 7}]}),
        );
        assert_eq!(
            find(&read(&core, std::slice::from_ref(&a)), &src("p", "a")).use_for,
            UseFor::Organisation
        );
        set(
            &core,
            std::slice::from_ref(&a),
            json!({"layers": [{"key": "source", "plugin": "p", "source": "a",
            "on": true, "useFor": "everyone"}]}),
        )
        .unwrap();
        assert_eq!(
            find(&read(&core, &[a]), &src("p", "a")).use_for,
            UseFor::Everyone
        );
    }

    #[test]
    fn order_and_on_state_survive_reload() {
        let dir = tempfile::tempdir().unwrap();
        let a = info("p", "a", Some(false), "t1@1.0");
        let b = info("p", "b", Some(true), "t1@1.0");
        let listing = [a, b];
        {
            let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
            set(
                &core,
                &listing,
                json!({"seen": true, "layers": [
                    {"key": "source", "plugin": "p", "source": "b", "on": true},
                    {"key": "builtin", "on": false},
                    {"key": "source", "plugin": "p", "source": "a", "on": true},
                    {"key": "examples", "on": true},
                    {"key": "defaults", "on": true},
                ]}),
            )
            .unwrap();
        }
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
        let layers = read(&core, &listing);
        assert_eq!(
            keys(&layers),
            vec![
                src("p", "b"),
                LayerKey::Builtin,
                src("p", "a"),
                LayerKey::Examples,
                LayerKey::Defaults
            ]
        );
        assert_eq!(
            layers.iter().map(|l| l.on).collect::<Vec<_>>(),
            vec![true, false, true, true, true]
        );
        assert!(layers.iter().all(|l| !l.banner), "seen clears the banners");
    }

    /// A plugin host that lists `0` and answers nothing else.
    struct Listing(Vec<ReplySourceInfo>);

    impl crate::workspace::plugin_data::PluginCaller for Listing {
        fn call_plugin(
            &self,
            _: &str,
            _: &str,
            _: Value,
        ) -> futures_util::future::BoxFuture<'static, std::result::Result<Value, String>> {
            Box::pin(async { Err("unused".into()) })
        }

        fn reply_sources(&self) -> Vec<ReplySourceInfo> {
            self.0.clone()
        }
    }

    /// The `voice_layers` answer Settings › Replies › Your voice builds on. Regenerate with
    /// `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[tokio::test]
    async fn contract_fixtures_match_the_real_voice_layers() {
        use crate::workspace::ai::tests::mutation;
        use crate::workspace::models::Operation;
        let (d, core) = core();
        let tone = ReplySourceInfo {
            name: "Team tone".into(),
            ..info("styler", "tone", Some(false), "2026-12-01T09:00:00Z@1.2.0")
        };
        let portfolio = ReplySourceInfo {
            name: "Portfolio notes".into(),
            ..info(
                "notes",
                "portfolio",
                Some(true),
                "2026-12-02T10:00:00Z@0.4.0",
            )
        };
        let fresh = ReplySourceInfo {
            name: "Glossary".into(),
            ..info(
                "notes",
                "glossary",
                Some(false),
                "2026-12-02T10:00:00Z@0.4.0",
            )
        };
        core.set_plugin_caller(Arc::new(Listing(vec![tone.clone(), portfolio.clone()])));
        let saved = core
            .request(mutation(
                &core,
                Operation::VoiceLayersSet,
                json!({"layers": [
                    {"key": "source", "plugin": "styler", "source": "tone", "on": true},
                    {"key": "builtin", "on": true},
                    {"key": "source", "plugin": "notes", "source": "portfolio", "on": true,
                        "useFor": "organisation"},
                    {"key": "examples", "on": false},
                    {"key": "defaults", "on": true},
                ]}),
            ))
            .await
            .unwrap();
        assert_eq!(saved["layers"].as_array().unwrap().len(), 5);
        let refused = core
            .request(mutation(
                &core,
                Operation::VoiceLayersSet,
                json!({"layers": [{"key": "defaults", "on": false}]}),
            ))
            .await
            .unwrap_err();
        assert_eq!(refused.field.as_deref(), Some("layers"));
        // After a restart, a source the user hasn't seen yet joins the listing.
        drop(core);
        let core = test_core(d.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
        core.set_plugin_caller(Arc::new(Listing(vec![tone, portfolio, fresh])));
        let read = core
            .request(crate::workspace::models::Request {
                op: Operation::VoiceLayers,
                workspace_id: Some(W.into()),
                expected_revision: None,
                operation_id: None,
                data: json!({}),
            })
            .await
            .unwrap();
        let text = read.to_string();
        assert!(!text.contains("install") && !text.contains("@1.2.0"));
        crate::plugins::testkit::contract_fixture("voice-layers.json", &read);
    }

    #[test]
    fn cr030_layer_names_reserved_and_unique() {
        let (_d, core) = core();
        let named = |plugin: &str, source: &str, name: &str| ReplySourceInfo {
            name: name.into(),
            ..info(plugin, source, Some(false), "1")
        };
        let listing = [
            named("a", "s", "Reply skill"),
            named("b", "s", "Your messages"),
            named("c", "s", "Connect defaults"),
            named("d", "s", "Reply skill (folder)"),
            named("e", "s", "Team notes"),
            named("f", "s", "team notes"),
            named("g", "s", "Team notes (g)"),
        ];
        set(
            &core,
            &listing,
            json!({"layers": [{"key": "source", "plugin": "a", "source": "s", "on": true}]}),
        )
        .unwrap();
        let layers = read(&core, &listing);
        let mut names: Vec<String> = layers.iter().map(|l| l.name.to_lowercase()).collect();
        let total = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), total, "names are unique: {layers:?}");
        for l in &layers {
            if matches!(l.key, LayerKey::Source { .. }) {
                assert!(!reserved(&l.name), "{} is reserved", l.name);
            }
        }
        assert_eq!(
            find(&layers, &LayerKey::Builtin).name,
            "Reply skill (folder)"
        );
        assert_eq!(find(&layers, &LayerKey::Examples).name, "Your messages");
        assert_eq!(find(&layers, &src("e", "s")).name, "Team notes");
        assert_eq!(find(&layers, &src("a", "s")).name, "Reply skill (a)");
    }

    #[test]
    fn defaults_cannot_be_turned_off() {
        let (_d, core) = core();
        let err = set(
            &core,
            &[],
            json!({"layers": [{"key": "defaults", "on": false}]}),
        )
        .unwrap_err();
        assert_eq!(err.code, "validation");
        assert_defaults(&read(&core, &[]));
    }
    #[test]
    fn saving_while_the_listing_is_empty_keeps_sources_on() {
        let (_d, core) = core();
        let a = info("p", "a", Some(false), "t1@1.0");
        set(
            &core,
            std::slice::from_ref(&a),
            json!({"layers": [
                {"key": "source", "plugin": "p", "source": "a", "on": true},
                {"key": "builtin", "on": true},
            ]}),
        )
        .unwrap();
        // The registry could not be read (or plugins were reloading) during this save.
        set(
            &core,
            &[],
            json!({"layers": [
                {"key": "builtin", "on": true},
                {"key": "source", "plugin": "p", "source": "a", "on": true},
            ]}),
        )
        .unwrap();
        let layers = read(&core, &[a]);
        let l = find(&layers, &src("p", "a"));
        assert!(l.on && !l.banner, "{l:?}");
        assert_eq!(keys(&layers)[..2], [LayerKey::Builtin, src("p", "a")]);
    }

    /// A plugin host whose listing blocks its thread for a while, as a slow registry read does.
    struct SlowListing(Arc<std::sync::atomic::AtomicBool>);

    impl crate::workspace::plugin_data::PluginCaller for SlowListing {
        fn call_plugin(
            &self,
            _: &str,
            _: &str,
            _: Value,
        ) -> futures_util::future::BoxFuture<'static, std::result::Result<Value, String>> {
            Box::pin(async { Err("unused".into()) })
        }

        fn reply_sources(&self) -> Vec<ReplySourceInfo> {
            std::thread::sleep(std::time::Duration::from_millis(300));
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            Vec::new()
        }
    }

    /// On a one-thread runtime, a listing read on the async thread holds every other task.
    #[tokio::test(flavor = "current_thread")]
    async fn voice_layer_ops_do_not_block_the_runtime() {
        use crate::workspace::ai::tests::mutation;
        use crate::workspace::models::Operation;
        use std::sync::atomic::{AtomicBool, Ordering};
        let (_d, core) = core();
        let done = Arc::new(AtomicBool::new(false));
        core.set_plugin_caller(Arc::new(SlowListing(done.clone())));
        for op in [Operation::VoiceLayers, Operation::VoiceLayersSet] {
            done.store(false, Ordering::SeqCst);
            let req = if op == Operation::VoiceLayers {
                crate::workspace::models::Request {
                    op,
                    workspace_id: Some(W.into()),
                    expected_revision: None,
                    operation_id: None,
                    data: json!({}),
                }
            } else {
                mutation(
                    &core,
                    op,
                    json!({"layers": [{"key": "builtin", "on": true}]}),
                )
            };
            let seen = done.clone();
            let other = tokio::spawn(async move { !seen.load(Ordering::SeqCst) });
            let (answer, ran_while_listing) = tokio::join!(core.request(req), other);
            answer.unwrap();
            assert!(
                ran_while_listing.unwrap(),
                "another task could not run while the listing was read"
            );
        }
    }
}
