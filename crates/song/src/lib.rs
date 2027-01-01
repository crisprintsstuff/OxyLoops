//! Device-independent version 6 song document and stereo renderer.
use oxyloops_engine::{RATE, STEPS, VOICES, frames, hit, onset};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    f32::consts::TAU,
};

pub mod effects;
use effects::Chain;
pub mod realtime;
mod sample;
pub use sample::Sample;
pub mod synth;
use synth::{Envelope, SynthPatch, SynthVoice, pan_gains};

pub const LANES: usize = 8;
pub const BARS: usize = 32;
pub const BANKS: usize = 4;
pub const MAX_CHANNELS: usize = 32;
pub const MAX_PATTERNS: usize = 64;
pub const MAX_PATTERN_BARS: usize = 16;
pub const MAX_PLAYLIST_TRACKS: usize = 32;
pub const MAX_SONG_BARS: usize = 256;
pub const MAX_CLIPS: usize = 1024;
pub const MASTER_METER: usize = MAX_CHANNELS;
pub const TICKS_PER_STEP: usize = 12;
pub const TICKS_PER_BAR: usize = STEPS * TICKS_PER_STEP;
pub const MAX_PITCH: u8 = 127;
pub const ROOT_PITCH: u8 = 60;
pub const BASS_ROOT_PITCH: u8 = 36;
pub const MAX_CHOKE_GROUP: u8 = 16;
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

    pub const ALL: [Self; 9] = [
        Self::Kick,
        Self::Snare,
        Self::ClosedHat,
        Self::OpenHat,
        Self::Clap,
        Self::LowTom,
        Self::Bass,
        Self::Keys,
        Self::Synth,
    ];

    pub fn drum_voice(self) -> Option<usize> {
        match self {
            Self::Kick => Some(0),
            Self::Snare => Some(1),
            Self::ClosedHat => Some(2),
            Self::OpenHat => Some(3),
            Self::Clap => Some(4),
            Self::LowTom => Some(5),
            Self::Bass | Self::Keys | Self::Synth => None,
        }
    }

    pub fn is_pitched_default(self) -> bool {
        matches!(self, Self::Bass | Self::Keys | Self::Synth)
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

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Channel {
    pub id: u32,
    pub name: String,
    pub color: usize,
    pub generator: Generator,
    #[serde(default)]
    pub inserts: Chain,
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
}

impl Channel {
    pub fn new(id: u32, generator: Generator) -> Self {
        Self {
            id,
            name: generator.default_name().to_string(),
            color: generator.default_color(),
            generator,
            inserts: Chain::default(),
            sample: None,
            volume: VolumeCurve::default(),
            level: 80,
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
    pub patterns: Vec<Pattern>,
    pub playlist_tracks: Vec<PlaylistTrack>,
    pub clips: Vec<Clip>,
    pub next_id: u32,
}

fn unity() -> u8 {
    100
}

impl Default for Song {
    fn default() -> Self {
        let channels = Generator::STARTERS
            .into_iter()
            .enumerate()
            .map(|(i, g)| Channel::new((i + 1) as u32, g))
            .collect();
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
            version: 6,
            master_inserts: Chain::default(),
            master: 100,
            bpm: 120,
            swing: 0,
            bars: 1,
            loop_range: None,
            channels,
            patterns,
            playlist_tracks,
            clips,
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

fn migrate_v5(old: LegacySongV5) -> Song {
    let mut base_pitches = BTreeMap::new();
    let channels: Vec<Channel> = old
        .channels
        .into_iter()
        .map(|c| {
            let has_sample = c.sample.is_some();
            base_pitches.insert(c.id, c.generator.default_pitch(has_sample));
            Channel {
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
    Song {
        version: 6,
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
    }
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
                    let ch = &mut song.channels[i];
                    ch.level = t.level;
                    ch.mute = t.mute;
                    ch.solo = t.solo;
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
            Some(6) => serde_json::from_value(value).map_err(|e| e.to_string())?,
            _ => return Err("Unsupported OxyLoops project version".into()),
        };
        song.validate()?;
        Ok(song)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.master_inserts.validate()?;
        if self.version != 6
            || self.master > 100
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
            ch.inserts.validate()?;
            if let Some(sample) = &ch.sample {
                sample.validate()?;
            }
            ch.envelope.validate()?;
            ch.synth.validate()?;
            if ch.cut > MAX_CHOKE_GROUP || ch.cut_by > MAX_CHOKE_GROUP {
                return Err(format!("Invalid choke group on {}", ch.name));
            }
            if ch.volume.points.len() > MAX_SONG_BARS + 1
                || ch.volume.points.iter().any(|&v| v > 100)
                || ch.level > 100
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
            .chain(self.patterns.iter().map(|p| p.id))
            .chain(self.clips.iter().map(|c| c.id))
            .max()
            .unwrap_or(0);
        let id = self.next_id.max(max_used.saturating_add(1)).max(1);
        self.next_id = id.saturating_add(1);
        id
    }

    pub fn channel_index(&self, id: u32) -> Option<usize> {
        self.channels.iter().position(|c| c.id == id)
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
        self.channels.push(ch);
        Some(idx)
    }

    pub fn clone_channel(&mut self, index: usize) -> Option<usize> {
        if index >= self.channels.len() || self.channels.len() >= MAX_CHANNELS {
            return None;
        }
        let src_id = self.channels[index].id;
        let id = self.alloc_id();
        let mut copy = self.channels[index].clone();
        copy.id = id;
        copy.name = format!("{} copy", copy.name).chars().take(128).collect();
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
        !ch.mute && ch.level > 0 && (ch.solo || !self.channels.iter().any(|c| c.solo))
    }

    /// Stopped audition bypasses channel and mixer settings.
    pub fn preview(&self, index: usize, pitch: u8) -> Vec<[f32; 2]> {
        let ch = &self.channels[index];
        if let Some(source) = &ch.sample {
            let semis = i32::from(ch.tune) + i32::from(pitch) - i32::from(ROOT_PITCH);
            return source.play(semis, usize::MAX);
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

    pub fn render(&self, pattern_idx: Option<usize>) -> Vec<f32> {
        self.mix(pattern_idx).samples
    }

    /// Meter windows use the same sample positions as the rendered transport.
    pub fn mix(&self, pattern_idx: Option<usize>) -> Mix {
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
        let mut meters = vec![[[0f32; 2]; MAX_CHANNELS + 1]; len.div_ceil(WINDOW)];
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

        for (index, ch) in self.channels.iter().enumerate() {
            if !self.audible(index) {
                continue;
            }
            let automate = pattern_idx.is_none() && !ch.volume.is_neutral();
            let gains = pan_gains(ch.pan).map(|g| g * f32::from(ch.level) / 100.);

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
                continue;
            }

            let needs_stateful = ch.generator == Generator::Synth
                || ch.envelope.enabled
                || has_choke
                || has_advanced;
            let mut phrase_cache: BTreeMap<u32, Vec<[f32; 2]>> = BTreeMap::new();
            let mut spans: Vec<Vec<(u32, usize)>> = vec![Vec::new(); count_bars];
            let full_track = if needs_stateful {
                let chokes = if ch.cut_by != 0 {
                    cut_events.get(&ch.cut_by).map_or(&[][..], Vec::as_slice)
                } else {
                    &[]
                };
                let track = realtime::render_channel_offline(
                    self,
                    index,
                    &active_clips,
                    chokes,
                    song_ticks,
                    bar,
                    len,
                );
                if track.is_none() {
                    continue;
                }
                track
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
                    continue;
                }

                let needs_full_buf = ch.inserts.active() || !extra_notes.is_empty();
                needs_full_buf.then(|| {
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
                    if ch.inserts.active() {
                        ch.inserts.process(&mut track, self.bpm);
                    }
                    track
                })
            };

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

            for (b, parts) in spans.iter().enumerate() {
                let source = if let Some(track) = &full_track {
                    &track[b * bar..(b + 1) * bar]
                } else {
                    if parts.is_empty() {
                        continue;
                    }
                    sum_bar(&mut scratch, parts);
                    &scratch[..]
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
                            ch.volume.gain(pos + j, bar)
                        } else {
                            1.
                        };
                        for c in 0..2 {
                            let x = s[c] * level * gains[c];
                            peak[c] = peak[c].max(x.abs());
                            dst[c] += x;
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
                for (peak, x) in peaks[MASTER_METER].iter_mut().zip(frame) {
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
        let mut ch = Channel::new((i + 1) as u32, Generator::STARTERS[i]);
        ch.inserts = if old.version < 4 {
            Chain::default()
        } else {
            lane.inserts.clone()
        };
        ch.sample = lane.sample.clone();
        ch.volume = volume;
        ch.level = lane.level;
        ch.pan = lane.pan;
        ch.mute = lane.mute;
        ch.solo = lane.solo;
        ch.tune = lane.tune;
        ch.decay = lane.decay;
        channels.push(ch);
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
                let base = channels[*i].default_pitch();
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
                let base = channels[i].default_pitch();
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

    Ok(Song {
        version: 6,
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
    })
}

pub const WINDOW: usize = 1024;
pub type Levels = [[f32; 2]; MAX_CHANNELS + 1];
pub const ZERO_LEVELS: Levels = [[0.; 2]; MAX_CHANNELS + 1];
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
