//! Allocation-free block renderer sharing synthesis and insert DSP with offline export.
use crate::{
    AutomationTarget, Channel, Clip, Generator, Levels, MASTER_METER, MAX_AUDIO_CLIPS,
    MAX_CHANNELS, MAX_MIXER_TRACKS, MAX_PATTERNS, MAX_PITCH, MAX_SENDS, Note, ROOT_PITCH, Song,
    StretchMode, StretchedAudio, TICKS_PER_BAR, TICKS_PER_STEP, ZERO_LEVELS, auto_cutoff_hz,
    auto_res_value,
    effects::{Chain, ChainState, DelayState, EffectKind, MAX_SLOTS, ReverbState},
    fader_to_gain, normalized_to_fader_gain, pan_gains_f32,
    plugin::{
        MAX_RT_NOTES, PluginNoteEvent, PluginRtBridge, channel_binding_id,
        master_insert_binding_id, track_insert_binding_id,
    },
    synth::{CHOKE_FADE_FRAMES, EnvelopeState, SynthVoice, pan_gains},
    tick_frame, tone_params, tone_sample,
};
use oxyloops_engine::{DrumVoice, RATE, frames};
use std::{array, collections::HashMap, sync::Arc};

pub const BLOCK: usize = 256;
pub const MAX_VOICES: usize = 64;
const RELEASE_FRAMES: usize = 600;
const SMOOTH_MS: f32 = 5.0;
const LIVE_TONE_LIMIT: usize = RATE * 60;
const PREVIEW_GAIN: f32 = 0.55;

pub type SongKinds = [[Option<EffectKind>; MAX_SLOTS]; MAX_MIXER_TRACKS + 1];

pub fn song_kinds(song: &Song) -> SongKinds {
    let mut out = [[None; MAX_SLOTS]; MAX_MIXER_TRACKS + 1];
    for (dst, trk) in out.iter_mut().zip(&song.mixer_tracks) {
        *dst = trk.inserts.kinds();
    }
    out[MASTER_METER] = song.master_inserts.kinds();
    out
}

/// Precomputed flat routing and automation-activity flags built off the audio thread.
#[derive(Clone, Copy, Debug)]
pub struct RoutingTable {
    track_order: [usize; MAX_MIXER_TRACKS],
    track_order_len: usize,
    channel_track_idx: [usize; MAX_CHANNELS],
    send_targets: [[Option<(usize, u8, bool)>; MAX_SENDS]; MAX_MIXER_TRACKS],
    send_has_auto: [[bool; MAX_SENDS]; MAX_MIXER_TRACKS],
    track_needs_sc: [bool; MAX_MIXER_TRACKS],
    track_has_auto_level: [bool; MAX_MIXER_TRACKS],
    track_has_auto_pan: [bool; MAX_MIXER_TRACKS],
    track_has_auto_insert: [bool; MAX_MIXER_TRACKS],
    track_can_sc_send: [bool; MAX_MIXER_TRACKS],
    ch_has_auto_level: [bool; MAX_CHANNELS],
    ch_has_auto_pan: [bool; MAX_CHANNELS],
    ch_has_synth_auto: [bool; MAX_CHANNELS],
    has_master_auto: bool,
    audio_clips: [(usize, usize, usize); MAX_AUDIO_CLIPS],
    audio_clip_len: usize,
}

impl RoutingTable {
    pub fn build(song: &Song) -> Self {
        let trk_count = song.mixer_tracks.len().min(MAX_MIXER_TRACKS);
        let ch_count = song.channels.len().min(MAX_CHANNELS);
        let mut track_order = [0usize; MAX_MIXER_TRACKS];
        let order = song
            .mixer_topological_order()
            .unwrap_or_else(|_| (0..trk_count).collect());
        let track_order_len = order.len().min(MAX_MIXER_TRACKS);
        for (dst, &src) in track_order.iter_mut().zip(&order) {
            *dst = src;
        }

        let mut channel_track_idx = [0usize; MAX_CHANNELS];
        let mut ch_has_auto_level = [false; MAX_CHANNELS];
        let mut ch_has_auto_pan = [false; MAX_CHANNELS];
        let mut ch_has_synth_auto = [false; MAX_CHANNELS];
        for (i, ch) in song.channels.iter().enumerate().take(ch_count) {
            channel_track_idx[i] = song.mixer_track_index(ch.mixer_track).unwrap_or(0);
            for clip in &song.auto_clips {
                if clip.muted {
                    continue;
                }
                match clip.target {
                    AutomationTarget::ChannelLevel { channel_id } if channel_id == ch.id => {
                        ch_has_auto_level[i] = true;
                    }
                    AutomationTarget::ChannelPan { channel_id } if channel_id == ch.id => {
                        ch_has_auto_pan[i] = true;
                    }
                    AutomationTarget::SynthCutoff { channel_id }
                    | AutomationTarget::SynthResonance { channel_id }
                        if channel_id == ch.id && ch.generator == Generator::Synth =>
                    {
                        ch_has_synth_auto[i] = true;
                    }
                    _ => {}
                }
            }
        }

        let mut track_needs_sc = [false; MAX_MIXER_TRACKS];
        let mut track_has_auto_level = [false; MAX_MIXER_TRACKS];
        let mut track_has_auto_pan = [false; MAX_MIXER_TRACKS];
        let mut track_has_auto_insert = [false; MAX_MIXER_TRACKS];
        for (i, trk) in song.mixer_tracks.iter().enumerate().take(trk_count) {
            track_needs_sc[i] = trk.inserts.has_sidechain();
            for clip in &song.auto_clips {
                if clip.muted {
                    continue;
                }
                match clip.target {
                    AutomationTarget::TrackLevel { track_id } if track_id == trk.id => {
                        track_has_auto_level[i] = true;
                    }
                    AutomationTarget::TrackPan { track_id } if track_id == trk.id => {
                        track_has_auto_pan[i] = true;
                    }
                    AutomationTarget::InsertParam { track_id, .. } if track_id == trk.id => {
                        track_has_auto_insert[i] = true;
                    }
                    _ => {}
                }
            }
        }

        let mut send_targets = [[None; MAX_SENDS]; MAX_MIXER_TRACKS];
        let mut send_has_auto = [[false; MAX_SENDS]; MAX_MIXER_TRACKS];
        let mut track_can_sc_send = [false; MAX_MIXER_TRACKS];
        for (i, trk) in song.mixer_tracks.iter().enumerate().take(trk_count) {
            for (s_idx, send) in trk.sends.iter().enumerate().take(MAX_SENDS) {
                if let Some(dst_idx) = song.mixer_track_index(send.to_track) {
                    send_targets[i][s_idx] = Some((dst_idx, send.amount, send.sidechain));
                    if send.sidechain
                        && track_needs_sc[dst_idx]
                        && !trk.mute
                        && (trk.level > 0 || track_has_auto_level[i])
                    {
                        track_can_sc_send[i] = true;
                    }
                    send_has_auto[i][s_idx] = song.auto_clips.iter().any(|c| {
                        !c.muted
                            && c.target
                                == AutomationTarget::TrackSend {
                                    track_id: trk.id,
                                    to_track: send.to_track,
                                }
                    });
                }
            }
        }

        let has_master_auto = song
            .auto_clips
            .iter()
            .any(|c| !c.muted && c.target == AutomationTarget::MasterLevel);

        let mut audio_clips = [(0usize, 0usize, 0usize); MAX_AUDIO_CLIPS];
        let mut audio_clip_len = 0usize;
        for (ac_idx, ac) in song.audio_clips.iter().enumerate() {
            if audio_clip_len >= MAX_AUDIO_CLIPS {
                break;
            }
            if !ac.muted
                && ac.gain > 0
                && ac.track < song.playlist_tracks.len()
                && !song.playlist_tracks[ac.track].mute
                && let (Some(asset_idx), Some(trk_idx)) = (
                    song.audio_asset_index(ac.asset_id),
                    song.mixer_track_index(ac.mixer_track),
                )
            {
                audio_clips[audio_clip_len] = (ac_idx, asset_idx, trk_idx);
                audio_clip_len += 1;
            }
        }

        Self {
            track_order,
            track_order_len,
            channel_track_idx,
            send_targets,
            send_has_auto,
            track_needs_sc,
            track_has_auto_level,
            track_has_auto_pan,
            track_has_auto_insert,
            track_can_sc_send,
            ch_has_auto_level,
            ch_has_auto_pan,
            ch_has_synth_auto,
            has_master_auto,
            audio_clips,
            audio_clip_len,
        }
    }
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
    SetMetronome(bool),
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
            Self::SetMetronome(on) => 11 | (u64::from(on) << 8),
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
            5 if usize::from(b1) < MAX_CHANNELS && b2 <= MAX_PITCH && b3 <= 100 && b4 <= 1 => {
                Some(Self::LiveNoteOn {
                    lane: b1,
                    pitch: b2,
                    velocity: b3,
                    dry: b4 != 0,
                })
            }
            6 if usize::from(b1) < MAX_CHANNELS && b2 <= MAX_PITCH => Some(Self::LiveNoteOff {
                lane: b1,
                pitch: b2,
            }),
            7 => Some(Self::ReleaseAllLive),
            8 => Some(Self::StartDryPreview),
            9 => Some(Self::StopDryPreview),
            10 if usize::from(b1) < MAX_CHANNELS && b2 <= MAX_PITCH && b3 <= 100 => {
                Some(Self::AuditionNote {
                    lane: b1,
                    pitch: b2,
                    velocity: b3,
                })
            }
            11 if b1 <= 1 => Some(Self::SetMetronome(b1 != 0)),
            _ => None,
        }
    }
}

/// Pre-allocated song snapshot, stretched audio buffers, and insert buffers ready to swap
/// into `LiveEngine`. Retired buffers leave inside `update` so the audio callback never drops memory.
pub struct PreparedUpdate {
    pub song: Song,
    pub routing: RoutingTable,
    pub stretched_clips: Vec<Option<Arc<StretchedAudio>>>,
    pub new_delays: Vec<DelayState>,
    pub trash_delays: Vec<DelayState>,
    pub new_reverbs: Vec<ReverbState>,
    pub trash_reverbs: Vec<ReverbState>,
    pub applied_kinds: SongKinds,
}

type StretchCacheKey = (u32, usize, u32, u32, i8);

fn build_stretched_clips(
    song: &Song,
    routing: &RoutingTable,
    cache: &mut HashMap<StretchCacheKey, Arc<StretchedAudio>>,
) -> Vec<Option<Arc<StretchedAudio>>> {
    let mut out = vec![None; MAX_AUDIO_CLIPS];
    for (r_i, slot) in out.iter_mut().enumerate().take(routing.audio_clip_len) {
        let (ac_idx, asset_idx, _) = routing.audio_clips[r_i];
        let (Some(ac), Some(asset)) = (
            song.audio_clips.get(ac_idx),
            song.audio_assets.get(asset_idx),
        ) else {
            continue;
        };
        if ac.stretch_mode == StretchMode::Stretch
            && ((ac.stretch_ratio - 1.0).abs() >= 1e-4 || ac.pitch_semitones != 0)
        {
            let key: StretchCacheKey = (
                asset.id,
                asset.frames(),
                asset.rate,
                ac.stretch_ratio.to_bits(),
                ac.pitch_semitones,
            );
            if let Some(hit) = cache.get(&key) {
                *slot = Some(hit.clone());
            } else {
                let built =
                    crate::stretch::stretch_asset(asset, ac.stretch_ratio, ac.pitch_semitones);
                if cache.len() >= 32 {
                    cache.clear();
                }
                cache.insert(key, built.clone());
                *slot = Some(built);
            }
        }
    }
    out
}

/// Tracks the last insert topology confirmed by `LiveEngine` and caches WSOLA stretched
/// audio clips so the worker allocates off the audio thread.
pub struct UpdatePreparer {
    confirmed_kinds: SongKinds,
    stretch_cache: HashMap<StretchCacheKey, Arc<StretchedAudio>>,
}

impl UpdatePreparer {
    pub fn new(initial: &Song) -> Self {
        Self {
            confirmed_kinds: song_kinds(initial),
            stretch_cache: HashMap::new(),
        }
    }

    pub fn confirm(&mut self, applied: SongKinds) {
        self.confirmed_kinds = applied;
    }

    pub fn prepare(&mut self, song: Song) -> PreparedUpdate {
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
        let routing = RoutingTable::build(&song);
        let stretched_clips = build_stretched_clips(&song, &routing, &mut self.stretch_cache);
        let max_trash = MAX_SLOTS * (MAX_MIXER_TRACKS + 1);
        PreparedUpdate {
            song,
            routing,
            stretched_clips,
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
    Drum {
        voice: DrumVoice,
        env: Option<EnvelopeState>,
    },
    Tone {
        is_bass: bool,
        frame: usize,
        length: usize,
        phase: f64,
        omega: f32,
        decay: f32,
        pitch: f32,
        tune: i8,
        slide_step: f32,
        slide_left: usize,
        slide_target: f32,
        env: Option<EnvelopeState>,
    },
    Sample {
        pos: f64,
        frame: usize,
        total: usize,
        speed: f64,
        pitch: f32,
        tune: i8,
        slide_step: f32,
        slide_left: usize,
        slide_target: f32,
        env: Option<EnvelopeState>,
    },
    Slice {
        start: usize,
        end: usize,
        pos: f64,
        frame: usize,
        total: usize,
        speed: f64,
        gain: f32,
        reverse: bool,
        declick_frames: f32,
        env: Option<EnvelopeState>,
    },
    Synth(SynthVoice),
}

impl VoiceKind {
    fn has_envelope(&self) -> bool {
        match self {
            Self::Drum { env, .. }
            | Self::Tone { env, .. }
            | Self::Sample { env, .. }
            | Self::Slice { env, .. } => env.is_some(),
            Self::Synth(_) => true,
        }
    }

    fn is_released(&self) -> bool {
        match self {
            Self::Drum { env, .. }
            | Self::Tone { env, .. }
            | Self::Sample { env, .. }
            | Self::Slice { env, .. } => env.as_ref().is_some_and(EnvelopeState::is_released),
            Self::Synth(sv) => sv.is_released(),
        }
    }

    fn release(&mut self) {
        match self {
            Self::Drum { env, .. }
            | Self::Tone { env, .. }
            | Self::Sample { env, .. }
            | Self::Slice { env, .. } => {
                if let Some(e) = env {
                    e.release();
                }
            }
            Self::Synth(sv) => sv.release(),
        }
    }

    fn start_slide(&mut self, target_pitch: f32, frames: usize) {
        let n = frames.max(1);
        match self {
            Self::Drum { .. } | Self::Slice { .. } => {}
            Self::Tone {
                pitch,
                slide_step,
                slide_left,
                slide_target,
                ..
            }
            | Self::Sample {
                pitch,
                slide_step,
                slide_left,
                slide_target,
                ..
            } => {
                *slide_target = target_pitch;
                *slide_step = (target_pitch - *pitch) / n as f32;
                *slide_left = n;
            }
            Self::Synth(sv) => sv.start_slide(target_pitch, n),
        }
    }

    fn next_frame(&mut self, sample: Option<&crate::Sample>) -> Option<[f32; 2]> {
        match self {
            Self::Drum { voice, env } => {
                let raw = voice.next_sample()?;
                let gain = match env {
                    Some(e) => e.next_sample()?,
                    None => 1.,
                };
                let s = raw * gain;
                Some([s, s])
            }
            Self::Tone {
                is_bass,
                frame,
                length,
                phase,
                omega,
                decay,
                pitch,
                tune,
                slide_step,
                slide_left,
                slide_target,
                env,
            } => {
                if *slide_left > 0 {
                    *slide_left -= 1;
                    if *slide_left == 0 {
                        *pitch = *slide_target;
                    } else {
                        *pitch += *slide_step;
                    }
                    *omega = tone_params(*pitch, *tune, 50).0;
                }
                if let Some(e) = env {
                    let gain = e.next_sample()?;
                    let s =
                        tone_sample(*is_bass, *frame, *length, *phase as f32, *decay, false) * gain;
                    *frame += 1;
                    *phase += f64::from(*omega);
                    Some([s, s])
                } else {
                    if *frame >= *length {
                        return None;
                    }
                    let s = tone_sample(*is_bass, *frame, *length, *phase as f32, *decay, true);
                    *frame += 1;
                    *phase += f64::from(*omega);
                    Some([s, s])
                }
            }
            Self::Sample {
                pos,
                frame,
                total,
                speed,
                pitch,
                tune,
                slide_step,
                slide_left,
                slide_target,
                env,
            } => {
                let source = sample?;
                if *slide_left > 0 {
                    *slide_left -= 1;
                    if *slide_left == 0 {
                        *pitch = *slide_target;
                    } else {
                        *pitch += *slide_step;
                    }
                    *speed = source.speed_for(*pitch + f32::from(*tune) - f32::from(ROOT_PITCH));
                }
                if let Some(e) = env {
                    if *pos >= (source.end - source.start) as f64 {
                        return None;
                    }
                    let gain = e.next_sample()?;
                    let s = source.sample_at_pos(*pos);
                    *pos += *speed;
                    *frame += 1;
                    Some([s[0] * gain, s[1] * gain])
                } else {
                    if *frame >= *total {
                        return None;
                    }
                    let s = source.frame_at_pos(*pos, *frame, *total);
                    *pos += *speed;
                    *frame += 1;
                    Some(s)
                }
            }
            Self::Slice {
                start,
                end,
                pos,
                frame,
                total,
                speed,
                gain,
                reverse,
                declick_frames,
                env,
            } => {
                let source = sample?;
                if *end <= *start || *pos >= (*end - *start) as f64 {
                    return None;
                }
                let env_gain = if let Some(e) = env {
                    e.next_sample()?
                } else {
                    if *frame >= *total {
                        return None;
                    }
                    1.
                };
                let abs_pos = if *reverse {
                    (*end as f64 - 1. - *pos).max(*start as f64)
                } else {
                    (*start as f64 + *pos).min(*end as f64 - 1.)
                };
                let raw = source.sample_at_abs_pos(abs_pos);
                let declick = if *declick_frames <= 0. {
                    1.
                } else {
                    let fade_in = (*frame as f32 / *declick_frames).min(1.);
                    let fade_out =
                        (total.saturating_sub(*frame + 1) as f32 / *declick_frames).min(1.);
                    fade_in * fade_out
                };
                let g = *gain * env_gain * declick;
                *pos += *speed;
                *frame += 1;
                Some([raw[0] * g, raw[1] * g])
            }
            Self::Synth(sv) => sv.next_frame(),
        }
    }
}

#[derive(Clone, Debug)]
struct Voice {
    channel_id: u32,
    channel_slot: usize,
    gain: [f32; 2],
    trigger_frame: usize,
    delay_frames: usize,
    release_left: Option<usize>,
    choke_delay: usize,
    choke_left: Option<usize>,
    pending_slide: Option<(usize, f32, usize)>,
    origin: VoiceOrigin,
    kind: VoiceKind,
}

impl Voice {
    fn is_released(&self) -> bool {
        self.release_left.is_some() || self.kind.is_released()
    }

    fn release(&mut self) {
        if self.kind.has_envelope() {
            self.kind.release();
        } else if self.release_left.is_none() {
            self.release_left = Some(RELEASE_FRAMES);
        }
    }

    fn choke(&mut self, offset: usize) {
        if self.choke_left.is_none() {
            self.choke_delay = offset;
            self.choke_left = Some(CHOKE_FADE_FRAMES);
        }
    }
}

fn step_voice(voice: &mut Voice, source: Option<&crate::Sample>, buf: &mut [[f32; 2]]) -> bool {
    let n = buf.len();
    let start = voice.delay_frames.min(n);
    voice.delay_frames = voice.delay_frames.saturating_sub(n);
    let mut done = false;
    let mut choke_started = voice.choke_left.is_some() && voice.choke_delay == 0;
    for (f, frame) in buf.iter_mut().enumerate() {
        if let Some((slide_at, target, slide_frames)) = voice.pending_slide
            && f == slide_at
        {
            voice.pending_slide = None;
            voice.kind.start_slide(target, slide_frames);
        }
        if voice.choke_left.is_some() && f == voice.choke_delay {
            choke_started = true;
        }
        if f < start {
            continue;
        }
        let Some(sample) = voice.kind.next_frame(source) else {
            done = true;
            break;
        };
        let mut fade = 1f32;
        if let Some(left) = &mut voice.release_left {
            if *left == 0 {
                done = true;
                break;
            }
            fade *= *left as f32 / RELEASE_FRAMES as f32;
            *left -= 1;
        }
        if choke_started && let Some(left) = &mut voice.choke_left {
            if *left == 0 {
                done = true;
                break;
            }
            fade *= *left as f32 / CHOKE_FADE_FRAMES as f32;
            *left -= 1;
        }
        frame[0] += sample[0] * voice.gain[0] * fade;
        frame[1] += sample[1] * voice.gain[1] * fade;
    }
    if let Some((slide_at, _, _)) = &mut voice.pending_slide {
        *slide_at = slide_at.saturating_sub(n);
    }
    if voice.choke_left.is_some() {
        voice.choke_delay = voice.choke_delay.saturating_sub(n);
    }
    done
}

fn build_voice_kind(
    ch: &Channel,
    pitch: u8,
    note_len_ticks: Option<u32>,
    limit: usize,
) -> Option<VoiceKind> {
    let is_drum = ch.generator.drum_voice().is_some();
    if let Some(source) = &ch.sample {
        if ch.slicer.enabled && !ch.slicer.slices.is_empty() {
            let rel = i32::from(pitch) - i32::from(ch.slicer.root_note);
            if rel < 0 || rel as usize >= ch.slicer.slices.len() {
                return None;
            }
            let slice_idx = rel as usize;
            let (s_start, s_end) = ch.slicer.slice_bounds(source, slice_idx)?;
            let slice = &ch.slicer.slices[slice_idx];
            let speed = source.speed_for(f32::from(ch.tune) + f32::from(slice.pitch));
            let slice_frames = ((s_end - s_start) as f64 / speed).ceil() as usize;
            let total = if ch.envelope.enabled {
                slice_frames.max(1)
            } else {
                limit.min(slice_frames).max(1)
            };
            let env = ch
                .envelope
                .enabled
                .then(|| EnvelopeState::new(&ch.envelope, limit.max(1)));
            return Some(VoiceKind::Slice {
                start: s_start,
                end: s_end,
                pos: 0.,
                frame: 0,
                total,
                speed,
                gain: fader_to_gain(slice.gain),
                reverse: slice.reverse,
                declick_frames: (f32::from(ch.slicer.declick_ms) * 48.).max(0.),
                env,
            });
        }
        let semis = i32::from(ch.tune) + i32::from(pitch) - i32::from(ROOT_PITCH);
        let eff_limit = if is_drum
            && note_len_ticks.is_some_and(|l| l as usize <= TICKS_PER_STEP)
            && !ch.envelope.enabled
        {
            usize::MAX
        } else {
            limit
        };
        let (speed, total) = source.resampled_len(semis, eff_limit);
        let env = ch
            .envelope
            .enabled
            .then(|| EnvelopeState::new(&ch.envelope, eff_limit.max(1)));
        return (total > 0 || env.is_some()).then_some(VoiceKind::Sample {
            pos: 0.,
            frame: 0,
            total,
            speed,
            pitch: f32::from(pitch),
            tune: ch.tune,
            slide_step: 0.,
            slide_left: 0,
            slide_target: f32::from(pitch),
            env,
        });
    }
    if ch.generator == Generator::Plugin {
        return None;
    }
    if ch.generator == Generator::Synth {
        return Some(VoiceKind::Synth(SynthVoice::new(
            ch.synth,
            &ch.envelope,
            pitch,
            ch.tune,
            limit.max(1),
        )));
    }
    if let Some(voice) = ch.generator.drum_voice() {
        let off = i32::from(pitch) - i32::from(ROOT_PITCH);
        let eff_tune = (i32::from(ch.tune) + off).clamp(-12, 12) as i8;
        let drum = DrumVoice::new(voice, eff_tune, ch.decay);
        let env = ch
            .envelope
            .enabled
            .then(|| EnvelopeState::new(&ch.envelope, limit.max(1)));
        Some(VoiceKind::Drum { voice: drum, env })
    } else {
        let (omega, decay) = tone_params(f32::from(pitch), ch.tune, ch.decay);
        let env = ch
            .envelope
            .enabled
            .then(|| EnvelopeState::new(&ch.envelope, limit.max(1)));
        Some(VoiceKind::Tone {
            is_bass: ch.generator == Generator::Bass,
            frame: 0,
            length: limit.max(1),
            phase: 0.,
            omega,
            decay,
            pitch: f32::from(pitch),
            tune: ch.tune,
            slide_step: 0.,
            slide_left: 0,
            slide_target: f32::from(pitch),
            env,
        })
    }
}

// Kept inline (never boxed) so audition previews allocate nothing on the audio callback.
#[allow(clippy::large_enum_variant)]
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
                VoiceKind::Sample { frame, total, .. } | VoiceKind::Slice { frame, total, .. } => {
                    (*frame as f32 / (*total).max(1) as f32).clamp(0., 1.)
                }
                VoiceKind::Tone { frame, length, .. } => {
                    (*frame as f32 / (*length).max(1) as f32).clamp(0., 1.)
                }
                VoiceKind::Drum { voice, .. } => {
                    if voice.is_empty() {
                        1.
                    } else {
                        0.
                    }
                }
                VoiceKind::Synth(sv) => sv.phase_progress(),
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
    routing: RoutingTable,
    pattern_mode: bool,
    pattern_idx: usize,
    playing: bool,
    cursor: usize,
    total_frames: usize,
    bar_frames: usize,
    tick_onsets: [usize; TICKS_PER_BAR],
    next_tick: usize,
    last_bar: usize,
    voices: [Option<Voice>; MAX_VOICES],
    next_slot: usize,
    track_chains: Vec<ChainState>,
    empty_chain: Chain,
    master_chain: ChainState,
    ch_gains: [[f32; 2]; MAX_CHANNELS],
    track_gains: [[f32; 2]; MAX_MIXER_TRACKS],
    master_gain: f32,
    smooth_k: f32,
    lane_buf: [[f32; 2]; BLOCK],
    track_bufs: Vec<[[f32; 2]; BLOCK]>,
    sc_bufs: Vec<[[f32; 2]; BLOCK]>,
    mix_buf: [[f32; 2]; BLOCK],
    dry_sample: Option<crate::Sample>,
    dry_voice: Option<DrySource>,
    metronome: bool,
    metro_phase: f32,
    metro_env: f32,
    metro_freq: f32,
    metro_delay: usize,
    stretched_clips: Vec<Option<Arc<StretchedAudio>>>,
    plugin_bridge: Option<Arc<PluginRtBridge>>,
    plugin_notes: [[PluginNoteEvent; MAX_RT_NOTES]; MAX_CHANNELS],
    plugin_note_counts: [usize; MAX_CHANNELS],
}

impl LiveEngine {
    pub fn new(song: Song) -> Self {
        let routing = RoutingTable::build(&song);
        let bar_frames = frames(song.bpm);
        let tick_onsets = array::from_fn(|t| tick_frame(bar_frames, song.swing, t));
        let track_chains = (0..MAX_MIXER_TRACKS)
            .map(|i| {
                song.mixer_tracks
                    .get(i)
                    .map_or_else(ChainState::default, |trk| {
                        ChainState::from_chain(&trk.inserts)
                    })
            })
            .collect();
        let master_chain = ChainState::from_chain(&song.master_inserts);
        let ch_gains = array::from_fn(|i| {
            if i < song.channels.len() {
                target_channel_gains(&song, i)
            } else {
                [0.; 2]
            }
        });
        let track_gains = array::from_fn(|i| {
            if i < song.mixer_tracks.len()
                && (song.track_audible(i) || routing.track_can_sc_send[i])
            {
                let trk = &song.mixer_tracks[i];
                pan_gains(trk.pan).map(|g| g * fader_to_gain(trk.level))
            } else {
                [0.; 2]
            }
        });
        let master_gain = fader_to_gain(song.master);
        let smooth_k = 1. - (-1. / (SMOOTH_MS * 0.001 * RATE as f32)).exp();
        let mut cache = HashMap::new();
        let stretched_clips = build_stretched_clips(&song, &routing, &mut cache);
        Self {
            song,
            routing,
            pattern_mode: false,
            pattern_idx: 0,
            playing: false,
            cursor: 0,
            total_frames: 0,
            bar_frames,
            tick_onsets,
            next_tick: 0,
            last_bar: 0,
            voices: array::from_fn(|_| None),
            next_slot: 0,
            track_chains,
            empty_chain: Chain::default(),
            master_chain,
            ch_gains,
            track_gains,
            master_gain,
            smooth_k,
            lane_buf: [[0.; 2]; BLOCK],
            track_bufs: vec![[[0.; 2]; BLOCK]; MAX_MIXER_TRACKS],
            sc_bufs: vec![[[0.; 2]; BLOCK]; MAX_MIXER_TRACKS],
            mix_buf: [[0.; 2]; BLOCK],
            dry_sample: None,
            dry_voice: None,
            metronome: false,
            metro_phase: 0.,
            metro_env: 0.,
            metro_freq: 800.,
            metro_delay: 0,
            stretched_clips,
            plugin_bridge: None,
            plugin_notes: [[PluginNoteEvent {
                frame_offset: 0,
                pitch: 0,
                velocity: 0,
                is_note_on: false,
            }; MAX_RT_NOTES]; MAX_CHANNELS],
            plugin_note_counts: [0; MAX_CHANNELS],
        }
    }

    pub fn set_plugin_bridge(&mut self, bridge: Option<Arc<PluginRtBridge>>) {
        self.plugin_bridge = bridge;
    }

    fn queue_plugin_note(&mut self, slot: usize, ev: PluginNoteEvent) {
        if slot >= MAX_CHANNELS {
            return;
        }
        let c = self.plugin_note_counts[slot];
        if c < MAX_RT_NOTES {
            self.plugin_notes[slot][c] = ev;
            self.plugin_note_counts[slot] = c + 1;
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

    fn sync_tick_cursor(&mut self) {
        let (loop_start, _) = self.loop_bounds();
        let abs_frame = loop_start + self.cursor;
        let bar = abs_frame / self.bar_frames.max(1);
        let in_bar = abs_frame % self.bar_frames.max(1);
        self.last_bar = bar;
        self.next_tick = self
            .tick_onsets
            .iter()
            .position(|&pos| pos >= in_bar)
            .unwrap_or(TICKS_PER_BAR);
    }

    fn set_cursor_from_phase(&mut self, phase: f64) {
        let len = self.loop_len().max(1);
        self.cursor = ((phase.clamp(0., 0.999_999)) * len as f64) as usize % len;
        self.sync_tick_cursor();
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

        for (i, chain_state) in self.track_chains.iter_mut().enumerate() {
            let chain = update
                .song
                .mixer_tracks
                .get(i)
                .map_or(&self.empty_chain, |trk| &trk.inserts);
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
        std::mem::swap(&mut self.stretched_clips, &mut update.stretched_clips);
        self.routing = update.routing;
        let old_song = &update.song;
        update.applied_kinds = song_kinds(&self.song);
        self.pattern_idx = next_pat_idx;

        for (i, gain) in self.ch_gains.iter_mut().enumerate() {
            if let Some(ch) = self.song.channels.get(i) {
                if old_song.channels.get(i).map(|c| c.id) != Some(ch.id) {
                    *gain = target_channel_gains(&self.song, i);
                }
            } else {
                *gain = [0.; 2];
            }
        }
        for (i, gain) in self.track_gains.iter_mut().enumerate() {
            if let Some(trk) = self.song.mixer_tracks.get(i) {
                if old_song.mixer_tracks.get(i).map(|t| t.id) != Some(trk.id) {
                    *gain = if self.song.track_audible(i) || self.routing.track_can_sc_send[i] {
                        pan_gains(trk.pan).map(|g| g * fader_to_gain(trk.level))
                    } else {
                        [0.; 2]
                    };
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
            if matches!(v.kind, VoiceKind::Sample { .. } | VoiceKind::Slice { .. }) {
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
                if matches!(kind, VoiceKind::Sample { .. } | VoiceKind::Slice { .. }) {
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
            self.tick_onsets = array::from_fn(|t| tick_frame(self.bar_frames, self.song.swing, t));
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

    pub fn apply_command(&mut self, cmd: Command) {
        match cmd {
            Command::SetPlaying(true) => {
                self.playing = true;
                self.dry_voice = None;
                self.sync_tick_cursor();
            }
            Command::SetPlaying(false) => {
                self.playing = false;
                self.release_sequencer_voices();
            }
            Command::Stop => {
                self.playing = false;
                self.cursor = 0;
                self.metro_env = 0.;
                self.metro_delay = 0;
                self.sync_tick_cursor();
                for slot in &mut self.voices {
                    if slot
                        .as_ref()
                        .is_some_and(|v| v.origin == VoiceOrigin::Sequencer)
                    {
                        *slot = None;
                    }
                }
                self.dry_voice = None;
                for chain in &mut self.track_chains {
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
                if ch.generator == Generator::Plugin && ch.sample.is_none() {
                    if !dry {
                        self.queue_plugin_note(
                            slot,
                            PluginNoteEvent {
                                frame_offset: 0,
                                pitch,
                                velocity,
                                is_note_on: true,
                            },
                        );
                    }
                    return;
                }
                let ch_id = ch.id;
                if dry {
                    let limit = if ch.sample.is_some() && !ch.envelope.enabled {
                        usize::MAX
                    } else {
                        RATE / 3
                    };
                    self.dry_voice =
                        build_voice_kind(ch, pitch, None, limit).map(|kind| DrySource::Channel {
                            channel_id: ch_id,
                            channel_slot: slot,
                            kind,
                        });
                } else {
                    let limit = if (ch.generator.drum_voice().is_some() || ch.sample.is_some())
                        && !ch.envelope.enabled
                    {
                        usize::MAX
                    } else {
                        LIVE_TONE_LIMIT
                    };
                    if let Some(kind) = build_voice_kind(ch, pitch, None, limit) {
                        let g = f32::from(velocity.min(100)) * 0.01;
                        self.spawn_voice(Voice {
                            channel_id: ch_id,
                            channel_slot: slot,
                            gain: [g, g],
                            trigger_frame: self.total_frames,
                            delay_frames: 0,
                            release_left: None,
                            choke_delay: 0,
                            choke_left: None,
                            pending_slide: None,
                            origin: VoiceOrigin::Live { pitch },
                            kind,
                        });
                    }
                }
            }
            Command::LiveNoteOff { lane, pitch } => {
                let slot = usize::from(lane);
                let Some(ch) = self.song.channels.get(slot) else {
                    return;
                };
                if ch.generator == Generator::Plugin && ch.sample.is_none() {
                    self.queue_plugin_note(
                        slot,
                        PluginNoteEvent {
                            frame_offset: 0,
                            pitch,
                            velocity: 0,
                            is_note_on: false,
                        },
                    );
                    return;
                }
                let ch_id = ch.id;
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
                let limit = if ch.generator.drum_voice().is_some() && !ch.envelope.enabled {
                    usize::MAX
                } else {
                    RATE / 3
                };
                if let Some(kind) = build_voice_kind(ch, pitch, Some(TICKS_PER_STEP as u32), limit)
                {
                    let g = f32::from(velocity.min(100)) * 0.01;
                    self.spawn_voice(Voice {
                        channel_id: ch_id,
                        channel_slot: slot,
                        gain: [g, g],
                        trigger_frame: self.total_frames,
                        delay_frames: 0,
                        release_left: None,
                        choke_delay: 0,
                        choke_left: None,
                        pending_slide: None,
                        origin: VoiceOrigin::Live { pitch },
                        kind,
                    });
                }
            }
            Command::SetMetronome(on) => {
                self.metronome = on;
                if !on {
                    self.metro_env = 0.;
                    self.metro_delay = 0;
                }
            }
        }
    }

    fn choke_group(&mut self, group: u8, offset: usize, trigger_frame: usize) {
        if group == 0 {
            return;
        }
        for v in self.voices.iter_mut().flatten() {
            if v.origin == VoiceOrigin::Sequencer
                && v.trigger_frame < trigger_frame
                && self
                    .song
                    .channels
                    .get(v.channel_slot)
                    .is_some_and(|c| c.cut_by == group)
            {
                v.choke(offset);
            }
        }
    }

    fn trigger_pattern_tick(
        &mut self,
        pat_idx: usize,
        pat_tick: u32,
        abs_tick: usize,
        max_len_ticks: usize,
        offset: usize,
        trigger_frame: usize,
    ) {
        let bar_frames = self.bar_frames;
        let swing = self.song.swing;
        let ch_count = self.song.channels.len();

        // Pass 1: trigger non-slide notes and audible choke groups.
        for ch_slot in 0..ch_count {
            let ch_id = self.song.channels[ch_slot].id;
            let ch_cut = self.song.channels[ch_slot].cut;
            let ch_audible = self.song.audible(ch_slot);
            let is_plugin = self.song.channels[ch_slot].generator == Generator::Plugin
                && self.song.channels[ch_slot].sample.is_none();
            let note_count = self.song.patterns[pat_idx]
                .tracks
                .get(&ch_id)
                .map_or(0, Vec::len);
            for n_idx in 0..note_count {
                let note = self.song.patterns[pat_idx].tracks[&ch_id][n_idx];
                if is_plugin {
                    if !note.slide && note.tick.saturating_add(note.length) == pat_tick {
                        self.queue_plugin_note(
                            ch_slot,
                            PluginNoteEvent {
                                frame_offset: offset as u32,
                                pitch: note.pitch,
                                velocity: 0,
                                is_note_on: false,
                            },
                        );
                    }
                    if !note.slide && note.tick == pat_tick && ch_audible {
                        self.queue_plugin_note(
                            ch_slot,
                            PluginNoteEvent {
                                frame_offset: offset as u32,
                                pitch: note.pitch,
                                velocity: note.velocity,
                                is_note_on: true,
                            },
                        );
                    }
                    continue;
                }
                if note.slide || note.tick != pat_tick {
                    continue;
                }
                if ch_audible && ch_cut != 0 {
                    self.choke_group(ch_cut, offset, trigger_frame);
                }
                let eff_len = (note.length as usize).min(max_len_ticks);
                let start = tick_frame(bar_frames, swing, abs_tick);
                let end = tick_frame(bar_frames, swing, abs_tick + eff_len);
                let limit = end.saturating_sub(start).max(1);
                let ch = &self.song.channels[ch_slot];
                if let Some(kind) = build_voice_kind(ch, note.pitch, Some(note.length), limit) {
                    let vel = f32::from(note.velocity) * 0.01;
                    let gain = pan_gains(note.pan).map(|g| g * vel);
                    self.spawn_voice(Voice {
                        channel_id: ch_id,
                        channel_slot: ch_slot,
                        gain,
                        trigger_frame,
                        delay_frames: offset,
                        release_left: None,
                        choke_delay: 0,
                        choke_left: None,
                        pending_slide: None,
                        origin: VoiceOrigin::Sequencer,
                        kind,
                    });
                }
            }
        }

        // Pass 2: schedule slide notes onto active sequencer voices of the same channel.
        for ch_slot in 0..ch_count {
            let ch_id = self.song.channels[ch_slot].id;
            let note_count = self.song.patterns[pat_idx]
                .tracks
                .get(&ch_id)
                .map_or(0, Vec::len);
            for n_idx in 0..note_count {
                let note = self.song.patterns[pat_idx].tracks[&ch_id][n_idx];
                if !note.slide || note.tick != pat_tick {
                    continue;
                }
                let eff_len = (note.length as usize).min(max_len_ticks);
                let start = tick_frame(bar_frames, swing, abs_tick);
                let end = tick_frame(bar_frames, swing, abs_tick + eff_len);
                let limit = end.saturating_sub(start).max(1);
                let target = f32::from(note.pitch);
                for v in self.voices.iter_mut().flatten() {
                    if v.origin == VoiceOrigin::Sequencer
                        && v.channel_id == ch_id
                        && v.trigger_frame <= trigger_frame
                        && !v.is_released()
                        && v.choke_left.is_none()
                    {
                        v.pending_slide = Some((offset, target, limit));
                    }
                }
            }
        }
    }

    fn trigger_tick(&mut self, abs_bar: usize, tick_in_bar: usize, offset: usize) {
        let abs_tick = abs_bar * TICKS_PER_BAR + tick_in_bar;
        let trigger_frame = self.total_frames;
        if self.pattern_mode {
            let pat_idx = self.pattern_idx;
            let Some(pat) = self.song.patterns.get(pat_idx) else {
                return;
            };
            let pat_ticks = pat.ticks();
            if abs_tick < pat_ticks {
                self.trigger_pattern_tick(
                    pat_idx,
                    abs_tick as u32,
                    abs_tick,
                    pat_ticks - abs_tick,
                    offset,
                    trigger_frame,
                );
            }
            return;
        }

        let song_ticks = self.song.bars * TICKS_PER_BAR;
        if abs_tick >= song_ticks {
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
            let start_tick = clip.start_step * TICKS_PER_STEP;
            let clip_end = (clip.start_step + clip.length_steps) * TICKS_PER_STEP;
            let clip_end = clip_end.min(song_ticks);
            if abs_tick < start_tick || abs_tick >= clip_end {
                continue;
            }
            let pat_id = clip.pattern_id;
            let offset_ticks = clip.offset_steps * TICKS_PER_STEP;
            let Some(pat_idx) = self.song.pattern_index(pat_id) else {
                continue;
            };
            let pat_ticks = self.song.patterns[pat_idx].ticks();
            let pat_tick = (offset_ticks + (abs_tick - start_tick)) % pat_ticks;
            self.trigger_pattern_tick(
                pat_idx,
                pat_tick as u32,
                abs_tick,
                clip_end - abs_tick,
                offset,
                trigger_frame,
            );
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
        let playing_auto = self.playing && !self.pattern_mode && !self.song.auto_clips.is_empty();
        let blk_tick = (start_abs as f32 / bar_frames as f32) * TICKS_PER_BAR as f32;

        if self.playing {
            for f in 0..n {
                let abs_frame = loop_start + self.cursor;
                let bar = abs_frame / bar_frames;
                let in_bar = abs_frame % bar_frames;
                if bar != self.last_bar || (in_bar == 0 && self.next_tick > 0) {
                    self.last_bar = bar;
                    self.next_tick = 0;
                }
                while self.next_tick < TICKS_PER_BAR && in_bar >= self.tick_onsets[self.next_tick] {
                    let tick = self.next_tick;
                    self.next_tick += 1;
                    if self.metronome && tick.is_multiple_of(TICKS_PER_BAR / 4) {
                        self.metro_delay = f;
                        self.metro_env = 0.25;
                        self.metro_phase = 0.;
                        self.metro_freq = if tick == 0 { 1200. } else { 800. };
                    }
                    self.trigger_tick(bar, tick, f);
                }
                self.cursor = (self.cursor + 1) % loop_len;
                self.total_frames = self.total_frames.wrapping_add(1);
            }
        }

        let trk_count = self.song.mixer_tracks.len().min(MAX_MIXER_TRACKS);
        let ch_count = self.song.channels.len().min(MAX_CHANNELS);
        self.mix_buf[..n].fill([0.; 2]);
        for i in 0..trk_count {
            self.track_bufs[i][..n].fill([0.; 2]);
            if self.routing.track_needs_sc[i] {
                self.sc_bufs[i][..n].fill([0.; 2]);
            }
        }

        let mut meters = ZERO_LEVELS;
        let k = self.smooth_k;
        let any_ch_solo = self.song.channels.iter().any(|c| c.solo);

        let mut has_voice_ch = [false; MAX_CHANNELS];
        let mut has_live_ch = [false; MAX_CHANNELS];
        let mut has_live_trk = [false; MAX_MIXER_TRACKS];
        for v in self.voices.iter().flatten() {
            let slot = v.channel_slot;
            if slot < ch_count {
                has_voice_ch[slot] = true;
                if matches!(v.origin, VoiceOrigin::Live { .. }) {
                    has_live_ch[slot] = true;
                    let t_idx = self.routing.channel_track_idx[slot];
                    if t_idx < trk_count {
                        has_live_trk[t_idx] = true;
                    }
                }
            }
        }

        // Step 1: render active channels into their assigned mixer track buffers.
        for ch_slot in 0..ch_count {
            let is_plugin = self.song.channels[ch_slot].generator == Generator::Plugin
                && self.song.channels[ch_slot].sample.is_none();
            if !has_voice_ch[ch_slot] && !is_plugin {
                continue;
            }
            let ch = &self.song.channels[ch_slot];
            let trk_idx = self.routing.channel_track_idx[ch_slot];
            if trk_idx >= trk_count {
                self.plugin_note_counts[ch_slot] = 0;
                continue;
            }

            if is_plugin {
                self.lane_buf[..n].fill([0.; 2]);
                let nc = self.plugin_note_counts[ch_slot];
                let notes = &self.plugin_notes[ch_slot][..nc];
                let got_audio = self.plugin_bridge.as_ref().is_some_and(|bridge| {
                    bridge.exchange_block(
                        channel_binding_id(ch.id),
                        n,
                        self.song.bpm,
                        self.playing,
                        notes,
                        &mut self.lane_buf[..n],
                        true,
                    )
                });
                self.plugin_note_counts[ch_slot] = 0;
                if !got_audio {
                    continue;
                }
            } else {
                let (cutoff_ov, res_ov) = if playing_auto && self.routing.ch_has_synth_auto[ch_slot]
                {
                    let c_ov = self
                        .song
                        .eval_auto_target(
                            AutomationTarget::SynthCutoff { channel_id: ch.id },
                            blk_tick,
                        )
                        .map(auto_cutoff_hz);
                    let r_ov = self
                        .song
                        .eval_auto_target(
                            AutomationTarget::SynthResonance { channel_id: ch.id },
                            blk_tick,
                        )
                        .map(auto_res_value);
                    (c_ov, r_ov)
                } else {
                    (None, None)
                };

                self.lane_buf[..n].fill([0.; 2]);
                let source = self.song.channels[ch_slot].sample.as_ref();
                for voice_slot in &mut self.voices {
                    let Some(voice) = voice_slot.as_mut() else {
                        continue;
                    };
                    if voice.channel_slot != ch_slot {
                        continue;
                    }
                    if let VoiceKind::Synth(sv) = &mut voice.kind {
                        sv.set_filter_override(cutoff_ov, res_ov);
                    }
                    if step_voice(voice, source, &mut self.lane_buf[..n]) {
                        *voice_slot = None;
                    }
                }
            }

            let ch = &self.song.channels[ch_slot];
            let ch_audible = !ch.mute && (ch.solo || !any_ch_solo);
            let live_override = !self.playing && has_live_ch[ch_slot] && !ch_audible;
            let (lvl_ov, pan_ov) = if playing_auto
                && !live_override
                && (self.routing.ch_has_auto_level[ch_slot]
                    || self.routing.ch_has_auto_pan[ch_slot])
            {
                let l = if self.routing.ch_has_auto_level[ch_slot] {
                    self.song.eval_auto_target(
                        AutomationTarget::ChannelLevel { channel_id: ch.id },
                        blk_tick,
                    )
                } else {
                    None
                };
                let p = if self.routing.ch_has_auto_pan[ch_slot] {
                    self.song.eval_auto_target(
                        AutomationTarget::ChannelPan { channel_id: ch.id },
                        blk_tick,
                    )
                } else {
                    None
                };
                (l, p)
            } else {
                (None, None)
            };
            let has_ch_auto_ov = lvl_ov.is_some() || pan_ov.is_some();
            let target = if live_override {
                pan_gains(ch.pan).map(|g| g * 0.8)
            } else if !ch_audible {
                [0.; 2]
            } else if has_ch_auto_ov {
                let lvl = lvl_ov.map_or_else(|| fader_to_gain(ch.level), normalized_to_fader_gain);
                let pan = pan_ov.map_or_else(|| f32::from(ch.pan), |v| v * 200. - 100.);
                pan_gains_f32(pan).map(|g| g * lvl)
            } else {
                target_channel_gains(&self.song, ch_slot)
            };

            let automate_curve = self.playing && !self.pattern_mode && !ch.volume.is_neutral();
            let mut cur = self.ch_gains[ch_slot];
            let dst_trk = &mut self.track_bufs[trk_idx][..n];
            for (j, dst) in dst_trk.iter_mut().enumerate().take(n) {
                if has_ch_auto_ov {
                    cur = target;
                } else {
                    for c in 0..2 {
                        let diff = target[c] - cur[c];
                        if diff.abs() < 1e-6 {
                            cur[c] = target[c];
                        } else {
                            cur[c] += diff * k;
                        }
                    }
                }
                let env = if automate_curve {
                    let pos = loop_start + ((start_abs - loop_start) + j) % loop_len;
                    ch.volume.gain(pos, bar_frames)
                } else {
                    1.
                };
                dst[0] += self.lane_buf[j][0] * env * cur[0];
                dst[1] += self.lane_buf[j][1] * env * cur[1];
            }
            self.ch_gains[ch_slot] = cur;
        }

        if self.playing && !self.pattern_mode && self.routing.audio_clip_len > 0 {
            let song_len = bar_frames * self.song.bars;
            for r_i in 0..self.routing.audio_clip_len {
                let (ac_idx, asset_idx, trk_idx) = self.routing.audio_clips[r_i];
                if ac_idx >= self.song.audio_clips.len()
                    || asset_idx >= self.song.audio_assets.len()
                    || trk_idx >= trk_count
                {
                    continue;
                }
                let ac = &self.song.audio_clips[ac_idx];
                let asset = &self.song.audio_assets[asset_idx];
                let clip_start = tick_frame(bar_frames, 0, ac.start_tick);
                let clip_end =
                    tick_frame(bar_frames, 0, ac.start_tick + ac.length_ticks).min(song_len);
                if clip_end <= clip_start {
                    continue;
                }
                let total_frames = clip_end - clip_start;
                let stretched = if ac.stretch_mode == StretchMode::Stretch {
                    self.stretched_clips.get(r_i).and_then(Option::as_deref)
                } else {
                    None
                };
                let dst_trk = &mut self.track_bufs[trk_idx][..n];
                for (j, dst) in dst_trk.iter_mut().enumerate().take(n) {
                    let abs_frame = loop_start + ((start_abs - loop_start) + j) % loop_len;
                    if abs_frame >= clip_start && abs_frame < clip_end {
                        let rel = abs_frame - clip_start;
                        let s = if let Some(st) = stretched {
                            crate::stretch::audio_clip_frame_stretched(
                                st,
                                ac,
                                asset.rate,
                                rel,
                                total_frames,
                            )
                        } else {
                            crate::audio_clip_frame(asset, ac, rel, total_frames)
                        };
                        dst[0] += s[0];
                        dst[1] += s[1];
                    }
                }
            }
        }

        // Step 2: process mixer tracks in topological order (inserts, faders, sends, meters, master sum).
        let mut overrides: [(usize, u8, f32); MAX_SLOTS * 2] = [(0, 0, 0.); MAX_SLOTS * 2];
        for t_pos in 0..self.routing.track_order_len {
            let trk_idx = self.routing.track_order[t_pos];
            if trk_idx >= trk_count {
                continue;
            }
            let trk = &self.song.mixer_tracks[trk_idx];
            let mut ov_len = 0usize;
            if playing_auto && self.routing.track_has_auto_insert[trk_idx] {
                for clip in &self.song.auto_clips {
                    if let AutomationTarget::InsertParam {
                        track_id,
                        slot,
                        param,
                    } = clip.target
                        && track_id == trk.id
                        && let Some(val) = clip.eval_at_tick(blk_tick)
                    {
                        let slot_u = usize::from(slot);
                        if let Some(existing) = overrides[..ov_len]
                            .iter_mut()
                            .find(|(s, p, _)| *s == slot_u && *p == param)
                        {
                            existing.2 = val;
                        } else if ov_len < overrides.len() {
                            overrides[ov_len] = (slot_u, param, val);
                            ov_len += 1;
                        }
                    }
                }
            }

            let sc_slice =
                self.routing.track_needs_sc[trk_idx].then_some(&self.sc_bufs[trk_idx][..n]);
            let trk_id = trk.id;
            let bpm = self.song.bpm;
            let playing = self.playing;
            let bridge = self.plugin_bridge.as_deref();
            self.track_chains[trk_idx].process_block_with_plugins(
                &trk.inserts,
                bpm,
                &mut self.track_bufs[trk_idx][..n],
                sc_slice,
                &overrides[..ov_len],
                |slot_idx, _spec, blk| {
                    if let Some(b) = bridge {
                        b.exchange_block(
                            track_insert_binding_id(trk_id, slot_idx),
                            blk.len(),
                            bpm,
                            playing,
                            &[],
                            blk,
                            false,
                        );
                    }
                },
            );

            let audible = self.song.track_audible(trk_idx);
            let live_override = !self.playing && has_live_trk[trk_idx] && !audible;
            let can_sc_send = self.routing.track_can_sc_send[trk_idx];
            let (lvl_ov, pan_ov) = if playing_auto
                && !live_override
                && (self.routing.track_has_auto_level[trk_idx]
                    || self.routing.track_has_auto_pan[trk_idx])
            {
                let l = if self.routing.track_has_auto_level[trk_idx] {
                    self.song.eval_auto_target(
                        AutomationTarget::TrackLevel { track_id: trk.id },
                        blk_tick,
                    )
                } else {
                    None
                };
                let p = if self.routing.track_has_auto_pan[trk_idx] {
                    self.song
                        .eval_auto_target(AutomationTarget::TrackPan { track_id: trk.id }, blk_tick)
                } else {
                    None
                };
                (l, p)
            } else {
                (None, None)
            };
            let has_trk_auto_ov = lvl_ov.is_some() || pan_ov.is_some();
            let target = if live_override {
                pan_gains(trk.pan).map(|g| g * 0.8)
            } else if !audible && !can_sc_send {
                [0.; 2]
            } else if has_trk_auto_ov {
                let lvl = lvl_ov.map_or_else(|| fader_to_gain(trk.level), normalized_to_fader_gain);
                let pan = pan_ov.map_or_else(|| f32::from(trk.pan), |v| v * 200. - 100.);
                pan_gains_f32(pan).map(|g| g * lvl)
            } else {
                pan_gains(trk.pan).map(|g| g * fader_to_gain(trk.level))
            };

            let mut cur = self.track_gains[trk_idx];
            let mut peak = [0f32; 2];
            for j in 0..n {
                if has_trk_auto_ov {
                    cur = target;
                } else {
                    for c in 0..2 {
                        let diff = target[c] - cur[c];
                        if diff.abs() < 1e-6 {
                            cur[c] = target[c];
                        } else {
                            cur[c] += diff * k;
                        }
                    }
                }
                let x0 = self.track_bufs[trk_idx][j][0] * cur[0];
                let x1 = self.track_bufs[trk_idx][j][1] * cur[1];
                self.lane_buf[j] = [x0, x1];
                if audible || live_override {
                    peak[0] = peak[0].max(x0.abs());
                    peak[1] = peak[1].max(x1.abs());
                }
            }
            self.track_gains[trk_idx] = cur;
            meters[trk_idx] = peak;

            // Route post-fader samples into downstream sends and sidechain buffers.
            for s_idx in 0..MAX_SENDS {
                let Some((dst_idx, amt, is_sc)) = self.routing.send_targets[trk_idx][s_idx] else {
                    break;
                };
                if dst_idx >= trk_count {
                    continue;
                }
                if is_sc {
                    if trk.mute
                        || (trk.level == 0 && !self.routing.track_has_auto_level[trk_idx])
                        || !self.routing.track_needs_sc[dst_idx]
                    {
                        continue;
                    }
                } else if !audible {
                    continue;
                }
                let send_gain = if playing_auto && self.routing.send_has_auto[trk_idx][s_idx] {
                    let dst_id = self.song.mixer_tracks[dst_idx].id;
                    self.song
                        .eval_auto_target(
                            AutomationTarget::TrackSend {
                                track_id: trk.id,
                                to_track: dst_id,
                            },
                            blk_tick,
                        )
                        .unwrap_or_else(|| f32::from(amt) * 0.01)
                } else {
                    f32::from(amt) * 0.01
                };
                if send_gain == 0. {
                    continue;
                }
                let dst = if is_sc {
                    &mut self.sc_bufs[dst_idx][..n]
                } else {
                    &mut self.track_bufs[dst_idx][..n]
                };
                for (d, s) in dst.iter_mut().zip(&self.lane_buf[..n]) {
                    d[0] += s[0] * send_gain;
                    d[1] += s[1] * send_gain;
                }
            }

            if (audible && trk.to_master) || live_override {
                for (d, s) in self.mix_buf[..n].iter_mut().zip(&self.lane_buf[..n]) {
                    d[0] += s[0];
                    d[1] += s[1];
                }
            }
        }

        let bpm = self.song.bpm;
        let playing = self.playing;
        let bridge = self.plugin_bridge.as_deref();
        self.master_chain.process_block_with_plugins(
            &self.song.master_inserts,
            bpm,
            &mut self.mix_buf[..n],
            None,
            &[],
            |slot_idx, _spec, blk| {
                if let Some(b) = bridge {
                    b.exchange_block(
                        master_insert_binding_id(slot_idx),
                        blk.len(),
                        bpm,
                        playing,
                        &[],
                        blk,
                        false,
                    );
                }
            },
        );

        let master_ov = if playing_auto && self.routing.has_master_auto {
            self.song
                .eval_auto_target(AutomationTarget::MasterLevel, blk_tick)
        } else {
            None
        };
        let master_target =
            master_ov.map_or_else(|| fader_to_gain(self.song.master), normalized_to_fader_gain);
        let mut master = self.master_gain;
        let mut master_peak = [0f32; 2];
        for (dst, src) in out.iter_mut().zip(&self.mix_buf[..n]) {
            if master_ov.is_some() {
                master = master_target;
            } else {
                let diff = master_target - master;
                if diff.abs() < 1e-6 {
                    master = master_target;
                } else {
                    master += diff * k;
                }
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

        if self.playing && self.metro_env > 1e-4 {
            let phase_step = std::f32::consts::TAU * self.metro_freq / RATE as f32;
            let delay = self.metro_delay.min(out.len());
            for dst in &mut out[delay..] {
                let s = self.metro_phase.sin() * self.metro_env;
                dst[0] = (dst[0] + s).clamp(-1., 1.);
                dst[1] = (dst[1] + s).clamp(-1., 1.);
                self.metro_phase += phase_step;
                if self.metro_phase >= std::f32::consts::TAU {
                    self.metro_phase -= std::f32::consts::TAU;
                }
                self.metro_env *= 0.996;
                if self.metro_env <= 1e-4 {
                    self.metro_env = 0.;
                    break;
                }
            }
            self.metro_delay = self.metro_delay.saturating_sub(out.len());
        }

        meters
    }
}

/// Offline single-channel renderer sharing exact `VoiceKind`, `EnvelopeState`,
/// `SynthVoice`, choke, slide, pan, and synth automation logic with `LiveEngine`.
/// Runs two loop passes and returns the second pass so wrapped tails, slides,
/// and cross-boundary chokes match live playback.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_channel_offline(
    song: &Song,
    ch_slot: usize,
    active_clips: &[Clip],
    choke_frames: &[usize],
    song_ticks: usize,
    bar_frames: usize,
    len: usize,
    use_auto: bool,
) -> Option<Vec<[f32; 2]>> {
    let ch = &song.channels[ch_slot];
    let mut events: Vec<(usize, usize, Note)> = Vec::new();
    for clip in active_clips {
        let Some(pat) = song.pattern_by_id(clip.pattern_id) else {
            continue;
        };
        let notes = pat.notes(ch.id);
        if notes.is_empty() {
            continue;
        }
        let pat_ticks = pat.ticks();
        let clip_start_tick = clip.start_step * TICKS_PER_STEP;
        let clip_end_tick =
            ((clip.start_step + clip.length_steps) * TICKS_PER_STEP).min(song_ticks);
        let clip_offset_tick = clip.offset_steps * TICKS_PER_STEP;
        let clip_len_ticks = clip_end_tick.saturating_sub(clip_start_tick);
        let mut base = 0usize;
        while base < clip_len_ticks + clip_offset_tick {
            for &note in notes {
                let rel = base as isize + note.tick as isize - clip_offset_tick as isize;
                if rel >= 0 && (rel as usize) < clip_len_ticks {
                    let abs_tick = clip_start_tick + rel as usize;
                    let eff_len = (note.length as usize).min(clip_end_tick - abs_tick);
                    let start = tick_frame(bar_frames, song.swing, abs_tick);
                    let end = tick_frame(bar_frames, song.swing, abs_tick + eff_len);
                    events.push((start, end.saturating_sub(start).max(1), note));
                }
            }
            base += pat_ticks;
        }
    }
    if events.is_empty() {
        return None;
    }
    events.sort_by_key(|(start, _, note)| (*start, u8::from(note.slide), note.pitch));

    let has_synth_auto = use_auto
        && ch.generator == Generator::Synth
        && song.auto_clips.iter().any(|c| {
            !c.muted
                && matches!(
                    c.target,
                    AutomationTarget::SynthCutoff { channel_id }
                    | AutomationTarget::SynthResonance { channel_id }
                    if channel_id == ch.id
                )
        });

    let mut track = vec![[0.; 2]; len];
    let mut voices: Vec<Voice> = Vec::new();
    let source = ch.sample.as_ref();
    let mut chunk_buf = [[0.; 2]; BLOCK];

    for pass in 0..2 {
        let pass_base = pass * len;
        let mut ev_idx = 0usize;
        let mut choke_idx = 0usize;
        let mut cursor = 0usize;
        while cursor < len {
            let mut next_boundary = (cursor + BLOCK).min(len);
            if let Some(&(s, _, _)) = events.get(ev_idx)
                && s > cursor
                && s < next_boundary
            {
                next_boundary = s;
            }
            if let Some(&cf) = choke_frames.get(choke_idx)
                && cf > cursor
                && cf < next_boundary
            {
                next_boundary = cf;
            }

            let abs_now = pass_base + cursor;
            // Trigger non-slide notes at exact frame `cursor`.
            while let Some(&(s, limit, note)) = events.get(ev_idx) {
                if s != cursor {
                    break;
                }
                ev_idx += 1;
                if note.slide {
                    for v in &mut voices {
                        if v.trigger_frame <= abs_now && !v.is_released() && v.choke_left.is_none()
                        {
                            v.pending_slide = Some((0, f32::from(note.pitch), limit));
                        }
                    }
                } else if let Some(kind) =
                    build_voice_kind(ch, note.pitch, Some(note.length), limit)
                {
                    let vel = f32::from(note.velocity) * 0.01;
                    voices.push(Voice {
                        channel_id: ch.id,
                        channel_slot: ch_slot,
                        gain: pan_gains(note.pan).map(|g| g * vel),
                        trigger_frame: abs_now,
                        delay_frames: 0,
                        release_left: None,
                        choke_delay: 0,
                        choke_left: None,
                        pending_slide: None,
                        origin: VoiceOrigin::Sequencer,
                        kind,
                    });
                }
            }
            // Trigger chokes at exact frame `cursor` for strictly earlier voices.
            while let Some(&cf) = choke_frames.get(choke_idx) {
                if cf != cursor {
                    break;
                }
                choke_idx += 1;
                for v in &mut voices {
                    if v.trigger_frame < abs_now {
                        v.choke(0);
                    }
                }
            }

            if has_synth_auto {
                let blk = (cursor / BLOCK) * BLOCK;
                let blk_tick = (blk as f32 / bar_frames.max(1) as f32) * TICKS_PER_BAR as f32;
                let c_ov = song
                    .eval_auto_target(
                        AutomationTarget::SynthCutoff { channel_id: ch.id },
                        blk_tick,
                    )
                    .map(auto_cutoff_hz);
                let r_ov = song
                    .eval_auto_target(
                        AutomationTarget::SynthResonance { channel_id: ch.id },
                        blk_tick,
                    )
                    .map(auto_res_value);
                for v in &mut voices {
                    if let VoiceKind::Synth(sv) = &mut v.kind {
                        sv.set_filter_override(c_ov, r_ov);
                    }
                }
            }

            let n = next_boundary - cursor;
            chunk_buf[..n].fill([0.; 2]);
            voices.retain_mut(|v| !step_voice(v, source, &mut chunk_buf[..n]));
            if pass == 1 {
                track[cursor..next_boundary].copy_from_slice(&chunk_buf[..n]);
            }
            cursor = next_boundary;
        }
    }

    Some(track)
}

fn sample_changed(a: Option<&crate::Sample>, b: Option<&crate::Sample>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => !x.same_source(y) || x.start != y.start || x.end != y.end,
        (None, None) => false,
        _ => true,
    }
}

fn target_channel_gains(song: &Song, index: usize) -> [f32; 2] {
    let Some(ch) = song.channels.get(index) else {
        return [0.; 2];
    };
    if ch.mute || (!ch.solo && song.channels.iter().any(|c| c.solo)) {
        return [0.; 2];
    }
    pan_gains(ch.pan).map(|g| g * fader_to_gain(ch.level))
}
