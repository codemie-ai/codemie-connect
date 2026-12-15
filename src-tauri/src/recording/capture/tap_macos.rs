//! macOS 14.2+: Teams' audio from a Core Audio process tap on Teams' processes only, mixed down to
//! mono. The tap is private and unmuted, so you still hear the call, and it is the only member of
//! a private aggregate device that it clocks, so changing output devices doesn't break it. It
//! reopens when Teams' set of audio processes changes. The IO callback only copies into a ring
//! buffer. Also the Core Audio property reads [`super::mic`] and the permission probe use.
//!
//! For Record now's any call, [`SystemTap`]: a global tap on every process but Connect's own.
use super::{note, now_us, Chunk, Result, Source, SourceHealth};
use crate::recording::detect::macos::{process_object, teams_objects};
use objc2::AnyThread;
use objc2_core_audio::{
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioDevicePropertyDeviceIsAlive, kAudioDevicePropertyDeviceUID,
    kAudioDevicePropertyNominalSampleRate, kAudioDevicePropertyStreams,
    kAudioDevicePropertyTransportType, kAudioDeviceTransportTypeAggregate,
    kAudioDeviceTransportTypeVirtual, kAudioHardwarePropertyDevices,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeInput, kAudioObjectSystemObject, kAudioProcessPropertyDevices,
    kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey, kAudioTapPropertyFormat,
    AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart,
    AudioDeviceStop, AudioHardwareCreateAggregateDevice, AudioHardwareDestroyAggregateDevice,
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, CATapDescription, CATapMuteBehavior,
};
use objc2_core_audio_types::{
    kAudioFormatFlagIsFloat, kAudioFormatFlagIsNonInterleaved, kAudioFormatLinearPCM,
    AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp,
};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFType};
use objc2_foundation::{NSArray, NSNumber, NSString};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use std::ffi::{c_void, CStr};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Seconds of audio the ring buffer holds if the writer falls behind.
const RING_S: usize = 10;

type CreateTap = unsafe extern "C-unwind" fn(*const CATapDescription, *mut AudioObjectID) -> i32;
type DestroyTap = unsafe extern "C-unwind" fn(AudioObjectID) -> i32;

/// The process tap calls (macOS 14.2+), looked up when first used rather than linked, so Connect
/// still launches on macOS 10.15–14.1, where they don't exist.
fn tap_calls() -> Option<(CreateTap, DestroyTap)> {
    static CALLS: std::sync::OnceLock<Option<(usize, usize)>> = std::sync::OnceLock::new();
    let (create, destroy) = (*CALLS.get_or_init(|| {
        // SAFETY: looks up two C symbols of CoreAudio, already loaded, by name.
        let find = |name: &CStr| unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) as usize };
        let create = find(c"AudioHardwareCreateProcessTap");
        let destroy = find(c"AudioHardwareDestroyProcessTap");
        (create != 0 && destroy != 0).then_some((create, destroy))
    }))?;
    // SAFETY: both are the CoreAudio functions of these signatures (AudioHardware.h).
    unsafe {
        Some((
            std::mem::transmute::<usize, CreateTap>(create),
            std::mem::transmute::<usize, DestroyTap>(destroy),
        ))
    }
}

fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// A fixed-size property of object `id`.
pub(crate) fn get<T: Copy>(id: AudioObjectID, selector: u32, scope: u32) -> Option<T> {
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut size = std::mem::size_of::<T>() as u32;
    // SAFETY: `value` has room for `size` bytes; Core Audio says how many it wrote, checked below.
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            NonNull::from(&address(selector, scope)),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::new_unchecked(value.as_mut_ptr()).cast(),
        )
    };
    // SAFETY: Core Audio filled all of it.
    (status == 0 && size as usize == std::mem::size_of::<T>())
        .then(|| unsafe { value.assume_init() })
}

/// An array-of-ids property of object `id`.
pub(crate) fn get_ids(id: AudioObjectID, selector: u32, scope: u32) -> Vec<AudioObjectID> {
    let addr = address(selector, scope);
    let mut size = 0u32;
    // SAFETY: Core Audio writes the property's byte size into `size`.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            id,
            NonNull::from(&addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
        )
    };
    let n = size as usize / std::mem::size_of::<AudioObjectID>();
    if status != 0 || n == 0 {
        return Vec::new();
    }
    let mut ids = vec![0 as AudioObjectID; n];
    let mut size = (n * std::mem::size_of::<AudioObjectID>()) as u32;
    // SAFETY: `ids` has room for `size` bytes; Core Audio says how many it wrote.
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            NonNull::from(&addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::new_unchecked(ids.as_mut_ptr()).cast(),
        )
    };
    if status != 0 {
        return Vec::new();
    }
    ids.truncate(size as usize / std::mem::size_of::<AudioObjectID>());
    ids
}

/// A CFString property of object `id` (returned retained, released here).
pub(crate) fn get_string(id: AudioObjectID, selector: u32) -> Option<String> {
    let raw: *const CFString = get(id, selector, kAudioObjectPropertyScopeGlobal)?;
    // SAFETY: Core Audio hands the string over with +1 retain count.
    let s = unsafe { CFRetained::from_raw(NonNull::new(raw.cast_mut())?) };
    Some(s.to_string())
}

/// The input device Teams records from now, by UID: one its processes do input with, not virtual
/// or an aggregate.
pub(crate) fn teams_input_device() -> Option<String> {
    teams_objects()
        .into_iter()
        .flat_map(|p| {
            get_ids(
                p,
                kAudioProcessPropertyDevices,
                kAudioObjectPropertyScopeInput,
            )
        })
        .find(|&d| {
            let transport: u32 = get(
                d,
                kAudioDevicePropertyTransportType,
                kAudioObjectPropertyScopeGlobal,
            )
            .unwrap_or(0);
            transport != kAudioDeviceTransportTypeVirtual
                && transport != kAudioDeviceTransportTypeAggregate
                && !get_ids(
                    d,
                    kAudioDevicePropertyStreams,
                    kAudioObjectPropertyScopeInput,
                )
                .is_empty()
        })
        .and_then(|d| get_string(d, kAudioDevicePropertyDeviceUID))
}

/// The HAL id of the device with UID `uid`.
fn device_of_uid(uid: &str) -> Option<AudioObjectID> {
    get_ids(
        kAudioObjectSystemObject as AudioObjectID,
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
    )
    .into_iter()
    .find(|&d| get_string(d, kAudioDevicePropertyDeviceUID).as_deref() == Some(uid))
}

/// Device `uid`'s nominal sample rate.
#[cfg(test)]
pub(crate) fn nominal_rate(uid: &str) -> Option<f64> {
    get(
        device_of_uid(uid)?,
        kAudioDevicePropertyNominalSampleRate,
        kAudioObjectPropertyScopeGlobal,
    )
}

/// What cpal 0.18's open reads of device `uid` before it writes (see [`super::mic::kept`]): the
/// nominal rate, and the current and listed physical formats asked of the device object, global
/// scope, as coreaudio-rs 0.14 asks them.
pub(crate) fn device_formats(uid: &str) -> super::mic::kept::Formats {
    use super::mic::kept::{Formats, Physical};
    use objc2_core_audio::{
        kAudioStreamPropertyAvailablePhysicalFormats, kAudioStreamPropertyPhysicalFormat,
        AudioStreamRangedDescription,
    };
    let Some(device) = device_of_uid(uid) else {
        return Formats::default();
    };
    let physical = |f: &AudioStreamBasicDescription, min: f64, max: f64| Physical {
        linear_pcm: f.mFormatID == kAudioFormatLinearPCM,
        flags: f.mFormatFlags,
        rate: f.mSampleRate,
        min,
        max,
        bits: f.mBitsPerChannel,
        channels: f.mChannelsPerFrame,
        bytes_per_packet: f.mBytesPerPacket,
        frames_per_packet: f.mFramesPerPacket,
        bytes_per_frame: f.mBytesPerFrame,
    };
    let global = kAudioObjectPropertyScopeGlobal;
    Formats {
        nominal: get(device, kAudioDevicePropertyNominalSampleRate, global),
        current: get::<AudioStreamBasicDescription>(
            device,
            kAudioStreamPropertyPhysicalFormat,
            global,
        )
        .map(|f| physical(&f, f.mSampleRate, f.mSampleRate)),
        listed: get_vec::<AudioStreamRangedDescription>(
            device,
            kAudioStreamPropertyAvailablePhysicalFormats,
            global,
        )
        .map(|l| {
            l.iter()
                .map(|r| {
                    physical(
                        &r.mFormat,
                        r.mSampleRateRange.mMinimum,
                        r.mSampleRateRange.mMaximum,
                    )
                })
                .collect()
        }),
    }
}

/// An array property of object `id`; `None` when it can't be read.
fn get_vec<T: Copy>(id: AudioObjectID, selector: u32, scope: u32) -> Option<Vec<T>> {
    let addr = address(selector, scope);
    let mut size = 0u32;
    // SAFETY: Core Audio writes the property's byte size into `size`.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            id,
            NonNull::from(&addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
        )
    };
    if status != 0 {
        return None;
    }
    let n = size as usize / std::mem::size_of::<T>();
    let mut out: Vec<std::mem::MaybeUninit<T>> = Vec::with_capacity(n);
    let mut size = (n * std::mem::size_of::<T>()) as u32;
    // SAFETY: `out` has room for `size` bytes; Core Audio says how many it wrote.
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            NonNull::from(&addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut size),
            NonNull::new_unchecked(out.as_mut_ptr()).cast(),
        )
    };
    if status != 0 {
        return None;
    }
    let n = (size as usize / std::mem::size_of::<T>()).min(n);
    // SAFETY: Core Audio filled the first `n` elements.
    unsafe { out.set_len(n) };
    Some(
        out.into_iter()
            .map(|v| unsafe { v.assume_init() })
            .collect(),
    )
}

/// A physical format's (rate, format, flags, bits, channels).
#[cfg(test)]
pub(crate) type FormatSeen = (u32, u32, u32, u32, u32);

/// Device `uid`'s physical formats: as cpal reads it on the device before it would write one
/// (global scope), and its first input stream's.
#[cfg(test)]
pub(crate) fn physical_formats(uid: &str) -> Vec<Option<FormatSeen>> {
    let of = |id: AudioObjectID| {
        get::<AudioStreamBasicDescription>(
            id,
            objc2_core_audio::kAudioStreamPropertyPhysicalFormat,
            kAudioObjectPropertyScopeGlobal,
        )
        .map(|f| {
            (
                f.mSampleRate as u32,
                f.mFormatID,
                f.mFormatFlags,
                f.mBitsPerChannel,
                f.mChannelsPerFrame,
            )
        })
    };
    let Some(device) = device_of_uid(uid) else {
        return Vec::new();
    };
    let stream = get_ids(
        device,
        kAudioDevicePropertyStreams,
        kAudioObjectPropertyScopeInput,
    )
    .first()
    .copied();
    vec![of(device), stream.and_then(of)]
}

/// What the IO callback counts, read by the tap's owner.
#[derive(Default)]
struct Counts {
    /// Samples the ring had no room for.
    dropped: AtomicU64,
    /// IO cycles seen, and whether any had a sample that wasn't zero (the permission probe).
    cycles: AtomicU64,
    heard: AtomicBool,
}

/// What the IO callback writes into: only it touches the ring's producer.
struct Ring {
    prod: HeapProd<f32>,
    counts: Arc<Counts>,
}

/// The IO callback: copies the first buffer of the input into the ring. Nothing else.
unsafe extern "C-unwind" fn io_proc(
    _device: AudioObjectID,
    _now: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    _input_time: NonNull<AudioTimeStamp>,
    _output: NonNull<AudioBufferList>,
    _output_time: NonNull<AudioTimeStamp>,
    ctx: *mut c_void,
) -> i32 {
    // SAFETY: `ctx` is the tap's `Ring`, alive until the IO proc is destroyed; Core Audio calls
    // this from one IO thread at a time, the only user of `prod`.
    let ring = unsafe { &mut *ctx.cast::<Ring>() };
    // SAFETY: Core Audio passes a valid buffer list for this cycle.
    let list = unsafe { input.as_ref() };
    if list.mNumberBuffers == 0 {
        return 0;
    }
    let b = list.mBuffers[0];
    if b.mData.is_null() {
        return 0;
    }
    // SAFETY: the buffer holds `mDataByteSize` bytes of f32 samples (checked at open).
    let samples =
        unsafe { std::slice::from_raw_parts(b.mData.cast::<f32>(), b.mDataByteSize as usize / 4) };
    ring.counts.cycles.fetch_add(1, Ordering::Relaxed);
    if samples.iter().any(|s| *s != 0.0) {
        ring.counts.heard.store(true, Ordering::Relaxed);
    }
    let pushed = ring.prod.push_slice(samples);
    if pushed < samples.len() {
        ring.counts
            .dropped
            .fetch_add((samples.len() - pushed) as u64, Ordering::Relaxed);
    }
    0
}

fn cf(key: &CStr) -> CFRetained<CFString> {
    CFString::from_str(&key.to_string_lossy())
}

/// A process tap in its own private aggregate device, running.
pub(crate) struct Tap {
    tap: AudioObjectID,
    device: AudioObjectID,
    proc_id: AudioDeviceIOProcID,
    ring: *mut Ring,
    cons: HeapCons<f32>,
    counts: Arc<Counts>,
    rate: u32,
    channels: usize,
}

// SAFETY: the Core Audio ids and the ring pointer are used by the owning thread only; the IO
// callback reaches the ring through its own pointer, valid until `drop` destroys the IO proc.
unsafe impl Send for Tap {}

impl Tap {
    /// Taps `processes` (Core Audio process objects) mixed to mono.
    pub(crate) fn open(processes: &[AudioObjectID]) -> Result<Tap> {
        Tap::open_with(processes, false)
    }

    /// Taps every process but `exclude` (Core Audio process objects) mixed to mono: what the
    /// computer plays (with none left out, the permission probe).
    pub(crate) fn open_global(exclude: &[AudioObjectID]) -> Result<Tap> {
        Tap::open_with(exclude, true)
    }

    /// Taps `processes`, or with `global` every process but them.
    fn open_with(processes: &[AudioObjectID], global: bool) -> Result<Tap> {
        // Before anything of 14.2's, CATapDescription among them, is touched.
        let (create, _) = tap_calls().ok_or("process taps need macOS 14.2 or later")?;
        let ids: Vec<_> = processes.iter().map(|&p| NSNumber::new_u32(p)).collect();
        let list = NSArray::from_retained_slice(&ids);
        // SAFETY: a new description of a private, unmuted mono tap.
        let desc = unsafe {
            let d = if global {
                CATapDescription::initMonoGlobalTapButExcludeProcesses(
                    CATapDescription::alloc(),
                    &list,
                )
            } else {
                CATapDescription::initMonoMixdownOfProcesses(CATapDescription::alloc(), &list)
            };
            d.setPrivate(true);
            d.setMuteBehavior(CATapMuteBehavior::Unmuted);
            d.setName(&NSString::from_str("CodeMie Connect recording"));
            d
        };
        let mut tap: AudioObjectID = 0;
        // SAFETY: `desc` is a valid description; Core Audio writes the tap's id.
        let status = unsafe { create(&*desc, &mut tap) };
        if status != 0 {
            return Err(format!("the process tap wasn't made (status {status})"));
        }
        // From here on, `cleanup` undoes what was made if a later step fails.
        let mut made = Tap {
            tap,
            device: 0,
            proc_id: None,
            ring: std::ptr::null_mut(),
            cons: HeapRb::<f32>::new(1).split().1,
            counts: Arc::default(),
            rate: 0,
            channels: 1,
        };
        // SAFETY: the description's UUID is the tap's UID.
        let tap_uid = unsafe { desc.UUID().UUIDString() }.to_string();
        let format: AudioStreamBasicDescription = get(
            tap,
            kAudioTapPropertyFormat,
            kAudioObjectPropertyScopeGlobal,
        )
        .ok_or("the tap's format couldn't be read")?;
        let float = format.mFormatID == kAudioFormatLinearPCM
            && format.mFormatFlags & kAudioFormatFlagIsFloat != 0
            && format.mBitsPerChannel == 32;
        if !float || format.mSampleRate < 1.0 {
            return Err(format!("the tap gives an unexpected format: {format:?}"));
        }
        made.rate = format.mSampleRate.round() as u32;
        made.channels = if format.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0 {
            1
        } else {
            format.mChannelsPerFrame.max(1) as usize
        };
        let sub_tap = CFDictionary::<CFString, CFType>::from_slices(
            &[
                &cf(kAudioSubTapUIDKey),
                &cf(kAudioSubTapDriftCompensationKey),
            ],
            &[&CFString::from_str(&tap_uid), CFBoolean::new(true)],
        );
        let taps = CFArray::<CFType>::from_objects(&[&sub_tap]);
        let device_uid = format!("com.codemie.connect.tap.{}.{tap}", std::process::id());
        let desc = CFDictionary::<CFString, CFType>::from_slices(
            &[
                &cf(kAudioAggregateDeviceNameKey),
                &cf(kAudioAggregateDeviceUIDKey),
                &cf(kAudioAggregateDeviceIsPrivateKey),
                &cf(kAudioAggregateDeviceTapListKey),
                &cf(kAudioAggregateDeviceTapAutoStartKey),
            ],
            &[
                &CFString::from_str("CodeMie Connect recording"),
                &CFString::from_str(&device_uid),
                CFBoolean::new(true),
                &taps,
                CFBoolean::new(true),
            ],
        );
        // SAFETY: a valid description; Core Audio writes the device's id.
        let status = unsafe {
            AudioHardwareCreateAggregateDevice(desc.as_opaque(), NonNull::from(&mut made.device))
        };
        if status != 0 {
            return Err(format!(
                "the aggregate device wasn't made (status {status})"
            ));
        }
        let (prod, cons) = HeapRb::<f32>::new(made.rate as usize * made.channels * RING_S).split();
        made.cons = cons;
        made.ring = Box::into_raw(Box::new(Ring {
            prod,
            counts: made.counts.clone(),
        }));
        // SAFETY: `io_proc` matches the IO proc signature; the ring outlives the IO proc.
        let status = unsafe {
            AudioDeviceCreateIOProcID(
                made.device,
                Some(io_proc),
                made.ring.cast(),
                NonNull::from(&mut made.proc_id),
            )
        };
        if status != 0 {
            return Err(format!("the IO callback wasn't added (status {status})"));
        }
        // SAFETY: starts the IO proc just made on the device just made.
        let status = unsafe { AudioDeviceStart(made.device, made.proc_id) };
        if status != 0 {
            return Err(format!("the tap didn't start (status {status})"));
        }
        let device_rate: f64 = get(
            made.device,
            kAudioDevicePropertyNominalSampleRate,
            kAudioObjectPropertyScopeGlobal,
        )
        .unwrap_or(0.0);
        let tapped = if global {
            format!("every process but {}", processes.len())
        } else {
            format!("{} Teams processes", processes.len())
        };
        note(&format!(
            "tapping {tapped}: {} Hz, {} channel(s) (device {device_rate} Hz)",
            made.rate, made.channels
        ));
        Ok(made)
    }

    /// The device stopped (its tap went with Teams' process, say).
    fn alive(&self) -> bool {
        get::<u32>(
            self.device,
            kAudioDevicePropertyDeviceIsAlive,
            kAudioObjectPropertyScopeGlobal,
        )
        .is_none_or(|v| v != 0)
    }

    /// IO cycles so far, and whether any had sound.
    pub(crate) fn heard(&self) -> (u64, bool) {
        (
            self.counts.cycles.load(Ordering::Relaxed),
            self.counts.heard.load(Ordering::Relaxed),
        )
    }

    fn drain(&mut self, out: &mut Vec<Chunk>) {
        let dropped = self.counts.dropped.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            note(&format!(
                "the tapped audio fell behind: {dropped} samples lost"
            ));
        }
        let n = self.cons.occupied_len() / self.channels * self.channels;
        if n == 0 {
            return;
        }
        let mut buf = vec![0.0f32; n];
        let n = self.cons.pop_slice(&mut buf);
        buf.truncate(n);
        let samples: Vec<f32> = buf
            .chunks_exact(self.channels)
            .map(|f| f.iter().sum::<f32>() / self.channels as f32)
            .collect();
        let dur = samples.len() as u64 * 1_000_000 / self.rate as u64;
        out.push(Chunk {
            epoch: now_us().saturating_sub(dur),
            rate: self.rate,
            samples,
        });
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: stops and destroys what `open` made, in reverse order; once the IO proc is
        // destroyed the callback no longer runs, and the ring can go.
        unsafe {
            if self.proc_id.is_some() {
                AudioDeviceStop(self.device, self.proc_id);
                AudioDeviceDestroyIOProcID(self.device, self.proc_id);
            }
            if self.device != 0 {
                AudioHardwareDestroyAggregateDevice(self.device);
            }
            if let Some((_, destroy)) = tap_calls() {
                destroy(self.tap);
            }
            if !self.ring.is_null() {
                drop(Box::from_raw(self.ring));
            }
        }
    }
}

/// Teams' audio: a tap on Teams' processes, reopened when their set changes.
pub struct TeamsTap {
    tap: Option<Tap>,
    /// The processes tapped.
    tapped: Vec<AudioObjectID>,
    /// Teams' processes at the last health check.
    teams: Vec<AudioObjectID>,
    /// Why the last open failed.
    failed: Option<String>,
}

impl TeamsTap {
    pub(crate) fn new() -> TeamsTap {
        TeamsTap {
            tap: None,
            tapped: Vec::new(),
            teams: Vec::new(),
            failed: None,
        }
    }
}

impl Source for TeamsTap {
    fn poll(&mut self) -> SourceHealth {
        self.teams = teams_objects();
        if let Some(why) = &self.failed {
            return SourceHealth::Restart(why.clone());
        }
        if self.tap.as_ref().is_some_and(|t| !t.alive()) {
            return SourceHealth::Restart("Teams' audio tap stopped".into());
        }
        if self.teams != self.tapped {
            // Teams' processes changed (or the first open): nothing to tap until it has some.
            return if self.teams.is_empty() && self.tap.is_none() {
                SourceHealth::Ok
            } else {
                SourceHealth::Reopen
            };
        }
        SourceHealth::Ok
    }

    fn drain(&mut self, out: &mut Vec<Chunk>) {
        if let Some(t) = self.tap.as_mut() {
            t.drain(out);
        }
    }

    fn reopen(&mut self) -> Result<()> {
        self.tap = None;
        self.tapped = self.teams.clone();
        self.failed = None;
        if self.tapped.is_empty() {
            return Ok(());
        }
        match Tap::open(&self.tapped) {
            Ok(t) => {
                self.tap = Some(t);
                Ok(())
            }
            Err(e) => {
                self.failed = Some(e.clone());
                Err(e)
            }
        }
    }
}

/// What the computer plays, Connect's own process left out: a global tap, reopened when it fails
/// (Record now's any call).
pub struct SystemTap {
    tap: Option<Tap>,
    /// Why the last open failed.
    failed: Option<String>,
}

impl SystemTap {
    pub(crate) fn new() -> SystemTap {
        SystemTap {
            tap: None,
            failed: None,
        }
    }
}

impl Source for SystemTap {
    fn poll(&mut self) -> SourceHealth {
        if let Some(why) = &self.failed {
            return SourceHealth::Restart(why.clone());
        }
        match &self.tap {
            None => SourceHealth::Reopen,
            Some(t) if !t.alive() => SourceHealth::Restart("the system audio tap stopped".into()),
            Some(_) => SourceHealth::Ok,
        }
    }

    fn drain(&mut self, out: &mut Vec<Chunk>) {
        if let Some(t) = self.tap.as_mut() {
            t.drain(out);
        }
    }

    fn reopen(&mut self) -> Result<()> {
        self.tap = None;
        self.failed = None;
        // Connect has no process object until it has done audio: then nothing is left out.
        let connect: Vec<_> = process_object(std::process::id()).into_iter().collect();
        match Tap::open_global(&connect) {
            Ok(t) => {
                self.tap = Some(t);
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
    use crate::recording::capture::mic::Input;
    use crate::recording::detect::macos::{mic_apps, mic_holders, process_pid, running_input};
    use cpal::traits::HostTrait;
    use std::time::{Duration, Instant};

    /// The global tap hears another process play: a 1 kHz tone through `afplay`. Meanwhile this
    /// process records the default input, as Connect does, and the mic probe never counts it.
    /// Needs System Audio Recording and Microphone access for the test binary (or its terminal);
    /// without the first the tap hears silence.
    /// `cargo test --lib recording::capture::tap_macos::tests::system_tap_hears_another_process -- --ignored --exact`
    #[test]
    #[ignore = "plays a tone and taps this Mac's audio"]
    fn system_tap_hears_another_process() {
        let dir = tempfile::tempdir().unwrap();
        let tone = dir.path().join("tone.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&tone, spec).unwrap();
        for i in 0..44_100 * 5 {
            let s = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 44_100.0).sin();
            w.write_sample((s * 0.5 * i16::MAX as f32) as i16).unwrap();
        }
        w.finalize().unwrap();

        let mut tap = SystemTap::new();
        assert_eq!(tap.poll(), SourceHealth::Reopen, "the first check opens it");
        tap.reopen().expect("the global tap opens");
        assert_eq!(tap.poll(), SourceHealth::Ok);
        let device = cpal::default_host()
            .default_input_device()
            .expect("an input device");
        let _mic = Input::open(&device, false, "the microphone").expect("the default input opens");
        let own = process_object(std::process::id()).expect("this process has a process object");
        let mut player = std::process::Command::new("afplay")
            .arg(&tone)
            .spawn()
            .expect("afplay starts");
        let deadline = Instant::now() + Duration::from_secs(3);
        let (mut peak, mut out, mut pid, mut own_input) = (0.0f32, Vec::new(), None, false);
        while (peak < 0.05 || pid.is_none() || !own_input) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            tap.drain(&mut out);
            for c in out.drain(..) {
                peak = c.samples.iter().fold(peak, |m, s| m.max(s.abs()));
            }
            // Once it plays, afplay's process object reads back its pid: the pid the any-call
            // mic probe and the tap's exclusion of Connect go by.
            pid = process_object(player.id()).and_then(process_pid);
            own_input = running_input(own);
        }
        // This process runs audio input, as Connect does while it records: never counted.
        let (holders, apps) = (mic_holders(), mic_apps());
        let _ = player.kill();
        let _ = player.wait();
        assert!(peak >= 0.05, "heard only {peak} within 3 s");
        assert_eq!(pid, Some(player.id() as i32));
        assert!(own_input, "this process runs audio input");
        assert!(!holders.contains(&own), "{holders:?} lists this process");
        if holders.is_empty() {
            assert!(apps.is_empty(), "no other app holds a mic, yet: {apps:?}");
        }
    }
}
