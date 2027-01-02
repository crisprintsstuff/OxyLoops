use super::*;

fn note(step: u32) -> Note {
    Note {
        tick: step * TICKS_PER_STEP as u32,
        pitch: ROOT_PITCH,
        length: TICKS_PER_STEP as u32,
        velocity: 90,
        pan: 0,
        slide: false,
    }
}

fn ch_id(song: &Song, idx: usize) -> u32 {
    song.channels[idx].id
}

#[test]
fn v1_migration_and_v7_round_trip() {
    let track = serde_json::json!({
        "mute": false, "solo": false, "level": 80, "tune": 0, "decay": 50,
        "steps": [90,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]
    });
    let legacy =
        serde_json::json!({"version": 1, "bpm": 130, "swing": 25, "tracks": vec![track; 6]});
    let song = Song::load(legacy.to_string().as_bytes()).unwrap();
    assert_eq!(song.version(), 9);
    assert_eq!(song.mixer_tracks.len(), 8);
    assert_eq!(song.mixer_tracks[0].level, 80);
    assert_eq!(song.channels[0].level, 100);
    assert_eq!(song.patterns[0].notes(ch_id(&song, 0)), [note(0)]);
    assert_eq!(Song::load(&song.save()).unwrap(), song);
    assert!(Song::load(b"{\"version\":3}").is_err());
    assert!(Song::load(b"{\"version\":9}").is_err());
}

#[test]
fn v5_migration_and_v7_round_trip() {
    let base = Song::default();
    let v5_channels: Vec<serde_json::Value> = base
        .channels
        .iter()
        .map(|c| {
            serde_json::json!({
                "id": c.id,
                "name": c.name,
                "color": c.color,
                "generator": c.generator,
                "inserts": effects::Chain::default(),
                "sample": c.sample,
                "volume": c.volume,
                "level": 80,
                "pan": c.pan,
                "mute": c.mute,
                "solo": c.solo,
                "tune": c.tune,
                "decay": c.decay,
            })
        })
        .collect();
    let kick_id = ch_id(&base, 0);
    let bass_id = ch_id(&base, 6);
    let keys_id = ch_id(&base, 7);
    let v5 = serde_json::json!({
        "version": 5,
        "master_inserts": {"bypass": false, "slots": []},
        "master": 95,
        "bpm": 124,
        "swing": 10,
        "bars": 2,
        "loop_range": [0, 2],
        "channels": v5_channels,
        "patterns": [{
            "id": 1,
            "name": "Pat V5",
            "color": 0,
            "bars": 1,
            "tracks": {
                kick_id.to_string(): [{"step": 0, "pitch": 0, "length": 1, "velocity": 90}],
                bass_id.to_string(): [{"step": 4, "pitch": 3, "length": 2, "velocity": 80}],
                keys_id.to_string(): [{"step": 8, "pitch": 7, "length": 4, "velocity": 75}],
            }
        }],
        "playlist_tracks": [{"name": "Track 1", "mute": false}],
        "clips": [{"id": 1, "pattern_id": 1, "track": 0, "start_step": 0, "length_steps": 16, "offset_steps": 0, "muted": false}],
        "next_id": 100
    });
    let migrated = Song::load(v5.to_string().as_bytes()).unwrap();
    assert_eq!(migrated.version(), 9);
    assert_eq!(migrated.mixer_tracks.len(), 8);
    assert_eq!(migrated.mixer_tracks[0].level, 80);
    assert_eq!(migrated.channels[0].level, 100);
    assert_eq!(migrated.loop_range, Some((0, 2)));
    assert_eq!(migrated.patterns[0].notes(kick_id)[0].pitch, ROOT_PITCH);
    assert_eq!(migrated.patterns[0].notes(kick_id)[0].tick, 0);
    assert_eq!(
        migrated.patterns[0].notes(bass_id)[0].pitch,
        BASS_ROOT_PITCH + 3
    );
    assert_eq!(
        migrated.patterns[0].notes(bass_id)[0].tick,
        4 * TICKS_PER_STEP as u32
    );
    assert_eq!(
        migrated.patterns[0].notes(bass_id)[0].length,
        2 * TICKS_PER_STEP as u32
    );
    assert_eq!(migrated.patterns[0].notes(keys_id)[0].pitch, ROOT_PITCH + 7);
    assert_eq!(Song::load(&migrated.save()).unwrap(), migrated);
}

#[test]
fn v2_v3_v4_migration_preserves_differing_banks_samples_volume_and_inserts() {
    let wav = oxyloops_engine::stereo_wav(&[0.4, -0.2, 0.1, 0.3]);
    let sample = Sample::from_wav("hit.wav".into(), &wav).unwrap();
    let sample_json = serde_json::to_value(&sample).unwrap();
    let delay = serde_json::to_value(effects::Chain {
        bypass: false,
        slots: vec![effects::Insert {
            bypass: false,
            effect: effects::Effect::Delay {
                time: 250,
                feedback: 0,
                mix: 100,
                sync: false,
                steps: 1,
            },
        }],
    })
    .unwrap();
    let empty_chain = serde_json::to_value(effects::Chain::default()).unwrap();
    let mut ends = [100u8; BARS];
    ends[0] = 50;

    let mut lanes = Vec::new();
    for i in 0..LANES {
        let mut clips = [None::<usize>; BARS];
        let mut patterns: [Vec<serde_json::Value>; BANKS] = Default::default();
        if i == 0 {
            clips[0] = Some(0);
            clips[1] = Some(0);
            patterns[0]
                .push(serde_json::json!({"step": 0, "pitch": 0, "length": 1, "velocity": 90}));
        } else if i == 1 {
            // Differing schedule on bank 0 forces per-lane pattern split for lossless parity.
            clips[1] = Some(0);
            patterns[0]
                .push(serde_json::json!({"step": 4, "pitch": 0, "length": 1, "velocity": 85}));
        }
        lanes.push(serde_json::json!({
            "inserts": if i == 0 { delay.clone() } else { empty_chain.clone() },
            "sample": if i == 1 { Some(sample_json.clone()) } else { None::<serde_json::Value> },
            "volume": {"start": if i == 0 { 50 } else { 100 }, "ends": ends},
            "level": 80,
            "pan": if i == 1 { -50 } else { 0 },
            "mute": false,
            "solo": false,
            "tune": 0,
            "decay": 50,
            "clips": clips,
            "patterns": patterns,
        }));
    }

    let v4 = serde_json::json!({
        "version": 4,
        "master_inserts": empty_chain,
        "master": 90,
        "bpm": 120,
        "swing": 0,
        "bars": 2,
        "lanes": lanes,
    });
    let migrated = Song::load(v4.to_string().as_bytes()).unwrap();
    assert_eq!(migrated.version(), 9);
    assert_eq!(migrated.patterns.len(), 2);
    assert_eq!(migrated.mixer_tracks[0].inserts.slots.len(), 1);
    assert_eq!(migrated.mixer_tracks[1].pan, -50);
    assert_eq!(migrated.channels[0].level, 100);
    assert_eq!(migrated.mixer_tracks[0].level, 80);
    assert_eq!(
        migrated.channels[1].sample.as_ref().unwrap().name,
        "hit.wav"
    );
    assert_eq!(migrated.channels[0].volume.point(0), 50);
    assert_eq!(migrated.channels[0].volume.point(1), 50);
    let mix = migrated.render(None);
    assert_eq!(mix.len(), frames(120) * 2 * 2);
    assert!(mix.iter().any(|s| s.abs() > 0.05));
    assert_eq!(Song::load(&migrated.save()).unwrap(), migrated);

    // v2/v3 clear inserts cleanly on migration.
    let mut v3 = v4;
    v3["version"] = 3.into();
    let migrated_v3 = Song::load(v3.to_string().as_bytes()).unwrap();
    assert!(migrated_v3.mixer_tracks[0].inserts.slots.is_empty());

    let mut v2 = v3;
    v2["version"] = 2.into();
    v2.as_object_mut().unwrap().remove("master");
    for lane in v2["lanes"].as_array_mut().unwrap() {
        lane.as_object_mut().unwrap().remove("sample");
        lane.as_object_mut().unwrap().remove("volume");
    }
    let migrated_v2 = Song::load(v2.to_string().as_bytes()).unwrap();
    assert_eq!(migrated_v2.master, 100);
    assert!(migrated_v2.channels[1].sample.is_none());

    // Invalid legacy clip index is rejected.
    let mut bad = v2;
    bad["lanes"][0]["clips"][31] = 4.into();
    assert!(Song::load(bad.to_string().as_bytes()).is_err());
}

#[test]
fn clips_and_pan() {
    let mut s = Song {
        bars: 3,
        ..Default::default()
    };
    s.channels[0].pan = -100;
    let pat_id = s.patterns[0].id;
    let clip_id = s.alloc_id();
    s.clips.push(Clip {
        id: clip_id,
        pattern_id: pat_id,
        track: 0,
        start_step: 2 * STEPS,
        length_steps: STEPS,
        offset_steps: 0,
        muted: false,
    });
    let k = ch_id(&s, 0);
    s.patterns[0].notes_mut(k).push(note(0));
    let bar = frames(120) * 2;
    let mix = s.render(None);
    assert_eq!(mix.len(), bar * 3);
    assert_eq!(&mix[..bar], &mix[2 * bar..]);
    assert!(mix[bar..2 * bar].iter().all(|&x| x == 0.));
    assert!(mix.iter().step_by(2).any(|&x| x != 0.));
    assert!(mix.iter().skip(1).step_by(2).all(|&x| x == 0.));
    assert_eq!(mix[..bar], s.render(Some(0)));
    let wav = oxyloops_engine::stereo_wav(&mix);
    assert_eq!(&wav[22..24], &2u16.to_le_bytes());
    assert_eq!(wav.len(), 44 + mix.len() * 2);
    s.channels[1].solo = true;
    assert!(s.render(None).iter().all(|&x| x == 0.));
}

#[test]
fn melodic_overlap_and_release() {
    let mut s = Song::default();
    let idx = s.add_pattern(1).unwrap();
    let keys = ch_id(&s, 7);
    s.patterns[idx].tracks.insert(
        keys,
        vec![
            Note {
                length: 3 * TICKS_PER_STEP as u32,
                ..note(0)
            },
            Note {
                pitch: ROOT_PITCH + 4,
                ..note(0)
            },
        ],
    );
    s.validate().unwrap();
    let mix = s.render(Some(idx));
    assert!(mix[..12000].iter().any(|&v| v != 0.));
    assert!(mix[36000..].iter().all(|&v| v == 0.));
    s.patterns[idx].notes_mut(keys).push(note(1));
    assert!(s.validate().is_err());
    s.patterns[idx].tracks.insert(
        keys,
        vec![Note {
            length: 255 * TICKS_PER_STEP as u32,
            ..note(1)
        }],
    );
    assert!(s.validate().is_err());
}

#[test]
fn dynamic_channels_multibar_patterns_and_split_unique() {
    let mut s = Song {
        bars: 4,
        ..Default::default()
    };
    let added = s.add_channel(Generator::Bass).unwrap();
    assert_eq!(s.channels.len(), 9);
    let cloned = s.clone_channel(0).unwrap();
    assert_eq!(cloned, 1);
    s.move_channel(added + 1, 0);
    assert_eq!(s.channels[0].generator, Generator::Bass);

    let pat_idx = s.add_pattern(2).unwrap();
    let c0 = ch_id(&s, 0);
    let c1 = ch_id(&s, 1);
    s.toggle_note(
        pat_idx,
        c0,
        14 * TICKS_PER_STEP as u32,
        BASS_ROOT_PITCH + 7,
        4 * TICKS_PER_STEP as u32,
        90,
    ); // Crosses bar 1 -> bar 2 seam.
    s.toggle_note(
        pat_idx,
        c1,
        20 * TICKS_PER_STEP as u32,
        ROOT_PITCH + 5,
        TICKS_PER_STEP as u32,
        80,
    ); // Pitched drum hit in bar 2.
    s.validate().unwrap();

    let bar = frames(120) * 2;
    let pat_audio = s.render(Some(pat_idx));
    assert_eq!(pat_audio.len(), bar * 2);
    assert!(pat_audio[bar - 200..bar + 400].iter().any(|&x| x != 0.));

    // Split by channel creates one pattern per active channel.
    let split = s.split_pattern_by_channel(pat_idx);
    assert_eq!(split.len(), 2);
    assert!(s.patterns[split[0]].tracks.len() == 1);
    assert!(s.patterns[split[1]].tracks.len() == 1);

    // Clone pattern & make clip unique detach cleanly.
    let clip_id = s.alloc_id();
    let pat_id = s.patterns[pat_idx].id;
    s.clips.push(Clip {
        id: clip_id,
        pattern_id: pat_id,
        track: 1,
        start_step: 0,
        length_steps: 32,
        offset_steps: 0,
        muted: false,
    });
    let unique_idx = s.make_clip_unique(clip_id).unwrap();
    assert_ne!(s.clips.last().unwrap().pattern_id, s.patterns[pat_idx].id);
    assert_eq!(s.patterns[unique_idx].bars, 2);

    // Resizing shorter trims crossing notes instead of failing validation.
    s.resize_pattern_bars(pat_idx, 1);
    s.validate().unwrap();
    assert_eq!(
        s.patterns[pat_idx].notes(c0)[0].length,
        2 * TICKS_PER_STEP as u32
    );
    assert!(s.patterns[pat_idx].notes(c1).is_empty());

    // Removing a channel cleans its notes from every pattern.
    let removed_id = s.channels[0].id;
    assert!(s.remove_channel(0));
    assert!(
        s.patterns
            .iter()
            .all(|p| !p.tracks.contains_key(&removed_id))
    );
    s.validate().unwrap();
}

#[test]
fn freeform_clips_tiling_trim_mute_and_loop_range() {
    let mut s = Song {
        bars: 2,
        loop_range: Some((1, 2)),
        ..Default::default()
    };
    let kick = ch_id(&s, 0);
    s.patterns[0].notes_mut(kick).push(note(0));
    // Tile 1-bar pattern across 2 bars starting at step 4 (sub-bar).
    s.clips[0].start_step = 4;
    s.clips[0].length_steps = 24;
    s.validate().unwrap();
    let mix = s.render(None);
    let step_len = frames(120) / STEPS * 2;
    assert!(mix[..step_len * 4].iter().all(|&x| x == 0.));
    assert!(
        mix[step_len * 4..step_len * 5]
            .iter()
            .any(|&x| x.abs() > 0.05)
    );
    assert!(
        mix[step_len * 20..step_len * 21]
            .iter()
            .any(|&x| x.abs() > 0.05)
    );

    // Muting clip or playlist track silences it.
    s.clips[0].muted = true;
    assert!(s.render(None).iter().all(|&x| x == 0.));
    s.clips[0].muted = false;
    s.playlist_tracks[0].mute = true;
    assert!(s.render(None).iter().all(|&x| x == 0.));
}

#[test]
fn tail_crosses_into_empty_bar() {
    let mut s = Song {
        bars: 2,
        ..Default::default()
    };
    let kick = ch_id(&s, 0);
    s.patterns[0].notes_mut(kick).push(note(15));
    let mix = s.render(None);
    assert_eq!(mix[1], 0.);
    assert!(mix[192000..].iter().any(|&v| v != 0.));
}

#[test]
fn volume_interpolates_only_in_song_mode() {
    let mut s = Song::default();
    let kick = ch_id(&s, 0);
    s.patterns[0].notes_mut(kick).push(note(0));
    s.channels[0].volume.set(0, 0);
    assert_eq!(s.channels[0].volume.gain(48000, 96000), 0.5);
    s.channels[0].volume.set(1, 0);
    assert!(s.render(None).iter().all(|&v| v == 0.));
    assert!(s.render(Some(0)).iter().any(|&v| v != 0.));
    s.channels[0].volume.set(0, 101);
    assert!(s.validate().is_err());
}

#[test]
fn sample_slice_reverse_rate_and_fades() {
    let bytes = oxyloops_engine::wav(&[0.0, 0.25, 0.5, 0.75, 1.0]);
    let mut sample = Sample::from_wav("test.wav".into(), &bytes).unwrap();
    sample.start = 1;
    sample.end = 4;
    sample.reverse = true;
    let clip = sample.play(0, usize::MAX);
    assert_eq!(clip.len(), 3);
    assert!(clip[0][0] > 0.74 && clip[2][0] == 0.25);
    assert_eq!(clip[0][0], clip[0][1]);
    assert_eq!(sample.play(12, usize::MAX).len(), 2);
    sample.rate = 24000;
    assert_eq!(sample.play(0, usize::MAX).len(), 6);
    sample.fade_in = 1;
    sample.fade_out = 1;
    let fade = sample.play(0, usize::MAX);
    assert_eq!(fade[0], [0.; 2]);
    assert_eq!(fade[5], [0.; 2]);
    assert!(fade[2][0] > 0.);
    sample.reset();
    assert_eq!(sample.end, 5);
    assert!(!sample.reverse);
}

#[test]
fn stereo_meter_master_and_embedded_round_trip() {
    let bytes = oxyloops_engine::stereo_wav(&[0.5, -0.25, 0.1, 0.4]);
    let mut song = Song::default();
    song.channels[0].sample = Some(Sample::from_wav("tiny.wav".into(), &bytes).unwrap());
    song.channels[0].level = 100;
    song.mixer_tracks[0].level = 100;
    let k = ch_id(&song, 0);
    song.patterns[0].notes_mut(k).push(Note {
        velocity: 100,
        ..note(0)
    });
    let mix = song.mix(None);
    assert_eq!(mix.meters[0][0][0], 0.5);
    assert!(mix.samples[0] > 0.3 && mix.samples[1] < 0.);
    assert_eq!(mix.meters[0][MASTER_METER][0], mix.samples[0]);
    assert_eq!(mix.meters[1][0], [0., 0.]);
    song.master = 50;
    let loaded = Song::load(&song.save()).unwrap();
    assert_eq!(song, loaded);
    assert_eq!(loaded.render(None)[0], mix.samples[0] * 0.5);
    song.channels[0].sample.as_mut().unwrap().end = 3;
    assert!(Song::load(&song.save()).is_err());
}

#[test]
fn pitched_sample_obeys_gate_and_drum_one_shot_wraps() {
    let wav = oxyloops_engine::wav(&vec![0.3; 12000]);
    let sample = Sample::from_wav("pulse".into(), &wav).unwrap();
    let mut song = Song::default();
    song.channels[7].sample = Some(sample.clone());
    let keys = ch_id(&song, 7);
    song.patterns[0].notes_mut(keys).push(note(0));
    let mix = song.render(None);
    assert!(mix[11999] > 0.);
    assert_eq!(mix[12000], 0.);
    song.patterns[0].tracks.clear();
    song.channels[0].sample = Some(sample);
    let kick = ch_id(&song, 0);
    song.patterns[0].notes_mut(kick).push(note(15));
    let mix = song.render(None);
    assert!(mix[0] > 0.);
    assert_eq!(mix[12000], 0.);
    // Drum sample with length > 1 step is gated to note duration.
    song.patterns[0].tracks.clear();
    song.patterns[0].notes_mut(kick).push(note(0));
    let oneshot = song.render(None);
    assert!(oneshot[16000] > 0.);
    song.patterns[0].tracks.clear();
    song.patterns[0].notes_mut(kick).push(Note {
        length: 2 * TICKS_PER_STEP as u32,
        ..note(0)
    });
    let gated = song.render(None);
    assert_eq!(gated[24000], 0.);
}

#[test]
fn pcm_widths_and_floating_point() {
    use hound::{SampleFormat, WavSpec, WavWriter};
    use std::io::Cursor;
    for bits in [8, 16, 24, 32] {
        let mut bytes = Vec::new();
        let spec = WavSpec {
            channels: 1,
            sample_rate: 44100,
            bits_per_sample: bits,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::new(Cursor::new(&mut bytes), spec).unwrap();
        for _ in 0..441 {
            writer.write_sample(-(1i32 << (bits - 2))).unwrap();
        }
        writer.finalize().unwrap();
        let source = Sample::from_wav("pcm".into(), &bytes).unwrap();
        let playback = source.play(0, usize::MAX);
        assert_eq!(playback.len(), 480);
        assert_eq!(playback[0], [-0.5; 2]);
    }
    for value in [0.25f32, f32::NAN] {
        let mut bytes = Vec::new();
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut writer = WavWriter::new(Cursor::new(&mut bytes), spec).unwrap();
        writer.write_sample(value).unwrap();
        writer.finalize().unwrap();
        let source = Sample::from_wav("float".into(), &bytes);
        if value.is_finite() {
            assert_eq!(source.unwrap().play(0, 1), [[value, value]])
        } else {
            assert!(source.is_err());
        }
    }
}

mod inserts {
    use super::*;
    use crate::effects::{Chain, Effect, Insert, MAX_SLOTS};

    fn chain(effects: &[Effect]) -> Chain {
        Chain {
            bypass: false,
            slots: effects
                .iter()
                .map(|effect| Insert {
                    effect: effect.clone(),
                    bypass: false,
                })
                .collect(),
        }
    }
    #[test]
    fn eq_and_linked_compression() {
        let mut signal = vec![[0.5, 0.25]; 2048];
        chain(&[Effect::Eq {
            low: 6,
            mid: 0,
            high: 0,
        }])
        .process(&mut signal, 120);
        assert!((signal[1000][0] - 0.99763).abs() < 0.001);
        let mut treble: Vec<_> = (0..2048)
            .map(|i| [if i % 2 == 0 { 0.5 } else { -0.5 }, 0.])
            .collect();
        chain(&[Effect::Eq {
            low: 0,
            mid: 0,
            high: -12,
        }])
        .process(&mut treble, 120);
        assert!(treble[1024][0].abs() < 0.25);
        chain(&[Effect::defaults()[2].clone()]).process(&mut signal, 120);
        assert!(signal[1000][0] < 0.3);
        assert_eq!(signal[1000][0], signal[1000][1] * 2.);
    }
    #[test]
    fn delay_feedback_continues_through_seam() {
        let mut pulse = vec![[0.; 2]; 96000];
        pulse[95000] = [1., 0.];
        chain(&[Effect::Delay {
            time: 500,
            sync: true,
            steps: 1,
            feedback: 50,
            mix: 100,
        }])
        .process(&mut pulse, 120);
        assert_eq!(pulse[4999], [0.; 2]);
        assert!((pulse[5000][0] - 1.).abs() < 0.0001);
        assert!((pulse[11000][0] - 0.5).abs() < 0.0001);
        assert_eq!(pulse[5000][1], 0.);
        let mut single = vec![[0.; 2]; 96000];
        single[0] = [0., 1.];
        chain(&[Effect::Delay {
            time: 150,
            sync: false,
            steps: 1,
            feedback: 0,
            mix: 100,
        }])
        .process(&mut single, 120);
        assert_eq!(single[7200], [0., 1.]);
    }
    #[test]
    fn stereo_reverb_crosses_boundary_and_decays() {
        let mut pulse = vec![[0.; 2]; RATE * 2];
        pulse[RATE * 2 - 1] = [1., 0.];
        chain(&[Effect::Reverb {
            decay: 750,
            damping: 35,
            mix: 100,
        }])
        .process(&mut pulse, 120);
        let energy = |block: &[[f32; 2]]| block.iter().flatten().map(|s| s * s).sum::<f32>();
        assert!(energy(&pulse[..RATE / 2]) > 0.2);
        assert!(energy(&pulse[RATE..]) < 0.0001);
        assert!(pulse.iter().any(|s| s[1].abs() > 0.01));
    }
    #[test]
    fn order_bypass_and_validation() {
        let mut c = chain(&[
            Effect::Eq {
                low: 9,
                mid: 0,
                high: 0,
            },
            Effect::defaults()[2].clone(),
        ]);
        let dry = vec![[0.4; 2]; 2048];
        let mut first = dry.clone();
        c.process(&mut first, 120);
        c.slots.swap(0, 1);
        let mut second = dry.clone();
        c.process(&mut second, 120);
        assert!((first[500][0] - second[500][0]).abs() > 0.1);
        c.bypass = true;
        let mut same = dry.clone();
        c.process(&mut same, 120);
        assert_eq!(same, dry);
        c.bypass = false;
        for slot in &mut c.slots {
            slot.bypass = true;
        }
        c.process(&mut same, 120);
        assert_eq!(same, dry);
        c.slots[0].effect = Effect::Delay {
            time: 0,
            sync: false,
            steps: 1,
            feedback: 100,
            mix: 75,
        };
        assert!(c.validate().is_err());
        let too_many = vec![Effect::defaults()[0].clone(); MAX_SLOTS + 1];
        assert!(chain(&too_many).validate().is_err());
    }
    #[test]
    fn wet_mix_persists_and_meters_follow_inserts() {
        let mut song = Song {
            bars: 2,
            ..Default::default()
        };
        let kick = ch_id(&song, 0);
        song.patterns[0].notes_mut(kick).push(note(15));
        let dry = song.render(None);
        song.mixer_tracks[0].inserts = chain(&[Effect::Delay {
            time: 250,
            feedback: 0,
            mix: 100,
            sync: false,
            steps: 1,
        }]);
        let delayed = song.mix(None);
        assert!(delayed.samples[..192000].iter().all(|s| *s == 0.));
        assert!(delayed.samples[192000..].iter().any(|s| s.abs() > 0.01));
        assert!(delayed.meters[100][0][0] > 0.);
        song.master_inserts = chain(&Effect::defaults());
        let wet = song.mix(None);
        let reopened = Song::load(&song.save()).unwrap();
        assert_eq!(reopened, song);
        assert_eq!(reopened.render(None), wet.samples);
        assert_ne!(wet.samples, delayed.samples);
        assert_eq!(
            oxyloops_engine::stereo_wav(&wet.samples),
            oxyloops_engine::stereo_wav(&reopened.render(None))
        );
        song.mixer_tracks[0].inserts.bypass = true;
        song.master_inserts.bypass = true;
        assert_eq!(song.render(None), dry);
    }
}

#[test]
fn song_loop_bars_and_clamp_loop_range() {
    let mut song = Song {
        bars: 8,
        ..Default::default()
    };
    assert_eq!(song.song_loop_bars(), (0, 8));
    song.set_loop_range(Some((2, 6)));
    assert_eq!(song.loop_range, Some((2, 6)));
    assert_eq!(song.song_loop_bars(), (2, 4));
    song.validate().unwrap();

    song.bars = 4;
    song.clamp_loop_range();
    assert_eq!(song.loop_range, Some((2, 4)));
    assert_eq!(song.song_loop_bars(), (2, 2));
    song.validate().unwrap();

    song.bars = 2;
    song.clamp_loop_range();
    assert_eq!(song.loop_range, None);
    assert_eq!(song.song_loop_bars(), (0, 2));
    song.validate().unwrap();

    song.set_loop_range(Some((5, 3)));
    assert_eq!(song.loop_range, None);
    song.set_loop_range(Some((1, 9)));
    assert_eq!(song.loop_range, Some((1, 2)));
    song.validate().unwrap();
}

#[test]
fn clip_trim_left_resize_right_and_split_clip_by_channel() {
    let mut song = Song {
        bars: 4,
        playlist_tracks: vec![PlaylistTrack {
            name: "Track 1".into(),
            mute: false,
        }],
        ..Default::default()
    };
    let kick = ch_id(&song, 0);
    let snare = ch_id(&song, 1);
    let bass = ch_id(&song, 6);
    song.patterns[0].tracks.insert(kick, vec![note(0), note(8)]);
    song.patterns[0]
        .tracks
        .insert(snare, vec![note(4), note(12)]);
    song.patterns[0].tracks.insert(
        bass,
        vec![Note {
            tick: 2 * TICKS_PER_STEP as u32,
            pitch: BASS_ROOT_PITCH + 5,
            length: 4 * TICKS_PER_STEP as u32,
            velocity: 80,
            pan: 0,
            slide: false,
        }],
    );

    let clip_id = song.clips[0].id;
    song.clips[0].start_step = 4;
    song.clips[0].length_steps = 16;
    song.clips[0].offset_steps = 0;

    // Trim left backward (wraps offset via rem_euclid) and forward.
    song.trim_clip_left_from(clip_id, 4, 20, 0, 2);
    assert_eq!(song.clips[0].start_step, 2);
    assert_eq!(song.clips[0].length_steps, 18);
    assert_eq!(song.clips[0].offset_steps, 14);
    song.validate().unwrap();

    song.trim_clip_left_from(clip_id, 4, 20, 0, 8);
    assert_eq!(song.clips[0].start_step, 8);
    assert_eq!(song.clips[0].length_steps, 12);
    assert_eq!(song.clips[0].offset_steps, 4);
    song.validate().unwrap();

    // Never shrink below 1 step.
    song.trim_clip_left_from(clip_id, 4, 20, 0, 25);
    assert_eq!(song.clips[0].start_step, 19);
    assert_eq!(song.clips[0].length_steps, 1);

    // Restore to a multi-pattern tiled, offset clip spanning into bar 3.
    song.trim_clip_left_from(clip_id, 4, 20, 0, 4);
    song.resize_clip_right(clip_id, 40);
    assert_eq!(song.clips[0].length_steps, 36);
    assert_eq!(song.bars, 4);
    song.resize_clip_right(clip_id, 80);
    assert_eq!(song.clips[0].length_steps, 76);
    assert_eq!(song.bars, 5);
    song.resize_clip_right(clip_id, 40);
    assert_eq!(song.clips[0].length_steps, 36);
    song.clips[0].offset_steps = 4;
    song.validate().unwrap();

    let before = song.render(None);
    let created = song.split_clip_by_channel(clip_id);
    assert_eq!(created.len(), 3);
    assert_eq!(song.playlist_tracks.len(), 3);
    assert_eq!(song.clips.len(), 3);
    song.validate().unwrap();
    let after = song.render(None);
    assert_eq!(before.len(), after.len());
    let max_diff = before
        .iter()
        .zip(&after)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(max_diff < 1e-5, "max diff after split was {max_diff}");
}

mod live {
    use super::*;
    use crate::{
        effects::{Effect, Insert},
        realtime::{BLOCK, Command, LiveEngine, UpdatePreparer},
    };

    fn render_frames(engine: &mut LiveEngine, total_frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(total_frames * 2);
        let mut buf = [[0f32; 2]; BLOCK];
        let mut left = total_frames;
        while left > 0 {
            let n = left.min(BLOCK);
            engine.render_block(&mut buf[..n]);
            for frame in &buf[..n] {
                out.extend_from_slice(frame);
            }
            left -= n;
        }
        out
    }

    #[test]
    fn command_encoding_round_trip() {
        let commands = [
            Command::SetPlaying(true),
            Command::SetPlaying(false),
            Command::Stop,
            Command::SeekPhase(0.375),
            Command::SetMode {
                pattern_mode: true,
                pattern_index: 63,
            },
            Command::LiveNoteOn {
                lane: 31,
                pitch: 127,
                velocity: 95,
                dry: false,
            },
            Command::LiveNoteOn {
                lane: 0,
                pitch: 60,
                velocity: 100,
                dry: true,
            },
            Command::LiveNoteOff {
                lane: 31,
                pitch: 127,
            },
            Command::ReleaseAllLive,
            Command::StartDryPreview,
            Command::StopDryPreview,
            Command::AuditionNote {
                lane: 12,
                pitch: 72,
                velocity: 85,
            },
        ];
        for cmd in commands {
            assert_eq!(Command::decode(cmd.encode()), Some(cmd));
        }
        assert_eq!(Command::decode(0), None);
        assert_eq!(Command::decode(99), None);
        assert_eq!(Command::decode(5 | (32 << 8)), None);
        assert_eq!(Command::decode(5 | (128 << 16)), None);
        assert_eq!(Command::decode(4 | (64 << 16)), None);
        assert_eq!(Command::decode(10 | (32 << 8)), None);
        assert_eq!(
            Command::decode(3 | (u64::from(f32::NAN.to_bits()) << 32)),
            None
        );
    }

    fn assert_live_offline_parity(song: Song, label: &str) {
        song.validate().unwrap();
        let offline = song.render(None);
        let loop_frames = frames(song.bpm) * song.bars;
        let mut engine = LiveEngine::new(song);
        engine.apply_command(Command::SetPlaying(true));
        let _ = render_frames(&mut engine, loop_frames);
        let live = render_frames(&mut engine, loop_frames);
        assert_eq!(live.len(), offline.len());
        let max_diff = live
            .iter()
            .zip(&offline)
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        assert!(max_diff < 1e-4, "{label}: max diff was {max_diff}");
    }

    #[test]
    fn dry_block_parity_with_offline_render_dynamic_and_clips() {
        let mut song = Song {
            bars: 3,
            bpm: 120,
            swing: 25,
            ..Default::default()
        };
        let extra = song.add_channel(Generator::Keys).unwrap();
        assert_eq!(extra, 8);
        let c0 = ch_id(&song, 0);
        let c1 = ch_id(&song, 1);
        let c6 = ch_id(&song, 6);
        let c8 = ch_id(&song, extra);

        // Multi-bar pattern with pitched drum, sub-bar clip, and 9th channel.
        song.patterns[0].bars = 2;
        song.patterns[0].tracks.insert(c0, vec![note(0), note(15)]);
        song.channels[0].pan = -40;
        song.channels[0].volume.set(0, 30);
        song.channels[0].volume.set(1, 100);
        song.channels[0].volume.set(2, 50);

        let wav = oxyloops_engine::stereo_wav(&[0.35, -0.25, 0.2, -0.4, 0.1, 0.3]);
        song.channels[1].sample = Some(Sample::from_wav("hit.wav".into(), &wav).unwrap());
        song.patterns[0].tracks.insert(c1, vec![note(4), note(18)]);

        song.patterns[0].tracks.insert(
            c6,
            vec![Note {
                tick: 0,
                pitch: BASS_ROOT_PITCH + 7,
                length: 4 * TICKS_PER_STEP as u32,
                velocity: 80,
                pan: 0,
                slide: false,
            }],
        );
        song.patterns[0].tracks.insert(
            c8,
            vec![Note {
                tick: 2 * TICKS_PER_STEP as u32,
                pitch: ROOT_PITCH + 4,
                length: 3 * TICKS_PER_STEP as u32,
                velocity: 75,
                pan: 0,
                slide: false,
            }],
        );
        song.channels[extra].pan = 55;
        // Sub-bar tiled clip beyond pattern length.
        song.clips[0].start_step = 4;
        song.clips[0].length_steps = 40;
        song.master = 90;
        assert_live_offline_parity(song, "dry_dynamic_clips");
    }

    #[test]
    fn choke_groups_cut_voices_in_offline_and_live() {
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        let wav = oxyloops_engine::wav(&vec![0.5; 48000]);
        let sample = Sample::from_wav("long_hat.wav".into(), &wav).unwrap();
        song.channels[3].sample = Some(sample); // Open hat
        song.channels[3].cut_by = 1;
        song.channels[2].cut = 1; // Closed hat chokes open hat

        let open = ch_id(&song, 3);
        let closed = ch_id(&song, 2);
        song.patterns[0].tracks.insert(open, vec![note(0)]);
        song.patterns[0].tracks.insert(closed, vec![note(4)]);

        let mix = song.render(None);
        let step4 = frames(120) / STEPS * 4 * 2;
        // After 4ms choke fade + margin, the open hat DC level is gone (only closed hat decays).
        let unchoked = {
            let mut s2 = song.clone();
            s2.channels[3].cut_by = 0;
            s2.render(None)
        };
        let tail_start = step4 + 4000 * 2;
        let choked_energy: f32 = mix[tail_start..tail_start + 4000]
            .iter()
            .map(|x| x.abs())
            .sum();
        let unchoked_energy: f32 = unchoked[tail_start..tail_start + 4000]
            .iter()
            .map(|x| x.abs())
            .sum();
        assert!(
            choked_energy < unchoked_energy * 0.25,
            "choked={choked_energy}, unchoked={unchoked_energy}"
        );
        // Muting the cutter prevents choking audible targets.
        let mut muted_cutter = song.clone();
        muted_cutter.channels[2].mute = true;
        let muted_mix = muted_cutter.render(None);
        assert!(muted_mix[tail_start] > 0.2);

        assert_live_offline_parity(song, "choke_groups");
    }

    #[test]
    fn dahdsr_sampler_envelope_shapes_attack_sustain_release() {
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        let wav = oxyloops_engine::wav(&vec![0.8; 48000]);
        song.channels[7].sample = Some(Sample::from_wav("tone.wav".into(), &wav).unwrap());
        song.channels[7].envelope = synth::Envelope {
            enabled: true,
            delay_ms: 0,
            attack_ms: 50,
            hold_ms: 0,
            decay_ms: 50,
            sustain: 50,
            release_ms: 100,
        };
        let keys = ch_id(&song, 7);
        song.patterns[0].tracks.insert(
            keys,
            vec![Note {
                tick: 0,
                pitch: ROOT_PITCH,
                length: 4 * TICKS_PER_STEP as u32, // 0.5 s = 24000 frames
                velocity: 100,
                pan: 0,
                slide: false,
            }],
        );
        let mix = song.render(None);
        // Attack starts low and ramps up.
        assert!(mix[0].abs() < mix[2000 * 2].abs());
        // Release tail continues past gate end (24000 frames) and fades to zero.
        assert!(mix[25000 * 2].abs() > 0.05);
        assert!(mix[32000 * 2].abs() < 1e-4);
        assert_live_offline_parity(song, "dahdsr_sampler");
    }

    #[test]
    fn three_osc_synth_filter_presets_and_live_parity() {
        for (preset, name) in synth::SynthPreset::ALL {
            let (patch, env) = preset.apply();
            patch.validate().unwrap();
            env.validate().unwrap();
            let mut voice = synth::SynthVoice::new(patch, &env, 60, 0, RATE / 4);
            let mut rendered = Vec::new();
            while let Some(f) = voice.next_frame() {
                rendered.push(f);
            }
            assert!(!rendered.is_empty(), "preset {name} was silent");
            assert!(
                rendered.iter().flatten().all(|x| x.is_finite()),
                "preset {name} produced non-finite sample"
            );
            assert!(
                rendered.iter().flatten().any(|x| x.abs() > 0.01),
                "preset {name} had near-zero output"
            );
        }

        // Exercise all waves & filter modes directly.
        for (wave, _) in synth::Wave::ALL {
            for (mode, _) in synth::FilterMode::ALL {
                let mut patch = synth::SynthPatch::default();
                patch.oscs[0].wave = wave;
                patch.oscs[1].level = 0;
                patch.oscs[2].level = 0;
                patch.filter.mode = mode;
                patch.validate().unwrap();
                let mut voice =
                    synth::SynthVoice::new(patch, &synth::Envelope::synth_default(), 64, 0, 512);
                let mut any = false;
                for _ in 0..512 {
                    if let Some(f) = voice.next_frame() {
                        assert!(f[0].is_finite() && f[1].is_finite());
                        any |= f[0].abs() > 1e-4;
                    }
                }
                assert!(any);
            }
        }

        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        let synth_idx = song.add_channel(Generator::Synth).unwrap();
        let sid = ch_id(&song, synth_idx);
        song.patterns[0].tracks.insert(
            sid,
            vec![
                Note {
                    tick: 0,
                    pitch: 48,
                    length: 4 * TICKS_PER_STEP as u32,
                    velocity: 90,
                    pan: -30,
                    slide: false,
                },
                Note {
                    tick: 8 * TICKS_PER_STEP as u32,
                    pitch: 64,
                    length: 4 * TICKS_PER_STEP as u32,
                    velocity: 85,
                    pan: 40,
                    slide: false,
                },
            ],
        );
        // Reject invalid synth parameters.
        let mut bad = song.clone();
        bad.channels[synth_idx].synth.filter.cutoff = 10;
        assert!(bad.validate().is_err());

        assert_live_offline_parity(song, "three_osc_synth");
    }

    #[test]
    fn slide_notes_triplets_and_per_note_pan_parity() {
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        let synth_idx = song.add_channel(Generator::Synth).unwrap();
        let sid = ch_id(&song, synth_idx);
        let keys = ch_id(&song, 7);
        // Triplet 1/8 notes = 16 ticks apart (192 / 12 = 16), plus per-note pan and slide glide.
        song.patterns[0].tracks.insert(
            sid,
            vec![
                Note {
                    tick: 0,
                    pitch: 48,
                    length: 12 * TICKS_PER_STEP as u32,
                    velocity: 90,
                    pan: -100,
                    slide: false,
                },
                Note {
                    tick: 4 * TICKS_PER_STEP as u32,
                    pitch: 60,
                    length: 4 * TICKS_PER_STEP as u32,
                    velocity: 90,
                    pan: 0,
                    slide: true,
                },
            ],
        );
        song.patterns[0].tracks.insert(
            keys,
            vec![
                Note {
                    tick: 0,
                    pitch: 60,
                    length: 16,
                    velocity: 85,
                    pan: -100,
                    slide: false,
                },
                Note {
                    tick: 16,
                    pitch: 64,
                    length: 16,
                    velocity: 85,
                    pan: 100,
                    slide: false,
                },
                Note {
                    tick: 32,
                    pitch: 67,
                    length: 16,
                    velocity: 85,
                    pan: 0,
                    slide: false,
                },
            ],
        );
        assert_live_offline_parity(song, "slide_triplet_pan");
    }

    #[test]
    fn loop_boundary_pattern_mode_and_channel_reorder() {
        let mut song = Song {
            bars: 2,
            ..Default::default()
        };
        let kick = ch_id(&song, 0);
        song.patterns[0].notes_mut(kick).push(note(15));
        let pat2 = song.add_pattern(2).unwrap();
        song.patterns[pat2].notes_mut(kick).push(note(0));
        let mut preparer = UpdatePreparer::new(&song);
        let mut engine = LiveEngine::new(song.clone());
        engine.apply_command(Command::SetPlaying(true));
        let bar = frames(120);
        let first = render_frames(&mut engine, bar);
        let second = render_frames(&mut engine, bar);
        assert!(first.iter().any(|s| s.abs() > 0.01));
        assert!(second[..512].iter().any(|s| s.abs() > 0.01));

        // Reorder and delete channel mid-playback without panicking.
        song.move_channel(0, 3);
        let mut update = preparer.prepare(song.clone());
        engine.apply_update(&mut update);
        preparer.confirm(update.applied_kinds);
        let after_move = render_frames(&mut engine, 512);
        assert!(after_move.iter().all(|s| s.is_finite()));

        engine.apply_command(Command::SetMode {
            pattern_mode: true,
            pattern_index: pat2 as u8,
        });
        assert_eq!(engine.loop_len(), bar * 2);
        let report = engine.render_block(&mut [[0.; 2]; BLOCK]);
        assert_eq!(report.loop_len, bar * 2);
        assert!(report.playing);
    }

    #[test]
    fn live_edit_preserves_reverb_tail_and_updates_insert_order_bypass() {
        let mut song = Song::default();
        song.master_inserts.slots = vec![Insert {
            bypass: false,
            effect: Effect::Reverb {
                decay: 1200,
                damping: 35,
                mix: 80,
            },
        }];
        let mut preparer = UpdatePreparer::new(&song);
        let mut engine = LiveEngine::new(song.clone());
        engine.apply_command(Command::LiveNoteOn {
            lane: 0,
            pitch: 0,
            velocity: 100,
            dry: false,
        });
        let _ = render_frames(&mut engine, RATE / 4);

        let mut tweaked = song.clone();
        tweaked.master_inserts.slots[0].effect = Effect::Reverb {
            decay: 1800,
            damping: 20,
            mix: 100,
        };
        let mut update = preparer.prepare(tweaked.clone());
        assert!(update.new_reverbs.is_empty());
        engine.apply_update(&mut update);
        preparer.confirm(update.applied_kinds);
        let tail = render_frames(&mut engine, RATE / 8);
        assert!(tail.iter().any(|s| s.abs() > 0.01));

        let mut chained = tweaked;
        chained.master_inserts.slots.push(Insert {
            bypass: false,
            effect: Effect::Eq {
                low: 9,
                mid: -3,
                high: 6,
            },
        });
        chained.master_inserts.slots.swap(0, 1);
        let mut update = preparer.prepare(chained.clone());
        assert_eq!(update.new_reverbs.len(), 1);
        engine.apply_update(&mut update);
        preparer.confirm(update.applied_kinds);
        assert_eq!(update.trash_reverbs.len(), 1);

        let reopened = Song::load(&chained.save()).unwrap();
        assert_eq!(reopened, chained);
        chained.master_inserts.bypass = true;
        let mut bypass_update = preparer.prepare(chained);
        engine.apply_update(&mut bypass_update);
        preparer.confirm(bypass_update.applied_kinds);
        let quiet = render_frames(&mut engine, RATE / 2);
        assert!(quiet.last().copied().unwrap_or(1.).abs() < 1e-4);
    }

    #[test]
    fn live_note_on_off_during_playback_and_dry_preview() {
        let mut song = Song::default();
        song.channels[7].mute = true;
        song.master = 0;
        let mut engine = LiveEngine::new(song);
        engine.apply_command(Command::SetPlaying(true));
        engine.apply_command(Command::LiveNoteOn {
            lane: 7,
            pitch: 12,
            velocity: 90,
            dry: false,
        });
        let _ = render_frames(&mut engine, 512);
        engine.apply_command(Command::LiveNoteOff { lane: 7, pitch: 12 });
        let after = render_frames(&mut engine, 2048);
        assert!(after.iter().all(|&s| s == 0.));

        let wav = oxyloops_engine::wav(&vec![0.5; 2000]);
        let mut preview = Some(Sample::from_wav("preview.wav".into(), &wav).unwrap());
        engine.apply_command(Command::SetPlaying(false));
        engine.set_dry_sample(&mut preview);
        let mut buf = [[0f32; 2]; BLOCK];
        let report = engine.render_block(&mut buf);
        assert!(buf.iter().any(|f| f[0] > 0.2 && f[1] > 0.2));
        assert!(report.preview_phase.is_some());
        let _ = render_frames(&mut engine, 2500);
        let done = engine.render_block(&mut buf);
        assert!(done.preview_phase.is_none());
    }

    #[test]
    fn extreme_tempos_and_sync_delay() {
        for bpm in [40, 240] {
            let mut song = Song {
                bpm,
                bars: 1,
                ..Default::default()
            };
            let kick = ch_id(&song, 0);
            song.patterns[0].notes_mut(kick).push(note(0));
            song.master_inserts.slots.push(Insert {
                bypass: false,
                effect: Effect::Delay {
                    time: 1500,
                    feedback: 60,
                    mix: 50,
                    sync: true,
                    steps: 8,
                },
            });
            let mut engine = LiveEngine::new(song);
            engine.apply_command(Command::SetPlaying(true));
            let audio = render_frames(&mut engine, 2048);
            assert!(audio.iter().all(|s| s.is_finite()));
        }
    }

    #[test]
    fn v6_migration_and_v7_round_trip() {
        assert_eq!(fader_to_gain(0), 0.);
        assert_eq!(fader_to_gain(100), 1.);
        assert!((fader_to_gain(125) - 10f32.powf(6. / 20.)).abs() < 1e-4);
        assert_eq!(normalized_to_fader_gain(0.8), 1.);
        assert!((normalized_to_fader_gain(1.0) - fader_to_gain(125)).abs() < 1e-5);
        assert_eq!(format_db(0), "-inf");
        assert_eq!(format_db(100), "0.0 dB");
        assert_eq!(format_db(125), "+6.0 dB");

        let base = Song::default();
        let (sub_patch, sub_env) = synth::SynthPreset::SubBass.apply();
        let eq_chain = effects::Chain {
            bypass: false,
            slots: vec![effects::Insert {
                bypass: false,
                effect: effects::Effect::Eq {
                    low: 3,
                    mid: 0,
                    high: -2,
                },
            }],
        };
        let v6_channels: Vec<serde_json::Value> = base
            .channels
            .iter()
            .enumerate()
            .map(|(i, c)| {
                serde_json::json!({
                    "id": c.id,
                    "name": c.name,
                    "color": c.color,
                    "generator": if i == 6 { Generator::Synth } else { c.generator },
                    "inserts": if i == 0 { eq_chain.clone() } else { effects::Chain::default() },
                    "sample": c.sample,
                    "volume": c.volume,
                    "level": if i == 0 { 72 } else { 80 },
                    "pan": if i == 6 { -25 } else { 0 },
                    "mute": i == 1,
                    "solo": false,
                    "tune": c.tune,
                    "decay": c.decay,
                    "cut": if i == 2 { 1 } else { 0 },
                    "cut_by": if i == 3 { 1 } else { 0 },
                    "envelope": if i == 6 { sub_env } else { c.envelope },
                    "synth": if i == 6 { sub_patch } else { c.synth },
                })
            })
            .collect();
        let syn_id = ch_id(&base, 6);
        let v6 = serde_json::json!({
            "version": 6,
            "master_inserts": {"bypass": false, "slots": []},
            "master": 95,
            "bpm": 128,
            "swing": 12,
            "bars": 1,
            "loop_range": null,
            "channels": v6_channels,
            "patterns": [{
                "id": 1,
                "name": "V6 Pat",
                "color": 2,
                "bars": 1,
                "tracks": {
                    syn_id.to_string(): [
                        {"tick": 0, "pitch": 48, "length": 48, "velocity": 90, "pan": -20, "slide": false},
                        {"tick": 24, "pitch": 60, "length": 24, "velocity": 80, "pan": 0, "slide": true},
                    ]
                }
            }],
            "playlist_tracks": [{"name": "Track 1", "mute": false}],
            "clips": [{"id": 1, "pattern_id": 1, "track": 0, "start_step": 0, "length_steps": 16, "offset_steps": 0, "muted": false}],
            "next_id": 100
        });

        let migrated = Song::load(v6.to_string().as_bytes()).unwrap();
        assert_eq!(migrated.version(), 9);
        assert_eq!(migrated.mixer_tracks.len(), 8);
        assert_eq!(migrated.mixer_tracks[0].level, 72);
        assert_eq!(migrated.mixer_tracks[0].inserts, eq_chain);
        assert!(migrated.mixer_tracks[1].mute);
        assert_eq!(migrated.mixer_tracks[6].pan, -25);
        for ch in &migrated.channels {
            assert_eq!(ch.level, 100);
            assert_eq!(ch.pan, 0);
            assert!(!ch.mute);
            assert!(!ch.solo);
        }
        assert_eq!(migrated.channels[2].cut, 1);
        assert_eq!(migrated.channels[3].cut_by, 1);
        assert_eq!(migrated.channels[6].generator, Generator::Synth);
        assert_eq!(migrated.channels[6].synth, sub_patch);
        assert_eq!(migrated.patterns[0].notes(syn_id).len(), 2);
        assert!(migrated.patterns[0].notes(syn_id)[1].slide);
        assert_eq!(Song::load(&migrated.save()).unwrap(), migrated);
    }

    #[test]
    fn routable_mixer_buses_sends_and_cycle_rejection() {
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        let drum_bus = song.add_mixer_track(Some("Drum Bus".into())).unwrap();
        let rev_bus = song.add_mixer_track(Some("Reverb".into())).unwrap();
        let drum_id = song.mixer_tracks[drum_bus].id;
        let rev_id = song.mixer_tracks[rev_bus].id;
        let kick_trk = song.mixer_tracks[0].id;
        let snare_trk = song.mixer_tracks[1].id;

        // Route Kick and Snare exclusively into Drum Bus, then send Drum Bus -> Reverb.
        song.mixer_tracks[0].to_master = false;
        song.mixer_tracks[1].to_master = false;
        song.set_send(kick_trk, drum_id, 100, false).unwrap();
        song.set_send(snare_trk, drum_id, 100, false).unwrap();
        song.set_send(drum_id, rev_id, 50, false).unwrap();
        song.mixer_tracks[rev_bus].inserts.slots.push(Insert {
            bypass: false,
            effect: Effect::Reverb {
                decay: 600,
                damping: 40,
                mix: 100,
            },
        });
        let kick_id = ch_id(&song, 0);
        let snare_id = ch_id(&song, 1);
        song.patterns[0].tracks.insert(kick_id, vec![note(0)]);
        song.patterns[0].tracks.insert(snare_id, vec![note(8)]);

        let order = song.mixer_topological_order().unwrap();
        let pos = |idx: usize| order.iter().position(|&x| x == idx).unwrap();
        assert!(pos(0) < pos(drum_bus));
        assert!(pos(1) < pos(drum_bus));
        assert!(pos(drum_bus) < pos(rev_bus));

        // Self, direct, and transitive cycles are rejected by both set_send and validate().
        assert!(song.set_send(kick_trk, kick_trk, 50, false).is_err());
        assert!(song.set_send(drum_id, kick_trk, 50, false).is_err());
        assert!(song.set_send(rev_id, kick_trk, 50, false).is_err());
        let mut cyclic = song.clone();
        cyclic.mixer_tracks[rev_bus].sends.push(SendRoute {
            to_track: kick_trk,
            amount: 50,
            sidechain: false,
        });
        assert!(cyclic.validate().is_err());

        // Muting Drum Bus silences Kick/Snare on master since to_master is false.
        let mut muted_bus = song.clone();
        muted_bus.mixer_tracks[drum_bus].mute = true;
        assert!(muted_bus.render(None).iter().all(|&x| x == 0.));

        // Parity on routed DAG with reverb send bus (disable reverb for tight < 1e-4 test,
        // or use dry gain send so warm-up lengths are identical).
        song.mixer_tracks[rev_bus].inserts.slots.clear();
        assert_live_offline_parity(song.clone(), "routable_mixer_dag");

        // Deleting a mixer track reassigns routed channels and strips sends/auto clips.
        song.add_auto_clip(
            AutomationTarget::TrackLevel { track_id: rev_id },
            1,
            0,
            16,
            0.5,
        );
        song.channels[0].mixer_track = rev_id;
        assert!(song.remove_mixer_track(rev_bus));
        assert_eq!(song.channels[0].mixer_track, song.mixer_tracks[0].id);
        assert!(song.auto_clips.is_empty());
        assert!(
            song.mixer_tracks[drum_bus]
                .sends
                .iter()
                .all(|s| s.to_track != rev_id)
        );
        song.validate().unwrap();
    }

    #[test]
    fn sidechain_compressor_ducks_target_track_in_live_and_offline() {
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        let wav = oxyloops_engine::wav(&vec![0.6; 48000]);
        song.channels[6].sample = Some(Sample::from_wav("bass_pad.wav".into(), &wav).unwrap());
        let kick_id = ch_id(&song, 0);
        let bass_id = ch_id(&song, 6);
        song.patterns[0]
            .tracks
            .insert(kick_id, vec![note(0), note(8)]);
        song.patterns[0].tracks.insert(
            bass_id,
            vec![Note {
                tick: 0,
                pitch: ROOT_PITCH,
                length: TICKS_PER_BAR as u32,
                velocity: 100,
                pan: 0,
                slide: false,
            }],
        );
        let kick_trk = song.mixer_tracks[0].id;
        let bass_trk = song.mixer_tracks[6].id;
        song.set_send(kick_trk, bass_trk, 100, true).unwrap();
        song.mixer_tracks[6].inserts.slots.push(Insert {
            bypass: false,
            effect: Effect::Compressor {
                threshold: -36,
                ratio: 10,
                attack: 2,
                release: 120,
                makeup: 0,
                sidechain: true,
            },
        });

        // Solo Bass track: Kick must NOT leak to Master, yet Bass must still duck strongly.
        song.mixer_tracks[6].solo = true;
        let ducked = song.render(None);

        let mut dry_song = song.clone();
        dry_song.mixer_tracks[6].inserts.bypass = true;
        let unducked = dry_song.render(None);

        let energy = |buf: &[f32]| -> f32 { buf[1000 * 2..4000 * 2].iter().map(|s| s.abs()).sum() };
        let e_duck = energy(&ducked);
        let e_dry = energy(&unducked);
        assert!(
            e_duck < e_dry * 0.5,
            "expected sidechain ducking: ducked={e_duck}, unducked={e_dry}"
        );
        // Kick track alone (Bass muted) must not leak via the sidechain send.
        let mut sc_only = song.clone();
        sc_only.channels[6].mute = true;
        assert!(sc_only.render(None).iter().all(|&s| s == 0.));

        assert_live_offline_parity(song, "sidechain_ducking_solo");
    }

    #[test]
    fn parametric_eq_saturator_and_filter_dsp_and_live_parity() {
        // Parametric EQ: verify steady-state sine gain at 1000 Hz matches RBJ response curve (< 0.5 dB).
        let mut bands = effects::EqBand::DEFAULT_SEVEN;
        bands[0].enabled = true; // 35 Hz low cut
        bands[3].freq = 1000;
        bands[3].gain_db = 9;
        bands[3].q_x10 = 15;
        let expected_db = effects::parametric_eq_response_db(&bands, 1000.);
        let mut sine: Vec<[f32; 2]> = (0..8192)
            .map(|i| {
                let s = (std::f32::consts::TAU * 1000. * i as f32 / RATE as f32).sin() * 0.1;
                [s, s]
            })
            .collect();
        let eq_chain = effects::Chain {
            bypass: false,
            slots: vec![Insert {
                bypass: false,
                effect: Effect::ParametricEq { bands },
            }],
        };
        eq_chain.process(&mut sine, 120);
        let peak = sine[4096..].iter().map(|f| f[0].abs()).fold(0f32, f32::max);
        let measured_db = 20. * (peak / 0.1).log10();
        assert!(
            (measured_db - expected_db).abs() < 0.5,
            "measured={measured_db:.2} dB, expected={expected_db:.2} dB"
        );

        // Saturator: wet=0 is exact bypass; drive>0 shapes waveform harmonics.
        let src: Vec<[f32; 2]> = (0..1024)
            .map(|i| {
                let s = (std::f32::consts::TAU * 220. * i as f32 / RATE as f32).sin() * 0.5;
                [s, s]
            })
            .collect();
        let mut dry_sat = src.clone();
        effects::Chain {
            bypass: false,
            slots: vec![Insert {
                bypass: false,
                effect: Effect::Saturator {
                    drive: 80,
                    tone: 0,
                    output: 0,
                    mix: 0,
                },
            }],
        }
        .process(&mut dry_sat, 120);
        assert_eq!(dry_sat, src);
        let mut wet_sat = src.clone();
        effects::Chain {
            bypass: false,
            slots: vec![Insert {
                bypass: false,
                effect: Effect::Saturator {
                    drive: 80,
                    tone: 25,
                    output: 0,
                    mix: 100,
                },
            }],
        }
        .process(&mut wet_sat, 120);
        assert!(
            wet_sat
                .iter()
                .zip(&src)
                .any(|(a, b)| (a[0] - b[0]).abs() > 0.05)
        );

        // Filter: LowPass attenuates high freq; HighPass attenuates low freq; BandPass passes center.
        let high_sig: Vec<[f32; 2]> = (0..4096)
            .map(|i| {
                let s = (std::f32::consts::TAU * 8000. * i as f32 / RATE as f32).sin() * 0.4;
                [s, s]
            })
            .collect();
        let mut lp = high_sig.clone();
        effects::Chain {
            bypass: false,
            slots: vec![Insert {
                bypass: false,
                effect: Effect::Filter {
                    mode: synth::FilterMode::LowPass,
                    cutoff: 400,
                    resonance: 10,
                    drive: 0,
                    mix: 100,
                },
            }],
        }
        .process(&mut lp, 120);
        assert!(lp[2048..].iter().map(|f| f[0].abs()).fold(0., f32::max) < 0.05);

        let low_sig: Vec<[f32; 2]> = (0..4096)
            .map(|i| {
                let s = (std::f32::consts::TAU * 80. * i as f32 / RATE as f32).sin() * 0.4;
                [s, s]
            })
            .collect();
        let mut hp = low_sig.clone();
        effects::Chain {
            bypass: false,
            slots: vec![Insert {
                bypass: false,
                effect: Effect::Filter {
                    mode: synth::FilterMode::HighPass,
                    cutoff: 2000,
                    resonance: 10,
                    drive: 0,
                    mix: 100,
                },
            }],
        }
        .process(&mut hp, 120);
        assert!(hp[2048..].iter().map(|f| f[0].abs()).fold(0., f32::max) < 0.05);

        let mut bp = low_sig;
        effects::Chain {
            bypass: false,
            slots: vec![Insert {
                bypass: false,
                effect: Effect::Filter {
                    mode: synth::FilterMode::BandPass,
                    cutoff: 80,
                    resonance: 20,
                    drive: 0,
                    mix: 100,
                },
            }],
        }
        .process(&mut bp, 120);
        assert!(bp[2048..].iter().map(|f| f[0].abs()).fold(0., f32::max) > 0.15);

        // Full song parity with Parametric EQ + Saturator + Filter inserts.
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        let kick = ch_id(&song, 0);
        song.patterns[0].tracks.insert(kick, vec![note(0), note(8)]);
        song.mixer_tracks[0].inserts.slots = vec![
            Insert {
                bypass: false,
                effect: Effect::ParametricEq { bands },
            },
            Insert {
                bypass: false,
                effect: Effect::Saturator {
                    drive: 45,
                    tone: -20,
                    output: -1,
                    mix: 75,
                },
            },
            Insert {
                bypass: false,
                effect: Effect::Filter {
                    mode: synth::FilterMode::LowPass,
                    cutoff: 2800,
                    resonance: 30,
                    drive: 15,
                    mix: 85,
                },
            },
        ];
        assert_live_offline_parity(song, "peq_sat_filter");
    }

    #[test]
    fn universal_automation_clips_modulate_mixer_synth_and_inserts_with_parity() {
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        let synth_idx = song.add_channel(Generator::Synth).unwrap();
        let syn_ch = ch_id(&song, synth_idx);
        let syn_trk = song.channels[synth_idx].mixer_track;
        let syn_trk_idx = song.mixer_track_index(syn_trk).unwrap();
        let aux_idx = song.add_mixer_track(Some("Aux".into())).unwrap();
        let aux_id = song.mixer_tracks[aux_idx].id;

        song.patterns[0].tracks.insert(
            syn_ch,
            vec![Note {
                tick: 0,
                pitch: 48,
                length: TICKS_PER_BAR as u32,
                velocity: 95,
                pan: 0,
                slide: false,
            }],
        );
        song.set_send(syn_trk, aux_id, 50, false).unwrap();
        song.mixer_tracks[syn_trk_idx].inserts.slots = vec![
            Insert {
                bypass: false,
                effect: Effect::Filter {
                    mode: synth::FilterMode::LowPass,
                    cutoff: 2000,
                    resonance: 25,
                    drive: 0,
                    mix: 100,
                },
            },
            Insert {
                bypass: false,
                effect: Effect::ParametricEq {
                    bands: effects::EqBand::DEFAULT_SEVEN,
                },
            },
        ];

        // Tension curve checks (+0.5 bends convex below linear, -0.5 concave above linear).
        let a_id = song
            .add_auto_clip(
                AutomationTarget::TrackLevel { track_id: syn_trk },
                1,
                0,
                16,
                0.2,
            )
            .unwrap();
        let clip = song.auto_clips.iter_mut().find(|c| c.id == a_id).unwrap();
        clip.points[0].value = 0.2;
        clip.points[0].tension = 0.5;
        clip.points[1].value = 0.9;
        let mid_pos = clip.eval_at_tick(96.).unwrap();
        clip.points[0].tension = -0.5;
        let mid_neg = clip.eval_at_tick(96.).unwrap();
        assert!(mid_pos < 0.55 && mid_neg > 0.55);
        clip.muted = true;
        assert_eq!(clip.eval_at_tick(96.), None);
        clip.muted = false;
        clip.points[0].tension = 0.5;

        // Invalid breakpoint rejected by validate().
        let mut bad = song.clone();
        bad.auto_clips[0].points[0].value = 1.5;
        assert!(bad.validate().is_err());

        // Add pan, send, synth cutoff, insert Filter cutoff, insert PEQ gain, and master clips.
        song.add_auto_clip(
            AutomationTarget::TrackPan { track_id: syn_trk },
            2,
            0,
            16,
            0.1,
        )
        .and_then(|id| song.auto_clips.iter_mut().find(|c| c.id == id))
        .unwrap()
        .points[1]
            .value = 0.9;
        song.add_auto_clip(
            AutomationTarget::TrackSend {
                track_id: syn_trk,
                to_track: aux_id,
            },
            3,
            0,
            16,
            0.0,
        )
        .and_then(|id| song.auto_clips.iter_mut().find(|c| c.id == id))
        .unwrap()
        .points[1]
            .value = 0.8;
        song.add_auto_clip(
            AutomationTarget::SynthCutoff { channel_id: syn_ch },
            4,
            0,
            16,
            0.15,
        )
        .and_then(|id| song.auto_clips.iter_mut().find(|c| c.id == id))
        .unwrap()
        .points[1]
            .value = 0.95;
        song.add_auto_clip(
            AutomationTarget::InsertParam {
                track_id: syn_trk,
                slot: 0,
                param: 0,
            },
            5,
            0,
            16,
            0.2,
        )
        .and_then(|id| song.auto_clips.iter_mut().find(|c| c.id == id))
        .unwrap()
        .points[1]
            .value = 0.95;
        song.add_auto_clip(
            AutomationTarget::InsertParam {
                track_id: syn_trk,
                slot: 1,
                param: 3,
            },
            6,
            0,
            16,
            0.35,
        )
        .and_then(|id| song.auto_clips.iter_mut().find(|c| c.id == id))
        .unwrap()
        .points[1]
            .value = 0.75;
        song.add_auto_clip(AutomationTarget::MasterLevel, 7, 0, 16, 0.75)
            .and_then(|id| song.auto_clips.iter_mut().find(|c| c.id == id))
            .unwrap()
            .points[1]
            .value = 0.85;

        let modulated = song.render(None);
        let mut unmod = song.clone();
        for c in &mut unmod.auto_clips {
            c.muted = true;
        }
        assert_ne!(modulated, unmod.render(None));

        assert_live_offline_parity(song, "universal_automation_clips");
    }

    #[test]
    fn v7_migration_and_v8_round_trip() {
        let current = Song {
            bpm: 128,
            ..Default::default()
        };
        let mut v7: serde_json::Value = serde_json::to_value(&current).unwrap();
        v7["version"] = 7.into();
        let obj = v7.as_object_mut().unwrap();
        obj.remove("audio_assets");
        obj.remove("audio_clips");
        obj.remove("midi_mappings");
        let migrated = Song::load(v7.to_string().as_bytes()).unwrap();
        assert_eq!(migrated.version(), 9);
        assert_eq!(migrated.bpm, 128);
        assert!(migrated.audio_assets.is_empty());
        assert!(migrated.audio_clips.is_empty());
        assert!(migrated.midi_mappings.is_empty());
        let saved = migrated.save();
        assert_eq!(Song::load(&saved).unwrap(), migrated);

        // Unsupported version 10 must fail.
        let mut v10 = v7;
        v10["version"] = 10.into();
        assert!(Song::load(v10.to_string().as_bytes()).is_err());
    }

    #[test]
    fn audio_asset_clip_trim_gc_and_live_offline_parity() {
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        song.clips.clear();
        let rate = RATE as u32;
        let len_frames = rate as usize * 2;
        let mut pcm = Vec::with_capacity(len_frames * 2);
        for i in 0..len_frames {
            let t = i as f32 / rate as f32;
            let s = (t * 440. * std::f32::consts::TAU).sin() * 0.4;
            pcm.push((s * 32767.) as i16);
            pcm.push((-s * 32767.) as i16);
        }
        let asset = AudioAsset::from_pcm_i16(0, "Long Sine".into(), rate, 2, pcm).unwrap();
        let trk_id = song.mixer_tracks[6].id;
        let ac_id = song.add_audio_asset_and_clip(asset, 0, trk_id, 0).unwrap();
        song.audio_clips[0].fade_in_ms = 10;
        song.audio_clips[0].fade_out_ms = 15;
        song.mixer_tracks[6].inserts.slots.push(Insert {
            bypass: false,
            effect: Effect::Filter {
                mode: synth::FilterMode::LowPass,
                cutoff: 3200,
                resonance: 10,
                drive: 0,
                mix: 100,
            },
        });

        // Left trim preserves phase offset.
        let orig_end = song.audio_clips[0].start_tick + song.audio_clips[0].length_ticks;
        song.trim_audio_clip_left_from(ac_id, 0, orig_end, 0, 48);
        assert_eq!(song.audio_clips[0].start_tick, 48);
        assert!(song.audio_clips[0].offset_frames > 0);
        song.bars = 1;
        song.audio_clips[0].length_ticks = 96;
        song.validate().unwrap();
        assert_live_offline_parity(song.clone(), "audio_clip_routed");

        // Removing the only clip referencing an asset garbage-collects the asset.
        song.remove_audio_clip(ac_id);
        assert!(song.audio_clips.is_empty());
        assert!(song.audio_assets.is_empty());
    }

    #[test]
    fn midi_codec_smf_round_trip_and_cc_mapping() {
        use crate::midi::{
            MidiCcMapping, MidiMessage, encode_midi_bytes, export_smf, import_smf, parse_midi_bytes,
        };
        // NoteOn vel=0 normalizes to NoteOff.
        assert_eq!(
            parse_midi_bytes(&[0x92, 60, 0]),
            Some(MidiMessage::NoteOff {
                channel: 2,
                pitch: 60
            })
        );
        for msg in [
            MidiMessage::NoteOn {
                channel: 1,
                pitch: 64,
                velocity: 99,
            },
            MidiMessage::NoteOff {
                channel: 1,
                pitch: 64,
            },
            MidiMessage::ControlChange {
                channel: 0,
                controller: 74,
                value: 100,
            },
            MidiMessage::PitchBend {
                channel: 3,
                value: -1024,
            },
            MidiMessage::Clock,
            MidiMessage::Start,
            MidiMessage::Continue,
            MidiMessage::Stop,
        ] {
            let (buf, len) = encode_midi_bytes(msg);
            assert_eq!(parse_midi_bytes(&buf[..len]), Some(msg));
        }

        // SMF export -> import round-trip.
        let mut song = Song {
            bpm: 132,
            ..Default::default()
        };
        let ch = ch_id(&song, 7);
        song.place_note(
            0,
            ch,
            Note {
                tick: 0,
                pitch: 60,
                length: 48,
                velocity: 88,
                pan: 0,
                slide: false,
            },
        );
        song.place_note(
            0,
            ch,
            Note {
                tick: 48,
                pitch: 67,
                length: 24,
                velocity: 72,
                pan: 0,
                slide: false,
            },
        );
        let smf_bytes = export_smf(&song, Some(0));
        let imported = import_smf(&smf_bytes).unwrap();
        assert_eq!(imported.bpm, Some(132));
        assert_eq!(imported.tracks.len(), 1);
        assert_eq!(imported.tracks[0].notes.len(), 2);
        assert_eq!(imported.tracks[0].notes[0].pitch, 60);
        assert_eq!(imported.tracks[0].notes[1].pitch, 67);

        let mut target_song = Song::default();
        let count = target_song.import_smf_into_pattern(&imported, 0, 7);
        assert_eq!(count, 2);
        target_song.validate().unwrap();

        // CC mapping applies normalized targets and validates.
        let trk_id = target_song.mixer_tracks[0].id;
        target_song.midi_mappings.push(MidiCcMapping {
            cc: 7,
            midi_channel: None,
            target: AutomationTarget::TrackLevel { track_id: trk_id },
        });
        assert!(
            target_song
                .apply_normalized_target(AutomationTarget::TrackLevel { track_id: trk_id }, 0.8)
        );
        assert_eq!(target_song.mixer_tracks[0].level, 100);
        assert!(target_song.apply_normalized_target(AutomationTarget::MasterLevel, 0.4));
        assert_eq!(target_song.master, 50);
        target_song.validate().unwrap();
    }

    #[test]
    fn project_bundle_round_trip_and_zip_security() {
        let mut song = Song::default();
        let wav = oxyloops_engine::wav(&[0.2, 0.5, -0.4, 0.1]);
        let mut sample = Sample::from_wav("kick.wav".into(), &wav).unwrap();
        sample.start = 1;
        sample.end = 4;
        sample.reverse = true;
        sample.fade_in = 5;
        song.channels[0].sample = Some(sample);

        let asset = AudioAsset::from_wav(0, "pad.wav".into(), &wav).unwrap();
        let trk_id = song.mixer_tracks[7].id;
        song.add_audio_asset_and_clip(asset, 1, trk_id, 0).unwrap();

        let archive = song.save_bundle().unwrap();
        assert!(bundle::is_zip(&archive));
        let files = bundle::read_zip(&archive).unwrap();
        let manifest_text = std::str::from_utf8(&files["project.json"]).unwrap();
        assert!(!manifest_text.contains("\"source\""));
        assert!(files.contains_key(&format!("audio/ch-{}.wav", song.channels[0].id)));
        assert!(files.contains_key(&format!("audio/asset-{}.wav", song.audio_assets[0].id)));

        let loaded = Song::load_any(&archive).unwrap();
        assert_eq!(loaded, song);
        assert_eq!(loaded.channels[0].sample.as_ref().unwrap().start, 1);
        assert!(loaded.channels[0].sample.as_ref().unwrap().reverse);

        // Path traversal rejected on write and read.
        assert!(
            bundle::write_zip(&[bundle::ZipEntry {
                name: "../evil.wav".into(),
                compress: false,
                data: vec![1, 2, 3],
            }])
            .is_err()
        );

        // CRC mismatch rejected on read.
        let mut corrupt = archive.clone();
        if let Some(pos) = corrupt.windows(4).position(|w| w == b"PK\x01\x02") {
            corrupt[pos + 16] ^= 0xFF;
        }
        assert!(bundle::read_zip(&corrupt).is_err());

        // Oversized declared uncompressed length (zip-bomb guard) rejected on read.
        let mut bomb = archive;
        if let Some(pos) = bomb.windows(4).position(|w| w == b"PK\x01\x02") {
            let huge = (bundle::MAX_ENTRY_BYTES as u32 + 1).to_le_bytes();
            bomb[pos + 24..pos + 28].copy_from_slice(&huge);
        }
        assert!(bundle::read_zip(&bomb).is_err());
    }

    #[test]
    fn render_stems_and_stems_zip() {
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        let kick_id = ch_id(&song, 0);
        song.place_note(
            0,
            kick_id,
            Note {
                tick: 0,
                pitch: ROOT_PITCH,
                length: 12,
                velocity: 100,
                pan: 0,
                slide: false,
            },
        );
        let stems = song.render_stems(true);
        assert!(stems.len() >= 2);
        assert_eq!(stems[0].filename, "00-master.wav");
        assert!(stems.iter().any(|s| s.filename == "01-kick.wav"));
        assert!(stems[0].audio.iter().any(|&v| v.abs() > 0.01));
        assert!(
            stems
                .iter()
                .find(|s| s.filename == "01-kick.wav")
                .unwrap()
                .audio
                .iter()
                .any(|&v| v.abs() > 0.01)
        );
        let zip_bytes = bundle::write_stems_zip(&stems).unwrap();
        let entries = bundle::read_zip(&zip_bytes).unwrap();
        assert!(entries.contains_key("00-master.wav"));
        assert!(entries.contains_key("01-kick.wav"));
    }

    #[test]
    fn metronome_command_is_live_only() {
        assert_eq!(
            Command::decode(Command::SetMetronome(true).encode()),
            Some(Command::SetMetronome(true))
        );
        assert_eq!(
            Command::decode(Command::SetMetronome(false).encode()),
            Some(Command::SetMetronome(false))
        );
        let mut song = Song {
            bars: 1,
            bpm: 120,
            ..Default::default()
        };
        song.clips.clear();
        assert!(song.render(None).iter().all(|&v| v == 0.));

        let mut engine = LiveEngine::new(song);
        engine.apply_command(Command::SetMetronome(true));
        engine.apply_command(Command::SetPlaying(true));
        let mut buf = [[0f32; 2]; BLOCK];
        let mut peak = 0f32;
        for _ in 0..4 {
            engine.render_block(&mut buf);
            for frame in &buf {
                peak = peak.max(frame[0].abs());
            }
        }
        assert!(peak > 0.1, "expected live metronome click, got peak {peak}");
    }
}

#[test]
fn piano_roll_note_ops_preserve_validation_and_prevent_overlaps() {
    let mut song = Song::default();
    let ch = ch_id(&song, 7);

    // place_note clamps fields, truncates before later same-(slide, pitch) note, and trims earlier overlap.
    let k1 = song
        .place_note(
            0,
            ch,
            Note {
                tick: 0,
                pitch: 60,
                length: 48,
                velocity: 90,
                pan: -10,
                slide: false,
            },
        )
        .unwrap();
    let k2 = song
        .place_note(
            0,
            ch,
            Note {
                tick: 72,
                pitch: 60,
                length: 48,
                velocity: 80,
                pan: 20,
                slide: false,
            },
        )
        .unwrap();
    song.validate().unwrap();
    // Overlapping earlier note trims the previous note right edge.
    let k_mid = song
        .place_note(
            0,
            ch,
            Note {
                tick: 24,
                pitch: 60,
                length: 100,
                velocity: 85,
                pan: 0,
                slide: false,
            },
        )
        .unwrap();
    song.validate().unwrap();
    let notes = song.patterns[0].notes(ch);
    assert_eq!(notes.iter().find(|n| n.key() == k1).unwrap().length, 24);
    assert_eq!(notes.iter().find(|n| n.key() == k_mid).unwrap().length, 48);
    assert_eq!(notes.iter().find(|n| n.key() == k2).unwrap().length, 48);

    // Slide note on the same pitch does NOT block resize_note_right of a regular note.
    let k_slide = song
        .place_note(
            0,
            ch,
            Note {
                tick: 48,
                pitch: 60,
                length: 24,
                velocity: 75,
                pan: 0,
                slide: true,
            },
        )
        .unwrap();
    song.validate().unwrap();
    assert_eq!(song.resize_note_right(0, ch, k_mid, 120), Some(48)); // stopped by k2 at 72, not k_slide at 48
    assert!(
        song.patterns[0]
            .notes(ch)
            .iter()
            .any(|n| n.key() == k_slide)
    );
    song.validate().unwrap();

    // resize_note_left_from uses base_notes and stops at previous same-(slide, pitch) note end.
    let base = song.patterns[0].notes(ch).to_vec();
    let k2_left = song.resize_note_left_from(0, ch, &base, k2, 0).unwrap();
    assert_eq!(k2_left.0, 72); // blocked by k_mid ending at 72
    let k_mid_left = song.resize_note_left_from(0, ch, &base, k_mid, 12).unwrap();
    assert_eq!(k_mid_left.0, 24); // blocked by k1 ending at 24
    song.validate().unwrap();
    // Moving k1's right edge back opens space for a left resize without overlap.
    assert_eq!(song.resize_note_right(0, ch, k1, 12), Some(12));
    let base_opened = song.patterns[0].notes(ch).to_vec();
    let k_mid_opened = song
        .resize_note_left_from(0, ch, &base_opened, k_mid, 12)
        .unwrap();
    assert_eq!(k_mid_opened.0, 12);
    assert_eq!(
        song.patterns[0]
            .notes(ch)
            .iter()
            .find(|n| n.key() == k_mid_opened)
            .unwrap()
            .length,
        60
    );
    song.validate().unwrap();

    // Moving a chord clamps rigidly at pattern and MIDI boundaries.
    let chord_a = song
        .place_note(
            0,
            ch,
            Note {
                tick: 120,
                pitch: 64,
                length: 24,
                velocity: 85,
                pan: 0,
                slide: false,
            },
        )
        .unwrap();
    let chord_b = song
        .place_note(
            0,
            ch,
            Note {
                tick: 144,
                pitch: 125,
                length: 48,
                velocity: 85,
                pan: 0,
                slide: false,
            },
        )
        .unwrap();
    let base_chord = song.patterns[0].notes(ch).to_vec();
    let moved = song.move_notes_from(0, ch, &base_chord, &[chord_a, chord_b], 100, 10, false);
    assert_eq!(moved, vec![(120, 66, false), (144, 127, false)]);
    song.validate().unwrap();

    // Non-destructive drag across an unselected note restores the unselected note when moved past.
    let moved_past = song.move_notes_from(0, ch, &base_chord, &[chord_a], -100, -4, false);
    assert_eq!(moved_past.len(), 1);
    song.validate().unwrap();
    let restored = song.move_notes_from(0, ch, &base_chord, &[chord_a], 0, 0, false);
    assert_eq!(restored, vec![chord_a]);
    assert_eq!(song.patterns[0].notes(ch), base_chord.as_slice());

    // Zero-movement Shift-copy leaves project unchanged; nonzero duplicate_notes clones cleanly.
    let same = song.move_notes_from(0, ch, &base_chord, &[chord_a], 0, 0, true);
    assert_eq!(same, vec![chord_a]);
    assert_eq!(song.patterns[0].notes(ch).len(), base_chord.len());
    let dup = song.duplicate_notes(0, ch, &[chord_a], 24);
    assert_eq!(dup, vec![(144, 64, false)]);
    song.validate().unwrap();

    // toggle_notes_slide resolves overlap when flipping onto a pitch occupied by the opposite flag.
    let toggled = song.toggle_notes_slide(0, ch, &[k_slide]);
    assert_eq!(toggled, vec![(48, 60, false)]);
    song.validate().unwrap();

    // delete_notes removes matching notes and prunes empty tracks.
    let all_keys: Vec<NoteKey> = song.patterns[0].notes(ch).iter().map(|n| n.key()).collect();
    song.delete_notes(0, ch, &all_keys);
    assert!(!song.patterns[0].tracks.contains_key(&ch));
    song.validate().unwrap();
}

#[test]
fn v8_migration_and_v9_round_trip() {
    let mut song = Song {
        bpm: 132,
        ..Default::default()
    };
    let mut v8: serde_json::Value = serde_json::to_value(&song).unwrap();
    v8["version"] = 8.into();
    for ch in v8["channels"].as_array_mut().unwrap() {
        let obj = ch.as_object_mut().unwrap();
        obj.remove("slicer");
        obj.remove("plugin");
    }
    let migrated = Song::load(v8.to_string().as_bytes()).unwrap();
    assert_eq!(migrated.version(), 9);
    assert_eq!(migrated.bpm, 132);
    assert!(!migrated.channels[0].slicer.enabled);
    assert!(migrated.channels[0].plugin.is_none());
    assert_eq!(Song::load(&migrated.save()).unwrap(), migrated);

    let plg_idx = song
        .add_plugin_channel(crate::PluginSpec::default_fm_synth())
        .unwrap();
    assert_eq!(song.channels[plg_idx].generator, Generator::Plugin);
    let saved = song.save();
    assert_eq!(Song::load(&saved).unwrap(), song);
}

#[test]
fn beat_slicer_detects_transients_snaps_dumps_and_matches_live() {
    // Synthesize 4 sharp drum hits spaced evenly across 1 second at 48 kHz.
    let rate = 48_000u32;
    let total = 48_000usize;
    let mut pcm = vec![0i16; total];
    for hit in 0..4 {
        let start = hit * 12_000;
        for i in 0..6000 {
            let t = i as f32 / rate as f32;
            let env = (-t * 28.).exp();
            let s = ((t * 180. * std::f32::consts::TAU).sin() * 0.7
                + (t * 920. * std::f32::consts::TAU).sin() * 0.3)
                * env;
            pcm[start + i] = (s * 30_000.) as i16;
        }
    }
    let sample = crate::Sample::from_pcm_i16("break.wav".into(), rate, 1, pcm).unwrap();
    let mut song = Song {
        bars: 1,
        bpm: 120,
        ..Default::default()
    };
    song.patterns[0].tracks.clear();
    let idx = song.add_sample_channel(sample).unwrap();
    let count = song.auto_slice_channel(idx);
    assert!(
        (4..=6).contains(&count),
        "expected ~4 detected hits, got {count}"
    );
    song.snap_slices_zero_crossing(idx);
    let added = song.add_slice_marker(idx, 18_000).unwrap();
    song.move_slice_marker(idx, added, 19_000);
    song.delete_slice_marker(idx, added);
    let placed = song.dump_slicer_to_pattern(idx, 0, 1);
    assert_eq!(placed, count);
    song.channels[idx].slicer.slices[0].gain = 90;
    song.channels[idx].slicer.slices[0].pitch = 2;
    song.validate().unwrap();

    let preview = song.preview(idx, song.channels[idx].slicer.root_note);
    assert!(preview.iter().any(|f| f[0].abs() > 0.05));

    // Verify live block output matches offline render closely.
    let offline = song.render(None);
    let mut engine = crate::realtime::LiveEngine::new(song.clone());
    engine.apply_command(crate::realtime::Command::SetPlaying(true));
    let mut live = Vec::with_capacity(offline.len());
    let mut blk = [[0f32; 2]; crate::realtime::BLOCK];
    while live.len() / 2 < offline.len() / 2 {
        let take = (offline.len() / 2 - live.len() / 2).min(crate::realtime::BLOCK);
        engine.render_block(&mut blk[..take]);
        for f in &blk[..take] {
            live.push(f[0]);
            live.push(f[1]);
        }
    }
    let max_diff = offline
        .iter()
        .zip(&live)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(
        max_diff < 1e-3,
        "slicer live-to-offline diff too high: {max_diff}"
    );
}

#[test]
fn wsola_stretch_preserves_pitch_shifts_independently_and_matches_live() {
    let rate = 48_000u32;
    let frames = 48_000usize;
    let freq = 440.0f64;
    let mut pcm = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / f64::from(rate);
        let s = (t * freq * std::f64::consts::TAU).sin() * 0.5;
        let q = (s * 32_000.) as i16;
        pcm.push(q);
        pcm.push(q);
    }
    let asset = crate::AudioAsset::from_pcm_i16(1, "tone".into(), rate, 2, pcm).unwrap();

    // Measure frequency via positive zero-crossings over the middle 50%.
    let est_hz = |buf: &[[f32; 2]]| -> f64 {
        let lo = buf.len() / 4;
        let hi = buf.len() * 3 / 4;
        let mut crossings = 0usize;
        for w in buf[lo..hi].windows(2) {
            if w[0][0] <= 0. && w[1][0] > 0. {
                crossings += 1;
            }
        }
        crossings as f64 * f64::from(rate) / (hi - lo) as f64
    };

    let t0 = std::time::Instant::now();
    let stretched = crate::stretch::stretch_asset(&asset, 1.5, 0);
    let elapsed_ms = t0.elapsed().as_millis();
    assert!(
        (stretched.frames.len() as isize - 72_000).abs() <= 4,
        "unexpected stretched len: {}",
        stretched.frames.len()
    );
    let hz_same = est_hz(&stretched.frames);
    assert!(
        (hz_same - 440.0).abs() < 15.0,
        "expected ~440 Hz after 1.5x WSOLA, got {hz_same:.1} Hz"
    );
    let shifted = crate::stretch::stretch_asset(&asset, 1.0, 5);
    let expected_hz = 440.0 * 2f64.powf(5.0 / 12.0);
    let hz_shifted = est_hz(&shifted.frames);
    assert!(
        (hz_shifted - expected_hz).abs() < 25.0,
        "expected ~{expected_hz:.1} Hz after +5 st, got {hz_shifted:.1} Hz"
    );
    assert!(elapsed_ms < 2000, "WSOLA took too long: {elapsed_ms} ms");

    let mut song = Song {
        bars: 1,
        bpm: 120,
        ..Default::default()
    };
    song.clips.clear();
    let trk_id = song.mixer_tracks[0].id;
    let ac_id = song.add_audio_asset_and_clip(asset, 0, trk_id, 0).unwrap();
    assert!(song.fit_audio_clip_to_bars(ac_id, 1));
    song.audio_clips[0].pitch_semitones = 3;
    song.validate().unwrap();
    assert!(song.audio_clips[0].stretch_mode == crate::StretchMode::Stretch);

    let offline = song.render(None);
    let mut engine = crate::realtime::LiveEngine::new(song.clone());
    engine.apply_command(crate::realtime::Command::SetPlaying(true));
    let mut live = Vec::with_capacity(offline.len());
    let mut blk = [[0f32; 2]; crate::realtime::BLOCK];
    while live.len() / 2 < offline.len() / 2 {
        let take = (offline.len() / 2 - live.len() / 2).min(crate::realtime::BLOCK);
        engine.render_block(&mut blk[..take]);
        for f in &blk[..take] {
            live.push(f[0]);
            live.push(f[1]);
        }
    }
    let max_diff = offline
        .iter()
        .zip(&live)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(
        max_diff < 1e-3,
        "stretched audio clip live-to-offline diff too high: {max_diff}"
    );
}

#[test]
fn plugin_ipc_framing_validation_and_rt_bridge_preserves_dry_input() {
    use crate::plugin::{
        IpcMessage, PluginRtBridge, read_frame, track_insert_binding_id, write_frame,
    };

    let mut spec = crate::PluginSpec::default_fm_synth();
    spec.validate().unwrap();
    spec.plugin_id = "../evil".into();
    assert!(spec.validate().is_err());

    let msg = IpcMessage::HelloAck {
        worker: "test".into(),
        protocol_version: 1,
    };
    let mut wire = Vec::new();
    write_frame(&mut wire, &msg).unwrap();
    let decoded = read_frame(&mut std::io::Cursor::new(&wire)).unwrap();
    assert_eq!(decoded, msg);

    let mut bad = wire.clone();
    bad[0] = b'X';
    assert!(read_frame(&mut std::io::Cursor::new(&bad)).is_err());
    let mut bad_ver = wire.clone();
    bad_ver[4] = 99;
    assert!(read_frame(&mut std::io::Cursor::new(&bad_ver)).is_err());

    // Critical regression check: wet response from block 0 must NOT overwrite dry input for block 1!
    let bridge = PluginRtBridge::new();
    let binding = track_insert_binding_id(1, 0);
    bridge.bind_slot(0, binding);

    let mut blk0 = [[0.25f32, -0.25]; crate::realtime::BLOCK];
    assert!(!bridge.exchange_block(binding, blk0.len(), 120, true, &[], &mut blk0, false));
    assert_eq!(blk0[0], [0.25, -0.25]); // dry preserved on first block

    let req0 = bridge.poll_slot_request(0).unwrap();
    assert_eq!(req0.in_l[0], 0.25);
    assert_eq!(req0.in_r[0], -0.25);
    let wet_l = vec![0.9f32; req0.frames];
    let wet_r = vec![-0.9f32; req0.frames];
    bridge.complete_slot_response(0, binding, &wet_l, &wet_r);

    let mut blk1 = [[0.4f32, -0.4]; crate::realtime::BLOCK];
    assert!(bridge.exchange_block(binding, blk1.len(), 120, true, &[], &mut blk1, false));
    assert_eq!(blk1[0], [0.9, -0.9]); // wet output returned for block 1

    let req1 = bridge.poll_slot_request(0).unwrap();
    assert_eq!(req1.in_l[0], 0.4); // dry blk1 sent to worker, NOT wet 0.9!
    assert_eq!(req1.in_r[0], -0.4);

    // Underrun when worker has not completed request yet.
    let mut blk2 = [[0.1f32, -0.1]; crate::realtime::BLOCK];
    assert!(!bridge.exchange_block(binding, blk2.len(), 120, true, &[], &mut blk2, false));
    assert_eq!(bridge.slot_underruns(binding), 1);

    // Crash fallback preserves dry audio.
    bridge.mark_crashed(binding);
    assert!(bridge.is_crashed(binding));
    assert!(!bridge.exchange_block(binding, blk2.len(), 120, true, &[], &mut blk2, false));
    assert_eq!(blk2[0], [0.1, -0.1]);
}
