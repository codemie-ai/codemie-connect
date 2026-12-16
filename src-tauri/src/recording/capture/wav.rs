//! A track's WAV file: mono, [`RATE`], 16-bit. The header is brought up to date every
//! [`HEADER_EVERY`] samples, and a file whose writer was killed before that is fixed by
//! [`repair_wav`] at the next start.
use super::RATE;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Samples between two header updates: 5 s.
const HEADER_EVERY: u64 = RATE as u64 * 5;

/// Where a [`TrackWriter`] writes: a file, or a test's stand-in.
pub trait WriteSeek: Write + Seek + Send {}
impl<T: Write + Seek + Send> WriteSeek for T {}

pub struct TrackWriter {
    wav: hound::WavWriter<Box<dyn WriteSeek>>,
    samples: u64,
    since_header: u64,
}

fn spec() -> hound::WavSpec {
    hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    }
}

fn io_error(e: hound::Error) -> io::Error {
    match e {
        hound::Error::IoError(e) => e,
        e => io::Error::other(e.to_string()),
    }
}

impl TrackWriter {
    /// A new WAV file at `path`; an existing file is an error (a part's folder is never reused).
    pub fn create(path: &Path) -> io::Result<TrackWriter> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        TrackWriter::new(Box::new(BufWriter::new(file)))
    }

    pub fn new(out: Box<dyn WriteSeek>) -> io::Result<TrackWriter> {
        Ok(TrackWriter {
            wav: hound::WavWriter::new(out, spec()).map_err(io_error)?,
            samples: 0,
            since_header: 0,
        })
    }

    /// Samples written so far.
    pub fn samples(&self) -> u64 {
        self.samples
    }

    /// Appends `samples` (−1.0..=1.0, clipped).
    pub fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        for &s in samples {
            let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            self.wav.write_sample(v).map_err(io_error)?;
        }
        self.samples += samples.len() as u64;
        self.since_header += samples.len() as u64;
        if self.since_header >= HEADER_EVERY {
            self.since_header = 0;
            self.wav.flush().map_err(io_error)?;
        }
        Ok(())
    }

    /// Appends `n` samples of silence.
    pub fn pad(&mut self, n: u64) -> io::Result<()> {
        const BLOCK: usize = 1_600;
        let zeros = [0.0f32; BLOCK];
        let mut left = n;
        while left > 0 {
            let k = left.min(BLOCK as u64) as usize;
            self.write(&zeros[..k])?;
            left -= k as u64;
        }
        Ok(())
    }

    /// Writes the final header and flushes.
    pub fn finish(self) -> io::Result<()> {
        self.wav.finalize().map_err(io_error)
    }
}

fn u32_at(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

/// Brings the header of the WAV file at `p` in line with the audio it holds, as a writer killed
/// between two header updates leaves it. Answers whether it changed anything.
pub fn repair_wav(p: &Path) -> io::Result<bool> {
    let mut f = OpenOptions::new().read(true).write(true).open(p)?;
    let len = f.metadata()?.len();
    let mut head = [0u8; 12];
    f.read_exact(&mut head)?;
    if &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a WAV file"));
    }
    // Walk the chunks to `data`, which a writer puts last.
    let mut at = 12u64;
    let mut block = 2u64;
    loop {
        let mut chunk = [0u8; 8];
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(&mut chunk)?;
        let size = u32_at(&chunk, 4) as u64;
        if &chunk[0..4] == b"fmt " {
            let mut fmt = [0u8; 16];
            f.read_exact(&mut fmt)?;
            block = (u16::from_le_bytes([fmt[12], fmt[13]]) as u64).max(1);
        }
        if &chunk[0..4] == b"data" {
            let start = at + 8;
            let data = (len.saturating_sub(start) / block) * block;
            let riff = start - 8 + data;
            let fine = size == data && u32_at(&head, 4) as u64 == riff && len == start + data;
            if fine {
                return Ok(false);
            }
            let (Ok(data32), Ok(riff32)) = (u32::try_from(data), u32::try_from(riff)) else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "WAV file over 4 GB",
                ));
            };
            f.set_len(start + data)?;
            f.seek(SeekFrom::Start(4))?;
            f.write_all(&riff32.to_le_bytes())?;
            f.seek(SeekFrom::Start(at + 4))?;
            f.write_all(&data32.to_le_bytes())?;
            f.sync_all()?;
            return Ok(true);
        }
        at += 8 + size + (size & 1);
        if at + 8 > len {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "no data chunk"));
        }
    }
}

/// Samples in the 16-bit mono WAV at `p`, read from its (repaired) header; 0 when unreadable.
pub fn samples_in(p: &Path) -> u64 {
    File::open(p)
        .ok()
        .and_then(|f| hound::WavReader::new(io::BufReader::new(f)).ok())
        .map_or(0, |r| r.duration() as u64)
}
