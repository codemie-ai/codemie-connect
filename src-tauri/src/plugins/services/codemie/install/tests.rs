//! Skills put on this computer, by the calls a plugin makes and the dialogs Connect shows: on a
//! server in this computer, a home folder and a project that are temporary.
use super::super::testing::{
    account, all, asked, call, refused, signed_in, Answer, Server, MARK, SERVER,
};
use super::super::{answer, peek, request};
use super::*;
use crate::plugins::services::testing::Env;
use crate::plugins::testkit;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Notify;

mod asks;
mod ends;
pub(in crate::plugins::services::codemie) mod facts;
mod later;
mod pages;
mod spots;
mod states;
#[cfg(unix)]
mod swaps;
mod what;

/// What the server has.
#[derive(Default)]
struct Kept {
    skills: HashMap<String, Value>,
    /// The companion files of a skill, by its id and their paths.
    files: HashMap<(String, String), Vec<u8>>,
    assistants: HashMap<String, Value>,
    /// A skill that isn't there is one the account may not see.
    hidden: bool,
    /// All that is asked for is refused like this.
    refuses: Option<u16>,
    /// Skills are answered one by one, when told.
    gate: Option<Arc<Notify>>,
}

struct World {
    env: Env,
    server: Server,
    kept: Arc<Mutex<Kept>>,
    home: PathBuf,
    project: PathBuf,
    /// The server is unwell.
    down: Arc<AtomicBool>,
}

fn respond(kept: &Kept, r: &super::super::testing::Seen) -> Answer {
    let none = || match kept.hidden {
        true => Answer::error(403, "Forbidden"),
        false => Answer::error(404, "Not found"),
    };
    if let Some(status) = kept.refuses {
        return Answer::error(status, MARK);
    }
    let parts: Vec<&str> = r.path().trim_start_matches("/v1/").split('/').collect();
    let found = match parts[..] {
        ["skills", id] => kept.skills.get(id).cloned(),
        ["skills", id, "companion-files", "content"] => {
            let key = (id.to_string(), r.asked("path").unwrap());
            kept.files.get(&key).map(|bytes| {
                use base64::Engine;
                let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                json!({"path": key.1, "encoding": "base64", "content": data})
            })
        }
        ["assistants", "id", id] => kept.assistants.get(id).cloned(),
        _ => None,
    };
    let answer = found.map_or_else(none, Answer::json);
    match &kept.gate {
        Some(gate) if parts[0] == "skills" => answer.after(gate),
        _ => answer,
    }
}

async fn world() -> World {
    let kept: Arc<Mutex<Kept>> = Arc::default();
    let down = Arc::new(AtomicBool::new(false));
    let (has, is_down) = (kept.clone(), down.clone());
    let server = Server::codemie_with(move |r| match is_down.load(Ordering::SeqCst) {
        true => Answer::error(500, MARK),
        false => respond(&lock(&has), r),
    });
    let server = server.await;
    let env = signed_in(&server, "mira");
    let root = dunce::canonicalize(env.dir.path()).unwrap();
    let (home, project) = (env.dir.path().join("home"), root.join("harbor"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    World {
        env,
        server,
        kept,
        home,
        project,
        down,
    }
}

/// One file of a skill: its path and what it holds.
type Piece<'a> = (&'a str, &'a [u8]);

const GUIDE: Piece = ("docs/guide.md", b"# Guide\n");
const RUN: Piece = ("scripts/run.sh", b"#!/bin/sh\necho hi\n");

impl World {
    /// Puts a skill on the server, or changes it there. Its date moves with each change.
    fn has(&self, id: &str, name: &str, content: &str, files: &[Piece]) {
        let mut kept = lock(&self.kept);
        let day = kept.skills.get(id).map_or(1, |s| {
            let said = s["updatedDate"].as_str().unwrap();
            said[8..10].parse::<u32>().unwrap() + 1
        });
        kept.files.retain(|(skill, _), _| skill != id);
        for (path, bytes) in files {
            let key = (id.to_string(), path.to_string());
            kept.files.insert(key, bytes.to_vec());
        }
        let listed = files.iter().map(
            |(path, bytes)| json!({"path": path, "size_bytes": bytes.len(), "mime_type": MARK}),
        );
        let skill = json!({
            "id": id, "name": name, "description": "Knows the tides", "content": content,
            "created_by": {"id": MARK, "username": MARK, "name": "Mira Holt"},
            "createdDate": "2026-10-01T08:00:00", "updatedDate": format!("2026-11-{day:02}T08:00:00"),
            "companion_files": listed.collect::<Vec<_>>(),
            "toolkits": [{"toolkit": "Git", "settings": {"key": MARK}}],
            "mcp_servers": [{"name": "docs", "enabled": true, "config": {"url": MARK}}],
        });
        kept.skills.insert(id.into(), skill);
    }

    /// The skill `s-1` named `tides`, with a page and a script.
    fn tides(&self) {
        self.has("s-1", "tides", "Read the table.\n", &[GUIDE, RUN]);
    }

    fn assistant(&self, id: &str, more: Value) {
        let mut a = json!({
            "id": id, "name": "Tide Helper", "description": "Knows every harbor", "type": "codemie",
            "created_by": {"name": "Noor Vale", "username": MARK}, "system_prompt": MARK,
            "toolkits": [{"toolkit": "Jira", "tools": [{"name": "create_issue"}]}],
            "mcp_servers": [], "assistant_ids": [], "nested_assistants": [], "skill_ids": [],
            "skills": [], "tool_permissions": null,
        });
        let more = more.as_object().unwrap().clone();
        a.as_object_mut().unwrap().extend(more);
        lock(&self.kept).assistants.insert(id.into(), a);
    }

    async fn asks(&self, op: &str, args: Value) -> Result<Reply, Fail> {
        request(&self.env.services, "codemie", op, args, true).await
    }

    /// The dialog that `skills.install` opens.
    async fn opened(&self, args: Value) -> (String, Value) {
        asked(self.asks("skills.install", args).await, "skill_install")
    }

    async fn peeks(&self, token: &str, ask: Value) -> Result<Value, Fail> {
        match peek(&self.env.services, "codemie", token, ask).await? {
            Reply::Value(v) => Ok(v),
            Reply::Confirm { kind, .. } => panic!("asked {kind}"),
        }
    }

    async fn says(&self, token: &str, choice: Value) -> Result<Value, Fail> {
        match answer(&self.env.services, "codemie", token, choice).await? {
            Reply::Value(v) => Ok(v),
            Reply::Confirm { kind, .. } => panic!("asked {kind}"),
        }
    }

    /// Installs skill `id` as `name`, in the project when `scope` says so.
    async fn puts(&self, id: &str, name: &str, agent: &str, scope: &str) -> Result<Value, Fail> {
        let (token, _) = self.opened(json!({ "id": id })).await;
        if scope == "project" {
            self.env.picker.next(&self.project);
            self.peeks(&token, json!({"folder": true})).await?;
        }
        let target = json!({"name": name, "agent": agent, "scope": scope});
        self.takes(&token, target).await
    }

    /// Says yes to this target, with the folders the dialog shows for it.
    async fn takes(&self, token: &str, target: Value) -> Result<Value, Fail> {
        let named = match self.peeks(token, target.clone()).await {
            Ok(named) => named,
            Err(f) => {
                let _ = self.says(token, Value::Null).await;
                return Err(f);
            }
        };
        let mut choice = target;
        choice["folders"] = named["folders"].clone();
        self.says(token, choice).await
    }

    async fn installed(&self) -> Vec<Value> {
        let list = call(&self.env, "skills.installed", json!({})).await;
        list.unwrap().as_array().unwrap().clone()
    }

    /// The key of the only installed skill.
    async fn key(&self) -> Value {
        let all = self.installed().await;
        assert_eq!(all.len(), 1, "{all:?}");
        json!({"key": all[0]["key"]})
    }

    async fn state(&self) -> String {
        let all = self.installed().await;
        assert_eq!(all.len(), 1, "{all:?}");
        all[0]["state"].as_str().unwrap().into()
    }

    fn claude(&self, name: &str) -> PathBuf {
        self.home.join(".claude").join("skills").join(name)
    }

    fn copilot(&self, name: &str) -> PathBuf {
        self.home.join(".copilot").join("skills").join(name)
    }
}

/// The page of a dialog that is all of a short text.
fn page_of(text: &str) -> Value {
    json!({"text": text, "from": 0, "next": null, "size": text.len(), "odd": false, "binary": false})
}

/// Every file and link below a folder, by its path; none when there is no folder.
fn tree(folder: &Path) -> Vec<String> {
    fn walk(at: &Path, root: &Path, all: &mut Vec<String>) {
        for e in std::fs::read_dir(at).into_iter().flatten() {
            let path = e.unwrap().path();
            match path.symlink_metadata().unwrap().is_dir() {
                true => walk(&path, root, all),
                false => {
                    let rel = path.strip_prefix(root).unwrap();
                    all.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    let mut all = Vec::new();
    walk(folder, folder, &mut all);
    all.sort();
    all
}

fn text_of(file: impl AsRef<Path>) -> String {
    std::fs::read_to_string(file.as_ref()).unwrap()
}

fn write(file: impl AsRef<Path>, text: &str) {
    std::fs::create_dir_all(file.as_ref().parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}
