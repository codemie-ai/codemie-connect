//! `ctx.store` (the plugin's own folder, `<data>/plugins/data/<id>/store/`) and `ctx.package` (its
//! installed files, read only). Paths are relative, of plain names (no `..`, no root), and never
//! pass through a link (PLUGIN-ENGINE.md §8). Connect's own files about the plugin live beside the
//! store, not in it, so nothing here can touch them.
use super::{at, bad, io_failed, permission, text, Granted, Services};
use crate::plugins::host::{ErrorCode, HostError};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

/// The plugin's store folder.
pub fn root(s: &Services, id: &str) -> PathBuf {
    s.data_of(id).join("store")
}

pub fn call(s: &Services, p: &Granted, name: &str, args: &Value) -> Result<Value, HostError> {
    let store = root(s, &p.id);
    match name {
        "store.read" => {
            let path = inside(&store, text(args, 0, "a path")?, false)?;
            read_text(&path)
        }
        "store.write" => {
            s.writable()?;
            let rel = text(args, 0, "a path")?;
            let content = at(args, 1)
                .as_str()
                .ok_or_else(|| bad("ctx.store.write takes text: JSON.stringify an object first"))?;
            let guard = super::cas::guard_of(at(args, 2))?;
            plain_top(rel)?;
            let path = inside(&store, rel, false)?;
            if path.is_dir() {
                return Err(bad(format!("“{rel}” is a folder")));
            }
            ensure_dirs(&store, &path)?;
            let _order = super::lock(&s.writes);
            super::cas::write(&path, rel, content.as_bytes(), &guard)?;
            Ok(Value::Null)
        }
        "store.list" => {
            let dir = inside(&store, at(args, 0).as_str().unwrap_or(""), true)?;
            Ok(json!(names(&dir)))
        }
        "store.remove" => {
            s.writable()?;
            let rel = text(args, 0, "a path")?;
            let path = inside(&store, rel, false)?;
            let removed = match std::fs::symlink_metadata(&path) {
                Ok(m) if m.is_dir() => std::fs::remove_dir_all(&path),
                Ok(_) => std::fs::remove_file(&path),
                Err(_) => Ok(()),
            };
            removed.map_err(|e| io_failed(&format!("remove “{rel}”"), &e))?;
            Ok(Value::Null)
        }
        "store.walk" => Err(bad("ctx.store.walk answers a promise")),
        "store.path" => {
            let path = inside(&store, at(args, 0).as_str().unwrap_or(""), true)?;
            ensure_dirs(&store, &store.join("_"))?;
            Ok(json!(path.display().to_string()))
        }
        "package.read" => match inside_package(p, text(args, 0, "a path")?)? {
            Some(f) if f.is_file() => read_text(&f),
            _ => Ok(Value::Null),
        },
        "package.list" => {
            let sub = at(args, 0).as_str().unwrap_or("");
            match inside_package(p, sub)? {
                Some(d) => Ok(json!(names(&d))),
                None => Ok(json!([])),
            }
        }
        _ => Err(super::unsupported(name)),
    }
}

/// `store.walk(path, {ext, hidden, max, sha})`: the store's files under `path`, relative to the
/// store, `[{path, size, mtime, sha?}]`, off the plugin's thread.
pub async fn walk(
    s: std::sync::Arc<Services>,
    p: std::sync::Arc<Granted>,
    args: Value,
) -> Result<Value, HostError> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = root(&s, &p.id);
        let start = inside(&store, at(&args, 0).as_str().unwrap_or(""), true)?;
        if !start.is_dir() {
            return Ok(json!([]));
        }
        let o = super::fs::WalkOpts::of(at(&args, 1), 20_000, 100_000);
        let base = dunce::canonicalize(&store).unwrap_or(store);
        let start = dunce::canonicalize(&start).unwrap_or(start);
        Ok(json!(super::fs::file_rows(&base, &start, &o)))
    })
    .await
    .map_err(|e| bad(e.to_string()))?
}

/// The components of a relative path of plain names: no root, no `.`/`..`, no NUL or
/// backslash. `""` is the folder itself when `allow_root`.
pub fn relative(rel: &str, allow_root: bool) -> Result<Vec<String>, HostError> {
    let rel = rel.trim_start_matches("./");
    if rel.is_empty() {
        return if allow_root {
            Ok(Vec::new())
        } else {
            Err(bad(
                "this needs a path inside the folder, not the folder itself",
            ))
        };
    }
    let refused = || permission(format!("“{rel}” isn't a relative path of plain names"));
    if rel.len() > 4096 || rel.contains(['\0', '\\']) || Path::new(rel).is_absolute() {
        return Err(refused());
    }
    let mut parts = Vec::new();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(name) if !odd_on_windows(&name.to_string_lossy()) => {
                parts.push(name.to_string_lossy().into_owned())
            }
            _ => return Err(refused()),
        }
    }
    if parts.is_empty() && !allow_root {
        return Err(refused());
    }
    Ok(parts)
}

/// On Windows, a name that opens something other than a file of that name: a device (`NUL`,
/// `com1.txt`), a stream of another file (`a.md:x`), or the name without its last dots and spaces.
fn odd_on_windows(name: &str) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let numbered = |device: &str| {
        let mut rest = stem.chars();
        let name: String = rest.by_ref().take(3).collect();
        name.eq_ignore_ascii_case(device)
            && matches!(rest.next(), Some('1'..='9' | '¹' | '²' | '³'))
            && rest.next().is_none()
    };
    name.contains(['<', '>', ':', '"', '|', '?', '*'])
        || name.ends_with(['.', ' '])
        || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
            .iter()
            .any(|d| stem.eq_ignore_ascii_case(d))
        || numbered("COM")
        || numbered("LPT")
}

/// Whether `path`, which ends in `part`, opens a file of another name: the short one NTFS gives a
/// long name (`GIT~1` is `.git`), which would pass every rule that goes by a name.
#[cfg(windows)]
fn short_name(path: &Path, part: &str) -> bool {
    part.contains('~')
        && std::fs::canonicalize(path).is_ok_and(|real| {
            real.file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase() != part.to_lowercase())
        })
}
#[cfg(not(windows))]
fn short_name(_path: &Path, _part: &str) -> bool {
    false
}

/// `rel` under `base`, refused when any part of the way is a link (or `base` itself is one).
pub fn inside(base: &Path, rel: &str, allow_root: bool) -> Result<PathBuf, HostError> {
    let parts = relative(rel, allow_root)?;
    let linked = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    if linked(base) {
        return Err(permission("the plugin's folder is a link"));
    }
    let mut path = base.to_path_buf();
    for part in parts {
        path.push(&part);
        if linked(&path) {
            return Err(permission(format!("“{rel}” passes through a link")));
        }
        if short_name(&path, &part) {
            return Err(permission(format!(
                "“{rel}” has a short file name in it: use the whole one"
            )));
        }
    }
    Ok(path)
}

/// A name at the store's top level is plain ASCII (Echo's rule), so the plugin's folder stays
/// readable on every disk.
fn plain_top(rel: &str) -> Result<(), HostError> {
    let top = rel.trim_start_matches("./").split('/').next().unwrap_or("");
    if top.is_empty()
        || !top
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(bad(format!(
            "“{top}”: a name at the store's top level is letters, digits, - _ and . only"
        )));
    }
    Ok(())
}

/// Creates the folders down to `path`'s parent, checking that none of them became a link.
fn ensure_dirs(base: &Path, path: &Path) -> Result<(), HostError> {
    let parent = path.parent().unwrap_or(base);
    std::fs::create_dir_all(parent).map_err(|e| io_failed("make its folder", &e))?;
    // Joined with `/`, the separator `relative` takes: `to_string_lossy` gives `a\b` on Windows,
    // which `relative` refuses as a backslash.
    let rel: Vec<String> = parent
        .strip_prefix(base)
        .unwrap_or(Path::new(""))
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    inside(base, &rel.join("/"), true).map(|_| ())
}

/// A file's text (`null` when it isn't there).
fn read_text(path: &Path) -> Result<Value, HostError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(json!(String::from_utf8_lossy(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(e) if path.is_dir() => Err(bad(format!(
            "“{}” is a folder ({e})",
            path.file_name().unwrap_or_default().to_string_lossy()
        ))),
        Err(e) => Err(io_failed("read it", &e)),
    }
}

/// The sorted names in a folder (none when it isn't there).
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// A file or folder of the plugin's own package, checked by its real path too (an installed
/// package holds no links, but it is checked again here).
fn inside_package(p: &Granted, rel: &str) -> Result<Option<PathBuf>, HostError> {
    let path = inside(&p.dir, rel, true)?;
    let (Ok(base), Ok(real)) = (dunce::canonicalize(&p.dir), dunce::canonicalize(&path)) else {
        return Ok(None);
    };
    if !real.starts_with(&base) {
        return Err(HostError::new(
            ErrorCode::Permission,
            format!("“{rel}” isn't in the plugin's package"),
        ));
    }
    Ok(Some(real))
}

#[cfg(test)]
mod tests {
    use super::super::testing::Env;
    use crate::plugins::host::{ErrorCode, Grants, PluginHost};
    use serde_json::{json, Value};
    use std::sync::Arc;

    #[cfg(windows)]
    #[test]
    fn names_windows_opens_as_something_else_are_refused() {
        for name in [
            "NUL",
            "con",
            "notes/aux.md",
            "COM1",
            "lpt9.txt",
            "COM¹",
            "conin$",
            "a.md:hidden",
            "secret.",
            "x/.git ",
            "what?.md",
        ] {
            assert!(super::relative(name, false).is_err(), "{name}");
        }
        for name in [
            "console.md",
            "com10.txt",
            "COM",
            "Ünïcode/ведомость.md",
            ".gitignore",
        ] {
            assert!(super::relative(name, false).is_ok(), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_short_name_is_refused_and_a_real_one_with_a_tilde_is_not() {
        let d = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(d.path()).unwrap();
        std::fs::create_dir(base.join(".git")).unwrap();
        std::fs::write(base.join(".git/config"), "x").unwrap();
        std::fs::write(base.join("draft~1.md"), "x").unwrap();
        assert!(super::inside(&base, ".git/config", false).is_ok());
        assert!(super::inside(&base, "draft~1.md", false).is_ok());
        assert!(super::inside(&base, "DRAFT~1.md", false).is_ok());
        assert!(super::inside(&base, "new~2.md", false).is_ok());
        // Some volumes keep no short names.
        if base.join("GIT~1/config").exists() {
            let e = super::inside(&base, "GIT~1/config", false).unwrap_err();
            assert_eq!(e.code, ErrorCode::Permission);
        } else {
            eprintln!("skipped: this volume has no short names");
        }
    }

    #[test]
    fn store_write_compares_and_creates_with_echos_words() {
        let env = Env::new();
        env.plugin("alpha", json!({}), json!([]));
        let call = |args: Value| env.call("alpha", "store.write", args);
        call(json!(["vaults.json", "[1]", {"createNew": true}])).unwrap();
        let e = call(json!(["vaults.json", "[2]", {"ifSha": null}])).unwrap_err();
        assert_eq!(e.message, "“vaults.json” is there already");
        let sha = super::super::cas::sha_hex(b"[0]");
        let e = call(json!(["vaults.json", "[2]", { "ifSha": sha }])).unwrap_err();
        assert_eq!(e.code, ErrorCode::PluginError);
        assert_eq!(
            e.message,
            "“vaults.json” changed since you read it: read it again"
        );
        let sha = super::super::cas::sha_hex(b"[1]");
        call(json!(["vaults.json", "[2]", { "ifSha": sha }])).unwrap();
        assert_eq!(
            env.call("alpha", "store.read", json!(["vaults.json"]))
                .unwrap(),
            json!("[2]")
        );
        assert_eq!(
            env.call("alpha", "crypto.sha256", json!(["abc"])).unwrap(),
            json!("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[tokio::test]
    async fn store_walk_lists_files_with_their_shas() {
        let env = Env::new();
        env.plugin("alpha", json!({}), json!([]));
        for (p, t) in [
            ("cache/snapshots/ab/x.md", "x"),
            ("cache/snapshots/ab/.obsidian/app.json", "{}"),
            ("cache/web/i.png", "png"),
            ("vaults.json", "[]"),
        ] {
            env.call("alpha", "store.write", json!([p, t])).unwrap();
        }
        let walk = |args: Value| {
            let env = &env;
            async move { env.call_async("alpha", "store.walk", args).await.unwrap() }
        };
        let all = walk(json!(["cache", {"sha": true}])).await;
        let paths: Vec<&str> = all
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect();
        assert_eq!(paths, ["cache/snapshots/ab/x.md", "cache/web/i.png"]);
        assert_eq!(all[0]["size"], 1);
        assert_eq!(all[0]["sha"], super::super::cas::sha_hex(b"x"));
        let hidden = walk(json!(["cache/snapshots", {"hidden": true}])).await;
        assert_eq!(hidden.as_array().unwrap().len(), 2);
        assert!(hidden[0].get("sha").is_none());
        let md = walk(json!(["", {"ext": ["md"]}])).await;
        assert_eq!(md.as_array().unwrap().len(), 1);
        assert_eq!(walk(json!(["nothing", {}])).await, json!([]));
        assert!(env
            .call_async("alpha", "store.walk", json!(["../x", {}]))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn store_update_reads_changes_and_writes_once() {
        let env = Env::new();
        let host = Arc::new(PluginHost::new(env.services.clone()));
        env.services.set_host(&host);
        env.plugin("alpha", json!({}), json!([]));
        let main = env.dir.path().join("main.js");
        std::fs::write(
            &main,
            r#"
            export function apply(ctx) {
              ctx.command('bump', () => [
                ctx.store.update('n.txt', (t) => String(Number(t || 0) + 1)),
                ctx.store.update('n.txt', (t) => String(Number(t) + 1)),
                ctx.store.update('n.txt', (t) => t),
                ctx.store.update('n.txt', () => undefined),
                ctx.crypto.sha256('abc'),
              ])
            }
            "#,
        )
        .unwrap();
        host.load("alpha", &main, Grants::default()).await.unwrap();
        let out = host.call("alpha", "bump", Value::Null).await.unwrap();
        assert_eq!(
            out,
            json!([
                "1",
                "2",
                "2",
                "2",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            ])
        );
        assert_eq!(
            env.call("alpha", "store.read", json!(["n.txt"])).unwrap(),
            json!("2")
        );
    }

    #[test]
    fn store_reads_writes_lists_and_removes_inside_its_own_folder() {
        let env = Env::new();
        env.plugin("alpha", json!({}), json!([]));
        env.plugin("beta", json!({}), json!([]));
        let call = |id: &str, name: &str, args: Value| env.call(id, name, args);
        assert_eq!(
            call("alpha", "store.read", json!(["state.json"])).unwrap(),
            Value::Null
        );
        call(
            "alpha",
            "store.write",
            json!(["runs/a/result.json", "{\"ok\":true}"]),
        )
        .unwrap();
        call("alpha", "store.write", json!(["runs/b.txt", "b"])).unwrap();
        assert_eq!(
            call("alpha", "store.read", json!(["runs/a/result.json"])).unwrap(),
            json!("{\"ok\":true}")
        );
        assert_eq!(
            call("alpha", "store.list", json!(["runs"])).unwrap(),
            json!(["a", "b.txt"])
        );
        assert_eq!(
            call("alpha", "store.list", json!(["nothing"])).unwrap(),
            json!([])
        );
        // Each plugin has its own store: beta sees nothing of alpha's.
        assert_eq!(
            call("beta", "store.read", json!(["runs/b.txt"])).unwrap(),
            Value::Null
        );
        let path = call("alpha", "store.path", json!(["vault"])).unwrap();
        let root = env.services.data_of("alpha").join("store");
        assert_eq!(path, json!(root.join("vault").display().to_string()));
        assert!(root.is_dir());
        call("alpha", "store.remove", json!(["runs"])).unwrap();
        call("alpha", "store.remove", json!(["gone"])).unwrap();
        assert_eq!(call("alpha", "store.list", json!([""])).unwrap(), json!([]));
        // Not the store itself, not outside it, not through a link, not a non-text write.
        for (name, args) in [
            ("store.remove", json!([""])),
            ("store.read", json!(["../settings.json"])),
            ("store.write", json!(["/etc/x", "x"])),
            ("store.write", json!(["a/../../x", "x"])),
            ("store.list", json!([".."])),
        ] {
            let e = call("alpha", name, args.clone()).unwrap_err();
            assert!(
                matches!(e.code, ErrorCode::Permission | ErrorCode::PluginError),
                "{name} {args}: {e}"
            );
        }
        assert!(call("alpha", "store.write", json!(["x.json", {"a": 1}])).is_err());
        assert!(call("alpha", "store.write", json!(["ünï/x", "x"])).is_err());
        #[cfg(unix)]
        {
            let outside = env.dir.path().join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            std::fs::write(outside.join("secret"), "s").unwrap();
            std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
            for (name, args) in [
                ("store.read", json!(["link/secret"])),
                ("store.write", json!(["link/new", "x"])),
                ("store.list", json!(["link"])),
            ] {
                let e = call("alpha", name, args).unwrap_err();
                assert_eq!(e.code, ErrorCode::Permission, "{name}: {e}");
            }
            assert!(!outside.join("new").exists());
        }
    }

    #[test]
    fn package_reads_only_its_own_files() {
        let env = Env::new();
        env.plugin_with(
            "alpha",
            json!({}),
            json!([]),
            json!([]),
            &[
                ("templates/a.md", "# A"),
                ("templates/b.md", "# B"),
                ("main.js", ""),
            ],
        );
        env.plugin_with(
            "beta",
            json!({}),
            json!([]),
            json!([]),
            &[("secret.md", "x")],
        );
        assert_eq!(
            env.call("alpha", "package.list", json!(["templates"]))
                .unwrap(),
            json!(["a.md", "b.md"])
        );
        assert_eq!(
            env.call("alpha", "package.read", json!(["templates/a.md"]))
                .unwrap(),
            json!("# A")
        );
        assert_eq!(
            env.call("alpha", "package.read", json!(["none.md"]))
                .unwrap(),
            Value::Null
        );
        let e = env
            .call(
                "alpha",
                "package.read",
                json!(["../../beta/1.0.0/secret.md"]),
            )
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::Permission);
    }
}
