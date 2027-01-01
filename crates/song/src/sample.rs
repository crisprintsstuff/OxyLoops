//! Short WAV sources. The source is immutable and shared by history snapshots.
use base64::{Engine, engine::general_purpose::STANDARD};
use oxyloops_engine::RATE;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{io::Cursor, sync::Arc};

#[derive(Debug, PartialEq)]
struct Audio {
    pcm: Vec<i16>,
    peaks: Vec<[f32; 2]>,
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
        let peaks = pcm
            .chunks(pcm.len().div_ceil(2048).max(1))
            .map(|chunk| {
                let lo = chunk.iter().copied().min().unwrap();
                let hi = chunk.iter().copied().max().unwrap();
                [f32::from(lo) / 32768., f32::from(hi) / 32768.]
            })
            .collect();
        Self(Arc::new(Audio { pcm, peaks }))
    }
}
impl Serialize for Source {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let bytes: Vec<_> = self.0.pcm.iter().flat_map(|x| x.to_le_bytes()).collect();
        s.serialize_str(&STANDARD.encode(bytes))
    }
}
impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let encoded = String::deserialize(d)?;
        if encoded.len() > 5_120_000 {
            return Err(D::Error::custom("Embedded audio exceeds 10 second limit"));
        }
        let bytes = STANDARD.decode(encoded).map_err(D::Error::custom)?;
        if bytes.len() % 2 != 0 {
            return Err(D::Error::custom("Incomplete PCM data"));
        }
        Ok(Self::new(
            bytes
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect(),
        ))
    }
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

fn layout(channels: u16, rate: u32, frames: usize) -> Result<(), String> {
    if !(1..=2).contains(&channels) || !(8000..=96000).contains(&rate) {
        return Err("Choose a mono or stereo WAV at 8–96 kHz".into());
    }
    if frames == 0 || frames > 10 * rate as usize {
        return Err("Choose a nonempty WAV up to 10 seconds".into());
    }
    Ok(())
}

impl Sample {
    pub fn from_wav(name: String, bytes: &[u8]) -> Result<Self, String> {
        let mut wav = hound::WavReader::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let spec = wav.spec();
        if !(1..=2).contains(&spec.channels) {
            return Err("Expected mono or stereo audio".into());
        }
        let end = wav.duration() as usize;
        layout(spec.channels, spec.sample_rate, end)?;
        let mut pcm = Vec::with_capacity(end * spec.channels as usize);
        match (spec.sample_format, spec.bits_per_sample) {
            (hound::SampleFormat::Int, bits @ (8 | 16 | 24 | 32)) => {
                for item in wav.samples::<i32>() {
                    let x = item.map_err(|e| e.to_string())?;
                    pcm.push(((x << (32 - bits)) >> 16) as i16);
                }
            }
            (hound::SampleFormat::Float, 32) => {
                for item in wav.samples::<f32>() {
                    let x = item.map_err(|e| e.to_string())?;
                    if !x.is_finite() {
                        return Err("Invalid floating-point WAV".into());
                    }
                    pcm.push((x.clamp(-1., 1.) * 32768.).round() as i16);
                }
            }
            _ => return Err("Use 8/16/24/32-bit PCM or 32-bit float WAV".into()),
        }
        let sample = Self {
            name,
            rate: spec.sample_rate,
            channels: spec.channels,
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
    pub fn validate(&self) -> Result<(), String> {
        if self.channels == 0 {
            return Err("Invalid channel count".into());
        }
        let frames = self.frames();
        layout(self.channels, self.rate, frames)?;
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
