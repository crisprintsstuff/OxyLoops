//! Short WAV samples and longer audio-track assets. Sources are immutable and shared across undo history.
use base64::{Engine, engine::general_purpose::STANDARD};
use oxyloops_engine::RATE;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{io::Cursor, sync::Arc};

pub const MAX_AUDIO_SECS: usize = 180;
const MAX_SAMPLE_SECS: usize = 10;
const MAX_SAMPLE_B64: usize = 5_120_000;
const MAX_ASSET_B64: usize = 96_000_000;

#[derive(Debug, PartialEq)]
struct Audio {
    pcm: Vec<i16>,
    peaks: Vec<[f32; 2]>,
}

impl Audio {
    fn new(pcm: Vec<i16>, max_bins: usize) -> Self {
        let bin = pcm.len().div_ceil(max_bins.max(1)).max(1);
        let peaks = pcm
            .chunks(bin)
            .map(|chunk| {
                let lo = chunk.iter().copied().min().unwrap_or(0);
                let hi = chunk.iter().copied().max().unwrap_or(0);
                [f32::from(lo) / 32768., f32::from(hi) / 32768.]
            })
            .collect();
        Self { pcm, peaks }
    }
}

fn serialize_pcm<S: Serializer>(pcm: &[i16], s: S) -> Result<S::Ok, S::Error> {
    let mut bytes = Vec::with_capacity(pcm.len() * 2);
    for &x in pcm {
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    s.serialize_str(&STANDARD.encode(bytes))
}

fn deserialize_pcm<'de, D: Deserializer<'de>>(
    d: D,
    max_b64: usize,
    limit_msg: &str,
) -> Result<Vec<i16>, D::Error> {
    use serde::de::Error;
    let encoded = String::deserialize(d)?;
    if encoded.len() > max_b64 {
        return Err(D::Error::custom(limit_msg));
    }
    let bytes = STANDARD.decode(encoded).map_err(D::Error::custom)?;
    if bytes.len() % 2 != 0 {
        return Err(D::Error::custom("Incomplete PCM data"));
    }
    Ok(bytes
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect())
}

#[derive(Debug, Clone)]
struct Source(Arc<Audio>);
impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.pcm == other.0.pcm
    }
}
impl Source {
    fn new(pcm: Vec<i16>) -> Self {
        // Cache the overview, including both channels, instead of scanning on every repaint.
        Self(Arc::new(Audio::new(pcm, 2048)))
    }
}
impl Serialize for Source {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serialize_pcm(&self.0.pcm, s)
    }
}
impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        deserialize_pcm(d, MAX_SAMPLE_B64, "Embedded audio exceeds 10 second limit").map(Self::new)
    }
}

#[derive(Debug, Clone)]
struct LongSource(Arc<Audio>);
impl PartialEq for LongSource {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.pcm == other.0.pcm
    }
}
impl LongSource {
    fn new(pcm: Vec<i16>) -> Self {
        Self(Arc::new(Audio::new(pcm, 4096)))
    }
}
impl Serialize for LongSource {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serialize_pcm(&self.0.pcm, s)
    }
}
impl<'de> Deserialize<'de> for LongSource {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        deserialize_pcm(d, MAX_ASSET_B64, "Embedded audio exceeds 180 second limit").map(Self::new)
    }
}

fn layout(channels: u16, rate: u32, frames: usize, max_secs: usize) -> Result<(), String> {
    if !(1..=2).contains(&channels) || !(8000..=96000).contains(&rate) {
        return Err("Choose a mono or stereo WAV at 8–96 kHz".into());
    }
    if frames == 0 || frames > max_secs * rate as usize {
        return Err(format!("Choose a nonempty WAV up to {max_secs} seconds"));
    }
    Ok(())
}

pub(crate) fn decode_wav_pcm(
    bytes: &[u8],
    max_secs: usize,
) -> Result<(u32, u16, Vec<i16>), String> {
    let mut wav = hound::WavReader::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let spec = wav.spec();
    if !(1..=2).contains(&spec.channels) {
        return Err("Expected mono or stereo audio".into());
    }
    let frames = wav.duration() as usize;
    layout(spec.channels, spec.sample_rate, frames, max_secs)?;
    let expected = frames
        .checked_mul(spec.channels as usize)
        .ok_or_else(|| "Audio length overflow".to_string())?;
    let mut pcm = Vec::with_capacity(expected);
    match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Int, bits @ (8 | 16 | 24 | 32)) => {
            for item in wav.samples::<i32>().take(expected) {
                let x = item.map_err(|e| e.to_string())?;
                pcm.push(((x << (32 - bits)) >> 16) as i16);
            }
        }
        (hound::SampleFormat::Float, 32) => {
            for item in wav.samples::<f32>().take(expected) {
                let x = item.map_err(|e| e.to_string())?;
                if !x.is_finite() {
                    return Err("Invalid floating-point WAV".into());
                }
                pcm.push((x.clamp(-1., 1.) * 32768.).round() as i16);
            }
        }
        _ => return Err("Use 8/16/24/32-bit PCM or 32-bit float WAV".into()),
    }
    if pcm.len() != expected {
        return Err("Truncated WAV sample data".into());
    }
    Ok((spec.sample_rate, spec.channels, pcm))
}

pub(crate) fn encode_wav_pcm(rate: u32, channels: u16, pcm: &[i16]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(44 + pcm.len() * 2);
    {
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer =
            hound::WavWriter::new(Cursor::new(&mut bytes), spec).map_err(|e| e.to_string())?;
        for &sample in pcm {
            writer.write_sample(sample).map_err(|e| e.to_string())?;
        }
        writer.finalize().map_err(|e| e.to_string())?;
    }
    Ok(bytes)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub name: String,
    pub rate: u32,
    pub channels: u16,
    source: Source,
    /// Half-open range in source frames. Fades are in output milliseconds.
    pub start: usize,
    pub end: usize,
    pub reverse: bool,
    pub fade_in: u16,
    pub fade_out: u16,
}

impl Sample {
    pub fn from_wav(name: String, bytes: &[u8]) -> Result<Self, String> {
        let (rate, channels, pcm) = decode_wav_pcm(bytes, MAX_SAMPLE_SECS)?;
        let end = pcm.len() / channels as usize;
        let sample = Self {
            name,
            rate,
            channels,
            source: Source::new(pcm),
            start: 0,
            end,
            reverse: false,
            fade_in: 0,
            fade_out: 0,
        };
        sample.validate()?;
        Ok(sample)
    }

    pub fn from_pcm_i16(
        name: String,
        rate: u32,
        channels: u16,
        pcm: Vec<i16>,
    ) -> Result<Self, String> {
        let frames = pcm.len() / channels.max(1) as usize;
        let sample = Self {
            name,
            rate,
            channels,
            source: Source::new(pcm),
            start: 0,
            end: frames,
            reverse: false,
            fade_in: 0,
            fade_out: 0,
        };
        sample.validate()?;
        Ok(sample)
    }

    pub fn to_wav(&self) -> Result<Vec<u8>, String> {
        encode_wav_pcm(self.rate, self.channels, &self.source.0.pcm)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.channels == 0 {
            return Err("Invalid channel count".into());
        }
        let frames = self.frames();
        layout(self.channels, self.rate, frames, MAX_SAMPLE_SECS)?;
        if self.start >= self.end
            || self.end > frames
            || self.fade_in > 5000
            || self.fade_out > 5000
            || self.name.len() > 1024
            || self.source.0.pcm.len() != frames * self.channels as usize
        {
            return Err("Invalid sample or playback region".into());
        }
        Ok(())
    }

    pub fn frames(&self) -> usize {
        self.source.0.pcm.len() / self.channels as usize
    }

    pub fn overview(&self) -> &[[f32; 2]] {
        &self.source.0.peaks
    }

    pub fn reset(&mut self) {
        self.start = 0;
        self.end = self.frames();
        self.reverse = false;
        self.fade_in = 0;
        self.fade_out = 0;
    }

    pub fn same_source(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source.0, &other.source.0)
    }

    pub fn speed_for(&self, semitones: f32) -> f64 {
        self.rate as f64 / RATE as f64 * 2f64.powf(f64::from(semitones) / 12.)
    }

    pub fn resampled_len(&self, semitones: i32, limit: usize) -> (f64, usize) {
        let speed = self.speed_for(semitones as f32);
        let width = self.end - self.start;
        let frames = limit.min((width as f64 / speed).ceil() as usize);
        (speed, frames)
    }

    pub(crate) fn mono_at(&self, frame: usize) -> f32 {
        let total = self.frames();
        if total == 0 {
            return 0.;
        }
        let idx = frame.min(total - 1);
        let ch = self.channels as usize;
        if ch == 1 {
            f32::from(self.source.0.pcm[idx]) / 32768.
        } else {
            let l = f32::from(self.source.0.pcm[idx * ch]) / 32768.;
            let r = f32::from(self.source.0.pcm[idx * ch + 1]) / 32768.;
            0.5 * (l + r)
        }
    }

    pub(crate) fn sample_at_abs_pos(&self, abs_pos: f64) -> [f32; 2] {
        let total = self.frames();
        if total == 0 {
            return [0.; 2];
        }
        let channels = self.channels as usize;
        let read = |p: usize, ch: usize| {
            f32::from(self.source.0.pcm[p * channels + ch.min(channels - 1)]) / 32768.
        };
        let pos = abs_pos.clamp(0., (total - 1) as f64);
        let a = (pos as usize).min(total - 1);
        let b = (a + 1).min(total - 1);
        let t = pos.fract() as f32;
        std::array::from_fn(|ch| read(a, ch) * (1. - t) + read(b, ch) * t)
    }

    pub fn sample_at_pos(&self, pos: f64) -> [f32; 2] {
        let width = self.end - self.start;
        let channels = self.channels as usize;
        let read = |p: usize, ch: usize| {
            let index = if self.reverse {
                self.end - 1 - p
            } else {
                self.start + p
            };
            f32::from(self.source.0.pcm[index * channels + ch.min(channels - 1)]) / 32768.
        };
        let pos = pos.max(0.);
        let a = (pos as usize).min(width - 1);
        let b = (a + 1).min(width - 1);
        let t = pos.fract() as f32;
        std::array::from_fn(|ch| read(a, ch) * (1. - t) + read(b, ch) * t)
    }

    pub fn frame_at_pos(&self, pos: f64, frame: usize, total: usize) -> [f32; 2] {
        let fade = |f: usize, ms: u16| {
            if ms == 0 {
                1.
            } else {
                (f as f32 / (f32::from(ms) * 48.)).min(1.)
            }
        };
        let gain = fade(frame, self.fade_in) * fade(total.saturating_sub(frame + 1), self.fade_out);
        let raw = self.sample_at_pos(pos);
        [gain * raw[0], gain * raw[1]]
    }

    pub fn frame_at(&self, frame: usize, total: usize, speed: f64) -> [f32; 2] {
        self.frame_at_pos(frame as f64 * speed, frame, total)
    }

    pub fn play(&self, semitones: i32, limit: usize) -> Vec<[f32; 2]> {
        let (speed, frames) = self.resampled_len(semitones, limit);
        (0..frames)
            .map(|i| self.frame_at(i, frames, speed))
            .collect()
    }
}

/// Longer audio source (up to 180 seconds) used by Playlist audio clips and recordings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioAsset {
    pub id: u32,
    pub name: String,
    pub rate: u32,
    pub channels: u16,
    source: LongSource,
}

impl AudioAsset {
    pub fn from_wav(id: u32, name: String, bytes: &[u8]) -> Result<Self, String> {
        let (rate, channels, pcm) = decode_wav_pcm(bytes, MAX_AUDIO_SECS)?;
        Self::from_pcm_i16(id, name, rate, channels, pcm)
    }

    pub fn from_pcm_i16(
        id: u32,
        name: String,
        rate: u32,
        channels: u16,
        pcm: Vec<i16>,
    ) -> Result<Self, String> {
        let asset = Self {
            id,
            name,
            rate,
            channels,
            source: LongSource::new(pcm),
        };
        asset.validate()?;
        Ok(asset)
    }

    pub fn to_wav(&self) -> Result<Vec<u8>, String> {
        encode_wav_pcm(self.rate, self.channels, &self.source.0.pcm)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.channels == 0 {
            return Err("Invalid audio asset channel count".into());
        }
        let frames = self.frames();
        layout(self.channels, self.rate, frames, MAX_AUDIO_SECS)?;
        if self.name.trim().is_empty()
            || self.name.len() > 1024
            || self.source.0.pcm.len() != frames * self.channels as usize
        {
            return Err("Invalid audio asset metadata or PCM data".into());
        }
        Ok(())
    }

    pub fn frames(&self) -> usize {
        self.source.0.pcm.len() / self.channels as usize
    }

    pub fn duration_secs(&self) -> f32 {
        self.frames() as f32 / self.rate.max(1) as f32
    }

    pub fn overview(&self) -> &[[f32; 2]] {
        &self.source.0.peaks
    }

    pub fn same_source(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source.0, &other.source.0)
    }

    pub fn sample_at_pos(&self, pos: f64) -> [f32; 2] {
        let frames = self.frames();
        if frames == 0 {
            return [0.; 2];
        }
        let channels = self.channels as usize;
        let read = |p: usize, ch: usize| {
            f32::from(self.source.0.pcm[p * channels + ch.min(channels - 1)]) / 32768.
        };
        let pos = pos.clamp(0., (frames - 1) as f64);
        let a = (pos as usize).min(frames - 1);
        let b = (a + 1).min(frames - 1);
        let t = pos.fract() as f32;
        std::array::from_fn(|ch| read(a, ch) * (1. - t) + read(b, ch) * t)
    }
}
