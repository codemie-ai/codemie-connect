//! Package scripts (`uses.scripts`, Echo plugin API § Scripts): validating what a manifest
//! declares and locating each script inside the plugin's skill folder without following links.
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The most scripts one plugin may declare, and the default and maximum timeout in seconds.
const MAX_SCRIPTS: usize = 20;
const DEFAULT_TIMEOUT: u64 = 300;
const MAX_TIMEOUT: u64 = 3600;
const MAX_SCRIPT_PATH: usize = 200;

/// One entry in `uses.scripts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptDecl {
    pub skill: String,
    pub script: String,
    pub readonly: bool,
    pub timeout: u64,
}

fn valid_skill(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_script_path(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_SCRIPT_PATH
        && !s.starts_with('/')
        && !s.ends_with('/')
        && s.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
}

/// Parses and validates `uses.scripts`: 1–20 unique `{skill, script, readonly?, timeout?}` objects.
pub fn declared(uses_scripts: &Value) -> Result<Vec<ScriptDecl>, String> {
    let list = uses_scripts
        .as_array()
        .ok_or_else(|| "it must be a list".to_string())?;
    if list.is_empty() || list.len() > MAX_SCRIPTS {
        return Err(format!("it must list 1 to {MAX_SCRIPTS} scripts"));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let obj = item
            .as_object()
            .ok_or_else(|| "each entry must be an object".to_string())?;
        let skill = obj
            .get("skill")
            .and_then(Value::as_str)
            .filter(|s| valid_skill(s))
            .ok_or_else(|| "\"skill\" must be 1-40 lowercase letters, digits or -".to_string())?;
        let script = obj
            .get("script")
            .and_then(Value::as_str)
            .filter(|s| valid_script_path(s))
            .ok_or_else(|| {
                "\"script\" must be a relative path of plain names inside the skill".to_string()
            })?;
        let readonly = match obj.get("readonly") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("\"readonly\" is true or false".into()),
        };
        let timeout = match obj.get("timeout") {
            None | Some(Value::Null) => DEFAULT_TIMEOUT,
            Some(v) => v
                .as_u64()
                .filter(|t| (1..=MAX_TIMEOUT).contains(t))
                .ok_or_else(|| format!("\"timeout\" must be 1 to {MAX_TIMEOUT} seconds"))?,
        };
        if !seen.insert((skill.to_string(), script.to_string())) {
            return Err(format!("{skill}/{script} is listed twice"));
        }
        out.push(ScriptDecl {
            skill: skill.to_string(),
            script: script.to_string(),
            readonly,
            timeout,
        });
    }
    Ok(out)
}

/// Checks that `rel` under `root` exists with no symlink component along the way.
fn plain_subpath(root: &Path, parts: &[&str], want_dir: bool) -> Option<PathBuf> {
    let root_meta = fs::symlink_metadata(root).ok()?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return None;
    }
    let canon_root = dunce::canonicalize(root).ok()?;
    let mut cur = root.to_path_buf();
    for (idx, part) in parts.iter().enumerate() {
        cur.push(part);
        let meta = fs::symlink_metadata(&cur).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        let is_last = idx + 1 == parts.len();
        if is_last {
            if want_dir != meta.is_dir() || (!want_dir && !meta.is_file()) {
                return None;
            }
        } else if !meta.is_dir() {
            return None;
        }
    }
    let canon = dunce::canonicalize(&cur).ok()?;
    canon.starts_with(&canon_root).then_some(canon)
}

/// Looks for `<pkg>/skills/<skill>/` first, then `<pkg>/agent/skills/<skill>/`, never through a link.
pub fn skill_dir(pkg: &Path, skill: &str) -> Option<PathBuf> {
    if !valid_skill(skill) {
        return None;
    }
    plain_subpath(pkg, &["skills", skill], true)
        .or_else(|| plain_subpath(pkg, &["agent", "skills", skill], true))
}

/// The canonical script file inside `skill_dir`, never through a link.
pub fn locate(pkg: &Path, d: &ScriptDecl) -> Option<PathBuf> {
    if !valid_skill(&d.skill) || !valid_script_path(&d.script) {
        return None;
    }
    let base = skill_dir(pkg, &d.skill)?;
    let parts: Vec<&str> = d.script.split('/').collect();
    plain_subpath(&base, &parts, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn skill_dir_and_locate_prefer_package_skills_and_refuse_links() {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = tmp.path();
        let decl = ScriptDecl {
            skill: "reader".into(),
            script: "scripts/read.mjs".into(),
            readonly: true,
            timeout: 300,
        };
        assert_eq!(locate(pkg, &decl), None);

        let parsed = declared(&json!([
            {"skill": "reader", "script": "scripts/read.mjs", "readonly": true},
            {"skill": "reader", "script": "scripts/signin.mjs"}
        ]))
        .unwrap();
        assert!(parsed[0].readonly);
        assert!(!parsed[1].readonly);

        let agent_script = pkg.join("agent/skills/reader/scripts/read.mjs");
        fs::create_dir_all(agent_script.parent().unwrap()).unwrap();
        fs::write(&agent_script, "1").unwrap();
        assert_eq!(
            locate(pkg, &decl),
            Some(dunce::canonicalize(&agent_script).unwrap())
        );

        let pkg_script = pkg.join("skills/reader/scripts/read.mjs");
        fs::create_dir_all(pkg_script.parent().unwrap()).unwrap();
        fs::write(&pkg_script, "2").unwrap();
        assert_eq!(
            locate(pkg, &decl),
            Some(dunce::canonicalize(&pkg_script).unwrap())
        );

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            let secret = outside.path().join("secret.mjs");
            fs::write(&secret, "x").unwrap();
            let linked = pkg.join("skills/reader/scripts/linked.mjs");
            std::os::unix::fs::symlink(&secret, &linked).unwrap();
            let linked_decl = ScriptDecl {
                skill: "reader".into(),
                script: "scripts/linked.mjs".into(),
                readonly: false,
                timeout: 300,
            };
            assert_eq!(locate(pkg, &linked_decl), None);
        }

        let parsed = declared(&json!([{"skill": "reader", "script": "scripts/read.mjs"}])).unwrap();
        assert_eq!(parsed[0].timeout, 300);
    }
}
