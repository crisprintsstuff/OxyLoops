//! Allocation-free block renderer sharing synthesis and insert DSP with offline export.
use crate::{
    BANKS, Envelope, LANES, Levels, Sample, Song,
    effects::{ChainState, DelayState, EffectKind, MAX_SLOTS, ReverbState},
    tone_params, tone_sample,
};
use oxyloops_engine::{DrumVoice, RATE, STEPS, VOICES, frames, onset};
use std::array;

pub const BLOCK: usize = 256;
pub const MAX_VOICES: usize = 64;
const RELEASE_FRAMES: usize = 600;
const SMOOTH_MS: f32 = 5.0;
const LIVE_TONE_LIMIT: usize = RATE * 60;
const PREVIEW_GAIN: f32 = 0.55;

pub type SongKinds = [[Option<EffectKind>; MAX_SLOTS]; LANES + 1];

pub fn song_kinds(song: &Song) -> SongKinds {
    let mut out = [[None; MAX_SLOTS]; LANES + 1];
    for (i, lane) in song.lanes.iter().enumerate() {
        out[i] = lane.inserts.kinds();
    }
    out[LANES] = song.master_inserts.kinds();
    out
}

/// Packed control message sent from the UI thread over a wait-free atomic ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    SetPlaying(bool),
    Stop,
    SeekPhase(f32),
    SetMode {
        pattern_mode: bool,
        bank: u8,
    },
    LiveNoteOn {
        lane: u8,
        pitch: u8,
        velocity: u8,
        dry: bool,
    },
    LiveNoteOff {
        lane: u8,
        pitch: u8,
    },
    ReleaseAllLive,
    StartDryPreview,
    StopDryPreview,
    AuditionNote {
        lane: u8,
        pitch: u8,
        velocity: u8,
    },
}

impl Command {
    pub fn encode(self) -> u64 {
        match self {
            Self::SetPlaying(on) => 1 | (u64::from(on) << 8),
            Self::Stop => 2,
            Self::SeekPhase(phase) => {
                let clamped = if phase.is_finite() {
                    phase.clamp(0., 0.999_999)
                } else {
                    0.
                };
                3 | (u64::from(clamped.to_bits()) << 32)
            }
            Self::SetMode { pattern_mode, bank } => {
                4 | (u64::from(pattern_mode) << 8) | (u64::from(bank) << 16)
            }
            Self::LiveNoteOn {
                lane,
                pitch,
                velocity,
                dry,
            } => {
                5 | (u64::from(lane) << 8)
                    | (u64::from(pitch) << 16)
                    | (u64::from(velocity) << 24)
                    | (u64::from(dry) << 32)
            }
            Self::LiveNoteOff { lane, pitch } => {
                6 | (u64::from(lane) << 8) | (u64::from(pitch) << 16)
            }
            Self::ReleaseAllLive => 7,
            Self::StartDryPreview => 8,
            Self::StopDryPreview => 9,
            Self::AuditionNote {
                lane,
                pitch,
                velocity,
            } => {
                10 | (u64::from(lane) << 8) | (u64::from(pitch) << 16) | (u64::from(velocity) << 24)
            }
        }
    }

    pub fn decode(raw: u64) -> Option<Self> {
        let tag = raw & 0xff;
        let b1 = ((raw >> 8) & 0xff) as u8;
        let b2 = ((raw >> 16) & 0xff) as u8;
        let b3 = ((raw >> 24) & 0xff) as u8;
        let b4 = ((raw >> 32) & 0xff) as u8;
        match tag {
            1 if b1 <= 1 => Some(Self::SetPlaying(b1 != 0)),
            2 => Some(Self::Stop),
            3 => {
                let phase = f32::from_bits((raw >> 32) as u32);
                phase
                    .is_finite()
                    .then(|| Self::SeekPhase(phase.clamp(0., 0.999_999)))
            }
            4 if b1 <= 1 && usize::from(b2) < BANKS => Some(Self::SetMode {
                pattern_mode: b1 != 0,
                bank: b2,
            }),
            5 if usize::from(b1) < LANES && b2 < 24 && b3 <= 100 && b4 <= 1 => {
                Some(Self::LiveNoteOn {
                    lane: b1,
                    pitch: b2,
                    velocity: b3,
                    dry: b4 != 0,
                })
            }
            6 if usize::from(b1) < LANES && b2 < 24 => Some(Self::LiveNoteOff {
                lane: b1,
                pitch: b2,
            }),
            7 => Some(Self::ReleaseAllLive),
            8 => Some(Self::StartDryPreview),
            9 => Some(Self::StopDryPreview),
            10 if usize::from(b1) < LANES && b2 < 24 && b3 <= 100 => Some(Self::AuditionNote {
                lane: b1,
                pitch: b2,
                velocity: b3,
            }),
            _ => None,
        }
    }
}

/// Pre-allocated song snapshot and insert buffers ready to swap into `LiveEngine`.
/// Retired buffers are returned inside `trash_*` so the audio callback never drops memory.
pub struct PreparedUpdate {
    pub song: Song,
    pub new_delays: Vec<DelayState>,
    pub trash_delays: Vec<DelayState>,
    pub new_reverbs: Vec<ReverbState>,
    pub trash_reverbs: Vec<ReverbState>,
    pub applied_kinds: SongKinds,
}

/// Tracks the last insert topology confirmed by `LiveEngine` so the worker allocates
/// only newly-added delay/reverb lines and avoids dropping anything on the audio thread.
pub struct UpdatePreparer {
    confirmed_kinds: SongKinds,
}

impl UpdatePreparer {
    pub fn new(initial: &Song) -> Self {
        Self {
            confirmed_kinds: song_kinds(initial),
        }
    }

    pub fn confirm(&mut self, applied: SongKinds) {
        self.confirmed_kinds = applied;
    }

    pub fn prepare(&self, song: Song) -> PreparedUpdate {
        let next = song_kinds(&song);
        let mut need_delays = 0usize;
        let mut need_reverbs = 0usize;
        for (prev_bus, next_bus) in self.confirmed_kinds.iter().zip(&next) {
            for (&prev_slot, &next_slot) in prev_bus.iter().zip(next_bus) {
                if prev_slot != next_slot {
                    match next_slot {
                        Some(EffectKind::Delay) => need_delays += 1,
                        Some(EffectKind::Reverb) => need_reverbs += 1,
                        _ => {}
                    }
                }
            }
        }
        let max_trash = MAX_SLOTS * (LANES + 1);
        PreparedUpdate {
            song,
            new_delays: (0..need_delays).map(|_| DelayState::new_live()).collect(),
            trash_delays: Vec::with_capacity(max_trash),
            new_reverbs: (0..need_reverbs).map(|_| ReverbState::new()).collect(),
            trash_reverbs: Vec::with_capacity(max_trash),
            applied_kinds: self.confirmed_kinds,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VoiceOrigin {
    Sequencer,
    Live { pitch: u8 },
}

#[derive(Clone, Debug)]
enum VoiceKind {
    Drum(DrumVoice),
    Tone {
        is_bass: bool,
        frame: usize,
        length: usize,
        omega: f32,
        decay: f32,
    },
    Sample {
        frame: usize,
        total: usize,
        speed: f64,
    },
}

impl VoiceKind {
    fn next_frame(&mut self, sample: Option<&Sample>) -> Option<[f32; 2]> {
        match self {
            Self::Drum(drum) => drum.next_sample().map(|s| [s, s]),
            Self::Tone {
                is_bass,
                frame,
                length,
                omega,
                decay,
            } => {
                if *frame >= *length {
                    return None;
                }
                let s = tone_sample(*is_bass, *frame, *length, *omega, *decay);
                *frame += 1;
                Some([s, s])
            }
            Self::Sample {
                frame,
                total,
                speed,
            } => {
                let source = sample?;
                if *frame >= *total {
                    return None;
                }
                let s = source.frame_at(*frame, *total, *speed);
                *frame += 1;
                Some(s)
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Voice {
    lane: usize,
    gain: f32,
    delay_frames: usize,
    release_left: Option<usize>,
    origin: VoiceOrigin,
    kind: VoiceKind,
}

impl Voice {
    fn release(&mut self) {
        if self.release_left.is_none() {
            self.release_left = Some(RELEASE_FRAMES);
        }
    }
}

#[derive(Clone, Debug)]
enum DrySource {
    Lane {
        lane: usize,
        kind: VoiceKind,
    },
    Direct {
        frame: usize,
        total: usize,
        speed: f64,
    },
}

impl DrySource {
    fn phase(&self) -> f32 {
        match self {
            Self::Direct { frame, total, .. } => {
                (*frame as f32 / (*total).max(1) as f32).clamp(0., 1.)
            }
            Self::Lane { kind, .. } => match kind {
                VoiceKind::Sample { frame, total, .. } => {
                    (*frame as f32 / (*total).max(1) as f32).clamp(0., 1.)
                }
                VoiceKind::Tone { frame, length, .. } => {
                    (*frame as f32 / (*length).max(1) as f32).clamp(0., 1.)
                }
                VoiceKind::Drum(drum) => {
                    // DrumVoice keeps frame private; report active preview conservatively.
                    if drum.is_empty() { 1. } else { 0. }
                }
            },
        }
    }
}

pub struct BlockReport {
    pub meters: Levels,
    pub cursor: usize,
    pub loop_len: usize,
    pub playing: bool,
    pub preview_phase: Option<f32>,
}

/// Real-time 48 kHz stereo engine designed to run inside an audio callback
/// with zero heap allocations and zero deallocations during processing.
pub struct LiveEngine {
    song: Song,
    pattern_mode: bool,
    bank: usize,
    playing: bool,
    cursor: usize,
    bar_frames: usize,
    step_onsets: [usize; STEPS],
    next_step: usize,
    last_bar: usize,
    voices: [Option<Voice>; MAX_VOICES],
    next_slot: usize,
    lane_chains: [ChainState; LANES],
    master_chain: ChainState,
    lane_gains: [[f32; 2]; LANES],
    master_gain: f32,
    smooth_k: f32,
    lane_buf: [[f32; 2]; BLOCK],
    mix_buf: [[f32; 2]; BLOCK],
    dry_sample: Option<Sample>,
    dry_voice: Option<DrySource>,
}

impl LiveEngine {
    pub fn new(song: Song) -> Self {
        let bar_frames = frames(song.bpm);
        let step_onsets = array::from_fn(|s| onset(bar_frames, s, song.swing));
        let lane_chains = array::from_fn(|i| ChainState::from_chain(&song.lanes[i].inserts));
        let master_chain = ChainState::from_chain(&song.master_inserts);
        let lane_gains = array::from_fn(|i| target_lane_gains(&song, i));
        let master_gain = f32::from(song.master) * 0.01;
        let smooth_k = 1. - (-1. / (SMOOTH_MS * 0.001 * RATE as f32)).exp();
        Self {
            song,
            pattern_mode: false,
            bank: 0,
            playing: false,
            cursor: 0,
            bar_frames,
            step_onsets,
            next_step: 0,
            last_bar: 0,
            voices: array::from_fn(|_| None),
            next_slot: 0,
            lane_chains,
            master_chain,
            lane_gains,
            master_gain,
            smooth_k,
            lane_buf: [[0.; 2]; BLOCK],
            mix_buf: [[0.; 2]; BLOCK],
            dry_sample: None,
            dry_voice: None,
        }
    }

    pub fn loop_len(&self) -> usize {
        self.bar_frames * if self.pattern_mode { 1 } else { self.song.bars }
    }

    pub fn phase(&self) -> f64 {
        self.cursor as f64 / self.loop_len().max(1) as f64
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    fn sync_step_cursor(&mut self) {
        let bar = self.cursor / self.bar_frames.max(1);
        let in_bar = self.cursor % self.bar_frames.max(1);
        self.last_bar = bar;
        self.next_step = self
            .step_onsets
            .iter()
            .position(|&pos| pos >= in_bar)
            .unwrap_or(STEPS);
    }

    fn set_cursor_from_phase(&mut self, phase: f64) {
        let len = self.loop_len().max(1);
        self.cursor = ((phase.clamp(0., 0.999_999)) * len as f64) as usize % len;
        self.sync_step_cursor();
    }

    /// Swap a prepared song and insert state delta into the live engine without
    /// allocating or dropping memory. Old buffers leave inside `update`.
    pub fn apply_update(&mut self, update: &mut PreparedUpdate) {
        let old_phase = self.phase();
        let timing_changed = self.song.bpm != update.song.bpm
            || self.song.bars != update.song.bars
            || self.song.swing != update.song.swing;

        for i in 0..LANES {
            let source_changed = match (&self.song.lanes[i].sample, &update.song.lanes[i].sample) {
                (Some(a), Some(b)) => !a.same_source(b) || a.start != b.start || a.end != b.end,
                (None, None) => false,
                _ => true,
            };
            if source_changed {
                for v in self.voices.iter_mut().flatten() {
                    if v.lane == i && matches!(v.kind, VoiceKind::Sample { .. }) {
                        v.release_left = Some(0);
                    }
                }
                if matches!(
                    self.dry_voice,
                    Some(DrySource::Lane {
                        lane,
                        kind: VoiceKind::Sample { .. }
                    }) if lane == i
                ) {
                    self.dry_voice = None;
                }
            }
            self.lane_chains[i].sync(
                &update.song.lanes[i].inserts,
                &mut update.new_delays,
                &mut update.trash_delays,
                &mut update.new_reverbs,
                &mut update.trash_reverbs,
            );
        }
        self.master_chain.sync(
            &update.song.master_inserts,
            &mut update.new_delays,
            &mut update.trash_delays,
            &mut update.new_reverbs,
            &mut update.trash_reverbs,
        );

        std::mem::swap(&mut self.song, &mut update.song);
        update.applied_kinds = song_kinds(&self.song);

        if timing_changed {
            self.bar_frames = frames(self.song.bpm);
            self.step_onsets = array::from_fn(|s| onset(self.bar_frames, s, self.song.swing));
            self.set_cursor_from_phase(old_phase);
        }
    }

    /// Replace the dry library preview sample without dropping the previous `Sample`
    /// on the audio thread.
    pub fn set_dry_sample(&mut self, incoming: &mut Option<Sample>) {
        if matches!(self.dry_voice, Some(DrySource::Direct { .. })) {
            self.dry_voice = None;
        }
        std::mem::swap(&mut self.dry_sample, incoming);
        if let Some(sample) = &self.dry_sample {
            let (speed, total) = sample.resampled_len(0, usize::MAX);
            if total > 0 {
                self.dry_voice = Some(DrySource::Direct {
                    frame: 0,
                    total,
                    speed,
                });
            }
        }
    }

    fn release_sequencer_voices(&mut self) {
        for v in self.voices.iter_mut().flatten() {
            if v.origin == VoiceOrigin::Sequencer {
                v.release();
            }
        }
    }

    fn spawn_voice(&mut self, voice: Voice) {
        for offset in 0..MAX_VOICES {
            let idx = (self.next_slot + offset) % MAX_VOICES;
            if self.voices[idx].is_none() {
                self.voices[idx] = Some(voice);
                self.next_slot = (idx + 1) % MAX_VOICES;
                return;
            }
        }
        // Voice pool full: steal the oldest rotating slot.
        self.voices[self.next_slot] = Some(voice);
        self.next_slot = (self.next_slot + 1) % MAX_VOICES;
    }

    fn build_voice_kind(&self, lane: usize, pitch: u8, limit: usize) -> Option<VoiceKind> {
        let l = &self.song.lanes[lane];
        if let Some(source) = &l.sample {
            let semitones = i32::from(l.tune) + i32::from(pitch);
            let (speed, total) = source.resampled_len(semitones, limit);
            return (total > 0).then_some(VoiceKind::Sample {
                frame: 0,
                total,
                speed,
            });
        }
        if lane < VOICES {
            Some(VoiceKind::Drum(DrumVoice::new(lane, l.tune, l.decay)))
        } else {
            let (omega, decay) = tone_params(lane, pitch, l);
            Some(VoiceKind::Tone {
                is_bass: lane == VOICES,
                frame: 0,
                length: limit.max(1),
                omega,
                decay,
            })
        }
    }

    pub fn apply_command(&mut self, cmd: Command) {
        match cmd {
            Command::SetPlaying(true) => {
                self.playing = true;
                self.dry_voice = None;
                self.sync_step_cursor();
            }
            Command::SetPlaying(false) => {
                self.playing = false;
                self.release_sequencer_voices();
            }
            Command::Stop => {
                self.playing = false;
                self.cursor = 0;
                self.next_step = 0;
                self.last_bar = 0;
                for slot in &mut self.voices {
                    if slot
                        .as_ref()
                        .is_some_and(|v| v.origin == VoiceOrigin::Sequencer)
                    {
                        *slot = None;
                    }
                }
                self.dry_voice = None;
                for chain in &mut self.lane_chains {
                    chain.clear_tails();
                }
                self.master_chain.clear_tails();
            }
            Command::SeekPhase(phase) => {
                self.set_cursor_from_phase(f64::from(phase));
                self.release_sequencer_voices();
            }
            Command::SetMode { pattern_mode, bank } => {
                let phase = self.phase();
                self.pattern_mode = pattern_mode;
                self.bank = usize::from(bank).min(BANKS - 1);
                self.set_cursor_from_phase(phase);
                self.release_sequencer_voices();
            }
            Command::LiveNoteOn {
                lane,
                pitch,
                velocity,
                dry,
            } => {
                let lane = usize::from(lane).min(LANES - 1);
                if dry {
                    let limit = if self.song.lanes[lane].sample.is_some() {
                        usize::MAX
                    } else {
                        RATE / 3
                    };
                    self.dry_voice = self
                        .build_voice_kind(lane, pitch, limit)
                        .map(|kind| DrySource::Lane { lane, kind });
                } else {
                    let limit = if lane < VOICES || self.song.lanes[lane].sample.is_some() {
                        usize::MAX
                    } else {
                        LIVE_TONE_LIMIT
                    };
                    if let Some(kind) = self.build_voice_kind(lane, pitch, limit) {
                        self.spawn_voice(Voice {
                            lane,
                            gain: f32::from(velocity.min(100)) * 0.01,
                            delay_frames: 0,
                            release_left: None,
                            origin: VoiceOrigin::Live { pitch },
                            kind,
                        });
                    }
                }
            }
            Command::LiveNoteOff { lane, pitch } => {
                let lane = usize::from(lane).min(LANES - 1);
                for v in self.voices.iter_mut().flatten() {
                    if v.lane == lane && v.origin == (VoiceOrigin::Live { pitch }) {
                        v.release();
                    }
                }
            }
            Command::ReleaseAllLive => {
                for v in self.voices.iter_mut().flatten() {
                    if matches!(v.origin, VoiceOrigin::Live { .. }) {
                        v.release();
                    }
                }
            }
            Command::StartDryPreview => {
                if let Some(sample) = &self.dry_sample {
                    let (speed, total) = sample.resampled_len(0, usize::MAX);
                    if total > 0 {
                        self.dry_voice = Some(DrySource::Direct {
                            frame: 0,
                            total,
                            speed,
                        });
                    }
                }
            }
            Command::StopDryPreview => {
                self.dry_voice = None;
            }
            Command::AuditionNote {
                lane,
                pitch,
                velocity,
            } => {
                let lane = usize::from(lane).min(LANES - 1);
                let limit = if lane < VOICES { usize::MAX } else { RATE / 3 };
                if let Some(kind) = self.build_voice_kind(lane, pitch, limit) {
                    self.spawn_voice(Voice {
                        lane,
                        gain: f32::from(velocity.min(100)) * 0.01,
                        delay_frames: 0,
                        release_left: None,
                        origin: VoiceOrigin::Live { pitch },
                        kind,
                    });
                }
            }
        }
    }

    fn trigger_step(&mut self, bar: usize, step: usize, offset: usize) {
        let bar_frames = self.bar_frames;
        let swing = self.song.swing;
        for lane in 0..LANES {
            let bank = if self.pattern_mode {
                Some(self.bank)
            } else {
                self.song.lanes[lane].clips[bar]
            };
            let Some(bank) = bank else { continue };
            let count = self.song.lanes[lane].patterns[bank].len();
            for idx in 0..count {
                let n = self.song.lanes[lane].patterns[bank][idx];
                if usize::from(n.step) != step {
                    continue;
                }
                let limit = if lane < VOICES {
                    usize::MAX
                } else {
                    let start = onset(bar_frames, n.step as usize, swing);
                    let end = onset(bar_frames, (n.step + n.length) as usize, swing);
                    end.saturating_sub(start).max(1)
                };
                if let Some(kind) = self.build_voice_kind(lane, n.pitch, limit) {
                    self.spawn_voice(Voice {
                        lane,
                        gain: f32::from(n.velocity) * 0.01,
                        delay_frames: offset,
                        release_left: None,
                        origin: VoiceOrigin::Sequencer,
                        kind,
                    });
                }
            }
        }
    }

    pub fn render_block(&mut self, out: &mut [[f32; 2]]) -> BlockReport {
        let mut meters = Levels::default();
        for chunk in out.chunks_mut(BLOCK) {
            let report = self.render_chunk(chunk);
            for bus in 0..=LANES {
                for ch in 0..2 {
                    meters[bus][ch] = meters[bus][ch].max(report[bus][ch]);
                }
            }
        }
        BlockReport {
            meters,
            cursor: self.cursor,
            loop_len: self.loop_len(),
            playing: self.playing,
            preview_phase: self.dry_voice.as_ref().map(DrySource::phase),
        }
    }

    fn render_chunk(&mut self, out: &mut [[f32; 2]]) -> Levels {
        let n = out.len();
        let start_cursor = self.cursor;
        let bar_frames = self.bar_frames.max(1);
        let loop_len = self.loop_len().max(1);

        if self.playing {
            for f in 0..n {
                let bar = self.cursor / bar_frames;
                let in_bar = self.cursor % bar_frames;
                if bar != self.last_bar || (in_bar == 0 && self.next_step > 0) {
                    self.last_bar = bar;
                    self.next_step = 0;
                }
                while self.next_step < STEPS && in_bar >= self.step_onsets[self.next_step] {
                    let step = self.next_step;
                    self.next_step += 1;
                    self.trigger_step(bar, step, f);
                }
                self.cursor = (self.cursor + 1) % loop_len;
            }
        }

        self.mix_buf[..n].fill([0.; 2]);
        let mut meters = Levels::default();
        let k = self.smooth_k;

        for (lane, meter_slot) in meters.iter_mut().enumerate().take(LANES) {
            self.lane_buf[..n].fill([0.; 2]);
            let mut has_live = false;
            let source = self.song.lanes[lane].sample.as_ref();
            for slot in &mut self.voices {
                let Some(voice) = slot.as_mut() else {
                    continue;
                };
                if voice.lane != lane {
                    continue;
                }
                if matches!(voice.origin, VoiceOrigin::Live { .. }) {
                    has_live = true;
                }
                let start = voice.delay_frames.min(n);
                voice.delay_frames = voice.delay_frames.saturating_sub(n);
                let mut done = false;
                for frame in &mut self.lane_buf[start..n] {
                    let Some(sample) = voice.kind.next_frame(source) else {
                        done = true;
                        break;
                    };
                    let fade = if let Some(left) = &mut voice.release_left {
                        if *left == 0 {
                            done = true;
                            break;
                        }
                        let r = *left as f32 / RELEASE_FRAMES as f32;
                        *left -= 1;
                        r
                    } else {
                        1.
                    };
                    let g = voice.gain * fade;
                    frame[0] += sample[0] * g;
                    frame[1] += sample[1] * g;
                }
                if done {
                    *slot = None;
                }
            }

            self.lane_chains[lane].process_block(
                &self.song.lanes[lane].inserts,
                self.song.bpm,
                &mut self.lane_buf[..n],
            );

            let audible = self.song.audible(lane);
            let target = if !audible && !self.playing && has_live {
                let pan = f32::from(self.song.lanes[lane].pan) / 100.;
                [1. - pan.max(0.), 1. + pan.min(0.)].map(|g| g * 0.8)
            } else {
                target_lane_gains(&self.song, lane)
            };
            let automate = self.playing
                && !self.pattern_mode
                && self.song.lanes[lane].volume != Envelope::default();
            let mut cur = self.lane_gains[lane];
            let mut peak = [0f32; 2];
            for j in 0..n {
                for ch in 0..2 {
                    let diff = target[ch] - cur[ch];
                    if diff.abs() < 1e-6 {
                        cur[ch] = target[ch];
                    } else {
                        cur[ch] += diff * k;
                    }
                }
                let env = if automate {
                    self.song.lanes[lane]
                        .volume
                        .gain((start_cursor + j) % loop_len, bar_frames)
                } else {
                    1.
                };
                for ch in 0..2 {
                    let x = self.lane_buf[j][ch] * env * cur[ch];
                    peak[ch] = peak[ch].max(x.abs());
                    self.mix_buf[j][ch] += x;
                }
            }
            self.lane_gains[lane] = cur;
            *meter_slot = peak;
        }

        self.master_chain.process_block(
            &self.song.master_inserts,
            self.song.bpm,
            &mut self.mix_buf[..n],
        );

        let master_target = f32::from(self.song.master) * 0.01;
        let mut master = self.master_gain;
        let mut master_peak = [0f32; 2];
        for (dst, src) in out.iter_mut().zip(&self.mix_buf[..n]) {
            let diff = master_target - master;
            if diff.abs() < 1e-6 {
                master = master_target;
            } else {
                master += diff * k;
            }
            for ch in 0..2 {
                let x = master * src[ch] / (1. + src[ch].abs());
                master_peak[ch] = master_peak[ch].max(x.abs());
                dst[ch] = x;
            }
        }
        self.master_gain = master;
        meters[LANES] = master_peak;

        if let Some(mut dry) = self.dry_voice.take() {
            let mut active = true;
            for dst in out.iter_mut() {
                let sample = match &mut dry {
                    DrySource::Lane { lane, kind } => {
                        kind.next_frame(self.song.lanes[*lane].sample.as_ref())
                    }
                    DrySource::Direct {
                        frame,
                        total,
                        speed,
                    } => match &self.dry_sample {
                        Some(s) if *frame < *total => {
                            let val = s.frame_at(*frame, *total, *speed);
                            *frame += 1;
                            Some(val)
                        }
                        _ => None,
                    },
                };
                if let Some(s) = sample {
                    dst[0] += s[0] * PREVIEW_GAIN;
                    dst[1] += s[1] * PREVIEW_GAIN;
                } else {
                    active = false;
                    break;
                }
            }
            if active {
                self.dry_voice = Some(dry);
            }
        }

        meters
    }
}

fn target_lane_gains(song: &Song, index: usize) -> [f32; 2] {
    if !song.audible(index) {
        return [0.; 2];
    }
    let lane = &song.lanes[index];
    let pan = f32::from(lane.pan) / 100.;
    [1. - pan.max(0.), 1. + pan.min(0.)].map(|g| g * f32::from(lane.level) / 100.)
}
