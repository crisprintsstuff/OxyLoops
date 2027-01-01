//! Allocation-free block renderer sharing synthesis and insert DSP with offline export.
use crate::{
    Channel, Generator, Levels, MASTER_METER, MAX_CHANNELS, MAX_PATTERNS, Song, ZERO_LEVELS,
    effects::{Chain, ChainState, DelayState, EffectKind, MAX_SLOTS, ReverbState},
    step_frame, tone_params, tone_sample,
};
use oxyloops_engine::{DrumVoice, RATE, STEPS, frames, onset};
use std::array;

pub const BLOCK: usize = 256;
pub const MAX_VOICES: usize = 64;
const RELEASE_FRAMES: usize = 600;
const SMOOTH_MS: f32 = 5.0;
const LIVE_TONE_LIMIT: usize = RATE * 60;
const PREVIEW_GAIN: f32 = 0.55;

pub type SongKinds = [[Option<EffectKind>; MAX_SLOTS]; MAX_CHANNELS + 1];

pub fn song_kinds(song: &Song) -> SongKinds {
    let mut out = [[None; MAX_SLOTS]; MAX_CHANNELS + 1];
    for (dst, ch) in out.iter_mut().zip(&song.channels) {
        *dst = ch.inserts.kinds();
    }
    out[MASTER_METER] = song.master_inserts.kinds();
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
        pattern_index: u8,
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
            Self::SetMode {
                pattern_mode,
                pattern_index,
            } => 4 | (u64::from(pattern_mode) << 8) | (u64::from(pattern_index) << 16),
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
            4 if b1 <= 1 && usize::from(b2) < MAX_PATTERNS => Some(Self::SetMode {
                pattern_mode: b1 != 0,
                pattern_index: b2,
            }),
            5 if usize::from(b1) < MAX_CHANNELS && b2 < 24 && b3 <= 100 && b4 <= 1 => {
                Some(Self::LiveNoteOn {
                    lane: b1,
                    pitch: b2,
                    velocity: b3,
                    dry: b4 != 0,
                })
            }
            6 if usize::from(b1) < MAX_CHANNELS && b2 < 24 => Some(Self::LiveNoteOff {
                lane: b1,
                pitch: b2,
            }),
            7 => Some(Self::ReleaseAllLive),
            8 => Some(Self::StartDryPreview),
            9 => Some(Self::StopDryPreview),
            10 if usize::from(b1) < MAX_CHANNELS && b2 < 24 && b3 <= 100 => {
                Some(Self::AuditionNote {
                    lane: b1,
                    pitch: b2,
                    velocity: b3,
                })
            }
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
        let max_trash = MAX_SLOTS * (MAX_CHANNELS + 1);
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
    fn next_frame(&mut self, sample: Option<&crate::Sample>) -> Option<[f32; 2]> {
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
    channel_id: u32,
    channel_slot: usize,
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
    Channel {
        channel_id: u32,
        channel_slot: usize,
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
            Self::Channel { kind, .. } => match kind {
                VoiceKind::Sample { frame, total, .. } => {
                    (*frame as f32 / (*total).max(1) as f32).clamp(0., 1.)
                }
                VoiceKind::Tone { frame, length, .. } => {
                    (*frame as f32 / (*length).max(1) as f32).clamp(0., 1.)
                }
                VoiceKind::Drum(drum) => {
                    if drum.is_empty() {
                        1.
                    } else {
                        0.
                    }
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
    pattern_idx: usize,
    playing: bool,
    cursor: usize,
    bar_frames: usize,
    step_onsets: [usize; STEPS],
    next_step: usize,
    last_bar: usize,
    voices: [Option<Voice>; MAX_VOICES],
    next_slot: usize,
    lane_chains: Vec<ChainState>,
    empty_chain: Chain,
    master_chain: ChainState,
    lane_gains: [[f32; 2]; MAX_CHANNELS],
    master_gain: f32,
    smooth_k: f32,
    lane_buf: [[f32; 2]; BLOCK],
    mix_buf: [[f32; 2]; BLOCK],
    dry_sample: Option<crate::Sample>,
    dry_voice: Option<DrySource>,
}

impl LiveEngine {
    pub fn new(song: Song) -> Self {
        let bar_frames = frames(song.bpm);
        let step_onsets = array::from_fn(|s| onset(bar_frames, s, song.swing));
        let lane_chains = (0..MAX_CHANNELS)
            .map(|i| {
                song.channels.get(i).map_or_else(ChainState::default, |ch| {
                    ChainState::from_chain(&ch.inserts)
                })
            })
            .collect();
        let master_chain = ChainState::from_chain(&song.master_inserts);
        let lane_gains = array::from_fn(|i| {
            if i < song.channels.len() {
                target_channel_gains(&song, i)
            } else {
                [0.; 2]
            }
        });
        let master_gain = f32::from(song.master) * 0.01;
        let smooth_k = 1. - (-1. / (SMOOTH_MS * 0.001 * RATE as f32)).exp();
        Self {
            song,
            pattern_mode: false,
            pattern_idx: 0,
            playing: false,
            cursor: 0,
            bar_frames,
            step_onsets,
            next_step: 0,
            last_bar: 0,
            voices: array::from_fn(|_| None),
            next_slot: 0,
            lane_chains,
            empty_chain: Chain::default(),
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

    pub fn loop_bounds(&self) -> (usize, usize) {
        if self.pattern_mode {
            let bars = self
                .song
                .patterns
                .get(self.pattern_idx)
                .map_or(1, |p| p.bars);
            (0, self.bar_frames * bars)
        } else if let Some((start, end)) = self.song.loop_range {
            let bars = end.saturating_sub(start).max(1);
            (start * self.bar_frames, self.bar_frames * bars)
        } else {
            (0, self.bar_frames * self.song.bars)
        }
    }

    pub fn loop_len(&self) -> usize {
        self.loop_bounds().1
    }

    pub fn phase(&self) -> f64 {
        self.cursor as f64 / self.loop_len().max(1) as f64
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    fn sync_step_cursor(&mut self) {
        let (loop_start, _) = self.loop_bounds();
        let abs_frame = loop_start + self.cursor;
        let bar = abs_frame / self.bar_frames.max(1);
        let in_bar = abs_frame % self.bar_frames.max(1);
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
        let old_pat_bars = self.song.patterns.get(self.pattern_idx).map(|p| p.bars);
        let next_pat_idx = self
            .pattern_idx
            .min(update.song.patterns.len().saturating_sub(1));
        let new_pat_bars = update.song.patterns.get(next_pat_idx).map(|p| p.bars);
        let timing_changed = self.song.bpm != update.song.bpm
            || self.song.bars != update.song.bars
            || self.song.swing != update.song.swing
            || self.song.loop_range != update.song.loop_range
            || old_pat_bars != new_pat_bars;

        for (i, chain_state) in self.lane_chains.iter_mut().enumerate() {
            let chain = update
                .song
                .channels
                .get(i)
                .map_or(&self.empty_chain, |ch| &ch.inserts);
            chain_state.sync(
                chain,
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
        let old_song = &update.song;
        update.applied_kinds = song_kinds(&self.song);
        self.pattern_idx = next_pat_idx;

        for (i, gain) in self.lane_gains.iter_mut().enumerate() {
            if let Some(ch) = self.song.channels.get(i) {
                if old_song.channels.get(i).map(|c| c.id) != Some(ch.id) {
                    *gain = target_channel_gains(&self.song, i);
                }
            } else {
                *gain = [0.; 2];
            }
        }

        // Rebind active voices by stable `channel_id`; retire deleted or changed-source samples.
        for slot in &mut self.voices {
            let Some(v) = slot.as_mut() else {
                continue;
            };
            let Some(new_idx) = self.song.channels.iter().position(|c| c.id == v.channel_id) else {
                *slot = None;
                continue;
            };
            if matches!(v.kind, VoiceKind::Sample { .. }) {
                let old_sample = old_song
                    .channels
                    .iter()
                    .find(|c| c.id == v.channel_id)
                    .and_then(|c| c.sample.as_ref());
                let new_sample = self.song.channels[new_idx].sample.as_ref();
                if sample_changed(old_sample, new_sample) {
                    *slot = None;
                    continue;
                }
            }
            v.channel_slot = new_idx;
        }

        if let Some(DrySource::Channel {
            channel_id,
            channel_slot,
            kind,
        }) = &mut self.dry_voice
        {
            if let Some(new_idx) = self.song.channels.iter().position(|c| c.id == *channel_id) {
                if matches!(kind, VoiceKind::Sample { .. }) {
                    let old_sample = old_song
                        .channels
                        .iter()
                        .find(|c| c.id == *channel_id)
                        .and_then(|c| c.sample.as_ref());
                    let new_sample = self.song.channels[new_idx].sample.as_ref();
                    if sample_changed(old_sample, new_sample) {
                        self.dry_voice = None;
                    } else {
                        *channel_slot = new_idx;
                    }
                } else {
                    *channel_slot = new_idx;
                }
            } else {
                self.dry_voice = None;
            }
        }

        if timing_changed {
            self.bar_frames = frames(self.song.bpm);
            self.step_onsets = array::from_fn(|s| onset(self.bar_frames, s, self.song.swing));
            self.set_cursor_from_phase(old_phase);
        }
    }

    /// Replace the dry library preview sample without dropping the previous `Sample`
    /// on the audio thread.
    pub fn set_dry_sample(&mut self, incoming: &mut Option<crate::Sample>) {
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
        self.voices[self.next_slot] = Some(voice);
        self.next_slot = (self.next_slot + 1) % MAX_VOICES;
    }

    fn build_voice_kind(
        &self,
        ch: &Channel,
        pitch: u8,
        note_len_steps: Option<u16>,
        limit: usize,
    ) -> Option<VoiceKind> {
        let is_drum = ch.generator.drum_voice().is_some();
        if let Some(source) = &ch.sample {
            let semitones = i32::from(ch.tune) + i32::from(pitch);
            let eff_limit = if is_drum && note_len_steps == Some(1) {
                usize::MAX
            } else {
                limit
            };
            let (speed, total) = source.resampled_len(semitones, eff_limit);
            return (total > 0).then_some(VoiceKind::Sample {
                frame: 0,
                total,
                speed,
            });
        }
        if let Some(voice) = ch.generator.drum_voice() {
            let eff_tune = (i16::from(ch.tune) + i16::from(pitch)).clamp(-12, 12) as i8;
            Some(VoiceKind::Drum(DrumVoice::new(voice, eff_tune, ch.decay)))
        } else {
            let (omega, decay) = tone_params(ch.generator, pitch, ch);
            Some(VoiceKind::Tone {
                is_bass: ch.generator == Generator::Bass,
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
                self.sync_step_cursor();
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
            Command::SetMode {
                pattern_mode,
                pattern_index,
            } => {
                let phase = self.phase();
                self.pattern_mode = pattern_mode;
                self.pattern_idx =
                    usize::from(pattern_index).min(self.song.patterns.len().saturating_sub(1));
                self.set_cursor_from_phase(phase);
                self.release_sequencer_voices();
            }
            Command::LiveNoteOn {
                lane,
                pitch,
                velocity,
                dry,
            } => {
                let slot = usize::from(lane);
                let Some(ch) = self.song.channels.get(slot) else {
                    return;
                };
                let ch_id = ch.id;
                if dry {
                    let limit = if ch.sample.is_some() {
                        usize::MAX
                    } else {
                        RATE / 3
                    };
                    self.dry_voice = self.build_voice_kind(ch, pitch, None, limit).map(|kind| {
                        DrySource::Channel {
                            channel_id: ch_id,
                            channel_slot: slot,
                            kind,
                        }
                    });
                } else {
                    let limit = if ch.generator.drum_voice().is_some() || ch.sample.is_some() {
                        usize::MAX
                    } else {
                        LIVE_TONE_LIMIT
                    };
                    if let Some(kind) = self.build_voice_kind(ch, pitch, None, limit) {
                        self.spawn_voice(Voice {
                            channel_id: ch_id,
                            channel_slot: slot,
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
                let slot = usize::from(lane);
                let Some(ch_id) = self.song.channels.get(slot).map(|c| c.id) else {
                    return;
                };
                for v in self.voices.iter_mut().flatten() {
                    if v.channel_id == ch_id && v.origin == (VoiceOrigin::Live { pitch }) {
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
                let slot = usize::from(lane);
                let Some(ch) = self.song.channels.get(slot) else {
                    return;
                };
                let ch_id = ch.id;
                let limit = if ch.generator.drum_voice().is_some() {
                    usize::MAX
                } else {
                    RATE / 3
                };
                if let Some(kind) = self.build_voice_kind(ch, pitch, Some(1), limit) {
                    self.spawn_voice(Voice {
                        channel_id: ch_id,
                        channel_slot: slot,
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

    fn trigger_pattern_step(
        &mut self,
        pat_idx: usize,
        pat_step: usize,
        abs_step: usize,
        max_len_steps: usize,
        offset: usize,
    ) {
        let bar_frames = self.bar_frames;
        let swing = self.song.swing;
        let ch_count = self.song.channels.len();
        for ch_slot in 0..ch_count {
            let ch_id = self.song.channels[ch_slot].id;
            let note_count = self.song.patterns[pat_idx]
                .tracks
                .get(&ch_id)
                .map_or(0, Vec::len);
            for n_idx in 0..note_count {
                let note = self.song.patterns[pat_idx].tracks[&ch_id][n_idx];
                if usize::from(note.step) != pat_step {
                    continue;
                }
                let eff_len = usize::from(note.length).min(max_len_steps);
                let start = step_frame(bar_frames, swing, abs_step);
                let end = step_frame(bar_frames, swing, abs_step + eff_len);
                let limit = end.saturating_sub(start).max(1);
                let ch = &self.song.channels[ch_slot];
                if let Some(kind) = self.build_voice_kind(ch, note.pitch, Some(note.length), limit)
                {
                    self.spawn_voice(Voice {
                        channel_id: ch_id,
                        channel_slot: ch_slot,
                        gain: f32::from(note.velocity) * 0.01,
                        delay_frames: offset,
                        release_left: None,
                        origin: VoiceOrigin::Sequencer,
                        kind,
                    });
                }
            }
        }
    }

    fn trigger_step(&mut self, abs_bar: usize, step_in_bar: usize, offset: usize) {
        let abs_step = abs_bar * STEPS + step_in_bar;
        if self.pattern_mode {
            let pat_idx = self.pattern_idx;
            let Some(pat) = self.song.patterns.get(pat_idx) else {
                return;
            };
            let pat_steps = pat.steps();
            if abs_step < pat_steps {
                self.trigger_pattern_step(
                    pat_idx,
                    abs_step,
                    abs_step,
                    pat_steps - abs_step,
                    offset,
                );
            }
            return;
        }

        let song_steps = self.song.bars * STEPS;
        if abs_step >= song_steps {
            return;
        }
        let clip_count = self.song.clips.len();
        for c_idx in 0..clip_count {
            let clip = &self.song.clips[c_idx];
            if clip.muted
                || clip.track >= self.song.playlist_tracks.len()
                || self.song.playlist_tracks[clip.track].mute
            {
                continue;
            }
            let clip_end = (clip.start_step + clip.length_steps).min(song_steps);
            if abs_step < clip.start_step || abs_step >= clip_end {
                continue;
            }
            let pat_id = clip.pattern_id;
            let start_step = clip.start_step;
            let offset_steps = clip.offset_steps;
            let Some(pat_idx) = self.song.pattern_index(pat_id) else {
                continue;
            };
            let pat_steps = self.song.patterns[pat_idx].steps();
            let pat_step = (offset_steps + (abs_step - start_step)) % pat_steps;
            self.trigger_pattern_step(pat_idx, pat_step, abs_step, clip_end - abs_step, offset);
        }
    }

    pub fn render_block(&mut self, out: &mut [[f32; 2]]) -> BlockReport {
        let mut meters = ZERO_LEVELS;
        for chunk in out.chunks_mut(BLOCK) {
            let report = self.render_chunk(chunk);
            for (dst_bus, src_bus) in meters.iter_mut().zip(&report) {
                for (dst, &src) in dst_bus.iter_mut().zip(src_bus) {
                    *dst = dst.max(src);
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
        let (loop_start, loop_len) = self.loop_bounds();
        let loop_len = loop_len.max(1);
        let bar_frames = self.bar_frames.max(1);
        let start_abs = loop_start + self.cursor;

        if self.playing {
            for f in 0..n {
                let abs_frame = loop_start + self.cursor;
                let bar = abs_frame / bar_frames;
                let in_bar = abs_frame % bar_frames;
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
        let mut meters = ZERO_LEVELS;
        let k = self.smooth_k;
        let ch_count = self.song.channels.len().min(MAX_CHANNELS);

        for (slot_idx, meter_slot) in meters.iter_mut().enumerate().take(ch_count) {
            self.lane_buf[..n].fill([0.; 2]);
            let mut has_live = false;
            let source = self.song.channels[slot_idx].sample.as_ref();
            for voice_slot in &mut self.voices {
                let Some(voice) = voice_slot.as_mut() else {
                    continue;
                };
                if voice.channel_slot != slot_idx {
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
                    *voice_slot = None;
                }
            }

            let ch = &self.song.channels[slot_idx];
            self.lane_chains[slot_idx].process_block(
                &ch.inserts,
                self.song.bpm,
                &mut self.lane_buf[..n],
            );

            let audible = self.song.audible(slot_idx);
            let target = if !audible && !self.playing && has_live {
                let pan = f32::from(ch.pan) / 100.;
                [1. - pan.max(0.), 1. + pan.min(0.)].map(|g| g * 0.8)
            } else {
                target_channel_gains(&self.song, slot_idx)
            };
            let automate = self.playing && !self.pattern_mode && !ch.volume.is_neutral();
            let mut cur = self.lane_gains[slot_idx];
            let mut peak = [0f32; 2];
            for j in 0..n {
                for c in 0..2 {
                    let diff = target[c] - cur[c];
                    if diff.abs() < 1e-6 {
                        cur[c] = target[c];
                    } else {
                        cur[c] += diff * k;
                    }
                }
                let env = if automate {
                    let pos = loop_start + ((start_abs - loop_start) + j) % loop_len;
                    ch.volume.gain(pos, bar_frames)
                } else {
                    1.
                };
                for c in 0..2 {
                    let x = self.lane_buf[j][c] * env * cur[c];
                    peak[c] = peak[c].max(x.abs());
                    self.mix_buf[j][c] += x;
                }
            }
            self.lane_gains[slot_idx] = cur;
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
            for c in 0..2 {
                let x = master * src[c] / (1. + src[c].abs());
                master_peak[c] = master_peak[c].max(x.abs());
                dst[c] = x;
            }
        }
        self.master_gain = master;
        meters[MASTER_METER] = master_peak;

        if let Some(mut dry) = self.dry_voice.take() {
            let mut active = true;
            for dst in out.iter_mut() {
                let sample = match &mut dry {
                    DrySource::Channel {
                        channel_slot, kind, ..
                    } => {
                        let src = self
                            .song
                            .channels
                            .get(*channel_slot)
                            .and_then(|c| c.sample.as_ref());
                        kind.next_frame(src)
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

fn sample_changed(a: Option<&crate::Sample>, b: Option<&crate::Sample>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => !x.same_source(y) || x.start != y.start || x.end != y.end,
        (None, None) => false,
        _ => true,
    }
}

fn target_channel_gains(song: &Song, index: usize) -> [f32; 2] {
    if !song.audible(index) {
        return [0.; 2];
    }
    let ch = &song.channels[index];
    let pan = f32::from(ch.pan) / 100.;
    [1. - pan.max(0.), 1. + pan.min(0.)].map(|g| g * f32::from(ch.level) / 100.)
}
