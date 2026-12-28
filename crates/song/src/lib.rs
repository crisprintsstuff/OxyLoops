//! Device-independent song document and stereo renderer.
use oxyloops_engine::{RATE, STEPS, VOICES, frames, hit, onset};
use serde::{Deserialize, Serialize};
use std::{array, f32::consts::TAU};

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
    pub bpm: u16,
    pub swing: u8,
    pub bars: usize,
    pub lanes: [Lane; LANES],
}
impl Default for Song {
    fn default() -> Self {
        Self {
            version: 2,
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
            Some(2) => serde_json::from_value(value).map_err(|e| e.to_string())?,
            _ => return Err("Unsupported OxyLoops project version".into()),
        };
        song.validate()?;
        Ok(song)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(40..=240).contains(&self.bpm) || self.swing > 75 || !(1..=BARS).contains(&self.bars) {
            return Err("Invalid timing or song length".into());
        }
        for (index, lane) in self.lanes.iter().enumerate() {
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

    /// Short, centered one-shot for stopped keyboard and step previews.
    pub fn preview(&self, index: usize, pitch: u8) -> Vec<f32> {
        let lane = &self.lanes[index];
        if index < VOICES {
            hit(index, lane.tune, lane.decay)
        } else {
            tone(index, pitch, lane, RATE / 3)
        }
    }

    /// None plays the timeline. Some(bank) auditions that bank across every lane.
    pub fn render(&self, bank: Option<usize>) -> Vec<f32> {
        let count = if bank.is_some() { 1 } else { self.bars };
        let bar = frames(self.bpm);
        let len = bar * count;
        let mut mix = vec![0f32; len * 2];
        for (index, lane) in self.lanes.iter().enumerate() {
            if !self.audible(index) {
                continue;
            }
            let automate = bank.is_none() && lane.volume != Envelope::default();
            let pan = f32::from(lane.pan) / 100.;
            let gains = [1. - pan.max(0.), 1. + pan.min(0.)];
            // Render each distinct phrase once. Tails can cross a bar boundary.
            let mut cache: [Option<Vec<f32>>; BANKS] = Default::default();
            for b in 0..count {
                let Some(id) = bank.or(lane.clips[b]) else {
                    continue;
                };
                let notes = &lane.patterns[id];
                if notes.is_empty() {
                    continue;
                }
                let phrase = cache[id].get_or_insert_with(|| {
                    let mut samples = vec![0f32; bar];
                    let drum = (index < VOICES).then(|| hit(index, lane.tune, lane.decay));
                    for note in notes {
                        let start = onset(bar, note.step as usize, self.swing);
                        let end = onset(bar, (note.step + note.length) as usize, self.swing);
                        let synth;
                        let sound = if let Some(ref d) = drum {
                            d
                        } else {
                            synth = tone(index, note.pitch, lane, end - start);
                            &synth
                        };
                        samples.resize(samples.len().max(start + sound.len()), 0.);
                        let gain = f32::from(note.velocity) * f32::from(lane.level) / 10000.;
                        for (dst, s) in samples[start..].iter_mut().zip(sound) {
                            *dst += gain * s;
                        }
                    }
                    samples
                });
                for (i, s) in phrase.iter().enumerate() {
                    let pos = 2 * ((b * bar + i) % len);
                    let s = if automate {
                        *s * lane.volume.gain(pos / 2, bar)
                    } else {
                        *s
                    };
                    mix[pos] += s * gains[0];
                    mix[pos + 1] += s * gains[1];
                }
            }
        }
        for x in &mut mix {
            *x /= 1. + x.abs();
        }
        mix
    }
}

fn tone(index: usize, pitch: u8, lane: &Lane, length: usize) -> Vec<f32> {
    let key = if index == VOICES { 36 } else { 60 };
    let semitones = key + i32::from(pitch) + i32::from(lane.tune) - 69;
    let omega = TAU * 440. * 2f32.powf(semitones as f32 / 12.) / RATE as f32;
    let decay = 0.15 + f32::from(lane.decay) * 0.025;
    (0..length)
        .map(|i| {
            let x = omega * i as f32;
            let t = i as f32 / RATE as f32;
            let env =
                (t * 180.).min(1.) * ((length - i) as f32 / 600.).min(1.) * (-t / decay).exp();
            env * if index == VOICES {
                0.55 * x.sin() + 0.17 * (x * 2.).sin()
            } else {
                0.36 * x.sin() + 0.12 * (x * 2.002).sin() + 0.06 * (x * 3.).sin()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
