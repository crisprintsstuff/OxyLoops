//! Out-of-process plugin protocol (`OXYP v1`), portable specs, and lock-free RT bridge.
//!
//! Keeps all native plugin C FFI / dynamic loading strictly outside the Rust workspace
//! so `unsafe_code = "forbid"` remains enforced across every crate.

use crate::realtime::BLOCK;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::{Read, Write},
    sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
};

pub const IPC_MAGIC: [u8; 4] = *b"OXYP";
pub const IPC_VERSION: u16 = 1;
pub const MAX_IPC_PAYLOAD: usize = 4 * 1024 * 1024;
pub const MAX_PLUGIN_PARAMS: usize = 64;
pub const MAX_PLUGIN_STATE_B64: usize = 4 * 1024 * 1024;
pub const MAX_PLUGIN_SLOTS: usize = 8;
pub const MAX_RT_NOTES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginFormat {
    Clap,
    Vst3,
}

impl PluginFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Clap => "CLAP",
            Self::Vst3 => "VST3",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    Instrument,
    Effect,
}

impl PluginKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Instrument => "Instrument",
            Self::Effect => "Effect",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginParam {
    pub id: u32,
    pub name: String,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

impl PluginParam {
    pub fn normalized(&self) -> f32 {
        let span = self.max - self.min;
        if !span.is_finite() || span <= 1e-9 {
            0.
        } else {
            ((self.value - self.min) / span).clamp(0., 1.)
        }
    }

    pub fn set_normalized(&mut self, norm: f32) {
        let n = norm.clamp(0., 1.);
        self.value = (self.min + (self.max - self.min) * n).clamp(self.min, self.max);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginSpec {
    pub format: PluginFormat,
    pub plugin_id: String,
    pub name: String,
    #[serde(default)]
    pub vendor: String,
    #[serde(default)]
    pub params: Vec<PluginParam>,
    #[serde(default)]
    pub state_b64: Option<String>,
}

impl PluginSpec {
    pub fn default_fm_synth() -> Self {
        Self {
            format: PluginFormat::Clap,
            plugin_id: "org.oxyloops.bridge.fm-synth".into(),
            name: "OxyFM Bridge Synth".into(),
            vendor: "OxyLoops Built-in Bridge".into(),
            params: vec![
                PluginParam {
                    id: 0,
                    name: "Ratio".into(),
                    value: 2.0,
                    min: 0.5,
                    max: 8.0,
                    default: 2.0,
                },
                PluginParam {
                    id: 1,
                    name: "Mod Index".into(),
                    value: 2.5,
                    min: 0.0,
                    max: 12.0,
                    default: 2.5,
                },
                PluginParam {
                    id: 2,
                    name: "Decay ms".into(),
                    value: 420.0,
                    min: 40.0,
                    max: 2500.0,
                    default: 420.0,
                },
                PluginParam {
                    id: 3,
                    name: "Tone Hz".into(),
                    value: 4800.0,
                    min: 200.0,
                    max: 14000.0,
                    default: 4800.0,
                },
            ],
            state_b64: None,
        }
    }

    pub fn default_chorus() -> Self {
        Self {
            format: PluginFormat::Clap,
            plugin_id: "org.oxyloops.bridge.chorus".into(),
            name: "OxyChorus Bridge FX".into(),
            vendor: "OxyLoops Built-in Bridge".into(),
            params: vec![
                PluginParam {
                    id: 0,
                    name: "Rate Hz".into(),
                    value: 0.85,
                    min: 0.1,
                    max: 6.0,
                    default: 0.85,
                },
                PluginParam {
                    id: 1,
                    name: "Depth ms".into(),
                    value: 4.5,
                    min: 0.5,
                    max: 15.0,
                    default: 4.5,
                },
                PluginParam {
                    id: 2,
                    name: "Feedback".into(),
                    value: 0.25,
                    min: 0.0,
                    max: 0.8,
                    default: 0.25,
                },
                PluginParam {
                    id: 3,
                    name: "Mix".into(),
                    value: 0.45,
                    min: 0.0,
                    max: 1.0,
                    default: 0.45,
                },
            ],
            state_b64: None,
        }
    }

    pub fn default_bitcrusher() -> Self {
        Self {
            format: PluginFormat::Vst3,
            plugin_id: "org.oxyloops.bridge.bitcrusher".into(),
            name: "OxyCrush Bridge FX".into(),
            vendor: "OxyLoops Built-in Bridge".into(),
            params: vec![
                PluginParam {
                    id: 0,
                    name: "Bits".into(),
                    value: 8.0,
                    min: 2.0,
                    max: 16.0,
                    default: 8.0,
                },
                PluginParam {
                    id: 1,
                    name: "Downsample".into(),
                    value: 4.0,
                    min: 1.0,
                    max: 32.0,
                    default: 4.0,
                },
                PluginParam {
                    id: 2,
                    name: "Mix".into(),
                    value: 0.65,
                    min: 0.0,
                    max: 1.0,
                    default: 0.65,
                },
            ],
            state_b64: None,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let id = self.plugin_id.as_str();
        if id.is_empty()
            || id.len() > 256
            || id.contains('/')
            || id.contains('\\')
            || id.contains('\0')
            || id.contains("..")
            || id.contains(':')
        {
            return Err("Invalid plugin identifier".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 128 || self.vendor.len() > 128 {
            return Err("Invalid plugin metadata".into());
        }
        if self.params.len() > MAX_PLUGIN_PARAMS {
            return Err("Too many plugin parameters".into());
        }
        let mut seen = HashSet::with_capacity(self.params.len());
        for p in &self.params {
            if !seen.insert(p.id) || p.name.is_empty() || p.name.len() > 64 {
                return Err("Invalid or duplicate plugin parameter".into());
            }
            if !p.min.is_finite()
                || !p.max.is_finite()
                || !p.value.is_finite()
                || !p.default.is_finite()
                || p.min > p.max
                || p.value < p.min - 1e-4
                || p.value > p.max + 1e-4
                || p.default < p.min - 1e-4
                || p.default > p.max + 1e-4
            {
                return Err(format!("Plugin parameter '{}' out of range", p.name));
            }
        }
        if let Some(state) = &self.state_b64
            && state.len() > MAX_PLUGIN_STATE_B64
        {
            return Err("Plugin state exceeds 4 MiB limit".into());
        }
        Ok(())
    }

    pub fn param_value(&self, id: u32) -> Option<f32> {
        self.params.iter().find(|p| p.id == id).map(|p| p.value)
    }

    pub fn set_param_value(&mut self, id: u32, val: f32) -> bool {
        if let Some(p) = self.params.iter_mut().find(|p| p.id == id)
            && val.is_finite()
        {
            p.value = val.clamp(p.min, p.max);
            return true;
        }
        false
    }

    pub fn param_normalized(&self, id: u32) -> Option<f32> {
        self.params
            .iter()
            .find(|p| p.id == id)
            .map(PluginParam::normalized)
    }

    pub fn set_param_normalized(&mut self, id: u32, norm: f32) -> bool {
        if let Some(p) = self.params.iter_mut().find(|p| p.id == id) {
            p.set_normalized(norm);
            return true;
        }
        false
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub format: PluginFormat,
    pub kind: PluginKind,
    pub plugin_id: String,
    pub name: String,
    pub vendor: String,
    pub params: Vec<PluginParam>,
}

impl PluginDescriptor {
    pub fn to_spec(&self) -> PluginSpec {
        PluginSpec {
            format: self.format,
            plugin_id: self.plugin_id.clone(),
            name: self.name.clone(),
            vendor: self.vendor.clone(),
            params: self.params.clone(),
            state_b64: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginNoteEvent {
    pub frame_offset: u32,
    pub pitch: u8,
    pub velocity: u8,
    pub is_note_on: bool,
}

impl PluginNoteEvent {
    pub fn encode(self) -> u64 {
        u64::from(self.frame_offset & 0xFFFF)
            | (u64::from(self.pitch & 0x7F) << 16)
            | (u64::from(self.velocity.min(100)) << 24)
            | (u64::from(self.is_note_on) << 32)
    }

    pub fn decode(raw: u64) -> Self {
        Self {
            frame_offset: (raw & 0xFFFF) as u32,
            pitch: ((raw >> 16) & 0x7F) as u8,
            velocity: (((raw >> 24) & 0xFF) as u8).min(100),
            is_note_on: ((raw >> 32) & 1) != 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum IpcMessage {
    Hello {
        client: String,
        sample_rate: u32,
        block_size: u32,
    },
    HelloAck {
        worker: String,
        protocol_version: u16,
    },
    Probe,
    ProbeResult {
        plugins: Vec<PluginDescriptor>,
    },
    Load {
        instance_id: u64,
        spec: PluginSpec,
    },
    LoadResult {
        instance_id: u64,
        ok: bool,
        error: Option<String>,
        params: Vec<PluginParam>,
    },
    SetParam {
        instance_id: u64,
        param_id: u32,
        value: f32,
    },
    GetState {
        instance_id: u64,
    },
    StateResult {
        instance_id: u64,
        state_b64: Option<String>,
    },
    Process {
        instance_id: u64,
        frames: u32,
        bpm: u16,
        playing: bool,
        notes: Vec<PluginNoteEvent>,
        in_l: Vec<f32>,
        in_r: Vec<f32>,
    },
    ProcessResult {
        instance_id: u64,
        ok: bool,
        out_l: Vec<f32>,
        out_r: Vec<f32>,
    },
    Unload {
        instance_id: u64,
    },
    Shutdown,
}

/// Write one length-prefixed JSON `OXYP v1` frame to a stream.
pub fn write_frame<W: Write>(writer: &mut W, msg: &IpcMessage) -> Result<(), String> {
    let payload = serde_json::to_vec(msg).map_err(|e| e.to_string())?;
    if payload.len() > MAX_IPC_PAYLOAD {
        return Err("IPC payload exceeds 4 MiB limit".into());
    }
    let mut header = [0u8; 10];
    header[0..4].copy_from_slice(&IPC_MAGIC);
    header[4..6].copy_from_slice(&IPC_VERSION.to_le_bytes());
    header[6..10].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    writer.write_all(&header).map_err(|e| e.to_string())?;
    writer.write_all(&payload).map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())
}

/// Read one length-prefixed JSON `OXYP v1` frame from a stream.
pub fn read_frame<R: Read>(reader: &mut R) -> Result<IpcMessage, String> {
    let mut header = [0u8; 10];
    reader
        .read_exact(&mut header)
        .map_err(|e| format!("IPC read error: {e}"))?;
    if header[0..4] != IPC_MAGIC {
        return Err("Invalid OXYP IPC magic".into());
    }
    let ver = u16::from_le_bytes([header[4], header[5]]);
    if ver != IPC_VERSION {
        return Err(format!("Unsupported OXYP IPC version: {ver}"));
    }
    let len = u32::from_le_bytes([header[6], header[7], header[8], header[9]]) as usize;
    if len == 0 || len > MAX_IPC_PAYLOAD {
        return Err(format!("Invalid OXYP IPC payload size: {len}"));
    }
    let mut payload = vec![0u8; len];
    reader
        .read_exact(&mut payload)
        .map_err(|e| format!("IPC payload read error: {e}"))?;
    serde_json::from_slice(&payload).map_err(|e| format!("IPC decode error: {e}"))
}

pub trait PluginProcessor {
    fn process_instrument(
        &mut self,
        channel_id: u32,
        spec: &PluginSpec,
        bpm: u16,
        playing: bool,
        notes: &[PluginNoteEvent],
        out: &mut [[f32; 2]],
    ) -> bool;

    fn process_effect(
        &mut self,
        binding_id: u64,
        spec: &PluginSpec,
        bpm: u16,
        playing: bool,
        buf: &mut [[f32; 2]],
    ) -> bool;
}

pub fn channel_binding_id(channel_id: u32) -> u64 {
    (1u64 << 60) | u64::from(channel_id)
}

pub fn track_insert_binding_id(track_id: u32, slot: usize) -> u64 {
    (2u64 << 60) | (u64::from(track_id) << 8) | (slot as u64 & 0xFF)
}

pub fn master_insert_binding_id(slot: usize) -> u64 {
    (3u64 << 60) | (slot as u64 & 0xFF)
}

const SLOT_IDLE: u8 = 0;
const SLOT_REQUEST: u8 = 1;
const SLOT_RESPONSE: u8 = 2;

pub struct RtRequest {
    pub binding_id: u64,
    pub frames: usize,
    pub bpm: u16,
    pub playing: bool,
    pub is_instrument: bool,
    pub notes: Vec<PluginNoteEvent>,
    pub in_l: Vec<f32>,
    pub in_r: Vec<f32>,
}

struct PluginRtSlot {
    binding_id: AtomicU64,
    state: AtomicU8,
    crashed: AtomicBool,
    underruns: AtomicU64,
    req_frames: AtomicU32,
    req_bpm: AtomicU32,
    req_playing: AtomicBool,
    req_is_instrument: AtomicBool,
    req_note_count: AtomicU32,
    req_notes: [AtomicU64; MAX_RT_NOTES],
    in_l: Box<[AtomicU32; BLOCK]>,
    in_r: Box<[AtomicU32; BLOCK]>,
    out_l: Box<[AtomicU32; BLOCK]>,
    out_r: Box<[AtomicU32; BLOCK]>,
}

impl Default for PluginRtSlot {
    fn default() -> Self {
        Self {
            binding_id: AtomicU64::new(0),
            state: AtomicU8::new(SLOT_IDLE),
            crashed: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            req_frames: AtomicU32::new(0),
            req_bpm: AtomicU32::new(120),
            req_playing: AtomicBool::new(false),
            req_is_instrument: AtomicBool::new(false),
            req_note_count: AtomicU32::new(0),
            req_notes: std::array::from_fn(|_| AtomicU64::new(0)),
            in_l: Box::new(std::array::from_fn(|_| AtomicU32::new(0))),
            in_r: Box::new(std::array::from_fn(|_| AtomicU32::new(0))),
            out_l: Box::new(std::array::from_fn(|_| AtomicU32::new(0))),
            out_r: Box::new(std::array::from_fn(|_| AtomicU32::new(0))),
        }
    }
}

/// Lock-free, zero-allocation fixed-slot bridge between the CPAL audio thread
/// and the non-RT `oxyloops-plugin-ipc` worker thread.
pub struct PluginRtBridge {
    slots: [PluginRtSlot; MAX_PLUGIN_SLOTS],
}

impl Default for PluginRtBridge {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| PluginRtSlot::default()),
        }
    }
}

impl PluginRtBridge {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bind_slot(&self, idx: usize, binding_id: u64) {
        if let Some(slot) = self.slots.get(idx) {
            slot.crashed.store(false, Ordering::Release);
            slot.state.store(SLOT_IDLE, Ordering::Release);
            slot.binding_id.store(binding_id, Ordering::Release);
        }
    }

    pub fn unbind_slot(&self, idx: usize) {
        if let Some(slot) = self.slots.get(idx) {
            slot.binding_id.store(0, Ordering::Release);
            slot.state.store(SLOT_IDLE, Ordering::Release);
            slot.crashed.store(false, Ordering::Release);
        }
    }

    pub fn mark_crashed(&self, binding_id: u64) {
        for slot in &self.slots {
            if slot.binding_id.load(Ordering::Acquire) == binding_id {
                slot.crashed.store(true, Ordering::Release);
                slot.state.store(SLOT_IDLE, Ordering::Release);
            }
        }
    }

    pub fn is_crashed(&self, binding_id: u64) -> bool {
        self.slots.iter().any(|s| {
            s.binding_id.load(Ordering::Acquire) == binding_id && s.crashed.load(Ordering::Acquire)
        })
    }

    pub fn slot_underruns(&self, binding_id: u64) -> u64 {
        self.slots
            .iter()
            .find(|s| s.binding_id.load(Ordering::Acquire) == binding_id)
            .map_or(0, |s| s.underruns.load(Ordering::Relaxed))
    }

    /// Audio-thread block exchange: pure atomics, zero allocations, zero locks, zero syscalls.
    ///
    /// Returns `true` if `buf` was replaced with a processed response from the worker;
    /// returns `false` if unbound, crashed, or previous request is still in flight
    /// (caller preserves dry audio for effects or leaves instrument output silent).
    #[allow(clippy::too_many_arguments)]
    pub fn exchange_block(
        &self,
        binding_id: u64,
        frames: usize,
        bpm: u16,
        playing: bool,
        notes: &[PluginNoteEvent],
        buf: &mut [[f32; 2]],
        is_instrument: bool,
    ) -> bool {
        if binding_id == 0 || frames == 0 || frames > BLOCK || frames > buf.len() {
            return false;
        }
        let Some(slot) = self
            .slots
            .iter()
            .find(|s| s.binding_id.load(Ordering::Acquire) == binding_id)
        else {
            return false;
        };
        if slot.crashed.load(Ordering::Acquire) {
            return false;
        }
        let state = slot.state.load(Ordering::Acquire);
        let mut applied = false;
        if state == SLOT_RESPONSE {
            for (i, dst) in buf.iter_mut().enumerate().take(frames) {
                let dry_l = dst[0];
                let dry_r = dst[1];
                dst[0] = f32::from_bits(slot.out_l[i].load(Ordering::Relaxed));
                dst[1] = f32::from_bits(slot.out_r[i].load(Ordering::Relaxed));
                if !is_instrument {
                    slot.in_l[i].store(dry_l.to_bits(), Ordering::Relaxed);
                    slot.in_r[i].store(dry_r.to_bits(), Ordering::Relaxed);
                }
            }
            applied = true;
        } else if state == SLOT_REQUEST {
            slot.underruns.fetch_add(1, Ordering::Relaxed);
            return false;
        } else if !is_instrument {
            for (i, sample) in buf.iter().enumerate().take(frames) {
                slot.in_l[i].store(sample[0].to_bits(), Ordering::Relaxed);
                slot.in_r[i].store(sample[1].to_bits(), Ordering::Relaxed);
            }
        }

        // Post the next block request (one-block pipeline latency; zero waiting).
        let n_notes = notes.len().min(MAX_RT_NOTES);
        slot.req_frames.store(frames as u32, Ordering::Relaxed);
        slot.req_bpm.store(u32::from(bpm), Ordering::Relaxed);
        slot.req_playing.store(playing, Ordering::Relaxed);
        slot.req_is_instrument
            .store(is_instrument, Ordering::Relaxed);
        slot.req_note_count.store(n_notes as u32, Ordering::Relaxed);
        for (i, ev) in notes.iter().enumerate().take(n_notes) {
            slot.req_notes[i].store(ev.encode(), Ordering::Relaxed);
        }
        slot.state.store(SLOT_REQUEST, Ordering::Release);
        applied
    }

    pub fn poll_slot_request(&self, idx: usize) -> Option<RtRequest> {
        let slot = self.slots.get(idx)?;
        if slot.state.load(Ordering::Acquire) != SLOT_REQUEST {
            return None;
        }
        let binding_id = slot.binding_id.load(Ordering::Acquire);
        if binding_id == 0 || slot.crashed.load(Ordering::Acquire) {
            slot.state.store(SLOT_IDLE, Ordering::Release);
            return None;
        }
        let frames = (slot.req_frames.load(Ordering::Relaxed) as usize).min(BLOCK);
        let bpm = slot.req_bpm.load(Ordering::Relaxed) as u16;
        let playing = slot.req_playing.load(Ordering::Relaxed);
        let is_instrument = slot.req_is_instrument.load(Ordering::Relaxed);
        let n_notes = (slot.req_note_count.load(Ordering::Relaxed) as usize).min(MAX_RT_NOTES);
        let notes = (0..n_notes)
            .map(|i| PluginNoteEvent::decode(slot.req_notes[i].load(Ordering::Relaxed)))
            .collect();
        let (in_l, in_r) = if is_instrument {
            (Vec::new(), Vec::new())
        } else {
            let l = (0..frames)
                .map(|i| f32::from_bits(slot.in_l[i].load(Ordering::Relaxed)))
                .collect();
            let r = (0..frames)
                .map(|i| f32::from_bits(slot.in_r[i].load(Ordering::Relaxed)))
                .collect();
            (l, r)
        };
        Some(RtRequest {
            binding_id,
            frames,
            bpm,
            playing,
            is_instrument,
            notes,
            in_l,
            in_r,
        })
    }

    pub fn complete_slot_response(
        &self,
        idx: usize,
        binding_id: u64,
        out_l: &[f32],
        out_r: &[f32],
    ) {
        let Some(slot) = self.slots.get(idx) else {
            return;
        };
        if slot.binding_id.load(Ordering::Acquire) != binding_id {
            return;
        }
        let n = out_l.len().min(out_r.len()).min(BLOCK);
        for i in 0..n {
            let l = if out_l[i].is_finite() {
                out_l[i].clamp(-2., 2.)
            } else {
                0.
            };
            let r = if out_r[i].is_finite() {
                out_r[i].clamp(-2., 2.)
            } else {
                0.
            };
            slot.out_l[i].store(l.to_bits(), Ordering::Relaxed);
            slot.out_r[i].store(r.to_bits(), Ordering::Relaxed);
        }
        for i in n..BLOCK {
            slot.out_l[i].store(0, Ordering::Relaxed);
            slot.out_r[i].store(0, Ordering::Relaxed);
        }
        slot.state.store(SLOT_RESPONSE, Ordering::Release);
    }
}
