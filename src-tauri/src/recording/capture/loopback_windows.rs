//! Windows: Teams' audio from a loopback of the output device Teams plays to (its render
//! session's endpoint, else the default output), followed when Teams moves to another device.
//! Loopback records the device as it plays and changes nothing about it.
use super::mic::{device, Input};
use super::{Chunk, Result, Source, SourceHealth};
use crate::recording::detect::windows::{com, teams_endpoint};
use cpal::traits::{DeviceTrait, HostTrait};
use windows::Win32::Media::Audio::eRender;

pub struct TeamsLoopback {
    input: Option<Input>,
    /// The endpoint id open, and the one the last health check wants.
    opened: Option<String>,
    want: Option<String>,
    /// Why the last open failed.
    failed: Option<String>,
}

impl TeamsLoopback {
    pub(crate) fn new() -> TeamsLoopback {
        TeamsLoopback {
            input: None,
            opened: None,
            want: None,
            failed: None,
        }
    }
}

/// The default output's endpoint id.
fn default_output() -> Option<String> {
    let d = cpal::default_host().default_output_device()?;
    Some(d.id().ok()?.id().to_string())
}

impl Source for TeamsLoopback {
    fn poll(&mut self) -> SourceHealth {
        com();
        match self.input.as_ref().and_then(Input::health) {
            // A new format: opened again below, at once.
            Some(SourceHealth::Reopen) => {
                self.input = None;
                self.opened = None;
            }
            Some(SourceHealth::Restart(why)) => {
                self.input = None;
                self.failed = Some(why);
            }
            _ => {}
        }
        if let Some(why) = &self.failed {
            return SourceHealth::Restart(format!("Teams' output device failed: {why}"));
        }
        self.want = teams_endpoint(eRender).or_else(default_output);
        if self.want.is_some() && self.want != self.opened {
            SourceHealth::Reopen
        } else {
            SourceHealth::Ok
        }
    }

    fn drain(&mut self, out: &mut Vec<Chunk>) {
        if let Some(i) = self.input.as_mut() {
            i.drain(out, false);
        }
    }

    fn reopen(&mut self) -> Result<()> {
        com();
        self.input = None;
        self.opened = None;
        self.failed = None;
        let Some(id) = self.want.clone() else {
            return Ok(());
        };
        let opened = device(&id)
            .ok_or_else(|| "Teams' output device isn't there".to_string())
            .and_then(|d| Input::open(&d, true, "Teams' output (loopback)"));
        match opened {
            Ok(i) => {
                self.input = Some(i);
                self.opened = Some(id);
                Ok(())
            }
            Err(e) => {
                self.failed = Some(e.clone());
                Err(e)
            }
        }
    }
}
