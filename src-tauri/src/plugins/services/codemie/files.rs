//! Files of chats on their way to CodeMie and back, and chats saved as documents.
//!
//! A plugin names a file by a handle of its own or by CodeMie's token, and never learns a path. What
//! goes up is read from the disk piece by piece while it goes. What comes down is written apart from the
//! place the user chose in the system's dialog and takes that place only when it is whole, marked
//! as downloaded. The name a file is offered with is somebody else's (`disk::clean_name`), and so is
//! what the server says a picture is: its first bytes decide.
use super::disk::{self, clean_name};
use super::*;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures_util::stream;
use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::SemaphorePermit;
use tokio::time::Instant;

const FILES: &str = "files";
/// The most files at once, and the longest of them.
const MOST_FILES: usize = 20;
const MOST_BYTES: u64 = 100 * 1024 * 1024;
/// The longest pasted file, and the longest picture that is shown.
const MOST_SHOWN: usize = 8 * 1024 * 1024;
/// The longest text of a diagram, as a page counts it.
const LONGEST_CODE: usize = 20_000;
/// The longest file that is saved: CodeMie may take more than Connect sends.
const MOST_SAVED: u64 = if cfg!(test) { 1 } else { 1024 } * 1024 * 1024;
/// How much of a file is held at once.
const PIECE: usize = 64 * 1024;
/// Uploads and downloads at once; they don't take the places of other calls.
const PLACES: usize = 3;
/// So many windows of the system plugins can have open.
const WINDOWS: u32 = 64;
/// The longest name of a file on the server, in bytes: a disk takes 255.
const LONGEST_NAME: usize = 254;
/// The longest way up or down.
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// How long an answer may take to begin, one that the server has to work for, and the next piece.
const BEGIN: Duration = Duration::from_secs(60);
const MAKING: Duration = Duration::from_secs(5 * 60);
const NEXT: Duration = Duration::from_secs(60);

/// What goes on with files just now.
pub(super) struct Desk {
    moving: Semaphore,
    /// Windows of the system for files and folders. One of Connect's takes all places, and one of a
    /// plugin's own a single one: so they are never open side by side.
    dialog: Semaphore,
}

impl Default for Desk {
    fn default() -> Desk {
        Desk {
            moving: Semaphore::new(PLACES),
            dialog: Semaphore::new(WINDOWS as usize),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Handles {
    handles: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pasted {
    name: String,
    /// CodeMie goes by the name.
    #[serde(rename = "type")]
    _kind: String,
    data: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfFile {
    file: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Diagram {
    code: String,
}

/// The calls of files.
pub(super) async fn run(
    s: &Arc<Services>,
    who: &Caller,
    op: &'static str,
    args: Value,
) -> Result<Value, Fail> {
    let c = &s.codemie;
    match op {
        "files.pick" => {
            let NoArgs {} = arguments(op, args)?;
            // Said before the user looks for a file.
            let owner = Owner::now(s, who)?;
            c.may_ask()?;
            let name = disk::told(&who.p.name);
            let title = format!("Connect: Choose files that “{name}” sends to CodeMie");
            let picker = &s.outside.picker;
            let picked = asking(c, picker.pick_files(title, true, Vec::new())).await?;
            if picked.is_empty() {
                return Err(Fail::of("cancelled"));
            }
            upload(picked, owner).await
        }
        "files.upload" => {
            let Handles { handles } = arguments(op, args)?;
            let count = 1..=MOST_FILES;
            if !count.contains(&handles.len()) {
                let code = if handles.is_empty() { "bad" } else { "limit" };
                return Err(Fail::of(code));
            }
            let owner = Owner::now(s, who)?;
            let found = {
                let given = lock(&s.files);
                let path = |handle: &String| given.path_of(&who.p.id, handle);
                handles.iter().map(path).collect::<Result<Vec<_>, _>>()
            };
            let found = found.map_err(|_| {
                Fail::new(
                    "not_found",
                    "This file was handed over too long ago, or not to this plugin. Add it again",
                )
            })?;
            upload(found, owner).await
        }
        "files.paste" => {
            let Pasted { name, data, .. } = arguments(op, args)?;
            if data.len() / 4 > MOST_SHOWN / 3 + 1 {
                return Err(Fail::of("limit"));
            }
            let owner = Owner::now(s, who)?;
            let bytes = api::aside(move || STANDARD.decode(data)).await?;
            let bytes = bytes.map_err(|_| Fail::of("bad"))?;
            if bytes.len() > MOST_SHOWN {
                return Err(Fail::of("limit"));
            }
            sent(Upload::of(vec![(name, Source::Memory(bytes))], owner)).await
        }
        "files.picture" => {
            let OfFile { file } = arguments(op, args)?;
            picture(c, &file).await
        }
        "files.diagram" => {
            let Diagram { code } = arguments(op, args)?;
            diagram(c, &code).await
        }
        "files.save" => {
            let OfFile { file } = arguments(op, args)?;
            let token = api::file_token(&file)?;
            let under = c.session()?.generation;
            let name = history::file(token)["name"].as_str().map(clean_name);
            let call = Call {
                under: Some(under),
                timeout: BEGIN,
                ..Call::new(Method::GET, &["v1", FILES, token])
            };
            save(s, who, name.unwrap_or_default(), call, under).await
        }
        _ => Err(Fail::of("bad")),
    }
}

/// The answer of a dialog of the system. While one is open, a plugin's too, there is no other.
pub(super) async fn asking<T>(c: &Codemie, dialog: impl Future<Output = T>) -> Result<T, Fail> {
    let _only = c
        .desk
        .dialog
        .try_acquire_many(WINDOWS)
        .map_err(|_| busy())?;
    Ok(dialog.await)
}

fn busy() -> Fail {
    Fail::new(
        "busy",
        "Another window of your computer waits for you to choose a file or folder",
    )
}

impl Codemie {
    /// The turn of a window of the system that a plugin opens for itself. None while Connect asks
    /// something about CodeMie: the user would take it for a part of that question.
    pub fn window(&self) -> Result<SemaphorePermit<'_>, Fail> {
        // Taken first: a question that comes just now sees it, or is seen.
        let turn = self.desk.dialog.try_acquire().map_err(|_| busy())?;
        self.may_ask()?;
        Ok(turn)
    }

    /// Fails while a window of the system is open, and a plugin's own can be titled like a part of
    /// Connect's question.
    pub(super) fn no_window(&self) -> Result<(), Fail> {
        match self.desk.dialog.available_permits() < WINDOWS as usize {
            true => Err(busy()),
            false => Ok(()),
        }
    }
}

// ------------------------------------------------------------------ to CodeMie

/// Where the bytes of a file come from.
enum Source {
    Disk(PathBuf),
    Memory(Vec<u8>),
}

/// Whose files go: what is left of them stays here when that account signs out or the plugin is
/// unloaded.
#[derive(Clone)]
struct Owner {
    s: Arc<Services>,
    who: Caller,
    under: u64,
}

impl Owner {
    fn now(s: &Arc<Services>, who: &Caller) -> Result<Owner, Fail> {
        Ok(Owner {
            s: s.clone(),
            who: who.clone(),
            under: s.codemie.session()?.generation,
        })
    }

    fn still(&self) -> Result<(), Fail> {
        self.s.codemie.still_under(self.under)?;
        match self.s.codemie.has_unloaded(&self.who) {
            true => Err(Fail::of("cancelled")),
            false => Ok(()),
        }
    }
}

struct Part {
    /// As the user knows it.
    name: String,
    /// As the server hears it: with an id in front, because it keeps one file per user and name and
    /// writes over it. It leaves the id out where it shows the name, and so does Connect.
    wire: String,
    source: Source,
    size: u64,
}

/// Files that go up with one request, which can be made again from the beginning.
pub(super) struct Upload {
    boundary: String,
    parts: Vec<Part>,
    owner: Owner,
    /// The name of a file that couldn't be read to its end.
    broken: Arc<Mutex<Option<String>>>,
    /// When a piece was taken last, and whether that was all.
    moved: Arc<Mutex<(Instant, bool)>>,
}

/// A piece of a request that is still to come.
enum Next {
    /// These bytes, from this one on.
    Words(Vec<u8>, usize),
    File {
        name: String,
        path: PathBuf,
        size: u64,
    },
}

/// An upload on its way.
struct Going {
    next: VecDeque<Next>,
    /// The file that is read just now, and how much of it is left.
    file: Option<(tokio::fs::File, u64)>,
    /// Its name.
    name: String,
    owner: Owner,
    broken: Arc<Mutex<Option<String>>>,
    moved: Arc<Mutex<(Instant, bool)>>,
}

impl Upload {
    fn of(files: Vec<(String, Source)>, owner: Owner) -> Upload {
        let parts = files.into_iter().map(|(name, source)| Part {
            wire: wire(&name),
            size: match &source {
                Source::Disk(_) => 0,
                Source::Memory(bytes) => bytes.len() as u64,
            },
            name,
            source,
        });
        Upload {
            parts: parts.collect(),
            boundary: format!("connect-{}", uuid::Uuid::new_v4().simple()),
            owner,
            broken: Arc::default(),
            moved: Arc::new(Mutex::new((Instant::now(), false))),
        }
    }

    /// The files of the user that can go, and the names of the others with the reason.
    async fn of_disk(files: Vec<PathBuf>, owner: Owner) -> (Upload, Vec<(String, String)>) {
        let (mut good, mut sizes, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        for path in files {
            let name = path.file_name().unwrap_or_default();
            let name = name.to_string_lossy().into_owned();
            let why = match tokio::fs::metadata(&path).await {
                Err(_) => "Connect can't read this file",
                Ok(m) if !m.is_file() => "This isn't a file",
                Ok(m) if m.len() > MOST_BYTES => "It is over 100 MB",
                Ok(_) if good.len() == MOST_FILES => "Only 20 files can go at once",
                // Now, or it would end the way of all the others.
                Ok(_) if tokio::fs::File::open(&path).await.is_err() => {
                    "Connect can't read this file"
                }
                Ok(m) => {
                    good.push((name, Source::Disk(path)));
                    sizes.push(m.len());
                    continue;
                }
            };
            failed.push((name, why.into()));
        }
        let mut upload = Upload::of(good, owner);
        for (part, size) in upload.parts.iter_mut().zip(sizes) {
            part.size = size;
        }
        (upload, failed)
    }

    fn head(&self, part: &Part, first: bool) -> Vec<u8> {
        let line = if first { "" } else { "\r\n" };
        // The server goes by the name, whatever is said of the type.
        format!(
            "{line}--{}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n",
            self.boundary, part.wire
        )
        .into_bytes()
    }

    fn end(&self) -> Vec<u8> {
        format!("\r\n--{}--\r\n", self.boundary).into_bytes()
    }

    /// Its length on the wire.
    pub(super) fn length(&self) -> u64 {
        let parts = self.parts.iter().enumerate();
        let parts = parts.map(|(n, part)| self.head(part, n == 0).len() as u64 + part.size);
        parts.sum::<u64>() + self.end().len() as u64
    }

    pub(super) fn kind(&self) -> String {
        format!("multipart/form-data; boundary={}", self.boundary)
    }

    pub(super) fn body(&self) -> reqwest::Body {
        let pieces = stream::try_unfold(self.going(), |mut going| async move {
            let piece = going.next().await?;
            Ok::<_, std::io::Error>(piece.map(|piece| (piece, going)))
        });
        reqwest::Body::wrap_stream(pieces)
    }

    fn going(&self) -> Going {
        let mut next = VecDeque::new();
        for (n, part) in self.parts.iter().enumerate() {
            next.push_back(Next::Words(self.head(part, n == 0), 0));
            next.push_back(match &part.source {
                Source::Disk(path) => Next::File {
                    name: part.name.clone(),
                    path: path.clone(),
                    size: part.size,
                },
                Source::Memory(bytes) => Next::Words(bytes.clone(), 0),
            });
        }
        next.push_back(Next::Words(self.end(), 0));
        *lock(&self.moved) = (Instant::now(), false);
        Going {
            next,
            file: None,
            name: String::new(),
            owner: self.owner.clone(),
            broken: self.broken.clone(),
            moved: self.moved.clone(),
        }
    }

    /// Ends when nothing was taken for a minute, or when the server has everything and says
    /// nothing for longer.
    async fn stalls(&self) {
        loop {
            let (last, is_all) = *lock(&self.moved);
            let until = last + if is_all { MAKING } else { NEXT };
            if until <= Instant::now() {
                return;
            }
            tokio::time::sleep_until(until).await;
        }
    }
}

impl Going {
    /// What goes next; `None`: that was all.
    async fn next(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        if self.owner.still().is_err() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let piece = self.read().await;
        if piece.is_err() {
            *lock(&self.broken) = Some(self.name.clone());
        }
        *lock(&self.moved) = (Instant::now(), self.next.is_empty());
        piece
    }

    async fn read(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            if let Some((file, left)) = self.file.as_mut().filter(|(_, left)| *left > 0) {
                let mut piece = vec![0; PIECE.min(usize::try_from(*left).unwrap_or(PIECE))];
                let n = file.read(&mut piece).await?;
                if n == 0 {
                    // Its length was said already: what follows would be taken for a part of it.
                    return Err(std::io::ErrorKind::UnexpectedEof.into());
                }
                *left -= n as u64;
                piece.truncate(n);
                return Ok(Some(piece));
            }
            self.file = None;
            match self.next.pop_front() {
                None => return Ok(None),
                Some(Next::Words(words, from)) if from >= words.len() => {}
                Some(Next::Words(words, from)) => {
                    let end = words.len().min(from + PIECE);
                    let piece = words[from..end].to_vec();
                    if end < words.len() {
                        self.next.push_front(Next::Words(words, end));
                    }
                    return Ok(Some(piece));
                }
                Some(Next::File { name, path, size }) => {
                    self.name = name;
                    self.file = Some((tokio::fs::File::open(path).await?, size));
                }
            }
        }
    }
}

/// The name of a file on the server: nobody else's, and one that a disk takes.
fn wire(name: &str) -> String {
    let id = format!("{}_", uuid::Uuid::new_v4());
    let (stem, ending) = disk::shorter(&quoted(name), LONGEST_NAME - id.len());
    format!("{id}{stem}{ending}")
}

/// A file's name as a browser writes it into a form: it can't end its line or its quotes. Nor does
/// it lead to another folder.
fn quoted(name: &str) -> String {
    let mut wire = String::new();
    for c in name.chars() {
        match c {
            '"' => wire.push_str("%22"),
            '\r' => wire.push_str("%0D"),
            '\n' => wire.push_str("%0A"),
            // The server reads the second one as a quote of the next character.
            '/' | '\\' => wire.push('_'),
            c if c.is_control() => wire.push('_'),
            c => wire.push(c),
        }
    }
    wire
}

/// Sends files of the user, and says which didn't go.
async fn upload(files: Vec<PathBuf>, owner: Owner) -> Result<Value, Fail> {
    let (upload, failed) = Upload::of_disk(files, owner).await;
    let failed = failed
        .into_iter()
        .map(|(name, message)| json!({"name": name, "message": message}));
    let failed: Vec<Value> = failed.collect();
    let mut answer = match upload.parts.is_empty() {
        true => json!({"files": [], "failed": []}),
        false => sent(upload).await?,
    };
    if let Some(all) = answer["failed"].as_array_mut() {
        all.extend(failed);
    }
    Ok(answer)
}

async fn sent(upload: Upload) -> Result<Value, Fail> {
    let owner = &upload.owner;
    let c = &owner.s.codemie;
    let _place = c.desk.moving.acquire().await;
    let call = Call {
        under: Some(owner.under),
        upload: Some(&upload),
        timeout: LONGEST,
        ..Call::new(Method::POST, &["v1", FILES, "bulk"])
    };
    // The time until now it waited for its place.
    lock(&upload.moved).0 = Instant::now();
    let response = tokio::select! {
        response = c.open(call) => response,
        () = upload.stalls() => Err(Fail::of("slow")),
    };
    let response = response.map_err(|f| {
        // The request ended because of the file, or its owner, not because of the server.
        if let Err(gone) = owner.still() {
            return gone;
        }
        match &*lock(&upload.broken) {
            Some(name) => Fail::new(
                "bad",
                format!(
                    "Connect couldn't read “{}” to its end. Was it changed? Try again",
                    disk::told(name)
                ),
            ),
            None => f,
        }
    })?;
    let body = tokio::time::timeout(NEXT, api::read(response, api::LONG));
    let body = body.await.map_err(|_| Fail::of("slow"))??;
    owner.still()?;
    let v = api::parsed(&body).map_err(|_| Fail::of("server"))?;
    taken(&upload.parts, &v).ok_or_else(|| Fail::of("server"))
}

/// What became of the files: the server lists the tokens of those it took in their order, and the
/// names of the others. `None`: this doesn't add up.
fn taken(parts: &[Part], v: &Value) -> Option<Value> {
    let lost: HashSet<&str> = items(&v["failed_files"])
        .map(|f| f["filename"].as_str())
        .collect::<Option<_>>()?;
    let (failed, good): (Vec<&Part>, Vec<&Part>) = parts
        .iter()
        .partition(|part| lost.contains(part.wire.as_str()));
    let tokens = v["files"].as_array()?;
    if tokens.len() != good.len() || lost.len() != failed.len() {
        return None;
    }
    let files = good.iter().zip(tokens).map(|(part, t)| {
        let token = api::file_token(t["file_url"].as_str()?).ok()?;
        let mut file = history::file(token);
        file["name"] = json!(part.name);
        file["size"] = json!(part.size);
        Some(file)
    });
    let files: Vec<Value> = files.collect::<Option<_>>()?;
    let failed = failed
        .iter()
        .map(|part| json!({"name": part.name, "message": "CodeMie didn't take this file"}));
    Some(json!({"files": files, "failed": failed.collect::<Vec<_>>()}))
}

// ------------------------------------------------------------------ from CodeMie

/// `files.picture`.
async fn picture(c: &Codemie, file: &str) -> Result<Value, Fail> {
    let token = api::file_token(file)?;
    let bytes = whole(c, Call::new(Method::GET, &["v1", FILES, token])).await?;
    let kind = drawn(&bytes)
        .ok_or_else(|| Fail::new("bad", "This isn't a picture that Connect can show"))?;
    shown(kind, bytes).await
}

/// `files.diagram`: the server draws it. The code goes nowhere else, and to no other account.
async fn diagram(c: &Codemie, code: &str) -> Result<Value, Fail> {
    if code.trim().is_empty() {
        return Err(Fail::new("bad", "There is no diagram to draw"));
    }
    if code.encode_utf16().count() > LONGEST_CODE {
        return Err(Fail::new("limit", "This diagram is too long to draw"));
    }
    let call = Call {
        query: vec![
            ("content_type", "png".into()),
            ("response_type", "raw".into()),
        ],
        body: Some(json!({ "code": code })),
        ..Call::new(Method::POST, &["v1", FILES, "diagram", "mermaid"])
    };
    let bytes = whole(c, call).await.map_err(|f| match f.code {
        "bad" => Fail::new("bad", "CodeMie can't read this diagram"),
        "not_found" | "server" => no_diagram(),
        _ => f,
    })?;
    match drawn(&bytes) {
        Some(kind @ "image/png") => shown(kind, bytes).await,
        _ => Err(no_diagram()),
    }
}

fn no_diagram() -> Fail {
    Fail::new("server", "Your CodeMie server didn't draw this diagram")
}

/// All that the server answers to `call`, when it isn't more than Connect shows.
async fn whole(c: &Codemie, call: Call<'_>) -> Result<Vec<u8>, Fail> {
    let under = c.session()?.generation;
    let work = async {
        let _place = c.places.acquire().await;
        let call = Call {
            under: Some(under),
            timeout: BEGIN,
            ..call
        };
        let bytes = api::read(c.open(call).await?, MOST_SHOWN).await?;
        c.still_under(under)?;
        Ok(bytes)
    };
    let bytes = tokio::time::timeout(BEGIN, work).await;
    bytes.unwrap_or_else(|_| Err(Fail::of("slow")))
}

async fn shown(kind: &str, bytes: Vec<u8>) -> Result<Value, Fail> {
    let data = api::aside(move || STANDARD.encode(bytes)).await?;
    Ok(json!({ "data": format!("data:{kind};base64,{data}") }))
}

/// The type of a picture that can hold nothing but a picture, by its first bytes.
pub(super) fn drawn(bytes: &[u8]) -> Option<&'static str> {
    let begins = |with: &[u8]| bytes.starts_with(with);
    Some(match bytes {
        _ if begins(b"\x89PNG\r\n\x1a\n") => "image/png",
        _ if begins(b"\xff\xd8\xff") => "image/jpeg",
        _ if begins(b"GIF87a") || begins(b"GIF89a") => "image/gif",
        _ if begins(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") => "image/webp",
        _ => return None,
    })
}

/// A file that isn't whole yet. It is gone when this is dropped.
struct Partial {
    at: PathBuf,
    is_beside: bool,
}

impl Partial {
    /// Beside its place, so that one step brings it there whole. macOS can let Connect make the file
    /// the user chose and no other one there: then among the system's temporary files. `None`:
    /// neither can be made.
    fn of(target: &Path) -> Option<(Partial, tokio::fs::File)> {
        let name = format!(".{}.part", uuid::Uuid::new_v4().simple());
        let beside = target.parent().map(|folder| folder.join(&name));
        let made = |at: PathBuf, is_beside| {
            let file = tokio::fs::File::from_std(disk::create(&at).ok()?);
            Some((Partial { at, is_beside }, file))
        };
        beside
            .and_then(|at| made(at, true))
            .or_else(|| made(std::env::temp_dir().join(name), false))
    }

    /// Brings it to its place.
    fn place(&self, target: &Path) -> Result<(), disk::Unwritten> {
        if !self.is_beside {
            return disk::write_into(&self.at, target);
        }
        disk::mark(&self.at)?;
        Ok(std::fs::rename(&self.at, target)?)
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.at);
    }
}

fn unsaved() -> Fail {
    Fail::new("server", "Connect can't save the file there")
}

/// Asks where to save what `call` brings, offering `name`, and saves it there.
async fn save(
    s: &Arc<Services>,
    who: &Caller,
    name: String,
    call: Call<'_>,
    under: u64,
) -> Result<Value, Fail> {
    let c = &s.codemie;
    c.may_ask()?;
    let title = format!(
        "Connect: Save from CodeMie for “{}”",
        disk::told(&who.p.name)
    );
    let to = asking(c, s.outside.picker.save_as(title, name)).await?;
    let to = to.ok_or_else(|| Fail::of("cancelled"))?;
    let saved = to.file_name().ok_or_else(unsaved)?;
    let saved = saved.to_string_lossy().into_owned();
    let _place = c.desk.moving.acquire().await;
    let mut response = c.open(call).await?;
    if response.content_length().is_some_and(|n| n > MOST_SAVED) {
        return Err(Fail::of("limit"));
    }
    let (partial, mut file) = Partial::of(&to).ok_or_else(unsaved)?;
    let (mut size, until) = (0, Instant::now() + LONGEST);
    loop {
        let next = until.min(Instant::now() + NEXT);
        let piece = tokio::time::timeout_at(next, response.chunk()).await;
        let piece = piece.map_err(|_| Fail::of("slow"))?;
        c.still_under(under)?;
        let Some(piece) = piece.map_err(|e| api::unreached(&e))? else {
            break;
        };
        size += piece.len() as u64;
        if size > MOST_SAVED {
            return Err(Fail::of("limit"));
        }
        file.write_all(&piece).await.map_err(|_| unsaved())?;
    }
    file.flush().await.map_err(|_| unsaved())?;
    file.sync_all().await.map_err(|_| unsaved())?;
    drop(file);
    let done = move || partial.place(&to);
    match api::aside(done).await? {
        Ok(()) => Ok(json!({ "saved": saved })),
        Err(failed) => Err(unwritten(c, failed, &saved).await),
    }
}

/// Why the file `name` wasn't saved. A plugin gets these words, so where the copy lies isn't in
/// them: the user is shown it.
async fn unwritten(c: &Codemie, failed: disk::Unwritten, name: &str) -> Fail {
    let Some(kept) = failed.kept else {
        return unsaved();
    };
    log::warn!("[codemie] what was in a file couldn't be put back: its copy stays");
    let show = c.wire.reveal.clone();
    let _ = api::aside(move || show(&kept)).await;
    let name = disk::told(name);
    Fail::new(
        "server",
        format!(
            "Connect couldn't save the file, nor put back what was in “{name}” before. That is in \
             a copy with the same name, in the folder Connect shows you now. Move it to a safe place",
        ),
    )
}

// ------------------------------------------------------------------ chats

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Format {
    Docx,
    Pdf,
    Json,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    chat: String,
    format: Format,
    turn: Option<usize>,
    answer: Option<usize>,
}

/// `chat.export`: a chat, or one answer of it, as a document.
pub(super) async fn export(s: &Arc<Services>, who: &Caller, args: Value) -> Result<Value, Fail> {
    let ask: Export = arguments("chat.export", args)?;
    let c = &s.codemie;
    let id = api::id(&ask.chat)?;
    let one = match (ask.turn, ask.answer) {
        (None, None) => None,
        (Some(turn), Some(answer)) if ask.format != Format::Json => Some((turn, answer)),
        _ => return Err(Fail::new("bad", "chat.export doesn't take these arguments")),
    };
    let under = c.session()?.generation;
    let (title, place) = chat::find(c, id, under, |chat| {
        let place = match one {
            None => None,
            Some((turn, answer)) => Some(chat.answer(turn, answer)?.pair?.to_string()),
        };
        Some((chat.name.clone(), place))
    })
    .await?;
    let format = match ask.format {
        Format::Docx => "docx",
        Format::Pdf => "pdf",
        Format::Json => "json",
    };
    let title = title.unwrap_or_else(|| "Chat".into());
    let name = clean_name(&format!("{}.{format}", title.replace(['/', '\\'], "-")));
    let turn = ask.turn.unwrap_or_default().to_string();
    let path = match &place {
        None => vec!["v1", chat::CHATS, id, "export"],
        Some(place) => vec!["v1", chat::CHATS, id, "history", &turn, place, "export"],
    };
    let call = Call {
        under: Some(under),
        query: vec![("export_format", format.into())],
        timeout: MAKING,
        ..Call::new(Method::GET, &path)
    };
    save(s, who, name, call, under).await
}

#[cfg(test)]
mod tests;
