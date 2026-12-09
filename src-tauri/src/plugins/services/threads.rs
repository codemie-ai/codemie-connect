//! Per-scope values (`ctx.threads.{get,set,list}`, `plugin-api.md` § Thread values and shared
//! values) and Connect's project/board scopes (`scopes_list`, `scope_save`, `scope_delete`).
//!
//! Connect keeps no Echo call threads (`ctx.echo.read("threads")` stays `[]`), while giving
//! plugins two kinds of scope ids (both plain `[a-z0-9-]`):
//! - automatic read-only project scopes `watch-<ns>-<code-lower>` synthesized from
//!   `<data>/plugins/shared/<ns>.json`'s `"watch"` array, answering `<ns>.project_codes` with
//!   `["<CODE>"]` so every watched project has a one-click filter pill on plugin dashboards;
//! - user-created named scopes in `<data>/plugins/scopes.json`, whose private and shared values
//!   live in `<data>/plugins/threads/<scope_id>.json` so multi-project groups and `thread.profile`
//!   filters (such as CRM account/pursuit scopes) persist across restarts.
use super::{at, bad, io_failed, permission, read_json, text, write_json, Granted, Services};
use crate::plugins::host::{ErrorCode, HostError};
use crate::plugins::registry::PluginPaths;
use crate::workspace::models::{Result as WsResult, WorkspaceError};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_KEY_CHARS: usize = 80;
const MAX_VALUE_BYTES: usize = 16 * 1024;
const MAX_KEYS_PER_SCOPE: usize = 64;
const MAX_PLUGIN_TOTAL_BYTES: usize = 4 * 1024 * 1024;
const MAX_SCOPES: usize = 100;
const MAX_WATCH_PER_NS: usize = 30;
const MAX_SCOPE_ID_LEN: usize = 80;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomScope {
    pub id: String,
    pub name: String,
    #[serde(alias = "created_at")]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutoScope {
    pub id: String,
    pub code: String,
    pub namespace: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScopesView {
    pub auto: Vec<AutoScope>,
    pub custom: Vec<CustomScope>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ScopesFile {
    #[serde(default = "default_format")]
    format: u32,
    #[serde(default)]
    scopes: Vec<CustomScope>,
}

fn default_format() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ThreadValuesFile {
    #[serde(default)]
    shared: Map<String, Value>,
    #[serde(default)]
    plugins: Map<String, Value>,
}

enum KeyKind<'a> {
    Private(&'a str),
    Shared { ns: &'a str, full: &'a str },
}

fn valid_ns(ns: &str) -> bool {
    !ns.is_empty()
        && ns.len() <= 40
        && ns
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_scope_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SCOPE_ID_LEN
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_watch_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 40
        && code.as_bytes()[0].is_ascii_alphanumeric()
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn watch_code_slug(code: &str) -> String {
    code.bytes()
        .map(|b| match b {
            b'A'..=b'Z' => (b + 32) as char,
            b'_' => '-',
            _ => b as char,
        })
        .collect()
}

fn parse_key(key: &str) -> Result<KeyKind<'_>, HostError> {
    if key.is_empty()
        || key.chars().count() > MAX_KEY_CHARS
        || key.contains(['/', '\\', '\0'])
        || key.chars().any(char::is_control)
    {
        return Err(bad(format!(
            "a thread key must be 1–{MAX_KEY_CHARS} characters"
        )));
    }
    if let Some((ns, name)) = key.split_once('.') {
        if !valid_ns(ns) || name.is_empty() || name.chars().count() > MAX_KEY_CHARS {
            return Err(bad(format!(
                "“{key}” isn't a shared key (<namespace>.<name>)"
            )));
        }
        Ok(KeyKind::Shared { ns, full: key })
    } else {
        Ok(KeyKind::Private(key))
    }
}

fn scopes_file(paths: &PluginPaths) -> PathBuf {
    paths.root.join("scopes.json")
}

fn threads_dir(paths: &PluginPaths) -> PathBuf {
    paths.root.join("threads")
}

fn thread_file(paths: &PluginPaths, scope_id: &str) -> PathBuf {
    threads_dir(paths).join(format!("{scope_id}.json"))
}

fn with_lock<T>(
    paths: &PluginPaths,
    f: impl FnOnce() -> Result<T, HostError>,
) -> Result<T, HostError> {
    paths
        .ensure_root()
        .map_err(|e| bad(format!("threads storage: {}", e.message)))?;
    let lock_path = paths.root.join("threads.lock");
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| io_failed("lock threads", &e))?;
    file.lock_exclusive()
        .map_err(|e| io_failed("lock threads", &e))?;
    let res = f();
    let _ = file.unlock();
    res
}

fn read_scopes(paths: &PluginPaths) -> Vec<CustomScope> {
    let raw = read_json(&scopes_file(paths), json!({}));
    serde_json::from_value::<ScopesFile>(raw)
        .map(|f| {
            f.scopes
                .into_iter()
                .filter(|s| valid_scope_id(&s.id) && !s.id.starts_with("watch-"))
                .collect()
        })
        .unwrap_or_default()
}

fn auto_scopes(paths: &PluginPaths) -> Vec<AutoScope> {
    let shared_dir = paths.root.join("shared");
    let Ok(entries) = std::fs::read_dir(&shared_dir) else {
        return Vec::new();
    };
    let mut namespaces: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let ns = name.strip_suffix(".json")?;
            valid_ns(ns).then(|| ns.to_string())
        })
        .collect();
    namespaces.sort();

    let mut out = Vec::new();
    let mut seen_ids: BTreeSet<String> = read_scopes(paths).into_iter().map(|s| s.id).collect();
    for ns in namespaces {
        let val = read_json(&shared_dir.join(format!("{ns}.json")), json!({}));
        let Some(arr) = val.get("watch").and_then(Value::as_array) else {
            continue;
        };
        let mut seen_codes = BTreeSet::new();
        for item in arr {
            if seen_codes.len() >= MAX_WATCH_PER_NS {
                break;
            }
            let Some(raw) = item.as_str() else {
                continue;
            };
            let code = raw.trim();
            if !valid_watch_code(code) || !seen_codes.insert(code.to_string()) {
                continue;
            }
            use sha2::{Digest, Sha256};
            let slug = watch_code_slug(code);
            let digest = Sha256::digest(format!("{ns}\0{code}").as_bytes());
            let suffix: String = digest.iter().take(3).map(|b| format!("{b:02x}")).collect();
            let prefix = format!("watch-{ns}-");
            let max_slug = MAX_SCOPE_ID_LEN.saturating_sub(prefix.len() + 1 + suffix.len());
            let trimmed = slug[..slug.len().min(max_slug)].trim_end_matches('-');
            let id = if trimmed.is_empty() {
                format!("{prefix}{suffix}")
            } else {
                format!("{prefix}{trimmed}-{suffix}")
            };
            if id.len() > MAX_SCOPE_ID_LEN || !seen_ids.insert(id.clone()) {
                continue;
            }
            out.push(AutoScope {
                id,
                code: code.to_string(),
                namespace: ns.clone(),
            });
        }
    }
    out
}

fn read_thread_strict(path: &Path) -> Result<ThreadValuesFile, HostError> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|_| bad("a thread's stored values aren't valid JSON")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ThreadValuesFile::default()),
        Err(e) => Err(io_failed("read thread values", &e)),
    }
}

fn read_thread_moving_corrupt(path: &Path) -> Result<ThreadValuesFile, HostError> {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(parsed) => Ok(parsed),
            Err(_) => {
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let aside = path.with_extension(format!("json.bad-{ts}"));
                let _ = std::fs::rename(path, aside);
                Ok(ThreadValuesFile::default())
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ThreadValuesFile::default()),
        Err(e) => Err(io_failed("read thread values", &e)),
    }
}

fn owner_bytes_across_scopes(
    paths: &PluginPaths,
    scopes: &[CustomScope],
    except_scope: &str,
    key_kind: &KeyKind<'_>,
    plugin_id: &str,
) -> usize {
    let mut total = 0usize;
    for sc in scopes {
        if sc.id == except_scope {
            continue;
        }
        let Ok(tf) = read_thread_strict(&thread_file(paths, &sc.id)) else {
            continue;
        };
        total += bucket_bytes(&tf, key_kind, plugin_id);
    }
    total
}

fn bucket_bytes(tf: &ThreadValuesFile, key_kind: &KeyKind<'_>, plugin_id: &str) -> usize {
    match key_kind {
        KeyKind::Private(_) => tf
            .plugins
            .get(plugin_id)
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(k, v)| k.len() + v.to_string().len())
                    .sum::<usize>()
            })
            .unwrap_or(0),
        KeyKind::Shared { ns, .. } => {
            let prefix = format!("{ns}.");
            tf.shared
                .iter()
                .filter(|(k, _)| k.starts_with(&prefix))
                .map(|(k, v)| k.len() + v.to_string().len())
                .sum()
        }
    }
}

pub fn call(s: &Services, p: &Granted, name: &str, args: &Value) -> Result<Value, HostError> {
    match name {
        "threads.get" => {
            let thread = text(args, 0, "a thread id")?;
            let key = text(args, 1, "a thread key")?;
            get(&s.paths, p, thread, key)
        }
        "threads.set" => {
            let thread = text(args, 0, "a thread id")?;
            let key = text(args, 1, "a thread key")?;
            let value = at(args, 2);
            set(s, p, thread, key, value)
        }
        "threads.list" => {
            let key = text(args, 0, "a thread key")?;
            list(&s.paths, p, key)
        }
        _ => Err(super::unsupported(name)),
    }
}

fn get(paths: &PluginPaths, p: &Granted, thread: &str, key: &str) -> Result<Value, HostError> {
    let kind = parse_key(key)?;
    if !valid_scope_id(thread) {
        return Ok(Value::Null);
    }
    if thread.starts_with("watch-") {
        if let KeyKind::Shared { ns, full } = kind {
            if full == format!("{ns}.project_codes") {
                if let Some(found) = auto_scopes(paths)
                    .into_iter()
                    .find(|a| a.id == thread && a.namespace == ns)
                {
                    return Ok(json!([found.code]));
                }
            }
        }
        return Ok(Value::Null);
    }
    let scopes = read_scopes(paths);
    if !scopes.iter().any(|sc| sc.id == thread) {
        return Ok(Value::Null);
    }
    let tf = read_thread_strict(&thread_file(paths, thread))?;
    Ok(match kind {
        KeyKind::Private(k) => tf
            .plugins
            .get(&p.id)
            .and_then(Value::as_object)
            .and_then(|m| m.get(k))
            .cloned()
            .unwrap_or(Value::Null),
        KeyKind::Shared { full, .. } => tf.shared.get(full).cloned().unwrap_or(Value::Null),
    })
}

fn list(paths: &PluginPaths, p: &Granted, key: &str) -> Result<Value, HostError> {
    let kind = parse_key(key)?;
    let scopes = read_scopes(paths);
    let mut items = Vec::new();
    for sc in scopes {
        let tf = read_thread_strict(&thread_file(paths, &sc.id))?;
        let found = match kind {
            KeyKind::Private(k) => tf
                .plugins
                .get(&p.id)
                .and_then(Value::as_object)
                .and_then(|m| m.get(k))
                .cloned(),
            KeyKind::Shared { full, .. } => tf.shared.get(full).cloned(),
        };
        if let Some(v) = found.filter(|v| !v.is_null()) {
            items.push(json!({"thread": sc.id, "value": v}));
        }
    }
    Ok(Value::Array(items))
}

fn set(
    s: &Services,
    p: &Granted,
    thread: &str,
    key: &str,
    value: &Value,
) -> Result<Value, HostError> {
    let kind = parse_key(key)?;
    if thread.starts_with("watch-") {
        return Err(permission(
            "watched project scopes are set in Settings and are read-only here",
        ));
    }
    if let KeyKind::Shared { ns, .. } = kind {
        if ns != p.namespace || !p.owns_namespace {
            return Err(permission(format!(
                "{} may set only its marketplace's shared values ({}.…)",
                p.id, p.namespace
            )));
        }
    }
    if !value.is_null() && value.to_string().len() > MAX_VALUE_BYTES {
        return Err(bad("a thread value is 16 KB of JSON at most"));
    }
    if !valid_scope_id(thread) {
        return Err(bad(format!("thread “{thread}” isn't there")));
    }
    s.writable()?;

    let mut changed_shared_ns: Option<&str> = None;
    with_lock(&s.paths, || {
        let scopes = read_scopes(&s.paths);
        if !scopes.iter().any(|sc| sc.id == thread) {
            return Err(bad(format!("thread “{thread}” isn't there")));
        }
        let path = thread_file(&s.paths, thread);
        let mut tf = read_thread_moving_corrupt(&path)?;

        match kind {
            KeyKind::Private(k) => {
                let entry = tf
                    .plugins
                    .entry(p.id.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
                if !entry.is_object() {
                    *entry = Value::Object(Map::new());
                }
                let map = entry.as_object_mut().expect("object");
                let before = map.get(k).cloned().unwrap_or(Value::Null);
                if &before == value {
                    return Ok(());
                }
                if value.is_null() {
                    map.remove(k);
                    if map.is_empty() {
                        tf.plugins.remove(&p.id);
                    }
                } else {
                    if !map.contains_key(k) && map.len() >= MAX_KEYS_PER_SCOPE {
                        return Err(HostError::new(
                            ErrorCode::Limit,
                            format!("a plugin keeps {MAX_KEYS_PER_SCOPE} keys per thread at most"),
                        ));
                    }
                    map.insert(k.to_string(), value.clone());
                    let total = owner_bytes_across_scopes(&s.paths, &scopes, thread, &kind, &p.id)
                        + bucket_bytes(&tf, &kind, &p.id);
                    if total > MAX_PLUGIN_TOTAL_BYTES {
                        return Err(HostError::new(
                            ErrorCode::Limit,
                            "a plugin keeps 4 MB of thread values at most",
                        ));
                    }
                }
            }
            KeyKind::Shared { ns, full } => {
                let prefix = format!("{ns}.");
                let before = tf.shared.get(full).cloned().unwrap_or(Value::Null);
                if &before == value {
                    return Ok(());
                }
                if value.is_null() {
                    tf.shared.remove(full);
                } else {
                    let ns_count = tf.shared.keys().filter(|k| k.starts_with(&prefix)).count();
                    if !tf.shared.contains_key(full) && ns_count >= MAX_KEYS_PER_SCOPE {
                        return Err(HostError::new(
                            ErrorCode::Limit,
                            format!(
                                "a namespace keeps {MAX_KEYS_PER_SCOPE} shared keys per thread at most"
                            ),
                        ));
                    }
                    tf.shared.insert(full.to_string(), value.clone());
                    let total = owner_bytes_across_scopes(&s.paths, &scopes, thread, &kind, &p.id)
                        + bucket_bytes(&tf, &kind, &p.id);
                    if total > MAX_PLUGIN_TOTAL_BYTES {
                        return Err(HostError::new(
                            ErrorCode::Limit,
                            "a namespace keeps 4 MB of shared thread values at most",
                        ));
                    }
                }
                changed_shared_ns = Some(ns);
            }
        }

        let raw = serde_json::to_value(&tf).map_err(|e| bad(e.to_string()))?;
        write_json(&path, &raw)
    })?;

    if let Some(ns) = changed_shared_ns {
        let others: Vec<String> = s
            .loaded()
            .iter()
            .filter(|g| g.namespace == ns && g.id != p.id)
            .map(|g| g.id.clone())
            .collect();
        if let (false, Ok(host)) = (others.is_empty(), s.host()) {
            host.emit_to(
                &others,
                "shared_changed",
                json!({"namespace": ns, "key": key, "thread": thread, "by": p.id}),
            );
        }
    }
    Ok(Value::Null)
}

fn slug_scope_name(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if out.len() >= 32 {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "custom".to_string()
    } else {
        out
    }
}

fn ws_err(e: HostError) -> WorkspaceError {
    WorkspaceError::new(e.code.as_str(), e.message)
}

pub fn list_scopes(paths: &PluginPaths) -> WsResult<ScopesView> {
    Ok(ScopesView {
        auto: auto_scopes(paths),
        custom: read_scopes(paths),
    })
}

/// Custom scopes formatted as Echo's `echo.read("threads")` rows (`{id, name, client, stage, group, profile}`).
pub fn echo_threads(paths: &PluginPaths) -> Value {
    let rows: Vec<Value> = read_scopes(paths)
        .into_iter()
        .map(|s| {
            json!({
                "id": s.id,
                "name": s.name,
                "client": null,
                "stage": null,
                "group": "pursuit",
                "profile": null,
            })
        })
        .collect();
    Value::Array(rows)
}

pub fn save_scope(paths: &PluginPaths, id: Option<&str>, name: &str) -> WsResult<CustomScope> {
    let clean = name.trim();
    if clean.is_empty() || clean.chars().count() > 60 || clean.chars().any(char::is_control) {
        return Err(WorkspaceError::new(
            "validation",
            "Give the scope a name of 1 to 60 characters.",
        ));
    }
    if let Some(existing_id) = id.map(str::trim).filter(|s| !s.is_empty()) {
        if !valid_scope_id(existing_id) || existing_id.starts_with("watch-") {
            return Err(WorkspaceError::new("validation", "Invalid scope id."));
        }
    }
    with_lock(paths, || {
        let mut scopes = read_scopes(paths);
        let saved = match id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(existing_id) => {
                if !valid_scope_id(existing_id) || existing_id.starts_with("watch-") {
                    return Err(HostError::new(ErrorCode::PluginError, "Invalid scope id."));
                }
                let Some(found) = scopes.iter_mut().find(|s| s.id == existing_id) else {
                    return Err(HostError::new(
                        ErrorCode::NotFound,
                        "That scope no longer exists.",
                    ));
                };
                found.name = clean.to_string();
                found.clone()
            }
            None => {
                if scopes.len() >= MAX_SCOPES {
                    return Err(HostError::new(
                        ErrorCode::Limit,
                        format!("Connect keeps at most {MAX_SCOPES} custom scopes."),
                    ));
                }
                let slug = slug_scope_name(clean);
                let short = &uuid::Uuid::new_v4().simple().to_string()[..6];
                let mut candidate = format!("scope-{slug}-{short}");
                while scopes.iter().any(|s| s.id == candidate) {
                    let next = &uuid::Uuid::new_v4().simple().to_string()[..6];
                    candidate = format!("scope-{slug}-{next}");
                }
                let created = CustomScope {
                    id: candidate,
                    name: clean.to_string(),
                    created_at: chrono::Utc::now().to_rfc3339(),
                };
                scopes.push(created.clone());
                created
            }
        };
        let file_val = serde_json::to_value(ScopesFile { format: 1, scopes })
            .map_err(|e| bad(e.to_string()))?;
        write_json(&scopes_file(paths), &file_val)?;
        Ok(saved)
    })
    .map_err(ws_err)
}

pub fn delete_scope(paths: &PluginPaths, id: &str) -> WsResult<Value> {
    let trimmed = id.trim();
    if !valid_scope_id(trimmed) || trimmed.starts_with("watch-") {
        return Err(WorkspaceError::new("validation", "Invalid scope id."));
    }
    with_lock(paths, || {
        let before = read_scopes(paths);
        let scopes: Vec<CustomScope> = before.into_iter().filter(|s| s.id != trimmed).collect();
        let file_val = serde_json::to_value(ScopesFile { format: 1, scopes })
            .map_err(|e| bad(e.to_string()))?;
        write_json(&scopes_file(paths), &file_val)?;
        let tf = thread_file(paths, trimmed);
        match std::fs::remove_file(&tf) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_failed("remove scope values", &e)),
        }
        Ok(json!({"deleted": trimmed}))
    })
    .map_err(ws_err)
}

/// Removes a deleted plugin's private `plugins[plugin_id]` bucket from every custom scope file.
pub fn purge_plugin_data(paths: &PluginPaths, plugin_id: &str) -> WsResult<()> {
    with_lock(paths, || {
        let dir = threads_dir(paths);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Ok(mut tf) = read_thread_strict(&path) else {
                continue;
            };
            if tf.plugins.remove(plugin_id).is_some() {
                let raw = serde_json::to_value(&tf).map_err(|e| bad(e.to_string()))?;
                write_json(&path, &raw)?;
            }
        }
        Ok(())
    })
    .map_err(ws_err)
}

#[cfg(test)]
mod tests {
    use super::super::testing::Env;
    use super::*;
    use crate::plugins::host::{Grants, PluginHost};
    use std::sync::Arc;

    #[test]
    fn threads_private_and_shared_values_round_trip_and_enforce_limits() {
        let env = Env::new();
        env.plugin("alpha", json!({}), json!([]));
        env.plugin("beta", json!({}), json!([]));

        let created = save_scope(&env.services.paths, None, "AI Unit").unwrap();
        assert!(created.id.starts_with("scope-ai-unit-"));
        assert_eq!(
            list_scopes(&env.services.paths).unwrap().custom,
            vec![created.clone()]
        );

        // Unknown thread is refused on set, null on get.
        let missing = env
            .call("alpha", "threads.set", json!(["scope-missing", "k", 1]))
            .unwrap_err();
        assert_eq!(missing.code, ErrorCode::PluginError);
        assert_eq!(
            env.call("alpha", "threads.get", json!(["scope-missing", "k"]))
                .unwrap(),
            Value::Null
        );

        // Private keys stay isolated per plugin.
        env.call(
            "alpha",
            "threads.set",
            json!([&created.id, "filter", {"n": 2}]),
        )
        .unwrap();
        assert_eq!(
            env.call("alpha", "threads.get", json!([&created.id, "filter"]))
                .unwrap(),
            json!({"n": 2})
        );
        assert_eq!(
            env.call("beta", "threads.get", json!([&created.id, "filter"]))
                .unwrap(),
            Value::Null
        );
        assert_eq!(
            env.call("alpha", "threads.list", json!(["filter"]))
                .unwrap(),
            json!([{"thread": created.id, "value": {"n": 2}}])
        );

        // Null removes the key.
        env.call("alpha", "threads.set", json!([&created.id, "filter", null]))
            .unwrap();
        assert_eq!(
            env.call("alpha", "threads.list", json!(["filter"]))
                .unwrap(),
            json!([])
        );

        // Value > 16 KB is refused.
        let huge = "x".repeat(MAX_VALUE_BYTES + 1);
        let too_big = env
            .call("alpha", "threads.set", json!([&created.id, "big", huge]))
            .unwrap_err();
        assert_eq!(too_big.code, ErrorCode::PluginError);

        // 64 keys per scope per plugin cap.
        for i in 0..MAX_KEYS_PER_SCOPE {
            env.call(
                "alpha",
                "threads.set",
                json!([&created.id, format!("k-{i}"), i]),
            )
            .unwrap();
        }
        let over_keys = env
            .call("alpha", "threads.set", json!([&created.id, "k-extra", 99]))
            .unwrap_err();
        assert_eq!(over_keys.code, ErrorCode::Limit);

        // Corrupted thread file fails get/list and is moved aside on next set.
        std::fs::write(thread_file(&env.services.paths, &created.id), b"{not json").unwrap();
        assert!(env
            .call("alpha", "threads.get", json!([&created.id, "k-0"]))
            .is_err());
        env.call("alpha", "threads.set", json!([&created.id, "fresh", true]))
            .unwrap();
        assert_eq!(
            env.call("alpha", "threads.get", json!([&created.id, "fresh"]))
                .unwrap(),
            json!(true)
        );

        // Deleting a scope drops its values.
        delete_scope(&env.services.paths, &created.id).unwrap();
        assert_eq!(
            env.call("alpha", "threads.list", json!(["fresh"])).unwrap(),
            json!([])
        );

        // Purging a removed plugin drops only that plugin's private bucket across scopes.
        let kept = save_scope(&env.services.paths, None, "Kept").unwrap();
        env.call("alpha", "threads.set", json!([&kept.id, "priv", 1]))
            .unwrap();
        env.call("beta", "threads.set", json!([&kept.id, "priv", 2]))
            .unwrap();
        purge_plugin_data(&env.services.paths, "alpha").unwrap();
        assert_eq!(
            env.call("alpha", "threads.get", json!([&kept.id, "priv"]))
                .unwrap(),
            Value::Null
        );
        assert_eq!(
            env.call("beta", "threads.get", json!([&kept.id, "priv"]))
                .unwrap(),
            json!(2)
        );
    }

    #[test]
    fn threads_auto_watch_scopes_are_read_only_and_user_scopes_enforce_namespace_owner() {
        let env = Env::new();
        env.plugin("owner", json!({}), json!([]));
        env.plugin("reader", json!({}), json!([]));
        env.plugin("copycat", json!({}), json!([]));
        let mut copycat = (*env.services.granted("copycat").unwrap()).clone();
        copycat.owns_namespace = false;
        env.services.register(copycat);

        // Seed shared/<ns>.json with watched codes (invalid entries are ignored; underscore vs
        // hyphen codes produce distinct watch-* scope ids).
        env.call(
            "owner",
            "shared.set",
            json!([
                "acme.watch",
                ["PRJ-ONE", "PRJ_ONE", "PRJ-TWO", "PRJ-ONE", "bad/code", ""]
            ]),
        )
        .unwrap();

        let scopes = list_scopes(&env.services.paths).unwrap();
        assert_eq!(scopes.auto.len(), 3);
        assert!(scopes.auto[0].id.starts_with("watch-acme-prj-one-"));
        assert_eq!(scopes.auto[0].code, "PRJ-ONE");
        assert_eq!(scopes.auto[1].code, "PRJ_ONE");
        assert_ne!(scopes.auto[1].id, scopes.auto[0].id);
        assert!(scopes.auto[1].id.starts_with("watch-acme-prj-one-"));
        assert!(scopes.auto[2].id.starts_with("watch-acme-prj-two-"));
        let prj_one_id = scopes.auto[0].id.clone();
        assert_eq!(
            env.call(
                "reader",
                "threads.get",
                json!([&prj_one_id, "acme.project_codes"]),
            )
            .unwrap(),
            json!(["PRJ-ONE"])
        );
        assert_eq!(
            env.call(
                "reader",
                "threads.get",
                json!([&scopes.auto[1].id, "acme.project_codes"]),
            )
            .unwrap(),
            json!(["PRJ_ONE"])
        );
        // Auto-watch scopes do not appear in threads.list (so plugins don't double-count watched codes).
        assert_eq!(
            env.call("reader", "threads.list", json!(["acme.project_codes"]))
                .unwrap(),
            json!([])
        );
        // Writes to watch-* scopes are refused with Permission.
        let ro = env
            .call(
                "owner",
                "threads.set",
                json!([&prj_one_id, "acme.project_codes", ["X"]]),
            )
            .unwrap_err();
        assert_eq!(ro.code, ErrorCode::Permission);

        // Cross-namespace boundary (`team` + `OPS-API` vs `team-ops` + `API`) never collides.
        let shared_dir = env.services.paths.root.join("shared");
        std::fs::write(shared_dir.join("team.json"), r#"{"watch":["OPS-API"]}"#).unwrap();
        std::fs::write(shared_dir.join("team-ops.json"), r#"{"watch":["API"]}"#).unwrap();
        let multi = list_scopes(&env.services.paths).unwrap();
        let team_sc = multi.auto.iter().find(|s| s.namespace == "team").unwrap();
        let team_ops_sc = multi
            .auto
            .iter()
            .find(|s| s.namespace == "team-ops")
            .unwrap();
        assert_ne!(team_sc.id, team_ops_sc.id);

        // On a custom scope, owner can write acme.project_codes, reader can read it, copycat cannot write it.
        let custom = save_scope(&env.services.paths, None, "Group A").unwrap();
        env.call(
            "owner",
            "threads.set",
            json!([&custom.id, "acme.project_codes", ["PRJ-ONE", "PRJ-TWO"]]),
        )
        .unwrap();
        assert_eq!(
            env.call(
                "reader",
                "threads.get",
                json!([&custom.id, "acme.project_codes"]),
            )
            .unwrap(),
            json!(["PRJ-ONE", "PRJ-TWO"])
        );
        let denied = env
            .call(
                "copycat",
                "threads.set",
                json!([&custom.id, "acme.project_codes", ["OTHER"]]),
            )
            .unwrap_err();
        assert_eq!(denied.code, ErrorCode::Permission);
    }

    #[tokio::test]
    async fn host_ctx_threads_get_set_list_works_from_js() {
        let env = Env::new();
        let scope = save_scope(&env.services.paths, None, "Board One").unwrap();
        let main = env.dir.path().join("main.js");
        std::fs::write(
            &main,
            r#"
            export function apply(ctx) {
              ctx.command('roundtrip', (a) => {
                ctx.threads.set(a.id, 'scope', { accounts: ['A1'] })
                return {
                  got: ctx.threads.get(a.id, 'scope'),
                  listed: ctx.threads.list('scope'),
                  setStageType: typeof ctx.threads.setStage,
                }
              })
            }
            "#,
        )
        .unwrap();
        env.plugin("crm", json!({}), json!([]));
        let host = Arc::new(PluginHost::new(env.services.clone()));
        env.services.set_host(&host);
        host.load("crm", &main, Grants::default()).await.unwrap();

        let out = host
            .call("crm", "roundtrip", json!({"id": scope.id}))
            .await
            .unwrap();
        assert_eq!(out["got"], json!({"accounts": ["A1"]}));
        assert_eq!(
            out["listed"],
            json!([{"thread": scope.id, "value": {"accounts": ["A1"]}}])
        );
        assert_eq!(out["setStageType"], json!("undefined"));
    }

    #[tokio::test]
    async fn threads_set_shared_emits_shared_changed_with_thread_to_namespace_peers() {
        let env = Env::new();
        let scope = save_scope(&env.services.paths, None, "Shared Scope").unwrap();
        let owner_js = env.dir.path().join("owner.js");
        let peer_js = env.dir.path().join("peer.js");
        std::fs::write(
            &owner_js,
            r#"
            export function apply(ctx) {
              ctx.command('write_codes', (a) => {
                ctx.threads.set(a.id, 'acme.project_codes', ['PRJ-ONE']);
                return true;
              });
            }
            "#,
        )
        .unwrap();
        std::fs::write(
            &peer_js,
            r#"
            export function apply(ctx) {
              const seen = [];
              ctx.on('shared_changed', (ev) => { seen.push(ev); });
              ctx.command('events', () => seen);
            }
            "#,
        )
        .unwrap();
        env.plugin("acme", json!({}), json!([]));
        env.plugin(
            "acme-staffing",
            json!({"events": {"on": ["shared_changed"]}}),
            json!([]),
        );
        let mut peer_grant = (*env.services.granted("acme-staffing").unwrap()).clone();
        peer_grant.namespace = "acme".into();
        peer_grant.owns_namespace = false;
        env.services.register(peer_grant);

        let host = Arc::new(PluginHost::new(env.services.clone()));
        env.services.set_host(&host);
        host.load("acme", &owner_js, Grants::default())
            .await
            .unwrap();
        let peer_grants = Grants {
            events: ["shared_changed".to_string()].into(),
        };
        host.load("acme-staffing", &peer_js, peer_grants)
            .await
            .unwrap();

        host.call("acme", "write_codes", json!({"id": scope.id}))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        let seen = host
            .call("acme-staffing", "events", Value::Null)
            .await
            .unwrap();
        assert_eq!(
            seen,
            json!([{
                "namespace": "acme",
                "key": "acme.project_codes",
                "thread": scope.id,
                "by": "acme",
            }])
        );
    }
}
