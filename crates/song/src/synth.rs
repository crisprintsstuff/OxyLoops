//! Clean-room DAHDSR envelopes and 3-oscillator subtractive synthesizer DSP.
//!
//! References:
//! - PolyBLEP anti-aliasing: Välimäki & Huovilainen (2007), *Oscillator and
//!   Filter Algorithms for Virtual Analog Synthesis*, Computer Music Journal
//!   31(3), 19–33.
//! - Linear trapezoidal 2-pole State-Variable Filter (SVF): Andrew Simper
//!   (2013), *Linear Trapezoidal Integrated State Variable Filter*, Cytomic.

use oxyloops_engine::RATE;
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

pub const CHOKE_FADE_FRAMES: usize = 192; // 4 ms at 48 kHz
const MIN_RELEASE_FRAMES: usize = 48; // 1 ms anti-click ramp

#[inline]
pub fn pan_gains(pan: i8) -> [f32; 2] {
    let p = f32::from(pan.clamp(-100, 100)) * 0.01;
    [1. - p.max(0.), 1. + p.min(0.)]
}

fn ms_to_frames(ms: u16) -> usize {
    (usize::from(ms) * RATE + 500) / 1000
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub enabled: bool,
    pub delay_ms: u16,
    pub attack_ms: u16,
    pub hold_ms: u16,
    pub decay_ms: u16,
    pub sustain: u8,
    pub release_ms: u16,
}

impl Default for Envelope {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_ms: 0,
            attack_ms: 2,
            hold_ms: 0,
            decay_ms: 150,
            sustain: 100,
            release_ms: 40,
        }
    }
}

impl Envelope {
    pub fn synth_default() -> Self {
        Self {
            enabled: true,
            delay_ms: 0,
            attack_ms: 5,
            hold_ms: 0,
            decay_ms: 220,
            sustain: 70,
            release_ms: 120,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.delay_ms > 2000
            || self.attack_ms > 5000
            || self.hold_ms > 5000
            || self.decay_ms > 5000
            || self.sustain > 100
            || self.release_ms > 5000
        {
            return Err("Invalid DAHDSR envelope parameters".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnvStage {
    Delay,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    Done,
}

/// Zero-allocation DAHDSR stage machine driven per sample frame.
#[derive(Clone, Copy, Debug)]
pub struct EnvelopeState {
    stage: EnvStage,
    elapsed: usize,
    gate_frames: usize,
    stage_pos: usize,
    delay_f: usize,
    attack_f: usize,
    hold_f: usize,
    decay_f: usize,
    release_f: usize,
    sustain: f32,
    level: f32,
    release_start: f32,
    released: bool,
}

impl EnvelopeState {
    pub fn new(env: &Envelope, gate_frames: usize) -> Self {
        let mut state = Self {
            stage: EnvStage::Delay,
            elapsed: 0,
            gate_frames,
            stage_pos: 0,
            delay_f: ms_to_frames(env.delay_ms),
            attack_f: ms_to_frames(env.attack_ms),
            hold_f: ms_to_frames(env.hold_ms),
            decay_f: ms_to_frames(env.decay_ms),
            release_f: ms_to_frames(env.release_ms).max(MIN_RELEASE_FRAMES),
            sustain: f32::from(env.sustain.min(100)) * 0.01,
            level: 0.,
            release_start: 0.,
            released: false,
        };
        state.skip_zero_stages();
        state
    }

    pub fn new_filter(spec: &FilterSpec, gate_frames: usize) -> Self {
        let env = Envelope {
            enabled: true,
            delay_ms: 0,
            attack_ms: spec.attack_ms,
            hold_ms: 0,
            decay_ms: spec.decay_ms,
            sustain: spec.sustain,
            release_ms: spec.release_ms,
        };
        Self::new(&env, gate_frames)
    }

    fn skip_zero_stages(&mut self) {
        loop {
            match self.stage {
                EnvStage::Delay if self.delay_f == 0 => {
                    self.stage = EnvStage::Attack;
                    self.stage_pos = 0;
                }
                EnvStage::Attack if self.attack_f == 0 => {
                    self.level = 1.;
                    self.stage = EnvStage::Hold;
                    self.stage_pos = 0;
                }
                EnvStage::Hold if self.hold_f == 0 => {
                    self.stage = EnvStage::Decay;
                    self.stage_pos = 0;
                }
                EnvStage::Decay if self.decay_f == 0 => {
                    self.level = self.sustain;
                    self.stage = EnvStage::Sustain;
                    self.stage_pos = 0;
                }
                _ => break,
            }
        }
    }

    pub fn release(&mut self) {
        if !self.released && self.stage != EnvStage::Done {
            self.released = true;
            self.release_start = self.level;
            self.stage = EnvStage::Release;
            self.stage_pos = 0;
            if self.release_start <= 0. {
                self.level = 0.;
                self.stage = EnvStage::Done;
            }
        }
    }

    pub fn is_done(&self) -> bool {
        self.stage == EnvStage::Done
    }

    pub fn is_released(&self) -> bool {
        self.released
    }

    pub fn elapsed(&self) -> usize {
        self.elapsed
    }

    pub fn gate_frames(&self) -> usize {
        self.gate_frames
    }

    pub fn next_sample(&mut self) -> Option<f32> {
        if !self.released && self.elapsed >= self.gate_frames {
            self.release();
        }
        self.elapsed = self.elapsed.saturating_add(1);
        match self.stage {
            EnvStage::Delay => {
                self.level = 0.;
                self.stage_pos += 1;
                if self.stage_pos >= self.delay_f {
                    self.stage = EnvStage::Attack;
                    self.stage_pos = 0;
                    self.skip_zero_stages();
                }
                Some(self.level)
            }
            EnvStage::Attack => {
                self.stage_pos += 1;
                self.level = (self.stage_pos as f32 / self.attack_f as f32).min(1.);
                if self.stage_pos >= self.attack_f {
                    self.stage = EnvStage::Hold;
                    self.stage_pos = 0;
                    self.skip_zero_stages();
                }
                Some(self.level)
            }
            EnvStage::Hold => {
                self.level = 1.;
                self.stage_pos += 1;
                if self.stage_pos >= self.hold_f {
                    self.stage = EnvStage::Decay;
                    self.stage_pos = 0;
                    self.skip_zero_stages();
                }
                Some(self.level)
            }
            EnvStage::Decay => {
                self.stage_pos += 1;
                let t = (self.stage_pos as f32 / self.decay_f as f32).min(1.);
                self.level = 1. + (self.sustain - 1.) * t;
                if self.stage_pos >= self.decay_f {
                    self.stage = EnvStage::Sustain;
                    self.stage_pos = 0;
                }
                Some(self.level)
            }
            EnvStage::Sustain => {
                self.level = self.sustain;
                Some(self.level)
            }
            EnvStage::Release => {
                if self.stage_pos >= self.release_f {
                    self.level = 0.;
                    self.stage = EnvStage::Done;
                    return None;
                }
                let t = self.stage_pos as f32 / self.release_f as f32;
                self.level = self.release_start * (1. - t);
                self.stage_pos += 1;
                Some(self.level)
            }
            EnvStage::Done => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wave {
    Sine,
    Triangle,
    Saw,
    Square,
    Noise,
}

impl Wave {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::Sine, "Sine"),
        (Self::Triangle, "Triangle"),
        (Self::Saw, "Saw"),
        (Self::Square, "Square"),
        (Self::Noise, "Noise"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Osc {
    pub wave: Wave,
    pub coarse: i8,
    pub fine: i8,
    pub level: u8,
    pub pan: i8,
}

impl Osc {
    pub fn validate(&self) -> Result<(), String> {
        if !(-24..=24).contains(&self.coarse)
            || !(-50..=50).contains(&self.fine)
            || self.level > 100
            || !(-100..=100).contains(&self.pan)
        {
            return Err("Invalid oscillator parameters".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterMode {
    Off,
    LowPass,
    BandPass,
    HighPass,
}

impl FilterMode {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::Off, "Off"),
        (Self::LowPass, "Low-pass"),
        (Self::BandPass, "Band-pass"),
        (Self::HighPass, "High-pass"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterSpec {
    pub mode: FilterMode,
    pub cutoff: u16,
    pub resonance: u8,
    pub env_amount: i8,
    pub attack_ms: u16,
    pub decay_ms: u16,
    pub sustain: u8,
    pub release_ms: u16,
}

impl Default for FilterSpec {
    fn default() -> Self {
        Self {
            mode: FilterMode::LowPass,
            cutoff: 2800,
            resonance: 20,
            env_amount: 45,
            attack_ms: 8,
            decay_ms: 260,
            sustain: 30,
            release_ms: 160,
        }
    }
}

impl FilterSpec {
    pub fn validate(&self) -> Result<(), String> {
        if !(60..=18000).contains(&self.cutoff)
            || self.resonance > 90
            || !(-100..=100).contains(&self.env_amount)
            || self.attack_ms > 5000
            || self.decay_ms > 5000
            || self.sustain > 100
            || self.release_ms > 5000
        {
            return Err("Invalid filter parameters".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynthPatch {
    pub oscs: [Osc; 3],
    pub filter: FilterSpec,
}

impl Default for SynthPatch {
    fn default() -> Self {
        SynthPreset::InitSaw.apply().0
    }
}

impl SynthPatch {
    pub fn validate(&self) -> Result<(), String> {
        for osc in &self.oscs {
            osc.validate()?;
        }
        self.filter.validate()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SynthPreset {
    InitSaw,
    SubBass,
    WarmPad,
    PluckLead,
}

impl SynthPreset {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::InitSaw, "Init Saw"),
        (Self::SubBass, "Sub Bass"),
        (Self::WarmPad, "Warm Pad"),
        (Self::PluckLead, "Pluck Lead"),
    ];

    pub fn apply(self) -> (SynthPatch, Envelope) {
        match self {
            Self::InitSaw => (
                SynthPatch {
                    oscs: [
                        Osc {
                            wave: Wave::Saw,
                            coarse: 0,
                            fine: -6,
                            level: 65,
                            pan: -25,
                        },
                        Osc {
                            wave: Wave::Saw,
                            coarse: 0,
                            fine: 6,
                            level: 65,
                            pan: 25,
                        },
                        Osc {
                            wave: Wave::Sine,
                            coarse: -12,
                            fine: 0,
                            level: 40,
                            pan: 0,
                        },
                    ],
                    filter: FilterSpec::default(),
                },
                Envelope::synth_default(),
            ),
            Self::SubBass => (
                SynthPatch {
                    oscs: [
                        Osc {
                            wave: Wave::Sine,
                            coarse: -12,
                            fine: 0,
                            level: 85,
                            pan: 0,
                        },
                        Osc {
                            wave: Wave::Saw,
                            coarse: 0,
                            fine: 0,
                            level: 40,
                            pan: 0,
                        },
                        Osc {
                            wave: Wave::Triangle,
                            coarse: 0,
                            fine: 0,
                            level: 0,
                            pan: 0,
                        },
                    ],
                    filter: FilterSpec {
                        mode: FilterMode::LowPass,
                        cutoff: 520,
                        resonance: 25,
                        env_amount: 55,
                        attack_ms: 4,
                        decay_ms: 190,
                        sustain: 25,
                        release_ms: 90,
                    },
                },
                Envelope {
                    enabled: true,
                    delay_ms: 0,
                    attack_ms: 3,
                    hold_ms: 0,
                    decay_ms: 180,
                    sustain: 75,
                    release_ms: 70,
                },
            ),
            Self::WarmPad => (
                SynthPatch {
                    oscs: [
                        Osc {
                            wave: Wave::Triangle,
                            coarse: -12,
                            fine: 0,
                            level: 55,
                            pan: 0,
                        },
                        Osc {
                            wave: Wave::Saw,
                            coarse: 0,
                            fine: -11,
                            level: 50,
                            pan: -40,
                        },
                        Osc {
                            wave: Wave::Saw,
                            coarse: 0,
                            fine: 11,
                            level: 50,
                            pan: 40,
                        },
                    ],
                    filter: FilterSpec {
                        mode: FilterMode::LowPass,
                        cutoff: 1600,
                        resonance: 15,
                        env_amount: 35,
                        attack_ms: 350,
                        decay_ms: 600,
                        sustain: 60,
                        release_ms: 700,
                    },
                },
                Envelope {
                    enabled: true,
                    delay_ms: 0,
                    attack_ms: 450,
                    hold_ms: 0,
                    decay_ms: 400,
                    sustain: 80,
                    release_ms: 900,
                },
            ),
            Self::PluckLead => (
                SynthPatch {
                    oscs: [
                        Osc {
                            wave: Wave::Square,
                            coarse: 0,
                            fine: -4,
                            level: 60,
                            pan: -15,
                        },
                        Osc {
                            wave: Wave::Saw,
                            coarse: 12,
                            fine: 5,
                            level: 45,
                            pan: 15,
                        },
                        Osc {
                            wave: Wave::Triangle,
                            coarse: 0,
                            fine: 0,
                            level: 25,
                            pan: 0,
                        },
                    ],
                    filter: FilterSpec {
                        mode: FilterMode::LowPass,
                        cutoff: 420,
                        resonance: 38,
                        env_amount: 80,
                        attack_ms: 2,
                        decay_ms: 180,
                        sustain: 10,
                        release_ms: 140,
                    },
                },
                Envelope {
                    enabled: true,
                    delay_ms: 0,
                    attack_ms: 2,
                    hold_ms: 0,
                    decay_ms: 280,
                    sustain: 15,
                    release_ms: 140,
                },
            ),
        }
    }
}

#[inline]
fn poly_blep(t: f64, dt: f64) -> f64 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.
    } else if t > 1. - dt {
        let x = (t - 1.) / dt;
        x * x + x + x + 1.
    } else {
        0.
    }
}

fn compute_osc_freqs(pitch: f32, tune: i8, oscs: &[Osc; 3]) -> [f64; 3] {
    let base = f64::from(pitch) + f64::from(tune);
    std::array::from_fn(|i| {
        let semis = base + f64::from(oscs[i].coarse) + f64::from(oscs[i].fine) * 0.01;
        let hz = 440. * 2f64.powf((semis - 69.) / 12.);
        (hz / RATE as f64).clamp(0.000_01, 0.49)
    })
}

/// Zero-allocation stereo voice for the 3-oscillator subtractive synthesizer.
#[derive(Clone, Debug)]
pub struct SynthVoice {
    patch: SynthPatch,
    tune: i8,
    phases: [f64; 3],
    freqs: [f64; 3],
    noise_seed: u32,
    svf_ic1: [f32; 2],
    svf_ic2: [f32; 2],
    amp_env: EnvelopeState,
    flt_env: EnvelopeState,
    pitch: f32,
    slide_step: f32,
    slide_left: usize,
    slide_target: f32,
    cutoff_override: Option<f32>,
    res_override: Option<f32>,
}

impl SynthVoice {
    pub fn new(patch: SynthPatch, env: &Envelope, pitch: u8, tune: i8, gate_frames: usize) -> Self {
        let p = f32::from(pitch);
        let eff_env = if env.enabled {
            *env
        } else {
            Envelope::synth_default()
        };
        let freqs = compute_osc_freqs(p, tune, &patch.oscs);
        Self {
            patch,
            tune,
            phases: [0.; 3],
            freqs,
            noise_seed: 0x51a7_3d21 ^ (u32::from(pitch) << 8),
            svf_ic1: [0.; 2],
            svf_ic2: [0.; 2],
            amp_env: EnvelopeState::new(&eff_env, gate_frames),
            flt_env: EnvelopeState::new_filter(&patch.filter, gate_frames),
            pitch: p,
            slide_step: 0.,
            slide_left: 0,
            slide_target: p,
            cutoff_override: None,
            res_override: None,
        }
    }

    pub fn set_filter_override(&mut self, cutoff_hz: Option<f32>, resonance: Option<f32>) {
        self.cutoff_override = cutoff_hz;
        self.res_override = resonance;
    }

    pub fn start_slide(&mut self, target_pitch: f32, frames: usize) {
        let n = frames.max(1);
        self.slide_target = target_pitch;
        self.slide_step = (target_pitch - self.pitch) / n as f32;
        self.slide_left = n;
    }

    pub fn release(&mut self) {
        self.amp_env.release();
        self.flt_env.release();
    }

    pub fn is_released(&self) -> bool {
        self.amp_env.is_released()
    }

    pub fn phase_progress(&self) -> f32 {
        (self.amp_env.elapsed() as f32 / self.amp_env.gate_frames().max(1) as f32).clamp(0., 1.)
    }

    pub fn next_frame(&mut self) -> Option<[f32; 2]> {
        let amp = self.amp_env.next_sample()?;
        let flt = self.flt_env.next_sample().unwrap_or(0.);
        if self.slide_left > 0 {
            self.slide_left -= 1;
            if self.slide_left == 0 {
                self.pitch = self.slide_target;
            } else {
                self.pitch += self.slide_step;
            }
            self.freqs = compute_osc_freqs(self.pitch, self.tune, &self.patch.oscs);
        }

        let mut left = 0f32;
        let mut right = 0f32;
        for (i, osc) in self.patch.oscs.iter().enumerate() {
            if osc.level == 0 {
                continue;
            }
            let dt = self.freqs[i];
            let t = self.phases[i];
            let raw = match osc.wave {
                Wave::Sine => (std::f64::consts::TAU * t).sin() as f32,
                Wave::Triangle => {
                    let tri = if t < 0.5 { 4. * t - 1. } else { 3. - 4. * t };
                    tri as f32
                }
                Wave::Saw => {
                    let saw = 2. * t - 1. - poly_blep(t, dt);
                    saw as f32
                }
                Wave::Square => {
                    let mut sq = if t < 0.5 { 1. } else { -1. };
                    sq += poly_blep(t, dt);
                    sq -= poly_blep((t + 0.5).fract(), dt);
                    sq as f32
                }
                Wave::Noise => {
                    self.noise_seed = self
                        .noise_seed
                        .wrapping_mul(1664525)
                        .wrapping_add(1013904223);
                    (self.noise_seed as i32) as f32 / 2_147_483_648.
                }
            };
            self.phases[i] = (t + dt).fract();
            let gain = f32::from(osc.level) * 0.01 * 0.34;
            let [gl, gr] = pan_gains(osc.pan);
            left += raw * gain * gl;
            right += raw * gain * gr;
        }

        let mut out = [left, right];
        let spec = &self.patch.filter;
        if spec.mode != FilterMode::Off {
            let base_cutoff = self
                .cutoff_override
                .unwrap_or_else(|| f32::from(spec.cutoff));
            let base_res = self
                .res_override
                .unwrap_or_else(|| f32::from(spec.resonance));
            let octaves = flt * (f32::from(spec.env_amount) * 0.01) * 4.;
            let cutoff = (base_cutoff * 2f32.powf(octaves)).clamp(40., 18_500.);
            let g = (PI * cutoff / RATE as f32).tan();
            let k = (2. - 1.9 * base_res.clamp(0., 90.) * 0.01).max(0.25);
            let a1 = 1. / (1. + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;
            for (ch, sample) in out.iter_mut().enumerate() {
                let v0 = *sample;
                let v3 = v0 - self.svf_ic2[ch];
                let v1 = a1 * self.svf_ic1[ch] + a2 * v3;
                let v2 = self.svf_ic2[ch] + a2 * self.svf_ic1[ch] + a3 * v3;
                self.svf_ic1[ch] = 2. * v1 - self.svf_ic1[ch];
                self.svf_ic2[ch] = 2. * v2 - self.svf_ic2[ch];
                *sample = match spec.mode {
                    FilterMode::Off => v0,
                    FilterMode::LowPass => v2,
                    FilterMode::BandPass => v1,
                    FilterMode::HighPass => v0 - k * v1 - v2,
                };
            }
        }
        Some([out[0] * amp, out[1] * amp])
    }
}
