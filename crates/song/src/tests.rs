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
