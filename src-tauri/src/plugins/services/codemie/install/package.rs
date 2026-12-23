//! What may be installed: a skill with all its files, or an assistant as a skill that asks it.
//!
//! All of it was made by somebody else and will be read, and followed, by a coding agent. So it is
//! fetched whole before anything is shown, counted on the bytes that arrive, and refused as a whole
//! when one path could lead out of its folder, hide, or stand for another file on some disk. The
//! copy that is checked here is the one the dialog shows and the one that is written.
//!
//! `SKILL.md` begins with a front matter that Connect writes, with the name of the folder and the
//! description as one quoted line, so that its author can't say there which tools an agent may use.
//! And nothing in it may run a command when an agent only loads it (`hidden::skill_md_problem`).
use super::disk::{is_reserved, is_unseen, page};
use super::place::sha;
use super::*;
use crate::plugins::services::hidden::{skill_md_problem, skill_name};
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
    if !skill_name(name) {
        return Err(bad(
            "A skill's name has 1 to 64 letters a to z, digits and hyphens",
        ));
    }
    if is_reserved(name) || KEPT.contains(&name) {
        return Err(bad("This name is taken by the system. Choose another one"));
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

/// Fails for one bad path, and when two could be one file, or a file and a folder, on some disk.
fn check_paths<'a>(paths: impl Iterator<Item = &'a str>) -> Result<(), Fail> {
    // Each file and folder, by the way a disk may see it: how it is written, and whether it is a
    // file.
    let mut seen: HashMap<String, (&str, bool)> = HashMap::new();
    for path in paths {
        if !is_safe(path) {
            return Err(bad(
                "This skill has a file with a name that isn't safe on your computer. Nothing was installed",
            ));
        }
        let folders = path
            .match_indices('/')
            .map(|(end, _)| (&path[..end], false));
        for (at, is_file) in folders.chain([(path, true)]) {
            let before = seen.insert(folded(at), (at, is_file));
            if before.is_some_and(|before| is_file || before != (at, false)) {
                return Err(bad(
                    "Two files of this skill have the same name for some computers. Nothing was installed",
                ));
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
        if body.files.len() > MOST_FILES {
            return Err(Fail::new("limit", "This skill has more than 100 files"));
        }
        if is_reserved(body.name.trim()) {
            return Err(bad(
                "This skill has a name that your computer keeps for itself. Nothing was installed",
            ));
        }
        check_paths(body.files.iter().map(|f| f.path.as_str()))?;
        let id = body.id.as_str();
        let read = body.files.iter().map(|f| async {
            let bytes = skills_read::file(c, id, &f.path).await?;
            let path = f.path.clone();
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
        files.sort_by(|a, b| a.path.cmp(&b.path));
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
            kits: names(&a["toolkits"], "toolkit"),
            mcp: mcp_servers(a),
            updated: None,
            asks: None,
        }
    }

    /// Whether `SKILL.md` is one an agent may load, under any name it can get.
    pub(super) fn check(&self) -> Result<(), Fail> {
        let main = self.main(&"a".repeat(64));
        if main.len() > MOST_MAIN {
            return Err(Fail::new("limit", "The text of this skill is over 256 KB"));
        }
        skill_md_problem(&main).map_or(Ok(()), |why| Err(bad(format!("Not installed: {why}"))))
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
            "---\nname: {name}\ndescription: \"{says}\"\n---\n\n{}",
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
    pub(super) fn shows(&self, name: &str, path: &str) -> Option<Value> {
        let files = self.files(name);
        let file = files.iter().find(|(at, _)| *at == path);
        file.map(|(_, bytes)| page(bytes))
    }
}
