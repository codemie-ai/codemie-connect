//! Settings › Meetings › Recording (spec §10): `settings.meetings.recording`. Every field has a
//! default, so settings saved before recording existed load unchanged.
use serde::{Deserialize, Serialize};

/// When a Teams call is recorded without the person pressing Record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum When {
    /// The popup offers it.
    #[default]
    Ask,
    /// Recorded when it starts.
    Always,
    /// Only when the person presses Record.
    Manual,
}

/// When the live transcript runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Live {
    /// During the call when this computer keeps up, else after it.
    #[default]
    Adaptive,
    During,
    After,
}

/// Which transcript a meeting uses when it has a Teams transcript and a recording.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Both {
    /// Best of both.
    #[default]
    Combined,
    TeamsFirst,
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RecordingSettings {
    /// Calendar Teams meetings: Ask, Always or Manual.
    pub calendar: When,
    /// Other Teams calls (ad-hoc): Ask or Manual.
    pub other_calls: When,
    /// Remind me to tell people the call is recorded.
    pub remind_tell: bool,
    /// Don't record my microphone while Teams has me muted.
    pub follow_mute: bool,
    /// Name speakers from the Teams window.
    pub read_names: bool,
    pub live: Live,
    // No language setting yet: Parakeet v3 detects the language itself, and no engine takes a
    // fixed one (a `languages` stored by an earlier build is ignored on read).
    /// Echo cancellation for speakers.
    pub aec: bool,
    pub both: Both,
    /// How long to wait for a Teams transcript, in minutes (0: don't wait).
    pub wait_teams_min: i64,
    /// Keep the audio files after transcription.
    pub keep_audio: bool,
    /// Whether this computer keeps up with the live transcript, as [`super::live::probe_and_store`]
    /// found; `None` until it was tried.
    #[serde(default)]
    pub live_capable: Option<bool>,
    /// Whether the probe found decoding fast enough for live to decode the mic too (real-time
    /// factor at most [`super::live::MIC_RTF`], or a GPU); `None` until it was tried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_mic: Option<bool>,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            calendar: When::Ask,
            other_calls: When::Ask,
            remind_tell: true,
            follow_mute: true,
            read_names: true,
            live: Live::Adaptive,
            aec: true,
            both: Both::Combined,
            wait_teams_min: 15,
            keep_audio: false,
            live_capable: None,
            live_mic: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A language stored by an earlier build is ignored, not an error.
    #[test]
    fn a_stored_language_is_ignored() {
        let s: RecordingSettings =
            serde_json::from_value(json!({"languages": ["uk"], "aec": false})).unwrap();
        assert!(!s.aec);
        assert!(serde_json::to_value(&s).unwrap().get("languages").is_none());
    }

    #[test]
    fn missing_fields_take_their_defaults() {
        let s: RecordingSettings = serde_json::from_value(json!({"calendar": "always"})).unwrap();
        assert_eq!(s.calendar, When::Always);
        assert_eq!(s.other_calls, When::Ask);
        assert_eq!(s.wait_teams_min, 15);
        assert_eq!(
            serde_json::to_value(RecordingSettings::default()).unwrap(),
            json!({"calendar": "ask", "otherCalls": "ask", "remindTell": true, "followMute": true,
                "readNames": true, "live": "adaptive", "aec": true,
                "both": "combined", "waitTeamsMin": 15, "keepAudio": false,
                "liveCapable": null})
        );
    }
}
