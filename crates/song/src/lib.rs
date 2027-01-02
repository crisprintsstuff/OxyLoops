//! Device-independent version 9 song document and stereo renderer.
use oxyloops_engine::{RATE, STEPS, VOICES, frames, hit, onset};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    f32::consts::TAU,
};

pub mod bundle;
pub mod effects;
use effects::Chain;
pub mod midi;
pub mod plugin;
pub use plugin::{PluginFormat, PluginKind, PluginParam, PluginSpec};
pub mod realtime;
mod sample;
pub use sample::{AudioAsset, MAX_AUDIO_SECS, Sample};
pub mod slicer;
pub use slicer::{SliceMarker, SlicerConfig};
pub mod stretch;
pub use stretch::{StretchMode, StretchedAudio};
pub mod synth;
use synth::{Envelope, SynthPatch, SynthVoice, pan_gains};

pub const LANES: usize = 8;
pub const BARS: usize = 32;
pub const BANKS: usize = 4;
pub const MAX_CHANNELS: usize = 32;
pub const MAX_MIXER_TRACKS: usize = 32;
pub const MAX_SENDS: usize = 8;
pub const MAX_FADER: u8 = 125;
pub const MAX_AUTO_CLIPS: usize = 256;
pub const MAX_AUTO_POINTS: usize = 256;
pub const MAX_AUDIO_ASSETS: usize = 32;
pub const MAX_AUDIO_CLIPS: usize = 128;
pub const MAX_MIDI_MAPPINGS: usize = 64;
pub const MAX_PATTERNS: usize = 64;
pub const MAX_PATTERN_BARS: usize = 16;
pub const MAX_PLAYLIST_TRACKS: usize = 32;
pub const MAX_SONG_BARS: usize = 256;
pub const MAX_CLIPS: usize = 1024;
pub const MASTER_METER: usize = MAX_MIXER_TRACKS;
pub const TICKS_PER_STEP: usize = 12;
pub const TICKS_PER_BAR: usize = STEPS * TICKS_PER_STEP;
pub const MAX_PITCH: u8 = 127;
pub const ROOT_PITCH: u8 = 60;
pub const BASS_ROOT_PITCH: u8 = 36;
pub const MAX_CHOKE_GROUP: u8 = 16;

#[inline]
pub fn fader_to_gain(level: u8) -> f32 {
    if level <= 100 {
        f32::from(level) * 0.01
    } else {
        let extra = f32::from(level.min(MAX_FADER) - 100);
        10f32.powf(extra * 0.24 / 20.)
    }
}

#[inline]
pub fn normalized_to_fader_gain(norm: f32) -> f32 {
    let scaled = norm.clamp(0., 1.) * f32::from(MAX_FADER);
    if scaled <= 100. {
        scaled * 0.01
    } else {
        10f32.powf((scaled - 100.) * 0.24 / 20.)
    }
}

#[inline]
pub fn gain_to_db(gain: f32) -> f32 {
    if gain <= 1e-5 {
        f32::NEG_INFINITY
    } else {
        20. * gain.log10()
    }
}

pub fn format_db(level: u8) -> String {
    if level == 0 {
        "-inf".into()
    } else if level == 100 {
        "0.0 dB".into()
    } else {
        let db = gain_to_db(fader_to_gain(level));
        if db > 0. {
            format!("+{db:.1} dB")
        } else {
            format!("{db:.1} dB")
        }
    }
}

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
const BANK_LABELS: [&str; BANKS] = ["A", "B", "C", "D"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Generator {
    Kick,
    Snare,
    ClosedHat,
    OpenHat,
    Clap,
    LowTom,
    Bass,
    Keys,
    Synth,
    Plugin,
}

impl Generator {
    pub const STARTERS: [Self; 8] = [
        Self::Kick,
        Self::Snare,
        Self::ClosedHat,
        Self::OpenHat,
        Self::Clap,
        Self::LowTom,
        Self::Bass,
        Self::Keys,
    ];

    pub const ALL: [Self; 10] = [
        Self::Kick,
        Self::Snare,
        Self::ClosedHat,
        Self::OpenHat,
        Self::Clap,
        Self::LowTom,
        Self::Bass,
        Self::Keys,
        Self::Synth,
        Self::Plugin,
    ];

    pub fn drum_voice(self) -> Option<usize> {
        match self {
            Self::Kick => Some(0),
            Self::Snare => Some(1),
            Self::ClosedHat => Some(2),
            Self::OpenHat => Some(3),
            Self::Clap => Some(4),
            Self::LowTom => Some(5),
            Self::Bass | Self::Keys | Self::Synth | Self::Plugin => None,
        }
    }

    pub fn is_pitched_default(self) -> bool {
        matches!(self, Self::Bass | Self::Keys | Self::Synth | Self::Plugin)
    }

    pub fn default_pitch(self, has_sample: bool) -> u8 {
        if !has_sample && self == Self::Bass {
            BASS_ROOT_PITCH
        } else {
            ROOT_PITCH
        }
    }

    pub fn default_name(self) -> &'static str {
        match self {
            Self::Kick => "Kick",
            Self::Snare => "Snare",
            Self::ClosedHat => "Closed hat",
            Self::OpenHat => "Open hat",
            Self::Clap => "Clap",
            Self::LowTom => "Low tom",
            Self::Bass => "Bass",
            Self::Keys => "Keys",
            Self::Synth => "3-Osc Synth",
            Self::Plugin => "Plugin",
        }
    }

    pub fn default_color(self) -> usize {
        match self {
            Self::Kick => 0,
            Self::Snare => 1,
            Self::ClosedHat => 2,
            Self::OpenHat => 3,
            Self::Clap => 4,
            Self::LowTom => 5,
            Self::Bass => 6,
            Self::Keys => 7,
            Self::Synth => 3,
            Self::Plugin => 6,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Note {
    pub tick: u32,
    pub pitch: u8,
    pub length: u32,
    pub velocity: u8,
    #[serde(default)]
    pub pan: i8,
    #[serde(default)]
    pub slide: bool,
}

pub type NoteKey = (u32, u8, bool);

impl Note {
    pub fn covers(self, tick: u32, pitch: u8) -> bool {
        self.pitch == pitch && (self.tick..self.tick.saturating_add(self.length)).contains(&tick)
    }

    pub fn key(self) -> NoteKey {
        (self.tick, self.pitch, self.slide)
    }
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct VolumeCurve {
    #[serde(default)]
    pub points: Vec<u8>,
}

impl VolumeCurve {
    pub fn point(&self, boundary: usize) -> u8 {
        self.points.get(boundary).copied().unwrap_or(100)
    }

    pub fn set(&mut self, boundary: usize, value: u8) {
        if self.points.len() <= boundary {
            self.points.resize(boundary + 1, 100);
        }
        self.points[boundary] = value;
    }

    pub fn is_neutral(&self) -> bool {
        self.points.iter().all(|&v| v == 100)
    }

    pub fn reset(&mut self) {
        self.points.clear();
    }

    pub(crate) fn gain(&self, frame: usize, bar: usize) -> f32 {
        let b = frame / bar;
        let a = f32::from(self.point(b));
        let z = f32::from(self.point(b + 1));
        (a + (z - a) * (frame % bar) as f32 / bar as f32) * 0.01
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct SendRoute {
    pub to_track: u32,
    pub amount: u8,
    #[serde(default)]
    pub sidechain: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct MixerTrack {
    pub id: u32,
    pub name: String,
    pub color: usize,
    #[serde(default)]
    pub inserts: Chain,
    pub level: u8,
    pub pan: i8,
    pub mute: bool,
    pub solo: bool,
    #[serde(default = "default_true")]
    pub to_master: bool,
    #[serde(default)]
    pub sends: Vec<SendRoute>,
}

impl MixerTrack {
    pub fn new(id: u32, name: String, color: usize) -> Self {
        Self {
            id,
            name,
            color: color % 8,
            inserts: Chain::default(),
            level: 80,
            pan: 0,
            mute: false,
            solo: false,
            to_master: true,
            sends: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationTarget {
    ChannelLevel {
        channel_id: u32,
    },
    ChannelPan {
        channel_id: u32,
    },
    SynthCutoff {
        channel_id: u32,
    },
    SynthResonance {
        channel_id: u32,
    },
    ChannelPluginParam {
        channel_id: u32,
        param_id: u32,
    },
    TrackLevel {
        track_id: u32,
    },
    TrackPan {
        track_id: u32,
    },
    TrackSend {
        track_id: u32,
        to_track: u32,
    },
    InsertParam {
        track_id: u32,
        slot: u8,
        param: u8,
    },
    InsertPluginParam {
        track_id: u32,
        slot: u8,
        param_id: u32,
    },
    MasterLevel,
}

impl AutomationTarget {
    pub fn label(&self, song: &Song) -> String {
        let ch_name = |id: u32| {
            song.channels
                .iter()
                .find(|c| c.id == id)
                .map_or("Channel", |c| c.name.as_str())
        };
        let trk_name = |id: u32| {
            song.mixer_tracks
                .iter()
                .find(|t| t.id == id)
                .map_or("Track", |t| t.name.as_str())
        };
        match *self {
            Self::ChannelLevel { channel_id } => format!("{} Vol", ch_name(channel_id)),
            Self::ChannelPan { channel_id } => format!("{} Pan", ch_name(channel_id)),
            Self::SynthCutoff { channel_id } => format!("{} Cutoff", ch_name(channel_id)),
            Self::SynthResonance { channel_id } => format!("{} Res", ch_name(channel_id)),
            Self::ChannelPluginParam {
                channel_id,
                param_id,
            } => {
                let p_name = song
                    .channels
                    .iter()
                    .find(|c| c.id == channel_id)
                    .and_then(|c| c.plugin.as_ref())
                    .and_then(|p| p.params.iter().find(|x| x.id == param_id))
                    .map_or("Param", |p| p.name.as_str());
                format!("{} {p_name}", ch_name(channel_id))
            }
            Self::TrackLevel { track_id } => format!("{} Vol", trk_name(track_id)),
            Self::TrackPan { track_id } => format!("{} Pan", trk_name(track_id)),
            Self::TrackSend { track_id, to_track } => {
                format!("{} -> {}", trk_name(track_id), trk_name(to_track))
            }
            Self::InsertParam {
                track_id,
                slot,
                param,
            } => {
                let p_name = song
                    .mixer_tracks
                    .iter()
                    .find(|t| t.id == track_id)
                    .and_then(|t| t.inserts.slots.get(usize::from(slot)))
                    .and_then(|s| {
                        effects::automatable_params(&s.effect)
                            .iter()
                            .find(|&&(p, _)| p == param)
                            .map(|&(_, label)| label)
                    })
                    .unwrap_or("Param");
                format!("{} S{} {p_name}", trk_name(track_id), slot + 1)
            }
            Self::InsertPluginParam {
                track_id,
                slot,
                param_id,
            } => {
                let p_name = song
                    .mixer_tracks
                    .iter()
                    .find(|t| t.id == track_id)
                    .and_then(|t| t.inserts.slots.get(usize::from(slot)))
                    .and_then(|s| match &s.effect {
                        effects::Effect::Plugin(spec) => {
                            spec.params.iter().find(|p| p.id == param_id)
                        }
                        _ => None,
                    })
                    .map_or("Param", |p| p.name.as_str());
                format!("{} S{} {p_name}", trk_name(track_id), slot + 1)
            }
            Self::MasterLevel => "Master Vol".into(),
        }
    }

    fn uses_channel(&self, id: u32) -> bool {
        matches!(
            *self,
            Self::ChannelLevel { channel_id }
                | Self::ChannelPan { channel_id }
                | Self::SynthCutoff { channel_id }
                | Self::SynthResonance { channel_id }
                | Self::ChannelPluginParam { channel_id, .. }
                if channel_id == id
        )
    }

    fn uses_track(&self, id: u32) -> bool {
        matches!(
            *self,
            Self::TrackLevel { track_id }
                | Self::TrackPan { track_id }
                | Self::InsertParam { track_id, .. }
                | Self::InsertPluginParam { track_id, .. }
                if track_id == id
        ) || matches!(
            *self,
            Self::TrackSend { track_id, to_track } if track_id == id || to_track == id
        )
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct AutoPoint {
    pub tick: u32,
    pub value: f32,
    #[serde(default)]
    pub tension: f32,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct AutomationClip {
    pub id: u32,
    pub name: String,
    pub color: usize,
    pub target: AutomationTarget,
    pub track: usize,
    pub start_step: usize,
    pub length_steps: usize,
    #[serde(default)]
    pub muted: bool,
    pub points: Vec<AutoPoint>,
}

impl AutomationClip {
    pub fn eval_at_tick(&self, abs_tick: f32) -> Option<f32> {
        if self.muted || self.points.is_empty() {
            return None;
        }
        let start = (self.start_step * TICKS_PER_STEP) as f32;
        let end = ((self.start_step + self.length_steps) * TICKS_PER_STEP) as f32;
        if abs_tick < start || abs_tick >= end {
            return None;
        }
        let local = abs_tick - start;
        if local <= self.points[0].tick as f32 {
            return Some(self.points[0].value.clamp(0., 1.));
        }
        for pair in self.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let ta = a.tick as f32;
            let tb = b.tick as f32;
            if local <= tb {
                let span = (tb - ta).max(1e-6);
                let u = ((local - ta) / span).clamp(0., 1.);
                let exp = 2f32.powf(a.tension.clamp(-1., 1.) * 2.);
                let shaped = u.powf(exp);
                return Some((a.value + (b.value - a.value) * shaped).clamp(0., 1.));
            }
        }
        Some(self.points.last().unwrap().value.clamp(0., 1.))
    }
}

#[inline]
pub fn auto_cutoff_hz(norm: f32) -> f32 {
    60. * (18_000f32 / 60.).powf(norm.clamp(0., 1.))
}

#[inline]
pub fn auto_res_value(norm: f32) -> f32 {
    norm.clamp(0., 1.) * 90.
}

#[inline]
pub fn pan_gains_f32(pan: f32) -> [f32; 2] {
    let p = pan.clamp(-100., 100.) * 0.01;
    [1. - p.max(0.), 1. + p.min(0.)]
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Channel {
    pub id: u32,
    pub name: String,
    pub color: usize,
    pub generator: Generator,
    pub mixer_track: u32,
    #[serde(default)]
    pub sample: Option<Sample>,
    #[serde(default)]
    pub volume: VolumeCurve,
    pub level: u8,
    pub pan: i8,
    pub mute: bool,
    pub solo: bool,
    pub tune: i8,
    pub decay: u8,
    #[serde(default)]
    pub cut: u8,
    #[serde(default)]
    pub cut_by: u8,
    #[serde(default)]
    pub envelope: Envelope,
    #[serde(default)]
    pub synth: SynthPatch,
    #[serde(default)]
    pub slicer: SlicerConfig,
    #[serde(default)]
    pub plugin: Option<PluginSpec>,
}

impl Channel {
    pub fn new(id: u32, generator: Generator) -> Self {
        Self {
            id,
            name: generator.default_name().to_string(),
            color: generator.default_color(),
            generator,
            mixer_track: 0,
            sample: None,
            volume: VolumeCurve::default(),
            level: 100,
            pan: 0,
            mute: false,
            solo: false,
            tune: 0,
            decay: 50,
            cut: 0,
            cut_by: 0,
            envelope: if generator == Generator::Synth {
                Envelope::synth_default()
            } else {
                Envelope::default()
            },
            synth: SynthPatch::default(),
            slicer: SlicerConfig::default(),
            plugin: (generator == Generator::Plugin).then(PluginSpec::default_fm_synth),
        }
    }

    pub fn default_pitch(&self) -> u8 {
        self.generator.default_pitch(self.sample.is_some())
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Pattern {
    pub id: u32,
    pub name: String,
    pub color: usize,
    pub bars: usize,
    #[serde(default)]
    pub tracks: BTreeMap<u32, Vec<Note>>,
}

impl Pattern {
    pub fn new(id: u32, name: String, color: usize, bars: usize) -> Self {
        Self {
            id,
            name,
            color: color % 8,
            bars: bars.clamp(1, MAX_PATTERN_BARS),
            tracks: BTreeMap::new(),
        }
    }

    pub fn steps(&self) -> usize {
        self.bars * STEPS
    }

    pub fn ticks(&self) -> usize {
        self.bars * TICKS_PER_BAR
    }

    pub fn notes(&self, channel_id: u32) -> &[Note] {
        self.tracks.get(&channel_id).map_or(&[], Vec::as_slice)
    }

    pub fn notes_mut(&mut self, channel_id: u32) -> &mut Vec<Note> {
        self.tracks.entry(channel_id).or_default()
    }

    pub fn prune_empty(&mut self) {
        self.tracks.retain(|_, notes| !notes.is_empty());
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct PlaylistTrack {
    pub name: String,
    #[serde(default)]
    pub mute: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Clip {
    pub id: u32,
    pub pattern_id: u32,
    pub track: usize,
    pub start_step: usize,
    pub length_steps: usize,
    #[serde(default)]
    pub offset_steps: usize,
    #[serde(default)]
    pub muted: bool,
}

fn default_stretch_ratio() -> f32 {
    1.0
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct AudioClip {
    pub id: u32,
    pub asset_id: u32,
    pub track: usize,
    pub mixer_track: u32,
    pub start_tick: usize,
    pub length_ticks: usize,
    #[serde(default)]
    pub offset_frames: usize,
    #[serde(default = "unity")]
    pub gain: u8,
    #[serde(default)]
    pub fade_in_ms: u16,
    #[serde(default)]
    pub fade_out_ms: u16,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub stretch_mode: StretchMode,
    #[serde(default = "default_stretch_ratio")]
    pub stretch_ratio: f32,
    #[serde(default)]
    pub pitch_semitones: i8,
}

#[derive(Clone, PartialEq, Debug)]
pub struct StemRender {
    pub filename: String,
    pub label: String,
    pub audio: Vec<f32>,
}

pub fn sanitize_stem_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "track".into()
    } else {
        out.chars().take(48).collect()
    }
}

pub(crate) fn audio_clip_frame(
    asset: &AudioAsset,
    clip: &AudioClip,
    rel_frame: usize,
    total_frames: usize,
) -> [f32; 2] {
    let speed = f64::from(asset.rate) / RATE as f64;
    let pos = clip.offset_frames as f64 + rel_frame as f64 * speed;
    if pos >= asset.frames() as f64 {
        return [0.; 2];
    }
    let fade = |f: usize, ms: u16| {
        if ms == 0 {
            1.
        } else {
            (f as f32 / (f32::from(ms) * 48.)).min(1.)
        }
    };
    let env = fade(rel_frame, clip.fade_in_ms)
        * fade(total_frames.saturating_sub(rel_frame + 1), clip.fade_out_ms);
    let g = fader_to_gain(clip.gain) * env;
    let raw = asset.sample_at_pos(pos);
    [raw[0] * g, raw[1] * g]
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
    #[serde(default)]
    pub loop_range: Option<(usize, usize)>,
    pub channels: Vec<Channel>,
    pub mixer_tracks: Vec<MixerTrack>,
    pub patterns: Vec<Pattern>,
    pub playlist_tracks: Vec<PlaylistTrack>,
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub auto_clips: Vec<AutomationClip>,
    #[serde(default)]
    pub audio_assets: Vec<AudioAsset>,
    #[serde(default)]
    pub audio_clips: Vec<AudioClip>,
    #[serde(default)]
    pub midi_mappings: Vec<midi::MidiCcMapping>,
    pub next_id: u32,
}

fn unity() -> u8 {
    100
}

impl Default for Song {
    fn default() -> Self {
        let mut mixer_tracks = Vec::with_capacity(LANES);
        let mut channels = Vec::with_capacity(LANES);
        for (i, g) in Generator::STARTERS.into_iter().enumerate() {
            let trk_id = (i + 1) as u32;
            let ch_id = (LANES + i + 1) as u32;
            mixer_tracks.push(MixerTrack::new(
                trk_id,
                g.default_name().to_string(),
                g.default_color(),
            ));
            let mut ch = Channel::new(ch_id, g);
            ch.mixer_track = trk_id;
            channels.push(ch);
        }
        let playlist_tracks = (0..LANES)
            .map(|i| PlaylistTrack {
                name: format!("Track {}", i + 1),
                mute: false,
            })
            .collect();
        let patterns = vec![Pattern::new(1, "Pattern 1".into(), 0, 1)];
        let clips = vec![Clip {
            id: 1,
            pattern_id: 1,
            track: 0,
            start_step: 0,
            length_steps: STEPS,
            offset_steps: 0,
            muted: false,
        }];
        Self {
            version: 9,
            master_inserts: Chain::default(),
            master: 100,
            bpm: 120,
            swing: 0,
            bars: 1,
            loop_range: None,
            channels,
            mixer_tracks,
            patterns,
            playlist_tracks,
            clips,
            auto_clips: Vec::new(),
            audio_assets: Vec::new(),
            audio_clips: Vec::new(),
            midi_mappings: Vec::new(),
            next_id: 100,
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

#[derive(Deserialize)]
struct LegacyEnvelope {
    start: u8,
    ends: [u8; BARS],
}
#[derive(Deserialize)]
struct LegacyNote {
    step: u8,
    pitch: u8,
    length: u8,
    velocity: u8,
}
#[derive(Deserialize)]
struct LegacyLane {
    #[serde(default)]
    inserts: Chain,
    #[serde(default)]
    sample: Option<Sample>,
    #[serde(default)]
    volume: Option<LegacyEnvelope>,
    level: u8,
    pan: i8,
    mute: bool,
    solo: bool,
    tune: i8,
    decay: u8,
    clips: [Option<usize>; BARS],
    patterns: [Vec<LegacyNote>; BANKS],
}
#[derive(Deserialize)]
struct LegacySongV4 {
    version: u8,
    #[serde(default)]
    master_inserts: Chain,
    #[serde(default = "unity")]
    master: u8,
    bpm: u16,
    swing: u8,
    bars: usize,
    lanes: [LegacyLane; LANES],
}

#[derive(Deserialize)]
struct LegacyNoteV5 {
    step: u16,
    pitch: u8,
    length: u16,
    velocity: u8,
}
#[derive(Deserialize)]
struct LegacyPatternV5 {
    id: u32,
    name: String,
    color: usize,
    bars: usize,
    #[serde(default)]
    tracks: BTreeMap<u32, Vec<LegacyNoteV5>>,
}
#[derive(Deserialize)]
struct LegacyChannelV5 {
    id: u32,
    name: String,
    color: usize,
    generator: Generator,
    #[serde(default)]
    inserts: Chain,
    #[serde(default)]
    sample: Option<Sample>,
    #[serde(default)]
    volume: VolumeCurve,
    level: u8,
    pan: i8,
    mute: bool,
    solo: bool,
    tune: i8,
    decay: u8,
}
#[derive(Deserialize)]
struct LegacySongV5 {
    #[serde(default)]
    master_inserts: Chain,
    #[serde(default = "unity")]
    master: u8,
    bpm: u16,
    swing: u8,
    bars: usize,
    #[serde(default)]
    loop_range: Option<(usize, usize)>,
    channels: Vec<LegacyChannelV5>,
    patterns: Vec<LegacyPatternV5>,
    playlist_tracks: Vec<PlaylistTrack>,
    clips: Vec<Clip>,
    next_id: u32,
}

#[derive(Deserialize)]
struct LegacyChannelV6 {
    id: u32,
    name: String,
    color: usize,
    generator: Generator,
    #[serde(default)]
    inserts: Chain,
    #[serde(default)]
    sample: Option<Sample>,
    #[serde(default)]
    volume: VolumeCurve,
    level: u8,
    pan: i8,
    mute: bool,
    solo: bool,
    tune: i8,
    decay: u8,
    #[serde(default)]
    cut: u8,
    #[serde(default)]
    cut_by: u8,
    #[serde(default)]
    envelope: Envelope,
    #[serde(default)]
    synth: SynthPatch,
}
#[derive(Deserialize)]
struct LegacySongV6 {
    #[serde(default)]
    master_inserts: Chain,
    #[serde(default = "unity")]
    master: u8,
    bpm: u16,
    swing: u8,
    bars: usize,
    #[serde(default)]
    loop_range: Option<(usize, usize)>,
    channels: Vec<LegacyChannelV6>,
    patterns: Vec<Pattern>,
    playlist_tracks: Vec<PlaylistTrack>,
    clips: Vec<Clip>,
    next_id: u32,
}

fn migrate_v6(old: LegacySongV6) -> Song {
    let max_used = old
        .channels
        .iter()
        .map(|c| c.id)
        .chain(old.patterns.iter().map(|p| p.id))
        .chain(old.clips.iter().map(|c| c.id))
        .max()
        .unwrap_or(0);
    let mut next_id = old.next_id.max(max_used.saturating_add(1)).max(1);
    let mut alloc = || {
        let id = next_id;
        next_id = next_id.saturating_add(1);
        id
    };

    let mut mixer_tracks = Vec::with_capacity(old.channels.len());
    let mut channels = Vec::with_capacity(old.channels.len());
    for c in old.channels {
        let trk_id = alloc();
        mixer_tracks.push(MixerTrack {
            id: trk_id,
            name: c.name.clone(),
            color: c.color,
            inserts: c.inserts,
            level: c.level,
            pan: c.pan,
            mute: c.mute,
            solo: c.solo,
            to_master: true,
            sends: Vec::new(),
        });
        channels.push(Channel {
            id: c.id,
            name: c.name,
            color: c.color,
            generator: c.generator,
            mixer_track: trk_id,
            sample: c.sample,
            volume: c.volume,
            level: 100,
            pan: 0,
            mute: false,
            solo: false,
            tune: c.tune,
            decay: c.decay,
            cut: c.cut,
            cut_by: c.cut_by,
            envelope: c.envelope,
            synth: c.synth,
            slicer: SlicerConfig::default(),
            plugin: None,
        });
    }

    Song {
        version: 9,
        master_inserts: old.master_inserts,
        master: old.master,
        bpm: old.bpm,
        swing: old.swing,
        bars: old.bars,
        loop_range: old.loop_range,
        channels,
        mixer_tracks,
        patterns: old.patterns,
        playlist_tracks: old.playlist_tracks,
        clips: old.clips,
        auto_clips: Vec::new(),
        audio_assets: Vec::new(),
        audio_clips: Vec::new(),
        midi_mappings: Vec::new(),
        next_id,
    }
}

fn migrate_v5(old: LegacySongV5) -> Song {
    let mut base_pitches = BTreeMap::new();
    let channels: Vec<LegacyChannelV6> = old
        .channels
        .into_iter()
        .map(|c| {
            let has_sample = c.sample.is_some();
            base_pitches.insert(c.id, c.generator.default_pitch(has_sample));
            LegacyChannelV6 {
                id: c.id,
                name: c.name,
                color: c.color,
                generator: c.generator,
                inserts: c.inserts,
                sample: c.sample,
                volume: c.volume,
                level: c.level,
                pan: c.pan,
                mute: c.mute,
                solo: c.solo,
                tune: c.tune,
                decay: c.decay,
                cut: 0,
                cut_by: 0,
                envelope: if c.generator == Generator::Synth {
                    Envelope::synth_default()
                } else {
                    Envelope::default()
                },
                synth: SynthPatch::default(),
            }
        })
        .collect();
    let patterns = old
        .patterns
        .into_iter()
        .map(|p| {
            let tracks = p
                .tracks
                .into_iter()
                .map(|(ch_id, notes)| {
                    let base = base_pitches.get(&ch_id).copied().unwrap_or(ROOT_PITCH);
                    let mapped = notes
                        .into_iter()
                        .map(|n| Note {
                            tick: u32::from(n.step) * TICKS_PER_STEP as u32,
                            pitch: n.pitch.saturating_add(base).min(MAX_PITCH),
                            length: u32::from(n.length) * TICKS_PER_STEP as u32,
                            velocity: n.velocity,
                            pan: 0,
                            slide: false,
                        })
                        .collect();
                    (ch_id, mapped)
                })
                .collect();
            Pattern {
                id: p.id,
                name: p.name,
                color: p.color,
                bars: p.bars,
                tracks,
            }
        })
        .collect();
    migrate_v6(LegacySongV6 {
        master_inserts: old.master_inserts,
        master: old.master,
        bpm: old.bpm,
        swing: old.swing,
        bars: old.bars,
        loop_range: old.loop_range,
        channels,
        patterns,
        playlist_tracks: old.playlist_tracks,
        clips: old.clips,
        next_id: old.next_id,
    })
}

pub(crate) fn step_frame(bar_frames: usize, swing: u8, abs_step: usize) -> usize {
    (abs_step / STEPS) * bar_frames + onset(bar_frames, abs_step % STEPS, swing)
}

pub(crate) fn tick_frame(bar_frames: usize, swing: u8, abs_tick: usize) -> usize {
    let step = abs_tick / TICKS_PER_STEP;
    let rem = abs_tick % TICKS_PER_STEP;
    let start = step_frame(bar_frames, swing, step);
    if rem == 0 {
        start
    } else {
        let next = step_frame(bar_frames, swing, step + 1);
        start + (next.saturating_sub(start) * rem) / TICKS_PER_STEP
    }
}

impl Song {
    pub fn version(&self) -> u8 {
        self.version
    }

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
                for (i, t) in old.tracks.into_iter().enumerate() {
                    song.mixer_tracks[i].level = t.level;
                    song.mixer_tracks[i].mute = t.mute;
                    song.mixer_tracks[i].solo = t.solo;
                    let ch = &mut song.channels[i];
                    ch.level = 100;
                    ch.tune = t.tune;
                    ch.decay = t.decay;
                    let ch_id = ch.id;
                    for (step, velocity) in t.steps.into_iter().enumerate() {
                        if velocity > 0 {
                            song.patterns[0].notes_mut(ch_id).push(Note {
                                tick: (step * TICKS_PER_STEP) as u32,
                                pitch: ROOT_PITCH,
                                length: TICKS_PER_STEP as u32,
                                velocity,
                                pan: 0,
                                slide: false,
                            });
                        }
                    }
                }
                song
            }
            Some(2..=4) => {
                let old: LegacySongV4 = serde_json::from_value(value).map_err(|e| e.to_string())?;
                migrate_v4(old)?
            }
            Some(5) => {
                let old: LegacySongV5 = serde_json::from_value(value).map_err(|e| e.to_string())?;
                migrate_v5(old)
            }
            Some(6) => {
                let old: LegacySongV6 = serde_json::from_value(value).map_err(|e| e.to_string())?;
                migrate_v6(old)
            }
            Some(7..=8) => {
                let mut song: Self = serde_json::from_value(value).map_err(|e| e.to_string())?;
                song.version = 9;
                song
            }
            Some(9) => serde_json::from_value(value).map_err(|e| e.to_string())?,
            _ => return Err("Unsupported OxyLoops project version".into()),
        };
        song.validate()?;
        Ok(song)
    }

    pub fn load_bundle(bytes: &[u8]) -> Result<Self, String> {
        bundle::load_bundle(bytes)
    }

    pub fn save_bundle(&self) -> Result<Vec<u8>, String> {
        bundle::save_bundle(self)
    }

    pub fn load_any(bytes: &[u8]) -> Result<Self, String> {
        if bundle::is_zip(bytes) {
            bundle::load_bundle(bytes)
        } else {
            Self::load(bytes)
        }
    }

    pub fn mixer_topological_order(&self) -> Result<Vec<usize>, String> {
        let n = self.mixer_tracks.len();
        let id_to_idx: BTreeMap<u32, usize> = self
            .mixer_tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id, i))
            .collect();
        let mut indegree = vec![0usize; n];
        let mut adj = vec![Vec::new(); n];
        for (src, trk) in self.mixer_tracks.iter().enumerate() {
            for send in &trk.sends {
                let Some(&dst) = id_to_idx.get(&send.to_track) else {
                    return Err("Send references unknown mixer track".into());
                };
                if dst == src {
                    return Err("Mixer track cannot send to itself".into());
                }
                adj[src].push(dst);
                indegree[dst] += 1;
            }
        }
        let mut queue: std::collections::VecDeque<usize> = indegree
            .iter()
            .enumerate()
            .filter_map(|(i, &d)| (d == 0).then_some(i))
            .collect();
        let mut order = Vec::with_capacity(n);
        while let Some(u) = queue.pop_front() {
            order.push(u);
            for &v in &adj[u] {
                indegree[v] -= 1;
                if indegree[v] == 0 {
                    queue.push_back(v);
                }
            }
        }
        if order.len() != n {
            return Err("Mixer send routing contains a cycle".into());
        }
        Ok(order)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.master_inserts.validate()?;
        if self.version != 9
            || self.master > MAX_FADER
            || !(40..=240).contains(&self.bpm)
            || self.swing > 75
            || !(1..=MAX_SONG_BARS).contains(&self.bars)
        {
            return Err("Invalid timing or song length".into());
        }
        if let Some((start, end)) = self.loop_range
            && (start >= end || end > self.bars)
        {
            return Err("Invalid loop range".into());
        }
        if self.mixer_tracks.is_empty() || self.mixer_tracks.len() > MAX_MIXER_TRACKS {
            return Err("Mixer track count out of range".into());
        }
        let mut track_ids = HashSet::with_capacity(self.mixer_tracks.len());
        for trk in &self.mixer_tracks {
            if !track_ids.insert(trk.id) {
                return Err("Duplicate mixer track ID".into());
            }
            if trk.name.trim().is_empty() || trk.name.len() > 128 || trk.color >= 8 {
                return Err("Invalid mixer track metadata".into());
            }
            trk.inserts.validate()?;
            if trk.level > MAX_FADER
                || !(-100..=100).contains(&trk.pan)
                || trk.sends.len() > MAX_SENDS
            {
                return Err(format!("Invalid settings on mixer track {}", trk.name));
            }
            let mut seen_sends = HashSet::with_capacity(trk.sends.len());
            for send in &trk.sends {
                if send.amount > 100 || !seen_sends.insert(send.to_track) {
                    return Err(format!("Invalid send on mixer track {}", trk.name));
                }
            }
        }
        self.mixer_topological_order()?;

        if self.channels.is_empty() || self.channels.len() > MAX_CHANNELS {
            return Err("Channel count out of range".into());
        }
        let mut channel_ids = HashSet::with_capacity(self.channels.len());
        for ch in &self.channels {
            if !channel_ids.insert(ch.id) {
                return Err("Duplicate channel ID".into());
            }
            if ch.name.trim().is_empty() || ch.name.len() > 128 || ch.color >= 8 {
                return Err("Invalid channel metadata".into());
            }
            if !track_ids.contains(&ch.mixer_track) {
                return Err(format!(
                    "Channel {} references unknown mixer track",
                    ch.name
                ));
            }
            if let Some(sample) = &ch.sample {
                sample.validate()?;
            }
            ch.slicer.validate(ch.sample.as_ref())?;
            if let Some(plugin) = &ch.plugin {
                plugin.validate()?;
            }
            ch.envelope.validate()?;
            ch.synth.validate()?;
            if ch.cut > MAX_CHOKE_GROUP || ch.cut_by > MAX_CHOKE_GROUP {
                return Err(format!("Invalid choke group on {}", ch.name));
            }
            if ch.volume.points.len() > MAX_SONG_BARS + 1
                || ch.volume.points.iter().any(|&v| v > 100)
                || ch.level > MAX_FADER
                || !(-100..=100).contains(&ch.pan)
                || !(-12..=12).contains(&ch.tune)
                || !(1..=100).contains(&ch.decay)
            {
                return Err(format!("Invalid settings on {}", ch.name));
            }
        }
        if self.patterns.is_empty() || self.patterns.len() > MAX_PATTERNS {
            return Err("Pattern count out of range".into());
        }
        let mut pattern_steps = BTreeMap::new();
        for pat in &self.patterns {
            if pattern_steps.contains_key(&pat.id) {
                return Err("Duplicate pattern ID".into());
            }
            if pat.name.trim().is_empty()
                || pat.name.len() > 128
                || pat.color >= 8
                || !(1..=MAX_PATTERN_BARS).contains(&pat.bars)
            {
                return Err("Invalid pattern metadata".into());
            }
            let max_steps = pat.steps();
            let max_ticks = pat.ticks() as u32;
            pattern_steps.insert(pat.id, max_steps);
            for (&ch_id, notes) in &pat.tracks {
                if !channel_ids.contains(&ch_id) {
                    return Err("Pattern references unknown channel".into());
                }
                let mut intervals: Vec<(bool, u8, u32, u32)> = Vec::with_capacity(notes.len());
                for n in notes {
                    let end = n.tick.checked_add(n.length);
                    if n.length == 0
                        || end.is_none_or(|e| e > max_ticks)
                        || n.pitch > MAX_PITCH
                        || !(1..=100).contains(&n.velocity)
                        || !(-100..=100).contains(&n.pan)
                    {
                        return Err("Invalid note".into());
                    }
                    intervals.push((n.slide, n.pitch, n.tick, n.tick + n.length));
                }
                intervals.sort_unstable();
                for pair in intervals.windows(2) {
                    let a = pair[0];
                    let b = pair[1];
                    if a.0 == b.0 && a.1 == b.1 && b.2 < a.3 {
                        return Err("Overlapping notes on one key".into());
                    }
                }
            }
        }
        if self.playlist_tracks.is_empty() || self.playlist_tracks.len() > MAX_PLAYLIST_TRACKS {
            return Err("Playlist track count out of range".into());
        }
        if self.playlist_tracks.iter().any(|t| t.name.len() > 128) {
            return Err("Invalid playlist track name".into());
        }
        if self.clips.len() > MAX_CLIPS {
            return Err("Too many playlist clips".into());
        }
        let max_song_steps = MAX_SONG_BARS * STEPS;
        let mut clip_ids = HashSet::with_capacity(self.clips.len());
        for clip in &self.clips {
            if !clip_ids.insert(clip.id) {
                return Err("Duplicate clip ID".into());
            }
            let Some(&pat_steps) = pattern_steps.get(&clip.pattern_id) else {
                return Err("Clip references unknown pattern".into());
            };
            let end = clip.start_step.checked_add(clip.length_steps);
            if clip.track >= self.playlist_tracks.len()
                || clip.length_steps == 0
                || end.is_none_or(|e| e > max_song_steps)
                || clip.offset_steps >= pat_steps
            {
                return Err("Invalid playlist clip".into());
            }
        }
        if self.auto_clips.len() > MAX_AUTO_CLIPS {
            return Err("Too many automation clips".into());
        }
        let mut auto_ids = HashSet::with_capacity(self.auto_clips.len());
        for auto in &self.auto_clips {
            if !auto_ids.insert(auto.id) {
                return Err("Duplicate automation clip ID".into());
            }
            if auto.name.trim().is_empty()
                || auto.name.len() > 128
                || auto.color >= 8
                || auto.track >= self.playlist_tracks.len()
                || auto.length_steps == 0
                || auto
                    .start_step
                    .checked_add(auto.length_steps)
                    .is_none_or(|e| e > max_song_steps)
                || auto.points.len() > MAX_AUTO_POINTS
            {
                return Err("Invalid automation clip".into());
            }
            match auto.target {
                AutomationTarget::ChannelLevel { channel_id }
                | AutomationTarget::ChannelPan { channel_id }
                | AutomationTarget::SynthCutoff { channel_id }
                | AutomationTarget::SynthResonance { channel_id }
                | AutomationTarget::ChannelPluginParam { channel_id, .. } => {
                    if !channel_ids.contains(&channel_id) {
                        return Err("Automation clip references unknown channel".into());
                    }
                }
                AutomationTarget::TrackLevel { track_id }
                | AutomationTarget::TrackPan { track_id } => {
                    if !track_ids.contains(&track_id) {
                        return Err("Automation clip references unknown mixer track".into());
                    }
                }
                AutomationTarget::TrackSend { track_id, to_track } => {
                    if !track_ids.contains(&track_id) || !track_ids.contains(&to_track) {
                        return Err("Automation clip references unknown send track".into());
                    }
                }
                AutomationTarget::InsertParam { track_id, slot, .. }
                | AutomationTarget::InsertPluginParam { track_id, slot, .. } => {
                    if !track_ids.contains(&track_id) || usize::from(slot) >= effects::MAX_SLOTS {
                        return Err("Automation clip references invalid insert slot".into());
                    }
                }
                AutomationTarget::MasterLevel => {}
            }
            let max_local_tick = (auto.length_steps * TICKS_PER_STEP) as u32;
            let mut prev_tick = 0u32;
            for (idx, pt) in auto.points.iter().enumerate() {
                if pt.tick > max_local_tick
                    || (idx > 0 && pt.tick < prev_tick)
                    || !pt.value.is_finite()
                    || !(0.0..=1.0).contains(&pt.value)
                    || !pt.tension.is_finite()
                    || !(-1.0..=1.0).contains(&pt.tension)
                {
                    return Err("Invalid automation breakpoint".into());
                }
                prev_tick = pt.tick;
            }
        }
        if self.audio_assets.len() > MAX_AUDIO_ASSETS {
            return Err("Too many audio assets".into());
        }
        let mut asset_ids = HashSet::with_capacity(self.audio_assets.len());
        for asset in &self.audio_assets {
            if !asset_ids.insert(asset.id) {
                return Err("Duplicate audio asset ID".into());
            }
            asset.validate()?;
        }
        if self.audio_clips.len() > MAX_AUDIO_CLIPS {
            return Err("Too many audio clips".into());
        }
        let max_song_ticks = MAX_SONG_BARS * TICKS_PER_BAR;
        let mut audio_clip_ids = HashSet::with_capacity(self.audio_clips.len());
        for ac in &self.audio_clips {
            if !audio_clip_ids.insert(ac.id) {
                return Err("Duplicate audio clip ID".into());
            }
            let Some(asset) = self.audio_assets.iter().find(|a| a.id == ac.asset_id) else {
                return Err("Audio clip references unknown asset".into());
            };
            let end = ac.start_tick.checked_add(ac.length_ticks);
            if ac.track >= self.playlist_tracks.len()
                || !track_ids.contains(&ac.mixer_track)
                || ac.length_ticks == 0
                || end.is_none_or(|e| e > max_song_ticks)
                || ac.offset_frames >= asset.frames()
                || ac.gain > MAX_FADER
                || ac.fade_in_ms > 5000
                || ac.fade_out_ms > 5000
                || !ac.stretch_ratio.is_finite()
                || !(stretch::MIN_STRETCH_RATIO..=stretch::MAX_STRETCH_RATIO)
                    .contains(&ac.stretch_ratio)
                || !(-stretch::MAX_PITCH_SEMITONES..=stretch::MAX_PITCH_SEMITONES)
                    .contains(&ac.pitch_semitones)
            {
                return Err("Invalid playlist audio clip".into());
            }
        }
        if self.midi_mappings.len() > MAX_MIDI_MAPPINGS {
            return Err("Too many MIDI CC mappings".into());
        }
        for map in &self.midi_mappings {
            if map.cc > 127 || map.midi_channel.is_some_and(|ch| ch > 15) {
                return Err("Invalid MIDI CC mapping".into());
            }
            match map.target {
                AutomationTarget::ChannelLevel { channel_id }
                | AutomationTarget::ChannelPan { channel_id }
                | AutomationTarget::SynthCutoff { channel_id }
                | AutomationTarget::SynthResonance { channel_id }
                | AutomationTarget::ChannelPluginParam { channel_id, .. } => {
                    if !channel_ids.contains(&channel_id) {
                        return Err("MIDI mapping references unknown channel".into());
                    }
                }
                AutomationTarget::TrackLevel { track_id }
                | AutomationTarget::TrackPan { track_id } => {
                    if !track_ids.contains(&track_id) {
                        return Err("MIDI mapping references unknown mixer track".into());
                    }
                }
                AutomationTarget::TrackSend { track_id, to_track } => {
                    if !track_ids.contains(&track_id) || !track_ids.contains(&to_track) {
                        return Err("MIDI mapping references unknown send track".into());
                    }
                }
                AutomationTarget::InsertParam { track_id, slot, .. }
                | AutomationTarget::InsertPluginParam { track_id, slot, .. } => {
                    if !track_ids.contains(&track_id) || usize::from(slot) >= effects::MAX_SLOTS {
                        return Err("MIDI mapping references invalid insert slot".into());
                    }
                }
                AutomationTarget::MasterLevel => {}
            }
        }
        Ok(())
    }

    pub fn save(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("validated song fields serialize")
    }

    pub fn alloc_id(&mut self) -> u32 {
        let max_used = self
            .channels
            .iter()
            .map(|c| c.id)
            .chain(self.mixer_tracks.iter().map(|t| t.id))
            .chain(self.patterns.iter().map(|p| p.id))
            .chain(self.clips.iter().map(|c| c.id))
            .chain(self.auto_clips.iter().map(|a| a.id))
            .chain(self.audio_assets.iter().map(|a| a.id))
            .chain(self.audio_clips.iter().map(|c| c.id))
            .max()
            .unwrap_or(0);
        let id = self.next_id.max(max_used.saturating_add(1)).max(1);
        self.next_id = id.saturating_add(1);
        id
    }

    pub fn audio_asset(&self, id: u32) -> Option<&AudioAsset> {
        self.audio_assets.iter().find(|a| a.id == id)
    }

    pub fn audio_asset_index(&self, id: u32) -> Option<usize> {
        self.audio_assets.iter().position(|a| a.id == id)
    }

    pub fn add_audio_asset_and_clip(
        &mut self,
        mut asset: AudioAsset,
        track: usize,
        mixer_track: u32,
        start_tick: usize,
    ) -> Option<u32> {
        if self.audio_assets.len() >= MAX_AUDIO_ASSETS
            || self.audio_clips.len() >= MAX_AUDIO_CLIPS
            || asset.validate().is_err()
        {
            return None;
        }
        let target_track = track.min(self.playlist_tracks.len().saturating_sub(1));
        let target_mixer = if self.mixer_track_index(mixer_track).is_some() {
            mixer_track
        } else {
            self.mixer_tracks.first()?.id
        };
        let asset_id = self.alloc_id();
        let clip_id = self.alloc_id();
        asset.id = asset_id;
        let secs = asset.duration_secs();
        let ticks_per_sec = f32::from(self.bpm) * TICKS_PER_BAR as f32 / 240.;
        let max_song_ticks = MAX_SONG_BARS * TICKS_PER_BAR;
        let start = start_tick.min(max_song_ticks.saturating_sub(1));
        let length_ticks =
            ((secs * ticks_per_sec).ceil() as usize).clamp(1, max_song_ticks - start);
        self.audio_assets.push(asset);
        self.audio_clips.push(AudioClip {
            id: clip_id,
            asset_id,
            track: target_track,
            mixer_track: target_mixer,
            start_tick: start,
            length_ticks,
            offset_frames: 0,
            gain: 100,
            fade_in_ms: 0,
            fade_out_ms: 0,
            muted: false,
            stretch_mode: StretchMode::Off,
            stretch_ratio: 1.0,
            pitch_semitones: 0,
        });
        let end_bar = (start + length_ticks).div_ceil(TICKS_PER_BAR);
        self.bars = self.bars.max(end_bar.min(MAX_SONG_BARS));
        Some(clip_id)
    }

    pub fn fit_audio_clip_to_bars(&mut self, clip_id: u32, bars: usize) -> bool {
        let Some(pos) = self.audio_clips.iter().position(|c| c.id == clip_id) else {
            return false;
        };
        let asset_id = self.audio_clips[pos].asset_id;
        let Some(asset) = self.audio_asset(asset_id) else {
            return false;
        };
        let src_secs = asset.duration_secs().max(0.01);
        let target_bars = bars.clamp(1, MAX_SONG_BARS);
        let target_secs = target_bars as f32 * 240. / f32::from(self.bpm.max(40));
        let ratio =
            (target_secs / src_secs).clamp(stretch::MIN_STRETCH_RATIO, stretch::MAX_STRETCH_RATIO);
        let clip = &mut self.audio_clips[pos];
        clip.stretch_mode = StretchMode::Stretch;
        clip.stretch_ratio = ratio;
        clip.offset_frames = 0;
        let max_len = (MAX_SONG_BARS * TICKS_PER_BAR).saturating_sub(clip.start_tick);
        clip.length_ticks = (target_bars * TICKS_PER_BAR).clamp(1, max_len.max(1));
        let end_bar = (clip.start_tick + clip.length_ticks).div_ceil(TICKS_PER_BAR);
        self.bars = self.bars.max(end_bar.min(MAX_SONG_BARS));
        true
    }

    pub fn remove_audio_clip(&mut self, clip_id: u32) {
        let Some(pos) = self.audio_clips.iter().position(|c| c.id == clip_id) else {
            return;
        };
        let asset_id = self.audio_clips.remove(pos).asset_id;
        if !self.audio_clips.iter().any(|c| c.asset_id == asset_id) {
            self.audio_assets.retain(|a| a.id != asset_id);
        }
    }

    pub fn trim_audio_clip_left_from(
        &mut self,
        clip_id: u32,
        orig_start_tick: usize,
        orig_end_tick: usize,
        orig_offset_frames: usize,
        new_start_tick: usize,
    ) {
        let Some(pos) = self.audio_clips.iter().position(|c| c.id == clip_id) else {
            return;
        };
        let asset_id = self.audio_clips[pos].asset_id;
        let Some(asset) = self.audio_assets.iter().find(|a| a.id == asset_id) else {
            return;
        };
        let asset_frames = asset.frames();
        let asset_rate = f64::from(asset.rate);
        let bpm = f64::from(self.bpm.max(40));
        let clamped_start = new_start_tick.min(orig_end_tick.saturating_sub(1));
        let delta_ticks = clamped_start as isize - orig_start_tick as isize;
        let ticks_per_sec = bpm * TICKS_PER_BAR as f64 / 240.;
        let clip = &mut self.audio_clips[pos];
        let speed = if clip.stretch_mode == StretchMode::Stretch {
            1.0 / f64::from(
                clip.stretch_ratio
                    .clamp(stretch::MIN_STRETCH_RATIO, stretch::MAX_STRETCH_RATIO),
            )
        } else {
            1.0
        };
        let delta_frames =
            ((delta_ticks as f64 / ticks_per_sec) * asset_rate * speed).round() as isize;
        let new_offset = (orig_offset_frames as isize + delta_frames)
            .clamp(0, asset_frames.saturating_sub(1) as isize) as usize;
        clip.start_tick = clamped_start;
        clip.length_ticks = orig_end_tick.saturating_sub(clamped_start).max(1);
        clip.offset_frames = new_offset;
    }

    /// Apply a normalized `0.0..=1.0` MIDI CC or automation value directly to a `Song` parameter.
    pub fn apply_normalized_target(&mut self, target: AutomationTarget, norm: f32) -> bool {
        let n = norm.clamp(0., 1.);
        match target {
            AutomationTarget::ChannelLevel { channel_id } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == channel_id) {
                    ch.level = (n * f32::from(MAX_FADER)).round() as u8;
                    return true;
                }
            }
            AutomationTarget::ChannelPan { channel_id } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == channel_id) {
                    ch.pan = (n * 200. - 100.).round().clamp(-100., 100.) as i8;
                    return true;
                }
            }
            AutomationTarget::SynthCutoff { channel_id } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == channel_id) {
                    ch.synth.filter.cutoff = auto_cutoff_hz(n).round().clamp(60., 18_000.) as u16;
                    return true;
                }
            }
            AutomationTarget::SynthResonance { channel_id } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == channel_id) {
                    ch.synth.filter.resonance = auto_res_value(n).round().clamp(0., 90.) as u8;
                    return true;
                }
            }
            AutomationTarget::ChannelPluginParam {
                channel_id,
                param_id,
            } => {
                if let Some(ch) = self.channels.iter_mut().find(|c| c.id == channel_id)
                    && let Some(spec) = ch.plugin.as_mut()
                {
                    return spec.set_param_normalized(param_id, n);
                }
            }
            AutomationTarget::TrackLevel { track_id } => {
                if let Some(trk) = self.mixer_tracks.iter_mut().find(|t| t.id == track_id) {
                    trk.level = (n * f32::from(MAX_FADER)).round() as u8;
                    return true;
                }
            }
            AutomationTarget::TrackPan { track_id } => {
                if let Some(trk) = self.mixer_tracks.iter_mut().find(|t| t.id == track_id) {
                    trk.pan = (n * 200. - 100.).round().clamp(-100., 100.) as i8;
                    return true;
                }
            }
            AutomationTarget::TrackSend { track_id, to_track } => {
                if let Some(trk) = self.mixer_tracks.iter_mut().find(|t| t.id == track_id)
                    && let Some(send) = trk.sends.iter_mut().find(|s| s.to_track == to_track)
                {
                    send.amount = (n * 100.).round().clamp(0., 100.) as u8;
                    return true;
                }
            }
            AutomationTarget::InsertParam {
                track_id,
                slot,
                param,
            } => {
                if let Some(trk) = self.mixer_tracks.iter_mut().find(|t| t.id == track_id)
                    && let Some(ins) = trk.inserts.slots.get_mut(usize::from(slot))
                {
                    match &mut ins.effect {
                        effects::Effect::ParametricEq { bands } => {
                            if param == 0 {
                                bands[2].gain_db = (n * 36. - 18.).round().clamp(-18., 18.) as i8;
                                return true;
                            }
                        }
                        effects::Effect::Saturator { drive, mix, .. } => match param {
                            0 => {
                                *drive = (n * 100.).round() as u8;
                                return true;
                            }
                            1 => {
                                *mix = (n * 100.).round() as u8;
                                return true;
                            }
                            _ => {}
                        },
                        effects::Effect::Filter {
                            cutoff,
                            resonance,
                            mix,
                            ..
                        } => match param {
                            0 => {
                                *cutoff = auto_cutoff_hz(n).round().clamp(40., 18_500.) as u16;
                                return true;
                            }
                            1 => {
                                *resonance = auto_res_value(n).round().clamp(0., 90.) as u8;
                                return true;
                            }
                            2 => {
                                *mix = (n * 100.).round() as u8;
                                return true;
                            }
                            _ => {}
                        },
                        effects::Effect::Reverb { mix, .. }
                        | effects::Effect::Delay { mix, .. } => {
                            if param == 0 {
                                *mix = (n * 100.).round() as u8;
                                return true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            AutomationTarget::InsertPluginParam {
                track_id,
                slot,
                param_id,
            } => {
                if let Some(trk) = self.mixer_tracks.iter_mut().find(|t| t.id == track_id)
                    && let Some(ins) = trk.inserts.slots.get_mut(usize::from(slot))
                    && let effects::Effect::Plugin(spec) = &mut ins.effect
                {
                    return spec.set_param_normalized(param_id, n);
                }
            }
            AutomationTarget::MasterLevel => {
                self.master = (n * f32::from(MAX_FADER)).round() as u8;
                return true;
            }
        }
        false
    }

    /// Import the first non-empty SMF track into `(pattern_idx, channel_idx)`, expanding pattern bars as needed.
    pub fn import_smf_into_pattern(
        &mut self,
        smf: &midi::SmfImport,
        pattern_idx: usize,
        channel_idx: usize,
    ) -> usize {
        let Some(track) = smf.tracks.first() else {
            return 0;
        };
        let Some(ch_id) = self.channels.get(channel_idx).map(|c| c.id) else {
            return 0;
        };
        let Some(pat) = self.patterns.get_mut(pattern_idx) else {
            return 0;
        };
        pat.bars = pat.bars.max(smf.bars.clamp(1, MAX_PATTERN_BARS));
        let max_ticks = pat.ticks() as u32;
        let cleaned = midi::sanitize_track_notes(track.notes.clone(), max_ticks);
        let count = cleaned.len();
        pat.tracks.insert(ch_id, cleaned);
        count
    }

    pub fn channel_index(&self, id: u32) -> Option<usize> {
        self.channels.iter().position(|c| c.id == id)
    }

    pub fn mixer_track_index(&self, id: u32) -> Option<usize> {
        self.mixer_tracks.iter().position(|t| t.id == id)
    }

    pub fn track_audible(&self, index: usize) -> bool {
        let Some(trk) = self.mixer_tracks.get(index) else {
            return false;
        };
        !trk.mute && (trk.solo || !self.mixer_tracks.iter().any(|t| t.solo))
    }

    pub fn eval_auto_target(&self, target: AutomationTarget, abs_tick: f32) -> Option<f32> {
        let mut out = None;
        for clip in &self.auto_clips {
            if clip.target == target
                && let Some(v) = clip.eval_at_tick(abs_tick)
            {
                out = Some(v);
            }
        }
        out
    }

    pub fn add_mixer_track(&mut self, name: Option<String>) -> Option<usize> {
        if self.mixer_tracks.len() >= MAX_MIXER_TRACKS {
            return None;
        }
        let id = self.alloc_id();
        let idx = self.mixer_tracks.len();
        let label = name.unwrap_or_else(|| format!("Bus {}", idx + 1));
        self.mixer_tracks.push(MixerTrack::new(id, label, idx % 8));
        Some(idx)
    }

    pub fn remove_mixer_track(&mut self, index: usize) -> bool {
        if self.mixer_tracks.len() <= 1 || index >= self.mixer_tracks.len() {
            return false;
        }
        let removed_id = self.mixer_tracks.remove(index).id;
        let fallback_id = self.mixer_tracks[0].id;
        for ch in &mut self.channels {
            if ch.mixer_track == removed_id {
                ch.mixer_track = fallback_id;
            }
        }
        for trk in &mut self.mixer_tracks {
            trk.sends.retain(|s| s.to_track != removed_id);
        }
        for ac in &mut self.audio_clips {
            if ac.mixer_track == removed_id {
                ac.mixer_track = fallback_id;
            }
        }
        self.auto_clips.retain(|c| !c.target.uses_track(removed_id));
        self.midi_mappings
            .retain(|m| !m.target.uses_track(removed_id));
        true
    }

    pub fn would_create_send_cycle(&self, src_id: u32, dst_id: u32) -> bool {
        if src_id == dst_id {
            return true;
        }
        let mut stack = vec![dst_id];
        let mut visited = HashSet::new();
        while let Some(cur) = stack.pop() {
            if cur == src_id {
                return true;
            }
            if !visited.insert(cur) {
                continue;
            }
            if let Some(trk) = self.mixer_tracks.iter().find(|t| t.id == cur) {
                for s in &trk.sends {
                    stack.push(s.to_track);
                }
            }
        }
        false
    }

    pub fn set_send(
        &mut self,
        src_id: u32,
        dst_id: u32,
        amount: u8,
        sidechain: bool,
    ) -> Result<(), String> {
        if amount > 100 {
            return Err("Send amount out of range".into());
        }
        if !self.mixer_tracks.iter().any(|t| t.id == src_id)
            || !self.mixer_tracks.iter().any(|t| t.id == dst_id)
        {
            return Err("Send references unknown mixer track".into());
        }
        if self.would_create_send_cycle(src_id, dst_id) {
            return Err("Send routing would create a cycle".into());
        }
        let src = self
            .mixer_tracks
            .iter_mut()
            .find(|t| t.id == src_id)
            .unwrap();
        if let Some(existing) = src.sends.iter_mut().find(|s| s.to_track == dst_id) {
            existing.amount = amount;
            existing.sidechain = sidechain;
            Ok(())
        } else {
            if src.sends.len() >= MAX_SENDS {
                return Err("Too many sends on mixer track".into());
            }
            src.sends.push(SendRoute {
                to_track: dst_id,
                amount,
                sidechain,
            });
            Ok(())
        }
    }

    pub fn remove_send(&mut self, src_id: u32, dst_id: u32) {
        if let Some(src) = self.mixer_tracks.iter_mut().find(|t| t.id == src_id) {
            src.sends.retain(|s| s.to_track != dst_id);
        }
        self.auto_clips.retain(|c| {
            c.target
                != AutomationTarget::TrackSend {
                    track_id: src_id,
                    to_track: dst_id,
                }
        });
    }

    pub fn add_auto_clip(
        &mut self,
        target: AutomationTarget,
        track: usize,
        start_step: usize,
        length_steps: usize,
        initial: f32,
    ) -> Option<u32> {
        if self.auto_clips.len() >= MAX_AUTO_CLIPS || self.playlist_tracks.is_empty() {
            return None;
        }
        let max_song_steps = MAX_SONG_BARS * STEPS;
        let len = length_steps.max(1).min(max_song_steps);
        let start = start_step.min(max_song_steps.saturating_sub(len));
        let lane = track.min(self.playlist_tracks.len() - 1);
        let val = initial.clamp(0., 1.);
        let id = self.alloc_id();
        let name: String = target.label(self).chars().take(128).collect();
        let color = self.auto_clips.len() % 8;
        self.auto_clips.push(AutomationClip {
            id,
            name,
            color,
            target,
            track: lane,
            start_step: start,
            length_steps: len,
            muted: false,
            points: vec![
                AutoPoint {
                    tick: 0,
                    value: val,
                    tension: 0.,
                },
                AutoPoint {
                    tick: (len * TICKS_PER_STEP) as u32,
                    value: val,
                    tension: 0.,
                },
            ],
        });
        self.bars = self
            .bars
            .max((start + len).div_ceil(STEPS).min(MAX_SONG_BARS));
        Some(id)
    }

    pub fn remove_auto_clip(&mut self, id: u32) -> bool {
        let before = self.auto_clips.len();
        self.auto_clips.retain(|c| c.id != id);
        self.auto_clips.len() != before
    }

    pub fn pattern_index(&self, id: u32) -> Option<usize> {
        self.patterns.iter().position(|p| p.id == id)
    }

    pub fn pattern_by_id(&self, id: u32) -> Option<&Pattern> {
        self.patterns.iter().find(|p| p.id == id)
    }

    pub fn add_channel(&mut self, generator: Generator) -> Option<usize> {
        if self.channels.len() >= MAX_CHANNELS {
            return None;
        }
        let id = self.alloc_id();
        let mut ch = Channel::new(id, generator);
        let same = self
            .channels
            .iter()
            .filter(|c| c.generator == generator)
            .count();
        if same > 0 {
            ch.name = format!("{} {}", generator.default_name(), same + 1);
        }
        ch.mixer_track = if self.mixer_tracks.len() < MAX_MIXER_TRACKS {
            let trk_id = self.alloc_id();
            self.mixer_tracks
                .push(MixerTrack::new(trk_id, ch.name.clone(), ch.color));
            trk_id
        } else {
            self.mixer_tracks[0].id
        };
        let idx = self.channels.len();
        self.channels.push(ch);
        Some(idx)
    }

    pub fn add_sample_channel(&mut self, sample: Sample) -> Option<usize> {
        if self.channels.len() >= MAX_CHANNELS {
            return None;
        }
        let id = self.alloc_id();
        let stem = sample
            .name
            .rsplit_once('.')
            .map_or(sample.name.as_str(), |(s, _)| s)
            .trim();
        let name: String = if stem.is_empty() {
            format!("Sample {id}")
        } else {
            stem.chars().take(28).collect()
        };
        let color = self.channels.len() % 8;
        let idx = self.channels.len();
        let mut ch = Channel::new(id, Generator::Kick);
        ch.name = name;
        ch.color = color;
        ch.sample = Some(sample);
        ch.mixer_track = if self.mixer_tracks.len() < MAX_MIXER_TRACKS {
            let trk_id = self.alloc_id();
            self.mixer_tracks
                .push(MixerTrack::new(trk_id, ch.name.clone(), ch.color));
            trk_id
        } else {
            self.mixer_tracks[0].id
        };
        self.channels.push(ch);
        Some(idx)
    }

    pub fn add_plugin_channel(&mut self, spec: PluginSpec) -> Option<usize> {
        if self.channels.len() >= MAX_CHANNELS || spec.validate().is_err() {
            return None;
        }
        let id = self.alloc_id();
        let idx = self.channels.len();
        let mut ch = Channel::new(id, Generator::Plugin);
        ch.name = spec.name.chars().take(28).collect();
        ch.plugin = Some(spec);
        ch.mixer_track = if self.mixer_tracks.len() < MAX_MIXER_TRACKS {
            let trk_id = self.alloc_id();
            self.mixer_tracks
                .push(MixerTrack::new(trk_id, ch.name.clone(), ch.color));
            trk_id
        } else {
            self.mixer_tracks[0].id
        };
        self.channels.push(ch);
        Some(idx)
    }

    pub fn auto_slice_channel(&mut self, channel_idx: usize) -> usize {
        let Some(ch) = self.channels.get_mut(channel_idx) else {
            return 0;
        };
        let Some(sample) = &ch.sample else {
            return 0;
        };
        let slices =
            slicer::detect_transients(sample, ch.slicer.sensitivity, ch.slicer.min_slice_ms);
        let count = slices.len();
        ch.slicer.slices = slices;
        ch.slicer.enabled = count > 0;
        count
    }

    pub fn add_slice_marker(&mut self, channel_idx: usize, frame: usize) -> Option<usize> {
        let ch = self.channels.get_mut(channel_idx)?;
        let sample = ch.sample.as_ref()?;
        if ch.slicer.slices.len() >= slicer::MAX_SLICES {
            return None;
        }
        let clamped = frame.clamp(sample.start, sample.end.saturating_sub(1));
        if ch.slicer.slices.iter().any(|s| s.start == clamped) {
            return None;
        }
        ch.slicer.slices.push(SliceMarker::new(clamped));
        ch.slicer.slices.sort_by_key(|s| s.start);
        ch.slicer.enabled = true;
        ch.slicer.slices.iter().position(|s| s.start == clamped)
    }

    pub fn move_slice_marker(&mut self, channel_idx: usize, slice_idx: usize, frame: usize) {
        let Some(ch) = self.channels.get_mut(channel_idx) else {
            return;
        };
        let Some(sample) = &ch.sample else {
            return;
        };
        if slice_idx >= ch.slicer.slices.len() {
            return;
        }
        let min_f = if slice_idx == 0 {
            sample.start
        } else {
            ch.slicer.slices[slice_idx - 1].start.saturating_add(1)
        };
        let max_f = if slice_idx + 1 < ch.slicer.slices.len() {
            ch.slicer.slices[slice_idx + 1].start.saturating_sub(1)
        } else {
            sample.end.saturating_sub(1)
        };
        if min_f > max_f {
            return;
        }
        let next = frame.clamp(min_f, max_f);
        ch.slicer.slices[slice_idx].start = next;
        if let Some(end) = ch.slicer.slices[slice_idx].end
            && end <= next
        {
            ch.slicer.slices[slice_idx].end = None;
        }
    }

    pub fn delete_slice_marker(&mut self, channel_idx: usize, slice_idx: usize) {
        let Some(ch) = self.channels.get_mut(channel_idx) else {
            return;
        };
        if slice_idx < ch.slicer.slices.len() {
            ch.slicer.slices.remove(slice_idx);
        }
    }

    pub fn snap_slices_zero_crossing(&mut self, channel_idx: usize) {
        let Some(ch) = self.channels.get_mut(channel_idx) else {
            return;
        };
        let Some(sample) = &ch.sample else {
            return;
        };
        let win = (sample.rate as usize / 200).max(64);
        let mut prev: Option<usize> = None;
        for s in &mut ch.slicer.slices {
            let mut snapped = slicer::snap_to_zero_crossing(sample, s.start, win);
            if let Some(p) = prev
                && snapped <= p
            {
                snapped = (p + 1).min(sample.end.saturating_sub(1));
            }
            if snapped < sample.end {
                s.start = snapped;
                if let Some(end) = s.end
                    && end <= snapped
                {
                    s.end = None;
                }
                prev = Some(snapped);
            }
        }
    }

    /// Map detected slices sequentially onto pattern notes fitted across `fit_bars`.
    pub fn dump_slicer_to_pattern(
        &mut self,
        channel_idx: usize,
        pattern_idx: usize,
        fit_bars: usize,
    ) -> usize {
        let Some(ch) = self.channels.get(channel_idx) else {
            return 0;
        };
        let Some(sample) = &ch.sample else {
            return 0;
        };
        let ch_id = ch.id;
        let root = ch.slicer.root_note;
        let slices = ch.slicer.slices.clone();
        let region_len = sample.end.saturating_sub(sample.start).max(1);
        let sample_start = sample.start;
        let slicer_cfg = ch.slicer.clone();
        let sample_clone = sample.clone();
        if slices.is_empty() || pattern_idx >= self.patterns.len() {
            return 0;
        }
        let target_bars = fit_bars.clamp(1, MAX_PATTERN_BARS);
        let pat = &mut self.patterns[pattern_idx];
        pat.bars = pat.bars.max(target_bars);
        let total_ticks = (target_bars * TICKS_PER_BAR) as u32;
        let notes = pat.notes_mut(ch_id);
        notes.clear();
        let mut placed = 0usize;
        for (i, _slice) in slices.iter().enumerate() {
            let pitch = root.saturating_add(i as u8);
            if pitch > MAX_PITCH {
                break;
            }
            let Some((s_start, s_end)) = slicer_cfg.slice_bounds(&sample_clone, i) else {
                continue;
            };
            let rel_start = ((s_start.saturating_sub(sample_start)) as f64 / region_len as f64)
                * f64::from(total_ticks);
            let rel_end = ((s_end.saturating_sub(sample_start)) as f64 / region_len as f64)
                * f64::from(total_ticks);
            let tick = (rel_start.round() as u32).min(total_ticks.saturating_sub(1));
            let next_tick = if i + 1 < slices.len() {
                (rel_end.round() as u32).clamp(tick.saturating_add(1), total_ticks)
            } else {
                total_ticks
            };
            let length = next_tick.saturating_sub(tick).max(1);
            notes.push(Note {
                tick,
                pitch,
                length,
                velocity: 100,
                pan: 0,
                slide: false,
            });
            placed += 1;
        }
        if let Some(ch_mut) = self.channels.get_mut(channel_idx) {
            ch_mut.slicer.enabled = true;
            ch_mut.slicer.fit_bars = target_bars as u8;
        }
        placed
    }

    pub fn clone_channel(&mut self, index: usize) -> Option<usize> {
        if index >= self.channels.len() || self.channels.len() >= MAX_CHANNELS {
            return None;
        }
        let src_id = self.channels[index].id;
        let src_track = self.channels[index].mixer_track;
        let id = self.alloc_id();
        let mut copy = self.channels[index].clone();
        copy.id = id;
        copy.name = format!("{} copy", copy.name).chars().take(128).collect();
        copy.mixer_track = if self.mixer_tracks.len() < MAX_MIXER_TRACKS {
            let trk_id = self.alloc_id();
            let mut trk = self
                .mixer_tracks
                .iter()
                .find(|t| t.id == src_track)
                .cloned()
                .unwrap_or_else(|| MixerTrack::new(trk_id, copy.name.clone(), copy.color));
            trk.id = trk_id;
            trk.name = copy.name.clone();
            trk.sends.clear();
            self.mixer_tracks.push(trk);
            trk_id
        } else {
            src_track
        };
        let dest = index + 1;
        self.channels.insert(dest, copy);
        for pat in &mut self.patterns {
            if let Some(notes) = pat.tracks.get(&src_id).cloned() {
                pat.tracks.insert(id, notes);
            }
        }
        Some(dest)
    }

    pub fn remove_channel(&mut self, index: usize) -> bool {
        if self.channels.len() <= 1 || index >= self.channels.len() {
            return false;
        }
        let id = self.channels.remove(index).id;
        for pat in &mut self.patterns {
            pat.tracks.remove(&id);
        }
        self.auto_clips.retain(|c| !c.target.uses_channel(id));
        self.midi_mappings.retain(|m| !m.target.uses_channel(id));
        true
    }

    pub fn move_channel(&mut self, from: usize, to: usize) {
        if from < self.channels.len() && to < self.channels.len() && from != to {
            let ch = self.channels.remove(from);
            self.channels.insert(to, ch);
        }
    }

    pub fn add_pattern(&mut self, bars: usize) -> Option<usize> {
        if self.patterns.len() >= MAX_PATTERNS {
            return None;
        }
        let id = self.alloc_id();
        let idx = self.patterns.len();
        let name = format!("Pattern {}", idx + 1);
        self.patterns.push(Pattern::new(id, name, idx % 8, bars));
        Some(idx)
    }

    pub fn clone_pattern(&mut self, index: usize) -> Option<usize> {
        if index >= self.patterns.len() || self.patterns.len() >= MAX_PATTERNS {
            return None;
        }
        let id = self.alloc_id();
        let mut copy = self.patterns[index].clone();
        copy.id = id;
        copy.name = format!("{} copy", copy.name).chars().take(128).collect();
        copy.color = (copy.color + 1) % 8;
        let dest = index + 1;
        self.patterns.insert(dest, copy);
        Some(dest)
    }

    pub fn remove_pattern(&mut self, index: usize) -> bool {
        if self.patterns.len() <= 1 || index >= self.patterns.len() {
            return false;
        }
        let pat_id = self.patterns.remove(index).id;
        self.clips.retain(|c| c.pattern_id != pat_id);
        true
    }

    pub fn make_clip_unique(&mut self, clip_id: u32) -> Option<usize> {
        let clip_idx = self.clips.iter().position(|c| c.id == clip_id)?;
        let pat_id = self.clips[clip_idx].pattern_id;
        let pat_idx = self.pattern_index(pat_id)?;
        let new_idx = self.clone_pattern(pat_idx)?;
        let new_pat_id = self.patterns[new_idx].id;
        self.clips[clip_idx].pattern_id = new_pat_id;
        Some(new_idx)
    }

    pub fn split_pattern_by_channel(&mut self, pattern_idx: usize) -> Vec<usize> {
        let Some(src) = self.patterns.get(pattern_idx).cloned() else {
            return Vec::new();
        };
        let active: Vec<(u32, String, usize, Vec<Note>)> = self
            .channels
            .iter()
            .filter_map(|ch| {
                let notes = src.tracks.get(&ch.id)?;
                (!notes.is_empty()).then(|| (ch.id, ch.name.clone(), ch.color, notes.clone()))
            })
            .collect();
        if active.len() <= 1 {
            return Vec::new();
        }
        let mut created = Vec::new();
        for (ch_id, ch_name, color, notes) in active {
            if self.patterns.len() >= MAX_PATTERNS {
                break;
            }
            let id = self.alloc_id();
            let name: String = format!("{} - {ch_name}", src.name)
                .chars()
                .take(128)
                .collect();
            let mut pat = Pattern::new(id, name, color, src.bars);
            pat.tracks.insert(ch_id, notes);
            created.push(self.patterns.len());
            self.patterns.push(pat);
        }
        created
    }

    pub fn resize_pattern_bars(&mut self, pattern_idx: usize, bars: usize) {
        let Some(pat) = self.patterns.get_mut(pattern_idx) else {
            return;
        };
        let bars = bars.clamp(1, MAX_PATTERN_BARS);
        pat.bars = bars;
        let max_steps = pat.steps();
        let max_ticks = pat.ticks() as u32;
        for notes in pat.tracks.values_mut() {
            notes.retain(|n| n.tick < max_ticks);
            for n in notes.iter_mut() {
                let room = max_ticks - n.tick;
                n.length = n.length.min(room).max(1);
            }
        }
        pat.prune_empty();
        let pat_id = pat.id;
        for clip in &mut self.clips {
            if clip.pattern_id == pat_id && clip.offset_steps >= max_steps {
                clip.offset_steps %= max_steps;
            }
        }
    }

    pub fn add_playlist_track(&mut self) -> Option<usize> {
        if self.playlist_tracks.len() >= MAX_PLAYLIST_TRACKS {
            return None;
        }
        let idx = self.playlist_tracks.len();
        self.playlist_tracks.push(PlaylistTrack {
            name: format!("Track {}", idx + 1),
            mute: false,
        });
        Some(idx)
    }

    pub fn remove_playlist_track(&mut self, track: usize) -> bool {
        if self.playlist_tracks.len() <= 1 || track >= self.playlist_tracks.len() {
            return false;
        }
        self.playlist_tracks.remove(track);
        self.clips.retain(|c| c.track != track);
        for clip in &mut self.clips {
            if clip.track > track {
                clip.track -= 1;
            }
        }
        self.auto_clips.retain(|c| c.track != track);
        for auto in &mut self.auto_clips {
            if auto.track > track {
                auto.track -= 1;
            }
        }
        self.audio_clips.retain(|c| c.track != track);
        for ac in &mut self.audio_clips {
            if ac.track > track {
                ac.track -= 1;
            }
        }
        self.audio_assets
            .retain(|a| self.audio_clips.iter().any(|c| c.asset_id == a.id));
        true
    }

    pub fn song_loop_bars(&self) -> (usize, usize) {
        if let Some((start, end)) = self.loop_range
            && start < end
            && end <= self.bars
        {
            (start, end - start)
        } else {
            (0, self.bars)
        }
    }

    pub fn clamp_loop_range(&mut self) {
        self.loop_range = self.loop_range.and_then(|(start, end)| {
            let end = end.min(self.bars);
            (start < end).then_some((start, end))
        });
    }

    pub fn set_loop_range(&mut self, range: Option<(usize, usize)>) {
        self.loop_range = range;
        self.clamp_loop_range();
    }

    pub fn resize_clip_right(&mut self, clip_id: u32, new_end_step: usize) {
        let Some(clip) = self.clips.iter_mut().find(|c| c.id == clip_id) else {
            return;
        };
        let max_end = MAX_SONG_BARS * STEPS;
        let min_end = clip.start_step.saturating_add(1).min(max_end);
        let end = new_end_step.clamp(min_end, max_end);
        clip.length_steps = end - clip.start_step;
        self.bars = self.bars.max(end.div_ceil(STEPS).min(MAX_SONG_BARS));
    }

    pub fn trim_clip_left_from(
        &mut self,
        clip_id: u32,
        orig_start: usize,
        orig_end: usize,
        orig_offset: usize,
        new_start_step: usize,
    ) {
        let Some(clip_idx) = self.clips.iter().position(|c| c.id == clip_id) else {
            return;
        };
        let pat_id = self.clips[clip_idx].pattern_id;
        let Some(pat_steps) = self.pattern_by_id(pat_id).map(Pattern::steps) else {
            return;
        };
        let orig_end = orig_end.min(MAX_SONG_BARS * STEPS);
        if orig_end == 0 || pat_steps == 0 {
            return;
        }
        let start = new_start_step.clamp(0, orig_end.saturating_sub(1));
        let delta = start as isize - orig_start as isize;
        let clip = &mut self.clips[clip_idx];
        clip.start_step = start;
        clip.length_steps = orig_end - start;
        clip.offset_steps = (orig_offset as isize + delta).rem_euclid(pat_steps as isize) as usize;
    }

    pub fn split_clip_by_channel(&mut self, clip_id: u32) -> Vec<usize> {
        let Some(clip_idx) = self.clips.iter().position(|c| c.id == clip_id) else {
            return Vec::new();
        };
        let orig = self.clips[clip_idx].clone();
        let Some(pat_idx) = self.pattern_index(orig.pattern_id) else {
            return Vec::new();
        };
        let created = self.split_pattern_by_channel(pat_idx);
        if created.is_empty() {
            return Vec::new();
        }
        let target_tracks = (orig.track + created.len()).min(MAX_PLAYLIST_TRACKS);
        while self.playlist_tracks.len() < target_tracks {
            if self.add_playlist_track().is_none() {
                break;
            }
        }
        let first_pat_id = self.patterns[created[0]].id;
        let first_pat_steps = self.patterns[created[0]].steps();
        self.clips[clip_idx].pattern_id = first_pat_id;
        self.clips[clip_idx].offset_steps = orig.offset_steps % first_pat_steps;
        for (offset_i, &pat_i) in created.iter().enumerate().skip(1) {
            if self.clips.len() >= MAX_CLIPS {
                break;
            }
            let pat_id = self.patterns[pat_i].id;
            let pat_steps = self.patterns[pat_i].steps();
            let id = self.alloc_id();
            self.clips.push(Clip {
                id,
                pattern_id: pat_id,
                track: (orig.track + offset_i).min(self.playlist_tracks.len() - 1),
                start_step: orig.start_step,
                length_steps: orig.length_steps,
                offset_steps: orig.offset_steps % pat_steps,
                muted: orig.muted,
            });
        }
        created
    }

    pub fn toggle_note(
        &mut self,
        pattern_idx: usize,
        channel_id: u32,
        tick: u32,
        pitch: u8,
        length: u32,
        velocity: u8,
    ) {
        self.toggle_note_with(
            pattern_idx,
            channel_id,
            tick,
            pitch,
            length,
            velocity,
            0,
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn toggle_note_with(
        &mut self,
        pattern_idx: usize,
        channel_id: u32,
        tick: u32,
        pitch: u8,
        length: u32,
        velocity: u8,
        pan: i8,
        slide: bool,
    ) {
        let Some(pat) = self.patterns.get_mut(pattern_idx) else {
            return;
        };
        let max_ticks = pat.ticks() as u32;
        if tick >= max_ticks || pitch > MAX_PITCH {
            return;
        }
        let notes = pat.notes_mut(channel_id);
        if let Some(i) = notes
            .iter()
            .position(|n| n.slide == slide && n.covers(tick, pitch))
        {
            notes.remove(i);
            pat.prune_empty();
            return;
        }
        let next = notes
            .iter()
            .filter(|n| n.slide == slide && n.pitch == pitch && n.tick > tick)
            .map(|n| n.tick)
            .min()
            .unwrap_or(max_ticks);
        let len = length.max(1).min(next - tick);
        notes.push(Note {
            tick,
            pitch,
            length: len,
            velocity: velocity.clamp(1, 100),
            pan: pan.clamp(-100, 100),
            slide,
        });
    }

    pub fn place_note(
        &mut self,
        pattern_idx: usize,
        channel_id: u32,
        note: Note,
    ) -> Option<NoteKey> {
        let pat = self.patterns.get_mut(pattern_idx)?;
        let max_ticks = pat.ticks() as u32;
        if note.tick >= max_ticks || note.pitch > MAX_PITCH {
            return None;
        }
        let existing = pat.notes(channel_id).to_vec();
        let next = existing
            .iter()
            .filter(|n| n.slide == note.slide && n.pitch == note.pitch && n.tick > note.tick)
            .map(|n| n.tick)
            .min()
            .unwrap_or(max_ticks);
        let placed = Note {
            tick: note.tick,
            pitch: note.pitch,
            length: note
                .length
                .max(1)
                .min(next.saturating_sub(note.tick))
                .max(1),
            velocity: note.velocity.clamp(1, 100),
            pan: note.pan.clamp(-100, 100),
            slide: note.slide,
        };
        let key = placed.key();
        let merged = resolve_channel_overlaps(existing, vec![placed], max_ticks);
        pat.tracks.insert(channel_id, merged);
        Some(key)
    }

    pub fn delete_notes(&mut self, pattern_idx: usize, channel_id: u32, keys: &[NoteKey]) {
        let Some(pat) = self.patterns.get_mut(pattern_idx) else {
            return;
        };
        if keys.is_empty() {
            return;
        }
        let remove: HashSet<NoteKey> = keys.iter().copied().collect();
        if let Some(notes) = pat.tracks.get_mut(&channel_id) {
            notes.retain(|n| !remove.contains(&n.key()));
        }
        pat.prune_empty();
    }

    pub fn resize_note_right(
        &mut self,
        pattern_idx: usize,
        channel_id: u32,
        key: NoteKey,
        new_end_tick: u32,
    ) -> Option<u32> {
        let pat = self.patterns.get_mut(pattern_idx)?;
        let max_ticks = pat.ticks() as u32;
        let notes = pat.tracks.get_mut(&channel_id)?;
        let idx = notes.iter().position(|n| n.key() == key)?;
        let target = notes[idx];
        let next = notes
            .iter()
            .enumerate()
            .filter(|&(i, n)| {
                i != idx
                    && n.slide == target.slide
                    && n.pitch == target.pitch
                    && n.tick > target.tick
            })
            .map(|(_, n)| n.tick)
            .min()
            .unwrap_or(max_ticks);
        let new_end = new_end_tick.clamp(target.tick.saturating_add(1), next.max(target.tick + 1));
        let new_len = new_end - target.tick;
        notes[idx].length = new_len;
        Some(new_len)
    }

    pub fn resize_note_left_from(
        &mut self,
        pattern_idx: usize,
        channel_id: u32,
        base_notes: &[Note],
        orig_key: NoteKey,
        new_start_tick: u32,
    ) -> Option<NoteKey> {
        let pat = self.patterns.get_mut(pattern_idx)?;
        let max_ticks = pat.ticks() as u32;
        let orig = *base_notes.iter().find(|n| n.key() == orig_key)?;
        let orig_end = orig.tick.saturating_add(orig.length).min(max_ticks);
        let prev_end = base_notes
            .iter()
            .filter(|n| {
                n.key() != orig_key
                    && n.slide == orig.slide
                    && n.pitch == orig.pitch
                    && n.tick < orig.tick
            })
            .map(|n| n.tick.saturating_add(n.length))
            .max()
            .unwrap_or(0);
        let min_start = prev_end.min(orig_end.saturating_sub(1));
        let new_start = new_start_tick.clamp(min_start, orig_end.saturating_sub(1));
        let updated = Note {
            tick: new_start,
            length: orig_end - new_start,
            ..orig
        };
        let key = updated.key();
        let unselected: Vec<Note> = base_notes
            .iter()
            .copied()
            .filter(|n| n.key() != orig_key)
            .collect();
        let merged = resolve_channel_overlaps(unselected, vec![updated], max_ticks);
        pat.tracks.insert(channel_id, merged);
        Some(key)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn move_notes_from(
        &mut self,
        pattern_idx: usize,
        channel_id: u32,
        base_notes: &[Note],
        selected_keys: &[NoteKey],
        dtick: i64,
        dpitch: i32,
        duplicate: bool,
    ) -> Vec<NoteKey> {
        let Some(pat) = self.patterns.get_mut(pattern_idx) else {
            return Vec::new();
        };
        let max_ticks = pat.ticks() as u32;
        let sel_set: HashSet<NoteKey> = selected_keys.iter().copied().collect();
        let mut unselected = Vec::new();
        let mut selected = Vec::new();
        for &n in base_notes {
            if sel_set.contains(&n.key()) {
                selected.push(n);
                if duplicate {
                    unselected.push(n);
                }
            } else {
                unselected.push(n);
            }
        }
        if selected.is_empty() {
            return Vec::new();
        }
        if duplicate && dtick == 0 && dpitch == 0 {
            return selected.iter().map(|n| n.key()).collect();
        }
        let min_dt = selected
            .iter()
            .map(|n| -(i64::from(n.tick)))
            .max()
            .unwrap_or(0);
        let max_dt = selected
            .iter()
            .map(|n| i64::from(max_ticks) - i64::from(n.tick.saturating_add(n.length)))
            .min()
            .unwrap_or(0);
        let dt = dtick.clamp(min_dt.min(max_dt), max_dt.max(min_dt));
        let min_dp = selected
            .iter()
            .map(|n| -i32::from(n.pitch))
            .max()
            .unwrap_or(0);
        let max_dp = selected
            .iter()
            .map(|n| i32::from(MAX_PITCH) - i32::from(n.pitch))
            .min()
            .unwrap_or(0);
        let dp = dpitch.clamp(min_dp.min(max_dp), max_dp.max(min_dp));

        let moved: Vec<Note> = selected
            .into_iter()
            .map(|n| Note {
                tick: (i64::from(n.tick) + dt).clamp(0, i64::from(max_ticks - 1)) as u32,
                pitch: (i32::from(n.pitch) + dp).clamp(0, i32::from(MAX_PITCH)) as u8,
                ..n
            })
            .collect();
        let candidate_keys: HashSet<NoteKey> = moved.iter().map(|n| n.key()).collect();
        let merged = resolve_channel_overlaps(unselected, moved, max_ticks);
        let result_keys: Vec<NoteKey> = merged
            .iter()
            .map(|n| n.key())
            .filter(|k| candidate_keys.contains(k))
            .collect();
        if merged.is_empty() {
            pat.tracks.remove(&channel_id);
        } else {
            pat.tracks.insert(channel_id, merged);
        }
        result_keys
    }

    pub fn toggle_notes_slide(
        &mut self,
        pattern_idx: usize,
        channel_id: u32,
        keys: &[NoteKey],
    ) -> Vec<NoteKey> {
        let Some(pat) = self.patterns.get_mut(pattern_idx) else {
            return Vec::new();
        };
        let max_ticks = pat.ticks() as u32;
        let sel_set: HashSet<NoteKey> = keys.iter().copied().collect();
        let mut unselected = Vec::new();
        let mut selected = Vec::new();
        for &n in pat.notes(channel_id) {
            if sel_set.contains(&n.key()) {
                selected.push(n);
            } else {
                unselected.push(n);
            }
        }
        if selected.is_empty() {
            return Vec::new();
        }
        let target_slide = !selected.iter().all(|n| n.slide);
        for n in &mut selected {
            n.slide = target_slide;
        }
        let candidate_keys: HashSet<NoteKey> = selected.iter().map(|n| n.key()).collect();
        let merged = resolve_channel_overlaps(unselected, selected, max_ticks);
        let result_keys: Vec<NoteKey> = merged
            .iter()
            .map(|n| n.key())
            .filter(|k| candidate_keys.contains(k))
            .collect();
        pat.tracks.insert(channel_id, merged);
        result_keys
    }

    pub fn duplicate_notes(
        &mut self,
        pattern_idx: usize,
        channel_id: u32,
        keys: &[NoteKey],
        shift_ticks: u32,
    ) -> Vec<NoteKey> {
        let Some(base) = self
            .patterns
            .get(pattern_idx)
            .map(|p| p.notes(channel_id).to_vec())
        else {
            return Vec::new();
        };
        self.move_notes_from(
            pattern_idx,
            channel_id,
            &base,
            keys,
            i64::from(shift_ticks),
            0,
            true,
        )
    }

    pub fn audible(&self, index: usize) -> bool {
        let Some(ch) = self.channels.get(index) else {
            return false;
        };
        let ch_on = !ch.mute && ch.level > 0 && (ch.solo || !self.channels.iter().any(|c| c.solo));
        if !ch_on {
            return false;
        }
        self.mixer_track_index(ch.mixer_track)
            .is_some_and(|ti| self.track_audible(ti) && self.mixer_tracks[ti].level > 0)
    }

    /// Stopped audition bypasses channel and mixer settings.
    pub fn preview(&self, index: usize, pitch: u8) -> Vec<[f32; 2]> {
        let ch = &self.channels[index];
        if let Some(source) = &ch.sample {
            if ch.slicer.enabled && !ch.slicer.slices.is_empty() {
                let idx = (i32::from(pitch) - i32::from(ch.slicer.root_note))
                    .clamp(0, ch.slicer.slices.len() as i32 - 1) as usize;
                let Some((s_start, s_end)) = ch.slicer.slice_bounds(source, idx) else {
                    return Vec::new();
                };
                let slice = &ch.slicer.slices[idx];
                let width = s_end - s_start;
                let speed = source.speed_for(f32::from(ch.tune) + f32::from(slice.pitch));
                let total = ((width as f64 / speed).ceil() as usize).max(1);
                let gain = fader_to_gain(slice.gain);
                let declick = (f32::from(ch.slicer.declick_ms) * 48.).max(0.);
                return (0..total)
                    .map(|f| {
                        let pos = f as f64 * speed;
                        let abs_pos = if slice.reverse {
                            (s_end as f64 - 1. - pos).max(s_start as f64)
                        } else {
                            (s_start as f64 + pos).min(s_end as f64 - 1.)
                        };
                        let raw = source.sample_at_abs_pos(abs_pos);
                        let env = if declick <= 0. {
                            1.
                        } else {
                            (f as f32 / declick)
                                .min(total.saturating_sub(f + 1) as f32 / declick)
                                .min(1.)
                        };
                        [raw[0] * gain * env, raw[1] * gain * env]
                    })
                    .collect();
            }
            let semis = i32::from(ch.tune) + i32::from(pitch) - i32::from(ROOT_PITCH);
            return source.play(semis, usize::MAX);
        }
        if ch.generator == Generator::Plugin {
            return Vec::new();
        }
        if ch.generator == Generator::Synth {
            let mut voice = SynthVoice::new(ch.synth, &ch.envelope, pitch, ch.tune, RATE / 3);
            let mut out = Vec::with_capacity(RATE / 2);
            while let Some(frame) = voice.next_frame() {
                out.push(frame);
            }
            return out;
        }
        let mono = if let Some(voice) = ch.generator.drum_voice() {
            let off = i32::from(pitch) - i32::from(ROOT_PITCH);
            let eff_tune = (i32::from(ch.tune) + off).clamp(-12, 12) as i8;
            hit(voice, eff_tune, ch.decay)
        } else {
            tone(ch.generator, pitch, ch, RATE / 3)
        };
        mono.into_iter().map(|s| [s, s]).collect()
    }

    fn note_sound(&self, ch: &Channel, note: Note, dur_frames: usize) -> Vec<[f32; 2]> {
        let is_drum = ch.generator.drum_voice().is_some();
        if let Some(source) = &ch.sample {
            let limit = if is_drum
                && usize::from(note.length as u16) <= TICKS_PER_STEP
                && !ch.envelope.enabled
            {
                usize::MAX
            } else {
                dur_frames.max(1)
            };
            let semis = i32::from(ch.tune) + i32::from(note.pitch) - i32::from(ROOT_PITCH);
            source.play(semis, limit)
        } else if ch.generator == Generator::Plugin {
            Vec::new()
        } else if ch.generator == Generator::Synth {
            let mut voice = SynthVoice::new(
                ch.synth,
                &ch.envelope,
                note.pitch,
                ch.tune,
                dur_frames.max(1),
            );
            let mut out = Vec::with_capacity(dur_frames.max(1));
            while let Some(frame) = voice.next_frame() {
                out.push(frame);
            }
            out
        } else if let Some(voice) = ch.generator.drum_voice() {
            let off = i32::from(note.pitch) - i32::from(ROOT_PITCH);
            let eff_tune = (i32::from(ch.tune) + off).clamp(-12, 12) as i8;
            hit(voice, eff_tune, ch.decay)
                .into_iter()
                .map(|s| [s, s])
                .collect()
        } else {
            tone(ch.generator, note.pitch, ch, dur_frames.max(1))
                .into_iter()
                .map(|s| [s, s])
                .collect()
        }
    }

    fn pattern_phrase(
        &self,
        ch: &Channel,
        notes: &[Note],
        bar_frames: usize,
        drum_zero: &mut Option<Vec<[f32; 2]>>,
    ) -> Vec<[f32; 2]> {
        let mut samples = Vec::new();
        let is_drum_synth = ch.sample.is_none() && ch.generator.drum_voice().is_some();
        let is_drum_sample = ch.sample.is_some() && ch.generator.drum_voice().is_some();
        for &note in notes {
            let start = tick_frame(bar_frames, self.swing, note.tick as usize);
            let end = tick_frame(bar_frames, self.swing, (note.tick + note.length) as usize);
            let owned;
            let sound = if (is_drum_synth && note.pitch == ROOT_PITCH)
                || (is_drum_sample
                    && note.pitch == ROOT_PITCH
                    && note.length as usize <= TICKS_PER_STEP)
            {
                drum_zero
                    .get_or_insert_with(|| self.note_sound(ch, note, end.saturating_sub(start)))
                    .as_slice()
            } else {
                owned = self.note_sound(ch, note, end.saturating_sub(start));
                &owned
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

    pub fn has_active_plugins(&self) -> bool {
        self.channels
            .iter()
            .any(|c| c.generator == Generator::Plugin && c.sample.is_none() && c.plugin.is_some())
            || self.mixer_tracks.iter().any(|t| {
                !t.inserts.bypass
                    && t.inserts
                        .slots
                        .iter()
                        .any(|s| !s.bypass && matches!(s.effect, effects::Effect::Plugin(_)))
            })
            || (!self.master_inserts.bypass
                && self
                    .master_inserts
                    .slots
                    .iter()
                    .any(|s| !s.bypass && matches!(s.effect, effects::Effect::Plugin(_))))
    }

    pub fn render(&self, pattern_idx: Option<usize>) -> Vec<f32> {
        self.mix(pattern_idx).samples
    }

    pub fn render_stereo_with_plugins(
        &self,
        pattern_idx: Option<usize>,
        plugins: Option<&mut dyn plugin::PluginProcessor>,
    ) -> Vec<f32> {
        self.mix_inner(pattern_idx, false, plugins).0.samples
    }

    /// Meter windows use the same sample positions as the rendered transport.
    pub fn mix(&self, pattern_idx: Option<usize>) -> Mix {
        self.mix_inner(pattern_idx, false, None).0
    }

    /// Render post-insert, post-fader mixer track stems (and optionally the soft-limited master).
    pub fn render_stems(&self, include_master: bool) -> Vec<StemRender> {
        self.render_stems_with_plugins(include_master, None)
    }

    pub fn render_stems_with_plugins(
        &self,
        include_master: bool,
        plugins: Option<&mut dyn plugin::PluginProcessor>,
    ) -> Vec<StemRender> {
        let (mix, mut stems) = self.mix_inner(None, true, plugins);
        if include_master {
            stems.insert(
                0,
                StemRender {
                    filename: "00-master.wav".into(),
                    label: "Master".into(),
                    audio: mix.samples,
                },
            );
        }
        stems
    }

    #[allow(clippy::too_many_arguments)]
    fn render_plugin_channel_offline(
        &self,
        ch_idx: usize,
        active_clips: &[Clip],
        song_ticks: usize,
        bar: usize,
        len: usize,
        use_auto: bool,
        plugins: &mut dyn plugin::PluginProcessor,
    ) -> Option<Vec<[f32; 2]>> {
        let ch = &self.channels[ch_idx];
        let base_spec = ch.plugin.as_ref()?;
        let mut events: Vec<(usize, plugin::PluginNoteEvent)> = Vec::new();
        for clip in active_clips {
            let Some(pat) = self.pattern_by_id(clip.pattern_id) else {
                continue;
            };
            let notes = pat.notes(ch.id);
            if notes.is_empty() {
                continue;
            }
            let pat_ticks = pat.ticks();
            let clip_start_tick = clip.start_step * TICKS_PER_STEP;
            let clip_end_tick = (clip.start_step + clip.length_steps)
                .min(song_ticks / TICKS_PER_STEP)
                * TICKS_PER_STEP;
            let clip_offset_tick = clip.offset_steps * TICKS_PER_STEP;
            let clip_len_ticks = clip_end_tick.saturating_sub(clip_start_tick);
            let mut base = 0usize;
            while base < clip_len_ticks + clip_offset_tick {
                for &n in notes {
                    let rel = base as isize + n.tick as isize - clip_offset_tick as isize;
                    if rel >= 0 && (rel as usize) < clip_len_ticks {
                        let start_tick = (clip_start_tick + rel as usize).min(song_ticks);
                        let end_tick = (start_tick + n.length as usize)
                            .min(clip_end_tick)
                            .min(song_ticks);
                        let sf = tick_frame(bar, self.swing, start_tick).min(len.saturating_sub(1));
                        let ef = tick_frame(bar, self.swing, end_tick).min(len.saturating_sub(1));
                        events.push((
                            sf,
                            plugin::PluginNoteEvent {
                                frame_offset: 0,
                                pitch: n.pitch,
                                velocity: n.velocity,
                                is_note_on: true,
                            },
                        ));
                        events.push((
                            ef,
                            plugin::PluginNoteEvent {
                                frame_offset: 0,
                                pitch: n.pitch,
                                velocity: 0,
                                is_note_on: false,
                            },
                        ));
                    }
                }
                base += pat_ticks;
            }
        }
        events.sort_by_key(|(f, ev)| (*f, ev.is_note_on));
        let mut out = vec![[0f32; 2]; len];
        let mut cursor = 0usize;
        let mut ev_idx = 0usize;
        let has_plg_auto = use_auto && self.auto_clips.iter().any(|c| {
            !c.muted
                && matches!(
                    c.target,
                    AutomationTarget::ChannelPluginParam { channel_id, .. } if channel_id == ch.id
                )
        });
        let mut blk_notes = Vec::with_capacity(8);
        while cursor < len {
            let end = (cursor + realtime::BLOCK).min(len);
            blk_notes.clear();
            while ev_idx < events.len() && events[ev_idx].0 < end {
                let (f, mut ev) = events[ev_idx];
                ev.frame_offset = f.saturating_sub(cursor) as u32;
                blk_notes.push(ev);
                ev_idx += 1;
            }
            if has_plg_auto {
                let tick = (cursor as f32 / bar as f32) * TICKS_PER_BAR as f32;
                let mut spec = base_spec.clone();
                for clip in &self.auto_clips {
                    if let AutomationTarget::ChannelPluginParam {
                        channel_id,
                        param_id,
                    } = clip.target
                        && channel_id == ch.id
                        && let Some(val) = clip.eval_at_tick(tick)
                    {
                        spec.set_param_normalized(param_id, val);
                    }
                }
                plugins.process_instrument(
                    ch.id,
                    &spec,
                    self.bpm,
                    true,
                    &blk_notes,
                    &mut out[cursor..end],
                );
            } else {
                plugins.process_instrument(
                    ch.id,
                    base_spec,
                    self.bpm,
                    true,
                    &blk_notes,
                    &mut out[cursor..end],
                );
            }
            cursor = end;
        }
        Some(out)
    }

    fn mix_inner(
        &self,
        pattern_idx: Option<usize>,
        capture_stems: bool,
        mut plugins: Option<&mut dyn plugin::PluginProcessor>,
    ) -> (Mix, Vec<StemRender>) {
        let count_bars = if let Some(idx) = pattern_idx {
            self.patterns.get(idx).map_or(1, |p| p.bars)
        } else {
            self.bars
        };
        let song_steps = count_bars * STEPS;
        let song_ticks = count_bars * TICKS_PER_BAR;
        let bar = frames(self.bpm);
        let len = bar * count_bars;
        let mut mix = vec![0f32; len * 2];
        let mut meters = vec![[[0f32; 2]; MAX_MIXER_TRACKS + 1]; len.div_ceil(WINDOW)];
        let mut scratch = vec![[0f32; 2]; bar];

        let virtual_clip;
        let active_clips: Vec<Clip> = if let Some(idx) = pattern_idx {
            if let Some(pat) = self.patterns.get(idx) {
                virtual_clip = vec![Clip {
                    id: 0,
                    pattern_id: pat.id,
                    track: 0,
                    start_step: 0,
                    length_steps: pat.steps(),
                    offset_steps: 0,
                    muted: false,
                }];
                virtual_clip
            } else {
                Vec::new()
            }
        } else {
            self.clips
                .iter()
                .filter(|c| {
                    !c.muted
                        && c.track < self.playlist_tracks.len()
                        && !self.playlist_tracks[c.track].mute
                        && c.start_step < song_steps
                })
                .cloned()
                .collect()
        };

        let use_auto = pattern_idx.is_none() && !self.auto_clips.is_empty();
        let trk_count = self.mixer_tracks.len();
        let topo_order = self
            .mixer_topological_order()
            .unwrap_or_else(|_| (0..trk_count).collect());
        let trk_id_to_idx: BTreeMap<u32, usize> = self
            .mixer_tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id, i))
            .collect();
        let any_ch_solo = self.channels.iter().any(|c| c.solo);
        let trk_audible: Vec<bool> = (0..trk_count).map(|i| self.track_audible(i)).collect();
        let trk_needs_sc: Vec<bool> = self
            .mixer_tracks
            .iter()
            .map(|t| t.inserts.has_sidechain())
            .collect();
        let trk_has_auto_level: Vec<bool> = (0..trk_count)
            .map(|i| {
                let id = self.mixer_tracks[i].id;
                use_auto
                    && self.auto_clips.iter().any(|c| {
                        !c.muted && c.target == AutomationTarget::TrackLevel { track_id: id }
                    })
            })
            .collect();
        let trk_has_auto_pan: Vec<bool> = (0..trk_count)
            .map(|i| {
                let id = self.mixer_tracks[i].id;
                use_auto
                    && self.auto_clips.iter().any(|c| {
                        !c.muted && c.target == AutomationTarget::TrackPan { track_id: id }
                    })
            })
            .collect();
        let trk_has_auto_insert: Vec<bool> = (0..trk_count)
            .map(|i| {
                let id = self.mixer_tracks[i].id;
                use_auto
                    && self.auto_clips.iter().any(|c| {
                        !c.muted
                            && matches!(
                                c.target,
                                AutomationTarget::InsertParam { track_id, .. }
                                | AutomationTarget::InsertPluginParam { track_id, .. }
                                if track_id == id
                            )
                    })
            })
            .collect();
        let trk_has_plugin_insert: Vec<bool> = self
            .mixer_tracks
            .iter()
            .map(|t| {
                !t.inserts.bypass
                    && t.inserts
                        .slots
                        .iter()
                        .any(|s| !s.bypass && matches!(s.effect, effects::Effect::Plugin(_)))
            })
            .collect();

        // Collect audible non-slide choke trigger frames per cut group.
        let mut cut_events: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
        for (index, ch) in self.channels.iter().enumerate() {
            if !self.audible(index) || ch.cut == 0 {
                continue;
            }
            for clip in &active_clips {
                let Some(pat) = self.pattern_by_id(clip.pattern_id) else {
                    continue;
                };
                let notes = pat.notes(ch.id);
                if notes.is_empty() {
                    continue;
                }
                let pat_ticks = pat.ticks();
                let clip_start_tick = clip.start_step * TICKS_PER_STEP;
                let clip_end_tick =
                    (clip.start_step + clip.length_steps).min(song_steps) * TICKS_PER_STEP;
                let clip_offset_tick = clip.offset_steps * TICKS_PER_STEP;
                let clip_len_ticks = clip_end_tick.saturating_sub(clip_start_tick);
                let mut base = 0usize;
                while base < clip_len_ticks + clip_offset_tick {
                    for &note in notes {
                        if note.slide {
                            continue;
                        }
                        let rel = base as isize + note.tick as isize - clip_offset_tick as isize;
                        if rel >= 0 && (rel as usize) < clip_len_ticks {
                            let abs_tick = (clip_start_tick + rel as usize).min(song_ticks);
                            let frame = tick_frame(bar, self.swing, abs_tick);
                            cut_events.entry(ch.cut).or_default().push(frame);
                        }
                    }
                    base += pat_ticks;
                }
            }
        }
        for list in cut_events.values_mut() {
            list.sort_unstable();
            list.dedup();
        }

        // Precompute which tracks have any outgoing sends.
        let mut trk_has_outgoing_send = vec![false; trk_count];
        for (src_idx, trk) in self.mixer_tracks.iter().enumerate() {
            for send in &trk.sends {
                if trk_id_to_idx.contains_key(&send.to_track) {
                    trk_has_outgoing_send[src_idx] = true;
                }
            }
        }

        let mut ch_by_track: Vec<Vec<usize>> = vec![Vec::new(); trk_count];
        for (ch_idx, ch) in self.channels.iter().enumerate() {
            if let Some(&t_idx) = trk_id_to_idx.get(&ch.mixer_track) {
                ch_by_track[t_idx].push(ch_idx);
            }
        }
        let mut ac_by_track: Vec<Vec<usize>> = vec![Vec::new(); trk_count];
        if pattern_idx.is_none() {
            for (ac_idx, ac) in self.audio_clips.iter().enumerate() {
                if !ac.muted
                    && ac.gain > 0
                    && ac.track < self.playlist_tracks.len()
                    && !self.playlist_tracks[ac.track].mute
                    && ac.start_tick < song_ticks
                    && let Some(&t_idx) = trk_id_to_idx.get(&ac.mixer_track)
                {
                    ac_by_track[t_idx].push(ac_idx);
                }
            }
        }
        let mut stems_out: Vec<StemRender> = Vec::new();

        let mut track_bufs: Vec<Option<Vec<[f32; 2]>>> = (0..trk_count).map(|_| None).collect();
        let mut sc_bufs: Vec<Option<Vec<[f32; 2]>>> = (0..trk_count).map(|_| None).collect();

        let render_channel_into = |ch_idx: usize,
                                   dst_buf: &mut Option<Vec<[f32; 2]>>,
                                   scratch: &mut [[f32; 2]]| {
            let ch = &self.channels[ch_idx];
            if ch.generator == Generator::Plugin && ch.sample.is_none() {
                return;
            }
            let ch_has_level_auto = use_auto
                && self.auto_clips.iter().any(|c| {
                    !c.muted && c.target == AutomationTarget::ChannelLevel { channel_id: ch.id }
                });
            let ch_has_pan_auto = use_auto
                && self.auto_clips.iter().any(|c| {
                    !c.muted && c.target == AutomationTarget::ChannelPan { channel_id: ch.id }
                });
            let ch_has_synth_auto = use_auto
                && ch.generator == Generator::Synth
                && self.auto_clips.iter().any(|c| {
                    !c.muted
                        && matches!(
                            c.target,
                            AutomationTarget::SynthCutoff { channel_id }
                            | AutomationTarget::SynthResonance { channel_id }
                            if channel_id == ch.id
                        )
                });
            if ch.mute || (any_ch_solo && !ch.solo) || (ch.level == 0 && !ch_has_level_auto) {
                return;
            }
            let automate_curve = pattern_idx.is_none() && !ch.volume.is_neutral();
            let base_gains = pan_gains(ch.pan).map(|g| g * fader_to_gain(ch.level));

            let has_choke = ch.cut_by != 0 && cut_events.contains_key(&ch.cut_by);
            let mut has_notes = false;
            let mut has_advanced = false;
            for clip in &active_clips {
                let Some(pat) = self.pattern_by_id(clip.pattern_id) else {
                    continue;
                };
                let notes = pat.notes(ch.id);
                if notes.is_empty() {
                    continue;
                }
                has_notes = true;
                if notes.iter().any(|n| {
                    n.slide
                        || n.pan != 0
                        || !(n.tick as usize).is_multiple_of(TICKS_PER_STEP)
                        || !(n.length as usize).is_multiple_of(TICKS_PER_STEP)
                }) {
                    has_advanced = true;
                }
            }
            if !has_notes {
                return;
            }

            let needs_stateful = ch.generator == Generator::Synth
                || ch.envelope.enabled
                || (ch.sample.is_some() && ch.slicer.enabled)
                || has_choke
                || has_advanced
                || ch_has_synth_auto;
            let mut phrase_cache: BTreeMap<u32, Vec<[f32; 2]>> = BTreeMap::new();
            let mut spans: Vec<Vec<(u32, usize)>> = vec![Vec::new(); count_bars];
            let full_track = if needs_stateful {
                let chokes = if ch.cut_by != 0 {
                    cut_events.get(&ch.cut_by).map_or(&[][..], Vec::as_slice)
                } else {
                    &[]
                };
                let Some(track) = realtime::render_channel_offline(
                    self,
                    ch_idx,
                    &active_clips,
                    chokes,
                    song_ticks,
                    bar,
                    len,
                    use_auto,
                ) else {
                    return;
                };
                Some(track)
            } else {
                let mut drum_zero = None;
                let mut extra_notes: Vec<(usize, Note, usize)> = Vec::new();
                let mut has_audio = false;

                for clip in &active_clips {
                    let Some(pat) = self.pattern_by_id(clip.pattern_id) else {
                        continue;
                    };
                    let notes = pat.notes(ch.id);
                    if notes.is_empty() {
                        continue;
                    }
                    let pat_steps = pat.steps();
                    let clip_end = (clip.start_step + clip.length_steps).min(song_steps);
                    let aligned_full = clip.start_step.is_multiple_of(STEPS)
                        && clip.offset_steps == 0
                        && (clip_end - clip.start_step).is_multiple_of(pat_steps);
                    if aligned_full {
                        let phrase = phrase_cache
                            .entry(pat.id)
                            .or_insert_with(|| self.pattern_phrase(ch, notes, bar, &mut drum_zero));
                        let start_bar = clip.start_step / STEPS;
                        let repeats = (clip_end - clip.start_step) / pat_steps;
                        for r in 0..repeats {
                            let base_bar = start_bar + r * pat.bars;
                            for part in 0..phrase.len().div_ceil(bar) {
                                spans[(base_bar + part) % count_bars].push((pat.id, part * bar));
                            }
                        }
                        has_audio = true;
                    } else {
                        for abs_step in clip.start_step..clip_end {
                            let pat_step =
                                (clip.offset_steps + (abs_step - clip.start_step)) % pat_steps;
                            let pat_tick = (pat_step * TICKS_PER_STEP) as u32;
                            for &note in notes {
                                if note.tick == pat_tick {
                                    let eff_steps = (note.length as usize / TICKS_PER_STEP)
                                        .min(clip_end - abs_step);
                                    extra_notes.push((abs_step, note, eff_steps));
                                    has_audio = true;
                                }
                            }
                        }
                    }
                }
                if !has_audio {
                    return;
                }

                (!extra_notes.is_empty()).then(|| {
                    let mut track = vec![[0.; 2]; len];
                    for (dst, parts) in track.chunks_exact_mut(bar).zip(&spans) {
                        if !parts.is_empty() {
                            dst.fill([0.; 2]);
                            for &(pat_id, offset) in parts {
                                let tail = &phrase_cache[&pat_id][offset..];
                                for (frame, s) in dst.iter_mut().zip(tail) {
                                    frame[0] += s[0];
                                    frame[1] += s[1];
                                }
                            }
                        }
                    }
                    for (abs_step, note, eff_steps) in extra_notes {
                        let start = step_frame(bar, self.swing, abs_step);
                        let end = step_frame(bar, self.swing, abs_step + eff_steps);
                        let sound = self.note_sound(ch, note, end.saturating_sub(start));
                        let gain = f32::from(note.velocity) / 100.;
                        for (i, s) in sound.iter().enumerate() {
                            let pos = (start + i) % len;
                            track[pos][0] += gain * s[0];
                            track[pos][1] += gain * s[1];
                        }
                    }
                    track
                })
            };

            let target = dst_buf.get_or_insert_with(|| vec![[0.; 2]; len]);
            let sum_bar = |dst: &mut [[f32; 2]], parts: &[(u32, usize)]| {
                dst.fill([0.; 2]);
                for &(pat_id, offset) in parts {
                    let tail = &phrase_cache[&pat_id][offset..];
                    for (frame, s) in dst.iter_mut().zip(tail) {
                        frame[0] += s[0];
                        frame[1] += s[1];
                    }
                }
            };

            let iter_bars = if full_track.is_some() {
                count_bars
            } else {
                spans.len()
            };
            for b in 0..iter_bars {
                let source = if let Some(track) = &full_track {
                    &track[b * bar..(b + 1) * bar]
                } else {
                    let parts = &spans[b];
                    if parts.is_empty() {
                        continue;
                    }
                    sum_bar(scratch, parts);
                    &scratch[..]
                };
                let start = b * bar;
                let out = &mut target[start..start + bar];
                if !ch_has_level_auto && !ch_has_pan_auto && !automate_curve {
                    for (dst, s) in out.iter_mut().zip(source) {
                        dst[0] += s[0] * base_gains[0];
                        dst[1] += s[1] * base_gains[1];
                    }
                } else {
                    for (j, (dst, s)) in out.iter_mut().zip(source).enumerate() {
                        let pos = start + j;
                        let curve = if automate_curve {
                            ch.volume.gain(pos, bar)
                        } else {
                            1.
                        };
                        let gains = if ch_has_level_auto || ch_has_pan_auto {
                            let blk = (pos / realtime::BLOCK) * realtime::BLOCK;
                            let tick = (blk as f32 / bar as f32) * TICKS_PER_BAR as f32;
                            let lvl = if ch_has_level_auto {
                                self.eval_auto_target(
                                    AutomationTarget::ChannelLevel { channel_id: ch.id },
                                    tick,
                                )
                                .map_or_else(|| fader_to_gain(ch.level), normalized_to_fader_gain)
                            } else {
                                fader_to_gain(ch.level)
                            };
                            let pan = if ch_has_pan_auto {
                                self.eval_auto_target(
                                    AutomationTarget::ChannelPan { channel_id: ch.id },
                                    tick,
                                )
                                .map_or_else(|| f32::from(ch.pan), |n| n * 200. - 100.)
                            } else {
                                f32::from(ch.pan)
                            };
                            pan_gains_f32(pan).map(|g| g * lvl)
                        } else {
                            base_gains
                        };
                        dst[0] += s[0] * curve * gains[0];
                        dst[1] += s[1] * curve * gains[1];
                    }
                }
            }
        };

        for &trk_idx in &topo_order {
            let trk = &self.mixer_tracks[trk_idx];
            let audible = trk_audible[trk_idx];
            let can_sc_send = !trk.mute
                && (trk.level > 0 || trk_has_auto_level[trk_idx])
                && trk.sends.iter().any(|s| {
                    s.sidechain
                        && trk_id_to_idx
                            .get(&s.to_track)
                            .is_some_and(|&d| trk_needs_sc[d])
                });
            let need_output = audible || can_sc_send;
            if !need_output {
                track_bufs[trk_idx] = None;
                sc_bufs[trk_idx] = None;
                continue;
            }

            let mut buf = track_bufs[trk_idx].take();
            for &ch_idx in &ch_by_track[trk_idx] {
                let ch = &self.channels[ch_idx];
                if ch.generator == Generator::Plugin && ch.sample.is_none() {
                    let ch_has_level_auto = use_auto
                        && self.auto_clips.iter().any(|c| {
                            !c.muted
                                && c.target == AutomationTarget::ChannelLevel { channel_id: ch.id }
                        });
                    if ch.mute || (any_ch_solo && !ch.solo) || (ch.level == 0 && !ch_has_level_auto)
                    {
                        continue;
                    }
                    if let Some(ref mut proc_ref) = plugins
                        && let Some(rendered) = self.render_plugin_channel_offline(
                            ch_idx,
                            &active_clips,
                            song_ticks,
                            bar,
                            len,
                            use_auto,
                            *proc_ref,
                        )
                    {
                        let base_gains = pan_gains(ch.pan).map(|g| g * fader_to_gain(ch.level));
                        let target = buf.get_or_insert_with(|| vec![[0.; 2]; len]);
                        for (dst, s) in target.iter_mut().zip(&rendered) {
                            dst[0] += s[0] * base_gains[0];
                            dst[1] += s[1] * base_gains[1];
                        }
                    }
                } else {
                    render_channel_into(ch_idx, &mut buf, &mut scratch);
                }
            }
            for &ac_idx in &ac_by_track[trk_idx] {
                let ac = &self.audio_clips[ac_idx];
                let Some(asset) = self.audio_asset(ac.asset_id) else {
                    continue;
                };
                let clip_start = tick_frame(bar, 0, ac.start_tick);
                let clip_end = tick_frame(bar, 0, ac.start_tick + ac.length_ticks).min(len);
                if clip_end <= clip_start {
                    continue;
                }
                let total_frames = clip_end - clip_start;
                let target = buf.get_or_insert_with(|| vec![[0.; 2]; len]);
                if ac.stretch_mode == StretchMode::Stretch
                    && ((ac.stretch_ratio - 1.0).abs() >= 1e-4 || ac.pitch_semitones != 0)
                {
                    let stretched =
                        stretch::stretch_asset(asset, ac.stretch_ratio, ac.pitch_semitones);
                    for (rel, dst) in target[clip_start..clip_end].iter_mut().enumerate() {
                        let s = stretch::audio_clip_frame_stretched(
                            &stretched,
                            ac,
                            asset.rate,
                            rel,
                            total_frames,
                        );
                        dst[0] += s[0];
                        dst[1] += s[1];
                    }
                } else {
                    for (rel, dst) in target[clip_start..clip_end].iter_mut().enumerate() {
                        let s = audio_clip_frame(asset, ac, rel, total_frames);
                        dst[0] += s[0];
                        dst[1] += s[1];
                    }
                }
            }

            let Some(mut data) = buf else {
                sc_bufs[trk_idx] = None;
                continue;
            };
            let sc_in = sc_bufs[trk_idx].take();

            let use_stateful_chain = (trk_needs_sc[trk_idx] && sc_in.is_some())
                || trk_has_auto_insert[trk_idx]
                || trk_has_plugin_insert[trk_idx];
            if trk.inserts.active() {
                if use_stateful_chain {
                    let mut state = effects::ChainState::from_chain(&trk.inserts);
                    let mut overrides: [(usize, u8, f32); effects::MAX_SLOTS * 2] =
                        [(0, 0, 0.); effects::MAX_SLOTS * 2];
                    let passes = if trk_has_plugin_insert[trk_idx] {
                        1..2
                    } else {
                        0..2
                    };
                    for pass in passes {
                        let mut cursor = 0usize;
                        while cursor < len {
                            let end = (cursor + realtime::BLOCK).min(len);
                            let tick = (cursor as f32 / bar as f32) * TICKS_PER_BAR as f32;
                            let mut ov_len = 0usize;
                            if trk_has_auto_insert[trk_idx] {
                                for clip in &self.auto_clips {
                                    if let AutomationTarget::InsertParam {
                                        track_id,
                                        slot,
                                        param,
                                    } = clip.target
                                        && track_id == trk.id
                                        && let Some(val) = clip.eval_at_tick(tick)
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
                            let sc_slice = sc_in.as_deref().map(|s| &s[cursor..end]);
                            let mut tmp = if pass == 0 {
                                data[cursor..end].to_vec()
                            } else {
                                Vec::new()
                            };
                            let target_slice = if pass == 0 {
                                &mut tmp[..]
                            } else {
                                &mut data[cursor..end]
                            };
                            state.process_block_with_plugins(
                                &trk.inserts,
                                self.bpm,
                                target_slice,
                                sc_slice,
                                &overrides[..ov_len],
                                |slot_idx, base_spec, blk| {
                                    if pass == 0 {
                                        return;
                                    }
                                    let Some(ref mut proc_ref) = plugins else {
                                        return;
                                    };
                                    let binding_id =
                                        plugin::track_insert_binding_id(trk.id, slot_idx);
                                    if trk_has_auto_insert[trk_idx] {
                                        let mut spec = base_spec.clone();
                                        for clip in &self.auto_clips {
                                            if let AutomationTarget::InsertPluginParam {
                                                track_id,
                                                slot,
                                                param_id,
                                            } = clip.target
                                                && track_id == trk.id
                                                && usize::from(slot) == slot_idx
                                                && let Some(val) = clip.eval_at_tick(tick)
                                            {
                                                spec.set_param_normalized(param_id, val);
                                            }
                                        }
                                        proc_ref
                                            .process_effect(binding_id, &spec, self.bpm, true, blk);
                                    } else {
                                        proc_ref.process_effect(
                                            binding_id, base_spec, self.bpm, true, blk,
                                        );
                                    }
                                },
                            );
                            cursor = end;
                        }
                    }
                } else {
                    trk.inserts.process(&mut data, self.bpm);
                }
            }

            // Apply track fader / pan (with block-quantized automation matching LiveEngine).
            let base_gains = pan_gains(trk.pan).map(|g| g * fader_to_gain(trk.level));
            let has_trk_auto = trk_has_auto_level[trk_idx] || trk_has_auto_pan[trk_idx];
            if !has_trk_auto {
                for frame in &mut data {
                    frame[0] *= base_gains[0];
                    frame[1] *= base_gains[1];
                }
            } else {
                let mut cursor = 0usize;
                while cursor < len {
                    let end = (cursor + realtime::BLOCK).min(len);
                    let tick = (cursor as f32 / bar as f32) * TICKS_PER_BAR as f32;
                    let lvl = if trk_has_auto_level[trk_idx] {
                        self.eval_auto_target(
                            AutomationTarget::TrackLevel { track_id: trk.id },
                            tick,
                        )
                        .map_or_else(|| fader_to_gain(trk.level), normalized_to_fader_gain)
                    } else {
                        fader_to_gain(trk.level)
                    };
                    let pan = if trk_has_auto_pan[trk_idx] {
                        self.eval_auto_target(AutomationTarget::TrackPan { track_id: trk.id }, tick)
                            .map_or_else(|| f32::from(trk.pan), |n| n * 200. - 100.)
                    } else {
                        f32::from(trk.pan)
                    };
                    let gains = pan_gains_f32(pan).map(|g| g * lvl);
                    for frame in &mut data[cursor..end] {
                        frame[0] *= gains[0];
                        frame[1] *= gains[1];
                    }
                    cursor = end;
                }
            }

            // Route post-fader signal to sends (sidechain triggers even when another track is soloed).
            if trk_has_outgoing_send[trk_idx] {
                for send in &trk.sends {
                    let Some(&dst_idx) = trk_id_to_idx.get(&send.to_track) else {
                        continue;
                    };
                    if send.sidechain {
                        if trk.mute
                            || (trk.level == 0 && !trk_has_auto_level[trk_idx])
                            || !trk_needs_sc[dst_idx]
                        {
                            continue;
                        }
                    } else if !audible {
                        continue;
                    }
                    let has_send_auto = use_auto
                        && self.auto_clips.iter().any(|c| {
                            !c.muted
                                && c.target
                                    == AutomationTarget::TrackSend {
                                        track_id: trk.id,
                                        to_track: send.to_track,
                                    }
                        });
                    let base_send = f32::from(send.amount) * 0.01;
                    if base_send == 0. && !has_send_auto {
                        continue;
                    }
                    let target_vec = if send.sidechain {
                        sc_bufs[dst_idx].get_or_insert_with(|| vec![[0.; 2]; len])
                    } else {
                        track_bufs[dst_idx].get_or_insert_with(|| vec![[0.; 2]; len])
                    };
                    if !has_send_auto {
                        for (dst, s) in target_vec.iter_mut().zip(&data) {
                            dst[0] += s[0] * base_send;
                            dst[1] += s[1] * base_send;
                        }
                    } else {
                        let mut cursor = 0usize;
                        while cursor < len {
                            let end = (cursor + realtime::BLOCK).min(len);
                            let tick = (cursor as f32 / bar as f32) * TICKS_PER_BAR as f32;
                            let amt = self
                                .eval_auto_target(
                                    AutomationTarget::TrackSend {
                                        track_id: trk.id,
                                        to_track: send.to_track,
                                    },
                                    tick,
                                )
                                .unwrap_or(base_send);
                            for (dst, s) in
                                target_vec[cursor..end].iter_mut().zip(&data[cursor..end])
                            {
                                dst[0] += s[0] * amt;
                                dst[1] += s[1] * amt;
                            }
                            cursor = end;
                        }
                    }
                }
            }

            if audible {
                for (w, chunk) in data.chunks(WINDOW).enumerate() {
                    let mut peak = meters[w][trk_idx];
                    for s in chunk {
                        peak[0] = peak[0].max(s[0].abs());
                        peak[1] = peak[1].max(s[1].abs());
                    }
                    meters[w][trk_idx] = peak;
                }
                if capture_stems {
                    let mut audio = Vec::with_capacity(data.len() * 2);
                    for s in &data {
                        audio.push(s[0]);
                        audio.push(s[1]);
                    }
                    stems_out.push(StemRender {
                        filename: format!(
                            "{:02}-{}.wav",
                            trk_idx + 1,
                            sanitize_stem_name(&trk.name)
                        ),
                        label: format!("{}: {}", trk_idx + 1, trk.name),
                        audio,
                    });
                }
                if trk.to_master {
                    for (dst, s) in mix.chunks_exact_mut(2).zip(&data) {
                        dst[0] += s[0];
                        dst[1] += s[1];
                    }
                }
            }
        }

        let master_has_plugin = !self.master_inserts.bypass
            && self
                .master_inserts
                .slots
                .iter()
                .any(|s| !s.bypass && matches!(s.effect, effects::Effect::Plugin(_)));
        if master_has_plugin && plugins.is_some() {
            let mut state = effects::ChainState::from_chain(&self.master_inserts);
            let mix_frames = mix.as_chunks_mut::<2>().0;
            let mut cursor = 0usize;
            while cursor < len {
                let end = (cursor + realtime::BLOCK).min(len);
                state.process_block_with_plugins(
                    &self.master_inserts,
                    self.bpm,
                    &mut mix_frames[cursor..end],
                    None,
                    &[],
                    |slot_idx, base_spec, blk| {
                        if let Some(ref mut proc_ref) = plugins {
                            proc_ref.process_effect(
                                plugin::master_insert_binding_id(slot_idx),
                                base_spec,
                                self.bpm,
                                true,
                                blk,
                            );
                        }
                    },
                );
                cursor = end;
            }
        } else {
            self.master_inserts
                .process(mix.as_chunks_mut::<2>().0, self.bpm);
        }
        let has_master_auto = use_auto
            && self
                .auto_clips
                .iter()
                .any(|c| !c.muted && c.target == AutomationTarget::MasterLevel);
        let base_master = fader_to_gain(self.master);
        let mix_frames = mix.as_chunks_mut::<2>().0;
        let mut cursor = 0usize;
        while cursor < len {
            let end = (cursor + realtime::BLOCK).min(len);
            let master = if has_master_auto {
                let tick = (cursor as f32 / bar as f32) * TICKS_PER_BAR as f32;
                self.eval_auto_target(AutomationTarget::MasterLevel, tick)
                    .map_or(base_master, normalized_to_fader_gain)
            } else {
                base_master
            };
            for (i, frame) in mix_frames[cursor..end].iter_mut().enumerate() {
                let w = (cursor + i) / WINDOW;
                for (peak, x) in meters[w][MASTER_METER].iter_mut().zip(frame.iter_mut()) {
                    *x = master * *x / (1. + x.abs());
                    *peak = peak.max(x.abs());
                }
            }
            cursor = end;
        }
        (
            Mix {
                samples: mix,
                meters,
            },
            stems_out,
        )
    }
}

fn migrate_v4(old: LegacySongV4) -> Result<Song, String> {
    if !(1..=BARS).contains(&old.bars) {
        return Err("Invalid timing or song length".into());
    }
    let mut channels = Vec::with_capacity(LANES);
    for (i, lane) in old.lanes.iter().enumerate() {
        if lane.clips.iter().flatten().any(|&p| p >= BANKS) {
            return Err(format!("Invalid settings on {}", NAMES[i]));
        }
        let mut volume = VolumeCurve::default();
        if let Some(env) = &lane.volume {
            volume.set(0, env.start);
            for (b, &v) in env.ends.iter().enumerate() {
                volume.set(b + 1, v);
            }
        }
        let generator = Generator::STARTERS[i];
        channels.push(LegacyChannelV6 {
            id: (i + 1) as u32,
            name: generator.default_name().to_string(),
            color: generator.default_color(),
            generator,
            inserts: if old.version < 4 {
                Chain::default()
            } else {
                lane.inserts.clone()
            },
            sample: lane.sample.clone(),
            volume,
            level: lane.level,
            pan: lane.pan,
            mute: lane.mute,
            solo: lane.solo,
            tune: lane.tune,
            decay: lane.decay,
            cut: 0,
            cut_by: 0,
            envelope: if generator == Generator::Synth {
                Envelope::synth_default()
            } else {
                Envelope::default()
            },
            synth: SynthPatch::default(),
        });
    }

    let playlist_tracks = (0..LANES)
        .map(|i| PlaylistTrack {
            name: format!("Track {}", i + 1),
            mute: false,
        })
        .collect();
    let mut patterns = Vec::new();
    let mut clips = Vec::new();
    let mut next_id = 100u32;
    let mut alloc = || {
        let id = next_id;
        next_id += 1;
        id
    };

    for (bank, &bank_label) in BANK_LABELS.iter().enumerate() {
        let note_lanes: Vec<(usize, [bool; BARS])> = old
            .lanes
            .iter()
            .enumerate()
            .filter(|(_, lane)| !lane.patterns[bank].is_empty())
            .map(|(i, lane)| {
                let mut mask = [false; BARS];
                for (bar, slot) in lane.clips.iter().enumerate() {
                    mask[bar] = *slot == Some(bank);
                }
                (i, mask)
            })
            .collect();
        if note_lanes.is_empty() {
            continue;
        }
        let first_mask = note_lanes[0].1;
        let same_schedule = note_lanes.iter().all(|(_, m)| *m == first_mask);
        if same_schedule {
            let pat_id = alloc();
            let mut pat = Pattern::new(pat_id, format!("Pattern {bank_label}"), bank, 1);
            for (i, _) in &note_lanes {
                let ch_id = channels[*i].id;
                let base = channels[*i]
                    .generator
                    .default_pitch(channels[*i].sample.is_some());
                let notes = old.lanes[*i].patterns[bank]
                    .iter()
                    .map(|n| Note {
                        tick: u32::from(n.step) * TICKS_PER_STEP as u32,
                        pitch: n.pitch.saturating_add(base).min(MAX_PITCH),
                        length: u32::from(n.length) * TICKS_PER_STEP as u32,
                        velocity: n.velocity,
                        pan: 0,
                        slide: false,
                    })
                    .collect();
                pat.tracks.insert(ch_id, notes);
            }
            patterns.push(pat);
            for (bar, &present) in first_mask.iter().enumerate() {
                if present {
                    clips.push(Clip {
                        id: alloc(),
                        pattern_id: pat_id,
                        track: bank,
                        start_step: bar * STEPS,
                        length_steps: STEPS,
                        offset_steps: 0,
                        muted: false,
                    });
                }
            }
        } else {
            for (i, mask) in note_lanes {
                let pat_id = alloc();
                let mut pat =
                    Pattern::new(pat_id, format!("{} {}", NAMES[i], BANK_LABELS[bank]), i, 1);
                let ch_id = channels[i].id;
                let base = channels[i]
                    .generator
                    .default_pitch(channels[i].sample.is_some());
                let notes = old.lanes[i].patterns[bank]
                    .iter()
                    .map(|n| Note {
                        tick: u32::from(n.step) * TICKS_PER_STEP as u32,
                        pitch: n.pitch.saturating_add(base).min(MAX_PITCH),
                        length: u32::from(n.length) * TICKS_PER_STEP as u32,
                        velocity: n.velocity,
                        pan: 0,
                        slide: false,
                    })
                    .collect();
                pat.tracks.insert(ch_id, notes);
                patterns.push(pat);
                for (bar, &present) in mask.iter().enumerate() {
                    if present {
                        clips.push(Clip {
                            id: alloc(),
                            pattern_id: pat_id,
                            track: i,
                            start_step: bar * STEPS,
                            length_steps: STEPS,
                            offset_steps: 0,
                            muted: false,
                        });
                    }
                }
            }
        }
    }

    if patterns.is_empty() {
        let pat_id = alloc();
        patterns.push(Pattern::new(pat_id, "Pattern 1".into(), 0, 1));
        clips.push(Clip {
            id: alloc(),
            pattern_id: pat_id,
            track: 0,
            start_step: 0,
            length_steps: STEPS,
            offset_steps: 0,
            muted: false,
        });
    }

    Ok(migrate_v6(LegacySongV6 {
        master_inserts: if old.version < 4 {
            Chain::default()
        } else {
            old.master_inserts
        },
        master: old.master,
        bpm: old.bpm,
        swing: old.swing,
        bars: old.bars,
        loop_range: None,
        channels,
        patterns,
        playlist_tracks,
        clips,
        next_id,
    }))
}

pub const WINDOW: usize = 1024;
pub type Levels = [[f32; 2]; MAX_MIXER_TRACKS + 1];
pub const ZERO_LEVELS: Levels = [[0.; 2]; MAX_MIXER_TRACKS + 1];
pub struct Mix {
    pub samples: Vec<f32>,
    pub meters: Vec<Levels>,
}

pub(crate) fn tone_params(pitch: f32, tune: i8, decay: u8) -> (f32, f32) {
    let semitones = pitch + f32::from(tune) - 69.;
    let omega = TAU * 440. * 2f32.powf(semitones / 12.) / RATE as f32;
    let decay = 0.15 + f32::from(decay) * 0.025;
    (omega, decay)
}

#[inline]
pub(crate) fn tone_sample(
    is_bass: bool,
    i: usize,
    length: usize,
    phase: f32,
    decay: f32,
    apply_env: bool,
) -> f32 {
    let t = i as f32 / RATE as f32;
    let env = if apply_env {
        (t * 180.).min(1.) * ((length.saturating_sub(i)) as f32 / 600.).min(1.) * (-t / decay).exp()
    } else {
        (-t / decay).exp()
    };
    env * if is_bass {
        0.55 * phase.sin() + 0.17 * (phase * 2.).sin()
    } else {
        0.36 * phase.sin() + 0.12 * (phase * 2.002).sin() + 0.06 * (phase * 3.).sin()
    }
}

fn tone(generator: Generator, pitch: u8, ch: &Channel, length: usize) -> Vec<f32> {
    let (omega, decay) = tone_params(f32::from(pitch), ch.tune, ch.decay);
    let is_bass = generator == Generator::Bass;
    (0..length)
        .map(|i| tone_sample(is_bass, i, length, omega * i as f32, decay, true))
        .collect()
}

fn clamp_note(n: Note, max_ticks: u32) -> Option<Note> {
    if max_ticks == 0 || n.tick >= max_ticks || n.pitch > MAX_PITCH {
        return None;
    }
    let length = n.length.max(1).min(max_ticks - n.tick);
    Some(Note {
        tick: n.tick,
        pitch: n.pitch,
        length,
        velocity: n.velocity.clamp(1, 100),
        pan: n.pan.clamp(-100, 100),
        slide: n.slide,
    })
}

fn resolve_channel_overlaps(
    unselected: Vec<Note>,
    selected: Vec<Note>,
    max_ticks: u32,
) -> Vec<Note> {
    let mut sel_raw: Vec<Note> = selected
        .into_iter()
        .filter_map(|n| clamp_note(n, max_ticks))
        .collect();
    sel_raw.sort_by_key(|n| (n.slide, n.pitch, n.tick, n.length));

    let mut sel_clean: Vec<Note> = Vec::with_capacity(sel_raw.len());
    for note in sel_raw {
        if let Some(prev) = sel_clean.last_mut()
            && prev.slide == note.slide
            && prev.pitch == note.pitch
        {
            if prev.tick == note.tick {
                *prev = note;
                continue;
            }
            let prev_end = prev.tick.saturating_add(prev.length);
            if prev_end > note.tick {
                prev.length = note.tick - prev.tick;
                if prev.length == 0 {
                    sel_clean.pop();
                }
            }
        }
        sel_clean.push(note);
    }

    let mut out = Vec::with_capacity(unselected.len() + sel_clean.len());
    for raw in unselected {
        let Some(mut u) = clamp_note(raw, max_ticks) else {
            continue;
        };
        let mut keep = true;
        for s in &sel_clean {
            if s.slide != u.slide || s.pitch != u.pitch {
                continue;
            }
            let s_end = s.tick.saturating_add(s.length);
            let u_end = u.tick.saturating_add(u.length);
            if s.tick <= u.tick && s_end >= u_end {
                keep = false;
                break;
            } else if s.tick > u.tick && s.tick < u_end {
                u.length = s.tick - u.tick;
            } else if s.tick <= u.tick && s_end > u.tick {
                if s_end >= u_end {
                    keep = false;
                    break;
                }
                u.tick = s_end;
                u.length = u_end - s_end;
            }
        }
        if keep && u.length > 0 {
            out.push(u);
        }
    }
    out.extend(sel_clean);
    out.sort_by_key(|n| (n.tick, n.pitch, n.slide));
    out
}

#[cfg(test)]
mod tests;
