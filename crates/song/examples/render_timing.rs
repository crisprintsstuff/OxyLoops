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
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--synth") {
        let trk6 = song.channels[6].mixer_track;
        let trk7 = song.channels[7].mixer_track;
        song.channels[6] =
            oxyloops_song::Channel::new(song.channels[6].id, oxyloops_song::Generator::Synth);
        song.channels[6].mixer_track = trk6;
        song.channels[7] =
            oxyloops_song::Channel::new(song.channels[7].id, oxyloops_song::Generator::Synth);
        song.channels[7].mixer_track = trk7;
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

    if args.iter().any(|arg| arg == "--effects") {
        // Keep the 4 classic inserts (Eq, Compressor, Reverb, Delay) for direct PR #9 comparison.
        let defaults = Effect::defaults();
        let classic = [
            Effect::Eq {
                low: 3,
                mid: -2,
                high: 1,
            },
            defaults[2].clone(),
            defaults[5].clone(),
            defaults[6].clone(),
        ];
        song.master_inserts.slots = classic
            .into_iter()
            .map(|effect| Insert {
                bypass: false,
                effect,
            })
            .collect();
    }

    if args.iter().any(|arg| arg == "--mixer") {
        let drum_bus = song.add_mixer_track(Some("Drum Bus".into())).unwrap();
        let rev_bus = song.add_mixer_track(Some("Reverb Send".into())).unwrap();
        let drum_bus_id = song.mixer_tracks[drum_bus].id;
        let rev_bus_id = song.mixer_tracks[rev_bus].id;
        let kick_id = song.mixer_tracks[0].id;
        let bass_id = song.mixer_tracks[6].id;

        for i in 0..6 {
            let src_id = song.mixer_tracks[i].id;
            song.mixer_tracks[i].to_master = false;
            song.set_send(src_id, drum_bus_id, 100, false).unwrap();
        }
        song.set_send(drum_bus_id, rev_bus_id, 30, false).unwrap();
        song.set_send(kick_id, bass_id, 100, true).unwrap();

        song.mixer_tracks[drum_bus].inserts.slots = vec![
            Insert {
                bypass: false,
                effect: Effect::ParametricEq {
                    bands: oxyloops_song::effects::EqBand::DEFAULT_SEVEN,
                },
            },
            Insert {
                bypass: false,
                effect: Effect::Saturator {
                    drive: 35,
                    tone: 15,
                    output: 0,
                    mix: 80,
                },
            },
        ];
        if let Effect::ParametricEq { bands } =
            &mut song.mixer_tracks[drum_bus].inserts.slots[0].effect
        {
            bands[0].enabled = true;
            bands[2].gain_db = -3;
            bands[5].gain_db = 4;
        }
        song.mixer_tracks[rev_bus].inserts.slots = vec![
            Insert {
                bypass: false,
                effect: Effect::defaults()[5].clone(),
            },
            Insert {
                bypass: false,
                effect: Effect::Filter {
                    mode: oxyloops_song::synth::FilterMode::LowPass,
                    cutoff: 3200,
                    resonance: 25,
                    drive: 15,
                    mix: 100,
                },
            },
        ];
        song.mixer_tracks[6].inserts.slots = vec![
            Insert {
                bypass: false,
                effect: Effect::Compressor {
                    threshold: -24,
                    ratio: 6,
                    attack: 5,
                    release: 120,
                    makeup: 2,
                    sidechain: true,
                },
            },
            Insert {
                bypass: false,
                effect: Effect::ParametricEq {
                    bands: oxyloops_song::effects::EqBand::DEFAULT_SEVEN,
                },
            },
        ];

        // Automation clips modulating track volume, filter cutoff, and master volume.
        if let Some(id) = song.add_auto_clip(
            oxyloops_song::AutomationTarget::TrackLevel {
                track_id: drum_bus_id,
            },
            4,
            0,
            64,
            0.8,
        ) && let Some(clip) = song.auto_clips.iter_mut().find(|c| c.id == id)
        {
            clip.points[0].value = 0.6;
            clip.points[0].tension = 0.4;
            clip.points[1].value = 0.85;
        }
        if let Some(id) = song.add_auto_clip(
            oxyloops_song::AutomationTarget::InsertParam {
                track_id: rev_bus_id,
                slot: 1,
                param: 0,
            },
            5,
            0,
            64,
            0.5,
        ) && let Some(clip) = song.auto_clips.iter_mut().find(|c| c.id == id)
        {
            clip.points[0].value = 0.25;
            clip.points[1].value = 0.9;
        }
        song.add_auto_clip(oxyloops_song::AutomationTarget::MasterLevel, 6, 0, 64, 0.8);
    }

    if args.iter().any(|arg| arg == "--audio-clips") {
        let rate = oxyloops_engine::RATE as u32;
        let frames_16s = rate as usize * 16;
        let mut pcm_a = Vec::with_capacity(frames_16s * 2);
        let mut pcm_b = Vec::with_capacity(frames_16s * 2);
        for i in 0..frames_16s {
            let t = i as f32 / rate as f32;
            let s1 = (t * 220. * std::f32::consts::TAU).sin() * 0.25;
            let s2 = (t * 330. * std::f32::consts::TAU).sin() * 0.20;
            pcm_a.push((s1 * 32767.) as i16);
            pcm_a.push((-s1 * 32767.) as i16);
            pcm_b.push((s2 * 32767.) as i16);
            pcm_b.push((s2 * 0.7 * 32767.) as i16);
        }
        let asset_a =
            oxyloops_song::AudioAsset::from_pcm_i16(0, "Synth Stem A".into(), rate, 2, pcm_a)
                .unwrap();
        let asset_b =
            oxyloops_song::AudioAsset::from_pcm_i16(0, "Synth Stem B".into(), rate, 2, pcm_b)
                .unwrap();
        let trk_a = song.mixer_tracks[6].id;
        let trk_b = song.mixer_tracks[7].id;
        song.add_audio_asset_and_clip(asset_a, 6, trk_a, 0);
        song.add_audio_asset_and_clip(asset_b, 7, trk_b, 192);
    }

    if args.iter().any(|arg| arg == "--slicer") {
        let rate = oxyloops_engine::RATE as u32;
        let frames_1s = rate as usize;
        let mut pcm = vec![0i16; frames_1s];
        for hit in 0..4 {
            let start = hit * (frames_1s / 4);
            for i in 0..6000 {
                let t = i as f32 / rate as f32;
                let env = (-t * 28.).exp();
                let s = ((t * 170. * std::f32::consts::TAU).sin() * 0.7
                    + (t * 880. * std::f32::consts::TAU).sin() * 0.3)
                    * env;
                pcm[start + i] = (s * 29_000.) as i16;
            }
        }
        let sample = oxyloops_song::Sample::from_pcm_i16("break.wav".into(), rate, 1, pcm).unwrap();
        let ch_idx = song.add_sample_channel(sample).unwrap();
        song.auto_slice_channel(ch_idx);
        song.dump_slicer_to_pattern(ch_idx, 0, 1);
    }

    if args.iter().any(|arg| arg == "--stretch") {
        let rate = oxyloops_engine::RATE as u32;
        let frames_4s = rate as usize * 4;
        let mut pcm_a = Vec::with_capacity(frames_4s * 2);
        let mut pcm_b = Vec::with_capacity(frames_4s * 2);
        for i in 0..frames_4s {
            let t = i as f32 / rate as f32;
            let s1 = (t * 220. * std::f32::consts::TAU).sin() * 0.25;
            let s2 = (t * 330. * std::f32::consts::TAU).sin() * 0.20;
            pcm_a.push((s1 * 32767.) as i16);
            pcm_a.push((-s1 * 32767.) as i16);
            pcm_b.push((s2 * 32767.) as i16);
            pcm_b.push((s2 * 0.7 * 32767.) as i16);
        }
        let asset_a =
            oxyloops_song::AudioAsset::from_pcm_i16(0, "Stretch A".into(), rate, 2, pcm_a).unwrap();
        let asset_b =
            oxyloops_song::AudioAsset::from_pcm_i16(0, "Stretch B".into(), rate, 2, pcm_b).unwrap();
        let trk_a = song.mixer_tracks[6].id;
        let trk_b = song.mixer_tracks[7].id;
        if let Some(id_a) = song.add_audio_asset_and_clip(asset_a, 6, trk_a, 0)
            && let Some(ac) = song.audio_clips.iter_mut().find(|c| c.id == id_a)
        {
            ac.stretch_mode = oxyloops_song::StretchMode::Stretch;
            ac.stretch_ratio = 1.25;
            ac.pitch_semitones = 3;
        }
        if let Some(id_b) = song.add_audio_asset_and_clip(asset_b, 7, trk_b, 192)
            && let Some(ac) = song.audio_clips.iter_mut().find(|c| c.id == id_b)
        {
            ac.stretch_mode = oxyloops_song::StretchMode::Stretch;
            ac.stretch_ratio = 1.25;
            ac.pitch_semitones = -2;
        }
    }

    for bars in [1, 8, 32] {
        song.bars = bars;
        song.validate().unwrap();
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
    song.validate().unwrap();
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
