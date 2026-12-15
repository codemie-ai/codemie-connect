//! The final pass of a recorded part (spec §7, §11): after the call, on this computer, from the
//! part's work folder (`<data>/recordings/<stamp>/`) to text files in its meeting's folder
//! (`<meeting>/recording/<stamp>/`). Audio never goes to the meeting folder.
//!
//! The steps, each before the next holds memory: echo is taken out of the mic (the cleaned mic is
//! written to a temporary WAV in the work folder, so neither track stays in memory), both tracks
//! are cut into utterances, the utterances the live pass didn't reach are decoded one by one,
//! read from the WAVs on disk, then the engine goes and the diarizer finds the remote voices,
//! which are named ([`name_voices`]). Then, in this order so a crash at any step leaves the part
//! either to transcribe again or done: the text is written (synced), the work folder's
//! `meta.json` says the audio is kept or deleted (so [`capture::recover`] never hands the part
//! out again, and removes audio left under `deleted`), and the WAVs go unless kept.
use super::capture::{self, write_synced, Audio, SessionMeta, TrackWriter, TRANSCRIBE_ERROR};
use super::speech::{aec, guards, models, vad, Block, Piece, Transcriber, Turn, RATE};
use super::voices::{name_voices, NameFrom, NamingInput};
use crate::workspace::models::{Result, WorkspaceError};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The live pass's text, one line per utterance (`live.jsonl` in the work folder).
pub const LIVE: &str = "live.jsonl";
/// The mic with the echo taken out, while the pass runs (removed after it).
const MIC_AEC: &str = "mic.aec.wav";
/// A final pass under way: how many were started on the part and never ended (Connect crashed,
/// was killed or ran out of memory). Removed when a pass ends, ok or failed.
pub const ATTEMPT: &str = "transcribe.attempt";
/// Passes that never ended after which a part isn't tried again by itself.
pub const MAX_ATTEMPTS: u32 = 2;
/// Audio left of an utterance after the part live already covered, below which it is skipped.
const MIN_REST_S: f64 = vad::MIN_S;

/// Which track a line was said on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Track {
    Me,
    Remote,
}

impl Track {
    pub(crate) fn file(self) -> &'static str {
        match self {
            Track::Me => "mic.wav",
            Track::Remote => "remote.wav",
        }
    }
}

/// A line of the recording's transcript (`segments.json`). Times are Unix ms.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecSegment {
    #[serde(rename = "start")]
    pub start_ms: i64,
    #[serde(rename = "end")]
    pub end_ms: i64,
    pub track: Track,
    /// The remote voice (from 1); `None` on the mic, or when the diarizer found nobody.
    pub voice: Option<u8>,
    pub name: String,
    pub name_from: NameFrom,
    pub text: String,
    pub lang: Option<String>,
}

/// One utterance the live pass decoded (a `live.jsonl` line). Times are seconds from the part's
/// start; `to` is how far the track was covered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveLine {
    pub track: Track,
    pub from: f64,
    pub to: f64,
    pub pieces: Vec<Piece>,
}

/// How the pass runs.
pub struct Pass<'a> {
    pub keep_audio: bool,
    /// Echo cancellation for speakers (Settings).
    pub aec: bool,
    /// Called before each utterance with the share done (decoded seconds over all seconds), and
    /// once more before the speakers are found: it returns when the pass may go on (the speech
    /// thread waits there while a call is on, and runs the live pass with the same models).
    pub yield_to: &'a mut dyn FnMut(f32, &mut Transcriber),
    /// Called before each block the echo canceller, the utterance cutter and the diarizer read:
    /// it returns when the pass may go on (the speech thread waits there while a call is on),
    /// so those stages yield too, between blocks.
    pub hold: &'a dyn Fn(),
}

/// A part's audio is gone or empty.
fn no_audio() -> WorkspaceError {
    WorkspaceError::new("no_audio", "Nothing was captured in this part of the call.")
}

fn io_failed(e: impl std::fmt::Display) -> WorkspaceError {
    WorkspaceError::new(
        "transcribe_failed",
        format!("The recording couldn't be read: {e}"),
    )
}

/// Whether a decoded line is kept: hallucinations and word lists are dropped.
pub fn keep(p: &Piece) -> bool {
    !p.text.trim().is_empty()
        && !guards::is_hallucination(&p.text)
        && !guards::is_word_list(&p.text)
}

/// The whole of the WAV at `path`, as f32 (tests: the final pass reads a block at a time).
#[cfg(test)]
pub(crate) fn read_all(path: &Path) -> Result<Vec<f32>> {
    testkit::noted("read");
    read_range(path, 0..usize::MAX)
}

/// Samples `range` of the WAV at `path` (cut to what it has), as f32.
pub(crate) fn read_range(path: &Path, range: Range<usize>) -> Result<Vec<f32>> {
    let mut r = hound::WavReader::open(path).map_err(io_failed)?;
    let len = r.duration() as usize;
    let (from, to) = (range.start.min(len), range.end.min(len));
    r.seek(from as u32).map_err(io_failed)?;
    r.samples::<i16>()
        .take(to - from)
        .map(|s| s.map(|v| f32::from(v) / 32768.0).map_err(io_failed))
        .collect()
}

/// Samples read at a time where a whole track isn't needed: 30 s, whole VAD frames (30 ms) and
/// whole pieces of the diarizer's stream (10 s, `nemo.rs`), so both see what a whole track gives.
const BLOCK: usize = RATE as usize * 30;

/// Hands the WAV at `path` to `each` [`BLOCK`] samples at a time, from its start, after `hold`
/// let each go on. A read that fails is kept in `unread` too, to tell it from `each`'s own
/// failures.
fn blocks(
    path: &Path,
    each: &mut Block<'_>,
    unread: &mut Option<WorkspaceError>,
    hold: &dyn Fn(),
) -> Result<()> {
    let mut failed = |e: hound::Error| unread.insert(io_failed(e)).clone();
    let mut r = hound::WavReader::open(path).map_err(&mut failed)?;
    let mut samples = r.samples::<i16>();
    let mut block = Vec::with_capacity(BLOCK);
    loop {
        hold();
        block.clear();
        for s in samples.by_ref().take(BLOCK) {
            block.push(f32::from(s.map_err(&mut failed)?) / 32768.0);
        }
        if block.is_empty() {
            return Ok(());
        }
        each(&block)?;
    }
}

/// The utterances of the WAV at `path` ([`vad::utterances`]), read a block at a time.
fn utterances_of(path: &Path, hold: &dyn Fn()) -> Result<Vec<Range<usize>>> {
    let mut vad = vad::Vad::new(RATE);
    blocks(
        path,
        &mut |block| {
            vad.push(block);
            Ok(())
        },
        &mut None,
        hold,
    )?;
    Ok(vad.finish())
}

/// The live pass's lines of part `work`.
pub fn read_live(work: &Path) -> Vec<LiveLine> {
    fs::read_to_string(work.join(LIVE))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// `speaking.jsonl`: `(t, names)` per tile read, seconds from the part's start.
pub(super) fn read_speaking(work: &Path) -> Vec<(f64, Vec<String>)> {
    parse_speaking(&fs::read_to_string(work.join("speaking.jsonl")).unwrap_or_default())
}

fn parse_speaking(text: &str) -> Vec<(f64, Vec<String>)> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| {
            let names = v["names"]
                .as_array()?
                .iter()
                .filter_map(|n| n.as_str().map(String::from))
                .collect();
            Some((v["t"].as_f64()?, names))
        })
        .collect()
}

/// `speaking.jsonl` read as it grows: each look parses only what was written since the last
/// (a line still being written waits for its end); replaced by a shorter file, it starts over.
#[derive(Debug, Default)]
pub(super) struct SpeakingTail {
    offset: u64,
    pub(super) rows: Vec<(f64, Vec<String>)>,
}

impl SpeakingTail {
    pub(super) fn refresh(&mut self, work: &Path) {
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = fs::File::open(work.join("speaking.jsonl")) else {
            return;
        };
        // Shorter than what was read: the file was replaced, so it is read again from its start.
        if f.metadata().is_ok_and(|m| m.len() < self.offset) {
            self.offset = 0;
            self.rows.clear();
        }
        if f.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut bytes = Vec::new();
        if f.read_to_end(&mut bytes).is_err() {
            return;
        }
        let Some(end) = bytes.iter().rposition(|b| *b == b'\n') else {
            return;
        };
        self.offset += end as u64 + 1;
        self.rows
            .extend(parse_speaking(&String::from_utf8_lossy(&bytes[..=end])));
    }
}

/// Per voice, how often Teams lit each name's tile (alone) while that voice spoke.
pub fn ring_votes(
    speaking: &[(f64, Vec<String>)],
    turns: &[Turn],
) -> BTreeMap<u8, BTreeMap<String, usize>> {
    let mut votes: BTreeMap<u8, BTreeMap<String, usize>> = BTreeMap::new();
    for (t, names) in speaking {
        let [name] = &names[..] else {
            continue;
        };
        if let Some(turn) = turns.iter().find(|x| x.start <= *t && *t < x.end) {
            *votes
                .entry(turn.voice)
                .or_default()
                .entry(name.clone())
                .or_default() += 1;
        }
    }
    votes
}

/// The other person of a one-to-one call, from `people.json` (everyone Teams showed, the
/// person included). With `me` (the person's own name) among them: the one left once it is
/// taken out. Unknown (empty), or written otherwise there ("Morgan, Taylor"): a call of two is
/// one-to-one, and the other is the one of the two whose tile lit (alone) more while the remote
/// track spoke (`theirs`); a tie names no one.
fn one_to_one(
    work: &Path,
    me: &str,
    speaking: &[(f64, Vec<String>)],
    theirs: &[Piece],
) -> Option<String> {
    let people: Vec<String> =
        serde_json::from_str(&fs::read_to_string(work.join("people.json")).ok()?).ok()?;
    let me = me.trim();
    let mine = |p: &String| p.trim().eq_ignore_ascii_case(me);
    if !me.is_empty() && people.iter().any(mine) {
        let others: Vec<&String> = people.iter().filter(|p| !mine(p)).collect();
        return match others[..] {
            [one] => Some(one.clone()),
            _ => None,
        };
    }
    let [a, b] = &people[..] else {
        return None;
    };
    let lit = |name: &String| {
        speaking
            .iter()
            .filter(|(_, names)| matches!(&names[..], [n] if n == name))
            .filter(|(t, _)| theirs.iter().any(|p| p.start <= *t && *t < p.end))
            .count()
    };
    match lit(a).cmp(&lit(b)) {
        std::cmp::Ordering::Greater => Some(a.clone()),
        std::cmp::Ordering::Less => Some(b.clone()),
        std::cmp::Ordering::Equal => None,
    }
}

/// The voice that spoke most of `p`.
fn voice_of(p: &Piece, turns: &[Turn]) -> Option<u8> {
    let mut by: BTreeMap<u8, f64> = BTreeMap::new();
    for t in turns {
        let overlap = p.end.min(t.end) - p.start.max(t.start);
        if overlap > 0.0 {
            *by.entry(t.voice).or_default() += overlap;
        }
    }
    by.into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(v, _)| v)
}

fn has_audio(path: &Path) -> bool {
    capture::samples_in(path) > 0
}

/// Writes the mic with the remote's echo removed to `out` (the work folder's temporary cleaned
/// mic), reading both WAVs a block at a time, and says whether it did. A track that can't be read
/// or a write that fails fails the pass; the canceller failing leaves the mic as it is.
fn cancel_echo(mic: &Path, remote: &Path, out: &Path, hold: &dyn Fn()) -> Result<bool> {
    let _ = fs::remove_file(out);
    // The error that fails the pass, kept beside the canceller's message.
    let failed = std::cell::RefCell::new(None::<WorkspaceError>);
    let fail = |e: WorkspaceError| {
        let message = e.message.clone();
        failed.borrow_mut().get_or_insert(e);
        message
    };
    let mut read_mic = |range: Range<usize>| {
        hold();
        read_range(mic, range).map_err(fail)
    };
    let mut read_remote = |range: Range<usize>| read_range(remote, range).map_err(fail);
    let mut writer: Option<TrackWriter> = None;
    let mut write = |pcm: &[f32]| -> io::Result<()> {
        match writer.as_mut() {
            Some(w) => w.write(pcm),
            None => writer.insert(TrackWriter::create(out)?).write(pcm),
        }
    };
    let found = aec::cancel(
        &mut aec::Track {
            len: capture::samples_in(mic) as usize,
            read: &mut read_mic,
        },
        &mut aec::Track {
            len: capture::samples_in(remote) as usize,
            read: &mut read_remote,
        },
        &mut |pcm: &[f32]| write(pcm).map_err(|e| fail(io_failed(e))),
    );
    let done = found.and_then(|found| match writer.take() {
        Some(w) => w.finish().map(|()| found).map_err(|e| fail(io_failed(e))),
        None => Ok(found),
    });
    match done {
        Ok(found) => Ok(found),
        Err(e) => {
            let _ = fs::remove_file(out);
            if let Some(failed) = failed.into_inner() {
                return Err(failed);
            }
            crate::commands::logger::write_line(
                &format!(
                    "Recording: echo cancellation failed, the mic track is used as it is: {e}"
                ),
                "stderr",
            );
            Ok(false)
        }
    }
}

/// The final pass of part `work` into `meeting_dir/recording/<stamp>/`, naming the voices from
/// `naming` (its `voices` and `ring_votes` are filled here, from the diarizer and
/// `speaking.jsonl`; `one_to_one` from `people.json` when not given).
pub fn finish(
    work: &Path,
    meeting_dir: &Path,
    tx: &mut Transcriber,
    naming: &NamingInput,
    pass: &mut Pass,
) -> Result<Vec<RecSegment>> {
    let meta = capture::read_meta(work).ok_or_else(no_audio)?;
    let stamp = work
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(no_audio)?;
    let (mic, remote) = (work.join(Track::Me.file()), work.join(Track::Remote.file()));
    let (has_mic, has_remote) = (has_audio(&mic), has_audio(&remote));
    if !has_mic && !has_remote {
        return Err(no_audio());
    }
    // Never while a call is on: wait for it first.
    (pass.yield_to)(0.0, tx);
    // An engine the live pass left in memory stays for the decoding: the tracks are read a block
    // at a time, and unloading it only to load it again kept about 150 MB of the first copy
    // resident under the second (spec §13's memory; the results doc has the numbers).
    // Echo: both tracks read and the cleaned mic written a block at a time.
    let mut mic_src = mic.clone();
    let mut cleaned = false;
    if pass.aec
        && has_mic
        && has_remote
        && cancel_echo(&mic, &remote, &work.join(MIC_AEC), pass.hold)?
    {
        mic_src = work.join(MIC_AEC);
        cleaned = true;
    }
    // Utterances, each track read a block at a time. What live decoded is reused inside the
    // spans it covered; the rest is decoded.
    let live = read_live(work);
    let min_rest = (MIN_REST_S * f64::from(RATE)) as usize;
    let mut pieces: Vec<(Track, Piece)> = Vec::new();
    let mut todo: Vec<(Track, &Path, Range<usize>)> = Vec::new();
    let (mut done, mut total) = (0usize, 0usize);
    for (track, src, has) in [
        (Track::Me, mic_src.as_path(), has_mic),
        (Track::Remote, remote.as_path(), has_remote),
    ] {
        if !has {
            continue;
        }
        // The echo canceller changed the mic: what live heard of it is stale.
        let reused: Vec<&LiveLine> = live
            .iter()
            .filter(|l| l.track == track && !(track == Track::Me && cleaned))
            .collect();
        let spans = covered(&reused);
        pieces.extend(
            reused
                .iter()
                .flat_map(|l| l.pieces.iter().cloned())
                .map(|p| (track, p)),
        );
        for r in utterances_of(src, pass.hold)? {
            total += r.len();
            let mut left = 0;
            for gap in uncovered(&r, &spans) {
                if gap.len() >= min_rest {
                    left += gap.len();
                    todo.push((track, src, gap));
                }
            }
            done += r.len() - left;
        }
    }
    let share = |done: usize| {
        if total == 0 {
            1.0
        } else {
            done as f32 / total as f32
        }
    };
    for (track, src, range) in todo {
        (pass.yield_to)(share(done), tx);
        let pcm = read_range(src, range.clone())?;
        let off = range.start as f64 / f64::from(RATE);
        for mut p in tx.decode(&pcm, None)? {
            p.start += off;
            p.end += off;
            pieces.push((track, p));
        }
        done += range.len();
    }
    (pass.yield_to)(share(done), tx);
    // What was said past the part's cut (the call ended, or the next began, before the recording
    // stopped) belongs to no meeting of it: neither its live text nor what was decoded is kept.
    let cut = capture::cut_of(work).map(|until| (until - meta.start) as f64 / 1000.0);
    pieces.retain(|(_, p)| keep(p) && cut.is_none_or(|cut| p.start < cut));
    pieces.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
    let (me, theirs): (Vec<_>, Vec<_>) = pieces.into_iter().partition(|(t, _)| *t == Track::Me);
    let theirs: Vec<Piece> = theirs.into_iter().map(|(_, p)| p).collect();
    let me = guards::drop_echo(me.into_iter().map(|(_, p)| p).collect(), &theirs);
    // Speakers: the engine goes before the diarizer comes, which is fed the remote track a block
    // at a time. A track that can't be read fails the pass; a diarizer that fails leaves the
    // voices unnamed, not the text lost.
    let mut voices_error = None;
    let turns = if theirs.is_empty() {
        Vec::new()
    } else {
        tx.unload();
        let mut unread = None;
        let hold = pass.hold;
        let found = tx.turns(&mut |each: &mut Block<'_>| blocks(&remote, each, &mut unread, hold));
        if let Some(e) = unread {
            return Err(e);
        }
        match found {
            Ok(turns) => turns,
            Err(e) => {
                capture::note(&format!(
                    "{stamp}'s voices weren't told apart: {}",
                    e.message
                ));
                voices_error = Some(format!("{}: {}", e.code, e.message));
                Vec::new()
            }
        }
    };
    let speaking = read_speaking(work);
    let input = NamingInput {
        voices: turns.iter().map(|t| t.voice).collect(),
        ring_votes: ring_votes(&speaking, &turns),
        one_to_one: naming
            .one_to_one
            .clone()
            .or_else(|| one_to_one(work, &naming.me, &speaking, &theirs)),
        ..naming.clone()
    };
    let names = name_voices(&input);
    let me_name = if naming.me.trim().is_empty() {
        "Me".to_string()
    } else {
        naming.me.clone()
    };
    let ms = |s: f64| meta.start + (s * 1000.0).round() as i64;
    let mut segments: Vec<RecSegment> = me
        .into_iter()
        .map(|p| RecSegment {
            start_ms: ms(p.start),
            end_ms: ms(p.end),
            track: Track::Me,
            voice: None,
            name: me_name.clone(),
            name_from: NameFrom::Me,
            text: p.text,
            lang: p.lang,
        })
        .collect();
    for p in theirs {
        let voice = voice_of(&p, &turns);
        let (name, name_from) = match voice.and_then(|v| names.get(&v)) {
            Some((n, from)) => (n.clone(), *from),
            None => match &input.one_to_one {
                Some(n) => (n.clone(), NameFrom::OneToOne),
                None => ("Speaker".to_string(), NameFrom::Unknown),
            },
        };
        segments.push(RecSegment {
            start_ms: ms(p.start),
            end_ms: ms(p.end),
            track: Track::Remote,
            voice,
            name,
            name_from,
            text: p.text,
            lang: p.lang,
        });
    }
    segments.sort_by_key(|s| (s.start_ms, s.end_ms));
    // In this order, so a crash at any step leaves the part either still to transcribe (audio
    // present) or done (text on disk): the text, synced; then the work folder's `audio`; then
    // the audio goes. Recovery removes audio left under `deleted`.
    let audio = if pass.keep_audio {
        Audio::Kept
    } else {
        Audio::Deleted
    };
    let closed = SessionMeta { audio, ..meta };
    let out = out_dir(meeting_dir, &stamp);
    let unwritable = |e: io::Error| {
        WorkspaceError::new(
            "folder_unwritable",
            format!(
                "Connect can’t write the recording’s transcript to {}: {e}",
                out.display()
            ),
        )
    };
    fs::create_dir_all(&out).map_err(unwritable)?;
    let pretty = |v: &serde_json::Value| serde_json::to_vec_pretty(v).unwrap_or_default();
    write_synced(
        &out.join("segments.json"),
        &pretty(&serde_json::to_value(&segments).unwrap_or_default()),
    )
    .map_err(unwritable)?;
    let speakers: Vec<serde_json::Value> = names
        .iter()
        .map(|(v, (name, from))| {
            json!({"voice": v, "name": name, "nameFrom": from,
                "ringVotes": input.ring_votes.get(v).cloned().unwrap_or_default()})
        })
        .collect();
    write_synced(
        &out.join("speakers.json"),
        &pretty(&json!({"me": me_name, "voices": speakers})),
    )
    .map_err(unwritable)?;
    write_synced(
        &out.join("meta.json"),
        &pretty(&json!({
            "start": closed.start, "end": closed.end, "reason": closed.reason,
            "tracks": closed.tracks, "engine": "nemo-speech.cpp", "model": models::PARAKEET,
            "diarizer": models::SORTFORMER, "voicesError": voices_error,
            "echoCancelled": cleaned, "audio": closed.audio, "work": work,
        })),
    )
    .map_err(unwritable)?;
    crash_point("text");
    capture::write_meta(work, &closed).map_err(io_failed)?;
    crash_point("meta");
    remove_audio(work, pass.keep_audio);
    Ok(segments)
}

/// Removes the cleaned mic, and the WAVs unless they are kept.
pub fn remove_audio(work: &Path, keep: bool) {
    let _ = fs::remove_file(work.join(MIC_AEC));
    if !keep {
        for t in [Track::Me, Track::Remote] {
            let _ = fs::remove_file(work.join(t.file()));
        }
    }
}

/// The sample spans `lines` covered, merged and in order.
fn covered(lines: &[&LiveLine]) -> Vec<Range<usize>> {
    let rate = f64::from(RATE);
    let mut spans: Vec<Range<usize>> = lines
        .iter()
        .map(|l| (l.from * rate).floor() as usize..(l.to * rate).ceil() as usize)
        .filter(|r| r.end > r.start)
        .collect();
    spans.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in spans {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

/// The parts of `r` outside `spans` (merged, in order).
fn uncovered(r: &Range<usize>, spans: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = r.start;
    for s in spans.iter().filter(|s| s.end > r.start && s.start < r.end) {
        if s.start > at {
            out.push(at..s.start);
        }
        at = at.max(s.end);
    }
    if at < r.end {
        out.push(at..r.end);
    }
    out
}

#[cfg(test)]
thread_local! {
    /// Tests: the step a pass "crashes" at.
    pub(crate) static CRASH_AT: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
}

/// Tests stop a pass here to stand for a crash or a quit.
fn crash_point(_at: &'static str) {
    #[cfg(test)]
    if CRASH_AT.with(std::cell::Cell::get) == Some(_at) {
        panic!("crashed at {_at}");
    }
}

/// [`finish`], with a failure written to the part's `transcribe.error` (`code: message`), so it
/// is never tried again by itself. The pass ends here, ok or failed: its attempt
/// ([`begin_attempt`]) is cleared.
pub fn transcribe_part(
    work: &Path,
    meeting_dir: &Path,
    tx: &mut Transcriber,
    naming: &NamingInput,
    pass: &mut Pass,
) -> Result<Vec<RecSegment>> {
    let out = finish(work, meeting_dir, tx, naming, pass);
    match &out {
        Ok(_) => end_attempt(work),
        Err(e) => fail(work, e),
    }
    out
}

/// Writes part `work`'s `transcribe.error` (`code: message`), which keeps it from being tried
/// again by itself.
pub fn fail(work: &Path, e: &WorkspaceError) {
    let _ = fs::remove_file(work.join(MIC_AEC));
    let text = format!("{}: {}\n", e.code, e.message);
    if let Err(w) = write_synced(&work.join(TRANSCRIBE_ERROR), text.as_bytes()) {
        capture::note(&format!("{}'s error wasn't written: {w}", work.display()));
    }
    end_attempt(work);
}

/// The passes started on part `work` that never ended.
pub fn attempts(work: &Path) -> u32 {
    fs::read_to_string(work.join(ATTEMPT))
        .ok()
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0)
}

/// A pass starts on part `work`: counted on disk before anything else, so one that takes Connect
/// down with it (where a panic aborts, or a kill) is known at the next start. The speech thread
/// counts it before [`transcribe_part`].
pub fn begin_attempt(work: &Path) -> Result<()> {
    write_synced(
        &work.join(ATTEMPT),
        format!("{}\n", attempts(work) + 1).as_bytes(),
    )
    .map_err(io_failed)
}

/// The pass on part `work` ended (or Retry starts over): no attempt is under way.
pub fn end_attempt(work: &Path) {
    let _ = fs::remove_file(work.join(ATTEMPT));
}

/// Connect quits during the pass on part `work`: a quit isn't a crash, so the attempt doesn't
/// count.
pub fn undo_attempt(work: &Path) {
    match attempts(work) {
        0 => {}
        1 => end_attempt(work),
        n => {
            if let Err(e) = write_synced(&work.join(ATTEMPT), format!("{}\n", n - 1).as_bytes()) {
                capture::note(&format!(
                    "{}'s attempts weren't written: {e}",
                    work.display()
                ));
            }
        }
    }
}

/// The error of a part whose work folder is gone (its meeting or folder was removed).
pub fn files_gone() -> WorkspaceError {
    WorkspaceError::new("recording_failed", "The recording's files are gone.")
}

/// The error of a part whose passes stopped Connect [`MAX_ATTEMPTS`] times.
pub fn crashed() -> WorkspaceError {
    WorkspaceError::new(
        "speech_failed",
        "Transcription stopped Connect; try again from the meeting.",
    )
}

/// How part `work`'s pass ended, from its work folder: done (`audio` kept or deleted: the text
/// was written first), failed (`transcribe.error`'s code and message; or no audio to
/// transcribe), or `None` while it still waits with its audio.
pub fn outcome(work: &Path) -> Option<std::result::Result<(), (String, String)>> {
    let meta = capture::read_meta(work);
    if meta.as_ref().is_some_and(|m| m.audio != Audio::Present) {
        return Some(Ok(()));
    }
    if let Ok(text) = fs::read_to_string(work.join(TRANSCRIBE_ERROR)) {
        let text = text.trim();
        let (code, message) = text.split_once(": ").unwrap_or(("transcribe_failed", text));
        return Some(Err((code.into(), message.into())));
    }
    let audio = [Track::Me, Track::Remote]
        .iter()
        .any(|t| has_audio(&work.join(t.file())));
    if meta.is_some() && audio {
        return None;
    }
    let e = no_audio();
    Some(Err((e.code, e.message)))
}

/// Whether part `work` still waits for its transcript: audio present and no error written.
pub fn waiting(work: &Path) -> bool {
    capture::read_meta(work).is_some_and(|m| m.audio == Audio::Present)
        && !work.join(TRANSCRIBE_ERROR).exists()
}

/// The meeting folder's text files of part `stamp`.
pub fn out_dir(meeting_dir: &Path, stamp: &str) -> PathBuf {
    meeting_dir.join("recording").join(stamp)
}

#[cfg(test)]
pub(crate) mod testkit {
    //! Parts written by hand and a transcriber over scripted models that log what they do.
    use super::*;
    use crate::recording::speech::{Blocks, Diarizer, Engine};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// The part's `t0`, Unix ms.
    pub const START_MS: i64 = 1_800_007_200_000;

    /// Speech-like audio: noise in 200 ms syllables with 100 ms gaps.
    pub fn talk(secs: f64) -> Vec<f32> {
        let mut x = 0x2545_f491_u32;
        (0..(secs * f64::from(RATE)) as usize)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if (i % (RATE as usize * 3 / 10)) < RATE as usize / 5 {
                    ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.6
                } else {
                    0.0
                }
            })
            .collect()
    }

    pub fn quiet(secs: f64) -> Vec<f32> {
        vec![0.0; (secs * f64::from(RATE)) as usize]
    }

    /// `n` utterances of `on` seconds, each after `off` seconds of silence, and `off` after.
    pub fn utterances(n: usize, on: f64, off: f64) -> Vec<f32> {
        let mut out = Vec::new();
        for _ in 0..n {
            out.extend(quiet(off));
            out.extend(talk(on));
        }
        out.extend(quiet(off));
        out
    }

    fn write_wav(path: &Path, pcm: &[f32]) -> io::Result<()> {
        let mut w = TrackWriter::create(path)?;
        w.write(pcm)?;
        w.finish()
    }

    /// A stopped part `stamp` under `home` with these tracks (an empty one isn't written).
    pub fn part(home: &Path, stamp: &str, mic: &[f32], remote: &[f32]) -> PathBuf {
        let work = capture::work_dir(home, stamp);
        fs::create_dir_all(&work).unwrap();
        let mut tracks = Vec::new();
        for (name, pcm) in [("mic", mic), ("remote", remote)] {
            if !pcm.is_empty() {
                write_wav(&work.join(format!("{name}.wav")), pcm).unwrap();
            }
            tracks.push(capture::TrackStats {
                name: name.into(),
                samples: pcm.len() as u64,
                ..Default::default()
            });
        }
        let len = mic.len().max(remote.len()) as i64 * 1000 / i64::from(RATE);
        capture::write_meta(
            &work,
            &SessionMeta {
                start: START_MS,
                end: Some(START_MS + len),
                reason: Some("call_ended".into()),
                tracks,
                audio: Audio::Present,
            },
        )
        .unwrap();
        work
    }

    pub type Log = Arc<Mutex<Vec<String>>>;

    fn push(log: &Log, what: &str) {
        log.lock().unwrap().push(what.into());
    }

    thread_local! {
        /// Where this thread's whole-track reads are logged, when a test watches them.
        static READS: std::cell::RefCell<Option<Log>> = const { std::cell::RefCell::new(None) };
    }

    /// Logs this thread's whole-track reads (`read`) into `log` too.
    pub fn watch_reads(log: &Log) {
        READS.with(|r| *r.borrow_mut() = Some(log.clone()));
    }

    pub(super) fn noted(what: &str) {
        READS.with(|r| {
            if let Some(log) = r.borrow().as_ref() {
                push(log, what);
            }
        });
    }

    /// This process's peak resident memory so far, MB: macOS's `ru_maxrss` (bytes), Windows' peak
    /// working set; `None` where it isn't read.
    pub fn peak_rss_mb() -> Option<i64> {
        #[cfg(unix)]
        {
            // SAFETY: getrusage fills the struct it is given.
            let mut u: libc::rusage = unsafe { std::mem::zeroed() };
            unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
            Some(u.ru_maxrss / (1024 * 1024))
        }
        #[cfg(windows)]
        {
            use windows::Win32::System::ProcessStatus::{
                K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
            };
            use windows::Win32::System::Threading::GetCurrentProcess;
            let mut m = PROCESS_MEMORY_COUNTERS::default();
            let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            // SAFETY: fills the `size` bytes of counters it is given, for this process.
            unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size) }
                .as_bool()
                .then_some((m.PeakWorkingSetSize / (1024 * 1024)) as i64)
        }
        #[cfg(not(any(unix, windows)))]
        None
    }

    /// What the scripted models do.
    #[derive(Default)]
    pub struct Script {
        /// What each decode returns, in order (times from the utterance's start).
        pub pieces: Mutex<VecDeque<Vec<Piece>>>,
        pub turns: Vec<Turn>,
        /// Every decode fails.
        pub fail: bool,
        /// Wall time per decode.
        pub delay: Duration,
        /// The diarizer fails.
        pub turns_fail: bool,
        /// The next decode panics (once).
        pub panic_once: std::sync::atomic::AtomicBool,
    }

    struct ScriptEngine(Arc<Script>, Log);
    impl Engine for ScriptEngine {
        fn decode(&mut self, _pcm: &[f32], _hint: Option<&str>) -> Result<Vec<Piece>> {
            push(&self.1, "decode");
            if self
                .0
                .panic_once
                .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                panic!("the engine crashed");
            }
            std::thread::sleep(self.0.delay);
            if self.0.fail {
                return Err(WorkspaceError::new("speech_failed", "The model crashed."));
            }
            Ok(self
                .0
                .pieces
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_default())
        }
    }
    impl Drop for ScriptEngine {
        fn drop(&mut self) {
            push(&self.1, "engine-");
        }
    }

    struct ScriptDiarizer(Arc<Script>, Log);
    impl Diarizer for ScriptDiarizer {
        fn turns(&mut self, remote: &mut Blocks<'_>) -> Result<Vec<Turn>> {
            // Fed the whole track, as the real diarizer is.
            remote(&mut |_block| Ok(()))?;
            push(&self.1, "turns");
            if self.0.turns_fail {
                return Err(WorkspaceError::new(
                    "speech_failed",
                    "The diarizer crashed.",
                ));
            }
            Ok(self.0.turns.clone())
        }
    }
    impl Drop for ScriptDiarizer {
        fn drop(&mut self) {
            push(&self.1, "diarizer-");
        }
    }

    /// A transcriber over `script`, logging loads (`engine+`, `diarizer+`), drops and calls.
    pub fn transcriber(script: &Arc<Script>, log: &Log) -> Transcriber {
        let (s, l) = (script.clone(), log.clone());
        let (s2, l2) = (script.clone(), log.clone());
        Transcriber::new(
            Box::new(move |_gpu| {
                push(&l, "engine+");
                Ok(Box::new(ScriptEngine(s.clone(), l.clone())) as Box<dyn Engine>)
            }),
            Box::new(move |_gpu| {
                push(&l2, "diarizer+");
                Ok(Box::new(ScriptDiarizer(s2.clone(), l2.clone())) as Box<dyn Diarizer>)
            }),
        )
    }

    pub fn said(text: &str) -> Vec<Piece> {
        vec![Piece {
            start: 0.3,
            end: 1.5,
            text: text.into(),
            lang: None,
        }]
    }

    pub fn count(log: &Log, what: &str) -> usize {
        log.lock().unwrap().iter().filter(|w| *w == what).count()
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::*;
    use super::*;
    use std::sync::Arc;

    fn naming() -> NamingInput {
        NamingInput {
            me: "Taylor Morgan".into(),
            ..Default::default()
        }
    }

    fn run(
        work: &Path,
        meeting: &Path,
        tx: &mut Transcriber,
        keep_audio: bool,
    ) -> Result<Vec<RecSegment>> {
        let mut go = |_: f32, _: &mut Transcriber| {};
        // As the speech thread does: counted first.
        begin_attempt(work)?;
        transcribe_part(
            work,
            meeting,
            tx,
            &naming(),
            &mut Pass {
                keep_audio,
                aec: true,
                yield_to: &mut go,
                hold: &|| {},
            },
        )
    }

    /// Every file under `dir`, recursively.
    fn files(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(files(&p));
            } else {
                out.push(p);
            }
        }
        out.sort();
        out
    }

    /// The call ended at 5 s but the recording stopped later: what was said after the cut, live or
    /// decoded, isn't in the transcript.
    #[test]
    fn final_pass_drops_what_was_said_past_the_cut() {
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        // Three remote utterances (at 1, 4 and 7 s); live heard none of them.
        let work = part(
            home.path(),
            "2027-01-15_100000",
            &[],
            &utterances(3, 2.0, 1.0),
        );
        fs::write(work.join(capture::UNTIL), (START_MS + 5000).to_string()).unwrap();
        let script = Arc::new(Script::default());
        *script.pieces.lock().unwrap() = [said("One."), said("Two."), said("Three.")].into();
        let log = Log::default();
        let segments = run(&work, &meeting, &mut transcriber(&script, &log), false).unwrap();
        let text: Vec<&str> = segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, ["One.", "Two."]);
    }

    /// A cut is written only when it falls over a second before the part stopped.
    #[test]
    fn a_cut_is_written_only_well_before_the_stop() {
        let dir = tempfile::tempdir().unwrap();
        let meta = SessionMeta {
            start: START_MS,
            end: Some(START_MS + 60_000),
            ..Default::default()
        };
        capture::cut_at(dir.path(), &meta, START_MS + 59_500);
        assert_eq!(capture::cut_of(dir.path()), None, "a Stop's own second");
        capture::cut_at(dir.path(), &meta, START_MS + 30_000);
        assert_eq!(capture::cut_of(dir.path()), Some(START_MS + 30_000));
    }

    #[test]
    fn final_pass_reuses_live_pieces() {
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        // Three remote utterances (at 1, 4 and 7 s); the mic said nothing.
        let remote = utterances(3, 2.0, 1.0);
        let work = part(home.path(), "2027-01-15_100000", &[], &remote);
        let live: Vec<String> = [(0.8, 3.2, "One."), (3.8, 6.2, "Two."), (6.8, 9.2, "Three.")]
            .iter()
            .map(|(from, to, text)| {
                serde_json::to_string(&LiveLine {
                    track: Track::Remote,
                    from: *from,
                    to: *to,
                    pieces: vec![Piece {
                        start: from + 0.2,
                        end: to - 0.2,
                        text: (*text).into(),
                        lang: None,
                    }],
                })
                .unwrap()
            })
            .collect();
        fs::write(work.join(LIVE), live.join("\n")).unwrap();
        let (script, log) = (Arc::new(Script::default()), Log::default());
        let segments = run(&work, &meeting, &mut transcriber(&script, &log), false).unwrap();
        assert_eq!(count(&log, "decode"), 0, "live covered the remote track");
        let text: Vec<&str> = segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, ["One.", "Two.", "Three."]);
        assert!(segments.iter().all(|s| s.track == Track::Remote));
        assert_eq!(segments[0].start_ms, START_MS + 1000);
        // Live reached only the first utterance: the other two are decoded.
        let work = part(home.path(), "2027-01-15_110000", &[], &remote);
        fs::write(work.join(LIVE), &live[0]).unwrap();
        let script = Arc::new(Script::default());
        *script.pieces.lock().unwrap() = [said("Zwei."), said("Drei.")].into();
        let log = Log::default();
        let segments = run(&work, &meeting, &mut transcriber(&script, &log), false).unwrap();
        assert_eq!(count(&log, "decode"), 2);
        let text: Vec<&str> = segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, ["One.", "Zwei.", "Drei."]);
    }

    #[test]
    fn audio_deleted_after_transcript_unless_kept() {
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        let speech = utterances(2, 1.5, 1.0);
        for (stamp, keep) in [("2027-01-15_100000", false), ("2027-01-15_110000", true)] {
            let work = part(home.path(), stamp, &speech, &speech);
            let (script, log) = (Arc::new(Script::default()), Log::default());
            run(&work, &meeting, &mut transcriber(&script, &log), keep).unwrap();
            for t in ["mic.wav", "remote.wav"] {
                assert_eq!(work.join(t).exists(), keep, "{stamp} {t}");
            }
            assert!(!work.join(MIC_AEC).exists());
            let want = if keep { Audio::Kept } else { Audio::Deleted };
            assert_eq!(capture::read_meta(&work).unwrap().audio, want);
            let meta: serde_json::Value = serde_json::from_slice(
                &fs::read(out_dir(&meeting, stamp).join("meta.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(meta["audio"], if keep { "kept" } else { "deleted" });
            assert!(!waiting(&work));
        }
        // Neither is handed out again at the next start.
        assert_eq!(capture::recover(home.path()), Vec::<PathBuf>::new());
    }

    #[test]
    fn no_audio_is_ever_written_to_the_meeting_folder() {
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        // The mic hears the remote's echo, so the echo canceller writes a cleaned mic.
        let remote = utterances(4, 2.0, 1.0);
        let mut mic = quiet(0.12);
        mic.extend(remote.iter().map(|x| x * 0.4));
        mic.truncate(remote.len());
        let work = part(home.path(), "2027-01-15_100000", &mic, &remote);
        let (script, log) = (Arc::new(Script::default()), Log::default());
        *script.pieces.lock().unwrap() = (0..8).map(|i| said(&format!("Line {i} here."))).collect();
        run(&work, &meeting, &mut transcriber(&script, &log), true).unwrap();
        let out = out_dir(&meeting, "2027-01-15_100000");
        let names: Vec<String> = files(&meeting)
            .iter()
            .map(|p| p.strip_prefix(&out).unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["meta.json", "segments.json", "speakers.json"]);
        for f in files(&meeting) {
            let head = fs::read(&f).unwrap();
            assert!(!head.starts_with(b"RIFF"), "{}", f.display());
        }
        // Kept audio stays in the work folder only.
        assert!(work.join("mic.wav").exists() && work.join("remote.wav").exists());
    }

    /// The engine the live pass loaded decodes the final pass too: loaded once, not unloaded and
    /// loaded again.
    #[test]
    fn the_final_pass_keeps_the_live_engine() {
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        let speech = utterances(2, 1.5, 1.0);
        let work = part(home.path(), "2027-01-15_100000", &[], &speech);
        let script = Arc::new(Script {
            pieces: std::sync::Mutex::new([said("Hello there."), said("Bye now.")].into()),
            ..Default::default()
        });
        let log = Log::default();
        let mut tx = transcriber(&script, &log);
        // What the live pass leaves.
        tx.engine().unwrap();
        run(&work, &meeting, &mut tx, false).unwrap();
        let log = log.lock().unwrap().clone();
        assert_eq!(
            log,
            [
                "engine+",
                "decode",
                "decode",
                "engine-",
                "diarizer+",
                "turns"
            ],
            "one engine, from the live pass to the diarizer"
        );
    }

    #[test]
    fn engine_unloaded_before_diarizer_in_the_final_pass() {
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        let speech = utterances(2, 1.5, 1.0);
        let work = part(home.path(), "2027-01-15_100000", &[], &speech);
        let script = Arc::new(Script {
            pieces: std::sync::Mutex::new([said("Hello there."), said("Bye now.")].into()),
            turns: vec![
                Turn {
                    start: 0.0,
                    end: 3.0,
                    voice: 1,
                },
                Turn {
                    start: 3.0,
                    end: 9.0,
                    voice: 2,
                },
            ],
            ..Default::default()
        });
        let log = Log::default();
        watch_reads(&log);
        fs::write(
            work.join("speaking.jsonl"),
            "{\"t\":1.5,\"names\":[\"Ann Lee\"]}\n{\"t\":2.0,\"names\":[\"Ann Lee\"]}\n",
        )
        .unwrap();
        let segments = run(&work, &meeting, &mut transcriber(&script, &log), false).unwrap();
        let log = log.lock().unwrap().clone();
        // No whole track is read (the VAD and the diarizer read a block at a time), and the
        // engine and the diarizer are never in memory together.
        assert_eq!(
            log,
            [
                "engine+",
                "decode",
                "decode",
                "engine-",
                "diarizer+",
                "turns",
                // The transcriber goes at the end of the statement above.
                "diarizer-"
            ],
            "the engine goes before the diarizer comes"
        );
        assert_eq!(
            (segments[0].voice, segments[0].name.as_str()),
            (Some(1), "Ann Lee")
        );
        assert_eq!(segments[0].name_from, NameFrom::TeamsWindow);
        assert_eq!(
            (segments[1].voice, segments[1].name.as_str()),
            (Some(2), "Speaker 2")
        );
    }

    /// The whole final pass on the real models, timed. Run by hand, as
    /// `speech::nemo`'s `real_model_transcribes_fixture` (same variables), with
    /// `cargo test real_model_final_pass -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs NeMo-Speech.cpp and the models; run by hand"]
    fn real_model_final_pass() {
        let var = |k: &str| PathBuf::from(std::env::var(k).unwrap_or_else(|_| panic!("set {k}")));
        let (models_dir, fixture) = (var("SPEECH_TEST_MODELS"), var("SPEECH_TEST_FIXTURE"));
        let home = tempfile::tempdir().unwrap();
        let track = |name: &str| read_all(&fixture.join(format!("{name}.wav"))).unwrap();
        let (mic, remote) = (track("mic"), track("remote"));
        let work = part(home.path(), "2027-01-15_100000", &mic, &remote);
        let meeting = home.path().join("meeting");
        let mut tx = Transcriber::nemo(&models_dir);
        let started = std::time::Instant::now();
        let segments = run(&work, &meeting, &mut tx, false).unwrap();
        let wall = started.elapsed().as_secs_f64();
        let audio = mic.len().max(remote.len()) as f64 / f64::from(RATE);
        let voices: std::collections::BTreeSet<_> =
            segments.iter().filter_map(|s| s.voice).collect();
        println!(
            "final pass: {} segments ({} me), voices {voices:?}, {wall:.1} s for {audio:.1} s of call \
             (RTF {:.4}), peak RSS {:?} MB",
            segments.len(),
            segments.iter().filter(|s| s.track == Track::Me).count(),
            wall / audio,
            testkit::peak_rss_mb()
        );
        for s in segments.iter().take(4) {
            println!("  {:?} {} [{:?}]: {}", s.track, s.name, s.name_from, s.text);
        }
        assert!(!segments.is_empty());
    }

    /// The final pass's VAD reads the track a block at a time; its cuts are the one-pass cuts of
    /// the whole track, across block boundaries and a last short block.
    #[test]
    fn the_vad_read_in_blocks_cuts_as_the_whole_track() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("remote.wav");
        let mut track = utterances(14, 4.3, 1.1);
        track.extend(talk(2.0));
        assert!(track.len() > 2 * BLOCK && !track.len().is_multiple_of(BLOCK));
        let mut w = TrackWriter::create(&path).unwrap();
        w.write(&track).unwrap();
        w.finish().unwrap();
        let whole = vad::utterances(&read_all(&path).unwrap(), RATE);
        assert!(whole.len() >= 14, "{whole:?}");
        assert_eq!(utterances_of(&path, &|| {}).unwrap(), whole);
    }

    #[test]
    fn a_failed_pass_writes_its_error_and_keeps_the_audio() {
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        let speech = utterances(1, 1.5, 1.0);
        let work = part(home.path(), "2027-01-15_100000", &speech, &speech);
        let script = Arc::new(Script {
            fail: true,
            ..Default::default()
        });
        let err = run(
            &work,
            &meeting,
            &mut transcriber(&script, &Log::default()),
            false,
        )
        .unwrap_err();
        assert_eq!(err.code, "speech_failed");
        let written = fs::read_to_string(work.join(TRANSCRIBE_ERROR)).unwrap();
        assert!(written.starts_with("speech_failed: "), "{written}");
        assert!(work.join("mic.wav").exists() && work.join("remote.wav").exists());
        assert!(!waiting(&work));
        assert_eq!(capture::recover(home.path()), Vec::<PathBuf>::new());
    }

    /// Live lines are reused only inside the spans they cover: an utterance live missed between
    /// two it decoded (it was paused) is decoded by the final pass.
    #[test]
    fn final_pass_decodes_what_live_skipped_between_its_lines() {
        let home = tempfile::tempdir().unwrap();
        let remote = utterances(3, 1.5, 1.0);
        let work = part(home.path(), "2027-01-15_100000", &[], &remote);
        let cuts = vad::utterances(&remote, RATE);
        assert_eq!(cuts.len(), 3);
        let rate = f64::from(RATE);
        let line = |r: &Range<usize>, text: &str| {
            let from = r.start as f64 / rate;
            let line = LiveLine {
                track: Track::Remote,
                from,
                to: r.end as f64 / rate,
                pieces: vec![Piece {
                    start: from + 0.3,
                    end: from + 1.5,
                    text: text.into(),
                    lang: None,
                }],
            };
            serde_json::to_string(&line).unwrap() + "\n"
        };
        fs::write(
            work.join(LIVE),
            line(&cuts[0], "One here.") + &line(&cuts[2], "Three here."),
        )
        .unwrap();
        let script = Arc::new(Script::default());
        *script.pieces.lock().unwrap() = [said("Two here.")].into();
        let log = Log::default();
        let segments = run(
            &work,
            &home.path().join("meeting"),
            &mut transcriber(&script, &log),
            false,
        )
        .unwrap();
        assert_eq!(count(&log, "decode"), 1, "only the one live missed");
        let text: Vec<&str> = segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, ["One here.", "Two here.", "Three here."]);
    }

    /// A crash or quit between the pass's last steps (text written; work folder's `audio`
    /// written) ends, at the next start, either done or transcribed once more: never waiting
    /// for ever, never "no audio" beside its text.
    #[test]
    fn a_crash_at_any_step_ends_ready_or_transcribed_once() {
        for at in ["text", "meta"] {
            for keep in [false, true] {
                let home = tempfile::tempdir().unwrap();
                let meeting = home.path().join("meeting");
                let stamp = "2027-01-15_100000";
                let speech = utterances(1, 1.0, 1.0);
                let work = part(home.path(), stamp, &speech, &speech);
                let script = Arc::new(Script::default());
                *script.pieces.lock().unwrap() = (0..4).map(|_| said("Hello there.")).collect();
                let log = Log::default();
                let mut tx = transcriber(&script, &log);
                CRASH_AT.with(|c| c.set(Some(at)));
                let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(&work, &meeting, &mut tx, keep)
                }));
                CRASH_AT.with(|c| c.set(None));
                assert!(crashed.is_err(), "{at}");
                // The next start.
                let queued = capture::recover(home.path());
                match outcome(&work) {
                    None => {
                        assert_eq!(queued, std::slice::from_ref(&work), "{at}");
                        run(&work, &meeting, &mut tx, keep).unwrap();
                        assert_eq!(outcome(&work), Some(Ok(())), "{at}");
                        assert_eq!(count(&log, "decode"), 4, "once more: {at}");
                    }
                    Some(out) => {
                        assert_eq!(out, Ok(()), "{at} keep={keep}");
                        assert!(queued.is_empty(), "{at}");
                    }
                }
                assert!(out_dir(&meeting, stamp).join("segments.json").exists());
                assert!(out_dir(&meeting, stamp).join("meta.json").exists());
                assert_eq!(work.join("mic.wav").exists(), keep, "{at} keep={keep}");
                assert_eq!(work.join("remote.wav").exists(), keep, "{at} keep={keep}");
            }
        }
    }

    /// The remote track can't be read when the diarizer reads it: the pass fails with that read's
    /// error (not the voices left unnamed, as for the diarizer's own failure), and the read error
    /// isn't taken for a GPU failure: the model isn't rebuilt on the CPU.
    #[test]
    fn a_remote_track_unreadable_in_the_diarizer_fails_the_pass() {
        use crate::recording::speech::{fake::FakeEngine, Blocks, Diarizer, Engine};
        struct Gone(PathBuf);
        impl Diarizer for Gone {
            fn turns(&mut self, remote: &mut Blocks<'_>) -> Result<Vec<Turn>> {
                fs::write(&self.0, b"not a wav").unwrap();
                remote(&mut |_| Ok(()))?;
                Ok(Vec::new())
            }
            fn gpu(&self) -> bool {
                true
            }
        }
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        let work = part(
            home.path(),
            "2027-01-15_100000",
            &[],
            &utterances(2, 1.0, 1.0),
        );
        let remote = work.join("remote.wav");
        let loads = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = loads.clone();
        let mut tx = Transcriber::new(
            Box::new(|gpu| {
                Ok(Box::new(FakeEngine {
                    script: [said("Hello there."), said("Bye now.")].into(),
                    gpu,
                    ..FakeEngine::default()
                }) as Box<dyn Engine>)
            }),
            Box::new(move |gpu| {
                seen.lock().unwrap().push(gpu);
                Ok(Box::new(Gone(remote.clone())) as Box<dyn Diarizer>)
            }),
        );
        let e = run(&work, &meeting, &mut tx, false).unwrap_err();
        assert_eq!(e.code, "transcribe_failed", "{}", e.message);
        assert_eq!(*loads.lock().unwrap(), [true], "not rebuilt on the CPU");
    }

    /// A diarizer that fails leaves the voices unnamed (the one-to-one's other person, else
    /// "Speaker"), not the text lost; `meta.json` says why.
    #[test]
    fn a_failed_diarizer_keeps_the_text_with_unnamed_voices() {
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        let work = part(
            home.path(),
            "2027-01-15_100000",
            &[],
            &utterances(2, 1.0, 1.0),
        );
        let script = Arc::new(Script {
            turns_fail: true,
            ..Default::default()
        });
        *script.pieces.lock().unwrap() = [said("Hello there."), said("Bye now.")].into();
        let segments = run(
            &work,
            &meeting,
            &mut transcriber(&script, &Log::default()),
            false,
        )
        .unwrap();
        let names: Vec<(&str, NameFrom)> = segments
            .iter()
            .map(|s| (s.name.as_str(), s.name_from))
            .collect();
        assert_eq!(
            names,
            [
                ("Speaker", NameFrom::Unknown),
                ("Speaker", NameFrom::Unknown)
            ]
        );
        let meta: serde_json::Value = serde_json::from_slice(
            &fs::read(out_dir(&meeting, "2027-01-15_100000").join("meta.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(meta["voicesError"], "speech_failed: The diarizer crashed.");
        assert_eq!(outcome(&work), Some(Ok(())));
    }

    /// The one-to-one's other person: with the person's own name known, the one left in
    /// `people.json`; unknown, a call of two still is one-to-one, the other being whose tile lit
    /// while the remote spoke.
    #[test]
    fn one_to_one_without_my_name_counts_the_people() {
        let home = tempfile::tempdir().unwrap();
        let work = part(
            home.path(),
            "2027-01-15_100000",
            &[],
            &utterances(1, 1.0, 1.0),
        );
        fs::write(work.join("people.json"), r#"["Taylor Morgan","Ann Lee"]"#).unwrap();
        let theirs = said("Hello there.");
        let speaking = vec![
            (0.5, vec!["Ann Lee".to_string()]),
            (1.0, vec!["Ann Lee".to_string()]),
            (2.5, vec!["Taylor Morgan".to_string()]),
        ];
        let other = |me: &str| one_to_one(&work, me, &speaking, &theirs);
        assert_eq!(other("Taylor Morgan").as_deref(), Some("Ann Lee"));
        assert_eq!(
            other("").as_deref(),
            Some("Ann Lee"),
            "count, then the tiles"
        );
        fs::write(
            work.join("people.json"),
            r#"["Taylor Morgan","Ann Lee","Bo Chen"]"#,
        )
        .unwrap();
        assert_eq!(other(""), None, "three people");
        // The person's name written otherwise in the roster: the people are counted.
        fs::write(work.join("people.json"), r#"["Morgan, Taylor","Ann Lee"]"#).unwrap();
        assert_eq!(other("Taylor Morgan").as_deref(), Some("Ann Lee"));
    }

    /// A pass that takes Connect down (a panic where panics abort, a kill, out of memory) leaves
    /// its attempt counted: the part is tried once more at the next start, and after a second
    /// such pass it fails, its audio kept for Retry. A pass that ends clears the count.
    #[test]
    fn passes_that_never_ended_are_retried_once_then_given_up() {
        let home = tempfile::tempdir().unwrap();
        let meeting = home.path().join("meeting");
        let speech = utterances(1, 1.0, 1.0);
        let work = part(home.path(), "2027-01-15_100000", &speech, &speech);
        let script = Arc::new(Script::default());
        let mut tx = transcriber(&script, &Log::default());
        let crash = |tx: &mut Transcriber| {
            CRASH_AT.with(|c| c.set(Some("text")));
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&work, &meeting, tx, false)
            }));
            CRASH_AT.with(|c| c.set(None));
            assert!(out.is_err());
        };
        crash(&mut tx);
        assert_eq!(attempts(&work), 1);
        assert_eq!(
            capture::recover(home.path()),
            std::slice::from_ref(&work),
            "once more"
        );
        crash(&mut tx);
        assert_eq!(attempts(&work), 2);
        assert!(capture::recover(home.path()).is_empty(), "given up");
        let error = fs::read_to_string(work.join(TRANSCRIBE_ERROR)).unwrap();
        assert_eq!(
            error.trim(),
            "speech_failed: Transcription stopped Connect; try again from the meeting."
        );
        assert!(work.join("mic.wav").exists() && work.join("remote.wav").exists());
        assert_eq!(attempts(&work), 0);
        // Ended passes, ok or failed, leave no count; a quit takes its attempt back.
        fs::remove_file(work.join(TRANSCRIBE_ERROR)).unwrap();
        run(&work, &meeting, &mut tx, true).unwrap();
        assert_eq!(attempts(&work), 0);
        let failing = part(home.path(), "2027-01-15_110000", &speech, &speech);
        let broken = Arc::new(Script {
            fail: true,
            ..Default::default()
        });
        assert!(run(
            &failing,
            &meeting,
            &mut transcriber(&broken, &Log::default()),
            false
        )
        .is_err());
        assert_eq!(attempts(&failing), 0);
        begin_attempt(&failing).unwrap();
        begin_attempt(&failing).unwrap();
        undo_attempt(&failing);
        assert_eq!(attempts(&failing), 1);
        undo_attempt(&failing);
        assert!(!failing.join(ATTEMPT).exists());
    }
}
