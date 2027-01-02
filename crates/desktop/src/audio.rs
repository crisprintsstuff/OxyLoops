use cpal::{
    BufferSize, FromSample, SampleFormat, SizedSample, Stream, SupportedBufferSize,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use oxyloops_engine::RATE;
use oxyloops_song::{
    Levels, MAX_CHANNELS, MAX_PATTERNS, Sample, Song, ZERO_LEVELS,
    realtime::{BLOCK, Command, LiveEngine, PreparedUpdate, UpdatePreparer},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub const BUFFER_SIZES: [Option<u32>; 6] = [
    None,
    Some(128),
    Some(256),
    Some(512),
    Some(1024),
    Some(2048),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioConfig {
    pub device: Option<String>,
    pub input_device: Option<String>,
    pub buffer_frames: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct AudioStats {
    pub connected: bool,
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub buffer_label: String,
    pub cpu_percent: f32,
    pub xruns: u64,
    pub callbacks: u64,
    pub warning: Option<String>,
}

const RING_CAP: usize = 256;

/// Wait-free single-producer/single-consumer command queue (UI -> audio callback).
struct CommandRing {
    ring: [AtomicU64; RING_CAP],
    write: AtomicUsize,
    read: AtomicUsize,
}

use std::sync::atomic::AtomicUsize;

impl Default for CommandRing {
    fn default() -> Self {
        Self {
            ring: std::array::from_fn(|_| AtomicU64::new(0)),
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
        }
    }
}

impl CommandRing {
    fn push(&self, cmd: Command) -> bool {
        let w = self.write.load(Ordering::Relaxed);
        let r = self.read.load(Ordering::Acquire);
        if w.wrapping_sub(r) >= RING_CAP {
            return false;
        }
        self.ring[w % RING_CAP].store(cmd.encode(), Ordering::Relaxed);
        self.write.store(w.wrapping_add(1), Ordering::Release);
        true
    }

    fn pop(&self) -> Option<Command> {
        let r = self.read.load(Ordering::Relaxed);
        let w = self.write.load(Ordering::Acquire);
        if r == w {
            return None;
        }
        let raw = self.ring[r % RING_CAP].load(Ordering::Relaxed);
        self.read.store(r.wrapping_add(1), Ordering::Release);
        Command::decode(raw)
    }
}

const MAILBOX_EMPTY: u8 = 0;
const MAILBOX_READY: u8 = 1;
const MAILBOX_RETURNED: u8 = 2;

/// Three-state single-producer/single-consumer swap mailbox.
/// Producer allocates new payloads and drops retired payloads off the audio thread.
/// Audio callback only calls `try_lock` when `state == MAILBOX_READY`.
struct Mailbox<T> {
    state: AtomicU8,
    slot: Mutex<Option<Box<T>>>,
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Self {
            state: AtomicU8::new(MAILBOX_EMPTY),
            slot: Mutex::new(None),
        }
    }
}

impl<T> Mailbox<T> {
    fn is_empty(&self) -> bool {
        self.state.load(Ordering::Acquire) == MAILBOX_EMPTY
    }

    fn reclaim_returned(&self) -> Option<Box<T>> {
        if self.state.load(Ordering::Acquire) != MAILBOX_RETURNED {
            return None;
        }
        let mut guard = self.slot.lock().unwrap();
        let item = guard.take();
        self.state.store(MAILBOX_EMPTY, Ordering::Release);
        item
    }

    fn try_post(&self, item: Box<T>) -> Result<(), Box<T>> {
        if self.state.load(Ordering::Acquire) != MAILBOX_EMPTY {
            return Err(item);
        }
        let mut guard = self.slot.lock().unwrap();
        *guard = Some(item);
        self.state.store(MAILBOX_READY, Ordering::Release);
        Ok(())
    }

    fn try_consume(&self, f: impl FnOnce(&mut T)) -> bool {
        if self.state.load(Ordering::Acquire) != MAILBOX_READY {
            return false;
        }
        let Ok(mut guard) = self.slot.try_lock() else {
            return false;
        };
        if self.state.load(Ordering::Acquire) != MAILBOX_READY {
            return false;
        }
        let Some(item) = guard.as_deref_mut() else {
            return false;
        };
        f(item);
        self.state.store(MAILBOX_RETURNED, Ordering::Release);
        true
    }
}

struct Telemetry {
    playing: AtomicBool,
    cursor_frames: AtomicU64,
    loop_frames: AtomicU64,
    preview_active: AtomicBool,
    preview_phase_bits: AtomicU32,
    meters: [[AtomicU32; 2]; oxyloops_song::MAX_MIXER_TRACKS + 1],
    cpu_permille: AtomicU32,
    xruns: AtomicU64,
    callbacks: AtomicU64,
    stream_error: AtomicBool,
}

impl Default for Telemetry {
    fn default() -> Self {
        Self {
            playing: AtomicBool::new(false),
            cursor_frames: AtomicU64::new(0),
            loop_frames: AtomicU64::new(0),
            preview_active: AtomicBool::new(false),
            preview_phase_bits: AtomicU32::new(0),
            meters: std::array::from_fn(|_| [AtomicU32::new(0), AtomicU32::new(0)]),
            cpu_permille: AtomicU32::new(0),
            xruns: AtomicU64::new(0),
            callbacks: AtomicU64::new(0),
            stream_error: AtomicBool::new(false),
        }
    }
}

impl Telemetry {
    fn record_meters(&self, levels: &Levels) {
        for (bus, pair) in levels.iter().enumerate() {
            for (ch, &val) in pair.iter().enumerate() {
                if val.is_finite() && val > 0. {
                    self.meters[bus][ch].fetch_max(val.to_bits(), Ordering::Relaxed);
                }
            }
        }
    }

    fn take_meters(&self) -> Levels {
        std::array::from_fn(|bus| {
            std::array::from_fn(|ch| {
                f32::from_bits(self.meters[bus][ch].swap(0, Ordering::Relaxed))
            })
        })
    }
}

struct StreamShared {
    commands: CommandRing,
    updates: Mailbox<PreparedUpdate>,
    previews: Mailbox<Option<Sample>>,
    telemetry: Telemetry,
}

/// Zero-allocation audio callback wrapper around `LiveEngine` with linear resampling.
struct StreamRenderer {
    engine: LiveEngine,
    block: [[f32; 2]; BLOCK],
    prev: [f32; 2],
    avail: usize,
    index: usize,
    frac: f64,
    primed: bool,
    ratio: f64,
}

impl StreamRenderer {
    fn new(engine: LiveEngine, device_rate: u32) -> Self {
        Self {
            engine,
            block: [[0.; 2]; BLOCK],
            prev: [0.; 2],
            avail: 0,
            index: 0,
            frac: 0.,
            primed: false,
            ratio: RATE as f64 / f64::from(device_rate.max(1)),
        }
    }

    fn write_frame<T: SizedSample + FromSample<f32>>(dst: &mut [T], sample: [f32; 2]) {
        if dst.len() == 1 {
            dst[0] = T::from_sample((sample[0] + sample[1]) * 0.5);
        } else {
            dst[0] = T::from_sample(sample[0]);
            dst[1] = T::from_sample(sample[1]);
            dst[2..].fill(T::EQUILIBRIUM);
        }
    }

    fn fill<T: SizedSample + FromSample<f32>>(
        &mut self,
        out: &mut [T],
        channels: usize,
    ) -> oxyloops_song::realtime::BlockReport {
        let mut merged = ZERO_LEVELS;
        let mut last = oxyloops_song::realtime::BlockReport {
            meters: merged,
            cursor: 0,
            loop_len: self.engine.loop_len(),
            playing: self.engine.playing(),
            preview_phase: None,
        };
        if channels == 0 || out.is_empty() {
            return last;
        }
        let merge = |dst: &mut Levels, src: &Levels| {
            for (dst_bus, src_bus) in dst.iter_mut().zip(src) {
                for (d, &s) in dst_bus.iter_mut().zip(src_bus) {
                    *d = d.max(s);
                }
            }
        };

        if (self.ratio - 1.0).abs() < 1e-9 {
            for chunk in out.chunks_mut(channels * BLOCK) {
                let n = chunk.len() / channels;
                let report = self.engine.render_block(&mut self.block[..n]);
                merge(&mut merged, &report.meters);
                last = report;
                for (dst, &sample) in chunk.chunks_exact_mut(channels).zip(&self.block[..n]) {
                    Self::write_frame(dst, sample);
                }
            }
            last.meters = merged;
            return last;
        }

        if !self.primed {
            let report = self.engine.render_block(&mut self.block);
            merge(&mut merged, &report.meters);
            last = report;
            self.prev = self.block[0];
            self.index = 1;
            self.avail = BLOCK;
            self.frac = 0.;
            self.primed = true;
        }

        for dst in out.chunks_exact_mut(channels) {
            while self.frac >= 1.0 {
                self.frac -= 1.0;
                self.prev = self.block[self.index];
                self.index += 1;
                if self.index >= self.avail {
                    let report = self.engine.render_block(&mut self.block);
                    merge(&mut merged, &report.meters);
                    last = report;
                    self.index = 0;
                    self.avail = BLOCK;
                }
            }
            let cur = self.block[self.index];
            let t = self.frac as f32;
            let sample = [
                self.prev[0] * (1. - t) + cur[0] * t,
                self.prev[1] * (1. - t) + cur[1] * t,
            ];
            Self::write_frame(dst, sample);
            self.frac += self.ratio;
        }

        last.meters = merged;
        last
    }
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Arc<StreamShared>,
    initial_song: Song,
    initial_mode: (bool, usize),
    plugin_bridge: Option<Arc<oxyloops_song::plugin::PluginRtBridge>>,
) -> Result<Stream, cpal::BuildStreamError> {
    let channels = config.channels as usize;
    let device_rate = config.sample_rate.0;
    let mut engine = LiveEngine::new(initial_song);
    engine.set_plugin_bridge(plugin_bridge);
    engine.apply_command(Command::SetMode {
        pattern_mode: initial_mode.0,
        pattern_index: initial_mode.1.min(MAX_PATTERNS - 1) as u8,
    });
    let mut renderer = StreamRenderer::new(engine, device_rate);
    let err_shared = shared.clone();
    device.build_output_stream(
        config,
        move |out: &mut [T], _| {
            let t0 = Instant::now();
            while let Some(cmd) = shared.commands.pop() {
                renderer.engine.apply_command(cmd);
            }
            shared
                .updates
                .try_consume(|update| renderer.engine.apply_update(update));
            shared
                .previews
                .try_consume(|sample| renderer.engine.set_dry_sample(sample));

            let report = renderer.fill(out, channels);
            shared.telemetry.record_meters(&report.meters);
            shared
                .telemetry
                .playing
                .store(report.playing, Ordering::Relaxed);
            shared
                .telemetry
                .cursor_frames
                .store(report.cursor as u64, Ordering::Relaxed);
            shared
                .telemetry
                .loop_frames
                .store(report.loop_len as u64, Ordering::Relaxed);
            if let Some(phase) = report.preview_phase {
                shared
                    .telemetry
                    .preview_phase_bits
                    .store(phase.to_bits(), Ordering::Relaxed);
                shared
                    .telemetry
                    .preview_active
                    .store(true, Ordering::Relaxed);
            } else {
                shared
                    .telemetry
                    .preview_active
                    .store(false, Ordering::Relaxed);
            }

            let frames = (out.len() / channels.max(1)) as f64;
            let budget_us = frames * 1e6 / f64::from(device_rate.max(1));
            let elapsed_us = t0.elapsed().as_secs_f64() * 1e6;
            if budget_us > 0. {
                let inst = (elapsed_us * 1000. / budget_us).min(100_000.) as u32;
                let prev = shared.telemetry.cpu_permille.load(Ordering::Relaxed);
                let next = if prev == 0 {
                    inst
                } else {
                    (prev * 7 + inst * 3) / 10
                };
                shared.telemetry.cpu_permille.store(next, Ordering::Relaxed);
                if elapsed_us > budget_us {
                    shared.telemetry.xruns.fetch_add(1, Ordering::Relaxed);
                }
            }
            shared.telemetry.callbacks.fetch_add(1, Ordering::Relaxed);
        },
        move |_| {
            err_shared
                .telemetry
                .stream_error
                .store(true, Ordering::Relaxed);
        },
        None,
    )
}

enum WorkerJob {
    Song(Box<Song>),
    Preview(Option<Sample>),
}

struct StreamSession {
    _stream: Stream,
    shared: Arc<StreamShared>,
    jobs: Option<mpsc::Sender<WorkerJob>>,
    shutdown: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    device_name: String,
    sample_rate: u32,
    channels: u16,
    buffer_label: String,
    warning: Option<String>,
}

impl Drop for StreamSession {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        // Drop sender first so `recv_timeout` wakes immediately instead of waiting 50 ms.
        self.jobs.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn select_device(requested: Option<&str>) -> Result<(cpal::Device, String), String> {
    let host = cpal::default_host();
    if let Some(target) = requested {
        let devices = host.output_devices().map_err(|e| e.to_string())?;
        for device in devices {
            if let Ok(name) = device.name()
                && name == target
            {
                return Ok((device, name));
            }
        }
        return Err(format!("Output device \"{target}\" is unavailable"));
    }
    let device = host
        .default_output_device()
        .ok_or_else(|| "No default output device".to_string())?;
    let name = device.name().unwrap_or_else(|_| "Default output".into());
    Ok((device, name))
}

fn resolve_buffer_size(
    supported: &SupportedBufferSize,
    requested: Option<u32>,
) -> (BufferSize, String, Option<String>) {
    let Some(frames) = requested else {
        return (BufferSize::Default, "Auto".into(), None);
    };
    match supported {
        SupportedBufferSize::Range { min, max } if frames >= *min && frames <= *max => {
            (BufferSize::Fixed(frames), format!("{frames} fr"), None)
        }
        SupportedBufferSize::Range { min, max } => (
            BufferSize::Default,
            "Auto".into(),
            Some(format!(
                "Requested {frames} frames outside device range {min}–{max}; using Auto."
            )),
        ),
        SupportedBufferSize::Unknown => (
            BufferSize::Fixed(frames),
            format!("{frames} fr"),
            Some(format!(
                "Device did not report supported buffer sizes; attempting {frames} frames."
            )),
        ),
    }
}

fn open_session(
    config: &AudioConfig,
    initial_song: &Song,
    initial_mode: (bool, usize),
    plugin_bridge: Option<Arc<oxyloops_song::plugin::PluginRtBridge>>,
) -> Result<StreamSession, String> {
    let (device, device_name) = select_device(config.device.as_deref())?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let (buffer_size, mut buffer_label, mut warning) =
        resolve_buffer_size(supported.buffer_size(), config.buffer_frames);

    let mut cfg = supported.config();
    cfg.buffer_size = buffer_size;
    let shared = Arc::new(StreamShared {
        commands: CommandRing::default(),
        updates: Mailbox::default(),
        previews: Mailbox::default(),
        telemetry: Telemetry::default(),
    });
    let build = |cfg: &cpal::StreamConfig| match format {
        SampleFormat::F32 => build_stream::<f32>(
            &device,
            cfg,
            shared.clone(),
            initial_song.clone(),
            initial_mode,
            plugin_bridge.clone(),
        ),
        SampleFormat::I16 => build_stream::<i16>(
            &device,
            cfg,
            shared.clone(),
            initial_song.clone(),
            initial_mode,
            plugin_bridge.clone(),
        ),
        SampleFormat::U16 => build_stream::<u16>(
            &device,
            cfg,
            shared.clone(),
            initial_song.clone(),
            initial_mode,
            plugin_bridge.clone(),
        ),
        SampleFormat::I32 => build_stream::<i32>(
            &device,
            cfg,
            shared.clone(),
            initial_song.clone(),
            initial_mode,
            plugin_bridge.clone(),
        ),
        other => Err(cpal::BuildStreamError::BackendSpecific {
            err: cpal::BackendSpecificError {
                description: format!("Unsupported sample format: {other:?}"),
            },
        }),
    };

    let stream = match build(&cfg) {
        Ok(s) => s,
        Err(_) if !matches!(cfg.buffer_size, BufferSize::Default) => {
            cfg.buffer_size = BufferSize::Default;
            buffer_label = "Auto".into();
            warning = Some(format!(
                "Fixed buffer size {} rejected by backend; using Auto.",
                config.buffer_frames.unwrap_or(0)
            ));
            build(&cfg).map_err(|e| e.to_string())?
        }
        Err(e) => return Err(e.to_string()),
    };
    stream.play().map_err(|e| e.to_string())?;

    let (jobs, rx) = mpsc::channel::<WorkerJob>();
    let shutdown = Arc::new(AtomicBool::new(false));
    let worker_shutdown = shutdown.clone();
    let worker_shared = shared.clone();
    let mut preparer = UpdatePreparer::new(initial_song);
    let mut pending_song: Option<Song> = None;
    let mut pending_preview: Option<Option<Sample>> = None;
    let worker = std::thread::spawn(move || {
        let store = |job: WorkerJob,
                     pending_song: &mut Option<Song>,
                     pending_preview: &mut Option<Option<Sample>>| match job {
            WorkerJob::Song(song) => *pending_song = Some(*song),
            WorkerJob::Preview(sample) => *pending_preview = Some(sample),
        };
        while !worker_shutdown.load(Ordering::Relaxed) {
            if let Some(returned) = worker_shared.updates.reclaim_returned() {
                preparer.confirm(returned.applied_kinds);
                drop(returned);
            }
            if let Some(returned) = worker_shared.previews.reclaim_returned() {
                drop(returned);
            }
            if worker_shared.updates.is_empty()
                && let Some(song) = pending_song.take()
            {
                let prepared = Box::new(preparer.prepare(song));
                if let Err(unsent) = worker_shared.updates.try_post(prepared) {
                    pending_song = Some(unsent.song);
                }
            }
            if worker_shared.previews.is_empty()
                && let Some(sample) = pending_preview.take()
                && let Err(unsent) = worker_shared.previews.try_post(Box::new(sample))
            {
                pending_preview = Some(*unsent);
            }
            let busy = pending_song.is_some()
                || pending_preview.is_some()
                || !worker_shared.updates.is_empty()
                || !worker_shared.previews.is_empty();
            let timeout = Duration::from_millis(if busy { 4 } else { 50 });
            match rx.recv_timeout(timeout) {
                Ok(first) => {
                    store(first, &mut pending_song, &mut pending_preview);
                    for next in rx.try_iter() {
                        store(next, &mut pending_song, &mut pending_preview);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    Ok(StreamSession {
        _stream: stream,
        shared,
        jobs: Some(jobs),
        shutdown,
        worker: Some(worker),
        device_name,
        sample_rate: cfg.sample_rate.0,
        channels: cfg.channels,
        buffer_label,
        warning,
    })
}

const REC_RING_CAP: usize = 131_072;

/// Wait-free single-producer/single-consumer sample ring buffer for CPAL input capture.
/// Fixed backing storage is allocated once off the audio thread; the input callback performs
/// zero allocations and takes zero locks.
struct InputRing {
    samples: Box<[AtomicU32]>,
    write: AtomicUsize,
    read: AtomicUsize,
    dropped: AtomicU64,
    peak_bits: AtomicU32,
}

impl InputRing {
    fn new(cap: usize) -> Self {
        let samples: Vec<AtomicU32> = (0..cap).map(|_| AtomicU32::new(0)).collect();
        Self {
            samples: samples.into_boxed_slice(),
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            dropped: AtomicU64::new(0),
            peak_bits: AtomicU32::new(0),
        }
    }

    fn cap(&self) -> usize {
        self.samples.len()
    }

    fn push_slice(&self, data: &[f32]) {
        let cap = self.cap();
        if cap == 0 {
            return;
        }
        let mut w = self.write.load(Ordering::Relaxed);
        let r = self.read.load(Ordering::Acquire);
        let mut peak = 0f32;
        let mut dropped = 0u64;
        for &raw in data {
            let s = if raw.is_finite() {
                raw.clamp(-1., 1.)
            } else {
                0.
            };
            peak = peak.max(s.abs());
            if w.wrapping_sub(r) >= cap {
                dropped += 1;
            } else {
                self.samples[w % cap].store(s.to_bits(), Ordering::Relaxed);
                w = w.wrapping_add(1);
            }
        }
        self.write.store(w, Ordering::Release);
        if dropped > 0 {
            self.dropped.fetch_add(dropped, Ordering::Relaxed);
        }
        if peak > 0. {
            self.peak_bits.fetch_max(peak.to_bits(), Ordering::Relaxed);
        }
    }

    fn pop_into(&self, dst: &mut Vec<f32>, max_total: usize) -> usize {
        let cap = self.cap();
        if cap == 0 {
            return 0;
        }
        let mut r = self.read.load(Ordering::Relaxed);
        let w = self.write.load(Ordering::Acquire);
        let mut moved = 0usize;
        while r != w {
            if dst.len() < max_total {
                dst.push(f32::from_bits(
                    self.samples[r % cap].load(Ordering::Relaxed),
                ));
                moved += 1;
            }
            r = r.wrapping_add(1);
        }
        self.read.store(r, Ordering::Release);
        moved
    }

    fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak_bits.swap(0, Ordering::Relaxed))
    }

    fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Debug)]
pub struct RecordedTake {
    pub asset: oxyloops_song::AudioAsset,
    pub dropped_samples: u64,
}

fn finalize_recording(
    samples: Vec<f32>,
    rate: u32,
    channels: u16,
    dropped_samples: u64,
    name: String,
) -> Result<RecordedTake, String> {
    if samples.is_empty() || channels == 0 || rate == 0 {
        return Err("No audio was captured".into());
    }
    let ch = usize::from(channels);
    let max_samples = oxyloops_song::MAX_AUDIO_SECS * rate as usize * ch;
    let clamped_len = (samples.len().min(max_samples) / ch) * ch;
    if clamped_len == 0 {
        return Err("Captured audio was empty".into());
    }
    let pcm: Vec<i16> = samples[..clamped_len]
        .iter()
        .map(|&s| {
            let v = if s.is_finite() { s.clamp(-1., 1.) } else { 0. };
            (v * 32767.).round() as i16
        })
        .collect();
    let asset = oxyloops_song::AudioAsset::from_pcm_i16(0, name, rate, channels, pcm)?;
    Ok(RecordedTake {
        asset,
        dropped_samples,
    })
}

fn select_input_device(requested: Option<&str>) -> Result<(cpal::Device, String), String> {
    let host = cpal::default_host();
    if let Some(target) = requested {
        let devices = host.input_devices().map_err(|e| e.to_string())?;
        for device in devices {
            if let Ok(name) = device.name()
                && name == target
            {
                return Ok((device, name));
            }
        }
        return Err(format!("Input device \"{target}\" is unavailable"));
    }
    let device = host
        .default_input_device()
        .ok_or_else(|| "No default input device".to_string())?;
    let name = device.name().unwrap_or_else(|_| "Default input".into());
    Ok((device, name))
}

fn build_input_stream<T: SizedSample + 'static>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    ring: Arc<InputRing>,
    to_f32: fn(T) -> f32,
) -> Result<Stream, cpal::BuildStreamError> {
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let mut stack = [0f32; 256];
            for chunk in data.chunks(stack.len()) {
                for (dst, &s) in stack.iter_mut().zip(chunk) {
                    *dst = to_f32(s);
                }
                ring.push_slice(&stack[..chunk.len()]);
            }
        },
        |_| {},
        None,
    )
}

struct InputSession {
    _stream: Stream,
    ring: Arc<InputRing>,
    shutdown: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<Vec<f32>>>,
    rate: u32,
    channels: u16,
}

impl InputSession {
    fn open(requested: Option<&str>) -> Result<Self, String> {
        let (device, _name) = select_input_device(requested)?;
        let supported = device.default_input_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let mut cfg = supported.config();
        let channels = cfg.channels.clamp(1, 2);
        cfg.channels = channels;
        let rate = cfg.sample_rate.0.clamp(8_000, 96_000);
        let ring = Arc::new(InputRing::new(REC_RING_CAP));
        let stream = match format {
            SampleFormat::F32 => build_input_stream::<f32>(&device, &cfg, ring.clone(), |s| s),
            SampleFormat::I16 => {
                build_input_stream::<i16>(&device, &cfg, ring.clone(), |s| f32::from(s) / 32768.)
            }
            SampleFormat::U16 => build_input_stream::<u16>(&device, &cfg, ring.clone(), |s| {
                (f32::from(s) - 32768.) / 32768.
            }),
            SampleFormat::I32 => build_input_stream::<i32>(&device, &cfg, ring.clone(), |s| {
                (s as f64 / 2_147_483_648.) as f32
            }),
            other => {
                return Err(format!("Unsupported input sample format: {other:?}"));
            }
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let w_shutdown = shutdown.clone();
        let w_ring = ring.clone();
        let max_total = oxyloops_song::MAX_AUDIO_SECS * rate as usize * usize::from(channels);
        let worker = std::thread::spawn(move || {
            let mut captured = Vec::new();
            while !w_shutdown.load(Ordering::Relaxed) {
                if w_ring.pop_into(&mut captured, max_total) == 0 {
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
            w_ring.pop_into(&mut captured, max_total);
            captured
        });
        Ok(Self {
            _stream: stream,
            ring,
            shutdown,
            worker: Some(worker),
            rate,
            channels,
        })
    }

    fn finish(mut self, name: String) -> Result<RecordedTake, String> {
        self.shutdown.store(true, Ordering::Relaxed);
        let samples = self
            .worker
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        finalize_recording(samples, self.rate, self.channels, self.ring.dropped(), name)
    }
}

pub struct Audio {
    session: Option<StreamSession>,
    input: Option<InputSession>,
    config: AudioConfig,
    plugin_bridge: Option<Arc<oxyloops_song::plugin::PluginRtBridge>>,
}

impl Audio {
    pub fn list_devices() -> Vec<DeviceInfo> {
        let host = cpal::default_host();
        let default_name = host.default_output_device().and_then(|d| d.name().ok());
        let Ok(devices) = host.output_devices() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for device in devices {
            if let Ok(name) = device.name() {
                let is_default = default_name.as_deref() == Some(name.as_str());
                out.push(DeviceInfo { name, is_default });
            }
        }
        out
    }

    pub fn list_input_devices() -> Vec<DeviceInfo> {
        let host = cpal::default_host();
        let default_name = host.default_input_device().and_then(|d| d.name().ok());
        let Ok(devices) = host.input_devices() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for device in devices {
            if let Ok(name) = device.name() {
                let is_default = default_name.as_deref() == Some(name.as_str());
                out.push(DeviceInfo { name, is_default });
            }
        }
        out
    }

    #[cfg(test)]
    pub fn new(enabled: bool, initial_song: &Song) -> Self {
        Self::new_with_bridge(enabled, initial_song, None)
    }

    pub fn new_with_bridge(
        enabled: bool,
        initial_song: &Song,
        plugin_bridge: Option<Arc<oxyloops_song::plugin::PluginRtBridge>>,
    ) -> Self {
        let config = AudioConfig::default();
        let session = enabled
            .then(|| open_session(&config, initial_song, (false, 0), plugin_bridge.clone()).ok())
            .flatten();
        Self {
            session,
            input: None,
            config,
            plugin_bridge,
        }
    }

    pub fn reconnect(
        &mut self,
        config: AudioConfig,
        song: &Song,
        bank: Option<usize>,
    ) -> Result<(), String> {
        let old = self.session.take();
        drop(old);
        let mode = (bank.is_some(), bank.unwrap_or(0));
        let session = open_session(&config, song, mode, self.plugin_bridge.clone())?;
        self.config = config;
        self.session = Some(session);
        Ok(())
    }

    pub fn connected(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| !s.shared.telemetry.stream_error.load(Ordering::Relaxed))
    }

    pub fn stats(&self) -> AudioStats {
        let Some(s) = &self.session else {
            return AudioStats::default();
        };
        let t = &s.shared.telemetry;
        AudioStats {
            connected: !t.stream_error.load(Ordering::Relaxed),
            device_name: s.device_name.clone(),
            sample_rate: s.sample_rate,
            channels: s.channels,
            buffer_label: s.buffer_label.clone(),
            cpu_percent: t.cpu_permille.load(Ordering::Relaxed) as f32 * 0.1,
            xruns: t.xruns.load(Ordering::Relaxed),
            callbacks: t.callbacks.load(Ordering::Relaxed),
            warning: s.warning.clone(),
        }
    }

    pub fn reset_xruns(&self) {
        if let Some(s) = &self.session {
            s.shared.telemetry.xruns.store(0, Ordering::Relaxed);
        }
    }

    fn send(&self, cmd: Command) {
        if let Some(s) = &self.session {
            let _ = s.shared.commands.push(cmd);
        }
    }

    pub fn refresh(&self, song: &Song, pattern_index: Option<usize>) {
        if let Some(s) = &self.session
            && let Some(jobs) = &s.jobs
        {
            let _ = jobs.send(WorkerJob::Song(Box::new(song.clone())));
            self.set_mode(pattern_index.is_some(), pattern_index.unwrap_or(0));
        }
    }

    pub fn set_mode(&self, pattern_mode: bool, pattern_index: usize) {
        self.send(Command::SetMode {
            pattern_mode,
            pattern_index: pattern_index.min(MAX_PATTERNS - 1) as u8,
        });
    }

    pub fn audition(&self, song: &Song, lane: usize, pitch: u8) {
        if let Some(s) = &self.session
            && let Some(jobs) = &s.jobs
        {
            let _ = jobs.send(WorkerJob::Song(Box::new(song.clone())));
            self.send(Command::LiveNoteOn {
                lane: lane.min(MAX_CHANNELS - 1) as u8,
                pitch: pitch.min(oxyloops_song::MAX_PITCH),
                velocity: 100,
                dry: true,
            });
        }
    }

    pub fn audition_live(&self, lane: usize, pitch: u8, velocity: u8) {
        self.send(Command::AuditionNote {
            lane: lane.min(MAX_CHANNELS - 1) as u8,
            pitch: pitch.min(oxyloops_song::MAX_PITCH),
            velocity: velocity.min(100),
        });
    }

    pub fn audition_sample(&self, sample: Sample) {
        if let Some(s) = &self.session
            && let Some(jobs) = &s.jobs
        {
            let _ = jobs.send(WorkerJob::Preview(Some(sample)));
        }
    }

    pub fn live_note_on(&self, lane: usize, pitch: u8, velocity: u8) {
        self.send(Command::LiveNoteOn {
            lane: lane.min(MAX_CHANNELS - 1) as u8,
            pitch: pitch.min(oxyloops_song::MAX_PITCH),
            velocity: velocity.min(100),
            dry: false,
        });
    }

    pub fn live_note_off(&self, lane: usize, pitch: u8) {
        self.send(Command::LiveNoteOff {
            lane: lane.min(MAX_CHANNELS - 1) as u8,
            pitch: pitch.min(oxyloops_song::MAX_PITCH),
        });
    }

    pub fn release_live_notes(&self) {
        self.send(Command::ReleaseAllLive);
    }

    pub fn toggle(&self) {
        let playing = self.status().0;
        self.send(Command::SetPlaying(!playing));
    }

    pub fn status(&self) -> (bool, f32) {
        let Some(s) = &self.session else {
            return (false, 0.);
        };
        let t = &s.shared.telemetry;
        let running = t.playing.load(Ordering::Relaxed) && self.connected();
        let len = t.loop_frames.load(Ordering::Relaxed).max(1) as f64;
        let cursor = t.cursor_frames.load(Ordering::Relaxed) as f64;
        (running, (cursor / len).clamp(0., 0.999_999) as f32)
    }

    pub fn levels(&self) -> Levels {
        let Some(s) = &self.session else {
            return ZERO_LEVELS;
        };
        s.shared.telemetry.take_meters()
    }

    pub fn preview_phase(&self) -> Option<f32> {
        let s = self.session.as_ref()?;
        let t = &s.shared.telemetry;
        t.preview_active
            .load(Ordering::Relaxed)
            .then(|| f32::from_bits(t.preview_phase_bits.load(Ordering::Relaxed)))
    }

    pub fn seek(&self, phase: f32) {
        self.send(Command::SeekPhase(phase));
    }

    pub fn stop(&self) {
        self.send(Command::Stop);
        self.send(Command::StopDryPreview);
        if let Some(s) = &self.session
            && let Some(jobs) = &s.jobs
        {
            let _ = jobs.send(WorkerJob::Preview(None));
        }
    }

    pub fn set_metronome(&self, on: bool) {
        self.send(Command::SetMetronome(on));
    }

    pub fn start_recording(&mut self, device: Option<&str>) -> Result<(), String> {
        if self.input.is_some() {
            return Ok(());
        }
        let session = InputSession::open(device)?;
        self.input = Some(session);
        Ok(())
    }

    pub fn stop_recording(&mut self, name: String) -> Option<Result<RecordedTake, String>> {
        self.input.take().map(|session| session.finish(name))
    }

    pub fn is_recording_audio(&self) -> bool {
        self.input.is_some()
    }

    pub fn input_peak(&self) -> f32 {
        self.input.as_ref().map_or(0., |s| s.ring.take_peak())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_ring_wraps_and_rejects_when_full() {
        let ring = CommandRing::default();
        assert_eq!(ring.pop(), None);
        for i in 0..RING_CAP {
            assert!(ring.push(Command::SetPlaying(i % 2 == 0)));
        }
        assert!(!ring.push(Command::Stop));
        for i in 0..RING_CAP {
            assert_eq!(ring.pop(), Some(Command::SetPlaying(i % 2 == 0)));
        }
        assert_eq!(ring.pop(), None);
        assert!(ring.push(Command::Stop));
        assert_eq!(ring.pop(), Some(Command::Stop));
    }

    #[test]
    fn mailbox_swap_and_reclaim() {
        let box_ = Mailbox::<u32>::default();
        assert!(box_.is_empty());
        assert!(box_.reclaim_returned().is_none());
        assert!(!box_.try_consume(|_| {}));

        assert!(box_.try_post(Box::new(11)).is_ok());
        assert!(!box_.is_empty());
        assert!(box_.try_post(Box::new(22)).is_err());
        assert!(box_.reclaim_returned().is_none());

        let mut seen = 0;
        assert!(box_.try_consume(|v| {
            seen = *v;
            *v = 99;
        }));
        assert_eq!(seen, 11);
        assert!(!box_.try_consume(|_| {}));
        assert!(box_.try_post(Box::new(33)).is_err());

        let returned = box_.reclaim_returned().unwrap();
        assert_eq!(*returned, 99);
        assert!(box_.is_empty());
        assert!(box_.try_post(Box::new(44)).is_ok());
    }

    #[test]
    fn input_ring_wraps_counts_overflow_and_finalizes_asset() {
        let ring = InputRing::new(4);
        ring.push_slice(&[0.25, -0.5, 0.75, 0.1, 0.99]);
        assert_eq!(ring.dropped(), 1);
        assert!((ring.take_peak() - 0.99).abs() < 1e-5);
        assert_eq!(ring.take_peak(), 0.);
        let mut out = Vec::new();
        assert_eq!(ring.pop_into(&mut out, 16), 4);
        assert_eq!(out, vec![0.25, -0.5, 0.75, 0.1]);

        let take = finalize_recording(out, 48_000, 2, 1, "Take 1".into()).unwrap();
        assert_eq!(take.dropped_samples, 1);
        assert_eq!(take.asset.frames(), 2);
        assert_eq!(take.asset.channels, 2);
        assert!(finalize_recording(Vec::new(), 48_000, 2, 0, "Empty".into()).is_err());
    }

    #[test]
    fn renderer_handles_48k_44k_96k_mono_and_stereo() {
        let mut song = Song::default();
        song.channels[0].sample =
            Some(Sample::from_wav("tone.wav".into(), &oxyloops_engine::wav(&[0.5; 2048])).unwrap());
        let ch_id = song.channels[0].id;
        song.patterns[0].notes_mut(ch_id).push(oxyloops_song::Note {
            tick: 0,
            pitch: oxyloops_song::ROOT_PITCH,
            length: oxyloops_song::TICKS_PER_STEP as u32,
            velocity: 100,
            pan: 0,
            slide: false,
        });
        for (rate, channels) in [(48_000, 2), (48_000, 1), (44_100, 2), (96_000, 2)] {
            let mut engine = LiveEngine::new(song.clone());
            engine.apply_command(Command::SetPlaying(true));
            let mut renderer = StreamRenderer::new(engine, rate);
            let mut out = vec![0f32; 512 * channels];
            let report = renderer.fill(&mut out, channels);
            assert!(out.iter().any(|s| s.abs() > 0.05), "{rate}Hz {channels}ch");
            assert!(out.iter().all(|s| s.is_finite()));
            assert!(report.playing);
            assert!(report.cursor > 0);
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires a configured audio output"]
fn device_smoke_test() {
    let mut song = Song::default();
    let ch_id = song.channels[0].id;
    song.patterns[0].notes_mut(ch_id).push(oxyloops_song::Note {
        tick: 0,
        pitch: oxyloops_song::ROOT_PITCH,
        length: oxyloops_song::TICKS_PER_STEP as u32,
        velocity: 80,
        pan: 0,
        slide: false,
    });
    let output = Audio::new(true, &song);
    assert!(output.connected(), "No supported device");
    output.toggle();
    let deadline = Instant::now() + Duration::from_secs(3);
    while output.stats().callbacks == 0 || output.status().1 == 0. {
        assert!(Instant::now() < deadline, "No callback progress");
        std::thread::sleep(Duration::from_millis(5));
    }
    output.stop();
    let deadline = Instant::now() + Duration::from_secs(2);
    while output.status().0 {
        assert!(Instant::now() < deadline, "Transport did not stop");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(output.status(), (false, 0.));
}
