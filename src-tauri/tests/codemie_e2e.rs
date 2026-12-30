//! The native half of `ui/test/browser/codemie-e2e.mjs`: the real plugin manager, plugin host and
//! CodeMie service with the CodeMie plugin installed, for Connect's window code in a browser. That
//! run starts this test and ends it; by itself the test is ignored.
//!
//! - `CONNECT_CODEMIE_PLUGINS_DIR`: the checkout with the plugin (the folder with
//!   `marketplace.json`). When it is unset, the test prints `skipped:` and passes.
//!
//! It listens on this computer only, and answers only who has the token of its first line:
//! `codemie-e2e {"port", "token", "home", "data"}`. The user's home, the data folder, the folder
//! picker and the browser are stand-ins, so nothing of the user's is read or changed. It ends when
//! its standard input does (the run is over, or was killed), and after `LONGEST` in any case.
//!
//! Every request is a POST with JSON. A failure is a 400 with `{code, message}`, as the window
//! hears it.
//!
//! | path | body | answer |
//! |---|---|---|
//! | `/plugins_request` | `{op, data}` | what Connect's command of this name says |
//! | `/plugin_call` | `{id, command, args, files}` | the same |
//! | `/file` | `{path}` | a file under `connect-plugin://`, with the headers Connect sends |
//! | `/pick` | `{files?, save?}` | nothing: what the user picks next, or the folder they save to |
//! | `/seen` | | `{opened, log, memory}`: what the browser and the file manager were to open, the log, and the bytes this program takes (`{now, most}`, on a Mac) |
use app_lib::plugins::commands::dispatch;
use app_lib::plugins::git::CliGit;
use app_lib::plugins::host::Limits;
use app_lib::plugins::install::{self, sheet_hash, Agreement};
use app_lib::plugins::manager::PluginManager;
use app_lib::plugins::market;
use app_lib::plugins::protocol::{registry_roots, serve, PluginRoots, SCHEME};
use app_lib::plugins::registry::PluginPaths;
use app_lib::plugins::services::{codemie, Outside};
use app_lib::testing::{self, FakeGh, FakeRunner, HttpClient, Opened, Picked};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PLUGIN: &str = "codemie";
/// No run takes as long.
const LONGEST: Duration = Duration::from_secs(20 * 60);
/// More than any request of the window.
const LARGEST: usize = 64 << 20;

/// The log as Connect writes it, line by line.
struct Lines(Mutex<Vec<String>>);

impl log::Log for Lines {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        let line = format!("{} {}", record.level(), record.args());
        self.0.lock().unwrap().push(line);
    }
    fn flush(&self) {}
}

struct Harness {
    token: String,
    paths: PluginPaths,
    manager: Arc<PluginManager>,
    roots: PluginRoots,
    picked: Arc<Picked>,
    opened: Arc<Opened>,
    lines: &'static Lines,
}

struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn json(status: u16, value: &Value) -> Answer {
        Answer {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: value.to_string().into_bytes(),
        }
    }
}

type Said = Result<Value, Value>;

fn failure(code: &str, message: &str) -> Value {
    json!({"code": code, "message": message})
}

/// What this program itself takes, as Activity Monitor counts it.
#[cfg(target_os = "macos")]
fn memory() -> Value {
    // SAFETY: plain numbers, and the kernel fills in as much as its version 4 has.
    let (told, info) = unsafe {
        let mut info: libc::rusage_info_v4 = std::mem::zeroed();
        let to = (&raw mut info).cast();
        let told = libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, to);
        (told, info)
    };
    match told {
        0 => json!({"now": info.ri_phys_footprint, "most": info.ri_lifetime_max_phys_footprint}),
        _ => Value::Null,
    }
}

#[cfg(not(target_os = "macos"))]
fn memory() -> Value {
    Value::Null
}

/// The bundled shim, from the checkout this test was built in.
fn shim_file(rel: &str) -> Option<Vec<u8>> {
    let rel = Path::new(rel);
    let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/plugins/frame");
    plain.then(|| std::fs::read(dir.join(rel)).ok()).flatten()
}

fn text<'a>(body: &'a Value, field: &str) -> &'a str {
    body[field].as_str().unwrap_or_default()
}

fn folders(list: &Value) -> Vec<PathBuf> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(Value::as_str).map(PathBuf::from).collect()
}

impl Harness {
    async fn answer(self: &Arc<Self>, path: &str, body: Value) -> Answer {
        let said = match path {
            "/file" => return self.file(text(&body, "path")),
            "/plugins_request" => {
                let data = body["data"].clone();
                self.plugins_request(text(&body, "op"), data).await
            }
            "/plugin_call" => self.plugin_call(&body).await,
            "/pick" => {
                let files = folders(&body["files"]);
                self.picked
                    .next_files(&files.iter().map(PathBuf::as_path).collect::<Vec<_>>());
                if let Some(folder) = body["save"].as_str() {
                    self.picked.next_save(Path::new(folder));
                }
                Ok(Value::Null)
            }
            "/sites" => {
                // The server that plays other sites, and their names.
                let port = body["port"].as_u64().and_then(|n| u16::try_from(n).ok());
                self.opened.sites.play(port.unwrap_or(0));
                for name in body["names"].as_array().into_iter().flatten() {
                    let name = name.as_str().unwrap_or_default();
                    self.opened.sites.lead(name, &["93.184.216.34"]);
                }
                Ok(Value::Null)
            }
            "/seen" => {
                let log = self.lines.0.lock().unwrap().clone();
                Ok(json!({"opened": self.opened.all(), "log": log, "memory": memory()}))
            }
            _ => Err(failure("not_found", "There is no such request.")),
        };
        match said {
            Ok(value) => Answer::json(200, &value),
            Err(why) => Answer::json(400, &why),
        }
    }

    /// Connect's command without its window: CodeMie's steps here, all others in `dispatch`.
    async fn plugins_request(self: &Arc<Self>, op: &str, data: Value) -> Said {
        let services = self.manager.services();
        let (id, token) = (text(&data, "id"), text(&data, "token"));
        let reply = match op {
            "frame_codemie" => {
                let on_screen = data["onScreen"] == true;
                let args = data["args"].clone();
                self.manager
                    .codemie(id, text(&data, "op"), args, on_screen)
                    .await
            }
            "frame_codemie_start" => {
                services.codemie.window_started();
                return Ok(Value::Null);
            }
            "frame_codemie_answer" => {
                codemie::answer(services, id, token, data["choice"].clone()).await
            }
            "frame_codemie_peek" => codemie::peek(services, id, token, data["ask"].clone()).await,
            _ => {
                let (all, op) = (self.clone(), op.to_string());
                let work = move || dispatch(&all.paths, &CliGit::default(), &op, data);
                let done = tokio::task::spawn_blocking(work).await.unwrap();
                return done.map_err(|e| failure(&e.code, &e.message));
            }
        };
        reply
            .map(codemie::Reply::json)
            .map_err(|f| failure(f.code, &f.message))
    }

    async fn plugin_call(&self, body: &Value) -> Said {
        let files: Vec<String> = serde_json::from_value(body["files"].clone()).unwrap_or_default();
        let (id, command) = (text(body, "id"), text(body, "command"));
        self.manager
            .call_with_files(id, command, body["args"].clone(), &files)
            .await
            .map_err(|e| failure(e.code.as_str(), &e.message))
    }

    fn file(&self, path: &str) -> Answer {
        // The plugin's host as WebView2 has it (`plugins::protocol`).
        let (id, rest) = path.split_once('/').unwrap_or((path, ""));
        let host = if cfg!(windows) { ".localhost" } else { "" };
        let request = tauri::http::Request::builder()
            .uri(format!("{SCHEME}://{id}{host}/{rest}"))
            .body(Vec::new());
        let Ok(request) = request else {
            return Answer::json(400, &failure("validation", "This is no address."));
        };
        let (head, body) = serve(&request, &self.roots).into_parts();
        let headers = head.headers.iter();
        Answer {
            status: head.status.as_u16(),
            headers: headers
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap().to_string()))
                .collect(),
            body,
        }
    }

    /// One request on its own connection.
    async fn hear(self: Arc<Self>, mut stream: TcpStream) -> std::io::Result<()> {
        let mut got = Vec::new();
        let mut part = [0u8; 16 * 1024];
        let head = loop {
            if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                break at;
            }
            let n = stream.read(&mut part).await?;
            if n == 0 || got.len() > 64 * 1024 {
                return Ok(());
            }
            got.extend_from_slice(&part[..n]);
        };
        let lines = String::from_utf8_lossy(&got[..head]).into_owned();
        let header = |name: &str| {
            let mut all = lines.lines().skip(1).filter_map(|l| l.split_once(':'));
            all.find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim().to_string())
        };
        let mut first = lines.lines().next().unwrap_or_default().split(' ');
        let (method, path) = (first.next(), first.next().unwrap_or_default());
        let length = header("content-length").and_then(|n| n.parse::<usize>().ok());
        let answer = if header("x-token").as_deref() != Some(self.token.as_str()) {
            Answer::json(403, &failure("permission", "Who is asking?"))
        } else if method != Some("POST") || length.is_none_or(|n| n > LARGEST) {
            Answer::json(400, &failure("validation", "This is no request."))
        } else {
            let mut body = got.split_off(head + 4);
            while body.len() < length.unwrap_or(0) {
                let n = stream.read(&mut part).await?;
                if n == 0 {
                    return Ok(());
                }
                body.extend_from_slice(&part[..n]);
            }
            let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
            self.answer(path, body).await
        };
        let mut head = format!("HTTP/1.1 {} Said\r\nconnection: close\r\n", answer.status);
        for (name, value) in &answer.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str(&format!("content-length: {}\r\n\r\n", answer.body.len()));
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(&answer.body).await?;
        stream.shutdown().await
    }
}

/// Told when standard input ends. A thread of its own: the runtime would wait for its last read.
fn parent_gone() -> tokio::sync::oneshot::Receiver<()> {
    let (tell, gone) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut rest = [0u8; 64];
        while std::io::stdin().read(&mut rest).is_ok_and(|n| n > 0) {}
        let _ = tell.send(());
    });
    gone
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a server for ui/test/browser/codemie-e2e.mjs, which starts it"]
async fn codemie_e2e() {
    let Some(dir) = std::env::var("CONNECT_CODEMIE_PLUGINS_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
    else {
        eprintln!("skipped: set CONNECT_CODEMIE_PLUGINS_DIR to a codemie-connect-plugins checkout");
        return;
    };
    let lines: &'static Lines = Box::leak(Box::new(Lines(Mutex::default())));
    log::set_logger(lines).expect("one logger for this test binary");
    log::set_max_level(log::LevelFilter::Info);

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = root.join("home");
    std::fs::create_dir(&home).unwrap();
    let core = testing::core(
        &root.join("data"),
        Arc::new(FakeRunner::new(Vec::new())),
        vec![],
    );
    let paths = PluginPaths::new(&core.paths.data, &core.paths.private);
    let m = market::add(&paths, &CliGit::default(), &dir).unwrap();
    let offer = install::offer(&paths, &m, PLUGIN).unwrap();
    assert!(offer.refusal.is_none(), "refused: {:?}", offer.refusal);
    let keys: Vec<String> = offer.sheet.iter().map(|l| l.key.clone()).collect();
    let hash = sheet_hash(&offer.sheet);
    let agreement = Agreement {
        keys: &keys,
        sheet_hash: &hash,
    };
    install::install(&paths, &m.name, PLUGIN, agreement).unwrap();
    install::set_enabled(&paths, PLUGIN, true).unwrap();

    let (picked, opened) = (Arc::new(Picked::default()), Arc::new(Opened::default()));
    let outside = Outside {
        picker: picked.clone(),
        signin: Arc::new(FakeGh::default()),
        // CodeMie's service has clients of its own.
        http: HttpClient::offline().0,
        codemie: opened.wire(&home),
    };
    let manager = PluginManager::new(core.clone(), outside, Limits::default());
    manager.reload().await;
    let problems = manager.problems();
    assert!(problems.is_empty(), "didn't load: {problems:?}");

    let harness = Arc::new(Harness {
        token: uuid::Uuid::new_v4().simple().to_string(),
        roots: registry_roots(paths.clone(), Box::new(shim_file)),
        paths,
        manager,
        picked,
        opened,
        lines,
    });
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let first = json!({
        "port": listener.local_addr().unwrap().port(), "token": harness.token,
        "home": home, "data": root.join("data"),
    });
    // The test's name may stand on this line already.
    println!("\ncodemie-e2e {first}");

    let listen = async {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(harness.clone().hear(stream));
        }
    };
    tokio::select! {
        _ = parent_gone() => {}
        _ = tokio::time::sleep(LONGEST) => eprintln!("nobody ended this run"),
        _ = listen => {}
    }
}
