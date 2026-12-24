//! The pictures of assistants, for `assistants.icon`.
//!
//! The server says where each is, and Connect keeps that to itself: a plugin hears only that there
//! is one (`Codemie::icon`), and asks for it by the assistant's id. It is a file of the CodeMie
//! server, asked for by its token under the signed-in address, or it lies somewhere on the web, where
//! the assistant's author wrote it to be (`outside`).
//!
//! What came is known by its first bytes and never decoded here. Whoever draws it has to, so it must
//! not be more than its size lets one think (`size`). An SVG is no icon: a kilobyte of it can hold a
//! picture that takes a browser hours to draw.
//!
//! Which icon a plugin asks for, and when, can tell something to an author who works with it. So a
//! plugin asks only while it is on screen, and an author's address that fails is asked twice at most.
//!
//! No failure is told: the plugin draws letters instead.
use super::*;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::collections::VecDeque;
use std::time::Duration;
use tokio::sync::OnceCell;
use tokio::time::Instant;
use url::Url;

pub mod outside;
pub(super) mod size;

/// Stands in front of a file's token in the server's addresses.
const MARKER: &str = "/v1/files/";
/// Icons that are fetched at once, on places of their own: a slow site keeps no chat waiting.
const PLACES: usize = 4;
/// The largest icon, and how long one may take.
const LARGEST: usize = 1024 * 1024;
const TIME: Duration = Duration::from_secs(10);
/// How much of them is kept, and how long it counts that there was none.
const KEPT: usize = if cfg!(test) { 3 } else { 32 } * 1024 * 1024;
const NONE: Duration = Duration::from_secs(5 * 60);
/// Assistants whose place is known, and places of which it is known what came.
const KNOWN: usize = 2000;

/// What fetches icons, for all accounts.
pub(super) struct Fetch {
    turns: Semaphore,
    outside: outside::Outside,
}

impl Fetch {
    pub fn new(web: outside::Web) -> Fetch {
        Fetch {
            turns: Semaphore::new(PLACES),
            outside: outside::Outside::new(web),
        }
    }
}

/// Where an icon is.
#[derive(Clone, PartialEq, Eq)]
enum Place {
    /// A file of the server, by its token.
    Here(String),
    Outside(Url),
}

impl Place {
    /// What an address of the server means; `None` when Connect wouldn't ask for it. A server behind
    /// a proxy writes the host it has there, so whatever stands in front of the token counts for
    /// nothing. `own` is the host of the server signed in to.
    fn of(said: &str, own: &str) -> Option<Place> {
        let said = said.trim();
        match said.rfind(MARKER) {
            Some(at) => {
                let token = session::percent_decoded(&said[at + MARKER.len()..])?;
                let token = String::from_utf8(token).ok()?;
                api::file_token(&token)
                    .is_ok()
                    .then_some(Place::Here(token))
            }
            None => outside::allowed(outside::read(said)?, own).map(Place::Outside),
        }
    }
}

struct Picture {
    kind: &'static str,
    bytes: Vec<u8>,
}

/// What came when an icon was asked for, and when that was.
struct Came {
    picture: Option<Arc<Picture>>,
    at: Instant,
}

/// Empty while somebody asks: others who want the same wait for that.
type Cell = Arc<OnceCell<Came>>;

/// What is known of a place that was asked.
struct Kept {
    place: Place,
    cell: Cell,
    /// Nothing came the first time.
    again: bool,
}

impl Kept {
    /// Whether nothing came, and that is long enough ago to ask once more.
    fn is_due(&self) -> bool {
        let is_over = self.again && matches!(self.place, Place::Outside(_));
        let failed = self.cell.get().filter(|came| came.picture.is_none());
        !is_over && failed.is_some_and(|came| came.at.elapsed() >= NONE)
    }
}

/// The icons of one account.
#[derive(Default)]
pub(super) struct Icons {
    /// By the assistant's id, with the number of the reading that said it.
    places: HashMap<String, (u64, Place)>,
    readings: u64,
    /// The one that was wanted last stands at the end.
    kept: VecDeque<Kept>,
}

impl Icons {
    fn note(&mut self, id: &str, place: Option<Place>) {
        self.places.remove(id);
        let Some(place) = place else { return };
        if self.places.len() >= KNOWN {
            let oldest = self.places.iter().min_by_key(|(_, (when, _))| *when);
            let oldest = oldest.map(|(id, _)| id.clone());
            self.places.remove(&oldest.unwrap_or_default());
        }
        self.readings += 1;
        self.places.insert(id.into(), (self.readings, place));
    }

    /// The cell for what is at `place`.
    fn cell(&mut self, place: &Place) -> Cell {
        let at = self.kept.iter().position(|one| one.place == *place);
        let found = at.and_then(|at| self.kept.remove(at));
        let mut one = found.unwrap_or_else(|| Kept {
            place: place.clone(),
            cell: Cell::default(),
            again: false,
        });
        if one.is_due() {
            one.cell = Cell::default();
            one.again = true;
        }
        let cell = one.cell.clone();
        self.kept.push_back(one);
        cell
    }

    /// Drops what is too much, the least used first.
    fn trim(&mut self) {
        let size = |cell: &Cell| {
            let picture = cell.get().and_then(|came| came.picture.as_ref());
            picture.map_or(0, |picture| picture.bytes.len())
        };
        let all: usize = self.kept.iter().map(|one| size(&one.cell)).sum();
        let mut over = all.saturating_sub(KEPT);
        self.kept.retain(|one| {
            let size = size(&one.cell);
            let goes = over > 0 && size > 0;
            over -= if goes { size.min(over) } else { 0 };
            !goes
        });
        let more = self.kept.len().saturating_sub(KNOWN);
        self.kept.drain(..more);
    }
}

impl Codemie {
    /// Whether Connect knows an icon of this assistant. `said` is what a reading of the server under
    /// `under` says of its place, which is noted; `None`: it says nothing.
    pub(super) fn icon(&self, under: u64, id: &str, said: Option<&Value>) -> bool {
        let mut held = self.held();
        let Some(account) = held.account.clone().filter(|_| held.generation == under) else {
            return false;
        };
        if let Some(said) = said {
            let said = said.as_str();
            let place = said.and_then(|said| Place::of(said, &host(&account.origin)));
            held.icons.note(id, place);
        }
        held.icons.places.contains_key(id)
    }

    /// Assistants with their ids, names and whether there is an icon.
    pub(super) fn with_icons(&self, under: u64, list: &Value) -> Vec<Value> {
        let one = |a: &Value| {
            let id = id_of(a)?;
            let icon = self.icon(under, id, a.get("icon_url"));
            Some(json!({"id": id, "name": text(&a["name"]), "icon": icon}))
        };
        items(list).filter_map(one).collect()
    }
}

/// What a chat says of an assistant's icon. When it says none, that can also be because it doesn't
/// know the assistant.
pub(super) fn in_chat(said: &Value) -> Option<&Value> {
    let is_some = |said: &&Value| said.as_str().is_some_and(|said| !said.trim().is_empty());
    Some(said).filter(is_some)
}

/// The host of the server at `origin`.
fn host(origin: &str) -> String {
    let url = Url::parse(origin).ok();
    let host = url.as_ref().and_then(Url::host_str);
    host.unwrap_or_default().to_string()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ask {
    assistant: String,
}

/// `assistants.icon`.
pub(super) async fn get(c: &Codemie, ask: Ask) -> Result<Value, Fail> {
    let id = api::id(&ask.assistant)?;
    let (under, own, place, cell) = {
        let mut held = c.held();
        let account = held.account.clone().ok_or_else(|| Fail::of("signed_out"))?;
        let Some((_, place)) = held.icons.places.get(id).cloned() else {
            return Ok(Value::Null);
        };
        let cell = held.icons.cell(&place);
        (held.generation, host(&account.origin), place, cell)
    };
    let came = cell.get_or_init(async || Came {
        picture: fetched(c, under, &own, &place).await.map(Arc::new),
        at: Instant::now(),
    });
    let picture = came.await.picture.clone();
    c.still_under(under)?;
    c.held().icons.trim();
    let Some(picture) = picture else {
        return Ok(Value::Null);
    };
    let data = api::aside(move || {
        let data = STANDARD.encode(&picture.bytes);
        format!("data:{};base64,{data}", picture.kind)
    });
    Ok(json!({ "data": data.await? }))
}

/// Asks for a picture, when it has a turn. Of a failure the log has the code only: an address can
/// name people, and a token holds its owner's id.
async fn fetched(c: &Codemie, under: u64, own: &str, place: &Place) -> Option<Picture> {
    let _turn = c.icons.turns.acquire().await;
    let bytes = async {
        c.still_under(under)?;
        match place {
            Place::Here(token) => {
                let call = Call {
                    under: Some(under),
                    timeout: TIME,
                    ..Call::new(Method::GET, &["v1", "files", token])
                };
                api::read(c.open(call).await?, LARGEST).await
            }
            Place::Outside(url) => c.icons.outside.get(url, own, LARGEST).await,
        }
    };
    let bytes = tokio::time::timeout(TIME, bytes).await;
    let picture = bytes
        .unwrap_or_else(|_| Err(Fail::of("slow")))
        .and_then(|bytes| {
            let kind = files::drawn(&bytes).filter(|kind| size::is_fair(kind, &bytes));
            let kind = kind.ok_or_else(|| Fail::of("bad"))?;
            Ok(Picture { kind, bytes })
        });
    picture
        .inspect_err(|f| log::info!("[codemie] an assistant's icon didn't come: {}", f.code))
        .ok()
}

#[cfg(test)]
mod tests;
