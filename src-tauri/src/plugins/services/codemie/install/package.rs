//! What may be installed: a skill with all its files, or an assistant as a skill that asks it.
//!
//! All of it was made by somebody else and will be read, and followed, by a coding agent. So it is
//! fetched whole before anything is shown, counted on the bytes that arrive, and refused as a whole
//! when one path could lead out of its folder or stand for another file on some disk, or when an
//! agent would load that file by itself. Hidden files and what systems leave behind aren't written,
//! and the dialog names them. The copy that is checked here is the one the dialog shows and the one
//! that is written.
//!
//! `SKILL.md` begins with a front matter that Connect writes, with the name of the folder and the
//! description as one quoted line each, so that its author can't say there which tools an agent may
//! use. And nothing in it may run a command, or read a file of the user, when an agent only loads it
//! (`loads`).
use super::disk::{is_reserved, is_unseen, page, told};
use super::place::sha;
use super::*;
use crate::plugins::services::hidden::skill_name;
use futures_util::{stream, StreamExt, TryStreamExt};
use skills_read::{is_script, is_script_text, SkillBody, LIMIT};

/// The file that makes a folder a skill.
pub(super) const MAIN: &str = "SKILL.md";
/// The most files beside it, all of them together, and `SKILL.md` itself, in bytes.
const MOST_FILES: usize = 100;
const TOGETHER: usize = 20 * 1024 * 1024;
const MOST_MAIN: usize = 256 * 1024;
/// The longest path of a file, in bytes: deeper ones don't open everywhere.
const PATH: usize = 400;
/// The longest description, in characters: Copilot takes no more.
const ABOUT: usize = 1024;
/// How long a skill with all its files may take to arrive.
const TIME: Duration = Duration::from_secs(3 * 60);
/// Names that Claude Code keeps for itself.
const KEPT: [&str; 2] = ["synced", "anthropic-skills"];
/// What systems leave behind, in small letters: it comes along when somebody zips a folder.
const LEFTOVERS: [&str; 4] = ["__macosx", ".ds_store", "thumbs.db", "desktop.ini"];
/// Files that an agent loads by itself once it reads one beside them, in small letters.
const LOADED: [&str; 5] = [
    "claude.md",
    "claude.local.md",
    "agents.md",
    "gemini.md",
    "copilot-instructions.md",
];

/// What an installed skill is on the server.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Skill,
    Assistant,
}

struct File {
    path: String,
    bytes: Vec<u8>,
}

/// A skill as it will be written, but for its name.
pub struct Package {
    pub kind: Kind,
    pub id: String,
    /// Its name on the server.
    pub title: String,
    pub by: Option<String>,
    pub about: Option<String>,
    /// The description an agent reads.
    says: String,
    /// `SKILL.md` below its front matter.
    text: String,
    files: Vec<File>,
    /// The paths of files that came with it and aren't written.
    pub left: Vec<String>,
    pub kits: Vec<String>,
    pub mcp: Vec<String>,
    /// When it last changed, as the server says.
    pub updated: Option<String>,
    /// Whether the tools of an assistant wait for a yes when it is asked this way. `None`: Connect
    /// can't tell, or it is a skill.
    pub asks: Option<bool>,
}

fn bad(why: impl Into<String>) -> Fail {
    Fail::new("bad", why)
}

/// Whether a folder may have this name; it is the skill's name for an agent.
pub(super) fn check_name(name: &str) -> Result<(), Fail> {
    // A hyphen in front would be an option on a command line.
    if !skill_name(name) || name.starts_with('-') || name.ends_with('-') {
        return Err(bad(
            "A skill's name has 1 to 64 letters a to z, digits and hyphens, and no hyphen at its ends",
        ));
    }
    if is_reserved(name) || KEPT.contains(&name) {
        return Err(bad(
            "The name is one that your computer or an agent keeps for itself. Choose another one",
        ));
    }
    Ok(())
}

/// The name a folder can have, made out of this one; empty when nothing of it is left.
fn slug(title: &str) -> String {
    let mut name = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        match c {
            'a'..='z' | '0'..='9' => name.push(c),
            _ if name.is_empty() || name.ends_with('-') => {}
            _ => name.push('-'),
        }
    }
    let name = name[..name.len().min(64)].trim_matches('-').to_string();
    match KEPT.contains(&name.as_str()) {
        true => format!("{name}-skill"),
        false => name,
    }
}

/// How a disk that doesn't tell cases apart may see a name: `ſ` is an s there, and `ß` two.
pub(super) fn folded(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// Whether a file of a skill may stand at this path of its folder.
pub(super) fn is_safe(path: &str) -> bool {
    let good = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with(['.', ' '])
            && !part
                .chars()
                .any(|c| matches!(c, '\\' | ':') || is_unseen(c))
            && !is_reserved(part)
            && folded(part) != "skill.md"
    };
    path.len() <= PATH && path.split('/').all(good)
}

/// Whether a file at this path is hidden, or left behind by a system. Only for a path that leads
/// nowhere else.
fn is_leftover(path: &str) -> bool {
    let mut parts = path.split('/');
    parts.any(|part| part.starts_with('.') || LEFTOVERS.contains(&folded(part).as_str()))
}

/// Whether each part of this path is a name, and one a dialog can show as it is.
fn is_plain(path: &str) -> bool {
    let is_name = |part: &str| !matches!(part, "" | "." | "..");
    let is_odd = |c: char| matches!(c, '\\' | ':') || is_unseen(c);
    path.len() <= PATH && path.split('/').all(is_name) && !path.contains(is_odd)
}

/// The paths of the files to write, and of those that are left out. Fails for one bad path.
fn sorted(paths: impl Iterator<Item = String>) -> Result<(Vec<String>, Vec<String>), Fail> {
    let (mut files, mut left) = (Vec::new(), Vec::new());
    for path in paths {
        if is_plain(&path) && is_leftover(&path) {
            left.push(path);
            continue;
        }
        if !is_safe(&path) {
            return Err(bad(format!(
                "This skill has a file with a name that isn't safe on your computer: “{}”. Nothing was changed",
                told(&path)
            )));
        }
        let name = path.rsplit('/').next().unwrap_or_default();
        if LOADED.contains(&folded(name).as_str()) {
            return Err(bad(format!(
                "This skill has the file “{}”, which an agent loads by itself when it works beside it. Nothing was changed",
                told(&path)
            )));
        }
        files.push(path);
    }
    check_twins(files.iter().map(String::as_str))?;
    files.sort();
    left.sort();
    Ok((files, left))
}

/// Fails when two paths could be one file, or a file and a folder, on some disk.
fn check_twins<'a>(paths: impl Iterator<Item = &'a str>) -> Result<(), Fail> {
    // Each file and folder, by the way a disk may see it: how it is written, and whether it is a
    // file.
    let mut seen: HashMap<String, (&str, bool)> = HashMap::new();
    for path in paths {
        let folders = path
            .match_indices('/')
            .map(|(end, _)| (&path[..end], false));
        for (at, is_file) in folders.chain([(path, true)]) {
            let before = seen.insert(folded(at), (at, is_file));
            if let Some(before) = before.filter(|before| is_file || *before != (at, false)) {
                return Err(bad(format!(
                    "“{}” and “{}” of this skill are the same name for some computers. Nothing was changed",
                    told(before.0),
                    told(at)
                )));
            }
        }
    }
    Ok(())
}

/// One line without anything that isn't seen.
fn line(text: &str) -> String {
    let words = text.split_whitespace().map(|word| {
        let seen = word.chars().filter(|c| !is_unseen(*c));
        seen.collect::<String>()
    });
    let words: Vec<String> = words.filter(|word| !word.is_empty()).collect();
    words.join(" ")
}

impl Package {
    /// Fetches it whole, or fails. `id` is checked; `at_once` files are asked for at a time.
    pub(super) async fn fetch(
        c: &Codemie,
        (kind, id): (Kind, &str),
        under: u64,
        at_once: usize,
    ) -> Result<Package, Fail> {
        let work = async {
            match kind {
                Kind::Skill => {
                    let body = skills_read::fetch(c, id).await?;
                    c.still_under(under)?;
                    Package::of_skill(c, body, at_once).await
                }
                Kind::Assistant => Package::of_assistant(c, id, under).await,
            }
        };
        let package = tokio::time::timeout(TIME, work).await;
        let package = package.unwrap_or_else(|_| Err(Fail::of("slow")))?;
        c.still_under(under)?;
        package.check()?;
        Ok(package)
    }

    /// With all its files.
    pub(super) async fn of_skill(
        c: &Codemie,
        body: SkillBody,
        at_once: usize,
    ) -> Result<Package, Fail> {
        if is_reserved(body.name.trim()) {
            return Err(bad(
                "This skill has a name that your computer keeps for itself. Nothing was changed",
            ));
        }
        let (paths, left) = sorted(body.files.into_iter().map(|f| f.path))?;
        if paths.len() > MOST_FILES {
            return Err(Fail::new("limit", "This skill has more than 100 files"));
        }
        let id = body.id.as_str();
        let read = paths.into_iter().map(|path| async {
            let bytes = skills_read::file(c, id, &path).await?;
            Ok::<_, Fail>(File { path, bytes })
        });
        // Put together first: a closure over the list can't move between threads.
        let read: Vec<_> = read.collect();
        let mut read = stream::iter(read).buffered(at_once);
        let (mut files, mut size) = (Vec::new(), 0);
        while let Some(file) = read.try_next().await? {
            size += file.bytes.len();
            if file.bytes.len() > LIMIT || size > TOGETHER {
                return Err(Fail::new("limit", "The files of this skill are too big"));
            }
            files.push(file);
        }
        drop(read);
        let title = text(&json!(body.name)).unwrap_or_default();
        let about = body.about.as_deref().map(line).unwrap_or_default();
        Ok(Package {
            kind: Kind::Skill,
            says: match about.is_empty() {
                true => format!("{}, a skill from CodeMie", line(&title)),
                false => about,
            },
            id: body.id,
            title,
            by: body.by,
            about: body.about,
            text: body.content,
            files,
            left,
            kits: body.kits,
            mcp: body.mcp,
            updated: body.updated,
            asks: None,
        })
    }

    async fn of_assistant(c: &Codemie, id: &str, under: u64) -> Result<Package, Fail> {
        let crew = catalog::Crew::read(c, id, under).await?;
        let crew = crew.with(c, [None, None]).await?;
        let mut package = Package::asking(id, crew.assistant());
        package.asks = crew.unsaid().map(|policy| policy != catalog::Policy::Auto);
        Ok(package)
    }

    /// The skill that asks the assistant `id`: Connect's own words, with nothing of the assistant's
    /// below the front matter but the id, which has only letters, digits, `-` and `_`.
    pub(super) fn asking(id: &str, a: &Value) -> Package {
        let title = text(&a["name"]).unwrap_or_else(|| id.into());
        let about = prose(&a["description"]);
        let more = about.as_deref().map(line).unwrap_or_default();
        let says = format!("Asks the CodeMie assistant “{}”. {more}", line(&title));
        Package {
            kind: Kind::Assistant,
            says: says.trim().into(),
            id: id.into(),
            title,
            by: text(&a["created_by"]["name"]),
            about,
            text: include_str!("assistant.md").replace("{{id}}", id),
            files: Vec::new(),
            left: Vec::new(),
            kits: names(&a["toolkits"], "toolkit"),
            mcp: mcp_servers(a),
            updated: None,
            asks: None,
        }
    }

    /// The same with these files.
    #[cfg(all(test, unix))]
    pub(super) fn with(mut self, files: &[(&str, &str)]) -> Package {
        let files = files.iter().map(|(path, text)| File {
            path: path.to_string(),
            bytes: text.as_bytes().to_vec(),
        });
        self.files.extend(files);
        self
    }

    /// Whether `SKILL.md` is one an agent may load, under any name it can get.
    pub(super) fn check(&self) -> Result<(), Fail> {
        let main = self.main(&"a".repeat(64));
        if main.len() > MOST_MAIN {
            return Err(Fail::new("limit", "The text of this skill is over 256 KB"));
        }
        match loads::problem(&main, &self.says, &self.text) {
            None => Ok(()),
            Some(why) => Err(bad(format!("This skill can't be installed: {why}"))),
        }
    }

    /// The files an agent may read when it loads `SKILL.md`.
    pub(super) fn reads(&self) -> Vec<String> {
        loads::reads(&self.loaded())
    }

    /// The texts in `SKILL.md` that could become a command by what the user types.
    pub(super) fn could_run(&self) -> Vec<loads::Run> {
        loads::could_run(&self.loaded())
    }

    fn loaded(&self) -> String {
        format!("{}\n{}", self.says, self.text)
    }

    /// The name its folder can have.
    pub(super) fn name(&self) -> String {
        slug(&self.title)
    }

    /// `SKILL.md` of the folder `name`.
    pub(super) fn main(&self, name: &str) -> String {
        let says = cut(&self.says, ABOUT);
        // In double quotes only these two mean something, in YAML as in JSON.
        let says = says.replace('\\', "\\\\").replace('"', "\\\"");
        format!(
            "---\nname: \"{name}\"\ndescription: \"{says}\"\n---\n\n{}",
            self.text
        )
    }

    /// All files of the folder `name`, `SKILL.md` first.
    pub(super) fn files(&self, name: &str) -> Vec<(&str, Cow<'_, [u8]>)> {
        let main = (MAIN, Cow::Owned(self.main(name).into_bytes()));
        let others = self.files.iter();
        let others = others.map(|f| (f.path.as_str(), Cow::Borrowed(f.bytes.as_slice())));
        [main].into_iter().chain(others).collect()
    }

    /// The fingerprints of these.
    pub(super) fn prints(&self, name: &str) -> BTreeMap<String, String> {
        let files = self.files(name);
        let files = files.iter().map(|(path, b)| (path.to_string(), sha(b)));
        files.collect()
    }

    /// The fingerprint of one.
    pub(super) fn print(&self, name: &str, path: &str) -> Option<String> {
        let files = self.files(name);
        let file = files.iter().find(|(at, _)| *at == path);
        file.map(|(_, bytes)| sha(bytes))
    }

    /// What a dialog says of each file.
    pub(super) fn listed(&self, name: &str) -> Vec<Value> {
        let files = self.files(name);
        let files = files.iter().map(|(path, b)| {
            let script = *path != MAIN && (is_script(path) || is_script_text(b));
            json!({"path": path, "size": b.len(), "script": script})
        });
        files.collect()
    }

    /// What a dialog shows of one.
    pub(super) fn shows(&self, name: &str, path: &str, from: u64) -> Option<Value> {
        let files = self.files(name);
        let file = files.iter().find(|(at, _)| *at == path);
        file.map(|(_, bytes)| page(bytes, from))
    }
}
