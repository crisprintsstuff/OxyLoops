//! Synthetic stress input for measuring render work. No audio device or file.
use oxyloops_song::{
    Note, Song,
    effects::{Effect, Insert},
};
use std::{hint::black_box, time::Instant};
fn main() {
    let mut song = Song::default();
    for (index, lane) in song.lanes.iter_mut().enumerate() {
        for bank in &mut lane.patterns {
            for step in 0..16 {
                bank.push(Note {
                    step,
                    pitch: 0,
                    length: 1,
                    velocity: 100,
                });
            }
        }
        for (i, clip) in lane.clips.iter_mut().enumerate() {
            *clip = Some(i % 4);
        }
        if index == 0 {
            lane.volume.start = 0;
        }
    }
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
}
