//! The microphone track's source, and the cpal input both platforms share.
//!
//! The mic follows the input device **Teams uses**: the one its processes do input with on macOS
//! (virtual devices ignored), its capture session's endpoint on Windows. With no Teams mic found
//! for [`MIC_FALLBACK_S`] it records the default input. While Teams doesn't hold the mic (you left
//! the call), it writes silence, so the room is never recorded.
//!
//! For Record now's any call ([`Mic::any`]) there is no Teams to follow: it follows the default
//! input, and writes silence while no app other than Connect holds a microphone. Record now
//! pressed with no such app records a meeting in the room: the default input, never silent.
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
    ///
    /// On macOS opening it writes nothing on the device, which Teams uses ([`kept::plan`]), or
    /// it doesn't open.
    pub(super) fn open(device: &cpal::Device, loopback: bool, what: &str) -> Result<Input> {
        let supported = if loopback {
            device.default_output_config()
        } else {
            device.default_input_config()
        }
        .map_err(|e| format!("{what} has no format: {e}"))?;
        #[allow(unused_mut)]
        let (mut rate, mut channels, mut format) = (
            supported.sample_rate(),
            supported.channels(),
            supported.sample_format(),
        );
        #[cfg(target_os = "macos")]
        if !loopback {
            let id = device.id().map_err(|e| format!("{what} has no id: {e}"))?;
            let formats = super::tap_macos::device_formats(id.id());
            (rate, channels, format) =
                kept::plan(&formats, (rate, channels, format)).ok_or_else(|| {
                    format!("{what} isn't opened: it would change the format Teams uses")
                })?;
        }
        let config = cpal::StreamConfig {
            sample_rate: rate,
            channels,
            ..supported.config()
        };
        let channels = channels.max(1) as usize;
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
            cpal::SampleFormat::I24 => device.build_input_stream(
                config,
                move |data: &[cpal::I24], _: &cpal::InputCallbackInfo| {
                    let pushed = prod.push_iter(data.iter().map(|s| i24_to_f32(s.inner())));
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

/// macOS: the format the mic is opened with so that opening it writes no device property (R39).
#[cfg(target_os = "macos")]
pub(super) mod kept {
    use cpal::SampleFormat;

    /// A physical format as cpal's open compares them (coreaudio-rs `asbds_are_equal`), with the
    /// sample rates a listed one covers.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Physical {
        pub linear_pcm: bool,
        pub flags: u32,
        pub rate: f64,
        pub min: f64,
        pub max: f64,
        pub bits: u32,
        pub channels: u32,
        pub bytes_per_packet: u32,
        pub frames_per_packet: u32,
        pub bytes_per_frame: u32,
    }

    /// What cpal's open reads of a device before it writes, each `None` when the read fails: the
    /// nominal rate, and the current and listed physical formats asked of the device object.
    #[derive(Debug, Default)]
    pub struct Formats {
        pub nominal: Option<f64>,
        pub current: Option<Physical>,
        pub listed: Option<Vec<Physical>>,
    }

    const FLOAT: u32 = 1;
    const SIGNED: u32 = 1 << 2;

    /// Bits of the physical format cpal looks for, for the samples it is asked for; `None`: it
    /// looks for none (and goes straight to the nominal rate).
    fn bits(f: SampleFormat) -> Option<u32> {
        match f {
            SampleFormat::I8 => Some(8),
            SampleFormat::I16 => Some(16),
            SampleFormat::I24 => Some(24),
            SampleFormat::I32 | SampleFormat::F32 => Some(32),
            _ => None,
        }
    }

    /// The listed format cpal 0.18 would set for (rate, channels, samples): the first that
    /// matches, as coreaudio-rs 0.14 `find_matching_physical_format` picks it.
    fn first_match(
        listed: &[Physical],
        rate: u32,
        channels: u16,
        f: SampleFormat,
    ) -> Option<Physical> {
        let bits = bits(f)?;
        let float = f == SampleFormat::F32;
        listed.iter().copied().find(|p| {
            let (is_float, is_int) = (p.flags & FLOAT != 0, p.flags & SIGNED != 0);
            p.linear_pcm
                && !(is_float && is_int)
                && if float { is_float } else { is_int }
                && p.bits == bits
                && u32::from(channels) <= p.channels
                && (p.rate as usize == rate as usize
                    || (p.min as usize..=p.max as usize).contains(&(rate as usize)))
        })
    }

    fn same(a: &Physical, b: &Physical) -> bool {
        a.rate as u32 == b.rate as u32
            && a.linear_pcm == b.linear_pcm
            && a.flags == b.flags
            && a.bytes_per_packet == b.bytes_per_packet
            && a.frames_per_packet == b.frames_per_packet
            && a.bytes_per_frame == b.bytes_per_frame
            && a.channels == b.channels
            && a.bits == b.bits
    }

    /// Whether cpal's open with (rate, channels, samples) writes nothing on the device: it sets
    /// the physical format to the first listed match when that differs from the current one (or
    /// writes it when the current can't be read), and with no list or no match it sets the
    /// nominal rate when that differs by 1 Hz or more.
    fn writes_nothing(f: &Formats, (rate, channels, samples): (u32, u16, SampleFormat)) -> bool {
        let matched = f
            .listed
            .as_deref()
            .and_then(|l| first_match(l, rate, channels, samples));
        match (matched, f.current) {
            (Some(m), Some(c)) => same(&m, &c),
            // The current format can't be read: the write step fails before writing, and the
            // rate step follows; as with no match.
            _ => rate_kept(f, rate),
        }
    }

    /// The rate step writes nothing: the device's rate can't be read (the open fails there), or
    /// it is the rate asked for.
    fn rate_kept(f: &Formats, rate: u32) -> bool {
        f.nominal.is_none_or(|n| (n - f64::from(rate)).abs() < 1.0)
    }

    /// The format to open the mic with (rate, channels, samples): the default one at the device's
    /// nominal rate, else the device's current physical format, whichever cpal's open would write
    /// nothing for; `None` when neither (the mic isn't opened). `default` is cpal's default input
    /// format.
    pub fn plan(
        f: &Formats,
        default: (u32, u16, SampleFormat),
    ) -> Option<(u32, u16, SampleFormat)> {
        let nominal = f.nominal.map_or(default.0, |n| n.round() as u32);
        let current = f.current.and_then(|c| {
            let samples = match (c.flags & FLOAT != 0, c.bits) {
                (true, 32) => SampleFormat::F32,
                (false, 16) => SampleFormat::I16,
                (false, 24) => SampleFormat::I24,
                (false, 32) => SampleFormat::I32,
                _ => return None,
            };
            Some((c.rate.round() as u32, c.channels as u16, samples))
        });
        [Some((nominal, default.1, default.2)), current]
            .into_iter()
            .flatten()
            .find(|&want| writes_nothing(f, want))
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

/// A cpal `I24` sample as f32 in -1..1. cpal 0.18 hands `I24` over differently per platform: CoreAudio
/// is asked for 32-bit packed ints and doesn't shift them, so `inner()` is full-scale i32 (2^31);
/// WASAPI shifts each sample right by 8, so `inner()` is 24-bit (2^23).
fn i24_to_f32(raw: i32) -> f32 {
    #[cfg(target_os = "macos")]
    const SCALE: f32 = 2_147_483_648.0;
    #[cfg(not(target_os = "macos"))]
    const SCALE: f32 = 8_388_608.0;
    raw as f32 / SCALE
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

/// The default input's platform id.
fn default_input() -> Option<String> {
    let d = cpal::default_host().default_input_device()?;
    Some(d.id().ok()?.id().to_string())
}

/// Which input to record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Want {
    /// This one, by platform id.
    Device(String),
    Default,
}

/// One health check of the mic, from what it sees: `follow`, the input to record now (Teams'
/// device; in an any call the default input); whether a call app `held` a microphone; whether an
/// input is `open`, and which (`opened`); and whether, with nothing to follow, the default input
/// may be opened (`fallback`). Answers whether to write silence, what to want open, and whether
/// to reopen for it.
fn step(
    follow: Option<String>,
    held: bool,
    open: bool,
    opened: Option<&str>,
    fallback: bool,
) -> (bool, Option<Want>, bool) {
    let want = match follow {
        Some(id) => Some(Want::Device(id)),
        // Teams let go, or its device can't be told: what's open stays.
        None if open => None,
        None if fallback => Some(Want::Default),
        None => None,
    };
    let reopen = match &want {
        Some(Want::Device(id)) => opened != Some(id.as_str()),
        Some(Want::Default) => !open,
        None => false,
    };
    (!held, want, reopen)
}

pub struct Mic {
    input: Option<Input>,
    /// The platform id of the device open.
    opened: Option<String>,
    /// What the last health check wants open.
    want: Option<Want>,
    since: Instant,
    /// No call app holds the mic: silence is written.
    released: bool,
    /// Why the last open failed.
    failed: Option<String>,
    /// Record now's any call: the default input followed, silent while no other app holds a
    /// microphone.
    any: bool,
    /// Record now's meeting in the room: never silent.
    room: bool,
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
            any: false,
            room: false,
        }
    }

    /// The mic of Record now's any call; `room`: a meeting in the room.
    pub(crate) fn any(room: bool) -> Mic {
        Mic {
            any: true,
            room,
            ..Mic::new()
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
        let (follow, held) = if self.any {
            (
                default_input(),
                self.room || !crate::recording::detect::mic_apps().is_empty(),
            )
        } else {
            teams_input()
        };
        let fallback = self.any || self.since.elapsed() >= Duration::from_secs(MIC_FALLBACK_S);
        let (released, want, reopen) = step(
            follow,
            held,
            self.input.is_some(),
            self.opened.as_deref(),
            fallback,
        );
        self.released = released;
        self.want = want;
        if reopen {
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
            Want::Device(id) => device(id),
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

    /// `I24` samples reach full scale on each platform's own range (R40).
    #[test]
    fn i24_samples_are_scaled_to_the_platform_range() {
        #[cfg(target_os = "macos")]
        {
            assert!((i24_to_f32(i32::MAX) - 1.0).abs() < 1e-3);
            assert!((i24_to_f32(1 << 30) - 0.5).abs() < 1e-3);
        }
        #[cfg(not(target_os = "macos"))]
        assert!((i24_to_f32(8_388_607) - 1.0).abs() < 1e-3);
    }

    /// The mic's format is one cpal's open writes nothing on the device for (R39), else none.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_mic_opens_only_in_a_format_that_changes_nothing_on_its_device() {
        use cpal::SampleFormat::{F32, I24};
        use kept::{plan, Formats, Physical};
        let fmt = |float: bool, bits: u32, channels: u32, rate: f64, (min, max): (f64, f64)| {
            let bytes = bits / 8 * channels;
            Physical {
                linear_pcm: true,
                flags: if float { 1 | 8 } else { 4 | 8 },
                rate,
                min,
                max,
                bits,
                channels,
                bytes_per_packet: bytes,
                frames_per_packet: 1,
                bytes_per_frame: bytes,
            }
        };
        let f32_1 = fmt(true, 32, 1, 48_000.0, (48_000.0, 48_000.0));
        let f32_4 = fmt(true, 32, 4, 48_000.0, (44_100.0, 96_000.0));
        let i24_2 = fmt(false, 24, 2, 48_000.0, (48_000.0, 48_000.0));
        let default = (44_100, 1, F32);
        // No formats are listed (the built-in mic): the default samples at the nominal rate.
        let f = Formats {
            nominal: Some(48_000.0),
            ..Formats::default()
        };
        assert_eq!(plan(&f, default), Some((48_000, 1, F32)));
        // The first float match is the current format: nothing is written.
        let f = Formats {
            nominal: Some(48_000.0),
            current: Some(f32_1),
            listed: Some(vec![f32_1, f32_4]),
        };
        assert_eq!(plan(&f, default), Some((48_000, 1, F32)));
        // A 24-bit device that lists a float format too: asking for float would switch it, so
        // the mic is read in its current format.
        let f = Formats {
            nominal: Some(48_000.0),
            current: Some(i24_2),
            listed: Some(vec![f32_4, i24_2]),
        };
        assert_eq!(plan(&f, default), Some((48_000, 2, I24)));
        // Its current format isn't the first match even for itself: not opened.
        let wider = fmt(false, 24, 4, 48_000.0, (48_000.0, 48_000.0));
        let f = Formats {
            nominal: Some(48_000.0),
            current: Some(i24_2),
            listed: Some(vec![f32_4, wider, i24_2]),
        };
        assert_eq!(plan(&f, default), None);
    }

    /// Opening and closing the mic leaves its device's physical format and nominal rate as they
    /// were (R39). Run by hand on a Mac, once per device (the default input: the built-in mic, a
    /// USB headset, AirPods):
    /// `cargo test --lib mic_open_keeps_the_device_format -- --ignored --nocapture`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "opens this Mac's default microphone"]
    fn mic_open_keeps_the_device_format() {
        use super::super::tap_macos::{nominal_rate, physical_formats};
        let d = cpal::default_host()
            .default_input_device()
            .expect("an input device");
        let uid = d.id().unwrap().id().to_string();
        let read = || (physical_formats(&uid), nominal_rate(&uid));
        let before = read();
        println!("{uid} before: {before:?}");
        assert!(before.0.iter().any(Option::is_some), "its format is read");
        let mut input = Input::open(&d, false, "the microphone").unwrap();
        std::thread::sleep(Duration::from_millis(800));
        let during = read();
        let mut out = Vec::new();
        input.drain(&mut out, false);
        let samples: usize = out.iter().map(|c| c.samples.len()).sum();
        println!(
            "{uid} while open: {during:?} ({samples} samples at {} Hz)",
            input.rate
        );
        drop(input);
        std::thread::sleep(Duration::from_millis(300));
        let after = read();
        println!("{uid} after: {after:?}");
        assert_eq!(during, before, "unchanged while open");
        assert_eq!(after, before, "unchanged after");
        assert!(samples > 0, "it captured");
    }

    /// The mic writes silence whenever no call app holds a microphone, from the first sample after
    /// an open; an any call follows the default input to a new device; Teams mode keeps what's
    /// open once Teams' device can't be told.
    #[test]
    fn the_mic_is_silent_until_a_call_app_holds_it_and_follows_its_device() {
        let dev = |id: &str| Some(Want::Device(id.into()));
        // An any call before anyone joins: opens the default input, silent at once (not only from
        // the check after it opens).
        assert_eq!(
            step(Some("built-in".into()), false, false, None, true),
            (true, dev("built-in"), true)
        );
        // A call app takes the mic: recorded; nothing to reopen.
        assert_eq!(
            step(Some("built-in".into()), true, true, Some("built-in"), true),
            (false, dev("built-in"), false)
        );
        // A headset becomes the default input mid-call: the mic moves to it.
        assert_eq!(
            step(Some("headset".into()), true, true, Some("built-in"), true),
            (false, dev("headset"), true)
        );
        // The call app lets go: silence again, what's open stays.
        assert_eq!(
            step(Some("headset".into()), false, true, Some("headset"), true),
            (true, dev("headset"), false)
        );
        // Teams mode: Teams' device, held.
        assert_eq!(
            step(Some("usb".into()), true, true, Some("usb"), false),
            (false, dev("usb"), false)
        );
        // Teams mode before the fallback: nothing known, nothing opened yet.
        assert_eq!(step(None, true, false, None, false), (false, None, false));
        // ...after it: the default input; silent while Teams doesn't hold a mic.
        assert_eq!(
            step(None, false, false, None, true),
            (true, Some(Want::Default), true)
        );
        // Teams let go and its device can't be told: what's open stays, silent.
        assert_eq!(
            step(None, false, true, Some("usb"), true),
            (true, None, false)
        );
    }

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
