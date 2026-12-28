use cpal::{
    FromSample, SampleFormat, SizedSample, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use oxyloops_engine::RATE;
use oxyloops_song::Song;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Default)]
struct Transport {
    samples: Vec<f32>,
    cursor: f64,
    running: bool,
    preview: Vec<f32>,
    preview_position: f64,
}
impl Transport {
    fn replace(&mut self, samples: Vec<f32>) -> Vec<f32> {
        let phase = self.phase();
        self.cursor = phase * (samples.len() / 2) as f64;
        std::mem::replace(&mut self.samples, samples)
    }
    fn phase(&self) -> f64 {
        self.cursor / (self.samples.len() / 2).max(1) as f64
    }
    fn fill<T: SizedSample + FromSample<f32>>(
        &mut self,
        out: &mut [T],
        channels: usize,
        ratio: f64,
    ) {
        let len = self.samples.len() / 2;
        if !self.running || len == 0 {
            for frame in out.chunks_exact_mut(channels) {
                let sample = self
                    .preview
                    .get(self.preview_position as usize)
                    .copied()
                    .unwrap_or_default();
                frame.fill(T::from_sample(sample * 0.55));
                self.preview_position += ratio;
            }
            return;
        }
        for frame in out.chunks_exact_mut(channels) {
            let i = self.cursor as usize;
            let j = (i + 1) % len;
            let frac = self.cursor.fract() as f32;
            let sample = |ch: usize| {
                self.samples[2 * i + ch] * (1. - frac) + self.samples[2 * j + ch] * frac
            };
            if channels == 1 {
                frame[0] = T::from_sample((sample(0) + sample(1)) * 0.5)
            } else {
                frame[0] = T::from_sample(sample(0));
                frame[1] = T::from_sample(sample(1));
                frame[2..].fill(T::EQUILIBRIUM);
            }
            self.cursor = (self.cursor + ratio) % len as f64;
        }
    }
}

type Shared = Arc<Mutex<Transport>>;
fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    state: Shared,
    error: Arc<AtomicBool>,
) -> Result<Stream, cpal::BuildStreamError> {
    let channels = config.channels as usize;
    let ratio = RATE as f64 / config.sample_rate.0 as f64;
    device.build_output_stream(
        config,
        move |out: &mut [T], _| {
            // No blocking, allocation, synthesis or buffer destruction on this thread.
            if let Ok(mut s) = state.try_lock() {
                s.fill(out, channels, ratio)
            } else {
                out.fill(T::EQUILIBRIUM)
            }
        },
        move |_| error.store(true, Ordering::Relaxed),
        None,
    )
}

fn connect(state: Shared, error: Arc<AtomicBool>) -> Option<Stream> {
    let device = cpal::default_host().default_output_device()?;
    let supported = device.default_output_config().ok()?;
    let cfg = supported.config();
    let out = match supported.sample_format() {
        SampleFormat::F32 => stream::<f32>(&device, &cfg, state, error),
        SampleFormat::I16 => stream::<i16>(&device, &cfg, state, error),
        SampleFormat::U16 => stream::<u16>(&device, &cfg, state, error),
        SampleFormat::I32 => stream::<i32>(&device, &cfg, state, error),
        _ => return None,
    }
    .ok()?;
    out.play().ok()?;
    Some(out)
}

pub struct Audio {
    device: Option<Stream>,
    failed: Arc<AtomicBool>,
    state: Shared,
    jobs: mpsc::Sender<(Song, Option<usize>)>,
}
impl Audio {
    pub fn new(enabled: bool) -> Self {
        let state = Shared::default();
        let failed = Arc::new(AtomicBool::new(false));
        let device = if enabled {
            connect(state.clone(), failed.clone())
        } else {
            None
        };
        let (jobs, rx) = mpsc::channel::<(Song, Option<usize>)>();
        let shared = state.clone();
        std::thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                let (song, bank) = rx.try_iter().last().unwrap_or(job);
                let samples = song.render(bank);
                let old = shared.lock().unwrap().replace(samples);
                drop(old);
            }
        });
        Self {
            device,
            failed,
            state,
            jobs,
        }
    }
    pub fn connected(&self) -> bool {
        self.device.is_some() && !self.failed.load(Ordering::Relaxed)
    }
    pub fn refresh(&self, song: &Song, bank: Option<usize>) {
        if self.connected() {
            let _ = self.jobs.send((song.clone(), bank));
        }
    }
    pub fn audition(&self, song: &Song, lane: usize, pitch: u8) {
        if self.connected() && !self.status().0 {
            let preview = song.preview(lane, pitch);
            let mut state = self.state.lock().unwrap();
            state.preview_position = 0.;
            let old = std::mem::replace(&mut state.preview, preview);
            drop(state);
            drop(old);
        }
    }
    pub fn toggle(&self) {
        if self.connected() {
            let mut state = self.state.lock().unwrap();
            state.running = !state.running;
            state.preview_position = state.preview.len() as f64;
        }
    }
    pub fn status(&self) -> (bool, f32) {
        let s = self.state.lock().unwrap();
        (s.running && self.connected(), s.phase() as f32)
    }
    pub fn seek(&self, phase: f32) {
        let mut s = self.state.lock().unwrap();
        s.cursor = f64::from(phase.clamp(0., 0.999999)) * (s.samples.len() / 2) as f64;
    }
    pub fn stop(&self) {
        let mut s = self.state.lock().unwrap();
        s.running = false;
        s.preview_position = s.preview.len() as f64;
        s.cursor = 0.;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_conversion_and_loop() {
        let mut s = Transport {
            samples: vec![1., -1., 0., 0.],
            running: true,
            cursor: 0.,
            ..Default::default()
        };
        let mut out = [0f32; 10];
        s.fill(&mut out, 2, 0.5);
        assert_eq!(out, [1., -1., 0.5, -0.5, 0., 0., 0.5, -0.5, 1., -1.]);
        s.replace(vec![0.; 8]);
        assert_eq!(s.cursor, 1.);
        s.running = false;
        s.fill(&mut out, 1, 1.);
        assert_eq!(out, [0.; 10]);
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires a configured audio output"]
fn device_smoke_test() {
    use std::time::{Duration, Instant};
    let output = Audio::new(true);
    assert!(output.connected(), "No supported device");
    output.refresh(&Song::default(), None);
    output.toggle();
    let deadline = Instant::now() + Duration::from_secs(3);
    while output.status().1 == 0. {
        assert!(Instant::now() < deadline, "No callback progress");
        std::thread::sleep(Duration::from_millis(5));
    }
    output.stop();
    assert_eq!(output.status(), (false, 0.));
}
