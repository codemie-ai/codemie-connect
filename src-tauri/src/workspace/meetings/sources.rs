//! A meeting's sources (spec §8): the Teams transcript, the recording's parts, and Best of both
//! built from the two without AI. The recording's clock is the truth (Unix ms); Teams' lines are
//! placed on it at `transcriptStart` shifted by the offset that makes the most words meet.
use super::folder;
use super::model::{MeetingRecord, PartState};
use super::vtt::{self, Segment};
use crate::recording::finish::{out_dir, RecSegment, Track};
use crate::recording::voices::{name_voices, NamingInput};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Teams has nothing for longer than this (seconds) while the recording has speech: a gap in
/// its coverage.
pub const GAP_S: i64 = 30;
/// The offset is looked for this far (seconds) either side of `transcriptStart`.
pub const WINDOW_S: i64 = 120;
/// Fewer matched words than this and the offset is not trusted.
pub const MIN_WORDS: usize = 20;

/// Where a transcript (or a task, or a notes version) comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    #[default]
    Teams,
    Recording,
    Combined,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Teams => "teams",
            Source::Recording => "recording",
            Source::Combined => "combined",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "teams" => Some(Source::Teams),
            "recording" => Some(Source::Recording),
            "combined" => Some(Source::Combined),
            _ => None,
        }
    }
}

/// One line of a transcript on the recording's clock (Unix ms).
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub at_ms: i64,
    pub end_ms: i64,
    pub name: String,
    pub text: String,
    /// `Teams` or `Recording`: which transcript the line was taken from.
    pub from: Source,
}

/// Words every conversation is full of: they line up anything with anything.
const FILLERS: &[&str] = &[
    "the", "and", "you", "yeah", "yes", "okay", "that", "this", "with", "for", "are", "was",
    "have", "not", "but", "just", "what", "can", "all", "now", "will", "it's", "i'm", "так", "это",
    "що", "але", "как", "там", "вот",
];

/// Lower-case words of three letters or more, fillers left out.
fn words(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| w.chars().count() >= 3 && !FILLERS.contains(w))
        .map(String::from)
        .collect()
}

/// The shift (seconds) that places Teams' lines (`teams_start` + their `start`, Unix ms) on the
/// recording's clock: each pair of lines sharing words votes for its difference within
/// ±[`WINDOW_S`]; the best second and its neighbours give the weighted shift. `None` when under
/// [`MIN_WORDS`] words meet there.
pub fn offset_s(teams: &[Segment], rec: &[RecSegment], teams_start: i64) -> Option<f64> {
    let rec_words: Vec<(i64, BTreeSet<String>)> =
        rec.iter().map(|r| (r.start_ms, words(&r.text))).collect();
    // second -> (matched words, sum of words × delta ms)
    let mut votes: BTreeMap<i64, (usize, f64)> = BTreeMap::new();
    for t in teams {
        let at = teams_start + (t.start * 1000.0).round() as i64;
        let tw = words(&t.text);
        if tw.is_empty() {
            continue;
        }
        for (r_at, rw) in &rec_words {
            let delta = r_at - at;
            if delta.abs() > WINDOW_S * 1000 {
                continue;
            }
            // One shared word is chance; two or more is the same thing said.
            let n = tw.intersection(rw).count();
            if n >= 2 {
                let v = votes.entry(delta.div_euclid(1000)).or_default();
                v.0 += n;
                v.1 += n as f64 * delta as f64;
            }
        }
    }
    let around = |s: i64| -> (usize, f64) {
        (s - 2..=s + 2)
            .filter_map(|k| votes.get(&k))
            .fold((0, 0.0), |(n, w), (a, b)| (n + a, w + b))
    };
    let best = votes.keys().copied().max_by_key(|&s| around(s).0)?;
    let (n, weighted) = around(best);
    // The peak must clearly beat every shift outside it (by half again), or the transcripts
    // don't line up: the same small talk matches at every shift.
    let runner_up = votes
        .keys()
        .filter(|&&s| (s - best).abs() > 4)
        .map(|&s| around(s).0)
        .max()
        .unwrap_or(0);
    (n >= MIN_WORDS && n * 2 > runner_up * 3).then(|| weighted / n as f64 / 1000.0)
}

/// Teams' segments on the recording's clock.
pub fn teams_lines(teams: &[Segment], teams_start: i64, offset_s: f64) -> Vec<Line> {
    let at = |s: f64| teams_start + ((s + offset_s) * 1000.0).round() as i64;
    teams
        .iter()
        .map(|t| Line {
            at_ms: at(t.start),
            end_ms: at(t.end),
            name: t.name.clone(),
            text: t.text.clone(),
            from: Source::Teams,
        })
        .collect()
}

/// The recording's segments as lines.
pub fn rec_lines(rec: &[RecSegment]) -> Vec<Line> {
    rec.iter()
        .map(|r| Line {
            at_ms: r.start_ms,
            end_ms: r.end_ms,
            name: r.name.clone(),
            text: r.text.clone(),
            from: Source::Recording,
        })
        .collect()
}

/// Teams' coverage: its first-to-last span, cut where Teams has nothing for more than
/// [`GAP_S`] while the recording has speech.
pub fn coverage(teams_abs: &[Line], rec: &[Line]) -> Vec<(i64, i64)> {
    let mut lines: Vec<&Line> = teams_abs.iter().collect();
    lines.sort_by_key(|l| l.at_ms);
    let Some(first) = lines.first() else {
        return Vec::new();
    };
    let mut spans = Vec::new();
    let (mut from, mut to) = (first.at_ms, first.end_ms);
    for l in lines.iter().skip(1) {
        let gap = l.at_ms - to;
        let speech = rec.iter().any(|r| r.at_ms < l.at_ms && r.end_ms > to);
        if gap > GAP_S * 1000 && speech {
            spans.push((from, to));
            from = l.at_ms;
        }
        to = to.max(l.end_ms);
    }
    spans.push((from, to));
    spans
}

/// Best of both: Teams' lines inside its coverage, the recording's outside it, by time. With
/// one source, that source.
pub fn combine(teams_abs: &[Line], rec: &[Line]) -> Vec<Line> {
    let spans = coverage(teams_abs, rec);
    let inside = |l: &Line| {
        let mid = (l.at_ms + l.end_ms) / 2;
        spans.iter().any(|(a, b)| mid >= *a && mid <= *b)
    };
    let mut out: Vec<Line> = teams_abs.to_vec();
    out.extend(rec.iter().filter(|l| !inside(l)).cloned());
    out.sort_by_key(|l| (l.at_ms, l.end_ms));
    out
}

/// Per remote voice: the Teams name its lines overlap most, that name's share of the voice's
/// matched lines, and how many matched (for `voices::name_voices`).
pub fn teams_votes(teams_abs: &[Line], rec: &[RecSegment]) -> BTreeMap<u8, (String, f32, usize)> {
    let mut tally: BTreeMap<u8, BTreeMap<String, usize>> = BTreeMap::new();
    for r in rec.iter().filter(|r| r.track == Track::Remote) {
        let Some(v) = r.voice else {
            continue;
        };
        let best = teams_abs
            .iter()
            .map(|t| (t.end_ms.min(r.end_ms) - t.at_ms.max(r.start_ms), t))
            .filter(|(o, _)| *o > 0)
            .max_by_key(|(o, _)| *o);
        if let Some((_, t)) = best {
            *tally
                .entry(v)
                .or_default()
                .entry(t.name.clone())
                .or_default() += 1;
        }
    }
    tally
        .into_iter()
        .filter_map(|(v, names)| {
            let total: usize = names.values().sum();
            let (name, n) = names.into_iter().max_by_key(|(_, n)| *n)?;
            Some((v, (name, n as f32 / total as f32, total)))
        })
        .collect()
}

/// Lines as transcript segments (seconds from the first line), for notes and `transcript.md`.
pub fn to_segments(lines: &[Line]) -> Vec<Segment> {
    let base = lines.first().map_or(0, |l| l.at_ms);
    lines
        .iter()
        .map(|l| Segment {
            voice: l.name.clone(),
            speaker: "remote".into(),
            name: l.name.clone(),
            address: None,
            start: (l.at_ms - base).max(0) as f64 / 1000.0,
            end: (l.end_ms - base).max(0) as f64 / 1000.0,
            text: l.text.clone(),
        })
        .collect()
}

/// Whether a part of the meeting is still being recorded or transcribed: its notes wait.
pub fn settling(m: &MeetingRecord) -> bool {
    m.recordings
        .iter()
        .any(|p| matches!(p.state, PartState::Recording | PartState::Transcribing))
}

/// Whether a part of the meeting has its transcript.
pub fn has_ready(m: &MeetingRecord) -> bool {
    m.recordings.iter().any(|p| p.state == PartState::Ready)
}

/// Whether the recording is the meeting's only transcript: a part has its transcript, and none
/// was found in or saved from Teams, or imported.
pub fn only_recorded(m: &MeetingRecord) -> bool {
    has_ready(m) && m.transcript_ids.is_empty() && m.imported.is_none()
}

/// The Teams transcript's segments in the folder (`segments.json`), when it has one.
pub fn teams_segments(dir: &Path) -> Vec<Segment> {
    std::fs::read(dir.join("segments.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Each ready part's segments (`recording/<stamp>/segments.json`), oldest part first.
pub fn parts(dir: &Path, m: &MeetingRecord) -> Vec<(String, Vec<RecSegment>)> {
    m.recordings
        .iter()
        .filter(|p| p.state == PartState::Ready)
        .filter_map(|p| {
            let bytes = std::fs::read(out_dir(dir, &p.stamp).join("segments.json")).ok()?;
            Some((p.stamp.clone(), serde_json::from_slice(&bytes).ok()?))
        })
        .collect()
}

/// When Teams started transcribing (Unix ms): `transcriptStart`, else the meeting's start.
fn teams_start_ms(m: &MeetingRecord) -> i64 {
    let at = m.transcript_start.as_deref().unwrap_or(&m.start);
    crate::workspace::graph::timestamp(at) * 1000
}

/// Teams' lines on the recording's clock (shifted by [`offset_s`] when the words allow it).
fn teams_abs(m: &MeetingRecord, teams: &[Segment], rec: &[RecSegment]) -> Vec<Line> {
    let start = teams_start_ms(m);
    teams_lines(teams, start, offset_s(teams, rec, start).unwrap_or(0.0))
}

/// The lines of `source` with what they held ("Teams + 6 min of your recording"); the source
/// actually used when the one asked for is missing.
pub fn lines_of(
    m: &MeetingRecord,
    teams: &[Segment],
    parts: &[(String, Vec<RecSegment>)],
    source: Source,
) -> (Vec<Line>, Source, Option<String>) {
    let rec: Vec<RecSegment> = parts.iter().flat_map(|(_, s)| s.iter().cloned()).collect();
    let source = match source {
        _ if rec.is_empty() => Source::Teams,
        _ if teams.is_empty() => Source::Recording,
        s => s,
    };
    match source {
        Source::Teams => (teams_abs(m, teams, &rec), source, None),
        Source::Recording => (rec_lines(&rec), source, None),
        Source::Combined => {
            let lines = combine(&teams_abs(m, teams, &rec), &rec_lines(&rec));
            let ms: i64 = lines
                .iter()
                .filter(|l| l.from == Source::Recording)
                .map(|l| l.end_ms - l.at_ms)
                .sum();
            let min = (ms as f64 / 60_000.0).round() as i64;
            let note = if min > 0 {
                format!("Teams + {min} min of your recording")
            } else {
                "Teams + your recording".to_string()
            };
            (lines, source, Some(note))
        }
    }
}

/// Names the recorded voices again (spec §8 order) with the Teams transcript's votes and the
/// names the person picked (`voiceNames`), rewriting each part's `speakers.json` and
/// `segments.json`. Best effort.
pub fn rename_voices(dir: &Path, m: &MeetingRecord, teams: &[Segment]) {
    for (stamp, mut segs) in parts(dir, m) {
        let out = out_dir(dir, &stamp);
        let speakers: Value = std::fs::read(out.join("speakers.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| json!({}));
        let listed = speakers["voices"].as_array().cloned().unwrap_or_default();
        let voices: BTreeSet<u8> = listed
            .iter()
            .filter_map(|v| v["voice"].as_u64().and_then(|n| u8::try_from(n).ok()))
            .chain(segs.iter().filter_map(|s| s.voice))
            .collect();
        let ring_votes = listed
            .iter()
            .filter_map(|v| {
                let n = u8::try_from(v["voice"].as_u64()?).ok()?;
                Some((n, serde_json::from_value(v["ringVotes"].clone()).ok()?))
            })
            .collect();
        let one_to_one = listed
            .iter()
            .find(|v| v["nameFrom"] == "oneToOne")
            .and_then(|v| v["name"].as_str().map(String::from));
        let picked = voices
            .iter()
            .filter_map(|v| Some((*v, m.voice_names.get(&format!("{stamp}:{v}"))?.clone())))
            .collect();
        let input = NamingInput {
            me: speakers["me"].as_str().unwrap_or("Me").to_string(),
            voices,
            picked,
            teams_votes: if teams.is_empty() {
                BTreeMap::new()
            } else {
                teams_votes(&teams_abs(m, teams, &segs), &segs)
            },
            ring_votes,
            one_to_one,
        };
        let names = name_voices(&input);
        for s in segs.iter_mut() {
            if let Some((name, from)) = s.voice.and_then(|v| names.get(&v)) {
                s.name = name.clone();
                s.name_from = *from;
            }
        }
        let list: Vec<Value> = names
            .iter()
            .map(|(v, (name, from))| {
                json!({"voice": v, "name": name, "nameFrom": from,
                    "ringVotes": input.ring_votes.get(v).cloned().unwrap_or_default()})
            })
            .collect();
        let pretty = |v: &Value| serde_json::to_vec_pretty(v).unwrap_or_default();
        let wrote = folder::write_file(
            &out.join("segments.json"),
            &pretty(&serde_json::to_value(&segs).unwrap_or_default()),
        )
        .and_then(|_| {
            folder::write_file(
                &out.join("speakers.json"),
                &pretty(&json!({"me": input.me, "voices": list})),
            )
        });
        if wrote.is_err() {
            log::warn!("meetings: a recorded part's names weren't rewritten");
        }
    }
}

/// `meeting_read {part: transcript}` of a recorded meeting: Teams' `segments` (none when it
/// has no Teams transcript), each ready part's `recording [{stamp, segments, speakers}]`, and
/// Best of both `combined [{at, end, name, text, from}]` (Unix ms) when there are both.
pub fn transcript_read(dir: &Path, m: &MeetingRecord) -> Value {
    let teams = teams_segments(dir);
    let parts = parts(dir, m);
    let recording: Vec<Value> = parts
        .iter()
        .map(|(stamp, segs)| {
            let speakers: Value = std::fs::read(out_dir(dir, stamp).join("speakers.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(Value::Null);
            json!({"stamp": stamp, "segments": segs, "speakers": speakers})
        })
        .collect();
    let mut out = json!({"segments": teams, "recording": recording});
    if !teams.is_empty() && !parts.is_empty() {
        let (lines, ..) = lines_of(m, &teams, &parts, Source::Combined);
        let rows: Vec<Value> = lines
            .iter()
            .map(|l| {
                json!({"at": l.at_ms, "end": l.end_ms, "name": l.name, "text": l.text,
                    "from": l.from.as_str()})
            })
            .collect();
        out["combined"] = rows.into();
        out["teamsStart"] = teams_start_ms(m).into();
    }
    out
}

/// Writes `transcript.md` from the best source there is (decision 13): Best of both with two,
/// else the one there is. Untouched for a meeting with no recorded part ready. True when its
/// text changed.
pub fn write_best(dir: &Path, m: &MeetingRecord, header: &[String]) -> bool {
    if !has_ready(m) {
        return false;
    }
    let teams = teams_segments(dir);
    let (lines, ..) = lines_of(m, &teams, &parts(dir, m), Source::Combined);
    let md = vtt::transcript_md(&m.title, header, &to_segments(&lines));
    let path = dir.join("transcript.md");
    if std::fs::read_to_string(&path).is_ok_and(|old| old == md) {
        return false;
    }
    if folder::write_file(&path, md.as_bytes()).is_err() {
        log::warn!("meetings: transcript.md wasn't rewritten");
        return false;
    }
    true
}

/// After recorded parts were deleted from `m`: `transcript.md` from what is left (Best of both,
/// Teams' alone as its save wrote it, or no file when nothing is), and `transcript.combined.md`,
/// which a notes run wrote, likewise. Best effort.
pub fn rewrite_without_parts(dir: &Path, m: &MeetingRecord, header: &[String]) {
    let teams = teams_segments(dir);
    let md = dir.join("transcript.md");
    if has_ready(m) {
        write_best(dir, m, header);
    } else if !teams.is_empty() {
        let text = vtt::transcript_md(&m.title, header, &teams);
        if folder::write_file(&md, text.as_bytes()).is_err() {
            log::warn!("meetings: transcript.md wasn't rewritten");
        }
    } else {
        remove_file(&md);
    }
    let combined = dir.join("transcript.combined.md");
    if !combined.exists() {
        return;
    }
    let parts = parts(dir, m);
    if teams.is_empty() || parts.is_empty() {
        remove_file(&combined);
        return;
    }
    let (lines, ..) = lines_of(m, &teams, &parts, Source::Combined);
    let text = vtt::transcript_md(&m.title, &[], &to_segments(&lines));
    if folder::write_file(&combined, text.as_bytes()).is_err() {
        log::warn!("meetings: transcript.combined.md wasn't rewritten");
    }
}

fn remove_file(path: &Path) {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            log::warn!("meetings: {} wasn't removed", path.display());
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::voices::NameFrom;

    const T0: i64 = 1_800_000_000_000;

    fn seg(start: f64, name: &str, text: &str) -> Segment {
        Segment {
            voice: name.into(),
            speaker: "remote".into(),
            name: name.into(),
            address: None,
            start,
            end: start + 8.0,
            text: text.into(),
        }
    }

    fn rec(start_ms: i64, voice: Option<u8>, text: &str) -> RecSegment {
        RecSegment {
            start_ms,
            end_ms: start_ms + 8_000,
            track: if voice.is_some() {
                Track::Remote
            } else {
                Track::Me
            },
            voice,
            name: voice.map_or("Me".into(), |v| format!("Speaker {v}")),
            name_from: NameFrom::Unknown,
            text: text.into(),
            lang: None,
        }
    }

    fn line(at_s: i64, from: Source, text: &str) -> Line {
        Line {
            at_ms: T0 + at_s * 1000,
            end_ms: T0 + at_s * 1000 + 8_000,
            name: "Anna".into(),
            text: text.into(),
            from,
        }
    }

    const SAID: [&str; 6] = [
        "We should migrate the billing service before December",
        "The dashboard numbers look wrong after yesterday deploy",
        "Marketing wants the launch checklist finished tomorrow",
        "Please review the security questionnaire with legal",
        "Customers asked about exporting reports into spreadsheets",
        "Infrastructure costs dropped after moving storage buckets",
    ];

    #[test]
    fn offset_found_from_shared_words() {
        let teams: Vec<Segment> = SAID
            .iter()
            .enumerate()
            .map(|(i, t)| seg(i as f64 * 20.0, "Anna", t))
            .collect();
        let recs: Vec<RecSegment> = SAID
            .iter()
            .enumerate()
            .map(|(i, t)| rec(T0 + i as i64 * 20_000 + 7_000, Some(1), t))
            .collect();
        let off = offset_s(&teams, &recs, T0).expect("an offset");
        assert!((off - 7.0).abs() < 0.5, "{off}");
    }

    #[test]
    fn no_offset_without_real_overlap() {
        // Small talk only: the same fillers everywhere, no sentence said in both.
        let chatter = |i: usize| format!("yeah okay you know the thing and that is it number {i}");
        let teams: Vec<Segment> = (0..30)
            .map(|i| seg(i as f64 * 5.0, "Anna", &chatter(i)))
            .collect();
        let recs: Vec<RecSegment> = (0..30)
            .map(|i| rec(T0 + i as i64 * 5_000 + 2_000, Some(1), &chatter(i + 100)))
            .collect();
        assert_eq!(offset_s(&teams, &recs, T0), None);
    }

    #[test]
    fn no_offset_under_20_matched_words() {
        let teams = vec![seg(0.0, "Anna", SAID[0])];
        let recs = vec![rec(T0 + 3_000, Some(1), SAID[0])];
        assert_eq!(offset_s(&teams, &recs, T0), None);
    }

    #[test]
    fn recording_fills_before_teams_started() {
        let teams = vec![line(60, Source::Teams, "t1"), line(70, Source::Teams, "t2")];
        let recs = vec![
            line(0, Source::Recording, "r0"),
            line(62, Source::Recording, "r-dup"),
        ];
        let out = combine(&teams, &recs);
        let texts: Vec<&str> = out.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["r0", "t1", "t2"]);
        assert_eq!(out[0].from, Source::Recording);
    }

    #[test]
    fn recording_fills_a_30s_teams_gap_with_speech() {
        let teams = vec![
            line(0, Source::Teams, "t1"),
            line(10, Source::Teams, "t2"),
            line(70, Source::Teams, "t3"),
        ];
        let recs = vec![line(35, Source::Recording, "gap")];
        assert_eq!(coverage(&teams, &recs).len(), 2);
        let out = combine(&teams, &recs);
        let texts: Vec<&str> = out.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["t1", "t2", "gap", "t3"]);
        // A long silence with no speech in the recording is not a gap.
        assert_eq!(coverage(&teams, &[]).len(), 1);
    }

    #[test]
    fn teams_wins_inside_coverage() {
        let teams = vec![line(0, Source::Teams, "t1"), line(20, Source::Teams, "t2")];
        let recs = vec![line(12, Source::Recording, "r")];
        let out = combine(&teams, &recs);
        assert!(out.iter().all(|l| l.from == Source::Teams));
    }

    #[test]
    fn one_source_is_used_alone() {
        let teams = vec![line(0, Source::Teams, "t1")];
        let recs = vec![line(5, Source::Recording, "r1")];
        assert_eq!(combine(&teams, &[]), teams);
        assert_eq!(combine(&[], &recs), recs);
    }

    #[test]
    fn combined_lines_are_time_ordered() {
        let teams = vec![
            line(100, Source::Teams, "t1"),
            line(110, Source::Teams, "t2"),
        ];
        let recs = vec![
            line(200, Source::Recording, "after"),
            line(0, Source::Recording, "before"),
        ];
        let out = combine(&teams, &recs);
        assert!(out.windows(2).all(|w| w[0].at_ms <= w[1].at_ms));
        assert_eq!(out.first().unwrap().text, "before");
        assert_eq!(out.last().unwrap().text, "after");
    }
}
