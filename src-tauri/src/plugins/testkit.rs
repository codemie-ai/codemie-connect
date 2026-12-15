//! Synthetic plugins and marketplaces for the plugin tests: temp folders only, never the network.
use super::git::{Git, GitAuth};
use super::manifest::MANIFEST_FILE;
use super::market::{self, CATALOG_FILE};
use super::registry::{Market, PluginPaths};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A data root, a private root and a folder for a local marketplace, in one temp folder.
pub struct Env {
    pub dir: tempfile::TempDir,
    pub paths: PluginPaths,
    pub private: PathBuf,
    /// Where `local_market` writes its marketplace.
    pub market: PathBuf,
}

pub fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let private = dir.path().join("private");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&private).unwrap();
    Env {
        paths: PluginPaths::new(&data, &private),
        market: dir.path().join("market"),
        private,
        dir,
    }
}

/// Puts a made-up path (`shown`) in place of each temporary folder (`real`) in every string of
/// `value`, in the order given, so the more specific folder goes first. On Windows the rest of
/// such a path then takes `/`, so a fixture written there is the one written on macOS.
pub fn pin_paths(value: &mut Value, places: &[(&Path, &str)]) {
    match value {
        Value::String(s) => {
            let mut pinned = false;
            for (real, shown) in places {
                let real = real.to_string_lossy();
                if s.contains(real.as_ref()) {
                    *s = s.replace(real.as_ref(), shown);
                    pinned = true;
                }
            }
            if pinned && cfg!(windows) {
                *s = s.replace('\\', "/");
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| pin_paths(v, places)),
        Value::Object(fields) => fields.values_mut().for_each(|v| pin_paths(v, places)),
        _ => {}
    }
}

/// Checks `ui/test/fixtures/contract/<name>` against a real answer, or writes it with
/// `UPDATE_CONTRACT_FIXTURES=1` (the UI's fixtures and the browser mock read these files).
pub fn contract_fixture(name: &str, value: &Value) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/test/fixtures/contract");
    let text = serde_json::to_string_pretty(value).unwrap() + "\n";
    let path = dir.join(name);
    if std::env::var("UPDATE_CONTRACT_FIXTURES").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, &text).unwrap();
    } else {
        let saved = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            saved, text,
            "{name} is stale: run UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures"
        );
    }
}

/// A manifest asking for nothing, with a host and a client half.
pub fn manifest(id: &str, version: &str) -> Value {
    let mut name = id.to_string();
    name[..1].make_ascii_uppercase();
    json!({
        "id": id, "name": name, "version": version, "echo": ">=0.9.9",
        "summary": format!("The {id} test plugin"), "main": "main.js", "client": "client.js",
    })
}

/// Writes a plugin folder: its manifest, `main.js`, `client.js` and `icon.svg`.
pub fn write_plugin(dir: &Path, manifest: Value) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join(MANIFEST_FILE),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("main.js"), "export function start(ctx) {}\n").unwrap();
    std::fs::write(dir.join("client.js"), "export function apply(ctx) {}\n").unwrap();
    std::fs::write(
        dir.join("icon.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n",
    )
    .unwrap();
}

/// Writes `<root>/echo-marketplace.json` listing `(id, source)`; the first one is featured.
pub fn write_catalog(root: &Path, name: &str, entries: &[(&str, &str)]) {
    std::fs::create_dir_all(root).unwrap();
    let plugins: Vec<Value> = entries
        .iter()
        .map(|(id, source)| json!({"id": id, "source": source, "categories": ["test"]}))
        .collect();
    let featured: Vec<&str> = entries.iter().take(1).map(|(id, _)| *id).collect();
    let catalog = json!({"name": name, "owner": "tests", "featured": featured, "plugins": plugins});
    std::fs::write(
        root.join(CATALOG_FILE),
        serde_json::to_vec_pretty(&catalog).unwrap(),
    )
    .unwrap();
}

/// A local marketplace named `local` at `env.market` offering these manifests (each under
/// `plugins/<id>`), added to the registry.
pub fn local_market(env: &Env, manifests: &[Value]) -> Market {
    let mut entries = Vec::new();
    for m in manifests {
        let id = m["id"].as_str().unwrap().to_string();
        write_plugin(&env.market.join("plugins").join(&id), m.clone());
        entries.push((id.clone(), format!("./plugins/{id}")));
    }
    let entries: Vec<(&str, &str)> = entries
        .iter()
        .map(|(id, s)| (id.as_str(), s.as_str()))
        .collect();
    write_catalog(&env.market, "local", &entries);
    market::add(&env.paths, &NoGit, env.market.to_str().unwrap()).unwrap()
}

/// A check plugin for the tests (spec Design 10): its check script is declared `readonly`, and
/// its check `run(value)` calls it with `["--", value]` and `{timeout}`, then answers what the
/// script printed (JSON). `CHECK_SCRIPT` answers by the value; set `script` for another. With
/// [`CheckPlugin::ps1`] it calls `check.ps1` instead, with no args and the value as
/// `{checkValue}`.
pub struct CheckPlugin {
    /// The check's id, named in `uses.checks.ids` and provided.
    pub check: String,
    /// The `{timeout}` the check calls its script with, and the script's declared timeout.
    pub timeout: u64,
    /// The `sh` script's text.
    pub script: String,
    /// Whether the check runs `check.ps1` (Windows) rather than `check.sh`.
    pub ps1: bool,
}

/// The default check script, by the value after `--`: `yes…` and `no…` answer yes and no,
/// `slow` sleeps 40 s before answering yes, `maybe` answers an unknown result, `long` a note
/// of 500 chars, `fail` an error; anything else answers error. First (spec Design 10) it
/// forwards the value to `forward.sh`, the "second program", whose argv (`["--", value]`) it
/// records one per line into `$ECHO_PLUGIN_CACHE/argv.log`, never into its own stdout, so a
/// test can assert the value arrived as one argv operand without disturbing this JSON answer.
pub const CHECK_SCRIPT: &str = r#"#!/bin/sh
[ "$1" = "--" ] && shift
sh "$(dirname "$0")/forward.sh" -- "$1" > "$ECHO_PLUGIN_CACHE/argv.log" 2>/dev/null || true
case "$1" in
  yes*) echo '{"result":"yes","note":"found it"}' ;;
  no*) echo '{"result":"no","note":"no such project"}' ;;
  slow) sleep 40; echo '{"result":"yes","note":"slow"}' ;;
  maybe) echo '{"result":"maybe"}' ;;
  long) printf '{"result":"yes","note":"%s"}\n' "$(head -c 500 /dev/zero | tr '\0' x)" ;;
  *) echo '{"result":"error","note":"cannot tell"}' ;;
esac
"#;

/// The `.ps1` variant of [`CHECK_SCRIPT`] (spec Design 1, 5): reads the value from
/// `CONNECT_CHECK_VALUE`, records its own arg count and the value into
/// `$ECHO_PLUGIN_CACHE/argv.log`, and answers `yes…`/`no…` as yes and no, anything else error.
pub const CHECK_SCRIPT_PS1: &str = r#"$v = $env:CONNECT_CHECK_VALUE
"argc=$($args.Count)", "val=$v" | Set-Content -LiteralPath (Join-Path $env:ECHO_PLUGIN_CACHE 'argv.log')
if ($v -like 'yes*') { '{"result":"yes","note":"found it"}' }
elseif ($v -like 'no*') { '{"result":"no","note":"no such project"}' }
else { '{"result":"error","note":"cannot tell"}' }
"#;

/// The "second program" (spec Design 10): echoes its own argv, one per line.
pub const CHECK_FORWARD_SCRIPT: &str = r#"#!/bin/sh
for a in "$@"; do
  printf '%s\n' "$a"
done
"#;

impl CheckPlugin {
    pub fn new(check: &str) -> CheckPlugin {
        CheckPlugin {
            check: check.to_string(),
            timeout: 25,
            script: CHECK_SCRIPT.to_string(),
            ps1: false,
        }
    }

    /// Runs `check.ps1` with the value as `{checkValue}` instead of `check.sh` with `["--", value]`.
    #[cfg_attr(not(windows), allow(dead_code))] // only the Windows test runs a `.ps1` check
    pub fn ps1(mut self) -> CheckPlugin {
        self.ps1 = true;
        self
    }

    fn script_path(&self) -> &'static str {
        if self.ps1 {
            "scripts/check.ps1"
        } else {
            "scripts/check.sh"
        }
    }

    pub fn timeout(mut self, secs: u64) -> CheckPlugin {
        self.timeout = secs;
        self
    }

    /// The manifest's `uses`: the `readonly` check script and the check's id.
    pub fn uses(&self) -> Value {
        json!({
            "scripts": [{
                "skill": "check", "script": self.script_path(),
                "readonly": true, "timeout": self.timeout,
            }],
            "checks": {"ids": [self.check]},
        })
    }

    /// `main.js`: provides the check (a refused provide doesn't fail the load).
    pub fn main_js(&self) -> String {
        let call = if self.ps1 {
            format!(
                "ctx.scripts.run('check', 'scripts/check.ps1', [], {{ timeout: {}, checkValue: value }})",
                self.timeout
            )
        } else {
            format!(
                "ctx.scripts.run('check', 'scripts/check.sh', ['--', value], {{ timeout: {} }})",
                self.timeout
            )
        };
        format!(
            r#"export function apply(ctx) {{
  try {{
    ctx.checks.provide({check}, {{
      label: 'Project exists',
      input: {{ name: 'code', description: 'The CodeMie project code' }},
      run: async (value) => {{
        const r = await {call}
        return JSON.parse(r.stdout)
      }},
    }})
  }} catch (e) {{}}
}}
"#,
            check = serde_json::to_string(&self.check).unwrap(),
        )
    }

    /// Writes the check script, its "second program" `forward.sh` and the `.ps1` variant into the
    /// plugin package at `pkg`.
    pub fn write_script(&self, pkg: &Path) {
        let script = pkg.join("agent/skills/check/scripts/check.sh");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, &self.script).unwrap();
        std::fs::write(
            script.parent().unwrap().join("forward.sh"),
            CHECK_FORWARD_SCRIPT,
        )
        .unwrap();
        std::fs::write(script.parent().unwrap().join("check.ps1"), CHECK_SCRIPT_PS1).unwrap();
    }
}

/// How many entries a folder has (0 when it isn't there).
pub fn count(dir: &Path) -> usize {
    std::fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

/// For tests that must never fetch.
pub struct NoGit;
impl Git for NoGit {
    fn clone_at(
        &self,
        url: &str,
        _: Option<&str>,
        _: &Path,
        _: &GitAuth,
    ) -> Result<String, String> {
        panic!("a test tried to fetch {url}");
    }
}

/// "Clones" any address by copying one folder, and records what it was asked.
pub struct FakeGit {
    from: PathBuf,
    state: Mutex<FakeState>,
}

struct FakeState {
    calls: Vec<(String, Option<String>)>,
    auth_calls: Vec<(String, Option<String>, GitAuth)>,
    commit: String,
    fail: Option<String>,
    fail_without_auth: Option<String>,
}

impl FakeGit {
    pub fn new(from: &Path, commit: &str) -> Self {
        Self {
            from: from.to_path_buf(),
            state: Mutex::new(FakeState {
                calls: Vec::new(),
                auth_calls: Vec::new(),
                commit: commit.into(),
                fail: None,
                fail_without_auth: None,
            }),
        }
    }
    pub fn calls(&self) -> Vec<(String, Option<String>)> {
        self.state.lock().unwrap().calls.clone()
    }
    pub fn auth_calls(&self) -> Vec<(String, Option<String>, GitAuth)> {
        self.state.lock().unwrap().auth_calls.clone()
    }
    pub fn set_commit(&self, commit: &str) {
        self.state.lock().unwrap().commit = commit.into();
    }
    pub fn fail_with(&self, why: &str) {
        self.state.lock().unwrap().fail = Some(why.into());
    }
    pub fn require_auth(&self, why: Option<&str>) {
        self.state.lock().unwrap().fail_without_auth = why.map(str::to_string);
    }
}

impl Git for FakeGit {
    fn clone_at(
        &self,
        url: &str,
        reference: Option<&str>,
        dest: &Path,
        auth: &GitAuth,
    ) -> Result<String, String> {
        let mut state = self.state.lock().unwrap();
        state
            .calls
            .push((url.to_string(), reference.map(str::to_string)));
        state
            .auth_calls
            .push((url.to_string(), reference.map(str::to_string), auth.clone()));
        if let Some(why) = &state.fail {
            return Err(why.clone());
        }
        if matches!(auth, GitAuth::None) {
            if let Some(why) = &state.fail_without_auth {
                return Err(why.clone());
            }
        }
        copy_dir(&self.from, dest);
        Ok(state.commit.clone())
    }

    fn user_helpers(&self, _url: &str) -> Result<GitAuth, String> {
        Ok(GitAuth::UserHelpers {
            helpers: vec!["osxkeychain".into()],
            use_http_path: None,
            home: self.from.clone(),
        })
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
