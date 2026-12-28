mod audio;
mod ui;
use audio::Audio;
use eframe::egui::{self, ViewportCommand};
use oxyloops_song::{Note, Song};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
};

const LIMIT: u64 = 4 * 1024 * 1024;

fn open(path: &Path) -> Result<Song, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Project exceeds 4 MiB".into());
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
    audio: Audio,
    status: String,
    close_prompt: bool,
    export: Option<mpsc::Receiver<String>>,
    screenshot: Option<PathBuf>,
    capture_sent: bool,
}
impl Studio {
    fn new(song: Song, screenshot: Option<PathBuf>) -> Self {
        let audio = Audio::new(screenshot.is_none());
        audio.refresh(&song, None);
        Self {
            saved: song.clone(),
            song,
            audio,
            history: History::default(),
            lane: 0,
            page: 0,
            bank: 0,
            pattern_mode: false,
            focus: false,
            automate: false,
            length: 2,
            velocity: 85,
            status: String::new(),
            close_prompt: false,
            export: None,
            screenshot,
            capture_sent: false,
        }
    }
    fn refresh(&self) {
        self.audio
            .refresh(&self.song, self.pattern_mode.then_some(self.bank))
    }
    fn load(&mut self, path: PathBuf) {
        match open(&path) {
            Ok(song) => {
                self.audio.stop();
                self.song = song;
                self.page = 0;
                self.saved = self.song.clone();
                self.bank = 0;
                self.pattern_mode = false;
                self.status = format!("Opened {}", path.display());
            }
            Err(e) => self.status = format!("Could not open project • {e}"),
        }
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
        if wav {
            let (tx, rx) = mpsc::channel();
            self.export = Some(rx);
            self.status = "Rendering the full song…".into();
            let song = self.song.clone();
            std::thread::spawn(move || {
                let result = write_new(&path, &oxyloops_engine::stereo_wav(&song.render(None)));
                let _ = tx.send(match result {
                    Ok(()) => format!("Exported {}", path.display()),
                    Err(e) => format!("Export failed • {e}"),
                });
            });
        } else {
            self.status = match write_new(&path, &self.song.save()) {
                Ok(()) => {
                    self.saved = self.song.clone();
                    format!("Saved {}", path.display())
                }
                Err(e) => format!("Save failed • {e}"),
            }
        }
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
        if let Some(rx) = &self.export {
            if let Ok(message) = rx.try_recv() {
                self.export = None;
                self.status = message
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(50))
            }
        }
        if ctx.input(|i| i.viewport().close_requested())
            && (self.song != self.saved || self.export.is_some())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.close_prompt = true;
        }
        let before = self.song.clone();
        let mode = self.pattern_mode.then_some(self.bank);
        let history = self.interface(ctx);
        let held = ctx.input(|i| i.pointer.primary_down());
        if let Some(redo) = history {
            self.history.move_edit(&mut self.song, redo);
            self.refresh();
        } else if self.song != before {
            self.history.record(before, held);
            self.refresh();
        } else if mode != self.pattern_mode.then_some(self.bank) {
            self.refresh();
        }
        if !held {
            self.history.gesture = false;
        }
        if self.close_prompt {
            egui::Modal::new("close".into()).show(ctx, |ui| {
                ui.heading("Close OxyLoops?");
                if self.export.is_some() {
                    ui.label("Wait for WAV export to finish.");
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
    let mut song = Song::default();
    while let Some(arg) = args.next() {
        if arg == "--screenshot" {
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
            Ok(Box::new(Studio::new(song, screenshot)))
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
    fn protect_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.json");
        write_new(&path, &Song::default().save()).unwrap();
        assert!(write_new(&path, b"oops").is_err());
        assert_eq!(open(&path).unwrap(), Song::default());
    }
}
