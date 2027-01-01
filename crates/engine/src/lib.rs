//! One-bar percussion engine. All times here are in frames or seconds.
use std::f32::consts::TAU;
pub const RATE: usize = 48000;
pub const STEPS: usize = 16;
pub const VOICES: usize = 6;

#[derive(Clone, Copy)]
pub struct Track {
    pub steps: [u8; STEPS],
    pub level: u8,
    pub tune: i8,
    pub decay: u8,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            steps: [0; STEPS],
            level: 80,
            tune: 0,
            decay: 50,
        }
    }
}

pub fn frames(bpm: u16) -> usize {
    let bpm = usize::from(bpm.clamp(40, 240));
    (RATE * 240 + bpm / 2) / bpm
}

// Round absolute positions to avoid accumulating step duration errors.
pub fn onset(length: usize, step: usize, swing: u8) -> usize {
    let delayed = step % 2 * usize::from(swing.min(75));
    (length * (100 * step + delayed) + 800) / 1600
}

/// Stateful per-sample percussion synthesizer for zero-allocation rendering.
#[derive(Clone, Debug)]
pub struct DrumVoice {
    voice: usize,
    pitch: f32,
    len: usize,
    frame: usize,
    seed: u32,
    previous: f32,
    phase: f32,
}

impl DrumVoice {
    pub fn new(voice: usize, tune: i8, decay: u8) -> Self {
        let voice = voice.min(VOICES - 1);
        let pitch = 2f32.powf(tune.clamp(-12, 12) as f32 / 12.);
        let duration = [0.44, 0.25, 0.075, 0.42, 0.28, 0.38][voice]
            * (0.3 + decay.clamp(1, 100) as f32 * 0.014);
        let len = (duration * RATE as f32) as usize;
        Self {
            voice,
            pitch,
            len,
            frame: 0,
            seed: 731 + voice as u32,
            previous: 0.,
            phase: 0.,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn next_sample(&mut self) -> Option<f32> {
        if self.frame >= self.len {
            return None;
        }
        let i = self.frame;
        self.frame += 1;
        let t = i as f32 / RATE as f32;
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = (self.seed as i32) as f32 / 2147483648.;
        let high = (noise - self.previous) * 0.5;
        self.previous = noise;
        let x = TAU * self.pitch * t;
        let sample = match self.voice {
            0 | 5 => {
                let base = if self.voice == 0 { 49. } else { 108. };
                self.phase += TAU * self.pitch * (base + 145. * (-85. * t).exp()) / RATE as f32;
                0.84 * self.phase.sin() + 0.16 * high * (-260. * t).exp()
            }
            1 => 0.65 * noise + 0.35 * (188. * x).sin() * (-18. * t).exp(),
            2 | 3 => {
                0.52 * high + 0.09 * ((5321. * x).sin() + (7013. * x).sin() + (8911. * x).sin())
            }
            _ => {
                let burst = (t.min(0.036) / 0.012).floor() * 0.012;
                high * (0.55 + 0.45 * (-240. * (t - burst)).exp()) * (0.8 + 0.2 * (900. * x).cos())
            }
        };
        let tail = 1. - i as f32 / self.len as f32;
        Some(sample * tail.powi(3) * (t * 3000.).min(1.))
    }
}

/// Voice order is kick, snare, closed hat, open hat, clap and low tom.
pub fn hit(voice: usize, tune: i8, decay: u8) -> Vec<f32> {
    let mut drum = DrumVoice::new(voice, tune, decay);
    let mut out = Vec::with_capacity(drum.len());
    while let Some(sample) = drum.next_sample() {
        out.push(sample);
    }
    out
}

pub fn render(bpm: u16, swing: u8, tracks: &[Track; VOICES]) -> Vec<f32> {
    let len = frames(bpm);
    let mut mix = vec![0f32; len];
    for (voice, track) in tracks.iter().enumerate() {
        if track.level == 0 || track.steps == [0; STEPS] {
            continue;
        }
        let samples = hit(voice, track.tune, track.decay);
        for (step, &v) in track.steps.iter().enumerate() {
            if v == 0 {
                continue;
            }
            let gain = f32::from(v.min(100)) * f32::from(track.level.min(100)) / 10000.;
            let start = onset(len, step, swing);
            // Fold a tail into the next iteration, including at the bar seam.
            for (i, sample) in samples.iter().enumerate() {
                mix[(start + i) % len] += sample * gain;
            }
        }
    }
    for sample in &mut mix {
        *sample /= 1. + sample.abs();
    }
    mix
}

pub fn wav(samples: &[f32]) -> Vec<u8> {
    pcm(samples, 1)
}

/// Interleaved left and right samples, one pair per frame.
pub fn stereo_wav(samples: &[f32]) -> Vec<u8> {
    assert!(samples.len().is_multiple_of(2));
    pcm(samples, 2)
}

fn pcm(samples: &[f32], channels: u32) -> Vec<u8> {
    let bytes = u32::try_from(samples.len() * 2).expect("bounded project fits in RIFF");
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend(b"RIFF");
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt ");
    for n in [
        16,
        (channels << 16) | 1,
        RATE as u32,
        2 * channels * RATE as u32,
        0x00100000 | (channels * 2),
    ] {
        out.extend(n.to_le_bytes());
    }
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    for &s in samples {
        out.extend(((s * 32767.).round() as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timing() {
        assert_eq!(frames(120), 96000);
        assert_eq!(onset(96000, 1, 50), 9000);
        assert_eq!(onset(96000, 2, 50), 12000);
        assert_eq!(onset(frames(137), 16, 75), frames(137));
    }
    #[test]
    fn silence_and_wrap() {
        let mut tracks = [Track::default(); VOICES];
        assert!(render(120, 0, &tracks).iter().all(|&s| s == 0.));
        tracks[0].steps[15] = 100;
        let bar = render(120, 0, &tracks);
        assert!(bar[0..120].iter().any(|s| s.abs() > 0.01));
        assert!(bar[30000..90000].iter().all(|&s| s == 0.));
        tracks[0].level = 0;
        assert!(render(120, 0, &tracks).iter().all(|&s| s == 0.));
    }
    #[test]
    fn full_mix() {
        let t = Track {
            steps: [100; 16],
            level: 100,
            decay: 100,
            tune: 12,
        };
        let bar = render(240, 75, &[t; VOICES]);
        assert!(bar.iter().all(|s| s.abs() < 1.));
        let data = wav(&bar);
        assert_eq!(data.len(), 96044);
        assert_eq!(&data[40..44], &96000u32.to_le_bytes());
        assert_eq!(data, wav(&render(240, 75, &[t; VOICES])));
    }
}
