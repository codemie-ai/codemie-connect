//! Skills of CodeMie, to look at and for the installer to write.
//!
//! A skill is text and files by somebody else. `fetch` and `file` hand them on exactly as they
//! came, judge nothing of them (paths neither) and believe nothing the server says about them:
//! sizes are counted on the bytes that arrive. As with assistants, only names of toolkits and MCP
//! servers come out, because their settings can hold keys.
use super::catalog::{favorites_page, page, Beside, Narrow, BESIDE, SKILLS};
use super::*;
use base64::Engine;
use std::time::Duration;

/// The longest companion file, in bytes.
pub const LIMIT: usize = 10 * 1024 * 1024;
/// The longest answer with one: base64 makes four bytes of three, and JSON two of a line's end.
const WIRE: usize = 24 * 1024 * 1024;
const FILE_TIME: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Scope {
    Project,
    Marketplace,
    Favorites,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct List {
    scope: Scope,
    search: Option<String>,
    project: Option<String>,
    category: Option<String>,
    page: Option<u32>,
}

/// `skills.list`.
pub(super) async fn list(c: &Codemie, ask: List) -> Result<Value, Fail> {
    let narrow = Narrow::checked(ask.search, ask.project, ask.category, ask.page)?;
    // The server ignores a scope it doesn't know and answers everything: only these two.
    let scope = match ask.scope {
        Scope::Favorites => return favorites_page(c, SKILLS, &narrow, card).await,
        Scope::Project => "project",
        Scope::Marketplace => "marketplace",
    };
    let mut filters = narrow.filters();
    filters.insert("scope".into(), json!(scope));
    let call = Call {
        query: narrow.query(filters),
        ..Call::new(Method::GET, &["v1", SKILLS])
    };
    page(c, SKILLS, call, &narrow, card).await
}

/// `Skill` of the design.
fn card(s: &Value, beside: &Beside) -> Option<Value> {
    let id = id_of(s)?;
    Some(json!({
        "id": id,
        "name": text(&s["name"]),
        "about": prose(&s["description"]),
        "project": text(&s["project"]),
        "visibility": text(&s["visibility"]),
        "by": text(&s["created_by"]["name"]),
        "likes": figure(&s["unique_likes_count"]),
        "usedBy": figure(&s["assistants_count"]),
        "categories": beside.categories(s),
        "updated": date(&s["updatedDate"]),
        "favorite": beside.favorite(id),
    }))
}

/// `skills.get`.
pub(super) async fn get(c: &Codemie, ById { id }: ById) -> Result<Value, Fail> {
    let id = api::id(&id)?;
    let under = c.session()?.generation;
    let (s, users, beside) = tokio::join!(
        read(c, id),
        users(c, id, under),
        Beside::read(c, SKILLS, under)
    );
    let s = s?;
    let mut answer = card(&s, &beside).ok_or_else(|| Fail::of("server"))?;
    let body = SkillBody::of(id, &s)?;
    let files: Vec<Value> = body
        .files
        .iter()
        .map(|f| json!({"path": f.path, "size": f.size, "script": is_script(&f.path)}))
        .collect();
    answer["content"] = json!(body.content);
    answer["kits"] = json!(body.kits);
    answer["mcp"] = json!(body.mcp);
    answer["files"] = json!(files);
    answer["assistants"] = json!(users);
    answer["created"] = json!(date(&s["createdDate"]));
    Ok(answer)
}

/// The skill's body as an object. `id` is checked.
async fn read(c: &Codemie, id: &str) -> Result<Value, Fail> {
    let mut s = c.json(Call::new(Method::GET, &["v1", SKILLS, id])).await?;
    if !s.is_object() {
        return Err(Fail::of("server"));
    }
    s["id"] = json!(id);
    Ok(s)
}

/// The assistants that use the skill. They only add to it, so none when they can't be read.
async fn users(c: &Codemie, id: &str, under: u64) -> Vec<Value> {
    let call = Call {
        under: Some(under),
        timeout: BESIDE,
        ..Call::new(Method::GET, &["v1", SKILLS, id, "assistants"])
    };
    let v = c.json(call).await.unwrap_or_default();
    // The list itself, or in one of these.
    let list = [&v, &v["data"], &v["assistants"]]
        .into_iter()
        .find(|l| l.is_array());
    list.map(|list| c.with_icons(under, list))
        .unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct File {
    id: String,
    path: String,
}

/// `skills.file`: a companion file to look at.
pub(super) async fn show(c: &Codemie, ask: File) -> Result<Value, Fail> {
    let bytes = file(c, &ask.id, &ask.path).await?;
    Ok(match disk::Looks::of(&bytes).binary {
        false => json!({ "text": String::from_utf8_lossy(&bytes) }),
        true => json!({"binary": true}),
    })
}

// ------------------------------------------------------------------ for the installer

/// A companion file, as the server announces it.
#[derive(Clone, Debug, PartialEq)]
pub struct FileInfo {
    /// Its path in the skill's folder, unchecked.
    pub path: String,
    /// What the server says its size is: to show, never to count on.
    pub size: Option<u64>,
}

/// A skill, as its author wrote it.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillBody {
    pub id: String,
    pub name: String,
    pub about: Option<String>,
    /// Its author's name.
    pub by: Option<String>,
    /// The text of `SKILL.md`, without frontmatter.
    pub content: String,
    pub files: Vec<FileInfo>,
    /// The names of the toolkits and MCP servers it was made for.
    pub kits: Vec<String>,
    pub mcp: Vec<String>,
    /// When it last changed; one that never did says when it was made.
    pub updated: Option<String>,
}

impl SkillBody {
    /// Fails when something that would be written to disk isn't there or isn't text.
    fn of(id: &str, s: &Value) -> Result<SkillBody, Fail> {
        let whole = |v: &Value| {
            let text = v.as_str().map(str::to_string);
            text.ok_or_else(|| Fail::of("server"))
        };
        let files = &s["companion_files"];
        if !files.is_null() && !files.is_array() {
            return Err(Fail::of("server"));
        }
        let files = items(files)
            .map(|f| {
                Ok(FileInfo {
                    path: whole(&f["path"])?,
                    size: f["size_bytes"].as_u64(),
                })
            })
            .collect::<Result<_, Fail>>()?;
        Ok(SkillBody {
            id: id.into(),
            name: whole(&s["name"])?,
            about: prose(&s["description"]),
            by: text(&s["created_by"]["name"]),
            content: whole(&s["content"])?,
            files,
            kits: names(&s["toolkits"], "toolkit"),
            mcp: mcp_servers(s),
            updated: date(&s["updatedDate"]).or_else(|| date(&s["createdDate"])),
        })
    }
}

/// Reads a skill, without what its companion files hold.
pub async fn fetch(c: &Codemie, id: &str) -> Result<SkillBody, Fail> {
    let id = api::id(id)?;
    SkillBody::of(id, &read(c, id).await?)
}

/// The bytes of one companion file, `LIMIT` at most. `path` is one of `fetch`'s: it is asked for as
/// it is and leads nowhere on this computer.
pub async fn file(c: &Codemie, id: &str, path: &str) -> Result<Vec<u8>, Fail> {
    let id = api::id(id)?;
    if path.is_empty() || path.len() > 4096 || path.chars().any(char::is_control) {
        return Err(Fail::new("bad", "That isn't a file of a skill"));
    }
    let call = Call {
        query: vec![("path", path.into())],
        limit: WIRE,
        timeout: FILE_TIME,
        ..Call::new(
            Method::GET,
            &["v1", SKILLS, id, "companion-files", "content"],
        )
    };
    let v = c.json(call).await?;
    let content = v["content"].as_str().ok_or_else(|| Fail::of("server"))?;
    let bytes = match v["encoding"].as_str() {
        Some("text") => content.as_bytes().to_vec(),
        Some("base64") => base64::engine::general_purpose::STANDARD
            .decode(content)
            .map_err(|_| Fail::of("server"))?,
        _ => return Err(Fail::of("server")),
    };
    if bytes.len() > LIMIT {
        return Err(Fail::of("limit"));
    }
    Ok(bytes)
}

/// Files that something on a computer runs as they are.
const ENDINGS: &str = "sh bash zsh fish ksh csh tcsh dash command tool terminal \
    ps1 psm1 psd1 bat cmd com vbs vbe jse wsf wsh hta scr msi reg lnk exe dll \
    js mjs cjs jsx ts mts cts tsx py pyw pyc pyz ipynb rb pl pm php lua tcl awk sed r jl \
    swift go rs java jar kt kts scala groovy gradle clj cs csx fsx dart ex exs hs nim \
    scpt scptd applescript workflow app pkg dmg dylib so bin run elf appimage deb rpm \
    mk mak make cmake just desktop service";

/// Files without an ending that every project has to read, not to run.
const PAPERS: [&str; 7] = [
    "LICENSE",
    "README",
    "NOTICE",
    "CHANGELOG",
    "COPYING",
    "AUTHORS",
    "VERSION",
];

/// Whether a file's name says that it can be run. Another one without an ending can be anything, so
/// it counts too. The name is only a hint: see `is_script_text`.
pub fn is_script(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    if PAPERS.contains(&name) {
        return false;
    }
    let ending = match name.rfind('.') {
        None | Some(0) => "",
        Some(dot) => &name[dot + 1..],
    };
    // A space, a dot or something invisible behind it doesn't stop a shell.
    let ending: String = ending.chars().filter(|c| c.is_alphanumeric()).collect();
    let ending = ending.to_lowercase();
    ending.is_empty() || ENDINGS.split_whitespace().any(|e| e == ending)
}

/// Whether a file says in its first bytes that it is a script or a program, whatever its name.
pub fn is_script_text(bytes: &[u8]) -> bool {
    /// Of a script, of Linux, of Windows, and of a Mac: for one kind of processor, either way
    /// round, and for several.
    const FIRST: [&[u8]; 9] = [
        b"#!",
        b"\x7fELF",
        b"MZ",
        b"\xfe\xed\xfa\xce",
        b"\xfe\xed\xfa\xcf",
        b"\xce\xfa\xed\xfe",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
        b"\xca\xfe\xba\xbf",
    ];
    FIRST.iter().any(|first| bytes.starts_with(first))
}

#[cfg(test)]
mod tests;
