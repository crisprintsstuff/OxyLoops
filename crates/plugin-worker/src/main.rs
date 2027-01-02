//! Safe-Rust out-of-process `OXYP v1` plugin bridge worker.
//!
//! Speaks length-prefixed JSON `OXYP v1` frames on `stdin`/`stdout` and hosts
//! clean-room built-in reference instruments and effects in an isolated OS process:
//! - `org.oxyloops.bridge.fm-synth` (CLAP Instrument): 8-voice 2-op FM synth
//! - `org.oxyloops.bridge.chorus` (CLAP Effect): stereo LFO chorus/flanger
//! - `org.oxyloops.bridge.bitcrusher` (VST3 Effect): stereo bit-depth & rate reducer
//! - `org.oxyloops.bridge.crash-test` (CLAP Effect): exits code 42 when param 0 > 0.5
//!   so integration tests verify real subprocess crash isolation.

#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use oxyloops_song::plugin::{
    IPC_VERSION, IpcMessage, PluginDescriptor, PluginFormat, PluginKind, PluginNoteEvent,
    PluginParam, PluginSpec, read_frame, write_frame,
};
use std::{
    collections::HashMap,
    f32::consts::TAU,
    io::{self, BufReader, BufWriter},
};

const ID_FM_SYNTH: &str = "org.oxyloops.bridge.fm-synth";
const ID_CHORUS: &str = "org.oxyloops.bridge.chorus";
const ID_BITCRUSHER: &str = "org.oxyloops.bridge.bitcrusher";
const ID_CRASH_TEST: &str = "org.oxyloops.bridge.crash-test";

fn builtin_catalog() -> Vec<PluginDescriptor> {
    let fm = PluginSpec::default_fm_synth();
    let ch = PluginSpec::default_chorus();
    let bc = PluginSpec::default_bitcrusher();
    vec![
        PluginDescriptor {
            format: fm.format,
            kind: PluginKind::Instrument,
            plugin_id: fm.plugin_id,
            name: fm.name,
            vendor: fm.vendor,
            params: fm.params,
        },
        PluginDescriptor {
            format: ch.format,
            kind: PluginKind::Effect,
            plugin_id: ch.plugin_id,
            name: ch.name,
            vendor: ch.vendor,
            params: ch.params,
        },
        PluginDescriptor {
            format: bc.format,
            kind: PluginKind::Effect,
            plugin_id: bc.plugin_id,
            name: bc.name,
            vendor: bc.vendor,
            params: bc.params,
        },
        PluginDescriptor {
            format: PluginFormat::Clap,
            kind: PluginKind::Effect,
            plugin_id: ID_CRASH_TEST.into(),
            name: "OxyCrash Test".into(),
            vendor: "OxyLoops Diagnostics".into(),
            params: vec![PluginParam {
                id: 0,
                name: "Trigger Exit".into(),
                value: 0.0,
                min: 0.0,
                max: 1.0,
                default: 0.0,
            }],
        },
    ]
}

fn encode_params_b64(params: &[PluginParam]) -> String {
    // Minimal pure-std base64 encoder over compact JSON `[(id, value), ...]`.
    let mut raw = String::from("{");
    for (i, p) in params.iter().enumerate() {
        if i > 0 {
            raw.push(',');
        }
        raw.push_str(&format!("\"{}\":{:.6}", p.id, p.value));
    }
    raw.push('}');
    b64_encode(raw.as_bytes())
}

fn decode_params_b64(encoded: &str, params: &mut [PluginParam]) {
    let Some(bytes) = b64_decode(encoded) else {
        return;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return;
    };
    let trimmed = text.trim().trim_start_matches('{').trim_end_matches('}');
    for pair in trimmed.split(',') {
        let Some((k, v)) = pair.split_once(':') else {
            continue;
        };
        let Ok(id) = k.trim().trim_matches('"').parse::<u32>() else {
            continue;
        };
        let Ok(val) = v.trim().parse::<f32>() else {
            continue;
        };
        if let Some(p) = params.iter_mut().find(|p| p.id == id)
            && val.is_finite()
        {
            p.value = val.clamp(p.min, p.max);
        }
    }
}

fn b64_encode(input: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TBL[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TBL[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn b64_val(b: u8) -> Option<u32> {
    match b {
        b'A'..=b'Z' => Some(u32::from(b - b'A')),
        b'a'..=b'z' => Some(u32::from(b - b'a' + 26)),
        b'0'..=b'9' => Some(u32::from(b - b'0' + 52)),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks_exact(4) {
        let a = b64_val(chunk[0])?;
        let b = b64_val(chunk[1])?;
        let c = if chunk[2] == b'=' {
            None
        } else {
            Some(b64_val(chunk[2])?)
        };
        let d = if chunk[3] == b'=' {
            None
        } else {
            Some(b64_val(chunk[3])?)
        };
        let n = (a << 18) | (b << 12) | (c.unwrap_or(0) << 6) | d.unwrap_or(0);
        out.push(((n >> 16) & 0xFF) as u8);
        if c.is_some() {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if d.is_some() {
            out.push((n & 0xFF) as u8);
        }
    }
    Some(out)
}

#[derive(Clone, Copy, Default)]
struct FmVoice {
    active: bool,
    releasing: bool,
    pitch: u8,
    vel: f32,
    env: f32,
    car_phase: f32,
    mod_phase: f32,
    lp_l: f32,
    lp_r: f32,
}

struct FmSynth {
    rate: f32,
    voices: [FmVoice; 8],
    next_voice: usize,
}

impl FmSynth {
    fn new(rate: f32) -> Self {
        Self {
            rate: rate.max(8_000.),
            voices: [FmVoice::default(); 8],
            next_voice: 0,
        }
    }

    fn param(params: &[PluginParam], id: u32, fallback: f32) -> f32 {
        params
            .iter()
            .find(|p| p.id == id)
            .map_or(fallback, |p| p.value)
    }

    fn process(
        &mut self,
        params: &[PluginParam],
        frames: usize,
        notes: &[PluginNoteEvent],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let ratio = Self::param(params, 0, 2.0).clamp(0.5, 8.0);
        let mod_idx = Self::param(params, 1, 2.5).clamp(0.0, 12.0);
        let decay_ms = Self::param(params, 2, 420.0).clamp(40.0, 2500.0);
        let tone_hz = Self::param(params, 3, 4800.0).clamp(200.0, 14_000.0);
        let decay_k = (-1.0 / (self.rate * decay_ms * 0.001)).exp();
        let rel_k = (-1.0 / (self.rate * 0.045)).exp();
        let lp_k = 1.0 - (-TAU * tone_hz / self.rate).exp();

        let mut note_idx = 0usize;
        for i in 0..frames {
            while note_idx < notes.len() && notes[note_idx].frame_offset as usize <= i {
                let ev = notes[note_idx];
                note_idx += 1;
                if ev.is_note_on && ev.velocity > 0 {
                    let slot = self.next_voice % self.voices.len();
                    self.next_voice = self.next_voice.wrapping_add(1);
                    self.voices[slot] = FmVoice {
                        active: true,
                        releasing: false,
                        pitch: ev.pitch,
                        vel: f32::from(ev.velocity) * 0.01,
                        env: 1.0,
                        car_phase: 0.,
                        mod_phase: 0.,
                        lp_l: 0.,
                        lp_r: 0.,
                    };
                } else {
                    for v in &mut self.voices {
                        if v.active && v.pitch == ev.pitch {
                            v.releasing = true;
                        }
                    }
                }
            }
            let mut sum_l = 0f32;
            let mut sum_r = 0f32;
            for v in &mut self.voices {
                if !v.active {
                    continue;
                }
                let freq = 440.0 * 2f32.powf((f32::from(v.pitch) - 69.0) / 12.0);
                let mod_sig = (v.mod_phase * TAU).sin() * mod_idx * v.env;
                let s = ((v.car_phase * TAU) + mod_sig).sin() * v.env * v.vel * 0.28;
                v.lp_l += lp_k * (s - v.lp_l);
                v.lp_r += lp_k * (s * 0.98 - v.lp_r);
                sum_l += v.lp_l;
                sum_r += v.lp_r;
                v.car_phase = (v.car_phase + freq / self.rate).fract();
                v.mod_phase = (v.mod_phase + freq * ratio / self.rate).fract();
                v.env *= if v.releasing { rel_k } else { decay_k };
                if v.env < 1e-4 {
                    v.active = false;
                }
            }
            out_l[i] = sum_l.clamp(-1.0, 1.0);
            out_r[i] = sum_r.clamp(-1.0, 1.0);
        }
    }
}

struct ChorusFx {
    rate: f32,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    pos: usize,
    lfo_phase: f32,
}

impl ChorusFx {
    fn new(rate: f32) -> Self {
        let cap = (rate as usize / 20).max(2048);
        Self {
            rate: rate.max(8_000.),
            buf_l: vec![0.; cap],
            buf_r: vec![0.; cap],
            pos: 0,
            lfo_phase: 0.,
        }
    }

    fn param(params: &[PluginParam], id: u32, fallback: f32) -> f32 {
        params
            .iter()
            .find(|p| p.id == id)
            .map_or(fallback, |p| p.value)
    }

    fn process(
        &mut self,
        params: &[PluginParam],
        in_l: &[f32],
        in_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let lfo_hz = Self::param(params, 0, 0.85).clamp(0.1, 6.0);
        let depth_ms = Self::param(params, 1, 4.5).clamp(0.5, 15.0);
        let feedback = Self::param(params, 2, 0.25).clamp(0.0, 0.8);
        let mix = Self::param(params, 3, 0.45).clamp(0.0, 1.0);
        let len = self.buf_l.len();
        let base_delay = self.rate * 0.012;
        let depth_fr = self.rate * depth_ms * 0.001;

        for i in 0..in_l.len().min(in_r.len()) {
            let lfo_l = (self.lfo_phase * TAU).sin() * 0.5 + 0.5;
            let lfo_r = ((self.lfo_phase + 0.25) * TAU).sin() * 0.5 + 0.5;
            let d_l = (base_delay + lfo_l * depth_fr).clamp(1., (len - 2) as f32);
            let d_r = (base_delay + lfo_r * depth_fr).clamp(1., (len - 2) as f32);
            let read = |buf: &[f32], delay: f32| {
                let p = self.pos as f32 + len as f32 - delay;
                let a = (p as usize) % len;
                let b = (a + 1) % len;
                let t = p.fract();
                buf[a] * (1. - t) + buf[b] * t
            };
            let wet_l = read(&self.buf_l, d_l);
            let wet_r = read(&self.buf_r, d_r);
            self.buf_l[self.pos] = (in_l[i] + wet_l * feedback).clamp(-1.5, 1.5);
            self.buf_r[self.pos] = (in_r[i] + wet_r * feedback).clamp(-1.5, 1.5);
            self.pos = (self.pos + 1) % len;
            self.lfo_phase = (self.lfo_phase + lfo_hz / self.rate).fract();
            out_l[i] = in_l[i] * (1. - mix) + wet_l * mix;
            out_r[i] = in_r[i] * (1. - mix) + wet_r * mix;
        }
    }
}

struct BitcrusherFx {
    hold_l: f32,
    hold_r: f32,
    counter: usize,
}

impl BitcrusherFx {
    fn new() -> Self {
        Self {
            hold_l: 0.,
            hold_r: 0.,
            counter: 0,
        }
    }

    fn param(params: &[PluginParam], id: u32, fallback: f32) -> f32 {
        params
            .iter()
            .find(|p| p.id == id)
            .map_or(fallback, |p| p.value)
    }

    fn process(
        &mut self,
        params: &[PluginParam],
        in_l: &[f32],
        in_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let bits = Self::param(params, 0, 8.0).clamp(2.0, 16.0);
        let ds = Self::param(params, 1, 4.0).round().clamp(1.0, 32.0) as usize;
        let mix = Self::param(params, 2, 0.65).clamp(0.0, 1.0);
        let levels = 2f32.powf(bits - 1.0);
        for i in 0..in_l.len().min(in_r.len()) {
            if self.counter == 0 {
                self.hold_l = (in_l[i] * levels).round() / levels;
                self.hold_r = (in_r[i] * levels).round() / levels;
            }
            self.counter = (self.counter + 1) % ds;
            out_l[i] = in_l[i] * (1. - mix) + self.hold_l * mix;
            out_r[i] = in_r[i] * (1. - mix) + self.hold_r * mix;
        }
    }
}

enum Engine {
    FmSynth(FmSynth),
    Chorus(ChorusFx),
    Bitcrusher(BitcrusherFx),
    CrashTest,
}

struct Instance {
    params: Vec<PluginParam>,
    engine: Engine,
}

fn create_instance(spec: &PluginSpec, rate: f32) -> Result<Instance, String> {
    let desc = builtin_catalog()
        .into_iter()
        .find(|d| d.plugin_id == spec.plugin_id)
        .ok_or_else(|| format!("Unknown built-in plugin: {}", spec.plugin_id))?;
    let mut params = desc.params;
    for p in &spec.params {
        if let Some(dst) = params.iter_mut().find(|x| x.id == p.id)
            && p.value.is_finite()
        {
            dst.value = p.value.clamp(dst.min, dst.max);
        }
    }
    if let Some(state_b64) = &spec.state_b64 {
        decode_params_b64(state_b64, &mut params);
    }
    let engine = match spec.plugin_id.as_str() {
        ID_FM_SYNTH => Engine::FmSynth(FmSynth::new(rate)),
        ID_CHORUS => Engine::Chorus(ChorusFx::new(rate)),
        ID_BITCRUSHER => Engine::Bitcrusher(BitcrusherFx::new()),
        ID_CRASH_TEST => Engine::CrashTest,
        other => return Err(format!("Unsupported built-in plugin: {other}")),
    };
    Ok(Instance { params, engine })
}

fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version" || arg == "-V")
    {
        println!("oxyloops-plugin-worker {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    let mut sample_rate = 48_000f32;
    let mut instances: HashMap<u64, Instance> = HashMap::new();

    while let Ok(msg) = read_frame(&mut reader) {
        match msg {
            IpcMessage::Hello {
                sample_rate: sr, ..
            } => {
                sample_rate = sr.clamp(8_000, 96_000) as f32;
                let ack = IpcMessage::HelloAck {
                    worker: "oxyloops-plugin-worker".into(),
                    protocol_version: IPC_VERSION,
                };
                if write_frame(&mut writer, &ack).is_err() {
                    break;
                }
            }
            IpcMessage::Probe => {
                let res = IpcMessage::ProbeResult {
                    plugins: builtin_catalog(),
                };
                if write_frame(&mut writer, &res).is_err() {
                    break;
                }
            }
            IpcMessage::Load { instance_id, spec } => {
                let res = match create_instance(&spec, sample_rate) {
                    Ok(inst) => {
                        let params = inst.params.clone();
                        instances.insert(instance_id, inst);
                        IpcMessage::LoadResult {
                            instance_id,
                            ok: true,
                            error: None,
                            params,
                        }
                    }
                    Err(e) => IpcMessage::LoadResult {
                        instance_id,
                        ok: false,
                        error: Some(e),
                        params: Vec::new(),
                    },
                };
                if write_frame(&mut writer, &res).is_err() {
                    break;
                }
            }
            IpcMessage::SetParam {
                instance_id,
                param_id,
                value,
            } => {
                if let Some(inst) = instances.get_mut(&instance_id)
                    && let Some(p) = inst.params.iter_mut().find(|x| x.id == param_id)
                    && value.is_finite()
                {
                    p.value = value.clamp(p.min, p.max);
                }
            }
            IpcMessage::GetState { instance_id } => {
                let state_b64 = instances
                    .get(&instance_id)
                    .map(|inst| encode_params_b64(&inst.params));
                let res = IpcMessage::StateResult {
                    instance_id,
                    state_b64,
                };
                if write_frame(&mut writer, &res).is_err() {
                    break;
                }
            }
            IpcMessage::Process {
                instance_id,
                frames,
                notes,
                in_l,
                in_r,
                ..
            } => {
                let n = (frames as usize).min(4096);
                let mut out_l = vec![0f32; n];
                let mut out_r = vec![0f32; n];
                let ok = if let Some(inst) = instances.get_mut(&instance_id) {
                    match &mut inst.engine {
                        Engine::FmSynth(s) => {
                            s.process(&inst.params, n, &notes, &mut out_l, &mut out_r);
                            true
                        }
                        Engine::Chorus(fx) => {
                            if in_l.len() >= n && in_r.len() >= n {
                                fx.process(
                                    &inst.params,
                                    &in_l[..n],
                                    &in_r[..n],
                                    &mut out_l,
                                    &mut out_r,
                                );
                                true
                            } else {
                                false
                            }
                        }
                        Engine::Bitcrusher(fx) => {
                            if in_l.len() >= n && in_r.len() >= n {
                                fx.process(
                                    &inst.params,
                                    &in_l[..n],
                                    &in_r[..n],
                                    &mut out_l,
                                    &mut out_r,
                                );
                                true
                            } else {
                                false
                            }
                        }
                        Engine::CrashTest => {
                            let trig = inst
                                .params
                                .iter()
                                .find(|p| p.id == 0)
                                .is_some_and(|p| p.value > 0.5);
                            if trig {
                                std::process::exit(42);
                            }
                            if in_l.len() >= n && in_r.len() >= n {
                                out_l.copy_from_slice(&in_l[..n]);
                                out_r.copy_from_slice(&in_r[..n]);
                                true
                            } else {
                                false
                            }
                        }
                    }
                } else {
                    false
                };
                let res = IpcMessage::ProcessResult {
                    instance_id,
                    ok,
                    out_l,
                    out_r,
                };
                if write_frame(&mut writer, &res).is_err() {
                    break;
                }
            }
            IpcMessage::Unload { instance_id } => {
                instances.remove(&instance_id);
            }
            IpcMessage::Shutdown => break,
            _ => {}
        }
    }
}
