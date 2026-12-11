//! The microphone track's source, and the cpal input both platforms share.
//!
//! The mic follows the input device **Teams uses**: the one its processes do input with on macOS
//! (virtual devices ignored), its capture session's endpoint on Windows. With no Teams mic found
//! for [`MIC_FALLBACK_S`] it records the default input. Once Teams lets the mic go (you left the
//! call), it writes silence, so the room is never recorded.
use super::{note, now_us, Chunk, Result, Source, SourceHealth, MIC_FALLBACK_S};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapRb};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Seconds of audio the ring buffer holds if the writer falls behind.
const RING_S: usize = 10;
/// Overruns are logged at most this often.
const XRUNS_LOG_EVERY: Duration = Duration::from_secs(60);

/// What a stream's error callback reported. The callback may run on the real-time audio thread,
/// so it only counts and stores codes, with atomics: no lock, no allocation.
#[derive(Default)]
pub(super) struct StreamErrors {
    /// Overruns and underruns (an audio glitch; the stream goes on).
    xruns: AtomicU64,
    /// The first error that ended the stream: one of the codes below, 0 while it runs.
    fatal: AtomicU8,
}

/// The stream must be rebuilt (a new sample rate, say): reopened at once.
const INVALIDATED: u8 = 1;
/// The device went away.
const GONE: u8 = 2;
/// Any other error: the stream is treated as ended.
const FAILED: u8 = 3;

impl StreamErrors {
    pub(super) fn record(&self, kind: cpal::ErrorKind) {
        use cpal::ErrorKind as K;
        let code = match kind {
            K::Xrun => {
                self.xruns.fetch_add(1, Ordering::Relaxed);
                return;
            }
            // Rerouted, or no real-time priority: the stream goes on.
            K::DeviceChanged | K::RealtimeDenied => return,
            K::StreamInvalidated => INVALIDATED,
            K::DeviceNotAvailable => GONE,
            _ => FAILED,
        };
        let _ = self
            .fatal
            .compare_exchange(0, code, Ordering::SeqCst, Ordering::SeqCst);
    }

    /// What the errors mean for the source: `None` while the stream runs.
    pub(super) fn health(&self) -> Option<SourceHealth> {
        match self.fatal.load(Ordering::SeqCst) {
            0 => None,
            INVALIDATED => Some(SourceHealth::Reopen),
            GONE => Some(SourceHealth::Restart("the device went away".into())),
            _ => Some(SourceHealth::Restart(
                "the audio system reported an error".into(),
            )),
        }
    }

    fn take_xruns(&self) -> u64 {
        self.xruns.swap(0, Ordering::Relaxed)
    }
}

/// A running cpal input stream whose callback only copies into a ring buffer.
pub(super) struct Input {
    _stream: cpal::Stream,
    cons: HeapCons<f32>,
    channels: usize,
    rate: u32,
    dropped: Arc<AtomicU64>,
    errors: Arc<StreamErrors>,
    /// Overruns not logged yet, and when they last were.
    xruns: u64,
    xruns_logged: Option<Instant>,
}

impl Input {
    /// Opens `device` at its default format; `loopback`: an output device, recorded as it plays
    /// (WASAPI loopback). `what` names it in the log.
    pub(super) fn open(device: &cpal::Device, loopback: bool, what: &str) -> Result<Input> {
        let supported = if loopback {
            device.default_output_config()
        } else {
            device.default_input_config()
        }
        .map_err(|e| format!("{what} has no format: {e}"))?;
        let channels = supported.channels().max(1) as usize;
        let rate = supported.sample_rate();
        let format = supported.sample_format();
        let config = supported.config();
        let (mut prod, cons) = HeapRb::<f32>::new(rate as usize * channels * RING_S).split();
        let dropped = Arc::new(AtomicU64::new(0));
        let errors: Arc<StreamErrors> = Arc::default();
        let lost = dropped.clone();
        let push = move |n: usize, pushed: usize| {
            if pushed < n {
                lost.fetch_add((n - pushed) as u64, Ordering::Relaxed);
            }
        };
        let said = errors.clone();
        let on_error = move |e: cpal::Error| said.record(e.kind());
        let stream = match format {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    let pushed = prod.push_slice(data);
                    push(data.len(), pushed);
                },
                on_error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    let pushed = prod.push_iter(data.iter().map(|s| *s as f32 / 32_768.0));
                    push(data.len(), pushed);
                },
                on_error,
                None,
            ),
            cpal::SampleFormat::I32 => device.build_input_stream(
                config,
                move |data: &[i32], _: &cpal::InputCallbackInfo| {
                    let pushed = prod.push_iter(data.iter().map(|s| *s as f32 / 2_147_483_648.0));
                    push(data.len(), pushed);
                },
                on_error,
                None,
            ),
            other => return Err(format!("{what} gives {other:?} samples, which aren't read")),
        }
        .map_err(|e| format!("{what} didn't open: {e}"))?;
        stream
            .play()
            .map_err(|e| format!("{what} didn't start: {e}"))?;
        note(&format!(
            "{what}: {device} at {rate} Hz, {channels} channel(s), {format:?}"
        ));
        Ok(Input {
            _stream: stream,
            cons,
            channels,
            rate,
            dropped,
            errors,
            xruns: 0,
            xruns_logged: None,
        })
    }

    /// The stream ended (`Restart`) or must be rebuilt (`Reopen`); `None` while it runs.
    pub(super) fn health(&self) -> Option<SourceHealth> {
        self.errors.health()
    }

    /// What was captured since the last call, mixed to mono; silence when `silent`.
    pub(super) fn drain(&mut self, out: &mut Vec<Chunk>, silent: bool) {
        let dropped = self.dropped.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            note(&format!("an input fell behind: {dropped} samples lost"));
        }
        self.xruns += self.errors.take_xruns();
        if self.xruns > 0
            && self
                .xruns_logged
                .is_none_or(|t| t.elapsed() >= XRUNS_LOG_EVERY)
        {
            note(&format!(
                "an input glitched {} time(s) (overruns)",
                self.xruns
            ));
            self.xruns = 0;
            self.xruns_logged = Some(Instant::now());
        }
        let n = self.cons.occupied_len() / self.channels * self.channels;
        if n == 0 {
            return;
        }
        let mut buf = vec![0.0f32; n];
        let n = self.cons.pop_slice(&mut buf);
        buf.truncate(n);
        let samples: Vec<f32> = if silent {
            vec![0.0; n / self.channels]
        } else {
            buf.chunks_exact(self.channels)
                .map(|f| f.iter().sum::<f32>() / self.channels as f32)
                .collect()
        };
        let dur = samples.len() as u64 * 1_000_000 / self.rate as u64;
        out.push(Chunk {
            epoch: now_us().saturating_sub(dur),
            rate: self.rate,
            samples,
        });
    }
}

/// The cpal device with platform id `id`.
pub(super) fn device(id: &str) -> Option<cpal::Device> {
    #[cfg(target_os = "macos")]
    let host = cpal::HostId::CoreAudio;
    #[cfg(windows)]
    let host = cpal::HostId::Wasapi;
    cpal::default_host().device_by_id(&cpal::DeviceId::new(host, id))
}

/// The input device Teams records from now (its platform id), and whether Teams holds a mic.
fn teams_input() -> (Option<String>, bool) {
    #[cfg(target_os = "macos")]
    {
        (
            super::tap_macos::teams_input_device(),
            crate::recording::detect::macos::teams_mic(),
        )
    }
    #[cfg(windows)]
    {
        use windows::Win32::Media::Audio::eCapture;
        (
            crate::recording::detect::windows::teams_endpoint(eCapture),
            crate::recording::detect::windows::teams_mic(),
        )
    }
}

/// Which input to record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Want {
    Teams(String),
    Default,
}

pub struct Mic {
    input: Option<Input>,
    /// The platform id of the device open.
    opened: Option<String>,
    /// What the last health check wants open.
    want: Option<Want>,
    since: Instant,
    /// Teams let the mic go: silence is written.
    released: bool,
    /// Why the last open failed.
    failed: Option<String>,
}

impl Mic {
    pub(crate) fn new() -> Mic {
        Mic {
            input: None,
            opened: None,
            want: None,
            since: Instant::now(),
            released: false,
            failed: None,
        }
    }
}

impl Source for Mic {
    fn poll(&mut self) -> SourceHealth {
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
            return SourceHealth::Restart(format!("the microphone failed: {why}"));
        }
        let (teams, held) = teams_input();
        self.released = self.input.is_some() && !held;
        self.want = match teams {
            Some(id) => Some(Want::Teams(id)),
            // Teams let go, or its device can't be told: what's open stays.
            None if self.input.is_some() => None,
            None if self.since.elapsed() >= Duration::from_secs(MIC_FALLBACK_S) => {
                Some(Want::Default)
            }
            None => None,
        };
        let change = match &self.want {
            Some(Want::Teams(id)) => self.opened.as_deref() != Some(id.as_str()),
            Some(Want::Default) => self.input.is_none(),
            None => false,
        };
        if change {
            SourceHealth::Reopen
        } else {
            SourceHealth::Ok
        }
    }

    fn drain(&mut self, out: &mut Vec<Chunk>) {
        let silent = self.released;
        if let Some(i) = self.input.as_mut() {
            i.drain(out, silent);
        }
    }

    fn reopen(&mut self) -> Result<()> {
        self.input = None;
        self.opened = None;
        self.failed = None;
        let Some(want) = self.want.clone() else {
            return Ok(());
        };
        let found = match &want {
            Want::Teams(id) => device(id),
            Want::Default => cpal::default_host().default_input_device(),
        };
        let opened = found
            .ok_or_else(|| format!("the microphone ({want:?}) isn't there"))
            .and_then(|d| Ok((Input::open(&d, false, "the microphone")?, d.id().ok())));
        match opened {
            Ok((input, id)) => {
                self.input = Some(input);
                self.opened = id.map(|id| id.id().to_string());
                Ok(())
            }
            Err(e) => {
                self.failed = Some(e.clone());
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Overruns (which loopback reports at every discontinuity) are counted, never a restart; a
    /// stream-ending error restarts once; a new format reopens at once.
    #[test]
    fn overruns_dont_restart_a_stream_but_its_end_does() {
        let e = StreamErrors::default();
        for _ in 0..500 {
            e.record(cpal::ErrorKind::Xrun);
        }
        e.record(cpal::ErrorKind::DeviceChanged);
        e.record(cpal::ErrorKind::RealtimeDenied);
        assert_eq!(e.health(), None);
        assert_eq!(e.take_xruns(), 500);
        e.record(cpal::ErrorKind::DeviceNotAvailable);
        e.record(cpal::ErrorKind::Xrun);
        e.record(cpal::ErrorKind::StreamInvalidated);
        // The first stream-ending error holds.
        assert!(matches!(e.health(), Some(SourceHealth::Restart(_))));
        let e = StreamErrors::default();
        e.record(cpal::ErrorKind::StreamInvalidated);
        assert_eq!(e.health(), Some(SourceHealth::Reopen));
        let e = StreamErrors::default();
        e.record(cpal::ErrorKind::BackendError);
        assert!(matches!(e.health(), Some(SourceHealth::Restart(_))));
    }
}
