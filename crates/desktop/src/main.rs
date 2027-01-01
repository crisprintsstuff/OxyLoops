mod audio;
mod library;
mod ui;
use audio::Audio;
use eframe::egui::{self, ViewportCommand};
use oxyloops_song::{Note, Sample, Song};
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
};

const LIMIT: u64 = 48 * 1024 * 1024;
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum View {
    #[default]
    Arrange,
    Sampler,
    Mixer,
    Library,
}

enum Finished {
    Opened(Box<Song>),
    Saved(Box<Song>),
    Imported(usize, Sample),
    Exported,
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

fn open(path: &Path) -> Result<Song, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Project exceeds 48 MiB".into());
    }
    Song::load(&bytes)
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
    lane: usize,
    page: usize,
    bank: usize,
    pattern_mode: bool,
    focus: bool,
    automate: bool,
    length: u8,
    velocity: u8,
    typing_keys: bool,
    held_keys: HashMap<egui::Key, (usize, u8)>,
    audio: Audio,
    audio_modal: bool,
    audio_config: audio::AudioConfig,
    audio_devices: Vec<audio::DeviceInfo>,
    audio_notice: String,
    status: String,
    close_prompt: bool,
    job: Option<mpsc::Receiver<Result<Finished, String>>>,
    view: View,
    library: library::Library,
    bus: usize,
    slot: usize,
    trim_start: bool,
    meter: oxyloops_song::Levels,
    screenshot: Option<PathBuf>,
    capture_sent: bool,
}
impl Studio {
    fn new(song: Song, screenshot: Option<PathBuf>) -> Self {
        let audio = Audio::new(screenshot.is_none(), &song);
        let audio_devices = if screenshot.is_none() {
            Audio::list_devices()
        } else {
            Vec::new()
        };
        Self {
            saved: song.clone(),
            song,
            audio,
            audio_modal: false,
            audio_config: audio::AudioConfig::default(),
            audio_devices,
            audio_notice: String::new(),
            history: History::default(),
            lane: 0,
            page: 0,
            bank: 0,
            pattern_mode: false,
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
            bus: 0,
            slot: 0,
            trim_start: false,
            meter: Default::default(),
            screenshot,
            capture_sent: false,
        }
    }
    fn refresh(&self) {
        self.audio
            .refresh(&self.song, self.pattern_mode.then_some(self.bank))
    }
    fn release_held_keys(&mut self) {
        if !self.held_keys.is_empty() {
            self.held_keys.clear();
            self.audio.release_live_notes();
        }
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
        let lane = self.lane;
        self.background(move || import(&path).map(|sample| Finished::Imported(lane, sample)));
    }
    fn poll(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("File operation interrupted".into()),
        };
        self.job = None;
        self.status = match result {
            Ok(Finished::Opened(song)) => {
                self.audio.stop();
                self.song = *song;
                self.saved = self.song.clone();
                self.page = 0;
                self.bank = 0;
                self.pattern_mode = false;
                "Project opened".into()
            }
            Ok(Finished::Imported(lane, sample)) => {
                self.audio.stop();
                self.lane = lane;
                self.view = View::Sampler;
                self.song.lanes[lane].sample = Some(sample);
                "Sample loaded. Project saves include the complete recording.".into()
            }
            Ok(Finished::Saved(song)) => {
                self.saved = *song;
                "Project saved".into()
            }
            Ok(Finished::Exported) => "Exported stereo WAV".into(),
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
                write_new(&path, &oxyloops_engine::stereo_wav(&song.render(None)))
                    .map_err(|e| e.to_string())?;
                Ok(Finished::Exported)
            } else {
                write_new(&path, &song.save()).map_err(|e| e.to_string())?;
                Ok(Finished::Saved(Box::new(song)))
            }
        });
    }
    fn toggle_note(&mut self, step: u8, pitch: u8) {
        let notes = &mut self.song.lanes[self.lane].patterns[self.bank];
        if let Some(i) = notes.iter().position(|n| n.covers(step, pitch)) {
            notes.remove(i);
        } else {
            let next = notes
                .iter()
                .filter(|n| n.pitch == pitch && n.step > step)
                .map(|n| n.step)
                .min()
                .unwrap_or(16);
            let length = if self.lane < 6 {
                1
            } else {
                self.length.min(next - step)
            };
            notes.push(Note {
                step,
                pitch,
                length,
                velocity: self.velocity,
            });
        }
    }
    fn capture(&mut self, ctx: &egui::Context) {
        if self.view == View::Library && self.library.busy() {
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
        if ctx.input(|i| i.viewport().close_requested())
            && (self.song != self.saved || self.job.is_some())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.close_prompt = true;
        }
        let before = self.song.clone();
        let mode = self.pattern_mode.then_some(self.bank);
        self.poll(ctx);
        let history = self.interface(ctx);
        if self.job.is_some() {
            egui::Modal::new("working".into()).show(ctx, |ui| {
                ui.label("Processing audio and project data…");
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        let held = ctx.input(|i| i.pointer.primary_down());
        if let Some(redo) = history {
            self.history.move_edit(&mut self.song, redo);
            self.refresh();
        } else if self.song != before {
            self.history.record(before, held);
            self.refresh();
        } else if mode != self.pattern_mode.then_some(self.bank) {
            self.audio.set_mode(self.pattern_mode, self.bank);
        }
        if !held {
            self.history.gesture = false;
        }
        if self.close_prompt {
            egui::Modal::new("close".into()).show(ctx, |ui| {
                ui.heading("Close OxyLoops?");
                if self.job.is_some() {
                    ui.label("Wait for the file operation to finish.");
                } else if ui.button("Discard unsaved edits and close").clicked() {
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

fn main() -> eframe::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut screenshot = None;
    let mut view = View::Arrange;
    let mut library = None;
    let mut audio_modal = false;
    let mut song = Song::default();
    while let Some(arg) = args.next() {
        if arg == "--library" {
            view = View::Library;
            library = args.next().map(PathBuf::from);
        } else if arg == "--mixer" {
            view = View::Mixer
        } else if arg == "--sampler" {
            view = View::Sampler
        } else if arg == "--audio" {
            audio_modal = true
        } else if arg == "--screenshot" {
            screenshot = Some(PathBuf::from(args.next().expect("Missing PNG filename")))
        } else {
            song = open(Path::new(&arg)).unwrap_or_else(|e| {
                eprintln!("Cannot open project: {e}");
                std::process::exit(1)
            });
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280., 860.])
            .with_min_inner_size([940., 680.]),
        ..Default::default()
    };
    eframe::run_native(
        "OxyLoops",
        options,
        Box::new(move |cc| {
            ui::theme(&cc.egui_ctx);
            let mut studio = Studio::new(song, screenshot);
            studio.view = view;
            studio.audio_modal = audio_modal;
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
        song.lanes[1].sample = Some(sample);
        let project = dir.path().join("project.json");
        write_new(&project, &song.save()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::rename(&path, dir.path().join("moved.wav")).unwrap();
        let restored = open(&project).unwrap();
        assert_eq!(song, restored);
        assert_eq!(restored.preview(1, 0), [[0.5, 0.5], [-0.5, -0.5]]);
    }
    #[test]
    fn protect_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.json");
        write_new(&path, &Song::default().save()).unwrap();
        assert!(write_new(&path, b"oops").is_err());
        assert_eq!(open(&path).unwrap(), Song::default());
    }
}
