//! The tray (menu bar) while meeting recording is on (spec §10): a status line, Record this call /
//! Stop recording (with no Teams call on, Record now and Record next Teams call), the next Teams
//! meetings with Join & record, Open and Quit (which saves a recording). The icon gets a red dot
//! while recording and a green one while armed. With the
//! feature off the menu is Connect's usual two items and the icon plain, except while a part
//! still records: its status, Stop and the red dot stay until it closes. Pure: `workspace`'s
//! `setup_tray` draws what these return.
use super::RecorderState;

/// The tray icon's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIcon {
    Plain,
    /// A green dot: the next call is recorded as it starts.
    Armed,
    /// A red dot.
    Recording,
}

/// A Teams meeting coming up: `(event id, "10:00", title)`.
pub type Upcoming = (String, String, String);

/// What the tray shows: whether the feature is on, the recorder, whether a Teams call is on, the
/// title of what it records or transcribes, when the recording started ("10:02"), and the next
/// Teams meetings (two at most).
#[derive(Debug, Clone, PartialEq)]
pub struct TrayState {
    pub on: bool,
    pub recorder: RecorderState,
    /// A Teams call is on. Idle carries its own call; a pass transcribing doesn't, and a call can
    /// start while one runs.
    pub in_call: bool,
    pub title: String,
    pub since: String,
    pub upcoming: Vec<Upcoming>,
}

/// A menu row: `(id, label, enabled)`; `-` is a separator. Status lines and headings are disabled.
pub type Item = (String, String, bool);

fn item(id: &str, label: &str, enabled: bool) -> Item {
    (id.into(), label.into(), enabled)
}

/// Whether the recording rows show: the feature is on, or a part still records.
fn shown(state: &TrayState) -> bool {
    state.on || matches!(state.recorder, RecorderState::Recording { .. })
}

/// With no Teams call on: Record now (any call, at once), then Record next Teams call.
fn record_items(items: &mut Vec<Item>) {
    items.push(item("rec:record_any", "Record now", true));
    items.push(item("rec:record", "Record next Teams call", true));
}

/// The menu for `state`.
pub fn tray_menu(state: &TrayState) -> Vec<Item> {
    if !shown(state) {
        return vec![
            item("show", "Open CodeMie Connect", true),
            item("quit", "Quit CodeMie Connect", true),
        ];
    }
    let mut items = Vec::new();
    let recording = matches!(state.recorder, RecorderState::Recording { .. });
    match &state.recorder {
        RecorderState::Recording { .. } => {
            items.push(item(
                "status",
                &format!("● Recording · {} · since {}", state.title, state.since),
                false,
            ));
            items.push(item("rec:stop", "Stop recording", true));
        }
        RecorderState::Armed(_) => {
            items.push(item(
                "status",
                "● Armed — records when the call starts",
                false,
            ));
            items.push(item("rec:cancel", "Cancel", true));
        }
        RecorderState::Idle { call: Some(call) } => {
            let title = call.title.as_deref().unwrap_or("");
            let status = if title.is_empty() {
                "Teams call".to_string()
            } else {
                format!("Teams call · {title}")
            };
            items.push(item("status", &status, false));
            items.push(item("rec:record", "Record this call", true));
        }
        RecorderState::Transcribing { progress, .. } => {
            items.push(item(
                "status",
                &format!(
                    "Transcribing {}… {}%",
                    state.title,
                    (progress * 100.0).floor() as i64
                ),
                false,
            ));
            if state.in_call {
                items.push(item("rec:record", "Record this call", true));
            } else {
                record_items(&mut items);
            }
        }
        RecorderState::Idle { call: None } => record_items(&mut items),
    }
    if !state.upcoming.is_empty() {
        items.push(item("-", "", false));
        items.push(item("head", "Coming up", false));
        for (id, at, title) in state.upcoming.iter().take(2) {
            items.push(item(
                &format!("rec:join:{id}"),
                &format!("{at} {title} — Join & record"),
                true,
            ));
        }
    }
    items.push(item("-", "", false));
    items.push(item("show", "Open CodeMie Connect", true));
    items.push(item(
        "quit",
        if recording {
            "Quit (saves the recording)"
        } else {
            "Quit CodeMie Connect"
        },
        true,
    ));
    items
}

/// The icon for `state`: a dot only while the feature is on, or a part still records.
pub fn tray_icon(state: &TrayState) -> TrayIcon {
    if !shown(state) {
        return TrayIcon::Plain;
    }
    match state.recorder {
        RecorderState::Recording { .. } => TrayIcon::Recording,
        RecorderState::Armed(_) => TrayIcon::Armed,
        _ => TrayIcon::Plain,
    }
}

/// What the tooltip says of the recorder: "CodeMie Connect: ● Recording · Weekly sync · since
/// 10:02". `None` when there is nothing to say, and the tooltip stays as it is.
pub fn tray_tooltip(state: &TrayState) -> Option<String> {
    if !shown(state) {
        return None;
    }
    Some(match &state.recorder {
        RecorderState::Recording { .. } => format!(
            "CodeMie Connect: ● Recording · {} · since {}",
            state.title, state.since
        ),
        RecorderState::Armed(_) => "CodeMie Connect: Armed · records when the call starts".into(),
        RecorderState::Idle { call: Some(_) } => {
            "CodeMie Connect: Teams call · not recording".into()
        }
        RecorderState::Transcribing { progress, .. } => format!(
            "CodeMie Connect: Transcribing {}… {}%",
            state.title,
            (progress * 100.0).floor() as i64
        ),
        RecorderState::Idle { call: None } => return None,
    })
}

/// The icon's pixels with a dot of `rgb` in its lower right corner (RGBA, `w` × `h`). The glyph
/// turns mid-grey: a dotted icon isn't a template, so AppKit doesn't tint it for the bar.
pub fn dotted(rgba: &[u8], w: u32, h: u32, rgb: [u8; 3], grey_glyph: bool) -> Vec<u8> {
    let mut out = rgba.to_vec();
    if grey_glyph {
        for px in out.as_chunks_mut::<4>().0 {
            px[0] = 0x8e;
            px[1] = 0x8e;
            px[2] = 0x93;
        }
    }
    let r = (w.min(h) as f32) * 0.22;
    let (cx, cy) = (w as f32 - r - 0.5, h as f32 - r - 0.5);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            if d <= r {
                let i = ((y * w + x) * 4) as usize;
                out[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 0xff]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::{Arm, ArmBy, LiveState};

    fn state(on: bool, recorder: RecorderState) -> TrayState {
        TrayState {
            on,
            in_call: matches!(recorder, RecorderState::Idle { call: Some(_) }),
            recorder,
            title: "Weekly sync".into(),
            since: "10:02".into(),
            upcoming: vec![("ev-1".into(), "11:00".into(), "Design review".into())],
        }
    }

    fn recording() -> RecorderState {
        RecorderState::Recording {
            stamp: "2026-12-11_100200".into(),
            meeting_id: "ev-0".into(),
            since: 1_765_447_320,
            live: LiveState::Live,
            by: crate::recording::ArmBy::Record,
        }
    }

    #[test]
    fn recording_menu_has_status_stop_and_quit_saves() {
        let s = state(true, recording());
        let menu = tray_menu(&s);
        assert_eq!(
            menu[0],
            item("status", "● Recording · Weekly sync · since 10:02", false)
        );
        assert_eq!(menu[1], item("rec:stop", "Stop recording", true));
        assert!(menu.contains(&item(
            "rec:join:ev-1",
            "11:00 Design review — Join & record",
            true
        )));
        assert!(menu.contains(&item("show", "Open CodeMie Connect", true)));
        assert_eq!(
            menu.last().unwrap(),
            &item("quit", "Quit (saves the recording)", true)
        );
        assert_eq!(tray_icon(&s), TrayIcon::Recording);
        assert_eq!(
            tray_tooltip(&s).as_deref(),
            Some("CodeMie Connect: ● Recording · Weekly sync · since 10:02")
        );
        // Not recording: Quit says so plainly.
        let idle = tray_menu(&state(true, RecorderState::default()));
        assert_eq!(idle[0], item("rec:record_any", "Record now", true));
        assert_eq!(
            idle.last().unwrap(),
            &item("quit", "Quit CodeMie Connect", true)
        );
    }

    /// Spec addendum (2026-12-13): with no Teams call on, Record now sits above Record next Teams
    /// call; with one on, the item stays Record this call.
    #[test]
    fn idle_menu_offers_record_now_above_record_next_teams_call() {
        let both = [
            item("rec:record_any", "Record now", true),
            item("rec:record", "Record next Teams call", true),
        ];
        let idle = tray_menu(&state(true, RecorderState::default()));
        assert_eq!(idle[..2], both);
        // While an earlier part transcribes, after its status line.
        let transcribing = tray_menu(&state(
            true,
            RecorderState::Transcribing {
                stamp: "2026-12-11_100200".into(),
                meeting_id: "ev-0".into(),
                progress: 0.5,
                call: None,
            },
        ));
        assert_eq!(transcribing[1..3], both);
        let call = crate::recording::CallInfo {
            stamp: "2026-12-11_100200".into(),
            started: 1_765_447_320,
            title: Some("Weekly sync".into()),
            people: Vec::new(),
            meeting_id: Some("ev-0".into()),
        };
        let in_call = tray_menu(&state(true, RecorderState::Idle { call: Some(call) }));
        assert_eq!(in_call[1], item("rec:record", "Record this call", true));
        assert!(!in_call.iter().any(|i| i.0 == "rec:record_any"));
    }

    /// A pass of an earlier part runs on into the next Teams call (back-to-back meetings): the
    /// item is Record this call, with no Record now.
    #[test]
    fn transcribing_during_a_teams_call_offers_record_this_call() {
        let s = TrayState {
            in_call: true,
            ..state(
                true,
                RecorderState::Transcribing {
                    stamp: "2026-12-11_100200".into(),
                    meeting_id: "ev-0".into(),
                    progress: 0.5,
                    call: None,
                },
            )
        };
        let menu = tray_menu(&s);
        assert_eq!(
            menu[..2],
            [
                item("status", "Transcribing Weekly sync… 50%", false),
                item("rec:record", "Record this call", true),
            ]
        );
        assert!(!menu.iter().any(|i| i.0 == "rec:record_any"));
        assert!(!menu.iter().any(|i| i.1 == "Record next Teams call"));
    }

    #[test]
    fn armed_icon_is_green_dot() {
        let armed = RecorderState::Armed(Arm {
            meeting_id: None,
            start: None,
            end: None,
            at: 1_765_447_000,
            by: ArmBy::Record,
        });
        let s = state(true, armed.clone());
        assert_eq!(tray_icon(&s), TrayIcon::Armed);
        let menu = tray_menu(&s);
        assert_eq!(
            menu[0],
            item("status", "● Armed — records when the call starts", false)
        );
        assert_eq!(menu[1], item("rec:cancel", "Cancel", true));
        // The dot is green, in the corner; the rest of the icon keeps its alpha.
        let icon = vec![0u8; 16 * 16 * 4];
        let px = dotted(&icon, 16, 16, [0x34, 0xc7, 0x59], true);
        let corner = ((13 * 16 + 13) * 4) as usize;
        assert_eq!(&px[corner..corner + 4], &[0x34, 0xc7, 0x59, 0xff]);
        assert_eq!(px[3], 0, "the top left stays transparent");
        // Feature off: no dot even while armed.
        assert_eq!(tray_icon(&state(false, armed)), TrayIcon::Plain);
    }

    #[test]
    fn feature_off_menu_is_unchanged() {
        let armed = RecorderState::Armed(Arm {
            meeting_id: None,
            start: None,
            end: None,
            at: 1_765_447_000,
            by: ArmBy::Record,
        });
        for recorder in [RecorderState::default(), armed] {
            let s = TrayState {
                upcoming: Vec::new(),
                ..state(false, recorder)
            };
            assert_eq!(
                tray_menu(&s),
                vec![
                    item("show", "Open CodeMie Connect", true),
                    item("quit", "Quit CodeMie Connect", true),
                ]
            );
            assert_eq!(tray_icon(&s), TrayIcon::Plain);
            assert_eq!(tray_tooltip(&s), None);
        }
    }

    /// B-I1: a part still recording as the feature turns off keeps its status, Stop and dot.
    #[test]
    fn feature_off_keeps_stop_while_a_part_records() {
        let s = TrayState {
            upcoming: Vec::new(),
            ..state(false, recording())
        };
        assert_eq!(
            tray_menu(&s),
            vec![
                item("status", "● Recording · Weekly sync · since 10:02", false),
                item("rec:stop", "Stop recording", true),
                item("-", "", false),
                item("show", "Open CodeMie Connect", true),
                item("quit", "Quit (saves the recording)", true),
            ]
        );
        assert_eq!(tray_icon(&s), TrayIcon::Recording);
        assert_eq!(
            tray_tooltip(&s).as_deref(),
            Some("CodeMie Connect: ● Recording · Weekly sync · since 10:02")
        );
    }
}
