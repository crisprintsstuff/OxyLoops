//! Synthetic stress input for measuring render work. No audio device or file.
use oxyloops_song::{
    Clip, Note, Song,
    effects::{Effect, Insert},
    realtime::{BLOCK, Command, LiveEngine},
};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

fn main() {
    let mut song = Song::default();
    if std::env::args().any(|arg| arg == "--synth") {
        song.channels[6] =
            oxyloops_song::Channel::new(song.channels[6].id, oxyloops_song::Generator::Synth);
        song.channels[7] =
            oxyloops_song::Channel::new(song.channels[7].id, oxyloops_song::Generator::Synth);
        let (sub, sub_env) = oxyloops_song::synth::SynthPreset::SubBass.apply();
        song.channels[6].synth = sub;
        song.channels[6].envelope = sub_env;
    }
    song.patterns.clear();
    song.clips.clear();
    for p in 0..4 {
        let pat_idx = song.add_pattern(1).unwrap();
        for ch in &song.channels {
            let pitch = ch.default_pitch();
            let notes = (0..16)
                .map(|step| Note {
                    tick: step * oxyloops_song::TICKS_PER_STEP as u32,
                    pitch,
                    length: oxyloops_song::TICKS_PER_STEP as u32,
                    velocity: 100,
                    pan: 0,
                    slide: false,
                })
                .collect();
            song.patterns[pat_idx].tracks.insert(ch.id, notes);
        }
        let _ = p;
    }
    for bar in 0..32 {
        let id = song.alloc_id();
        let pat_id = song.patterns[bar % 4].id;
        song.clips.push(Clip {
            id,
            pattern_id: pat_id,
            track: bar % 4,
            start_step: bar * 16,
            length_steps: 16,
            offset_steps: 0,
            muted: false,
        });
    }
    song.channels[0].volume.set(0, 0);

    if std::env::args().any(|arg| arg == "--effects") {
        let mut settings = Effect::DEFAULTS;
        settings[0] = Effect::Eq {
            low: 3,
            mid: -2,
            high: 1,
        };
        song.master_inserts.slots = settings
            .into_iter()
            .map(|effect| Insert {
                bypass: false,
                effect,
            })
            .collect();
    }
    for bars in [1, 8, 32] {
        song.bars = bars;
        let start = Instant::now();
        for _ in 0..10 {
            black_box(song.render(None));
        }
        println!(
            "{bars} bars, 10 renders averaged {:?}",
            start.elapsed() / 10
        );
    }

    song.bars = 32;
    let mut engine = LiveEngine::new(song);
    engine.apply_command(Command::SetPlaying(true));
    let mut buf = [[0f32; 2]; BLOCK];
    let mut total = Duration::ZERO;
    let mut worst = Duration::ZERO;
    const BLOCKS: u32 = 1000;
    for _ in 0..BLOCKS {
        let t0 = Instant::now();
        black_box(engine.render_block(&mut buf));
        let dt = t0.elapsed();
        total += dt;
        worst = worst.max(dt);
    }
    let avg_us = total.as_secs_f64() * 1e6 / f64::from(BLOCKS);
    let max_us = worst.as_secs_f64() * 1e6;
    let budget_us = BLOCK as f64 * 1e6 / oxyloops_engine::RATE as f64;
    println!(
        "Live {BLOCK}-frame blocks ({BLOCKS} blocks = {:.2} s): avg {avg_us:.1} µs, max {max_us:.1} µs ({:.2}% avg / {:.2}% max of {budget_us:.0} µs budget)",
        f64::from(BLOCKS) * BLOCK as f64 / oxyloops_engine::RATE as f64,
        100. * avg_us / budget_us,
        100. * max_us / budget_us,
    );
}
