//! Stereo insert processing on the render worker. Source auditions are dry.
//!
//! References:
//! - Audio EQ biquad coefficients: Robert Bristow-Johnson (2005),
//!   *Cookbook formulae for audio EQ biquad filter coefficients*.
//! - Linear trapezoidal 2-pole State-Variable Filter (SVF): Andrew Simper
//!   (2013), *Linear Trapezoidal Integrated State Variable Filter*, Cytomic.

use crate::synth::FilterMode;
use oxyloops_engine::RATE;
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

pub const MAX_SLOTS: usize = 8;
pub const MAX_DELAY_FRAMES: usize = 144_000;
const REVERB_LENGTHS: [usize; 4] = [1499, 1723, 1999, 2281];
type Frame = [f32; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    Eq,
    ParametricEq,
    Compressor,
    Saturator,
    Filter,
    Reverb,
    Delay,
    Plugin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BandKind {
    LowCut,
    LowShelf,
    Peak,
    HighShelf,
    HighCut,
}

impl BandKind {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::LowCut, "Low cut"),
        (Self::LowShelf, "Low shelf"),
        (Self::Peak, "Peak"),
        (Self::HighShelf, "High shelf"),
        (Self::HighCut, "High cut"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EqBand {
    pub enabled: bool,
    pub kind: BandKind,
    pub freq: u16,
    pub gain_db: i8,
    pub q_x10: u8,
}

impl EqBand {
    pub const DEFAULT_SEVEN: [Self; 7] = [
        Self {
            enabled: false,
            kind: BandKind::LowCut,
            freq: 35,
            gain_db: 0,
            q_x10: 7,
        },
        Self {
            enabled: true,
            kind: BandKind::LowShelf,
            freq: 90,
            gain_db: 0,
            q_x10: 7,
        },
        Self {
            enabled: true,
            kind: BandKind::Peak,
            freq: 250,
            gain_db: 0,
            q_x10: 12,
        },
        Self {
            enabled: true,
            kind: BandKind::Peak,
            freq: 800,
            gain_db: 0,
            q_x10: 12,
        },
        Self {
            enabled: true,
            kind: BandKind::Peak,
            freq: 2500,
            gain_db: 0,
            q_x10: 12,
        },
        Self {
            enabled: true,
            kind: BandKind::Peak,
            freq: 6000,
            gain_db: 0,
            q_x10: 12,
        },
        Self {
            enabled: true,
            kind: BandKind::HighShelf,
            freq: 11000,
            gain_db: 0,
            q_x10: 7,
        },
    ];

    fn valid(self) -> bool {
        (20..=20_000).contains(&self.freq)
            && (-18..=18).contains(&self.gain_db)
            && (5..=100).contains(&self.q_x10)
    }
}

#[derive(Clone, Copy, Debug)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl BiquadCoeffs {
    const IDENTITY: Self = Self {
        b0: 1.,
        b1: 0.,
        b2: 0.,
        a1: 0.,
        a2: 0.,
    };
}

fn rbj_coeffs(band: EqBand) -> BiquadCoeffs {
    if !band.enabled {
        return BiquadCoeffs::IDENTITY;
    }
    let freq = f64::from(band.freq.clamp(20, 20_000));
    let q = (f64::from(band.q_x10.clamp(5, 100)) * 0.1).max(0.5);
    let gain_db = f64::from(band.gain_db.clamp(-18, 18));
    let w0 = std::f64::consts::TAU * freq / RATE as f64;
    let cos_w0 = w0.cos();
    let sin_w0 = w0.sin();
    let alpha = sin_w0 / (2. * q);
    let a = 10f64.powf(gain_db / 40.);

    let (b0, b1, b2, a0, a1, a2) = match band.kind {
        BandKind::LowCut => {
            let b1 = -(1. + cos_w0);
            let b0 = (1. + cos_w0) * 0.5;
            (b0, b1, b0, 1. + alpha, -2. * cos_w0, 1. - alpha)
        }
        BandKind::HighCut => {
            let b1 = 1. - cos_w0;
            let b0 = b1 * 0.5;
            (b0, b1, b0, 1. + alpha, -2. * cos_w0, 1. - alpha)
        }
        BandKind::Peak => {
            if band.gain_db == 0 {
                return BiquadCoeffs::IDENTITY;
            }
            (
                1. + alpha * a,
                -2. * cos_w0,
                1. - alpha * a,
                1. + alpha / a,
                -2. * cos_w0,
                1. - alpha / a,
            )
        }
        BandKind::LowShelf => {
            if band.gain_db == 0 {
                return BiquadCoeffs::IDENTITY;
            }
            let two_sqrt_a_alpha = 2. * a.sqrt() * alpha;
            (
                a * ((a + 1.) - (a - 1.) * cos_w0 + two_sqrt_a_alpha),
                2. * a * ((a - 1.) - (a + 1.) * cos_w0),
                a * ((a + 1.) - (a - 1.) * cos_w0 - two_sqrt_a_alpha),
                (a + 1.) + (a - 1.) * cos_w0 + two_sqrt_a_alpha,
                -2. * ((a - 1.) + (a + 1.) * cos_w0),
                (a + 1.) + (a - 1.) * cos_w0 - two_sqrt_a_alpha,
            )
        }
        BandKind::HighShelf => {
            if band.gain_db == 0 {
                return BiquadCoeffs::IDENTITY;
            }
            let two_sqrt_a_alpha = 2. * a.sqrt() * alpha;
            (
                a * ((a + 1.) + (a - 1.) * cos_w0 + two_sqrt_a_alpha),
                -2. * a * ((a - 1.) + (a + 1.) * cos_w0),
                a * ((a + 1.) + (a - 1.) * cos_w0 - two_sqrt_a_alpha),
                (a + 1.) - (a - 1.) * cos_w0 + two_sqrt_a_alpha,
                2. * ((a - 1.) - (a + 1.) * cos_w0),
                (a + 1.) - (a - 1.) * cos_w0 - two_sqrt_a_alpha,
            )
        }
    };

    let inv_a0 = 1. / a0;
    BiquadCoeffs {
        b0: b0 * inv_a0,
        b1: b1 * inv_a0,
        b2: b2 * inv_a0,
        a1: a1 * inv_a0,
        a2: a2 * inv_a0,
    }
}

/// Evaluate exact composite digital magnitude response in dB for the 7-band EQ plot.
pub fn parametric_eq_response_db(bands: &[EqBand; 7], freq_hz: f32) -> f32 {
    let w = std::f64::consts::TAU * f64::from(freq_hz.clamp(20., 22_000.)) / RATE as f64;
    let c1 = w.cos();
    let s1 = -w.sin();
    let c2 = (2. * w).cos();
    let s2 = -(2. * w).sin();
    let mut mag_sq = 1.0f64;
    for &band in bands {
        if !band.enabled {
            continue;
        }
        let k = rbj_coeffs(band);
        let nr = k.b0 + k.b1 * c1 + k.b2 * c2;
        let ni = k.b1 * s1 + k.b2 * s2;
        let dr = 1. + k.a1 * c1 + k.a2 * c2;
        let di = k.a1 * s1 + k.a2 * s2;
        let num = nr * nr + ni * ni;
        let den = (dr * dr + di * di).max(1e-18);
        mag_sq *= num / den;
    }
    (10. * mag_sq.max(1e-12).log10()) as f32
}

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    Eq {
        low: i8,
        mid: i8,
        high: i8,
    },
    ParametricEq {
        bands: [EqBand; 7],
    },
    Compressor {
        threshold: i8,
        ratio: u8,
        attack: u16,
        release: u16,
        makeup: u8,
        #[serde(default)]
        sidechain: bool,
    },
    Saturator {
        drive: u8,
        tone: i8,
        output: i8,
        mix: u8,
    },
    Filter {
        mode: FilterMode,
        cutoff: u16,
        resonance: u8,
        drive: u8,
        mix: u8,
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
    Plugin(crate::plugin::PluginSpec),
}

impl Effect {
    pub fn defaults() -> [Self; 7] {
        [
            Self::Eq {
                low: 0,
                mid: 0,
                high: 0,
            },
            Self::ParametricEq {
                bands: EqBand::DEFAULT_SEVEN,
            },
            Self::Compressor {
                threshold: -18,
                ratio: 4,
                attack: 10,
                release: 150,
                makeup: 0,
                sidechain: false,
            },
            Self::Saturator {
                drive: 30,
                tone: 0,
                output: 0,
                mix: 100,
            },
            Self::Filter {
                mode: FilterMode::LowPass,
                cutoff: 2400,
                resonance: 20,
                drive: 10,
                mix: 100,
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
        ]
    }

    pub fn kind(&self) -> EffectKind {
        match self {
            Self::Eq { .. } => EffectKind::Eq,
            Self::ParametricEq { .. } => EffectKind::ParametricEq,
            Self::Compressor { .. } => EffectKind::Compressor,
            Self::Saturator { .. } => EffectKind::Saturator,
            Self::Filter { .. } => EffectKind::Filter,
            Self::Reverb { .. } => EffectKind::Reverb,
            Self::Delay { .. } => EffectKind::Delay,
            Self::Plugin(_) => EffectKind::Plugin,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Eq { .. } => "3-Band EQ",
            Self::ParametricEq { .. } => "Parametric EQ",
            Self::Compressor { .. } => "Compressor",
            Self::Saturator { .. } => "Saturator",
            Self::Filter { .. } => "Filter",
            Self::Reverb { .. } => "Reverb",
            Self::Delay { .. } => "Delay",
            Self::Plugin(_) => "Plugin FX",
        }
    }

    pub fn display_title(&self) -> String {
        match self {
            Self::Plugin(spec) => spec.name.clone(),
            _ => self.title().to_string(),
        }
    }

    pub fn short_title(&self) -> &'static str {
        match self {
            Self::Eq { .. } => "3-EQ",
            Self::ParametricEq { .. } => "PEQ",
            Self::Compressor { .. } => "Comp",
            Self::Saturator { .. } => "Sat",
            Self::Filter { .. } => "Filter",
            Self::Reverb { .. } => "Reverb",
            Self::Delay { .. } => "Delay",
            Self::Plugin(_) => "PLG",
        }
    }

    pub fn short_label(&self) -> String {
        match self {
            Self::Plugin(spec) => spec.name.chars().take(10).collect(),
            _ => self.short_title().to_string(),
        }
    }

    fn valid(&self) -> bool {
        match *self {
            Self::Eq { low, mid, high } => [low, mid, high].iter().all(|v| (-18..=18).contains(v)),
            Self::ParametricEq { bands } => bands.iter().all(|b| b.valid()),
            Self::Compressor {
                threshold,
                ratio,
                attack,
                release,
                makeup,
                ..
            } => {
                (-60..=0).contains(&threshold)
                    && (1..=20).contains(&ratio)
                    && (1..=100).contains(&attack)
                    && (10..=1000).contains(&release)
                    && makeup <= 18
            }
            Self::Saturator {
                drive,
                tone,
                output,
                mix,
            } => {
                drive <= 100
                    && (-100..=100).contains(&tone)
                    && (-12..=12).contains(&output)
                    && mix <= 100
            }
            Self::Filter {
                cutoff,
                resonance,
                drive,
                mix,
                ..
            } => (40..=18_500).contains(&cutoff) && resonance <= 90 && drive <= 100 && mix <= 100,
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
            Self::Plugin(ref spec) => spec.validate().is_ok(),
        }
    }
}

pub fn automatable_params(effect: &Effect) -> &'static [(u8, &'static str)] {
    match effect {
        Effect::Eq { .. } => &[(0, "Low"), (1, "Mid"), (2, "High")],
        Effect::ParametricEq { .. } => &[
            (0, "Band 1 Gain"),
            (1, "Band 2 Gain"),
            (2, "Band 3 Gain"),
            (3, "Band 4 Gain"),
            (4, "Band 5 Gain"),
            (5, "Band 6 Gain"),
            (6, "Band 7 Gain"),
        ],
        Effect::Compressor { .. } => &[(0, "Threshold"), (1, "Makeup")],
        Effect::Saturator { .. } => &[(0, "Drive"), (1, "Tone"), (2, "Wet")],
        Effect::Filter { .. } => &[(0, "Cutoff"), (1, "Resonance"), (2, "Wet")],
        Effect::Reverb { .. } => &[(0, "Wet"), (1, "Damping")],
        Effect::Delay { .. } => &[(0, "Wet"), (1, "Feedback")],
        Effect::Plugin(_) => &[],
    }
}

pub fn apply_param_override(effect: &mut Effect, param: u8, norm: f32) {
    let n = norm.clamp(0., 1.);
    match effect {
        Effect::Eq { low, mid, high } => {
            let db_val = ((n * 36.) - 18.).round().clamp(-18., 18.) as i8;
            match param {
                0 => *low = db_val,
                1 => *mid = db_val,
                2 => *high = db_val,
                _ => {}
            }
        }
        Effect::ParametricEq { bands } => {
            if let Some(band) = bands.get_mut(usize::from(param)) {
                band.gain_db = ((n * 36.) - 18.).round().clamp(-18., 18.) as i8;
            }
        }
        Effect::Compressor {
            threshold, makeup, ..
        } => match param {
            0 => *threshold = ((n * 60.) - 60.).round().clamp(-60., 0.) as i8,
            1 => *makeup = (n * 18.).round().clamp(0., 18.) as u8,
            _ => {}
        },
        Effect::Saturator {
            drive, tone, mix, ..
        } => match param {
            0 => *drive = (n * 100.).round().clamp(0., 100.) as u8,
            1 => *tone = ((n * 200.) - 100.).round().clamp(-100., 100.) as i8,
            2 => *mix = (n * 100.).round().clamp(0., 100.) as u8,
            _ => {}
        },
        Effect::Filter {
            cutoff,
            resonance,
            mix,
            ..
        } => match param {
            0 => {
                let hz = 40. * (18_500f32 / 40.).powf(n);
                *cutoff = hz.round().clamp(40., 18_500.) as u16;
            }
            1 => *resonance = (n * 90.).round().clamp(0., 90.) as u8,
            2 => *mix = (n * 100.).round().clamp(0., 100.) as u8,
            _ => {}
        },
        Effect::Reverb { damping, mix, .. } => match param {
            0 => *mix = (n * 100.).round().clamp(0., 100.) as u8,
            1 => *damping = (n * 100.).round().clamp(0., 100.) as u8,
            _ => {}
        },
        Effect::Delay { feedback, mix, .. } => match param {
            0 => *mix = (n * 100.).round().clamp(0., 100.) as u8,
            1 => *feedback = (n * 85.).round().clamp(0., 85.) as u8,
            _ => {}
        },
        Effect::Plugin(_) => {}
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
    pub fn has_sidechain(&self) -> bool {
        !self.bypass
            && self.slots.iter().any(|s| {
                !s.bypass
                    && matches!(
                        s.effect,
                        Effect::Compressor {
                            sidechain: true,
                            ..
                        }
                    )
            })
    }
    pub fn kinds(&self) -> [Option<EffectKind>; MAX_SLOTS] {
        let mut out = [None; MAX_SLOTS];
        for (dst, slot) in out.iter_mut().zip(&self.slots) {
            *dst = Some(slot.effect.kind());
        }
        out
    }
    pub fn process(&self, frames: &mut [Frame], bpm: u16) {
        self.process_with_sidechain(frames, None, bpm);
    }
    pub fn process_with_sidechain(
        &self,
        frames: &mut [Frame],
        sidechain: Option<&[Frame]>,
        bpm: u16,
    ) {
        if self.bypass || frames.is_empty() {
            return;
        }
        for slot in self.slots.iter().filter(|s| !s.bypass) {
            match &slot.effect {
                Effect::Eq { low, mid, high } => eq(frames, [*low, *mid, *high]),
                Effect::ParametricEq { bands } => parametric_eq(frames, bands),
                Effect::Compressor {
                    threshold,
                    ratio,
                    attack,
                    release,
                    makeup,
                    sidechain: use_sc,
                } => compress(
                    frames,
                    if *use_sc { sidechain } else { None },
                    *threshold,
                    *ratio,
                    *attack,
                    *release,
                    *makeup,
                ),
                Effect::Saturator {
                    drive,
                    tone,
                    output,
                    mix,
                } => saturate(frames, *drive, *tone, *output, *mix),
                Effect::Filter {
                    mode,
                    cutoff,
                    resonance,
                    drive,
                    mix,
                } => insert_filter(frames, *mode, *cutoff, *resonance, *drive, *mix),
                Effect::Reverb {
                    decay,
                    damping,
                    mix,
                } => reverb(frames, *decay, *damping, *mix),
                Effect::Delay {
                    time,
                    feedback,
                    mix,
                    sync,
                    steps,
                } => {
                    let length = delay_frames(bpm, *time, *sync, *steps);
                    delay(frames, length, *feedback, *mix);
                }
                Effect::Plugin(_) => {
                    // Offline plugin processing runs through process_with_plugins in Song::mix_inner.
                }
            }
        }
    }
}

pub fn delay_frames(bpm: u16, time: u16, sync: bool, steps: u8) -> usize {
    if sync {
        (oxyloops_engine::frames(bpm) * steps as usize + 8) / 16
    } else {
        millis(time)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EqState {
    low: [f32; 2],
    wide: [f32; 2],
}
impl EqState {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    #[inline]
    pub fn process_with(&mut self, x: Frame, gains: [f32; 3], coeffs: [f32; 2]) -> Frame {
        let [bass, body, air] = gains;
        let [a, b] = coeffs;
        // Complementary residuals sum to the original signal at unity.
        std::array::from_fn(|c| {
            self.low[c] += a * (x[c] - self.low[c]);
            self.wide[c] += b * (x[c] - self.wide[c]);
            bass * self.low[c] + body * (self.wide[c] - self.low[c]) + air * (x[c] - self.wide[c])
        })
    }
    pub fn process_block(&mut self, data: &mut [Frame], bands: [i8; 3]) {
        if bands == [0; 3] {
            return;
        }
        let gains = bands.map(|g| db(g as f32));
        let coeffs = [220., 3200.].map(|hz| 1. - (-TAU * hz / RATE as f32).exp());
        for x in data {
            *x = self.process_with(*x, gains, coeffs);
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ParametricEqState {
    z1: [[f32; 2]; 7],
    z2: [[f32; 2]; 7],
}
impl ParametricEqState {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    #[inline]
    fn step_band(&mut self, b: usize, x: Frame, k: BiquadCoeffs) -> Frame {
        let b0 = k.b0 as f32;
        let b1 = k.b1 as f32;
        let b2 = k.b2 as f32;
        let a1 = k.a1 as f32;
        let a2 = k.a2 as f32;
        std::array::from_fn(|c| {
            let input = x[c];
            let y = b0 * input + self.z1[b][c];
            self.z1[b][c] = b1 * input - a1 * y + self.z2[b][c];
            self.z2[b][c] = b2 * input - a2 * y;
            y
        })
    }
    pub fn process_block(&mut self, data: &mut [Frame], bands: &[EqBand; 7]) {
        let coeffs: [Option<BiquadCoeffs>; 7] = std::array::from_fn(|i| {
            let band = bands[i];
            let active = band.enabled
                && (matches!(band.kind, BandKind::LowCut | BandKind::HighCut) || band.gain_db != 0);
            active.then(|| rbj_coeffs(band))
        });
        if coeffs.iter().all(Option::is_none) {
            return;
        }
        for frame in data {
            let mut x = *frame;
            for (i, coeff) in coeffs.iter().enumerate() {
                if let Some(k) = *coeff {
                    x = self.step_band(i, x, k);
                }
            }
            *frame = x;
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SaturatorState {
    lp: [f32; 2],
}
impl SaturatorState {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn process_with(
        &mut self,
        x: Frame,
        gain_in: f32,
        norm: f32,
        tone: f32,
        out_gain: f32,
        wet: f32,
        lp_coeff: f32,
    ) -> Frame {
        std::array::from_fn(|c| {
            let dry = x[c];
            let shaped = (dry * gain_in).tanh() * norm;
            self.lp[c] += lp_coeff * (shaped - self.lp[c]);
            let low = self.lp[c];
            let high = shaped - low;
            let tilted = low * (1. - tone * 0.45) + high * (1. + tone * 0.65);
            let w = tilted * out_gain;
            dry * (1. - wet) + w * wet
        })
    }
    pub fn process_block(&mut self, data: &mut [Frame], drive: u8, tone: i8, output: i8, mix: u8) {
        if mix == 0 {
            return;
        }
        let gain_in = 1. + f32::from(drive.min(100)) * 0.08;
        let norm = 1. / gain_in.tanh().max(1e-4);
        let t = f32::from(tone.clamp(-100, 100)) * 0.01;
        let out_gain = db(f32::from(output.clamp(-12, 12)));
        let wet = f32::from(mix.min(100)) * 0.01;
        let lp_coeff = 1. - (-TAU * 1200. / RATE as f32).exp();
        for x in data {
            *x = self.process_with(*x, gain_in, norm, t, out_gain, wet, lp_coeff);
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct InsertFilterState {
    ic1: [f32; 2],
    ic2: [f32; 2],
}
impl InsertFilterState {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn process_block(
        &mut self,
        data: &mut [Frame],
        mode: FilterMode,
        cutoff: u16,
        resonance: u8,
        drive: u8,
        mix: u8,
    ) {
        if mode == FilterMode::Off || mix == 0 {
            return;
        }
        let hz = f32::from(cutoff.clamp(40, 18_500));
        let g = (PI * hz / RATE as f32).tan();
        let k = (2. - 1.9 * f32::from(resonance.min(90)) * 0.01).max(0.25);
        let a1 = 1. / (1. + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let pre = 1. + f32::from(drive.min(100)) * 0.03;
        let inv_norm = 1. / pre.tanh().max(1e-4);
        let wet = f32::from(mix.min(100)) * 0.01;
        for frame in data {
            for (c, sample) in frame.iter_mut().enumerate() {
                let dry = *sample;
                let v0 = if drive > 0 {
                    (dry * pre).tanh() * inv_norm
                } else {
                    dry
                };
                let v3 = v0 - self.ic2[c];
                let v1 = a1 * self.ic1[c] + a2 * v3;
                let v2 = self.ic2[c] + a2 * self.ic1[c] + a3 * v3;
                self.ic1[c] = 2. * v1 - self.ic1[c];
                self.ic2[c] = 2. * v2 - self.ic2[c];
                let w = match mode {
                    FilterMode::Off => v0,
                    FilterMode::LowPass => v2,
                    FilterMode::BandPass => v1,
                    FilterMode::HighPass => v0 - k * v1 - v2,
                };
                *sample = dry * (1. - wet) + w * wet;
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CompressorState {
    gain: f32,
}
impl Default for CompressorState {
    fn default() -> Self {
        Self { gain: 1. }
    }
}
impl CompressorState {
    pub fn clear(&mut self) {
        self.gain = 1.;
    }
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn process_with_key(
        &mut self,
        x: Frame,
        key: Frame,
        threshold: f32,
        exponent: f32,
        attack_k: f32,
        release_k: f32,
        makeup: f32,
    ) -> Frame {
        let peak = key[0].abs().max(key[1].abs());
        let target = if peak > threshold {
            (peak / threshold).powf(exponent)
        } else {
            1.
        };
        self.gain += (target - self.gain)
            * if target < self.gain {
                attack_k
            } else {
                release_k
            };
        x.map(|s| s * self.gain * makeup)
    }
    #[inline]
    pub fn process_with(
        &mut self,
        x: Frame,
        threshold: f32,
        exponent: f32,
        attack_k: f32,
        release_k: f32,
        makeup: f32,
    ) -> Frame {
        self.process_with_key(x, x, threshold, exponent, attack_k, release_k, makeup)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn process_block_with_key(
        &mut self,
        data: &mut [Frame],
        key: Option<&[Frame]>,
        threshold: i8,
        ratio: u8,
        attack: u16,
        release: u16,
        makeup: u8,
    ) {
        let threshold = db(threshold as f32);
        let exponent = 1. / ratio as f32 - 1.;
        let makeup = db(makeup as f32);
        let coefficient = |ms| 1. - (-1. / millis(ms).max(1) as f32).exp();
        let (attack_k, release_k) = (coefficient(attack), coefficient(release));
        if let Some(sc) = key {
            for (x, &k) in data.iter_mut().zip(sc.iter()) {
                *x = self.process_with_key(*x, k, threshold, exponent, attack_k, release_k, makeup);
            }
        } else {
            for x in data {
                *x = self.process_with(*x, threshold, exponent, attack_k, release_k, makeup);
            }
        }
    }
    pub fn process_block(
        &mut self,
        data: &mut [Frame],
        threshold: i8,
        ratio: u8,
        attack: u16,
        release: u16,
        makeup: u8,
    ) {
        self.process_block_with_key(data, None, threshold, ratio, attack, release, makeup);
    }
}

pub struct DelayState {
    ring: Vec<Frame>,
    pos: usize,
}
impl DelayState {
    pub fn new(cap: usize) -> Self {
        Self {
            ring: vec![[0.; 2]; cap.max(1)],
            pos: 0,
        }
    }
    pub fn new_live() -> Self {
        Self::new(MAX_DELAY_FRAMES)
    }
    pub fn clear(&mut self) {
        self.ring.fill([0.; 2]);
        self.pos = 0;
    }
    #[inline]
    pub fn process_with(&mut self, x: Frame, length: usize, feedback: f32, wet: f32) -> Frame {
        let cap = self.ring.len();
        let len = length.clamp(1, cap);
        let read = (self.pos + cap - len) % cap;
        let echo = self.ring[read];
        self.ring[self.pos] = std::array::from_fn(|c| x[c] + feedback * echo[c]);
        self.pos = (self.pos + 1) % cap;
        std::array::from_fn(|c| x[c] * (1. - wet) + echo[c] * wet)
    }
    pub fn process_block(&mut self, data: &mut [Frame], length: usize, feedback: u8, mix: u8) {
        if mix == 0 {
            return;
        }
        let wet = mix as f32 / 100.;
        let feedback = feedback as f32 / 100.;
        for x in data {
            *x = self.process_with(*x, length, feedback, wet);
        }
    }
}

pub struct ReverbState {
    lines: [Vec<f32>; 4],
    pos: [usize; 4],
    filtered: [f32; 4],
}
impl Default for ReverbState {
    fn default() -> Self {
        Self::new()
    }
}
impl ReverbState {
    pub fn new() -> Self {
        Self {
            lines: REVERB_LENGTHS.map(|n| vec![0f32; n]),
            pos: [0; 4],
            filtered: [0.; 4],
        }
    }
    pub fn clear(&mut self) {
        for line in &mut self.lines {
            line.fill(0.);
        }
        self.pos = [0; 4];
        self.filtered = [0.; 4];
    }
    #[inline]
    pub fn process_with(&mut self, x: Frame, gains: [f32; 4], damping: f32, wet: f32) -> Frame {
        // Four unequal paths, mixed by an energy-preserving reflection.
        let taps: [f32; 4] = std::array::from_fn(|i| self.lines[i][self.pos[i]]);
        let half_sum = taps.iter().sum::<f32>() * 0.5;
        for i in 0..4 {
            self.filtered[i] = self.filtered[i] * damping + (taps[i] - half_sum) * (1. - damping);
            self.lines[i][self.pos[i]] = x[i % 2] + self.filtered[i] * gains[i];
            self.pos[i] = (self.pos[i] + 1) % REVERB_LENGTHS[i];
        }
        std::array::from_fn(|c| x[c] * (1. - wet) + wet * 0.5 * (taps[c] + taps[c + 2]))
    }
    pub fn process_block(&mut self, data: &mut [Frame], decay: u16, damping: u8, mix: u8) {
        if mix == 0 {
            return;
        }
        let wet = mix as f32 / 100.;
        let damping = damping as f32 * 0.009;
        let gains = REVERB_LENGTHS.map(|n| 0.001f32.powf(n as f32 / millis(decay).max(1) as f32));
        for x in data {
            *x = self.process_with(*x, gains, damping, wet);
        }
    }
}

/// Persistent per-slot insert state for allocation-free live block rendering.
pub struct ChainState {
    kinds: [Option<EffectKind>; MAX_SLOTS],
    eq: [EqState; MAX_SLOTS],
    peq: [ParametricEqState; MAX_SLOTS],
    comp: [CompressorState; MAX_SLOTS],
    sat: [SaturatorState; MAX_SLOTS],
    flt: [InsertFilterState; MAX_SLOTS],
    reverbs: [Option<ReverbState>; MAX_SLOTS],
    delays: [Option<DelayState>; MAX_SLOTS],
}
impl Default for ChainState {
    fn default() -> Self {
        Self {
            kinds: [None; MAX_SLOTS],
            eq: [EqState::default(); MAX_SLOTS],
            peq: [ParametricEqState::default(); MAX_SLOTS],
            comp: [CompressorState::default(); MAX_SLOTS],
            sat: [SaturatorState::default(); MAX_SLOTS],
            flt: [InsertFilterState::default(); MAX_SLOTS],
            reverbs: std::array::from_fn(|_| None),
            delays: std::array::from_fn(|_| None),
        }
    }
}
impl ChainState {
    pub fn from_chain(chain: &Chain) -> Self {
        let mut state = Self::default();
        for (i, slot) in chain.slots.iter().enumerate().take(MAX_SLOTS) {
            let kind = slot.effect.kind();
            state.kinds[i] = Some(kind);
            match kind {
                EffectKind::Reverb => state.reverbs[i] = Some(ReverbState::new()),
                EffectKind::Delay => state.delays[i] = Some(DelayState::new_live()),
                EffectKind::Eq
                | EffectKind::ParametricEq
                | EffectKind::Compressor
                | EffectKind::Saturator
                | EffectKind::Filter
                | EffectKind::Plugin => {}
            }
        }
        state
    }

    pub fn kinds(&self) -> [Option<EffectKind>; MAX_SLOTS] {
        self.kinds
    }

    /// Reconcile slot states with `chain`, preserving active tails when a slot's
    /// effect kind is unchanged. Pre-allocated states are pulled from `new_*` and
    /// retired states are pushed to pre-reserved `trash_*` to avoid heap traffic.
    pub fn sync(
        &mut self,
        chain: &Chain,
        new_delays: &mut Vec<DelayState>,
        trash_delays: &mut Vec<DelayState>,
        new_reverbs: &mut Vec<ReverbState>,
        trash_reverbs: &mut Vec<ReverbState>,
    ) {
        let next = chain.kinds();
        for (i, &target) in next.iter().enumerate() {
            if self.kinds[i] == target {
                continue;
            }
            if let Some(old) = self.delays[i].take() {
                trash_delays.push(old);
            }
            if let Some(old) = self.reverbs[i].take() {
                trash_reverbs.push(old);
            }
            self.eq[i].clear();
            self.peq[i].clear();
            self.comp[i].clear();
            self.sat[i].clear();
            self.flt[i].clear();
            match target {
                Some(EffectKind::Delay) => self.delays[i] = new_delays.pop(),
                Some(EffectKind::Reverb) => self.reverbs[i] = new_reverbs.pop(),
                _ => {}
            }
            self.kinds[i] = target;
        }
    }

    pub fn clear_tails(&mut self) {
        for eq in &mut self.eq {
            eq.clear();
        }
        for peq in &mut self.peq {
            peq.clear();
        }
        for comp in &mut self.comp {
            comp.clear();
        }
        for sat in &mut self.sat {
            sat.clear();
        }
        for flt in &mut self.flt {
            flt.clear();
        }
        for rev in self.reverbs.iter_mut().flatten() {
            rev.clear();
        }
        for del in self.delays.iter_mut().flatten() {
            del.clear();
        }
    }

    pub fn process_block(&mut self, chain: &Chain, bpm: u16, frames: &mut [Frame]) {
        self.process_block_ex(chain, bpm, frames, None, &[]);
    }

    pub fn process_block_ex(
        &mut self,
        chain: &Chain,
        bpm: u16,
        frames: &mut [Frame],
        sidechain: Option<&[Frame]>,
        slot_overrides: &[(usize, u8, f32)],
    ) {
        self.process_block_with_plugins(
            chain,
            bpm,
            frames,
            sidechain,
            slot_overrides,
            |_, _, _| {},
        );
    }

    pub fn process_block_with_plugins(
        &mut self,
        chain: &Chain,
        bpm: u16,
        frames: &mut [Frame],
        sidechain: Option<&[Frame]>,
        slot_overrides: &[(usize, u8, f32)],
        mut plugin_cb: impl FnMut(usize, &crate::plugin::PluginSpec, &mut [Frame]),
    ) {
        if chain.bypass || frames.is_empty() {
            return;
        }
        for (i, slot) in chain.slots.iter().enumerate().take(MAX_SLOTS) {
            if slot.bypass {
                continue;
            }
            match &slot.effect {
                Effect::Eq { low, mid, high } => {
                    let (mut low, mut mid, mut high) = (*low, *mid, *high);
                    for &(s_idx, param, val) in slot_overrides {
                        if s_idx == i {
                            let db_val =
                                ((val.clamp(0., 1.) * 36.) - 18.).round().clamp(-18., 18.) as i8;
                            match param {
                                0 => low = db_val,
                                1 => mid = db_val,
                                2 => high = db_val,
                                _ => {}
                            }
                        }
                    }
                    self.eq[i].process_block(frames, [low, mid, high]);
                }
                Effect::ParametricEq { bands } => {
                    let mut bands = *bands;
                    for &(s_idx, param, val) in slot_overrides {
                        if s_idx == i
                            && let Some(band) = bands.get_mut(usize::from(param))
                        {
                            band.gain_db =
                                ((val.clamp(0., 1.) * 36.) - 18.).round().clamp(-18., 18.) as i8;
                        }
                    }
                    self.peq[i].process_block(frames, &bands);
                }
                Effect::Compressor {
                    threshold,
                    ratio,
                    attack,
                    release,
                    makeup,
                    sidechain: use_sc,
                } => {
                    let (mut threshold, mut makeup) = (*threshold, *makeup);
                    for &(s_idx, param, val) in slot_overrides {
                        if s_idx == i {
                            let n = val.clamp(0., 1.);
                            match param {
                                0 => threshold = ((n * 60.) - 60.).round().clamp(-60., 0.) as i8,
                                1 => makeup = (n * 18.).round().clamp(0., 18.) as u8,
                                _ => {}
                            }
                        }
                    }
                    let key = if *use_sc { sidechain } else { None };
                    self.comp[i].process_block_with_key(
                        frames, key, threshold, *ratio, *attack, *release, makeup,
                    );
                }
                Effect::Saturator {
                    drive,
                    tone,
                    output,
                    mix,
                } => {
                    let (mut drive, mut tone, mut mix) = (*drive, *tone, *mix);
                    for &(s_idx, param, val) in slot_overrides {
                        if s_idx == i {
                            let n = val.clamp(0., 1.);
                            match param {
                                0 => drive = (n * 100.).round().clamp(0., 100.) as u8,
                                1 => tone = ((n * 200.) - 100.).round().clamp(-100., 100.) as i8,
                                2 => mix = (n * 100.).round().clamp(0., 100.) as u8,
                                _ => {}
                            }
                        }
                    }
                    self.sat[i].process_block(frames, drive, tone, *output, mix);
                }
                Effect::Filter {
                    mode,
                    cutoff,
                    resonance,
                    drive,
                    mix,
                } => {
                    let (mut cutoff, mut resonance, mut mix) = (*cutoff, *resonance, *mix);
                    for &(s_idx, param, val) in slot_overrides {
                        if s_idx == i {
                            let n = val.clamp(0., 1.);
                            match param {
                                0 => {
                                    let hz = 40. * (18_500f32 / 40.).powf(n);
                                    cutoff = hz.round().clamp(40., 18_500.) as u16;
                                }
                                1 => resonance = (n * 90.).round().clamp(0., 90.) as u8,
                                2 => mix = (n * 100.).round().clamp(0., 100.) as u8,
                                _ => {}
                            }
                        }
                    }
                    self.flt[i].process_block(frames, *mode, cutoff, resonance, *drive, mix);
                }
                Effect::Reverb {
                    decay,
                    damping,
                    mix,
                } => {
                    let (mut damping, mut mix) = (*damping, *mix);
                    for &(s_idx, param, val) in slot_overrides {
                        if s_idx == i {
                            let n = val.clamp(0., 1.);
                            match param {
                                0 => mix = (n * 100.).round().clamp(0., 100.) as u8,
                                1 => damping = (n * 100.).round().clamp(0., 100.) as u8,
                                _ => {}
                            }
                        }
                    }
                    if let Some(rev) = &mut self.reverbs[i] {
                        rev.process_block(frames, *decay, damping, mix);
                    }
                }
                Effect::Delay {
                    time,
                    feedback,
                    mix,
                    sync,
                    steps,
                } => {
                    let (mut feedback, mut mix) = (*feedback, *mix);
                    for &(s_idx, param, val) in slot_overrides {
                        if s_idx == i {
                            let n = val.clamp(0., 1.);
                            match param {
                                0 => mix = (n * 100.).round().clamp(0., 100.) as u8,
                                1 => feedback = (n * 85.).round().clamp(0., 85.) as u8,
                                _ => {}
                            }
                        }
                    }
                    if let Some(del) = &mut self.delays[i] {
                        let length = delay_frames(bpm, *time, *sync, *steps);
                        del.process_block(frames, length, feedback, mix);
                    }
                }
                Effect::Plugin(spec) => {
                    plugin_cb(i, spec, frames);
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
    let gains = bands.map(|g| db(g as f32));
    let coeffs = [220., 3200.].map(|hz| 1. - (-TAU * hz / RATE as f32).exp());
    let mut state = EqState::default();
    periodic(data, 512, |x| state.process_with(x, gains, coeffs));
}

fn parametric_eq(data: &mut [Frame], bands: &[EqBand; 7]) {
    let mut state = ParametricEqState::default();
    let warm = 512.min(data.len());
    let start = data.len() - warm;
    let mut scratch = data[start..].to_vec();
    state.process_block(&mut scratch, bands);
    state.process_block(data, bands);
}

fn saturate(data: &mut [Frame], drive: u8, tone: i8, output: i8, mix: u8) {
    if mix == 0 {
        return;
    }
    let mut state = SaturatorState::default();
    let warm = 256.min(data.len());
    let start = data.len() - warm;
    let mut scratch = data[start..].to_vec();
    state.process_block(&mut scratch, drive, tone, output, mix);
    state.process_block(data, drive, tone, output, mix);
}

fn insert_filter(
    data: &mut [Frame],
    mode: FilterMode,
    cutoff: u16,
    resonance: u8,
    drive: u8,
    mix: u8,
) {
    if mode == FilterMode::Off || mix == 0 {
        return;
    }
    let mut state = InsertFilterState::default();
    let warm = 512.min(data.len());
    let start = data.len() - warm;
    let mut scratch = data[start..].to_vec();
    state.process_block(&mut scratch, mode, cutoff, resonance, drive, mix);
    state.process_block(data, mode, cutoff, resonance, drive, mix);
}

fn compress(
    data: &mut [Frame],
    sidechain: Option<&[Frame]>,
    threshold: i8,
    ratio: u8,
    attack: u16,
    release: u16,
    makeup: u8,
) {
    let threshold = db(threshold as f32);
    let exponent = 1. / ratio as f32 - 1.;
    let makeup = db(makeup as f32);
    let coefficient = |ms| 1. - (-1. / millis(ms).max(1) as f32).exp();
    let (attack_k, release_k) = (coefficient(attack), coefficient(release));
    let mut state = CompressorState::default();
    let history = 10 * millis(attack.max(release));
    if let Some(sc) = sidechain {
        let len = data.len();
        let mut left = history;
        while left > 0 {
            let n = left % len;
            let n = if n == 0 { len } else { n };
            let start = len - n;
            for i in start..len {
                state.process_with_key(
                    data[i], sc[i], threshold, exponent, attack_k, release_k, makeup,
                );
            }
            left -= n;
        }
        for (x, &k) in data.iter_mut().zip(sc.iter()) {
            *x = state.process_with_key(*x, k, threshold, exponent, attack_k, release_k, makeup);
        }
    } else {
        periodic(data, history, |x| {
            state.process_with(x, threshold, exponent, attack_k, release_k, makeup)
        });
    }
}

fn delay(data: &mut [Frame], length: usize, feedback: u8, mix: u8) {
    if mix == 0 {
        return;
    }
    let wet = mix as f32 / 100.;
    let feedback = feedback as f32 / 100.;
    let mut state = DelayState::new(length);
    // Prime through echoes down to -80 dB, including delays longer than a loop.
    let repeats = if feedback == 0. {
        1
    } else {
        (0.0001_f32.ln() / feedback.ln()).ceil() as usize
    };
    periodic(data, length * repeats, |x| {
        state.process_with(x, length, feedback, wet)
    });
}

fn reverb(data: &mut [Frame], decay: u16, damping: u8, mix: u8) {
    if mix == 0 {
        return;
    }
    let wet = mix as f32 / 100.;
    let damping = damping as f32 * 0.009;
    let gains = REVERB_LENGTHS.map(|n| 0.001f32.powf(n as f32 / millis(decay) as f32));
    let mut state = ReverbState::new();
    periodic(data, millis(decay) * 2, |x| {
        state.process_with(x, gains, damping, wet)
    });
}
