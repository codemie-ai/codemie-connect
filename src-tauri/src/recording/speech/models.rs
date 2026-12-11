//! The speech models (spec §7): downloaded at setup from Hugging Face into the data folder's
//! `models/`, resumable, and checked by SHA-256 before use. A download goes to `<file>.part` and
//! is renamed into place only after its checksum matches, so a model file with the right size is
//! a checked one. Both models are CC-BY-4.0 (NVIDIA); Settings and THIRD-PARTY-NOTICES credit them.
use crate::workspace::models::{Result, WorkspaceError};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// A loaded model is unloaded after this long (s) unused.
pub const UNLOAD_AFTER_S: u64 = 120;

pub const PARAKEET: &str = "parakeet-tdt-0.6b-v3";
pub const SORTFORMER: &str = "sortformer-4spk-v2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    pub id: &'static str,
    pub file: &'static str,
    /// Pinned to a commit, so the checksum can't move under it.
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub license: &'static str,
    pub credit: &'static str,
}

pub const CATALOG: &[Model] = &[
    Model {
        id: PARAKEET,
        file: "parakeet-tdt-0.6b-v3.q8_0.gguf",
        url: "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3/resolve/541d1f99c6b0c3cd0b11a95167540bb8edefd82b/parakeet-tdt-0.6b-v3.q8_0.gguf",
        bytes: 713_975_456,
        sha256: "e3880d0aaaaf2c308ea2c35016b2b895c423eb3fda924c1b463d1c19b7f4d32e",
        license: "CC-BY-4.0",
        credit: "Parakeet TDT 0.6B v3 by NVIDIA",
    },
    Model {
        id: SORTFORMER,
        file: "diar_streaming_sortformer_4spk-v2.q8_0.gguf",
        url: "https://huggingface.co/nvidia/diar_streaming_sortformer_4spk-v2/resolve/5240a64075176943f677d30fa2171c780229f341/diar_streaming_sortformer_4spk-v2.q8_0.gguf",
        bytes: 147_075_776,
        sha256: "0679cfeb1ce356d0dea9470b31274f4bfc7eb927497d82005483770666da998a",
        license: "CC-BY-4.0",
        credit: "Streaming Sortformer 4spk v2 by NVIDIA",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum State {
    Missing,
    /// A download stopped part way; the next one resumes from `bytes`.
    Partial {
        bytes: u64,
    },
    Ready,
}

/// `<data folder>/models`.
pub fn models_dir(data_root: &Path) -> PathBuf {
    data_root.join("models")
}

pub fn find(id: &str) -> Option<&'static Model> {
    CATALOG.iter().find(|m| m.id == id)
}

/// Each catalog model's state in `dir`.
pub fn status(dir: &Path) -> Vec<(&'static str, State)> {
    CATALOG.iter().map(|m| (m.id, state(dir, m))).collect()
}

/// The model's file, when it is downloaded and checked.
pub fn path(dir: &Path, id: &str) -> Option<PathBuf> {
    let m = find(id)?;
    (state(dir, m) == State::Ready).then(|| dir.join(m.file))
}

/// Downloads the model into `dir` (resuming a stopped download) and checks it. `on_progress`
/// gets (bytes done, bytes in all).
pub async fn download(dir: &Path, id: &str, on_progress: impl FnMut(u64, u64)) -> Result<PathBuf> {
    let m = find(id).ok_or_else(|| WorkspaceError::new("not_found", "No such speech model."))?;
    fetch(dir, m, on_progress).await
}

/// Deletes the model and any part of a download.
pub fn remove(dir: &Path, id: &str) -> Result<()> {
    let m = find(id).ok_or_else(|| WorkspaceError::new("not_found", "No such speech model."))?;
    for p in [dir.join(m.file), part(dir, m)] {
        match std::fs::remove_file(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

fn part(dir: &Path, m: &Model) -> PathBuf {
    dir.join(format!("{}.part", m.file))
}

fn state(dir: &Path, m: &Model) -> State {
    let len = |p: PathBuf| std::fs::metadata(p).map(|md| md.len()).ok();
    match (len(dir.join(m.file)), len(part(dir, m))) {
        (Some(n), _) if n == m.bytes => State::Ready,
        (_, Some(bytes)) => State::Partial { bytes },
        _ => State::Missing,
    }
}

fn failed(why: impl std::fmt::Display) -> WorkspaceError {
    WorkspaceError::new(
        "download_failed",
        format!("The speech model didn't download ({why}). Check the connection and try again."),
    )
}

async fn fetch(dir: &Path, m: &Model, mut on_progress: impl FnMut(u64, u64)) -> Result<PathBuf> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    let done_path = dir.join(m.file);
    // One download per file at a time: a second waits, then finds it ready.
    let one = {
        static FILES: OnceLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
            OnceLock::new();
        let mut files = FILES.get_or_init(Default::default).lock().unwrap();
        files.entry(done_path.clone()).or_default().clone()
    };
    let _one = one.lock().await;
    if state(dir, m) == State::Ready {
        on_progress(m.bytes, m.bytes);
        return Ok(done_path);
    }
    tokio::fs::create_dir_all(dir).await?;
    let part = part(dir, m);
    let have = match tokio::fs::metadata(&part).await {
        Ok(md) if md.len() < m.bytes => md.len(),
        _ => 0,
    };
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(30))
        .read_timeout(std::time::Duration::from_secs(60))
        .build()
        .map_err(failed)?;
    let mut request = client.get(m.url);
    if have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let resp = request.send().await.map_err(failed)?;
    let resumed = have > 0 && resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    if !resp.status().is_success() {
        return Err(failed(format!("HTTP {}", resp.status().as_u16())));
    }
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(&part)
        .await?;
    let mut done = if resumed { have } else { 0 };
    on_progress(done, m.bytes);
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(failed)?;
        file.write_all(&chunk).await?;
        done += chunk.len() as u64;
        on_progress(done, m.bytes);
    }
    file.flush().await?;
    drop(file);
    if done != m.bytes {
        return Err(failed("the connection closed early"));
    }
    let hashed = part.clone();
    let sha = tokio::task::spawn_blocking(move || sha256_hex(&hashed))
        .await
        .map_err(failed)??;
    if sha != m.sha256 {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(failed("the file was damaged on the way"));
    }
    tokio::fs::rename(&part, &done_path).await?;
    Ok(done_path)
}

fn sha256_hex(p: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// An HTTP server on 127.0.0.1 that serves `body`, honouring `Range: bytes=N-`. Returns its URL
    /// and the requests it was sent: each one's Range, or `whole`.
    async fn stub(body: Vec<u8>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/model.gguf", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && sock.read(&mut byte).await.unwrap_or(0) == 1 {
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).to_lowercase();
                let range = head.lines().find_map(|l| l.strip_prefix("range: bytes="));
                seen.lock()
                    .unwrap()
                    .push(range.map_or("whole".into(), |r| format!("bytes={r}")));
                let from = range.and_then(|r| r.trim_end_matches('-').parse::<usize>().ok());
                let (status, part) = match from {
                    Some(n) => ("206 Partial Content", &body[n..]),
                    None => ("200 OK", &body[..]),
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    part.len()
                );
                let _ = sock.write_all(reply.as_bytes()).await;
                let _ = sock.write_all(part).await;
            }
        });
        (url, requests)
    }

    fn model(url: String, body: &[u8], sha256: Option<&str>) -> Model {
        let sha = sha256
            .map(str::to_string)
            .unwrap_or_else(|| format!("{:x}", Sha256::digest(body)));
        Model {
            id: "test",
            file: "test.gguf",
            url: Box::leak(url.into_boxed_str()),
            bytes: body.len() as u64,
            sha256: Box::leak(sha.into_boxed_str()),
            license: "CC-BY-4.0",
            credit: "test",
        }
    }

    #[tokio::test]
    async fn download_checks_sha256_and_resumes() {
        let body: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let (url, requests) = stub(body.clone()).await;
        let dir = tempfile::tempdir().unwrap();

        // A download that stopped at 40 000 bytes picks up there.
        let m = model(url.clone(), &body, None);
        std::fs::write(dir.path().join("test.gguf.part"), &body[..40_000]).unwrap();
        let mut progress = Vec::new();
        let got = fetch(dir.path(), &m, |done, all| progress.push((done, all)))
            .await
            .unwrap();
        assert_eq!(std::fs::read(&got).unwrap(), body);
        assert_eq!(*requests.lock().unwrap(), ["bytes=40000-"]);
        assert_eq!(progress.first(), Some(&(40_000, 100_000)));
        assert_eq!(progress.last(), Some(&(100_000, 100_000)));
        assert!(!dir.path().join("test.gguf.part").exists());
        assert_eq!(state(dir.path(), &m), State::Ready);

        // A damaged download is thrown away, not kept or resumed.
        let bad = Model {
            file: "bad.gguf",
            ..model(url, &body, Some(&"0".repeat(64)))
        };
        let err = fetch(dir.path(), &bad, |_, _| {}).await.unwrap_err();
        assert_eq!(err.code, "download_failed");
        assert!(!dir.path().join("bad.gguf").exists());
        assert!(!dir.path().join("bad.gguf.part").exists());
        assert_eq!(state(dir.path(), &bad), State::Missing);
    }

    #[tokio::test]
    async fn two_downloads_of_one_model_fetch_it_once() {
        let body: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let (url, requests) = stub(body.clone()).await;
        let dir = tempfile::tempdir().unwrap();
        let m = model(url, &body, None);
        let (a, b) = tokio::join!(
            fetch(dir.path(), &m, |_, _| {}),
            fetch(dir.path(), &m, |_, _| {})
        );
        assert_eq!(a.unwrap(), dir.path().join("test.gguf"));
        assert_eq!(b.unwrap(), dir.path().join("test.gguf"));
        assert_eq!(std::fs::read(dir.path().join("test.gguf")).unwrap(), body);
        assert_eq!(*requests.lock().unwrap(), ["whole"]);
    }

    #[test]
    fn catalog_models_are_missing_until_downloaded_and_removable() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            status(dir.path()),
            [(PARAKEET, State::Missing), (SORTFORMER, State::Missing)]
        );
        std::fs::write(
            dir.path().join(format!("{}.part", CATALOG[1].file)),
            b"half",
        )
        .unwrap();
        assert_eq!(
            status(dir.path())[1],
            (SORTFORMER, State::Partial { bytes: 4 })
        );
        assert_eq!(path(dir.path(), SORTFORMER), None);
        remove(dir.path(), SORTFORMER).unwrap();
        assert_eq!(status(dir.path())[1], (SORTFORMER, State::Missing));
    }
}
