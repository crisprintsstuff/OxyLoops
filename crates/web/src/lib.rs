use oxyloops_engine::{self as engine, STEPS, Track, VOICES};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn preview(voice: usize, tune: i8, decay: u8) -> Vec<f32> {
    engine::hit(voice.min(VOICES - 1), tune, decay)
}

#[wasm_bindgen]
pub fn encode(samples: &[f32]) -> Vec<u8> {
    engine::wav(samples)
}

#[wasm_bindgen]
pub fn bar(bpm: u16, swing: u8, data: &[u8]) -> Result<Vec<f32>, String> {
    const WIDTH: usize = STEPS + 3;
    if data.len() != WIDTH * VOICES {
        return Err("Invalid track data".into());
    }
    let mut tracks = [Track::default(); VOICES];
    for (track, row) in tracks.iter_mut().zip(data.chunks_exact(WIDTH)) {
        track.level = row[0];
        track.tune = row[1] as i8;
        track.decay = row[2];
        track.steps.copy_from_slice(&row[3..]);
    }
    Ok(engine::render(bpm, swing, &tracks))
}
