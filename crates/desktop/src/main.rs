#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod audio;
mod library;
mod midi;
mod plugin_host;
mod recovery;
mod ui;
use audio::Audio;
use eframe::egui::{self, ViewportCommand};
use oxyloops_song::{
    AudioAsset, AutomationTarget, MAX_CHANNELS, Note, NoteKey, Sample, Song, TICKS_PER_BAR,
    TICKS_PER_STEP, ZERO_LEVELS, bundle, midi::SmfImport,
};
use std::{
    collections::{BTreeSet, HashMap},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const LIMIT: u64 = 256 * 1024 * 1024;
const ASSET_LIMIT: u64 = 64 * 1024 * 1024;
const SMF_LIMIT: u64 = 8 * 1024 * 1024;
const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum View {
    #[default]
    Arrange,
    Sampler,
    Mixer,
    Library,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum EditorMode {
    #[default]
    Step,
    PianoRoll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum RecordMode {
    #[default]
    Notes,
    Audio,
}

enum Finished {
    Opened(Box<Song>),
    Saved(Box<Song>),
    Imported(usize, Sample),
    ImportedAsset(AudioAsset),
    ImportedMidi(usize, SmfImport),
    Exported(String),
}

fn import(path: &Path) -> Result<Sample, String> {
    let mut bytes = Vec::new();
    const MAX: u64 = 12 * 1024 * 1024;
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX {
        return Err("WAV exceeds 12 MiB".into());
    }
    Sample::from_wav(
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        &bytes,
    )
}

fn import_audio_file(path: &Path) -> Result<AudioAsset, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(ASSET_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > ASSET_LIMIT {
        return Err("Audio file exceeds 64 MiB".into());
    }
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let label = if name.trim().is_empty() {
        "Audio".into()
    } else {
        name
    };
    AudioAsset::from_wav(0, label, &bytes)
}

fn import_smf_file(path: &Path) -> Result<SmfImport, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(SMF_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > SMF_LIMIT {
        return Err("MIDI file exceeds 8 MiB".into());
    }
    oxyloops_song::midi::import_smf(&bytes)
}

fn wav_duration_exceeds_10s(path: &Path) -> bool {
    let Ok(bytes) = std::fs::File::open(path).and_then(|f| {
        let mut buf = Vec::new();
        f.take(ASSET_LIMIT).read_to_end(&mut buf)?;
        Ok(buf)
    }) else {
        return false;
    };
    Sample::from_wav("probe".into(), &bytes).is_err()
        && AudioAsset::from_wav(0, "probe".into(), &bytes).is_ok()
}

fn open(path: &Path) -> Result<Song, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Project exceeds 256 MiB".into());
    }
    Song::load_any(&bytes)
}

fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)?;
    Ok(())
}

#[derive(Default)]
struct History {
    past: Vec<Song>,
    future: Vec<Song>,
    gesture: bool,
}
impl History {
    fn record(&mut self, before: Song, held: bool) {
        if !self.gesture {
            self.past.push(before);
            if self.past.len() > 100 {
                self.past.remove(0);
            }
            self.future.clear();
        }
        self.gesture = held;
    }
    fn move_edit(&mut self, song: &mut Song, redo: bool) {
        let (src, dst) = if redo {
            (&mut self.future, &mut self.past)
        } else {
            (&mut self.past, &mut self.future)
        };
        if let Some(next) = src.pop() {
            dst.push(std::mem::replace(song, next));
        }
        self.gesture = false;
    }
}

struct Studio {
    song: Song,
    saved: Song,
    history: History,
    channel: usize,
    pattern: usize,
    playlist_zoom: f32,
    playlist_snap: usize,
    selected_clip: Option<u32>,
    clip_drag: Option<ui::ClipDrag>,
    selected_auto_clip: Option<u32>,
    auto_drag: Option<ui::AutoDrag>,
    selected_audio_clip: Option<u32>,
    audio_drag: Option<ui::AudioDrag>,
    eq_band: usize,
    ruler_drag_bar: Option<usize>,
    pr_snap: u32,
    pr_zoom_x: f32,
    pr_row_h: f32,
    pr_scroll: egui::Vec2,
    pr_last_channel: Option<u32>,
    pr_note_ticks: u32,
    pr_slide_draw: bool,
    pr_ghosts: bool,
    pr_lane: ui::NoteLane,
    selected_notes: BTreeSet<NoteKey>,
    pr_drag: Option<ui::PrDrag>,
    browser_open: bool,
    pattern_mode: bool,
    editor_mode: EditorMode,
    focus: bool,
    automate: bool,
    length: u16,
    velocity: u8,
    typing_keys: bool,
    held_keys: HashMap<egui::Key, (usize, u8)>,
    audio: Audio,
    audio_modal: bool,
    settings_tab: ui::SettingsTab,
    audio_config: audio::AudioConfig,
    audio_devices: Vec<audio::DeviceInfo>,
    input_devices: Vec<audio::DeviceInfo>,
    audio_notice: String,
    plugin_host: plugin_host::PluginHost,
    slicer_mode: bool,
    selected_slice: usize,
    slice_drag: Option<usize>,
    midi: midi::MidiHost,
    midi_config: midi::MidiConfig,
    midi_inputs: Vec<String>,
    midi_outputs: Vec<String>,
    midi_notice: String,
    midi_activity: Option<Instant>,
    midi_learn_target: Option<AutomationTarget>,
    metronome: bool,
    rec_armed: bool,
    rec_mode: RecordMode,
    rec_notes: HashMap<(usize, u8), (u32, u8)>,
    rec_take_count: usize,
    recovery: recovery::RecoveryStore,
    recovery_prompt: Option<recovery::RecoveryMeta>,
    edit_gen: u64,
    autosaved_gen: u64,
    last_autosave: Instant,
    autosave_job: Option<mpsc::Receiver<Result<u64, String>>>,
    status: String,
    close_prompt: bool,
    job: Option<mpsc::Receiver<Result<Finished, String>>>,
    view: View,
    library: library::Library,
    bus: Option<usize>,
    slot: usize,
    trim_start: bool,
    meter: oxyloops_song::Levels,
    screenshot: Option<PathBuf>,
    capture_sent: bool,
}
impl Studio {
    fn new(song: Song, screenshot: Option<PathBuf>) -> Self {
        let live = screenshot.is_none();
        let plugin_host = plugin_host::PluginHost::new(live);
        let audio = Audio::new_with_bridge(live, &song, Some(plugin_host.rt_bridge()));
        plugin_host.sync_song(&song);
        let audio_devices = if live {
            Audio::list_devices()
        } else {
            Vec::new()
        };
        let input_devices = if live {
            Audio::list_input_devices()
        } else {
            Vec::new()
        };
        let midi = midi::MidiHost::new(live);
        let midi_inputs = midi.list_inputs();
        let midi_outputs = midi.list_outputs();
        let recovery = recovery::RecoveryStore::default_dir();
        let recovery_prompt = if live { recovery.pending() } else { None };
        Self {
            saved: song.clone(),
            song,
            audio,
            audio_modal: false,
            settings_tab: ui::SettingsTab::AudioMidi,
            audio_config: audio::AudioConfig::default(),
            audio_devices,
            input_devices,
            audio_notice: String::new(),
            plugin_host,
            slicer_mode: false,
            selected_slice: 0,
            slice_drag: None,
            midi,
            midi_config: midi::MidiConfig::default(),
            midi_inputs,
            midi_outputs,
            midi_notice: String::new(),
            midi_activity: None,
            midi_learn_target: None,
            metronome: false,
            rec_armed: false,
            rec_mode: RecordMode::Notes,
            rec_notes: HashMap::new(),
            rec_take_count: 0,
            recovery,
            recovery_prompt,
            edit_gen: 0,
            autosaved_gen: 0,
            last_autosave: Instant::now(),
            autosave_job: None,
            history: History::default(),
            channel: 0,
            pattern: 0,
            playlist_zoom: 136.,
            playlist_snap: 16,
            selected_clip: None,
            clip_drag: None,
            selected_auto_clip: None,
            auto_drag: None,
            selected_audio_clip: None,
            audio_drag: None,
            eq_band: 2,
            ruler_drag_bar: None,
            pr_snap: TICKS_PER_STEP as u32,
            pr_zoom_x: 512.,
            pr_row_h: 16.,
            pr_scroll: egui::Vec2::ZERO,
            pr_last_channel: None,
            pr_note_ticks: 24,
            pr_slide_draw: false,
            pr_ghosts: true,
            pr_lane: ui::NoteLane::Velocity,
            selected_notes: BTreeSet::new(),
            pr_drag: None,
            browser_open: false,
            pattern_mode: false,
            editor_mode: EditorMode::Step,
            focus: false,
            automate: false,
            length: 2,
            velocity: 85,
            typing_keys: true,
            held_keys: HashMap::new(),
            status: String::new(),
            close_prompt: false,
            job: None,
            view: View::Arrange,
            library: Default::default(),
            bus: Some(0),
            slot: 0,
            trim_start: false,
            meter: ZERO_LEVELS,
            screenshot,
            capture_sent: false,
        }
    }
    fn clamp_selection(&mut self) {
        self.song.clamp_loop_range();
        let max_ch = self.song.channels.len().saturating_sub(1);
        let max_trk = self.song.mixer_tracks.len().saturating_sub(1);
        let max_pat = self.song.patterns.len().saturating_sub(1);
        self.channel = self.channel.min(max_ch);
        self.pattern = self.pattern.min(max_pat);
        if let Some(bus) = &mut self.bus {
            *bus = (*bus).min(max_trk);
        }
        self.eq_band = self.eq_band.min(6);
        self.playlist_zoom = self.playlist_zoom.clamp(48., 320.);
        self.pr_zoom_x = self.pr_zoom_x.clamp(192., 1536.);
        self.pr_row_h = self.pr_row_h.clamp(10., 28.);
        if self
            .selected_clip
            .is_some_and(|id| !self.song.clips.iter().any(|c| c.id == id))
        {
            self.selected_clip = None;
        }
        if self
            .selected_auto_clip
            .is_some_and(|id| !self.song.auto_clips.iter().any(|c| c.id == id))
        {
            self.selected_auto_clip = None;
        }
        if self
            .selected_audio_clip
            .is_some_and(|id| !self.song.audio_clips.iter().any(|c| c.id == id))
        {
            self.selected_audio_clip = None;
            self.audio_drag = None;
        }
        let pat_steps = self.song.patterns[self.pattern].steps() as u16;
        let pat_ticks = self.song.patterns[self.pattern].ticks() as u32;
        self.length = self.length.clamp(1, pat_steps.max(1));
        self.pr_note_ticks = self.pr_note_ticks.clamp(1, pat_ticks.max(1));
        let pat_id = self.song.patterns[self.pattern].id;
        let ch_id = self.song.channels[self.channel].id;
        if let Some(drag) = &self.pr_drag
            && (drag.pattern_id != pat_id || drag.channel_id != ch_id)
        {
            self.pr_drag = None;
        }
        let live_keys: BTreeSet<NoteKey> = self.song.patterns[self.pattern]
            .notes(ch_id)
            .iter()
            .map(|n| n.key())
            .collect();
        self.selected_notes.retain(|k| live_keys.contains(k));
    }
    fn refresh(&self) {
        self.plugin_host.sync_song(&self.song);
        self.audio
            .refresh(&self.song, self.pattern_mode.then_some(self.pattern))
    }
    fn release_held_keys(&mut self) {
        if !self.held_keys.is_empty() {
            self.held_keys.clear();
            self.audio.release_live_notes();
        }
    }
    fn current_tick(&self, phase: f32) -> u32 {
        let pat_ticks = self.song.patterns[self.pattern].ticks().max(1);
        let raw = if self.pattern_mode {
            (phase * pat_ticks as f32).round() as usize
        } else {
            let (loop_start, loop_bars) = self.song.song_loop_bars();
            let abs_bars = loop_start as f32 + phase * loop_bars as f32;
            (abs_bars * TICKS_PER_BAR as f32).round() as usize % pat_ticks
        };
        raw.min(pat_ticks - 1) as u32
    }
    fn record_note_on(&mut self, ch: usize, pitch: u8, velocity: u8, phase: f32) {
        let (playing, _) = self.audio.status();
        if !self.rec_armed || self.rec_mode != RecordMode::Notes || !playing {
            return;
        }
        let raw = self.current_tick(phase);
        let tick = midi::quantize_tick(raw, self.pr_snap, self.midi_config.quantize_record);
        self.rec_notes
            .insert((ch, pitch), (tick, velocity.clamp(1, 100)));
    }
    fn record_note_off(&mut self, ch: usize, pitch: u8, phase: f32) {
        let Some((start_tick, velocity)) = self.rec_notes.remove(&(ch, pitch)) else {
            return;
        };
        let Some(ch_id) = self.song.channels.get(ch).map(|c| c.id) else {
            return;
        };
        let pat_ticks = self.song.patterns[self.pattern].ticks() as u32;
        let now_tick = midi::quantize_tick(
            self.current_tick(phase),
            self.pr_snap,
            self.midi_config.quantize_record,
        );
        let len = if now_tick > start_tick {
            now_tick - start_tick
        } else {
            self.pr_snap.max(TICKS_PER_STEP as u32)
        };
        let note = Note {
            tick: start_tick.min(pat_ticks.saturating_sub(1)),
            pitch,
            length: len.min(pat_ticks.saturating_sub(start_tick)).max(1),
            velocity: velocity.clamp(1, 100),
            pan: 0,
            slide: false,
        };
        self.song.place_note(self.pattern, ch_id, note);
    }
    fn finish_audio_recording(&mut self) {
        if !self.audio.is_recording_audio() {
            return;
        }
        let take_num = self.rec_take_count + 1;
        let name = format!("Take {take_num}");
        if let Some(res) = self.audio.stop_recording(name) {
            match res {
                Ok(take) => {
                    self.rec_take_count = take_num;
                    let trk = self.song.channels[self.channel].mixer_track;
                    let free_track = (0..self.song.playlist_tracks.len()).find(|&t| {
                        !self.song.clips.iter().any(|c| c.track == t)
                            && !self.song.audio_clips.iter().any(|a| a.track == t)
                    });
                    let pl_trk = free_track
                        .or_else(|| self.song.add_playlist_track())
                        .unwrap_or(0);
                    let dropped = take.dropped_samples;
                    if let Some(id) = self
                        .song
                        .add_audio_asset_and_clip(take.asset, pl_trk, trk, 0)
                    {
                        self.selected_audio_clip = Some(id);
                        self.status = if dropped > 0 {
                            format!("Recorded Take {take_num} ({dropped} dropped samples)")
                        } else {
                            format!("Recorded Take {take_num} onto Playlist")
                        };
                    }
                }
                Err(e) => {
                    self.status = format!("Recording error • {e}");
                }
            }
        }
    }
    fn toggle_transport_play(&mut self) {
        let (playing, _) = self.audio.status();
        if playing {
            self.finish_audio_recording();
            self.rec_notes.clear();
            self.audio.toggle();
        } else {
            if self.rec_armed && self.rec_mode == RecordMode::Audio {
                let dev = self.audio_config.input_device.clone();
                if let Err(err) = self.audio.start_recording(dev.as_deref()) {
                    self.status = format!("Input error • {err}");
                } else {
                    self.status = "Recording audio…".into();
                }
            }
            self.audio.toggle();
        }
    }
    fn stop_transport(&mut self) {
        self.finish_audio_recording();
        self.rec_notes.clear();
        self.audio.stop();
    }
    fn background(&mut self, job: impl FnOnce() -> Result<Finished, String> + Send + 'static) {
        if self.job.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        self.status = "Working…".into();
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
    }
    fn load(&mut self, path: PathBuf) {
        self.background(move || open(&path).map(|s| Finished::Opened(Box::new(s))));
    }
    fn import_wav(&mut self, path: PathBuf) {
        let channel = self.channel.min(MAX_CHANNELS - 1);
        self.background(move || import(&path).map(|sample| Finished::Imported(channel, sample)));
    }
    fn import_audio_asset(&mut self, path: PathBuf) {
        self.background(move || import_audio_file(&path).map(Finished::ImportedAsset));
    }
    fn import_midi(&mut self, path: PathBuf) {
        let pat_idx = self.pattern;
        self.background(move || {
            import_smf_file(&path).map(|smf| Finished::ImportedMidi(pat_idx, smf))
        });
    }
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.autosave_job {
            match rx.try_recv() {
                Ok(Ok(rev)) => {
                    self.autosaved_gen = self.autosaved_gen.max(rev);
                    self.autosave_job = None;
                }
                Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.autosave_job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(job) = &self.job else { return };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(16));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("File operation interrupted".into()),
        };
        self.job = None;
        self.status = match result {
            Ok(Finished::Opened(song)) => {
                self.stop_transport();
                self.song = *song;
                self.saved = self.song.clone();
                self.channel = 0;
                self.pattern = 0;
                self.selected_clip = None;
                self.clip_drag = None;
                self.selected_auto_clip = None;
                self.auto_drag = None;
                self.selected_audio_clip = None;
                self.audio_drag = None;
                self.eq_band = 2;
                self.selected_slice = 0;
                self.slice_drag = None;
                self.ruler_drag_bar = None;
                self.selected_notes.clear();
                self.pr_drag = None;
                self.pr_last_channel = None;
                self.pattern_mode = false;
                self.bus = Some(0);
                self.clamp_selection();
                self.refresh();
                "Project opened".into()
            }
            Ok(Finished::Imported(channel, sample)) => {
                self.stop_transport();
                self.channel = channel.min(self.song.channels.len().saturating_sub(1));
                self.view = View::Sampler;
                self.song.channels[self.channel].sample = Some(sample);
                self.song.channels[self.channel].slicer.slices.clear();
                self.song.channels[self.channel].slicer.enabled = false;
                self.selected_slice = 0;
                self.slice_drag = None;
                "Sample loaded. Project saves include the complete recording.".into()
            }
            Ok(Finished::ImportedAsset(asset)) => {
                let name = asset.name.clone();
                let mixer_track = self.song.channels[self.channel].mixer_track;
                let free_track = (0..self.song.playlist_tracks.len()).find(|&t| {
                    !self.song.clips.iter().any(|c| c.track == t)
                        && !self.song.audio_clips.iter().any(|a| a.track == t)
                });
                let track = free_track
                    .or_else(|| self.song.add_playlist_track())
                    .unwrap_or(0);
                if let Some(id) = self
                    .song
                    .add_audio_asset_and_clip(asset, track, mixer_track, 0)
                {
                    self.selected_audio_clip = Some(id);
                    self.selected_clip = None;
                    self.selected_auto_clip = None;
                    self.view = View::Arrange;
                    format!("Imported audio clip: {name}")
                } else {
                    "Could not add audio clip (limit reached)".into()
                }
            }
            Ok(Finished::ImportedMidi(pat_idx, smf)) => {
                let count = self
                    .song
                    .import_smf_into_pattern(&smf, pat_idx, self.channel);
                if let Some(bpm) = smf.bpm {
                    self.song.bpm = bpm;
                }
                if count > 0 {
                    format!("Imported {count} MIDI note(s)")
                } else {
                    "No note events found in MIDI file".into()
                }
            }
            Ok(Finished::Saved(song)) => {
                self.saved = *song;
                self.autosaved_gen = self.edit_gen;
                self.recovery.clear();
                "Project saved".into()
            }
            Ok(Finished::Exported(msg)) => msg,
            Err(error) => format!("File error • {error}"),
        };
    }
    fn save(&mut self, wav: bool) {
        let suffix = if wav { "wav" } else { "json" };
        let Some(mut path) = rfd::FileDialog::new()
            .set_file_name(format!("OxyLoops-{}bpm.{suffix}", self.song.bpm))
            .add_filter(suffix, &[suffix])
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension(suffix);
        }
        if path.exists() {
            self.status = "Choose a new filename to keep the existing file safe".into();
            return;
        }
        let song = self.song.clone();
        self.background(move || {
            if wav {
                let samples = if song.has_active_plugins() {
                    if let Some(bin) = plugin_host::find_worker_binary() {
                        let mut session = plugin_host::OfflinePluginSession::open(&bin)?;
                        song.render_stereo_with_plugins(None, Some(&mut session))
                    } else {
                        song.render(None)
                    }
                } else {
                    song.render(None)
                };
                write_new(&path, &oxyloops_engine::stereo_wav(&samples))
                    .map_err(|e| e.to_string())?;
                Ok(Finished::Exported("Exported stereo WAV".into()))
            } else {
                write_new(&path, &song.save()).map_err(|e| e.to_string())?;
                Ok(Finished::Saved(Box::new(song)))
            }
        });
    }
    fn save_bundle(&mut self) {
        let Some(mut path) = rfd::FileDialog::new()
            .set_file_name(format!("OxyLoops-{}bpm.oxyloops.zip", self.song.bpm))
            .add_filter("OxyLoops bundle", &["zip"])
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("zip");
        }
        if path.exists() {
            self.status = "Choose a new filename to keep the existing bundle safe".into();
            return;
        }
        let song = self.song.clone();
        self.background(move || {
            let bytes = song.save_bundle()?;
            write_new(&path, &bytes).map_err(|e| e.to_string())?;
            Ok(Finished::Saved(Box::new(song)))
        });
    }
    fn export_stems_zip(&mut self) {
        let Some(mut path) = rfd::FileDialog::new()
            .set_file_name(format!("OxyLoops-{}bpm-stems.zip", self.song.bpm))
            .add_filter("ZIP archive", &["zip"])
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("zip");
        }
        if path.exists() {
            self.status = "Choose a new filename to keep the existing file safe".into();
            return;
        }
        let song = self.song.clone();
        self.background(move || {
            let stems = if song.has_active_plugins() {
                if let Some(bin) = plugin_host::find_worker_binary() {
                    let mut session = plugin_host::OfflinePluginSession::open(&bin)?;
                    song.render_stems_with_plugins(true, Some(&mut session))
                } else {
                    song.render_stems(true)
                }
            } else {
                song.render_stems(true)
            };
            let bytes = bundle::write_stems_zip(&stems)?;
            write_new(&path, &bytes).map_err(|e| e.to_string())?;
            Ok(Finished::Exported(format!(
                "Exported {} stems to ZIP",
                stems.len()
            )))
        });
    }
    fn export_stems_folder(&mut self) {
        let Some(dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let song = self.song.clone();
        self.background(move || {
            let stems = if song.has_active_plugins() {
                if let Some(bin) = plugin_host::find_worker_binary() {
                    let mut session = plugin_host::OfflinePluginSession::open(&bin)?;
                    song.render_stems_with_plugins(true, Some(&mut session))
                } else {
                    song.render_stems(true)
                }
            } else {
                song.render_stems(true)
            };
            for stem in &stems {
                if dir.join(&stem.filename).exists() {
                    return Err(format!(
                        "Destination {} already exists; choose an empty folder",
                        stem.filename
                    ));
                }
            }
            for stem in &stems {
                let bytes = oxyloops_engine::stereo_wav(&stem.audio);
                write_new(&dir.join(&stem.filename), &bytes).map_err(|e| e.to_string())?;
            }
            Ok(Finished::Exported(format!(
                "Exported {} stem WAV files",
                stems.len()
            )))
        });
    }
    fn export_midi(&mut self, pattern_idx: Option<usize>) {
        let label = match pattern_idx {
            Some(i) => format!("OxyLoops-pattern-{}.mid", i + 1),
            None => format!("OxyLoops-{}bpm.mid", self.song.bpm),
        };
        let Some(mut path) = rfd::FileDialog::new()
            .set_file_name(&label)
            .add_filter("MIDI file", &["mid", "midi"])
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("mid");
        }
        if path.exists() {
            self.status = "Choose a new filename to keep the existing MIDI file safe".into();
            return;
        }
        let song = self.song.clone();
        self.background(move || {
            let bytes = oxyloops_song::midi::export_smf(&song, pattern_idx);
            write_new(&path, &bytes).map_err(|e| e.to_string())?;
            Ok(Finished::Exported("Exported MIDI file".into()))
        });
    }
    fn toggle_note(&mut self, step: u16, pitch: u8, length: u16) {
        let Some(ch_id) = self.song.channels.get(self.channel).map(|c| c.id) else {
            return;
        };
        let tick = u32::from(step) * TICKS_PER_STEP as u32;
        let len = u32::from(length.max(1)) * TICKS_PER_STEP as u32;
        self.song
            .toggle_note(self.pattern, ch_id, tick, pitch, len, self.velocity);
    }
    fn capture(&mut self, ctx: &egui::Context) {
        if (self.view == View::Library || self.browser_open) && self.library.busy() {
            ctx.request_repaint_after(Duration::from_millis(30));
            return;
        }
        let Some(path) = self.screenshot.as_ref() else {
            return;
        };
        if !self.capture_sent {
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            self.capture_sent = true;
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = image {
            let mut bytes = Vec::new();
            let mut encoder =
                png::Encoder::new(&mut bytes, img.width() as u32, img.height() as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(img.as_raw())
                .unwrap();
            write_new(path, &bytes).expect("Choose a writable, unused screenshot path");
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}
impl eframe::App for Studio {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.song != self.saved || self.job.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.close_prompt = true;
            } else {
                self.finish_audio_recording();
                self.recovery.clear();
            }
        }
        let before = self.song.clone();
        let mode = self.pattern_mode.then_some(self.pattern);
        self.poll(ctx);
        let history = self.interface(ctx);
        if self.job.is_some() {
            egui::Modal::new("working".into()).show(ctx, |ui| {
                ui.label("Processing audio and project data…");
            });
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        let held = ctx.input(|i| i.pointer.primary_down());
        if let Some(redo) = history {
            self.history.move_edit(&mut self.song, redo);
            self.clamp_selection();
            self.edit_gen = self.edit_gen.wrapping_add(1);
            self.refresh();
        } else if self.song != before {
            self.history.record(before, held);
            self.clamp_selection();
            self.edit_gen = self.edit_gen.wrapping_add(1);
            self.refresh();
        } else if mode != self.pattern_mode.then_some(self.pattern) {
            self.audio.set_mode(self.pattern_mode, self.pattern);
        }
        if !held {
            self.history.gesture = false;
        }
        // Periodic crash-recovery autosave (off in screenshot capture mode).
        if self.screenshot.is_none()
            && self.edit_gen != self.autosaved_gen
            && self.autosave_job.is_none()
            && self.last_autosave.elapsed() >= AUTOSAVE_INTERVAL
        {
            let store = self.recovery.clone();
            let snapshot = self.song.clone();
            let rev = self.edit_gen;
            let (tx, rx) = mpsc::channel();
            self.autosave_job = Some(rx);
            self.last_autosave = Instant::now();
            std::thread::spawn(move || {
                let _ = tx.send(store.write_snapshot(&snapshot).map(|_| rev));
            });
        }
        if let Some(meta) = self.recovery_prompt.clone() {
            let mut action = None;
            egui::Modal::new("recovery".into()).show(ctx, |ui| {
                ui.heading("Recover unsaved session?");
                ui.label(format!(
                    "Found autosave snapshot: {} BPM • {} bars • {} channels.",
                    meta.bpm, meta.bars, meta.channels
                ));
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    if ui.button("Recover unsaved session").clicked() {
                        action = Some(0);
                    }
                    if ui.button("Discard recovery").clicked() {
                        action = Some(1);
                    }
                    if ui.button("Keep for later").clicked() {
                        action = Some(2);
                    }
                });
            });
            match action {
                Some(0) => {
                    match self.recovery.load_snapshot() {
                        Ok(song) => {
                            self.stop_transport();
                            self.song = song;
                            self.clamp_selection();
                            self.refresh();
                            self.status = "Recovered autosaved session".into();
                        }
                        Err(e) => {
                            self.status = format!("Recovery failed • {e}");
                        }
                    }
                    self.recovery_prompt = None;
                }
                Some(1) => {
                    self.recovery.clear();
                    self.recovery_prompt = None;
                }
                Some(2) => {
                    self.recovery_prompt = None;
                }
                _ => {}
            }
        }
        if self.close_prompt {
            egui::Modal::new("close".into()).show(ctx, |ui| {
                ui.heading("Close OxyLoops?");
                if self.job.is_some() {
                    ui.label("Wait for the file operation to finish.");
                } else if ui.button("Discard unsaved edits and close").clicked() {
                    self.finish_audio_recording();
                    self.recovery.clear();
                    self.saved = self.song.clone();
                    self.close_prompt = false;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                if ui.button("Keep editing").clicked() {
                    self.close_prompt = false;
                }
            });
        }
        self.capture(ctx);
    }
}

fn load_window_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../packaging/icons/oxyloops-64.png");
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let rgba = buf[..info.buffer_size()].to_vec();
    Some(egui::IconData {
        rgba,
        width: info.width,
        height: info.height,
    })
}

fn main() -> eframe::Result<()> {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version" || arg == "-V")
    {
        println!("OxyLoops {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut args = std::env::args_os().skip(1).peekable();
    let mut screenshot = None;
    let mut view = View::Arrange;
    let mut library = None;
    let mut browser_open = false;
    let mut audio_modal = false;
    let mut settings_tab = ui::SettingsTab::AudioMidi;
    let mut synth_mode = false;
    let mut slicer_mode = false;
    let mut stretch_demo = false;
    let mut pianoroll_lane: Option<ui::NoteLane> = None;
    let mut opened_from_cli = false;
    let mut song = Song::default();
    while let Some(arg) = args.next() {
        if arg == "--library" {
            view = View::Library;
            library = args.next().map(PathBuf::from);
        } else if arg == "--browser" {
            browser_open = true;
            if args
                .peek()
                .is_some_and(|next| !next.to_string_lossy().starts_with("--"))
            {
                library = args.next().map(PathBuf::from);
            }
        } else if arg == "--mixer" {
            view = View::Mixer
        } else if arg == "--sampler" {
            view = View::Sampler
        } else if arg == "--synth" {
            synth_mode = true;
            view = View::Sampler;
        } else if arg == "--slicer" {
            slicer_mode = true;
            view = View::Sampler;
        } else if arg == "--stretch" {
            stretch_demo = true;
            view = View::Arrange;
        } else if arg == "--plugins" {
            audio_modal = true;
            settings_tab = ui::SettingsTab::Plugins;
        } else if arg == "--pianoroll" {
            view = View::Arrange;
            if args.peek().is_some_and(|next| next == "pan") {
                args.next();
                pianoroll_lane = Some(ui::NoteLane::Pan);
            } else {
                pianoroll_lane = Some(ui::NoteLane::Velocity);
            }
        } else if arg == "--audio" {
            audio_modal = true
        } else if arg == "--screenshot" {
            screenshot = Some(PathBuf::from(args.next().expect("Missing PNG filename")))
        } else {
            opened_from_cli = true;
            song = open(Path::new(&arg)).unwrap_or_else(|e| {
                eprintln!("Cannot open project: {e}");
                std::process::exit(1)
            });
        }
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1280., 860.])
        .with_min_inner_size([940., 680.]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "OxyLoops",
        options,
        Box::new(move |cc| {
            ui::theme(&cc.egui_ctx);
            let mut studio = Studio::new(song, screenshot);
            if opened_from_cli {
                studio.recovery_prompt = None;
            }
            studio.view = view;
            studio.browser_open = browser_open;
            studio.audio_modal = audio_modal;
            studio.settings_tab = settings_tab;
            if view == View::Mixer
                && let Some((ti, si)) =
                    studio
                        .song
                        .mixer_tracks
                        .iter()
                        .enumerate()
                        .find_map(|(ti, t)| {
                            t.inserts
                                .slots
                                .iter()
                                .position(|s| {
                                    matches!(
                                        s.effect,
                                        oxyloops_song::effects::Effect::ParametricEq { .. }
                                    )
                                })
                                .map(|si| (ti, si))
                        })
            {
                studio.bus = Some(ti);
                studio.slot = si;
            }
            if let Some(lane) = pianoroll_lane {
                studio.editor_mode = EditorMode::PianoRoll;
                studio.focus = true;
                studio.pr_lane = lane;
                if let Some(idx) = studio
                    .song
                    .channels
                    .iter()
                    .position(|c| c.generator == oxyloops_song::Generator::Synth)
                {
                    studio.channel = idx;
                }
            }
            if synth_mode {
                let target = studio
                    .song
                    .channels
                    .iter()
                    .position(|c| {
                        c.sample.is_none() && c.generator == oxyloops_song::Generator::Synth
                    })
                    .or_else(|| studio.song.add_channel(oxyloops_song::Generator::Synth));
                if let Some(idx) = target {
                    studio.channel = idx;
                    studio.bus = Some(idx);
                    studio.saved = studio.song.clone();
                    studio.refresh();
                }
            }
            if slicer_mode {
                let existing = studio.song.channels.iter().position(|c| c.sample.is_some());
                let idx = existing.unwrap_or_else(|| {
                    let rate = oxyloops_engine::RATE as u32;
                    let total = rate as usize * 2;
                    let mut pcm = vec![0i16; total];
                    for hit in 0..8 {
                        let start = hit * (total / 8);
                        let freq = if hit % 2 == 0 { 160. } else { 320. };
                        for i in 0..9000 {
                            let t = i as f32 / rate as f32;
                            let env = (-t * 22.).exp();
                            let s = ((t * freq * std::f32::consts::TAU).sin() * 0.72
                                + (t * freq * 3.1 * std::f32::consts::TAU).sin() * 0.28)
                                * env;
                            pcm[start + i] = (s * 29_000.) as i16;
                        }
                    }
                    let sample =
                        Sample::from_pcm_i16("break-demo.wav".into(), rate, 1, pcm).unwrap();
                    studio.song.add_sample_channel(sample).unwrap_or(0)
                });
                if studio.song.channels[idx].slicer.slices.is_empty() {
                    studio.song.auto_slice_channel(idx);
                    studio.song.dump_slicer_to_pattern(idx, 0, 1);
                }
                studio.channel = idx;
                studio.slicer_mode = true;
                studio.selected_slice = 1.min(
                    studio.song.channels[idx]
                        .slicer
                        .slices
                        .len()
                        .saturating_sub(1),
                );
                studio.saved = studio.song.clone();
                studio.refresh();
            }
            if stretch_demo {
                let rate = oxyloops_engine::RATE as u32;
                let frames = rate as usize * 3;
                let mut pcm = Vec::with_capacity(frames * 2);
                for i in 0..frames {
                    let t = i as f32 / rate as f32;
                    let env = 0.55 + 0.35 * (t * 2.5 * std::f32::consts::TAU).sin();
                    let s = ((t * 220. * std::f32::consts::TAU).sin() * 0.5
                        + (t * 330. * std::f32::consts::TAU).sin() * 0.35)
                        * env;
                    pcm.push((s * 28_000.) as i16);
                    pcm.push((s * 0.85 * 28_000.) as i16);
                }
                let asset = AudioAsset::from_pcm_i16(0, "Synth Loop".into(), rate, 2, pcm).unwrap();
                let trk = studio.song.mixer_tracks[6].id;
                if let Some(ac_id) = studio.song.add_audio_asset_and_clip(asset, 2, trk, 0) {
                    studio.song.fit_audio_clip_to_bars(ac_id, 2);
                    if let Some(ac) = studio.song.audio_clips.iter_mut().find(|c| c.id == ac_id) {
                        ac.pitch_semitones = 3;
                    }
                    studio.selected_audio_clip = Some(ac_id);
                }
                studio
                    .song
                    .add_plugin_channel(oxyloops_song::PluginSpec::default_fm_synth());
                studio.song.mixer_tracks[0]
                    .inserts
                    .slots
                    .push(oxyloops_song::effects::Insert {
                        bypass: false,
                        effect: oxyloops_song::effects::Effect::Plugin(
                            oxyloops_song::PluginSpec::default_chorus(),
                        ),
                    });
                studio.song.bars = studio.song.bars.max(4);
                studio.saved = studio.song.clone();
                studio.refresh();
            }
            if let Some(folder) = library {
                studio.library.browse(folder)
            }
            Ok(Box::new(studio))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn undo_a_gesture_and_fork() {
        let mut history = History::default();
        let mut song = Song::default();
        history.record(song.clone(), true);
        song.bpm = 123;
        history.record(song.clone(), true);
        song.bpm = 150;
        history.move_edit(&mut song, false);
        assert_eq!(song.bpm, 120);
        history.move_edit(&mut song, true);
        assert_eq!(song.bpm, 150);
        history.move_edit(&mut song, false);
        history.record(song.clone(), false);
        assert!(history.future.is_empty());
    }
    #[test]
    fn saved_project_is_independent_of_original_wav() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.wav");
        let original = oxyloops_engine::wav(&[0.25, 0.5, -0.5]);
        std::fs::write(&path, &original).unwrap();
        let mut song = Song::default();
        let mut sample = import(&path).unwrap();
        sample.start = 1;
        song.channels[1].sample = Some(sample);
        let project = dir.path().join("project.json");
        write_new(&project, &song.save()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::rename(&path, dir.path().join("moved.wav")).unwrap();
        let restored = open(&project).unwrap();
        assert_eq!(song, restored);
        assert_eq!(
            restored.preview(1, oxyloops_song::ROOT_PITCH),
            [[0.5, 0.5], [-0.5, -0.5]]
        );
    }
    #[test]
    fn protect_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.json");
        write_new(&path, &Song::default().save()).unwrap();
        assert!(write_new(&path, b"oops").is_err());
        assert_eq!(open(&path).unwrap(), Song::default());
    }
    #[test]
    fn window_icon_and_version_match_release() {
        let icon = load_window_icon().expect("embedded 64x64 RGBA window icon");
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        assert_eq!(env!("CARGO_PKG_VERSION"), "0.0.1");
    }
}
