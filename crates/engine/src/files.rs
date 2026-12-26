//! Portable projects contain a length-prefixed UTF-8 manifest followed by
//! little-endian stereo f32 PCM blocks in ascending asset ID order.
use crate::*;
use anyhow::{Context, Result, ensure};
use std::io::{Cursor, ErrorKind, Read, Write};
use symphonia::core::{
    audio::{SampleBuffer, SignalSpec},
    codecs::{CODEC_TYPE_NULL, DecoderOptions},
    errors::Error,
    formats::FormatOptions,
    io::MediaSourceStream,
    meta::MetadataOptions,
    probe::Hint,
};

const MAGIC: &[u8; 8] = b"NOWDAW\0\x01";
const MAX_MANIFEST: usize = 64 * 1024 * 1024;
pub const AUDIO_EXTS: &[&str] = &[
    "wav", "wave", "aif", "aiff", "flac", "mp3", "ogg", "m4a", "mp4", "aac",
];
pub const MIDI_EXTS: &[&str] = &["mid", "midi"];

struct Manifest<W> {
    out: W,
    left: usize,
}
impl<W: Write> Write for Manifest<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if data.len() > self.left {
            return Err(std::io::Error::other("session manifest exceeds 64 MiB"));
        }
        let n = self.out.write(data)?;
        self.left -= n;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}
fn manifest(p: &Project, out: impl Write) -> Result<()> {
    serde_json::to_writer(
        Manifest {
            out,
            left: MAX_MANIFEST,
        },
        p,
    )?;
    Ok(())
}
pub(crate) fn check_manifest_size(p: &Project) -> Result<()> {
    manifest(p, std::io::sink())
}

/// The complete prefix before the first length-prefixed PCM block. The browser
/// can keep immutable source blobs across edits and replace only this header.
pub fn project_header(p: &Project) -> Result<Vec<u8>> {
    p.validate()?;
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let start = bytes.len();
    manifest(p, &mut bytes)?;
    let len = bytes.len() - start;
    bytes[MAGIC.len()..start].copy_from_slice(&(len as u32).to_le_bytes());
    Ok(bytes)
}

pub fn write_project(p: &Project, mut out: impl Write) -> Result<()> {
    out.write_all(&project_header(p)?)?;
    let mut buffer = [0u8; 8192];
    for a in p.assets.values() {
        out.write_all(&(a.frames.len() as u32).to_le_bytes())?;
        for chunk in a.frames.chunks(1024) {
            for (dst, s) in buffer.chunks_exact_mut(4).zip(chunk.iter().flatten()) {
                dst.copy_from_slice(&s.to_le_bytes());
            }
            out.write_all(&buffer[..chunk.len() * 8])?;
        }
    }
    out.flush()?;
    Ok(())
}
fn count(reader: &mut impl Read) -> Result<usize> {
    let mut b = [0; 4];
    reader.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b) as usize)
}
pub fn read_project(mut input: impl Read) -> Result<Project> {
    let mut magic = [0u8; 8];
    input.read_exact(&mut magic)?;
    ensure!(magic == *MAGIC, "expected a NowDAW v1 project");
    let len = count(&mut input)?;
    ensure!(len <= MAX_MANIFEST, "oversized manifest");
    let mut json = vec![0; len];
    input.read_exact(&mut json)?;
    let mut p: Project = serde_json::from_slice(&json).context("invalid session manifest")?;
    let mut remaining = MAX_FRAMES;
    for a in p.assets.values_mut() {
        let n = count(&mut input)?;
        ensure!(n <= remaining, "session audio exceeds memory limit");
        remaining -= n;
        let mut frames = Vec::with_capacity(n.min(65536));
        let mut buffer = [0u8; 8192];
        while frames.len() < n {
            let size = ((n - frames.len()) * 8).min(buffer.len());
            input
                .read_exact(&mut buffer[..size])
                .context("truncated sample data")?;
            for b in buffer[..size].chunks_exact(8) {
                frames.push([
                    f32::from_le_bytes(b[..4].try_into()?),
                    f32::from_le_bytes(b[4..].try_into()?),
                ]);
            }
        }
        *a = Sample::new(a.name.clone(), a.rate, frames)?;
    }
    ensure!(
        input.read(&mut [0u8])? == 0,
        "unexpected data after last asset"
    );
    p.validate()?;
    Ok(p)
}

pub fn decode_audio(name: &str, bytes: Vec<u8>) -> Result<Sample> {
    let stream = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    if let Some((_, ext)) = name.rsplit_once('.') {
        hint.with_extension(ext);
    }
    let options = FormatOptions {
        enable_gapless: true,
        ..Default::default()
    };
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &options, &MetadataOptions::default())
        .context("unrecognized audio format")?
        .format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .context("no audio stream")?;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .context("unsupported codec")?;
    let id = track.id;
    let mut frames = vec![];
    let mut spec: Option<SignalSpec> = None;
    let mut converted: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        };
        if packet.track_id() != id {
            continue;
        }
        let decoded = decoder.decode(&packet)?;
        let fmt = *decoded.spec();
        let channels = fmt.channels.count();
        ensure!(
            (1..=2).contains(&channels),
            "import supports mono and stereo audio"
        );
        ensure!(
            spec.is_none_or(|s| s == fmt),
            "sample format changed mid-stream"
        );
        spec = Some(fmt);
        ensure!(
            frames.len() + decoded.frames() <= MAX_FRAMES,
            "audio exceeds memory limit"
        );
        if converted
            .as_ref()
            .is_none_or(|b| b.capacity() < decoded.capacity() * channels)
        {
            converted = Some(SampleBuffer::new(decoded.capacity() as u64, fmt));
        }
        let b = converted.as_mut().context("missing sample buffer")?;
        b.copy_interleaved_ref(decoded);
        for f in b.samples().chunks_exact(channels) {
            frames.push([f[0], f[channels - 1]]);
        }
    }
    let rate = spec.context("empty audio stream")?.rate;
    Sample::new(stem(name), rate, frames)
}

pub fn stem(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let s = base.rsplit_once('.').map_or(base, |(stem, _)| stem).trim();
    if s.is_empty() {
        "Audio".to_string()
    } else {
        s.chars().take(128).collect()
    }
}

#[derive(
    schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum WavFormat {
    Pcm16,
    Pcm24,
    Float32,
}
impl WavFormat {
    pub fn bits(self) -> u16 {
        match self {
            Self::Pcm16 => 16,
            Self::Pcm24 => 24,
            Self::Float32 => 32,
        }
    }
}

/// Known-length stream so large bounces never need a second in-memory audio copy.
pub struct WavWriter<W: Write> {
    out: W,
    format: WavFormat,
    left: u64,
    random: u32,
}
impl<W: Write> WavWriter<W> {
    pub fn new(mut out: W, rate: u32, frames: u64, format: WavFormat) -> Result<Self> {
        let align = format.bits() / 4;
        let size = frames
            .checked_mul(align as u64)
            .context("WAV length overflow")?;
        ensure!(
            size <= u32::MAX as u64 - 36,
            "WAV exceeds the 4 GiB RIFF limit"
        );
        ensure!((8000..=384000).contains(&rate), "invalid WAV sample rate");
        let code = if format == WavFormat::Float32 {
            3u16
        } else {
            1u16
        };
        out.write_all(b"RIFF")?;
        out.write_all(&(36 + size as u32).to_le_bytes())?;
        out.write_all(b"WAVEfmt \x10\0\0\0")?;
        out.write_all(&code.to_le_bytes())?;
        out.write_all(&2u16.to_le_bytes())?;
        out.write_all(&rate.to_le_bytes())?;
        out.write_all(&(rate * align as u32).to_le_bytes())?;
        out.write_all(&align.to_le_bytes())?;
        out.write_all(&format.bits().to_le_bytes())?;
        out.write_all(b"data")?;
        out.write_all(&(size as u32).to_le_bytes())?;
        Ok(Self {
            out,
            format,
            left: frames,
            random: 0xcafef00d,
        })
    }
    fn noise(&mut self) -> f32 {
        self.random = self.random.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.random >> 8) as f32 / 16777216.
    }
    pub fn write(&mut self, frames: &[Frame]) -> Result<()> {
        ensure!(frames.len() as u64 <= self.left, "too many WAV samples");
        self.left -= frames.len() as u64;
        let width = (self.format.bits() / 8) as usize;
        let mut buffer = [0; 8192];
        for chunk in frames.chunks(1024) {
            for (dst, &s) in buffer.chunks_exact_mut(width).zip(chunk.iter().flatten()) {
                ensure!(s.is_finite(), "non-finite sample in mix");
                if self.format == WavFormat::Float32 {
                    dst.copy_from_slice(&s.to_le_bytes());
                } else {
                    let scale = (1 << (self.format.bits() - 1)) as f32;
                    let dither = if s == 0. {
                        0.
                    } else {
                        self.noise() - self.noise()
                    };
                    let q = (s * scale + dither).round().clamp(-scale, scale - 1.) as i32;
                    dst.copy_from_slice(&q.to_le_bytes()[..width]);
                }
            }
            self.out.write_all(&buffer[..chunk.len() * 2 * width])?;
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<W> {
        ensure!(self.left == 0, "incomplete WAV file");
        self.out.flush()?;
        Ok(self.out)
    }
}

pub fn import_file(
    p: &mut Project,
    name: &str,
    data: Vec<u8>,
    beat: f64,
    destination: Option<Id>,
) -> Result<Vec<Id>> {
    let extension = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if MIDI_EXTS.contains(&extension.as_str()) {
        return crate::midi::import(p, name, &data, beat);
    }
    let sample = decode_audio(name, data)?;
    let track = match destination {
        Some(id) if p.track(id)?.is_audio() => id,
        _ => p.add_track(sample.name.clone(), Voice::Audio),
    };
    let id = p.add_sample(sample);
    Ok(vec![p.add_audio(track, beat, id)?])
}
