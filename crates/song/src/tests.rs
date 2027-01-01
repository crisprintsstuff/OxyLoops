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
fn v1_migration_and_v6_round_trip() {
    let track = serde_json::json!({
        "mute": false, "solo": false, "level": 80, "tune": 0, "decay": 50,
        "steps": [90,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]
    });
    let legacy =
        serde_json::json!({"version": 1, "bpm": 130, "swing": 25, "tracks": vec![track; 6]});
    let song = Song::load(legacy.to_string().as_bytes()).unwrap();
    assert_eq!(song.version(), 6);
    assert_eq!(song.patterns[0].notes(ch_id(&song, 0)), [note(0)]);
    assert_eq!(Song::load(&song.save()).unwrap(), song);
    assert!(Song::load(b"{\"version\":3}").is_err());
    assert!(Song::load(b"{\"version\":7}").is_err());
}

#[test]
fn v5_migration_and_v6_round_trip() {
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
                "inserts": c.inserts,
                "sample": c.sample,
                "volume": c.volume,
                "level": c.level,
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
    assert_eq!(migrated.version(), 6);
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
    assert_eq!(migrated.version(), 6);
    assert_eq!(migrated.patterns.len(), 2);
    assert_eq!(migrated.channels[0].inserts.slots.len(), 1);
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
    assert!(migrated_v3.channels[0].inserts.slots.is_empty());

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
                .map(|&effect| Insert {
                    effect,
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
        chain(&[Effect::DEFAULTS[1]]).process(&mut signal, 120);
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
            Effect::DEFAULTS[1],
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
        assert!(
            chain(&[Effect::DEFAULTS[0]; MAX_SLOTS + 1])
                .validate()
                .is_err()
        );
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
        song.channels[0].inserts = chain(&[Effect::Delay {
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
        song.master_inserts = chain(&Effect::DEFAULTS);
        let wet = song.mix(None);
        let reopened = Song::load(&song.save()).unwrap();
        assert_eq!(reopened, song);
        assert_eq!(reopened.render(None), wet.samples);
        assert_ne!(wet.samples, delayed.samples);
        assert_eq!(
            oxyloops_engine::stereo_wav(&wet.samples),
            oxyloops_engine::stereo_wav(&reopened.render(None))
        );
        song.channels[0].inserts.bypass = true;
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
