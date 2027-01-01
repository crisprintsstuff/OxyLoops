use super::*;

fn note(step: u8) -> Note {
    Note {
        step,
        pitch: 0,
        length: 1,
        velocity: 90,
    }
}

#[test]
fn migration_and_round_trip() {
    let track = serde_json::json!({"mute":false,"solo":false,"level":80,"tune":0,"decay":50,"steps":[90,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]});
    let legacy = serde_json::json!({"version":1,"bpm":130,"swing":25,"tracks":vec![track;6]});
    let song = Song::load(legacy.to_string().as_bytes()).unwrap();
    assert_eq!(song.lanes[0].patterns[0], [note(0)]);
    assert_eq!(Song::load(&song.save()).unwrap(), song);
    let mut bad = song.clone();
    bad.lanes[0].clips[31] = Some(4);
    assert!(Song::load(&bad.save()).is_err());
    assert!(Song::load(b"{\"version\":3}").is_err());
}
#[test]
fn clips_and_pan() {
    let mut s = Song {
        bars: 3,
        ..Default::default()
    };
    s.lanes[0].pan = -100;
    s.lanes[0].clips[2] = Some(0);
    s.lanes[0].patterns[0].push(note(0));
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
    s.lanes[1].solo = true;
    assert!(s.render(None).iter().all(|&x| x == 0.));
}
#[test]
fn melodic_overlap_and_release() {
    let mut s = Song::default();
    s.lanes[7].patterns[1] = vec![
        Note {
            length: 3,
            ..note(0)
        },
        Note {
            pitch: 4,
            ..note(0)
        },
    ];
    s.validate().unwrap();
    let mix = s.render(Some(1));
    assert!(mix[..12000].iter().any(|&v| v != 0.));
    assert!(mix[36000..].iter().all(|&v| v == 0.));
    s.lanes[7].patterns[1].push(note(1));
    assert!(s.validate().is_err());
    s.lanes[7].patterns[1] = vec![Note {
        length: 255,
        ..note(1)
    }];
    assert!(s.validate().is_err());
}
#[test]
fn tail_crosses_into_empty_bar() {
    let mut s = Song {
        bars: 2,
        ..Default::default()
    };
    s.lanes[0].patterns[0].push(note(15));
    let mix = s.render(None);
    assert_eq!(mix[1], 0.);
    assert!(mix[192000..].iter().any(|&v| v != 0.));
}

#[test]
fn volume_interpolates_only_in_song_mode() {
    let mut s = Song::default();
    s.lanes[0].patterns[0].push(note(0));
    let env = &mut s.lanes[0].volume;
    env.set(0, 0);
    assert_eq!(env.gain(48000, 96000), 0.5);
    env.set(1, 0);
    assert!(s.render(None).iter().all(|&v| v == 0.));
    assert!(s.render(Some(0)).iter().any(|&v| v != 0.));
    s.lanes[0].volume.start = 101;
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
    song.lanes[0].sample = Some(Sample::from_wav("tiny.wav".into(), &bytes).unwrap());
    song.lanes[0].level = 100;
    song.lanes[0].patterns[0].push(Note {
        velocity: 100,
        ..note(0)
    });
    let mix = song.mix(None);
    assert_eq!(mix.meters[0][0][0], 0.5);
    assert!(mix.samples[0] > 0.3 && mix.samples[1] < 0.);
    assert_eq!(mix.meters[0][LANES][0], mix.samples[0]);
    assert_eq!(mix.meters[1][0], [0., 0.]);
    song.master = 50;
    let loaded = Song::load(&song.save()).unwrap();
    assert_eq!(song, loaded);
    assert_eq!(loaded.render(None)[0], mix.samples[0] * 0.5);
    song.lanes[0].sample.as_mut().unwrap().end = 3;
    assert!(Song::load(&song.save()).is_err());
}

#[test]
fn legacy_desktop_load_and_invalid_sources() {
    let mut legacy = serde_json::to_value(Song::default()).unwrap();
    legacy["version"] = 2.into();
    legacy.as_object_mut().unwrap().remove("master");
    for lane in legacy["lanes"].as_array_mut().unwrap() {
        lane.as_object_mut().unwrap().remove("sample");
    }
    assert_eq!(
        Song::load(legacy.to_string().as_bytes()).unwrap(),
        Song::default()
    );
    assert!(Sample::from_wav("bad".into(), b"junk").is_err());
    let long = oxyloops_engine::wav(&vec![0.; 10 * RATE + 1]);
    assert!(Sample::from_wav("long".into(), &long).is_err());
    assert!(Sample::from_wav("truncated".into(), &long[..42]).is_err());
}

#[test]
fn pitched_sample_obeys_gate_and_one_shot_wraps() {
    let wav = oxyloops_engine::wav(&vec![0.3; 12000]);
    let sample = Sample::from_wav("pulse".into(), &wav).unwrap();
    let mut song = Song::default();
    song.lanes[7].sample = Some(sample.clone());
    song.lanes[7].patterns[0].push(note(0));
    let mix = song.render(None);
    assert!(mix[11999] > 0.);
    assert_eq!(mix[12000], 0.);
    song.lanes[7].patterns[0].clear();
    song.lanes[0].sample = Some(sample);
    song.lanes[0].patterns[0].push(note(15));
    let mix = song.render(None);
    assert!(mix[0] > 0.);
    assert_eq!(mix[12000], 0.);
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
        song.lanes[0].patterns[0].push(note(15));
        let dry = song.render(None);
        song.lanes[0].inserts = chain(&[Effect::Delay {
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
        song.lanes[0].inserts.bypass = true;
        song.master_inserts.bypass = true;
        assert_eq!(song.render(None), dry);
        let mut v3 = serde_json::to_value(&song).unwrap();
        v3["version"] = 3.into();
        v3.as_object_mut().unwrap().remove("master_inserts");
        for lane in v3["lanes"].as_array_mut().unwrap() {
            lane.as_object_mut().unwrap().remove("inserts");
        }
        let migrated = Song::load(v3.to_string().as_bytes()).unwrap();
        assert_eq!(migrated.render(None), dry);
        assert_eq!(migrated.version, 4);
    }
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
                bank: 3,
            },
            Command::LiveNoteOn {
                lane: 7,
                pitch: 23,
                velocity: 95,
                dry: false,
            },
            Command::LiveNoteOn {
                lane: 0,
                pitch: 0,
                velocity: 100,
                dry: true,
            },
            Command::LiveNoteOff { lane: 7, pitch: 23 },
            Command::ReleaseAllLive,
            Command::StartDryPreview,
            Command::StopDryPreview,
            Command::AuditionNote {
                lane: 6,
                pitch: 12,
                velocity: 85,
            },
        ];
        for cmd in commands {
            assert_eq!(Command::decode(cmd.encode()), Some(cmd));
        }
        assert_eq!(Command::decode(0), None);
        assert_eq!(Command::decode(99), None);
        assert_eq!(Command::decode(5 | (8 << 8)), None);
        assert_eq!(Command::decode(10 | (8 << 8)), None);
        assert_eq!(
            Command::decode(3 | (u64::from(f32::NAN.to_bits()) << 32)),
            None
        );
    }

    #[test]
    fn dry_block_parity_with_offline_render() {
        let mut song = Song {
            bars: 2,
            bpm: 120,
            swing: 25,
            ..Default::default()
        };
        song.lanes[0].patterns[0] = vec![note(0), note(15)];
        song.lanes[0].clips = [None; BARS];
        song.lanes[0].clips[0] = Some(0);
        song.lanes[0].clips[1] = Some(0);
        song.lanes[0].pan = -40;
        song.lanes[0].volume.set(0, 30);
        song.lanes[0].volume.set(1, 100);
        song.lanes[0].volume.set(2, 50);

        let wav = oxyloops_engine::stereo_wav(&[0.35, -0.25, 0.2, -0.4, 0.1, 0.3]);
        song.lanes[1].sample = Some(Sample::from_wav("hit.wav".into(), &wav).unwrap());
        song.lanes[1].patterns[0] = vec![note(4), note(12)];
        song.lanes[1].clips[1] = Some(0);

        song.lanes[6].patterns[0] = vec![Note {
            step: 0,
            pitch: 7,
            length: 4,
            velocity: 80,
        }];
        song.lanes[7].patterns[0] = vec![
            Note {
                step: 2,
                pitch: 0,
                length: 3,
                velocity: 75,
            },
            Note {
                step: 2,
                pitch: 4,
                length: 3,
                velocity: 75,
            },
        ];
        song.lanes[7].pan = 55;
        song.master = 90;

        let offline = song.render(None);
        let loop_frames = frames(song.bpm) * song.bars;
        let mut engine = LiveEngine::new(song);
        engine.apply_command(Command::SetPlaying(true));
        // Warm up one loop so wrapped drum tails carry into the second pass.
        let _ = render_frames(&mut engine, loop_frames);
        let live = render_frames(&mut engine, loop_frames);
        assert_eq!(live.len(), offline.len());
        let max_diff = live
            .iter()
            .zip(&offline)
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        assert!(max_diff < 1e-4, "max diff was {max_diff}");
    }

    #[test]
    fn loop_boundary_and_pattern_mode_switching() {
        let mut song = Song {
            bars: 2,
            ..Default::default()
        };
        song.lanes[0].patterns[0].push(note(15));
        song.lanes[0].patterns[1].push(note(0));
        song.lanes[0].clips[1] = None;
        let mut engine = LiveEngine::new(song);
        engine.apply_command(Command::SetPlaying(true));
        let bar = frames(120);
        // Song mode wraps tail from bar 0 step 15 into bar 1.
        let first = render_frames(&mut engine, bar);
        let second = render_frames(&mut engine, bar);
        assert!(first.iter().any(|s| s.abs() > 0.01));
        assert!(second[..512].iter().any(|s| s.abs() > 0.01));

        // Switch to pattern mode bank 1 and verify loop length updates cleanly.
        engine.apply_command(Command::SetMode {
            pattern_mode: true,
            bank: 1,
        });
        assert_eq!(engine.loop_len(), bar);
        let report = engine.render_block(&mut [[0.; 2]; BLOCK]);
        assert_eq!(report.loop_len, bar);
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
        // Advance so reverb tank is charged.
        let _ = render_frames(&mut engine, RATE / 4);

        // Tweak reverb parameter without changing slot kind; tail must remain active.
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

        // Reorder and bypass checks across live update and v4 round-trip.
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
        song.lanes[7].mute = true;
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

        // Dry sample preview bypasses muted lanes and zero master level.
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
            song.lanes[0].patterns[0].push(note(0));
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
