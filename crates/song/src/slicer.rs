//! Transient onset detection and beat slicing for sampler channels.
//!
//! Reference:
//! - Bello, Daudet, Abdallah, Duxbury, Davies & Sandler (2005),
//!   *A Tutorial on Onset Detection in Music Signals*,
//!   IEEE Transactions on Speech and Audio Processing 13(5), 1035–1047.

use crate::{MAX_FADER, MAX_PITCH, Sample};
use serde::{Deserialize, Serialize};

pub const MAX_SLICES: usize = 64;

fn default_root_note() -> u8 {
    60
}
fn default_sensitivity() -> u8 {
    50
}
fn default_min_slice_ms() -> u16 {
    45
}
fn default_declick_ms() -> u8 {
    3
}
fn default_fit_bars() -> u8 {
    1
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SliceMarker {
    pub start: usize,
    #[serde(default)]
    pub end: Option<usize>,
    #[serde(default)]
    pub pitch: i8,
    #[serde(default = "crate::unity")]
    pub gain: u8,
    #[serde(default)]
    pub reverse: bool,
}

impl SliceMarker {
    pub fn new(start: usize) -> Self {
        Self {
            start,
            end: None,
            pitch: 0,
            gain: 100,
            reverse: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlicerConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_root_note")]
    pub root_note: u8,
    #[serde(default = "default_sensitivity")]
    pub sensitivity: u8,
    #[serde(default = "default_min_slice_ms")]
    pub min_slice_ms: u16,
    #[serde(default = "default_declick_ms")]
    pub declick_ms: u8,
    #[serde(default = "default_fit_bars")]
    pub fit_bars: u8,
    #[serde(default)]
    pub slices: Vec<SliceMarker>,
}

impl Default for SlicerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            root_note: default_root_note(),
            sensitivity: default_sensitivity(),
            min_slice_ms: default_min_slice_ms(),
            declick_ms: default_declick_ms(),
            fit_bars: default_fit_bars(),
            slices: Vec::new(),
        }
    }
}

impl SlicerConfig {
    pub fn slice_bounds(&self, sample: &Sample, idx: usize) -> Option<(usize, usize)> {
        let slice = self.slices.get(idx)?;
        let start = slice.start.clamp(sample.start, sample.end);
        let next_start = self
            .slices
            .get(idx + 1)
            .map_or(sample.end, |s| s.start.clamp(sample.start, sample.end));
        let end = slice
            .end
            .map_or(next_start, |e| e.min(sample.end).max(start))
            .min(sample.end);
        (end > start).then_some((start, end))
    }

    pub fn validate(&self, sample: Option<&Sample>) -> Result<(), String> {
        if self.root_note > MAX_PITCH
            || self.sensitivity > 100
            || !(15..=500).contains(&self.min_slice_ms)
            || self.declick_ms > 20
            || !(1..=16).contains(&self.fit_bars)
            || self.slices.len() > MAX_SLICES
        {
            return Err("Invalid slicer configuration".into());
        }
        let max_frame = sample.map_or(usize::MAX, Sample::frames);
        let mut prev_start: Option<usize> = None;
        for slice in &self.slices {
            if !(-24..=24).contains(&slice.pitch) || slice.gain > MAX_FADER {
                return Err("Invalid slice pitch or gain".into());
            }
            if slice.start >= max_frame {
                return Err("Slice marker exceeds sample length".into());
            }
            if let Some(prev) = prev_start
                && slice.start <= prev
            {
                return Err("Slice markers must be strictly ascending".into());
            }
            if let Some(end) = slice.end
                && (end <= slice.start || end > max_frame)
            {
                return Err("Invalid slice end boundary".into());
            }
            prev_start = Some(slice.start);
        }
        Ok(())
    }
}

/// Snap a frame index to the nearest mono zero crossing (biasing backward) within `[sample.start, sample.end)`.
pub fn snap_to_zero_crossing(sample: &Sample, frame: usize, max_search: usize) -> usize {
    if sample.end <= sample.start + 1 {
        return sample.start;
    }
    let clamped = frame.clamp(sample.start, sample.end - 1);
    let back_limit = clamped.saturating_sub(max_search).max(sample.start);
    let fwd_limit = (clamped + max_search / 4).min(sample.end - 1);

    let mut prev = sample.mono_at(clamped);
    for f in (back_limit..clamped).rev() {
        let cur = sample.mono_at(f);
        if (cur >= 0. && prev < 0.) || (cur <= 0. && prev > 0.) || cur == 0. {
            return f;
        }
        prev = cur;
    }

    let mut prev_f = sample.mono_at(clamped);
    for f in (clamped + 1)..=fwd_limit {
        let cur = sample.mono_at(f);
        if (cur >= 0. && prev_f < 0.) || (cur <= 0. && prev_f > 0.) || cur == 0. {
            return f;
        }
        prev_f = cur;
    }

    let mut best = clamped;
    let mut best_abs = sample.mono_at(clamped).abs();
    for f in back_limit..=fwd_limit {
        let a = sample.mono_at(f).abs();
        if a < best_abs {
            best_abs = a;
            best = f;
        }
    }
    best
}

/// Detect rhythmic transients across `sample.start..sample.end` using RMS + HFC novelty.
pub fn detect_transients(sample: &Sample, sensitivity: u8, min_slice_ms: u16) -> Vec<SliceMarker> {
    if sample.end <= sample.start + 2 {
        return Vec::new();
    }
    let region_len = sample.end - sample.start;
    let hop = (sample.rate as usize / 200).max(64);
    let n_hops = region_len / hop;
    if n_hops < 2 {
        return vec![SliceMarker::new(sample.start)];
    }

    let mut rms = Vec::with_capacity(n_hops);
    let mut hfc = Vec::with_capacity(n_hops);
    let mut prev_x = sample.mono_at(sample.start);
    for h in 0..n_hops {
        let base = sample.start + h * hop;
        let mut sum_sq = 0f32;
        let mut sum_diff = 0f32;
        for i in 0..hop {
            let x = sample.mono_at(base + i);
            let d = x - prev_x;
            sum_sq += x * x;
            sum_diff += d * d;
            prev_x = x;
        }
        rms.push((sum_sq / hop as f32).sqrt());
        hfc.push((sum_diff / hop as f32).sqrt());
    }

    let mut novelty = vec![0f32; n_hops];
    for h in 1..n_hops {
        let d_rms = (rms[h] - rms[h - 1]).max(0.);
        let d_hfc = (hfc[h] - hfc[h - 1]).max(0.);
        novelty[h] = d_rms + 0.7 * d_hfc;
    }

    let sens = f32::from(sensitivity.min(100)) * 0.01;
    let mult = 3.5 - sens * 2.35; // 3.5 (low sens) down to 1.15 (high sens)
    let floor = 0.008 + (1. - sens) * 0.02;
    let min_frames =
        (f64::from(sample.rate) * f64::from(min_slice_ms.clamp(15, 500)) / 1000.).round() as usize;
    let snap_win = hop.min((sample.rate as usize * 3 / 1000).max(16));

    let mut starts: Vec<usize> = Vec::new();
    // Ensure slice 0 covers the beginning if the first hop is already audible.
    if rms[0] > floor * 0.8 {
        starts.push(sample.start);
    }

    for h in 1..n_hops {
        let val = novelty[h];
        if val <= floor {
            continue;
        }
        let prev = novelty[h - 1];
        let next = novelty.get(h + 1).copied().unwrap_or(0.);
        if val < prev || val < next {
            continue;
        }
        let lo = h.saturating_sub(6);
        let hi = (h + 7).min(n_hops);
        let local_mean: f32 = novelty[lo..hi].iter().sum::<f32>() / (hi - lo) as f32;
        if val < local_mean * mult + floor {
            continue;
        }
        let raw_frame = sample.start + h * hop;
        let snapped = snap_to_zero_crossing(sample, raw_frame, snap_win);
        if starts
            .last()
            .is_some_and(|&last| snapped <= last || snapped - last < min_frames)
        {
            continue;
        }
        starts.push(snapped);
        if starts.len() >= MAX_SLICES {
            break;
        }
    }

    if starts.is_empty() {
        starts.push(sample.start);
    }
    starts.sort_unstable();
    starts.dedup();
    starts.truncate(MAX_SLICES);
    starts.into_iter().map(SliceMarker::new).collect()
}
