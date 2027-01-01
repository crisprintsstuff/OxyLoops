//! Stereo insert processing on the render worker. Source auditions are dry.
use oxyloops_engine::RATE;
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

pub const MAX_SLOTS: usize = 8;
pub const MAX_DELAY_FRAMES: usize = 144_000;
const REVERB_LENGTHS: [usize; 4] = [1499, 1723, 1999, 2281];
type Frame = [f32; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    Eq,
    Compressor,
    Reverb,
    Delay,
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
    pub fn kind(&self) -> EffectKind {
        match self {
            Self::Eq { .. } => EffectKind::Eq,
            Self::Compressor { .. } => EffectKind::Compressor,
            Self::Reverb { .. } => EffectKind::Reverb,
            Self::Delay { .. } => EffectKind::Delay,
        }
    }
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
    pub fn kinds(&self) -> [Option<EffectKind>; MAX_SLOTS] {
        let mut out = [None; MAX_SLOTS];
        for (dst, slot) in out.iter_mut().zip(&self.slots) {
            *dst = Some(slot.effect.kind());
        }
        out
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
                    let length = delay_frames(bpm, time, sync, steps);
                    delay(frames, length, feedback, mix);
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
    pub fn process_with(
        &mut self,
        x: Frame,
        threshold: f32,
        exponent: f32,
        attack_k: f32,
        release_k: f32,
        makeup: f32,
    ) -> Frame {
        let peak = x[0].abs().max(x[1].abs());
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
    pub fn process_block(
        &mut self,
        data: &mut [Frame],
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
        for x in data {
            *x = self.process_with(*x, threshold, exponent, attack_k, release_k, makeup);
        }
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
    comp: [CompressorState; MAX_SLOTS],
    reverbs: [Option<ReverbState>; MAX_SLOTS],
    delays: [Option<DelayState>; MAX_SLOTS],
}
impl Default for ChainState {
    fn default() -> Self {
        Self {
            kinds: [None; MAX_SLOTS],
            eq: [EqState::default(); MAX_SLOTS],
            comp: [CompressorState::default(); MAX_SLOTS],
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
                EffectKind::Eq | EffectKind::Compressor => {}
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
            self.comp[i].clear();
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
        for comp in &mut self.comp {
            comp.clear();
        }
        for rev in self.reverbs.iter_mut().flatten() {
            rev.clear();
        }
        for del in self.delays.iter_mut().flatten() {
            del.clear();
        }
    }

    pub fn process_block(&mut self, chain: &Chain, bpm: u16, frames: &mut [Frame]) {
        if chain.bypass || frames.is_empty() {
            return;
        }
        for (i, slot) in chain.slots.iter().enumerate().take(MAX_SLOTS) {
            if slot.bypass {
                continue;
            }
            match slot.effect {
                Effect::Eq { low, mid, high } => {
                    self.eq[i].process_block(frames, [low, mid, high]);
                }
                Effect::Compressor {
                    threshold,
                    ratio,
                    attack,
                    release,
                    makeup,
                } => {
                    self.comp[i].process_block(frames, threshold, ratio, attack, release, makeup);
                }
                Effect::Reverb {
                    decay,
                    damping,
                    mix,
                } => {
                    if let Some(rev) = &mut self.reverbs[i] {
                        rev.process_block(frames, decay, damping, mix);
                    }
                }
                Effect::Delay {
                    time,
                    feedback,
                    mix,
                    sync,
                    steps,
                } => {
                    if let Some(del) = &mut self.delays[i] {
                        let length = delay_frames(bpm, time, sync, steps);
                        del.process_block(frames, length, feedback, mix);
                    }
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

fn compress(data: &mut [Frame], threshold: i8, ratio: u8, attack: u16, release: u16, makeup: u8) {
    let threshold = db(threshold as f32);
    let exponent = 1. / ratio as f32 - 1.;
    let makeup = db(makeup as f32);
    let coefficient = |ms| 1. - (-1. / millis(ms) as f32).exp();
    let (attack_k, release_k) = (coefficient(attack), coefficient(release));
    let mut state = CompressorState::default();
    periodic(data, 10 * millis(attack.max(release)), |x| {
        state.process_with(x, threshold, exponent, attack_k, release_k, makeup)
    });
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
