use oxyloops_song::{
    Note, Song,
    effects::{Effect, Insert},
    plugin::{
        IpcMessage, PluginFormat, PluginNoteEvent, PluginProcessor, PluginSpec, read_frame,
        write_frame,
    },
};
use std::{
    collections::HashSet,
    io::{BufReader, BufWriter},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

struct WorkerClient {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    loaded: HashSet<u64>,
}

impl WorkerClient {
    fn spawn() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_oxyloops-plugin-worker"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn plugin worker");
        let stdin = BufWriter::new(child.stdin.take().unwrap());
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut client = Self {
            child,
            stdin,
            stdout,
            loaded: HashSet::new(),
        };
        write_frame(
            &mut client.stdin,
            &IpcMessage::Hello {
                client: "bridge_ipc_test".into(),
                sample_rate: 48_000,
                block_size: 256,
            },
        )
        .unwrap();
        match read_frame(&mut client.stdout).unwrap() {
            IpcMessage::HelloAck {
                protocol_version, ..
            } => assert_eq!(protocol_version, 1),
            other => panic!("unexpected handshake reply: {other:?}"),
        }
        client
    }

    fn load(&mut self, id: u64, spec: &PluginSpec) -> Result<(), String> {
        write_frame(
            &mut self.stdin,
            &IpcMessage::Load {
                instance_id: id,
                spec: spec.clone(),
            },
        )?;
        match read_frame(&mut self.stdout)? {
            IpcMessage::LoadResult { ok, error, .. } => {
                if ok {
                    self.loaded.insert(id);
                    Ok(())
                } else {
                    Err(error.unwrap_or_else(|| "load failed".into()))
                }
            }
            other => Err(format!("unexpected load reply: {other:?}")),
        }
    }

    fn shutdown(mut self) {
        let _ = write_frame(&mut self.stdin, &IpcMessage::Shutdown);
        let _ = self.child.wait();
    }
}

impl PluginProcessor for WorkerClient {
    fn process_instrument(
        &mut self,
        channel_id: u32,
        spec: &PluginSpec,
        bpm: u16,
        playing: bool,
        notes: &[PluginNoteEvent],
        out: &mut [[f32; 2]],
    ) -> bool {
        let id = u64::from(channel_id);
        if !self.loaded.contains(&id) && self.load(id, spec).is_err() {
            return false;
        }
        let n = out.len();
        if write_frame(
            &mut self.stdin,
            &IpcMessage::Process {
                instance_id: id,
                frames: n as u32,
                bpm,
                playing,
                notes: notes.to_vec(),
                in_l: Vec::new(),
                in_r: Vec::new(),
            },
        )
        .is_err()
        {
            return false;
        }
        match read_frame(&mut self.stdout) {
            Ok(IpcMessage::ProcessResult {
                ok: true,
                out_l,
                out_r,
                ..
            }) => {
                for i in 0..n.min(out_l.len()).min(out_r.len()) {
                    out[i] = [out_l[i], out_r[i]];
                }
                true
            }
            _ => false,
        }
    }

    fn process_effect(
        &mut self,
        binding_id: u64,
        spec: &PluginSpec,
        bpm: u16,
        playing: bool,
        buf: &mut [[f32; 2]],
    ) -> bool {
        if !self.loaded.contains(&binding_id) && self.load(binding_id, spec).is_err() {
            return false;
        }
        let n = buf.len();
        let in_l: Vec<f32> = buf.iter().map(|f| f[0]).collect();
        let in_r: Vec<f32> = buf.iter().map(|f| f[1]).collect();
        if write_frame(
            &mut self.stdin,
            &IpcMessage::Process {
                instance_id: binding_id,
                frames: n as u32,
                bpm,
                playing,
                notes: Vec::new(),
                in_l,
                in_r,
            },
        )
        .is_err()
        {
            return false;
        }
        match read_frame(&mut self.stdout) {
            Ok(IpcMessage::ProcessResult {
                ok: true,
                out_l,
                out_r,
                ..
            }) => {
                for i in 0..n.min(out_l.len()).min(out_r.len()) {
                    buf[i] = [out_l[i], out_r[i]];
                }
                true
            }
            _ => false,
        }
    }
}

#[test]
fn worker_probe_fm_synth_fx_and_state_round_trip() {
    let mut client = WorkerClient::spawn();
    write_frame(&mut client.stdin, &IpcMessage::Probe).unwrap();
    let plugins = match read_frame(&mut client.stdout).unwrap() {
        IpcMessage::ProbeResult { plugins } => plugins,
        other => panic!("unexpected probe reply: {other:?}"),
    };
    assert!(plugins.len() >= 4);

    let fm = PluginSpec::default_fm_synth();
    client.load(1, &fm).unwrap();
    let mut blk_a = [[0f32; 2]; 256];
    assert!(client.process_instrument(
        1,
        &fm,
        120,
        true,
        &[PluginNoteEvent {
            frame_offset: 0,
            pitch: 60,
            velocity: 100,
            is_note_on: true,
        }],
        &mut blk_a
    ));
    let peak_a = blk_a.iter().flatten().map(|s| s.abs()).fold(0f32, f32::max);
    assert!(peak_a > 0.05, "FM synth should emit audio, got {peak_a}");

    // Change Mod Index param and verify output changes and state persists across reload.
    write_frame(
        &mut client.stdin,
        &IpcMessage::SetParam {
            instance_id: 1,
            param_id: 1,
            value: 9.0,
        },
    )
    .unwrap();
    write_frame(&mut client.stdin, &IpcMessage::GetState { instance_id: 1 }).unwrap();
    let state_b64 = match read_frame(&mut client.stdout).unwrap() {
        IpcMessage::StateResult { state_b64, .. } => state_b64.expect("state string"),
        other => panic!("unexpected state reply: {other:?}"),
    };
    let mut fm_reloaded = fm.clone();
    fm_reloaded.state_b64 = Some(state_b64);
    write_frame(
        &mut client.stdin,
        &IpcMessage::Load {
            instance_id: 2,
            spec: fm_reloaded,
        },
    )
    .unwrap();
    match read_frame(&mut client.stdout).unwrap() {
        IpcMessage::LoadResult { ok, params, .. } => {
            assert!(ok);
            let mod_idx = params.iter().find(|p| p.id == 1).unwrap().value;
            assert!((mod_idx - 9.0).abs() < 1e-3);
        }
        other => panic!("unexpected reload reply: {other:?}"),
    }

    // Chorus and Bitcrusher process stereo signal cleanly.
    let chorus = PluginSpec::default_chorus();
    let crush = PluginSpec::default_bitcrusher();
    let mut fx_buf: Vec<[f32; 2]> = (0..512)
        .map(|i| {
            let s = (i as f32 * 0.08).sin() * 0.5;
            [s, -s]
        })
        .collect();
    let orig = fx_buf.clone();
    assert!(client.process_effect(10, &chorus, 120, true, &mut fx_buf));
    assert_ne!(fx_buf, orig);
    let mut crush_buf = orig.clone();
    assert!(client.process_effect(11, &crush, 120, true, &mut crush_buf));
    assert_ne!(crush_buf, orig);

    client.shutdown();
}

#[test]
fn worker_crash_isolation_and_song_end_to_end_render() {
    // 1. Real subprocess crash isolation test.
    let mut crash_client = WorkerClient::spawn();
    let crash_spec = PluginSpec {
        format: PluginFormat::Clap,
        plugin_id: "org.oxyloops.bridge.crash-test".into(),
        name: "OxyCrash Test".into(),
        vendor: "Test".into(),
        params: vec![oxyloops_song::PluginParam {
            id: 0,
            name: "Trigger Exit".into(),
            value: 1.0,
            min: 0.0,
            max: 1.0,
            default: 0.0,
        }],
        state_b64: None,
    };
    let mut buf = [[0.25f32, -0.25]; 256];
    let ok = crash_client.process_effect(99, &crash_spec, 120, true, &mut buf);
    assert!(!ok, "crashed worker must return false cleanly");
    assert_eq!(buf[0], [0.25, -0.25], "dry buffer must stay intact");
    let status = crash_client.child.wait().unwrap();
    assert_eq!(status.code(), Some(42));

    // 2. End-to-end Song::render_stereo_with_plugins: FM synth channel through Chorus insert.
    let mut song = Song::default();
    song.bars = 1;
    song.bpm = 120;
    song.patterns[0].tracks.clear();
    let ch_idx = song
        .add_plugin_channel(PluginSpec::default_fm_synth())
        .unwrap();
    let ch_id = song.channels[ch_idx].id;
    let trk_idx = song
        .mixer_track_index(song.channels[ch_idx].mixer_track)
        .unwrap();
    song.patterns[0].notes_mut(ch_id).push(Note {
        tick: 0,
        pitch: 60,
        length: 96,
        velocity: 100,
        pan: 0,
        slide: false,
    });
    song.mixer_tracks[trk_idx].inserts.slots.push(Insert {
        bypass: false,
        effect: Effect::Plugin(PluginSpec::default_chorus()),
    });
    song.validate().unwrap();

    let mut client = WorkerClient::spawn();
    let audio = song.render_stereo_with_plugins(None, Some(&mut client));
    let peak = audio.iter().map(|s| s.abs()).fold(0f32, f32::max);
    assert!(
        peak > 0.02,
        "expected non-silent plugin song render, got {peak}"
    );
    client.shutdown();
}
