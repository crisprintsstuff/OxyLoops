//! Device-independent song document and stereo renderer.
use oxyloops_engine::{RATE, STEPS, VOICES, frames, hit, onset};
use serde::{Deserialize, Serialize};
use std::{array, f32::consts::TAU};

pub mod effects;
use effects::Chain;
pub mod realtime;
mod sample;
pub use sample::Sample;
pub const LANES: usize = 8;
pub const BARS: usize = 32;
pub const BANKS: usize = 4;
pub const NAMES: [&str; LANES] = [
    "Kick",
    "Snare",
    "Closed hat",
    "Open hat",
    "Clap",
    "Low tom",
    "Bass",
    "Keys",
];

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Note {
    pub step: u8,
    pub pitch: u8,
    pub length: u8,
    pub velocity: u8,
}
impl Note {
    pub fn covers(self, step: u8, pitch: u8) -> bool {
        self.pitch == pitch && (self.step..self.step + self.length).contains(&step)
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub start: u8,
    pub ends: [u8; BARS],
}
impl Default for Envelope {
    fn default() -> Self {
        Self {
            start: 100,
            ends: [100; BARS],
        }
    }
}
impl Envelope {
    pub fn point(&self, boundary: usize) -> u8 {
        if boundary == 0 {
            self.start
        } else {
            self.ends[boundary - 1]
        }
    }
    pub fn set(&mut self, boundary: usize, value: u8) {
        if boundary == 0 {
            self.start = value
        } else {
            self.ends[boundary - 1] = value
        }
    }
    fn gain(&self, frame: usize, bar: usize) -> f32 {
        let b = frame / bar;
        let a = f32::from(self.point(b));
        let z = f32::from(self.ends[b]);
        (a + (z - a) * (frame % bar) as f32 / bar as f32) * 0.01
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Lane {
    #[serde(default)]
    pub inserts: Chain,
    #[serde(default)]
    pub sample: Option<Sample>,
    #[serde(default)]
    pub volume: Envelope,
    pub level: u8,
    pub pan: i8,
    pub mute: bool,
    pub solo: bool,
    pub tune: i8,
    pub decay: u8,
    pub clips: [Option<usize>; BARS],
    pub patterns: [Vec<Note>; BANKS],
}
impl Default for Lane {
    fn default() -> Self {
        let mut clips = [None; BARS];
        clips[0] = Some(0);
        Self {
            inserts: Chain::default(),
            sample: None,
            volume: Envelope::default(),
            level: 80,
            pan: 0,
            mute: false,
            solo: false,
            tune: 0,
            decay: 50,
            clips,
            patterns: Default::default(),
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Song {
    version: u8,
    #[serde(default)]
    pub master_inserts: Chain,
    #[serde(default = "unity")]
    pub master: u8,
    pub bpm: u16,
    pub swing: u8,
    pub bars: usize,
    pub lanes: [Lane; LANES],
}
fn unity() -> u8 {
    100
}
impl Default for Song {
    fn default() -> Self {
        Self {
            version: 4,
            master_inserts: Chain::default(),
            master: 100,
            bpm: 120,
            swing: 0,
            bars: 1,
            lanes: array::from_fn(|_| Lane::default()),
        }
    }
}

#[derive(Deserialize)]
struct Browser {
    bpm: u16,
    swing: u8,
    tracks: [BrowserTrack; VOICES],
}
#[derive(Deserialize)]
struct BrowserTrack {
    level: u8,
    mute: bool,
    solo: bool,
    tune: i8,
    decay: u8,
    steps: [u8; STEPS],
}

impl Song {
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let song: Self = match value["version"].as_u64() {
            Some(1) => {
                let old: Browser = serde_json::from_value(value).map_err(|e| e.to_string())?;
                let mut song = Self {
                    bpm: old.bpm,
                    swing: old.swing,
                    ..Self::default()
                };
                for (lane, t) in song.lanes.iter_mut().zip(old.tracks) {
                    *lane = Lane {
                        level: t.level,
                        mute: t.mute,
                        solo: t.solo,
                        tune: t.tune,
                        decay: t.decay,
                        ..Lane::default()
                    };
                    for (step, velocity) in t.steps.into_iter().enumerate() {
                        if velocity > 0 {
                            lane.patterns[0].push(Note {
                                step: step as u8,
                                pitch: 0,
                                length: 1,
                                velocity,
                            });
                        }
                    }
                }
                song
            }
            Some(2..=4) => {
                let mut parsed: Self = serde_json::from_value(value).map_err(|e| e.to_string())?;
                if parsed.version < 4 {
                    parsed.master_inserts = Chain::default();
                    for lane in &mut parsed.lanes {
                        lane.inserts = Chain::default();
                    }
                }
                parsed.version = 4;
                parsed
            }
            _ => return Err("Unsupported OxyLoops project version".into()),
        };
        song.validate()?;
        Ok(song)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.master_inserts.validate()?;
        if self.master > 100
            || !(40..=240).contains(&self.bpm)
            || self.swing > 75
            || !(1..=BARS).contains(&self.bars)
        {
            return Err("Invalid timing or song length".into());
        }
        for (index, lane) in self.lanes.iter().enumerate() {
            lane.inserts.validate()?;
            if let Some(sample) = &lane.sample {
                sample.validate()?;
            }
            if lane.volume.start > 100
                || lane.volume.ends.iter().any(|v| *v > 100)
                || lane.level > 100
                || !(-100..=100).contains(&lane.pan)
                || !(-12..=12).contains(&lane.tune)
                || !(1..=100).contains(&lane.decay)
                || lane.clips.iter().flatten().any(|&p| p >= BANKS)
            {
                return Err(format!("Invalid settings on {}", NAMES[index]));
            }
            for phrase in &lane.patterns {
                let mut occupied = [[false; STEPS]; 24];
                for n in phrase {
                    if n.length == 0
                        || usize::from(n.step) + usize::from(n.length) > STEPS
                        || n.pitch >= 24
                        || (index < VOICES && (n.pitch != 0 || n.length != 1))
                        || !(1..=100).contains(&n.velocity)
                    {
                        return Err("Invalid note".into());
                    }
                    for step in n.step..n.step + n.length {
                        if std::mem::replace(&mut occupied[n.pitch as usize][step as usize], true) {
                            return Err("Overlapping notes on one key".into());
                        }
                    }
                }
            }
        }
        Ok(())
    }
    pub fn save(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("integer song fields serialize")
    }

    pub fn audible(&self, index: usize) -> bool {
        let l = &self.lanes[index];
        !l.mute && l.level > 0 && (l.solo || !self.lanes.iter().any(|t| t.solo))
    }

    /// Stopped audition bypasses lane and mixer settings.
    pub fn preview(&self, index: usize, pitch: u8) -> Vec<[f32; 2]> {
        let lane = &self.lanes[index];
        if let Some(source) = &lane.sample {
            return source.play(i32::from(lane.tune) + i32::from(pitch), usize::MAX);
        }
        let mono = if index < VOICES {
            hit(index, lane.tune, lane.decay)
        } else {
            tone(index, pitch, lane, RATE / 3)
        };
        mono.into_iter().map(|s| [s, s]).collect()
    }

    fn phrase(
        &self,
        index: usize,
        notes: &[Note],
        bar: usize,
        drum: Option<&[[f32; 2]]>,
    ) -> Vec<[f32; 2]> {
        let lane = &self.lanes[index];

        let mut samples = Vec::new();
        for note in notes {
            let start = onset(bar, note.step as usize, self.swing);
            let end = onset(bar, (note.step + note.length) as usize, self.swing);
            let pitched;
            let sound = if let Some(d) = drum {
                d
            } else {
                pitched = if let Some(source) = &lane.sample {
                    source.play(i32::from(lane.tune) + i32::from(note.pitch), end - start)
                } else {
                    tone(index, note.pitch, lane, end - start)
                        .into_iter()
                        .map(|s| [s, s])
                        .collect()
                };
                &pitched
            };
            samples.resize(samples.len().max(start + sound.len()), [0.; 2]);
            let gain = f32::from(note.velocity) / 100.;
            for (dst, s) in samples[start..].iter_mut().zip(sound) {
                dst[0] += gain * s[0];
                dst[1] += gain * s[1];
            }
        }
        samples
    }

    pub fn render(&self, bank: Option<usize>) -> Vec<f32> {
        self.mix(bank).samples
    }

    /// Meter windows use the same sample positions as the rendered transport.
    pub fn mix(&self, bank: Option<usize>) -> Mix {
        let count = if bank.is_some() { 1 } else { self.bars };
        let bar = frames(self.bpm);
        let len = bar * count;
        let mut mix = vec![0f32; len * 2];
        let mut meters = vec![[[0f32; 2]; LANES + 1]; len.div_ceil(WINDOW)];
        let mut buffer = vec![[0f32; 2]; bar];
        for (index, lane) in self.lanes.iter().enumerate() {
            if !self.audible(index) {
                continue;
            }
            let automate = bank.is_none() && lane.volume != Envelope::default();
            let pan = f32::from(lane.pan) / 100.;
            let gains =
                [1. - pan.max(0.), 1. + pan.min(0.)].map(|g| g * f32::from(lane.level) / 100.);
            let mut cache: [Option<Vec<[f32; 2]>>; BANKS] = Default::default();
            let mut drum = None;
            let mut spans = vec![Vec::new(); count];
            for b in 0..count {
                let Some(id) = bank.or(lane.clips[b]) else {
                    continue;
                };
                let notes = &lane.patterns[id];
                if notes.is_empty() {
                    continue;
                }
                let phrase = cache[id].get_or_insert_with(|| {
                    let one_shot = if index < VOICES {
                        Some(
                            drum.get_or_insert_with(|| self.preview(index, 0))
                                .as_slice(),
                        )
                    } else {
                        None
                    };
                    self.phrase(index, notes, bar, one_shot)
                });
                // Index phrase slices by destination bar, including tails that wrap.
                for part in 0..phrase.len().div_ceil(bar) {
                    spans[(b + part) % count].push((id, part * bar));
                }
            }
            if spans.iter().all(Vec::is_empty) {
                continue;
            }
            let sum_bar = |dst: &mut [[f32; 2]], parts: &[(usize, usize)]| {
                dst.fill([0.; 2]);
                for &(id, offset) in parts {
                    let tail = &cache[id].as_ref().unwrap()[offset..];
                    for (frame, s) in dst.iter_mut().zip(tail) {
                        frame[0] += s[0];
                        frame[1] += s[1];
                    }
                }
            };
            // Time-based inserts need the preceding loop, including quiet bars.
            // Dry lanes still use only a single scratch bar.
            let processed = lane.inserts.active().then(|| {
                let mut track = vec![[0.; 2]; len];
                for (dst, parts) in track.chunks_exact_mut(bar).zip(&spans) {
                    sum_bar(dst, parts)
                }
                lane.inserts.process(&mut track, self.bpm);
                track
            });
            for (b, parts) in spans.iter().enumerate() {
                let source = if let Some(track) = &processed {
                    &track[b * bar..(b + 1) * bar]
                } else {
                    if parts.is_empty() {
                        continue;
                    }
                    sum_bar(&mut buffer, parts);
                    &buffer[..]
                };
                let start = b * bar;
                let output = &mut mix[2 * start..2 * (start + bar)];
                let mut offset = 0;
                while offset < bar {
                    let pos = start + offset;
                    let window = pos / WINDOW;
                    let end = (offset + WINDOW - pos % WINDOW).min(bar);
                    let mut peak = meters[window][index];
                    let out = &mut output[2 * offset..2 * end];
                    for (j, (s, dst)) in source[offset..end]
                        .iter()
                        .zip(out.chunks_exact_mut(2))
                        .enumerate()
                    {
                        let level = if automate {
                            lane.volume.gain(pos + j, bar)
                        } else {
                            1.
                        };
                        for ch in 0..2 {
                            let x = s[ch] * level * gains[ch];
                            peak[ch] = peak[ch].max(x.abs());
                            dst[ch] += x;
                        }
                    }
                    meters[window][index] = peak;
                    offset = end;
                }
            }
        }
        self.master_inserts
            .process(mix.as_chunks_mut::<2>().0, self.bpm);
        let master = f32::from(self.master) * 0.01;
        for (chunk, peaks) in mix.chunks_mut(2 * WINDOW).zip(&mut meters) {
            for frame in chunk.chunks_exact_mut(2) {
                for (peak, x) in peaks[LANES].iter_mut().zip(frame) {
                    *x = master * *x / (1. + x.abs());
                    *peak = peak.max(x.abs());
                }
            }
        }
        Mix {
            samples: mix,
            meters,
        }
    }
}
pub const WINDOW: usize = 1024;
pub type Levels = [[f32; 2]; LANES + 1];
pub struct Mix {
    pub samples: Vec<f32>,
    pub meters: Vec<Levels>,
}

pub(crate) fn tone_params(index: usize, pitch: u8, lane: &Lane) -> (f32, f32) {
    let key = if index == VOICES { 36 } else { 60 };
    let semitones = key + i32::from(pitch) + i32::from(lane.tune) - 69;
    let omega = TAU * 440. * 2f32.powf(semitones as f32 / 12.) / RATE as f32;
    let decay = 0.15 + f32::from(lane.decay) * 0.025;
    (omega, decay)
}

#[inline]
pub(crate) fn tone_sample(is_bass: bool, i: usize, length: usize, omega: f32, decay: f32) -> f32 {
    let x = omega * i as f32;
    let t = i as f32 / RATE as f32;
    let env = (t * 180.).min(1.) * ((length - i) as f32 / 600.).min(1.) * (-t / decay).exp();
    env * if is_bass {
        0.55 * x.sin() + 0.17 * (x * 2.).sin()
    } else {
        0.36 * x.sin() + 0.12 * (x * 2.002).sin() + 0.06 * (x * 3.).sin()
    }
}

fn tone(index: usize, pitch: u8, lane: &Lane, length: usize) -> Vec<f32> {
    let (omega, decay) = tone_params(index, pitch, lane);
    let is_bass = index == VOICES;
    (0..length)
        .map(|i| tone_sample(is_bass, i, length, omega, decay))
        .collect()
}

#[cfg(test)]
mod tests;
