//! Pitch-independent stereo-linked WSOLA time-stretching and Catmull-Rom pitch resampling.
//!
//! Reference:
//! - Verhelst & Roelands (1993), *An Overlap-Add Technique Based on Waveform Similarity
//!   (WSOLA) for High Quality Time-Scale Modification of Speech*,
//!   Proc. IEEE ICASSP, Vol. II, pp. 554–557.

use crate::{AudioAsset, AudioClip, MAX_AUDIO_SECS, fader_to_gain};
use oxyloops_engine::RATE;
use serde::{Deserialize, Serialize};
use std::{f64::consts::TAU, sync::Arc};

pub const MIN_STRETCH_RATIO: f32 = 0.25;
pub const MAX_STRETCH_RATIO: f32 = 4.0;
pub const MAX_PITCH_SEMITONES: i8 = 24;

const WIN: usize = 1024;
const HOP_S: usize = 512;
const SEARCH: isize = 256;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StretchMode {
    #[default]
    Off,
    Stretch,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StretchedAudio {
    pub frames: Vec<[f32; 2]>,
}

fn asset_to_48k_stereo(asset: &AudioAsset) -> Vec<[f32; 2]> {
    let src_frames = asset.frames();
    if src_frames == 0 {
        return Vec::new();
    }
    let ratio = f64::from(asset.rate) / RATE as f64;
    if (ratio - 1.0).abs() < 1e-9 {
        return (0..src_frames)
            .map(|i| asset.sample_at_pos(i as f64))
            .collect();
    }
    let out_len = ((src_frames as f64 / ratio).round() as usize).clamp(1, MAX_AUDIO_SECS * RATE);
    (0..out_len)
        .map(|i| asset.sample_at_pos(i as f64 * ratio))
        .collect()
}

fn hann_window() -> [f32; WIN] {
    let mut w = [0f32; WIN];
    for (i, dst) in w.iter_mut().enumerate() {
        *dst = (0.5 * (1.0 - (TAU * i as f64 / WIN as f64).cos())) as f32;
    }
    w
}

#[inline]
fn mono(frame: [f32; 2]) -> f32 {
    0.5 * (frame[0] + frame[1])
}

fn wsola_stereo(src: &[[f32; 2]], ratio: f64) -> Vec<[f32; 2]> {
    let max_out = MAX_AUDIO_SECS * RATE;
    if src.is_empty() {
        return Vec::new();
    }
    let target_len = ((src.len() as f64 * ratio).round() as usize).clamp(1, max_out);
    if (ratio - 1.0).abs() < 1e-4 || src.len() <= WIN + HOP_S {
        let mut out = vec![[0f32; 2]; target_len];
        let copy = target_len.min(src.len());
        out[..copy].copy_from_slice(&src[..copy]);
        return out;
    }

    let win = hann_window();
    let mut out = vec![[0f32; 2]; target_len + WIN];
    let mut weight = vec![0f32; target_len + WIN];

    // Copy initial frame directly.
    for i in 0..WIN.min(src.len()) {
        out[i][0] += src[i][0] * win[i];
        out[i][1] += src[i][1] * win[i];
        weight[i] += win[i];
    }

    let max_start = src.len() - WIN;
    let mut prev_src: isize = 0;
    let mut out_pos = HOP_S;
    while out_pos < target_len {
        let expected = ((out_pos as f64 / ratio).round() as isize).clamp(0, max_start as isize);
        let ref_start = (prev_src + HOP_S as isize).clamp(0, max_start as isize) as usize;
        let lo = (expected - SEARCH).max(0) as usize;
        let hi = (expected + SEARCH).min(max_start as isize) as usize;

        let score_at = |cand: usize| -> f32 {
            let mut dot = 0f32;
            let mut ea = 0f32;
            let mut eb = 0f32;
            // Use stride 4 during correlation scoring for fast live preparer turnaround.
            let mut k = 0;
            while k < HOP_S {
                let a = mono(src[ref_start + k]);
                let b = mono(src[cand + k]);
                dot += a * b;
                ea += a * a;
                eb += b * b;
                k += 4;
            }
            let denom = (ea * eb).sqrt();
            if denom < 1e-8 {
                if cand == expected as usize { 0. } else { -1. }
            } else {
                dot / denom
            }
        };

        // Coarse pass (stride 2) over [-SEARCH, +SEARCH].
        let mut best_cand = expected as usize;
        let mut best_score = score_at(best_cand);
        let mut c = lo;
        while c <= hi {
            let s = score_at(c);
            if s > best_score {
                best_score = s;
                best_cand = c;
            }
            c += 2;
        }
        // Fine pass (+/- 2) around best coarse offset.
        let fine_lo = best_cand.saturating_sub(2).max(lo);
        let fine_hi = (best_cand + 2).min(hi);
        for cand in fine_lo..=fine_hi {
            let s = score_at(cand);
            if s > best_score {
                best_score = s;
                best_cand = cand;
            }
        }

        for i in 0..WIN {
            let w = win[i];
            out[out_pos + i][0] += src[best_cand + i][0] * w;
            out[out_pos + i][1] += src[best_cand + i][1] * w;
            weight[out_pos + i] += w;
        }

        prev_src = best_cand as isize;
        out_pos += HOP_S;
    }

    out.truncate(target_len);
    for (dst, &w) in out.iter_mut().zip(&weight[..target_len]) {
        if w > 1e-5 {
            let inv = 1.0 / w;
            dst[0] *= inv;
            dst[1] *= inv;
        }
    }
    out
}

#[inline]
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2. * p1)
        + (-p0 + p2) * t
        + (2. * p0 - 5. * p1 + 4. * p2 - p3) * t2
        + (-p0 + 3. * p1 - 3. * p2 + p3) * t3)
}

fn resample_catmull(src: &[[f32; 2]], factor: f64, out_len: usize) -> Vec<[f32; 2]> {
    if src.is_empty() || out_len == 0 {
        return Vec::new();
    }
    let last = src.len() - 1;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = (i as f64 * factor).clamp(0., last as f64);
        let i1 = pos as usize;
        let t = pos.fract() as f32;
        let i0 = i1.saturating_sub(1);
        let i2 = (i1 + 1).min(last);
        let i3 = (i1 + 2).min(last);
        out.push([
            catmull_rom(src[i0][0], src[i1][0], src[i2][0], src[i3][0], t).clamp(-1.5, 1.5),
            catmull_rom(src[i0][1], src[i1][1], src[i2][1], src[i3][1], t).clamp(-1.5, 1.5),
        ]);
    }
    out
}

/// Time-stretch and pitch-shift an `AudioAsset` independently at 48 kHz stereo.
pub fn stretch_asset(
    asset: &AudioAsset,
    stretch_ratio: f32,
    pitch_semitones: i8,
) -> Arc<StretchedAudio> {
    let src_48k = asset_to_48k_stereo(asset);
    let ratio = if stretch_ratio.is_finite() {
        f64::from(stretch_ratio.clamp(MIN_STRETCH_RATIO, MAX_STRETCH_RATIO))
    } else {
        1.0
    };
    let pitch = pitch_semitones.clamp(-MAX_PITCH_SEMITONES, MAX_PITCH_SEMITONES);
    if (ratio - 1.0).abs() < 1e-4 && pitch == 0 {
        return Arc::new(StretchedAudio { frames: src_48k });
    }
    let final_len =
        ((src_48k.len() as f64 * ratio).round() as usize).clamp(1, MAX_AUDIO_SECS * RATE);
    if pitch == 0 {
        return Arc::new(StretchedAudio {
            frames: wsola_stereo(&src_48k, ratio),
        });
    }
    let pitch_factor = 2f64.powf(f64::from(pitch) / 12.0);
    let wsola_ratio = (ratio * pitch_factor).clamp(0.125, 8.0);
    let stretched = wsola_stereo(&src_48k, wsola_ratio);
    let shifted = resample_catmull(&stretched, pitch_factor, final_len);
    Arc::new(StretchedAudio { frames: shifted })
}

pub(crate) fn audio_clip_frame_stretched(
    stretched: &StretchedAudio,
    clip: &AudioClip,
    asset_rate: u32,
    rel_frame: usize,
    total_frames: usize,
) -> [f32; 2] {
    let ratio = if clip.stretch_ratio.is_finite() {
        f64::from(
            clip.stretch_ratio
                .clamp(MIN_STRETCH_RATIO, MAX_STRETCH_RATIO),
        )
    } else {
        1.0
    };
    let base_offset_48k =
        (clip.offset_frames as f64 * (RATE as f64 / f64::from(asset_rate.max(1))) * ratio).round()
            as usize;
    let idx = base_offset_48k + rel_frame;
    let Some(&raw) = stretched.frames.get(idx) else {
        return [0.; 2];
    };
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
    [raw[0] * g, raw[1] * g]
}
