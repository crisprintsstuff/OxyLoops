//! Stereo insert processing on the render worker. Source auditions are dry.
use oxyloops_engine::RATE;
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

pub const MAX_SLOTS: usize = 8;
type Frame = [f32; 2];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Chain {
    pub bypass: bool,
    pub slots: Vec<Insert>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Insert {
    pub bypass: bool,
    pub effect: Effect,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    Eq {
        low: i8,
        mid: i8,
        high: i8,
    },
    Compressor {
        threshold: i8,
        ratio: u8,
        attack: u16,
        release: u16,
        makeup: u8,
    },
    Reverb {
        decay: u16,
        damping: u8,
        mix: u8,
    },
    Delay {
        time: u16,
        feedback: u8,
        mix: u8,
        sync: bool,
        steps: u8,
    },
}
impl Effect {
    pub const DEFAULTS: [Self; 4] = [
        Self::Eq {
            low: 0,
            mid: 0,
            high: 0,
        },
        Self::Compressor {
            threshold: -18,
            ratio: 4,
            attack: 10,
            release: 150,
            makeup: 0,
        },
        Self::Reverb {
            decay: 1500,
            damping: 45,
            mix: 24,
        },
        Self::Delay {
            time: 320,
            feedback: 35,
            mix: 30,
            sync: true,
            steps: 3,
        },
    ];
    pub fn title(&self) -> &'static str {
        match self {
            Self::Eq { .. } => "EQ",
            Self::Compressor { .. } => "Compressor",
            Self::Reverb { .. } => "Reverb",
            Self::Delay { .. } => "Delay",
        }
    }
    fn valid(self) -> bool {
        match self {
            Self::Eq { low, mid, high } => [low, mid, high].iter().all(|v| (-18..=18).contains(v)),
            Self::Compressor {
                threshold,
                ratio,
                attack,
                release,
                makeup,
            } => {
                (-60..=0).contains(&threshold)
                    && (1..=20).contains(&ratio)
                    && (1..=100).contains(&attack)
                    && (10..=1000).contains(&release)
                    && makeup <= 18
            }
            Self::Reverb {
                decay,
                damping,
                mix,
            } => (100..=5000).contains(&decay) && damping <= 100 && mix <= 100,
            Self::Delay {
                time,
                feedback,
                mix,
                steps,
                ..
            } => {
                (1..=1500).contains(&time)
                    && feedback <= 85
                    && mix <= 100
                    && (1..=8).contains(&steps)
            }
        }
    }
}
impl Chain {
    pub fn validate(&self) -> Result<(), String> {
        if self.slots.len() > MAX_SLOTS || self.slots.iter().any(|s| !s.effect.valid()) {
            return Err("Invalid insert parameters or too many effects".into());
        }
        Ok(())
    }
    pub fn active(&self) -> bool {
        !self.bypass && self.slots.iter().any(|s| !s.bypass)
    }
    pub fn process(&self, frames: &mut [Frame], bpm: u16) {
        if self.bypass || frames.is_empty() {
            return;
        }
        for slot in self.slots.iter().filter(|s| !s.bypass) {
            match slot.effect {
                Effect::Eq { low, mid, high } => eq(frames, [low, mid, high]),
                Effect::Compressor {
                    threshold,
                    ratio,
                    attack,
                    release,
                    makeup,
                } => compress(frames, threshold, ratio, attack, release, makeup),
                Effect::Reverb {
                    decay,
                    damping,
                    mix,
                } => reverb(frames, decay, damping, mix),
                Effect::Delay {
                    time,
                    feedback,
                    mix,
                    sync,
                    steps,
                } => {
                    let length = if sync {
                        (oxyloops_engine::frames(bpm) * steps as usize + 8) / 16
                    } else {
                        millis(time)
                    };
                    delay(frames, length, feedback, mix);
                }
            }
        }
    }
}

fn db(db: f32) -> f32 {
    10f32.powf(db / 20.)
}
fn millis(ms: u16) -> usize {
    RATE * ms as usize / 1000
}

// Run the end of the previous iteration through each processor before writing
// frame zero. Short loops may need several passes for feedback to settle.
fn periodic(data: &mut [Frame], history: usize, mut step: impl FnMut(Frame) -> Frame) {
    let mut left = history;
    while left > 0 {
        let n = left % data.len();
        let n = if n == 0 { data.len() } else { n };
        for &s in &data[data.len() - n..] {
            step(s);
        }
        left -= n;
    }
    for s in data {
        *s = step(*s)
    }
}

fn eq(data: &mut [Frame], bands: [i8; 3]) {
    if bands == [0; 3] {
        return;
    }
    let [bass, body, air] = bands.map(|g| db(g as f32));
    let [a, b] = [220., 3200.].map(|hz| 1. - (-TAU * hz / RATE as f32).exp());
    let mut low = [0.; 2];
    let mut wide = [0.; 2];
    // Complementary residuals sum to the original signal at unity.
    periodic(data, 512, |x| {
        std::array::from_fn(|c| {
            low[c] += a * (x[c] - low[c]);
            wide[c] += b * (x[c] - wide[c]);
            bass * low[c] + body * (wide[c] - low[c]) + air * (x[c] - wide[c])
        })
    });
}

fn compress(data: &mut [Frame], threshold: i8, ratio: u8, attack: u16, release: u16, makeup: u8) {
    let threshold = db(threshold as f32);
    let exponent = 1. / ratio as f32 - 1.;
    let makeup = db(makeup as f32);
    let coefficient = |ms| 1. - (-1. / millis(ms) as f32).exp();
    let (attack_k, release_k) = (coefficient(attack), coefficient(release));
    let mut gain = 1.;
    periodic(data, 10 * millis(attack.max(release)), |x| {
        let peak = x[0].abs().max(x[1].abs());
        let target = if peak > threshold {
            (peak / threshold).powf(exponent)
        } else {
            1.
        };
        gain += (target - gain) * if target < gain { attack_k } else { release_k };
        x.map(|s| s * gain * makeup)
    });
}

fn delay(data: &mut [Frame], length: usize, feedback: u8, mix: u8) {
    if mix == 0 {
        return;
    }
    let wet = mix as f32 / 100.;
    let feedback = feedback as f32 / 100.;
    let mut ring = vec![[0.; 2]; length];
    let mut pos = 0;
    // Prime through echoes down to -80 dB, including delays longer than a loop.
    let repeats = if feedback == 0. {
        1
    } else {
        (0.0001_f32.ln() / feedback.ln()).ceil() as usize
    };
    periodic(data, length * repeats, |x| {
        let echo = ring[pos];
        ring[pos] = std::array::from_fn(|c| x[c] + feedback * echo[c]);
        pos = (pos + 1) % length;
        std::array::from_fn(|c| x[c] * (1. - wet) + echo[c] * wet)
    });
}

fn reverb(data: &mut [Frame], decay: u16, damping: u8, mix: u8) {
    if mix == 0 {
        return;
    }
    let wet = mix as f32 / 100.;
    let damping = damping as f32 * 0.009;
    let lengths = [1499, 1723, 1999, 2281];
    let mut lines = lengths.map(|n| vec![0f32; n]);
    let gains = lengths.map(|n| 0.001f32.powf(n as f32 / millis(decay) as f32));
    let mut pos = [0; 4];
    let mut filtered = [0.; 4];
    periodic(data, millis(decay) * 2, |x| {
        // Four unequal paths, mixed by an energy-preserving reflection.
        let taps: [f32; 4] = std::array::from_fn(|i| lines[i][pos[i]]);
        let half_sum = taps.iter().sum::<f32>() * 0.5;
        for i in 0..4 {
            filtered[i] = filtered[i] * damping + (taps[i] - half_sum) * (1. - damping);
            lines[i][pos[i]] = x[i % 2] + filtered[i] * gains[i];
            pos[i] = (pos[i] + 1) % lengths[i];
        }
        std::array::from_fn(|c| x[c] * (1. - wet) + wet * 0.5 * (taps[c] + taps[c + 2]))
    });
}
