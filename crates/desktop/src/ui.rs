use super::{EditorMode, Studio, View};
mod browser;
mod mixer;
mod pianoroll;
mod playlist;
mod plugin;
mod rack;
mod sampler;
mod settings;
mod slicer;
mod synth;
use crate::audio::Audio;
use eframe::egui::{Color32 as C, *};
use oxyloops_engine::STEPS;
use oxyloops_song::{
    Generator, MAX_CHANNELS, MAX_PATTERN_BARS, MAX_PATTERNS, MAX_PITCH, MAX_SONG_BARS, ROOT_PITCH,
    TICKS_PER_STEP,
};
pub(crate) use pianoroll::{NoteLane, PrDrag};
pub(crate) use playlist::{AudioDrag, AutoDrag, ClipDrag};
pub(crate) use settings::SettingsTab;
use std::time::{Duration, Instant};

const BG: C = C::from_rgb(16, 17, 22);
const PANEL: C = C::from_rgb(27, 29, 37);
const TEXT: C = C::from_rgb(237, 240, 249);
const DIM: C = C::from_rgb(157, 163, 181);
const GRID: C = C::from_rgb(48, 51, 63);
const LIME: C = C::from_rgb(194, 247, 127);
const COLORS: [C; 8] = [
    LIME,
    C::from_rgb(253, 148, 121),
    C::from_rgb(114, 220, 248),
    C::from_rgb(188, 160, 253),
    C::from_rgb(246, 202, 100),
    C::from_rgb(246, 148, 201),
    C::from_rgb(111, 227, 190),
    C::from_rgb(142, 174, 251),
];

pub fn theme(ctx: &Context) {
    let mut s = (*ctx.style()).clone();
    s.visuals = Visuals::dark();
    s.visuals.panel_fill = BG;
    s.visuals.override_text_color = Some(TEXT);
    s.visuals.widgets.inactive.weak_bg_fill = GRID;
    s.visuals.selection.bg_fill = C::from_rgb(70, 90, 66);
    s.spacing.button_padding = vec2(11., 6.);
    s.spacing.item_spacing = vec2(7., 5.);
    s.spacing.interact_size.y = 26.;
    s.text_styles
        .insert(TextStyle::Body, FontId::proportional(14.));
    s.text_styles
        .insert(TextStyle::Button, FontId::proportional(14.));
    ctx.set_style(s);
}

fn label(ui: &Ui, r: Rect, text: impl ToString, color: C, size: f32) {
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(size),
        color,
    );
}

fn tile(ui: &mut Ui, r: Rect, id: impl std::hash::Hash, color: C) -> Response {
    let resp = ui.interact(r, ui.id().with(id), Sense::click());
    ui.painter().rect_filled(
        r,
        4.,
        if resp.hovered() {
            color.lerp_to_gamma(C::WHITE, 0.12)
        } else {
            color
        },
    );
    resp
}

fn panel(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(PANEL)
        .corner_radius(10.)
        .inner_margin(14)
        .show(ui, draw);
}

fn accent(text: &str, color: C) -> Button<'static> {
    Button::new(RichText::new(text.to_owned()).strong().color(BG)).fill(color)
}

fn number(
    ui: &mut Ui,
    value: &mut impl emath::Numeric,
    range: std::ops::RangeInclusive<impl emath::Numeric>,
) {
    ui.add(DragValue::new(value).range(range));
}

fn typing_key_target(
    key: Key,
    channel: usize,
    pitched: bool,
    base_pitch: u8,
    channel_count: usize,
) -> Option<(usize, u8)> {
    if !pitched {
        let drum = match key {
            Key::Z => 0,
            Key::X => 1,
            Key::C => 2,
            Key::V => 3,
            Key::B => 4,
            Key::N => 5,
            _ => return None,
        };
        return (drum < channel_count).then_some((drum, ROOT_PITCH));
    }
    let offset = match key {
        Key::Z => 0,
        Key::S => 1,
        Key::X => 2,
        Key::D => 3,
        Key::C => 4,
        Key::V => 5,
        Key::G => 6,
        Key::B => 7,
        Key::H => 8,
        Key::N => 9,
        Key::J => 10,
        Key::M => 11,
        Key::Q => 12,
        Key::Num2 => 13,
        Key::W => 14,
        Key::Num3 => 15,
        Key::E => 16,
        Key::R => 17,
        Key::Num5 => 18,
        Key::T => 19,
        Key::Num6 => 20,
        Key::Y => 21,
        Key::Num7 => 22,
        Key::U => 23,
        _ => return None,
    };
    Some((channel, base_pitch.saturating_add(offset).min(MAX_PITCH)))
}

impl Studio {
    fn channel_uses_chromatic_keys(&self) -> bool {
        self.editor_mode == EditorMode::PianoRoll
            || self
                .song
                .channels
                .get(self.channel)
                .is_some_and(|c| c.generator.is_pitched_default())
    }

    fn handle_typing_keys(&mut self, ctx: &Context, phase: f32) {
        let allow = self.typing_keys
            && !ctx.wants_keyboard_input()
            && !self.close_prompt
            && !self.audio_modal
            && self.recovery_prompt.is_none()
            && self.job.is_none();
        let lost_focus = ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, Event::WindowFocused(false)))
        });
        let pitched = self.channel_uses_chromatic_keys();
        if !allow || lost_focus {
            self.release_held_keys();
            return;
        }
        let ch_count = self.song.channels.len();
        let base_pitch = self
            .song
            .channels
            .get(self.channel)
            .map_or(ROOT_PITCH, oxyloops_song::Channel::default_pitch);
        let events: Vec<_> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match *e {
                    Event::Key {
                        key,
                        pressed,
                        repeat,
                        modifiers,
                        ..
                    } => Some((key, pressed, repeat, modifiers)),
                    _ => None,
                })
                .collect()
        });
        for (key, pressed, repeat, modifiers) in events {
            if !pressed {
                if let Some((ch, pitch)) = self.held_keys.remove(&key) {
                    self.audio.live_note_off(ch, pitch);
                    self.record_note_off(ch, pitch, phase);
                }
                continue;
            }
            if repeat || modifiers.command || modifiers.ctrl || modifiers.alt {
                continue;
            }
            if let Some((ch, pitch)) =
                typing_key_target(key, self.channel, pitched, base_pitch, ch_count)
                && let std::collections::hash_map::Entry::Vacant(slot) = self.held_keys.entry(key)
            {
                slot.insert((ch, pitch));
                self.audio.live_note_on(ch, pitch, self.velocity);
                self.record_note_on(ch, pitch, self.velocity, phase);
            }
        }
    }

    fn handle_midi_input(&mut self, phase: f32) {
        use oxyloops_song::{
            MAX_MIDI_MAPPINGS,
            midi::{MidiCcMapping, MidiMessage, midi_velocity_to_note},
        };
        let events = self.midi.drain();
        if events.is_empty() {
            return;
        }
        self.midi_activity = Some(Instant::now());
        for msg in events {
            match msg {
                MidiMessage::NoteOn {
                    channel,
                    pitch,
                    velocity,
                } => {
                    if !self.midi_config.accepts_channel(channel) {
                        continue;
                    }
                    let vel = midi_velocity_to_note(velocity);
                    self.audio.live_note_on(self.channel, pitch, vel);
                    self.record_note_on(self.channel, pitch, vel, phase);
                    if self.midi_config.midi_thru {
                        self.midi.send_output(msg);
                    }
                }
                MidiMessage::NoteOff { channel, pitch } => {
                    if !self.midi_config.accepts_channel(channel) {
                        continue;
                    }
                    self.audio.live_note_off(self.channel, pitch);
                    self.record_note_off(self.channel, pitch, phase);
                    if self.midi_config.midi_thru {
                        self.midi.send_output(msg);
                    }
                }
                MidiMessage::ControlChange {
                    channel,
                    controller,
                    value,
                } => {
                    if !self.midi_config.accepts_channel(channel) {
                        continue;
                    }
                    if let Some(target) = self.midi_learn_target.take() {
                        if let Some(existing) = self
                            .song
                            .midi_mappings
                            .iter_mut()
                            .find(|m| m.cc == controller && m.midi_channel == Some(channel))
                        {
                            existing.target = target;
                        } else if self.song.midi_mappings.len() < MAX_MIDI_MAPPINGS {
                            self.song.midi_mappings.push(MidiCcMapping {
                                cc: controller,
                                midi_channel: Some(channel),
                                target,
                            });
                        }
                        self.midi_notice = format!("Learned CC {controller} (Ch {})", channel + 1);
                    } else {
                        let norm = f32::from(value) / 127.;
                        let targets: Vec<_> = self
                            .song
                            .midi_mappings
                            .iter()
                            .filter(|m| {
                                m.cc == controller && m.midi_channel.is_none_or(|c| c == channel)
                            })
                            .map(|m| m.target)
                            .collect();
                        for t in targets {
                            self.song.apply_normalized_target(t, norm);
                        }
                    }
                    if self.midi_config.midi_thru {
                        self.midi.send_output(msg);
                    }
                }
                MidiMessage::Start | MidiMessage::Continue => {
                    let (playing, _) = self.audio.status();
                    if !playing {
                        self.toggle_transport_play();
                    }
                }
                MidiMessage::Stop => {
                    self.stop_transport();
                }
                MidiMessage::PitchBend { .. } | MidiMessage::Clock => {}
            }
        }
    }

    pub(super) fn interface(&mut self, ctx: &Context) -> Option<bool> {
        self.clamp_selection();
        let (playing, phase) = self.audio.status();
        let mut history = None;
        let meters_decaying =
            self.view == View::Mixer && self.meter.iter().flatten().any(|&v| v > 0.001);
        let midi_lit = self
            .midi_activity
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        if playing
            || !self.held_keys.is_empty()
            || meters_decaying
            || self.audio.is_recording_audio()
            || midi_lit
        {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        if self.job.is_none()
            && !self.close_prompt
            && let Some(path) =
                ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()))
        {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if path.is_dir() {
                if !self.browser_open {
                    self.view = View::Library;
                }
                self.library.browse(path);
            } else if matches!(ext.as_str(), "json" | "zip") {
                self.load(path);
            } else if matches!(ext.as_str(), "mid" | "midi") {
                self.import_midi(path);
            } else if ext == "wav" && crate::wav_duration_exceeds_10s(&path) {
                self.import_audio_asset(path);
            } else {
                self.import_wav(path)
            }
        }
        if !ctx.wants_keyboard_input()
            && !self.close_prompt
            && !self.audio_modal
            && self.recovery_prompt.is_none()
            && self.job.is_none()
        {
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::Space) {
                    self.toggle_transport_play()
                }
                if i.consume_key(Modifiers::NONE, Key::F8) {
                    if self.view == View::Library {
                        self.view = View::Arrange;
                        self.browser_open = true;
                    } else {
                        self.browser_open = !self.browser_open;
                    }
                }
                if self.view == View::Arrange && self.editor_mode == EditorMode::PianoRoll {
                    let pat_idx = self.pattern;
                    let ch_id = self.song.channels[self.channel].id;
                    if i.consume_key(Modifiers::COMMAND, Key::A) {
                        self.selected_notes = self.song.patterns[pat_idx]
                            .notes(ch_id)
                            .iter()
                            .map(|n| n.key())
                            .collect();
                    }
                    if i.consume_key(Modifiers::NONE, Key::Escape) {
                        self.selected_notes.clear();
                    }
                    if !self.selected_notes.is_empty() {
                        let keys: Vec<oxyloops_song::NoteKey> =
                            self.selected_notes.iter().copied().collect();
                        let base = self.song.patterns[pat_idx].notes(ch_id).to_vec();
                        if i.consume_key(Modifiers::SHIFT, Key::ArrowUp) {
                            self.selected_notes = self
                                .song
                                .move_notes_from(pat_idx, ch_id, &base, &keys, 0, 12, false)
                                .into_iter()
                                .collect();
                        } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                            self.selected_notes = self
                                .song
                                .move_notes_from(pat_idx, ch_id, &base, &keys, 0, 1, false)
                                .into_iter()
                                .collect();
                        } else if i.consume_key(Modifiers::SHIFT, Key::ArrowDown) {
                            self.selected_notes = self
                                .song
                                .move_notes_from(pat_idx, ch_id, &base, &keys, 0, -12, false)
                                .into_iter()
                                .collect();
                        } else if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                            self.selected_notes = self
                                .song
                                .move_notes_from(pat_idx, ch_id, &base, &keys, 0, -1, false)
                                .into_iter()
                                .collect();
                        } else if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                            self.selected_notes = self
                                .song
                                .move_notes_from(
                                    pat_idx,
                                    ch_id,
                                    &base,
                                    &keys,
                                    -i64::from(self.pr_snap.max(1)),
                                    0,
                                    false,
                                )
                                .into_iter()
                                .collect();
                        } else if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                            self.selected_notes = self
                                .song
                                .move_notes_from(
                                    pat_idx,
                                    ch_id,
                                    &base,
                                    &keys,
                                    i64::from(self.pr_snap.max(1)),
                                    0,
                                    false,
                                )
                                .into_iter()
                                .collect();
                        }
                    }
                }
                if self.view == View::Arrange
                    && (i.consume_key(Modifiers::NONE, Key::Delete)
                        || i.consume_key(Modifiers::NONE, Key::Backspace))
                {
                    if self.editor_mode == EditorMode::PianoRoll && !self.selected_notes.is_empty()
                    {
                        let pat_idx = self.pattern;
                        let ch_id = self.song.channels[self.channel].id;
                        let keys: Vec<oxyloops_song::NoteKey> =
                            self.selected_notes.iter().copied().collect();
                        self.song.delete_notes(pat_idx, ch_id, &keys);
                        self.selected_notes.clear();
                    } else if let Some(auto_id) = self.selected_auto_clip {
                        self.song.remove_auto_clip(auto_id);
                        self.selected_auto_clip = None;
                    } else if let Some(ac_id) = self.selected_audio_clip {
                        self.song.remove_audio_clip(ac_id);
                        self.selected_audio_clip = None;
                    } else if let Some(clip_id) = self.selected_clip {
                        self.song.clips.retain(|c| c.id != clip_id);
                        self.selected_clip = None;
                    }
                }
                if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) {
                    history = Some(true)
                } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
                    history = Some(false)
                }
            });
        }
        self.handle_typing_keys(ctx, phase);
        self.handle_midi_input(phase);
        TopBottomPanel::top("title")
            .exact_height(61.)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add_space(9.);
                    let (r, _) = ui.allocate_exact_size(vec2(34., 30.), Sense::hover());
                    for (i, h) in [4., 9., 14., 6., 11., 4.].into_iter().enumerate() {
                        let x = r.left() + 3. + i as f32 * 5.5;
                        ui.painter().rect_filled(
                            Rect::from_center_size(pos2(x, r.center().y), vec2(3.5, h * 2.)),
                            2.,
                            LIME,
                        );
                    }
                    ui.label(RichText::new("OxyLoops").strong().size(23.));
                    ui.add_space(12.);
                    if ui.button("Open…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("OxyLoops", &["json", "zip"])
                            .pick_file()
                    {
                        self.load(path)
                    }
                    ui.menu_button("Save", |ui| {
                        if ui.button("Project JSON (.json)…").clicked() {
                            ui.close_menu();
                            self.save(false);
                        }
                        if ui.button("Project Bundle (.oxyloops.zip)…").clicked() {
                            ui.close_menu();
                            self.save_bundle();
                        }
                    });
                    ui.separator();
                    let browser_active = self.browser_open && self.view != View::Library;
                    let browser_btn = if browser_active {
                        accent("Browser", LIME)
                    } else {
                        Button::new("Browser")
                    };
                    if ui
                        .add(browser_btn)
                        .on_hover_text("Toggle docked sample browser (F8)")
                        .clicked()
                    {
                        if self.view == View::Library {
                            self.view = View::Arrange;
                            self.browser_open = true;
                        } else {
                            self.browser_open = !self.browser_open;
                        }
                    }
                    ui.separator();
                    for (view, title) in [
                        (View::Arrange, "Arrange"),
                        (View::Library, "Library"),
                        (View::Sampler, "Instrument"),
                        (View::Mixer, "Mixer"),
                    ] {
                        let button = if self.view == view {
                            accent(title, LIME)
                        } else {
                            Button::new(title)
                        };
                        if ui.add(button).clicked() {
                            if self.view == View::Library && !playing {
                                self.audio.stop();
                            }
                            if view == View::Mixer {
                                let trk_id = self.song.channels[self.channel].mixer_track;
                                self.bus = self.song.mixer_track_index(trk_id).or(Some(0));
                                self.slot = 0;
                            }
                            self.view = view;
                            self.status.clear();
                        }
                    }
                    let audio_btn = if self.audio_modal {
                        accent("Audio", LIME)
                    } else {
                        Button::new("Audio")
                    };
                    if ui.add(audio_btn).clicked() {
                        self.audio_modal = !self.audio_modal;
                        if self.audio_modal {
                            self.audio_devices = Audio::list_devices();
                            self.input_devices = Audio::list_input_devices();
                            self.midi_inputs = self.midi.list_inputs();
                            self.midi_outputs = self.midi.list_outputs();
                            self.audio_notice.clear();
                            self.midi_notice.clear();
                        }
                    }
                    if self.saved != self.song && ui.available_width() > 430. {
                        ui.colored_label(LIME, "Edited");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(9.);
                        ui.add_enabled_ui(self.job.is_none(), |ui| {
                            menu::menu_custom_button(ui, accent("Export", LIME), |ui| {
                                if ui.button("Master WAV (.wav)…").clicked() {
                                    ui.close_menu();
                                    self.save(true);
                                }
                                if ui.button("Mixer Stems (.zip)…").clicked() {
                                    ui.close_menu();
                                    self.export_stems_zip();
                                }
                                if ui.button("Mixer Stems (folder)…").clicked() {
                                    ui.close_menu();
                                    self.export_stems_folder();
                                }
                                if ui.button("MIDI file (.mid)…").clicked() {
                                    ui.close_menu();
                                    self.export_midi(None);
                                }
                            });
                        });
                        if ui
                            .add_enabled(!self.history.future.is_empty(), Button::new("Redo"))
                            .clicked()
                        {
                            history = Some(true)
                        }
                        if ui
                            .add_enabled(!self.history.past.is_empty(), Button::new("Undo"))
                            .clicked()
                        {
                            history = Some(false)
                        }
                    });
                });
            });
        TopBottomPanel::bottom("status").exact_height(32.).show(ctx,|ui|{
            let stats = self.audio.stats();
            ui.horizontal_centered(|ui|{
                ui.add_space(8.);
                if !self.audio.connected(){ui.colored_label(COLORS[4],"No audio device");}
                else{ui.colored_label(LIME,"Stereo");}
                ui.separator();
                let hint=match self.view{
                    View::Arrange if self.editor_mode == EditorMode::PianoRoll => "Click to add   •   Right-click del   •   Double-click slide   •   Drag edges resize   •   Drag empty box-select   •   Arrows move   •   Ctrl/Cmd+A",
                    View::Arrange=>"Click lane to add   •   Drag to move (Shift-drag copies)   •   Drag edges to trim/tile   •   Right-click clip   •   Drag ruler for loop   •   F8 Browser",
                    View::Sampler=>"Choke groups, DAHDSR envelopes, 3-Osc Synth, or drop a WAV onto the selected channel.",
                    View::Mixer=>"Select a mixer track header for inserts and sends. Double-click a fader to reset it.",
                    View::Library=>"Preview plays the dry sample. Load replaces a channel or New channel appends one."
                };
                ui.colored_label(DIM,if self.status.is_empty(){hint}else{&self.status});
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(8.);
                    let text = if stats.connected {
                        format!(
                            "CPU {:.1}%  •  {}  •  {:.1} kHz",
                            stats.cpu_percent,
                            stats.buffer_label,
                            stats.sample_rate as f32 / 1000.
                        )
                    } else {
                        "Audio settings".to_string()
                    };
                    if ui
                        .add(Button::new(RichText::new(text).monospace().size(12.).color(DIM)).frame(false))
                        .on_hover_text("Open Audio & MIDI settings")
                        .clicked()
                    {
                        self.audio_modal = true;
                        self.audio_devices = Audio::list_devices();
                        self.input_devices = Audio::list_input_devices();
                        self.midi_inputs = self.midi.list_inputs();
                        self.midi_outputs = self.midi.list_outputs();
                        self.audio_notice.clear();
                        self.midi_notice.clear();
                    }
                    if stats.connected && stats.xruns > 0 {
                        ui.colored_label(COLORS[1], format!("Xruns: {}", stats.xruns));
                    }
                });
            });
        });
        if self.browser_open && self.view != View::Library {
            SidePanel::left("sample_browser")
                .resizable(true)
                .default_width(288.)
                .width_range(256. ..=400.)
                .frame(Frame::new().fill(PANEL).inner_margin(10))
                .show(ctx, |ui| self.browser_sidebar(ui));
        }
        CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(14))
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        panel(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        self.audio.connected(),
                                        accent(if playing { "Pause" } else { "Play" }, LIME),
                                    )
                                    .clicked()
                                {
                                    self.toggle_transport_play()
                                }
                                if ui.button("Stop").clicked() {
                                    self.stop_transport()
                                }
                                let rec_active = self.rec_armed || self.audio.is_recording_audio();
                                let rec_btn = if rec_active {
                                    accent("Rec", C::from_rgb(240, 88, 88))
                                } else {
                                    Button::new("Rec")
                                };
                                if ui
                                    .add(rec_btn)
                                    .on_hover_text("Arm recording (notes or audio input)")
                                    .clicked()
                                {
                                    if self.audio.is_recording_audio() {
                                        self.finish_audio_recording();
                                    }
                                    self.rec_armed = !self.rec_armed;
                                }
                                ComboBox::from_id_salt("rec_mode")
                                    .width(62.)
                                    .selected_text(match self.rec_mode {
                                        crate::RecordMode::Notes => "Notes",
                                        crate::RecordMode::Audio => "Audio",
                                    })
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut self.rec_mode,
                                            crate::RecordMode::Notes,
                                            "Notes",
                                        );
                                        ui.selectable_value(
                                            &mut self.rec_mode,
                                            crate::RecordMode::Audio,
                                            "Audio",
                                        );
                                    });
                                let p = if self.pattern_mode {
                                    phase * self.song.patterns[self.pattern].bars as f32
                                } else {
                                    let (loop_start, loop_bars) = self.song.song_loop_bars();
                                    loop_start as f32 + phase * loop_bars as f32
                                };
                                ui.label(
                                    RichText::new(format!(
                                        " {:02} . {:02} ",
                                        1 + p as usize,
                                        1 + (p.fract() * 16.) as usize
                                    ))
                                    .monospace()
                                    .size(19.)
                                    .color(LIME),
                                );
                                ui.separator();
                                ui.selectable_value(&mut self.pattern_mode, false, "Song");
                                ui.selectable_value(&mut self.pattern_mode, true, "Pattern");
                                ui.separator();
                                ui.label("BPM");
                                number(ui, &mut self.song.bpm, 40..=240);
                                ui.label("Swing");
                                number(ui, &mut self.song.swing, 0..=75);
                                ui.label("Bars");
                                number(ui, &mut self.song.bars, 1..=MAX_SONG_BARS);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if self.view == View::Arrange {
                                        ui.toggle_value(&mut self.focus, "Focus editor");
                                    } else {
                                        ui.colored_label(DIM, "48 kHz");
                                    }
                                    if ui
                                        .toggle_value(&mut self.metronome, "Click")
                                        .on_hover_text(
                                            "Live-only metronome click (excluded from exports)",
                                        )
                                        .changed()
                                    {
                                        self.audio.set_metronome(self.metronome);
                                    }
                                    ui.toggle_value(&mut self.typing_keys, "Keys")
                                        .on_hover_text(
                                            "Play selected channel with typing keyboard",
                                        );
                                    let (led_r, _) =
                                        ui.allocate_exact_size(vec2(10., 10.), Sense::hover());
                                    let led_color = if midi_lit {
                                        LIME
                                    } else if self.midi.input_connected() {
                                        COLORS[6].gamma_multiply(0.55)
                                    } else {
                                        GRID
                                    };
                                    ui.painter().circle_filled(led_r.center(), 4., led_color);
                                });
                            });
                        });
                        ui.add_space(6.);
                        if self.view == View::Library {
                            panel(ui, |ui| self.browser(ui));
                            return;
                        }
                        if self.view == View::Mixer {
                            panel(ui, |ui| self.mixer(ui));
                            return;
                        }
                        if self.view == View::Sampler {
                            panel(ui, |ui| self.sampler(ui));
                            return;
                        }
                        if !self.focus {
                            panel(ui, |ui| self.timeline(ui, phase));
                        }
                        ui.add_space(6.);
                        panel(ui, |ui| self.editor(ui, phase));
                    });
            });
        self.audio_settings_modal(ctx);
        history
    }

    fn editor(&mut self, ui: &mut Ui, phase: f32) {
        self.clamp_selection();
        let ch_idx = self.channel;
        let pat_idx = self.pattern;
        let ch_id = self.song.channels[ch_idx].id;
        let ch_color = COLORS[self.song.channels[ch_idx].color % 8];

        // Row 1: Editor mode + Pattern selector & multi-bar controls.
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.editor_mode, EditorMode::Step, "Step sequencer");
            ui.selectable_value(&mut self.editor_mode, EditorMode::PianoRoll, "Piano roll");
            ui.separator();

            let pat_label = format!(
                "{} ({}b)",
                self.song.patterns[pat_idx].name, self.song.patterns[pat_idx].bars
            );
            ComboBox::from_id_salt("pattern_select")
                .selected_text(pat_label)
                .width(138.)
                .show_ui(ui, |ui| {
                    for (i, pat) in self.song.patterns.iter().enumerate() {
                        let text = format!("{} ({}b)", pat.name, pat.bars);
                        ui.selectable_value(&mut self.pattern, i, text);
                    }
                });
            if ui
                .add_enabled(
                    self.song.patterns.len() < MAX_PATTERNS,
                    Button::new("+ Pat"),
                )
                .clicked()
                && let Some(idx) = self.song.add_pattern(1)
            {
                self.pattern = idx;
            }
            if ui
                .add_enabled(
                    self.song.patterns.len() < MAX_PATTERNS,
                    Button::new("Clone"),
                )
                .on_hover_text("Duplicate this pattern")
                .clicked()
                && let Some(idx) = self.song.clone_pattern(pat_idx)
            {
                self.pattern = idx;
            }
            let active_ch = self
                .song
                .channels
                .iter()
                .filter(|ch| {
                    self.song.patterns[pat_idx]
                        .tracks
                        .get(&ch.id)
                        .is_some_and(|n| !n.is_empty())
                })
                .count();
            if ui
                .add_enabled(
                    self.song.patterns.len() < MAX_PATTERNS && active_ch >= 2,
                    Button::new("Split"),
                )
                .on_hover_text("Split this pattern into one pattern per active channel")
                .clicked()
            {
                let created = self.song.split_pattern_by_channel(pat_idx);
                if let Some(&first) = created.first() {
                    self.pattern = first;
                    self.status = format!("Split into {} channel patterns", created.len());
                }
            }
            if ui
                .add_enabled(self.song.patterns.len() > 1, Button::new("×"))
                .on_hover_text("Delete this pattern")
                .clicked()
            {
                self.song.remove_pattern(pat_idx);
                self.clamp_selection();
            }

            let pat_idx = self.pattern;
            ui.add(
                TextEdit::singleline(&mut self.song.patterns[pat_idx].name)
                    .desired_width(110.)
                    .char_limit(128),
            );
            let mut pat_bars = self.song.patterns[pat_idx].bars;
            ui.label("Bars");
            if ui
                .add(DragValue::new(&mut pat_bars).range(1..=MAX_PATTERN_BARS))
                .changed()
            {
                self.song.resize_pattern_bars(pat_idx, pat_bars);
                self.clamp_selection();
            }
            if ui.button("Clear").clicked() {
                self.song.patterns[pat_idx].tracks.remove(&ch_id);
            }
        });

        // Row 2: Selected channel controls + Add / Clone / Move / Delete channel.
        let mut add_gen = None;
        let mut clone_ch = false;
        let mut move_ch = None;
        let mut remove_ch = false;
        ui.horizontal_wrapped(|ui| {
            let (dot_rect, _) = ui.allocate_exact_size(vec2(10., 16.), Sense::hover());
            ui.painter().circle_filled(dot_rect.center(), 4.5, ch_color);
            ui.add(
                TextEdit::singleline(&mut self.song.channels[ch_idx].name)
                    .desired_width(105.)
                    .char_limit(128),
            );
            let ch = &mut self.song.channels[ch_idx];
            ui.label("Tune");
            number(ui, &mut ch.tune, -12..=12);
            if ch.sample.is_some() {
                let open_slicer = ch.slicer.enabled;
                if ui
                    .button(if open_slicer { "Slicer" } else { "Edit WAV" })
                    .clicked()
                {
                    self.view = View::Sampler;
                    self.slicer_mode = open_slicer;
                }
            } else if ch.generator == Generator::Synth {
                if ui.button("Edit synth").clicked() {
                    self.view = View::Sampler;
                }
            } else if ch.generator == Generator::Plugin {
                if ui.button("Edit plugin").clicked() {
                    self.view = View::Sampler;
                }
            } else {
                ui.label("Decay");
                number(ui, &mut ch.decay, 1..=100);
            }
            ui.label("Vel");
            number(ui, &mut self.velocity, 1..=100);
            let cur_trk_id = self.song.channels[ch_idx].mixer_track;
            let cur_trk_label = self
                .song
                .mixer_track_index(cur_trk_id)
                .map_or_else(|| "Trk ?".into(), |i| format!("T{}", i + 1));
            ComboBox::from_id_salt("ch_mixer_track")
                .selected_text(cur_trk_label)
                .width(54.)
                .show_ui(ui, |ui| {
                    for (ti, trk) in self.song.mixer_tracks.iter().enumerate() {
                        ui.selectable_value(
                            &mut self.song.channels[ch_idx].mixer_track,
                            trk.id,
                            format!("{}: {}", ti + 1, trk.name),
                        );
                    }
                })
                .response
                .on_hover_text("Route channel output to mixer track");
            ui.separator();
            ui.menu_button("+ Channel", |ui| {
                for generator in Generator::ALL {
                    if ui
                        .add_enabled(
                            self.song.channels.len() < MAX_CHANNELS,
                            Button::new(generator.default_name()),
                        )
                        .clicked()
                    {
                        add_gen = Some(generator);
                        ui.close_menu();
                    }
                }
            });
            if ui
                .add_enabled(self.song.channels.len() < MAX_CHANNELS, Button::new("Dup"))
                .on_hover_text("Clone selected channel")
                .clicked()
            {
                clone_ch = true;
            }
            if ui
                .add_enabled(ch_idx > 0, Button::new("Up"))
                .on_hover_text("Move channel up")
                .clicked()
            {
                move_ch = Some((ch_idx, ch_idx - 1));
            }
            if ui
                .add_enabled(ch_idx + 1 < self.song.channels.len(), Button::new("Down"))
                .on_hover_text("Move channel down")
                .clicked()
            {
                move_ch = Some((ch_idx, ch_idx + 1));
            }
            if ui
                .add_enabled(self.song.channels.len() > 1, Button::new("Del"))
                .on_hover_text("Delete selected channel")
                .clicked()
            {
                remove_ch = true;
            }
        });

        if let Some(generator) = add_gen
            && let Some(idx) = self.song.add_channel(generator)
        {
            self.channel = idx;
            let trk_id = self.song.channels[idx].mixer_track;
            self.bus = self.song.mixer_track_index(trk_id);
        } else if clone_ch && let Some(idx) = self.song.clone_channel(ch_idx) {
            self.channel = idx;
            let trk_id = self.song.channels[idx].mixer_track;
            self.bus = self.song.mixer_track_index(trk_id);
        } else if let Some((from, to)) = move_ch {
            self.song.move_channel(from, to);
            self.channel = to;
            let trk_id = self.song.channels[to].mixer_track;
            self.bus = self.song.mixer_track_index(trk_id);
        } else if remove_ch {
            self.song.remove_channel(ch_idx);
            self.clamp_selection();
        }

        let pat_idx = self.pattern;
        let pat_id = self.song.patterns[pat_idx].id;
        let placed = self
            .song
            .clips
            .iter()
            .any(|c| c.pattern_id == pat_id && c.start_step < self.song.bars * STEPS);
        if !placed {
            ui.colored_label(
                COLORS[4],
                "Unplaced pattern    •    Click a bar in Arrangement to include it in the song.",
            );
        }

        let play_step: Option<f32> = if self.pattern_mode {
            Some(phase * self.song.patterns[pat_idx].steps() as f32)
        } else {
            let (loop_start, loop_bars) = self.song.song_loop_bars();
            let song_step = (loop_start as f32 + phase * loop_bars as f32) * STEPS as f32;
            self.song.clips.iter().find_map(|c| {
                if c.muted || c.pattern_id != pat_id {
                    return None;
                }
                let end = (c.start_step + c.length_steps).min(self.song.bars * STEPS);
                if song_step >= c.start_step as f32 && song_step < end as f32 {
                    let pat_steps = self.song.patterns[pat_idx].steps() as f32;
                    Some(
                        ((c.offset_steps as f32 + (song_step - c.start_step as f32)) % pat_steps)
                            .clamp(0., pat_steps),
                    )
                } else {
                    None
                }
            })
        };

        if self.editor_mode == EditorMode::Step {
            self.step_grid(ui, pat_idx, play_step);
        } else {
            self.piano_roll(ui, pat_idx, play_step);
        }
    }

    fn step_grid(&mut self, ui: &mut Ui, pat_idx: usize, play_step: Option<f32>) {
        let total_steps = self.song.patterns[pat_idx].steps();
        let ch_count = self.song.channels.len();
        let row_h = 27.;
        let vel_h = 56.;
        let head_w = 278.;
        let step_w = ((ui.available_width() - head_w - 14.) / 16.).max(32.);
        let grid_w = step_w * total_steps as f32;
        let selected_ch_id = self.song.channels[self.channel].id;
        let selected_color = COLORS[self.song.channels[self.channel].color % 8];

        ui.horizontal_top(|ui| {
            // Fixed channel rack headers.
            let (hr, _) = ui.allocate_exact_size(
                vec2(head_w, 22. + row_h * ch_count as f32 + vel_h + 6.),
                Sense::hover(),
            );
            let harea = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(hr.min + vec2(x, y), vec2(width, height))
            };
            label(ui, harea(0., 0., 112., 20.), "CHANNEL", DIM, 11.);
            label(ui, harea(112., 0., 56., 20.), "MIX", DIM, 11.);
            label(ui, harea(168., 0., 56., 20.), "LVL", DIM, 11.);
            label(ui, harea(224., 0., 52., 20.), "PAN", DIM, 11.);

            for i in 0..ch_count {
                let y = 22. + row_h * i as f32;
                let ch = &self.song.channels[i];
                let ch_id = ch.id;
                let default_pitch = ch.default_pitch();
                let step_ticks = TICKS_PER_STEP as u32;
                let color = COLORS[ch.color % 8];
                let name = ch.name.clone();
                let has_pr = self.song.patterns[pat_idx].notes(ch_id).iter().any(|n| {
                    n.pitch != default_pitch
                        || n.length != step_ticks
                        || n.tick % step_ticks != 0
                        || n.slide
                        || n.pan != 0
                });
                let held = self.held_keys.values().any(|&(l, _)| l == i);
                let head = harea(0., y, 110., row_h - 3.);
                let bg = if held {
                    color.gamma_multiply(0.28)
                } else if self.channel == i {
                    color.gamma_multiply(0.16)
                } else {
                    PANEL
                };
                if tile(ui, head, ("rhead", i), bg).clicked() {
                    self.channel = i;
                    self.audio.audition_live(i, default_pitch, self.velocity);
                }
                ui.painter()
                    .rect_filled(harea(0., y + 3., 4., row_h - 9.), 2., color);
                let badge =
                    if ch.sample.is_some() && ch.slicer.enabled && !ch.slicer.slices.is_empty() {
                        Some(("SL", COLORS[4]))
                    } else if ch.generator == Generator::Plugin && ch.sample.is_none() {
                        Some(("PLG", COLORS[2]))
                    } else {
                        None
                    };
                let short: String = name
                    .chars()
                    .take(if badge.is_some() { 9 } else { 12 })
                    .collect();
                let display = if has_pr { format!("{short}*") } else { short };
                let text_rect = if badge.is_some() {
                    Rect::from_min_max(head.min + vec2(5., 0.), head.max - vec2(28., 0.))
                } else {
                    head.shrink2(vec2(5., 0.))
                };
                label(
                    ui,
                    text_rect,
                    display,
                    if self.channel == i || held {
                        color
                    } else {
                        TEXT
                    },
                    12.,
                );
                if let Some((tag, bcol)) = badge {
                    let br = Rect::from_min_max(
                        pos2(head.right() - 27., head.top() + 5.),
                        pos2(head.right() - 3., head.bottom() - 5.),
                    );
                    ui.painter().rect_filled(br, 2., bcol.gamma_multiply(0.22));
                    ui.painter().text(
                        br.center(),
                        Align2::CENTER_CENTER,
                        tag,
                        FontId::monospace(8.5),
                        bcol,
                    );
                }
                let ch = &mut self.song.channels[i];
                for (j, (text, flag)) in [("M", &mut ch.mute), ("S", &mut ch.solo)]
                    .into_iter()
                    .enumerate()
                {
                    let btn = harea(114. + j as f32 * 26., y + 2., 22., row_h - 7.);
                    if tile(ui, btn, ("rmix", i, j), if *flag { color } else { GRID }).clicked() {
                        *flag = !*flag;
                    }
                    label(ui, btn, text, if *flag { BG } else { DIM }, 11.);
                }
                ui.put(
                    harea(168., y + 1., 52., row_h - 5.),
                    DragValue::new(&mut ch.level)
                        .range(0..=oxyloops_song::MAX_FADER)
                        .suffix("%"),
                );
                ui.put(
                    harea(224., y + 1., 48., row_h - 5.),
                    DragValue::new(&mut ch.pan).range(-100..=100),
                );
            }
            label(
                ui,
                harea(0., 22. + row_h * ch_count as f32 + 6., head_w - 8., vel_h),
                "Velocity",
                DIM,
                13.,
            );

            // Horizontally scrollable step grid + aligned velocity lane.
            ScrollArea::horizontal()
                .id_salt("step_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let (gr, _) = ui.allocate_exact_size(
                        vec2(grid_w, 22. + row_h * ch_count as f32 + vel_h + 6.),
                        Sense::hover(),
                    );
                    let garea = |x: f32, y: f32, width: f32, height: f32| {
                        Rect::from_min_size(gr.min + vec2(x, y), vec2(width, height))
                    };
                    for step in 0..total_steps {
                        let x = step as f32 * step_w;
                        let text = if step % STEPS == 0 {
                            format!("{}.1", step / STEPS + 1)
                        } else {
                            format!("{}", step % STEPS + 1)
                        };
                        label(
                            ui,
                            garea(x, 0., step_w - 2., 20.),
                            text,
                            if step % 4 == 0 { TEXT } else { DIM },
                            11.,
                        );
                    }
                    let step_ticks = TICKS_PER_STEP as u32;
                    for i in 0..ch_count {
                        let y = 22. + row_h * i as f32;
                        let ch_id = self.song.channels[i].id;
                        let ch_default_pitch = self.song.channels[i].default_pitch();
                        let color = COLORS[self.song.channels[i].color % 8];
                        for step in 0..total_steps {
                            let cell = garea(step as f32 * step_w, y, step_w - 4., row_h - 3.);
                            let step_tick = (step * TICKS_PER_STEP) as u32;
                            let active = self.song.patterns[pat_idx]
                                .notes(ch_id)
                                .iter()
                                .any(|n| n.tick == step_tick);
                            let bg = if active {
                                color
                            } else if (step / 4) % 2 == 0 {
                                GRID
                            } else {
                                C::from_rgb(57, 60, 74)
                            };
                            if tile(ui, cell, ("s", i, step), bg).clicked() {
                                self.channel = i;
                                self.toggle_note(step as u16, ch_default_pitch, 1);
                                if !active {
                                    self.audio.audition_live(i, ch_default_pitch, self.velocity);
                                }
                            }
                        }
                    }
                    let vel_y = 22. + row_h * ch_count as f32 + 6.;
                    for step in 0..total_steps {
                        let step_tick = (step * TICKS_PER_STEP) as u32;
                        let rect = garea(step as f32 * step_w, vel_y, step_w - 4., vel_h);
                        let resp = ui.interact(
                            rect,
                            ui.id().with(("svel", step)),
                            Sense::click_and_drag(),
                        );
                        if (resp.clicked() || resp.dragged())
                            && let Some(pos) = resp.interact_pointer_pos()
                        {
                            let value = ((rect.bottom() - pos.y) / rect.height() * 100.)
                                .round()
                                .clamp(1., 100.) as u8;
                            for n in self.song.patterns[pat_idx]
                                .notes_mut(selected_ch_id)
                                .iter_mut()
                                .filter(|n| (step_tick..step_tick + step_ticks).contains(&n.tick))
                            {
                                n.velocity = value;
                            }
                        }
                        ui.painter().rect_filled(rect, 3., BG);
                        if let Some(v) = self.song.patterns[pat_idx]
                            .notes(selected_ch_id)
                            .iter()
                            .filter(|n| (step_tick..step_tick + step_ticks).contains(&n.tick))
                            .map(|n| n.velocity)
                            .max()
                        {
                            ui.painter().rect_filled(
                                rect.with_min_y(rect.bottom() - rect.height() * v as f32 / 100.),
                                3.,
                                selected_color.gamma_multiply(0.8),
                            );
                        }
                    }
                    for bar in 1..self.song.patterns[pat_idx].bars {
                        ui.painter().vline(
                            gr.left() + (bar * STEPS) as f32 * step_w - 2.,
                            gr.y_range(),
                            Stroke::new(1.5, C::from_gray(90)),
                        );
                    }
                    if let Some(s) = play_step {
                        ui.painter().vline(
                            gr.left() + s * step_w,
                            gr.y_range(),
                            Stroke::new(1.5, LIME),
                        );
                    }
                });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_ui(ctx: &Context, studio: &mut Studio, events: Vec<Event>) -> Option<bool> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 860.))),
            events,
            ..Default::default()
        };
        let mut res = None;
        let _ = ctx.run(input, |ctx| {
            res = studio.interface(ctx);
        });
        res
    }

    #[test]
    fn dynamic_channel_and_multibar_pattern_workflow() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        assert_eq!(app.song.channels.len(), 8);

        let before = app.song.clone();
        let added = app.song.add_channel(Generator::Bass).unwrap();
        assert_eq!(app.song.channels.len(), 9);
        app.channel = added;
        app.editor_mode = EditorMode::PianoRoll;
        let pat2 = app.song.add_pattern(2).unwrap();
        app.pattern = pat2;
        app.toggle_note(20, 43, 4);
        app.song.validate().unwrap();
        assert_eq!(app.song.patterns[pat2].steps(), 32);
        app.song.resize_pattern_bars(pat2, 1);
        app.clamp_selection();
        app.song.validate().unwrap();
        run_ui(&ctx, &mut app, vec![]);

        // Switch drum channel into Piano roll and add a pitched hit.
        app.channel = 0;
        app.pattern = 0;
        app.toggle_note(0, ROOT_PITCH + 5, 1);
        assert_eq!(
            app.song.patterns[0].notes(app.song.channels[0].id)[0].pitch,
            ROOT_PITCH + 5
        );
        app.song.validate().unwrap();

        // Deleting a channel clamps selection cleanly and undo restores.
        app.history.record(before.clone(), false);
        app.song.remove_channel(8);
        app.clamp_selection();
        assert_eq!(app.song.channels.len(), 8);
        app.history.move_edit(&mut app.song, false);
        assert_eq!(app.song, before);
    }

    #[test]
    fn mixer_rack_sampler_and_library_render_dynamically() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        app.song.add_channel(Generator::Keys).unwrap();
        let wav = oxyloops_engine::wav(&[0.25; 1000]);
        let sample = oxyloops_song::Sample::from_wav("sample.wav".into(), &wav).unwrap();
        app.song.channels[0].sample = Some(sample.clone());

        app.view = View::Sampler;
        run_ui(&ctx, &mut app, vec![]);

        app.view = View::Mixer;
        app.bus = Some(8);
        app.song.mixer_tracks[8]
            .inserts
            .slots
            .push(oxyloops_song::effects::Insert {
                bypass: false,
                effect: oxyloops_song::effects::Effect::defaults()[0].clone(),
            });
        run_ui(&ctx, &mut app, vec![]);
        app.bus = None;
        run_ui(&ctx, &mut app, vec![]);

        // Library renders with a dynamic destination and new-channel action.
        app.view = View::Library;
        app.library.sample = Some(sample);
        run_ui(&ctx, &mut app, vec![]);
        assert!(app.song.validate().is_ok());
    }

    #[test]
    fn typing_keyboard_triggers_chromatic_on_piano_roll_and_ignores_shortcuts() {
        let ctx = Context::default();
        theme(&ctx);
        let key_event = |key, pressed, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };

        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        let original = app.song.clone();
        // Drum channel in Piano Roll mode uses chromatic mapping onto that channel.
        app.channel = 0;
        app.editor_mode = EditorMode::PianoRoll;
        let undo = run_ui(
            &ctx,
            &mut app,
            vec![key_event(Key::Z, true, Modifiers::NONE)],
        );
        assert_eq!(undo, None);
        assert_eq!(app.held_keys.get(&Key::Z), Some(&(0, ROOT_PITCH)));
        assert_eq!(app.song, original);

        run_ui(
            &ctx,
            &mut app,
            vec![key_event(Key::Z, false, Modifiers::NONE)],
        );
        assert!(app.held_keys.is_empty());

        let undo = run_ui(
            &ctx,
            &mut app,
            vec![key_event(Key::Z, true, Modifiers::COMMAND)],
        );
        assert_eq!(undo, Some(false));
        assert!(app.held_keys.is_empty());

        // Drum channel in Step mode uses drum pad map (X -> Snare).
        app.editor_mode = EditorMode::Step;
        run_ui(
            &ctx,
            &mut app,
            vec![key_event(Key::X, true, Modifiers::NONE)],
        );
        assert_eq!(app.held_keys.get(&Key::X), Some(&(1, ROOT_PITCH)));
        assert_eq!(app.song, original);
    }

    #[test]
    fn audio_modal_opens_and_closes() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        app.audio_modal = true;
        run_ui(&ctx, &mut app, vec![]);
        assert!(app.audio_modal);
        run_ui(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!app.audio_modal);
    }

    #[test]
    fn freeform_playlist_clip_ops_zoom_snap_and_loop_range() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        app.song.bars = 8;
        let kick = app.song.channels[0].id;
        let snare = app.song.channels[1].id;
        app.song.patterns[0].tracks.insert(
            kick,
            vec![oxyloops_song::Note {
                tick: 0,
                pitch: ROOT_PITCH,
                length: TICKS_PER_STEP as u32,
                velocity: 90,
                pan: 0,
                slide: false,
            }],
        );
        app.song.patterns[0].tracks.insert(
            snare,
            vec![oxyloops_song::Note {
                tick: 4 * TICKS_PER_STEP as u32,
                pitch: ROOT_PITCH,
                length: TICKS_PER_STEP as u32,
                velocity: 85,
                pan: 0,
                slide: false,
            }],
        );

        let clip_id = app.song.clips[0].id;
        app.selected_clip = Some(clip_id);
        app.playlist_snap = 4;
        app.playlist_zoom = 200.;
        app.automate = true;
        app.song.set_loop_range(Some((1, 4)));
        run_ui(&ctx, &mut app, vec![]);

        // Zoom and loop range stay intact and valid.
        assert_eq!(app.playlist_zoom, 200.);
        assert_eq!(app.song.loop_range, Some((1, 4)));

        // Shrinking bars clamps loop_range safely.
        app.song.bars = 2;
        app.clamp_selection();
        assert_eq!(app.song.loop_range, Some((1, 2)));
        app.song.bars = 8;

        // Tiling right and trimming left on the selected clip keep the song valid.
        app.song.resize_clip_right(clip_id, 40);
        app.song.trim_clip_left_from(clip_id, 0, 40, 0, 4);
        assert_eq!(app.song.clips[0].start_step, 4);
        assert_eq!(app.song.clips[0].length_steps, 36);
        assert_eq!(app.song.clips[0].offset_steps, 4);
        app.song.validate().unwrap();
        run_ui(&ctx, &mut app, vec![]);

        // Make unique and split by channel produce valid patterns/clips.
        let unique_pat = app.song.make_clip_unique(clip_id).unwrap();
        assert_eq!(app.song.patterns[unique_pat].tracks.len(), 2);
        let split = app.song.split_clip_by_channel(clip_id);
        assert_eq!(split.len(), 2);
        app.song.validate().unwrap();
        run_ui(&ctx, &mut app, vec![]);

        // Delete key removes the selected clip in Arrange mode.
        run_ui(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert_eq!(app.selected_clip, None);
        assert_eq!(app.song.clips.len(), 1);
    }

    #[test]
    fn docked_browser_sidebar_toggles_and_loads_samples() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        assert!(!app.browser_open);

        // F8 toggles the docked sample browser sidebar on and off.
        let f8 = Event::Key {
            key: Key::F8,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        run_ui(&ctx, &mut app, vec![f8.clone()]);
        assert!(app.browser_open);

        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("synth_hit.wav");
        let wav = oxyloops_engine::wav(&[0.25; 800]);
        std::fs::write(&wav_path, &wav).unwrap();
        let sample = oxyloops_song::Sample::from_wav("synth_hit.wav".into(), &wav).unwrap();
        app.library.root = Some(dir.path().to_path_buf());
        app.library.sample = Some(sample.clone());

        // Renders cleanly alongside Arrange, Sampler and Mixer, and hides in full Library view.
        for view in [View::Arrange, View::Sampler, View::Mixer, View::Library] {
            app.view = view;
            run_ui(&ctx, &mut app, vec![]);
        }

        // Browser path stays session-only and never enters project JSON.
        let saved = String::from_utf8(app.song.save()).unwrap();
        assert!(!saved.contains(&dir.path().to_string_lossy().to_string()));

        // Loading via sidebar helper path keeps song valid and supports adding a new channel.
        app.view = View::Arrange;
        let idx = app.song.add_sample_channel(sample).unwrap();
        app.channel = idx;
        assert_eq!(app.song.channels.len(), 9);
        assert_eq!(app.view, View::Arrange);
        app.song.validate().unwrap();

        run_ui(&ctx, &mut app, vec![f8]);
        assert!(!app.browser_open);
    }

    #[test]
    fn synth_channel_and_dahdsr_sampler_ui_workflow() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));

        // Add a 3-Osc Synth channel and render Instrument (Synth) + Arrange (Edit synth).
        let synth_idx = app.song.add_channel(Generator::Synth).unwrap();
        app.channel = synth_idx;
        let (patch, env) = oxyloops_song::synth::SynthPreset::PluckLead.apply();
        app.song.channels[synth_idx].synth = patch;
        app.song.channels[synth_idx].envelope = env;
        app.song.channels[synth_idx].cut = 2;
        app.song.channels[synth_idx].cut_by = 2;

        app.view = View::Sampler;
        run_ui(&ctx, &mut app, vec![]);
        app.view = View::Arrange;
        run_ui(&ctx, &mut app, vec![]);

        // Configure a sampled channel with DAHDSR envelope and choke group 1.
        let wav = oxyloops_engine::wav(&[0.25; 1200]);
        let sample = oxyloops_song::Sample::from_wav("synth_kick.wav".into(), &wav).unwrap();
        app.song.channels[0].sample = Some(sample);
        app.song.channels[0].cut = 1;
        app.song.channels[0].cut_by = 1;
        app.song.channels[0].envelope = oxyloops_song::synth::Envelope {
            enabled: true,
            delay_ms: 10,
            attack_ms: 25,
            hold_ms: 40,
            decay_ms: 180,
            sustain: 65,
            release_ms: 120,
        };
        app.channel = 0;
        app.view = View::Sampler;
        run_ui(&ctx, &mut app, vec![]);

        // Validate and round-trip through v7 JSON.
        app.song.validate().unwrap();
        let bytes = app.song.save();
        let loaded = oxyloops_song::Song::load(&bytes).unwrap();
        assert_eq!(loaded, app.song);
        assert_eq!(loaded.version(), 9);
    }

    #[test]
    fn piano_roll_128_zoom_triplets_ghosts_slides_multiselect_and_lanes() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        let synth_idx = app.song.add_channel(Generator::Synth).unwrap();
        let synth_id = app.song.channels[synth_idx].id;
        let bass_id = app.song.channels[6].id;

        // Add ghost notes on Bass and triplet + slide notes on Synth across wide MIDI range.
        app.song.place_note(
            0,
            bass_id,
            oxyloops_song::Note {
                tick: 0,
                pitch: 36,
                length: 48,
                velocity: 88,
                pan: 0,
                slide: false,
            },
        );
        app.song.place_note(
            0,
            synth_id,
            oxyloops_song::Note {
                tick: 0,
                pitch: 60,
                length: 16,
                velocity: 92,
                pan: -60,
                slide: false,
            },
        );
        app.song.place_note(
            0,
            synth_id,
            oxyloops_song::Note {
                tick: 16,
                pitch: 64,
                length: 16,
                velocity: 78,
                pan: 60,
                slide: false,
            },
        );
        app.song.place_note(
            0,
            synth_id,
            oxyloops_song::Note {
                tick: 32,
                pitch: 72,
                length: 32,
                velocity: 90,
                pan: 0,
                slide: true,
            },
        );
        let original = app.song.clone();

        app.channel = synth_idx;
        app.editor_mode = EditorMode::PianoRoll;
        app.pr_snap = 16; // 1/8T triplet snap
        app.pr_ghosts = true;
        app.pr_lane = NoteLane::Velocity;
        app.focus = false;
        run_ui(&ctx, &mut app, vec![]);

        // Render focused view on Pan lane with 1/16T snap.
        app.pr_snap = 8;
        app.pr_lane = NoteLane::Pan;
        app.focus = true;
        run_ui(&ctx, &mut app, vec![]);

        let key = |k, modifiers| Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };

        // Ctrl/Cmd+A selects all 3 Synth notes.
        run_ui(&ctx, &mut app, vec![key(Key::A, Modifiers::COMMAND)]);
        assert_eq!(app.selected_notes.len(), 3);

        // Record undo point, transpose +1 semitone, then +12 octave.
        app.history.record(original.clone(), false);
        run_ui(&ctx, &mut app, vec![key(Key::ArrowUp, Modifiers::NONE)]);
        run_ui(&ctx, &mut app, vec![key(Key::ArrowUp, Modifiers::SHIFT)]);
        assert_eq!(app.song.patterns[0].notes(synth_id)[0].pitch, 73);
        app.song.validate().unwrap();

        // Nudge right by active snap (8 ticks).
        run_ui(&ctx, &mut app, vec![key(Key::ArrowRight, Modifiers::NONE)]);
        assert_eq!(app.song.patterns[0].notes(synth_id)[0].tick, 8);
        app.song.validate().unwrap();

        // Escape clears selection; Delete afterwards does not remove notes.
        run_ui(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(app.selected_notes.is_empty());
        run_ui(&ctx, &mut app, vec![key(Key::Delete, Modifiers::NONE)]);
        assert_eq!(app.song.patterns[0].notes(synth_id).len(), 3);

        // Select all and Delete removes all Synth notes.
        run_ui(&ctx, &mut app, vec![key(Key::A, Modifiers::COMMAND)]);
        run_ui(&ctx, &mut app, vec![key(Key::Delete, Modifiers::NONE)]);
        assert!(app.song.patterns[0].notes(synth_id).is_empty());
        app.song.validate().unwrap();

        // Undo restores the original song cleanly.
        app.history.move_edit(&mut app.song, false);
        assert_eq!(app.song, original);

        // Session-only Piano Roll UI state never leaks into saved v6 JSON.
        let saved = String::from_utf8(app.song.save()).unwrap();
        assert!(!saved.contains("pr_snap"));
        assert!(!saved.contains("pr_zoom_x"));
        assert!(!saved.contains("pr_ghosts"));
        assert!(!saved.contains("pr_lane"));
        assert!(!saved.contains("selected_notes"));
    }

    #[test]
    fn routable_mixer_parametric_eq_and_automation_clip_ui_workflow() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));

        // Add Drum Bus and Reverb Send bus, route Kick to Drum Bus, sidechain Kick -> Bass.
        let drum_bus = app.song.add_mixer_track(Some("Drum Bus".into())).unwrap();
        let rev_bus = app.song.add_mixer_track(Some("Reverb".into())).unwrap();
        let drum_bus_id = app.song.mixer_tracks[drum_bus].id;
        let rev_bus_id = app.song.mixer_tracks[rev_bus].id;
        let kick_trk_id = app.song.mixer_tracks[0].id;
        let bass_trk_id = app.song.mixer_tracks[6].id;

        app.song.channels[0].mixer_track = drum_bus_id;
        app.song
            .set_send(drum_bus_id, rev_bus_id, 35, false)
            .unwrap();
        app.song
            .set_send(kick_trk_id, bass_trk_id, 100, true)
            .unwrap();

        // Populate Parametric EQ, Saturator, Filter, and Sidechain Compressor inserts.
        app.song.mixer_tracks[drum_bus].inserts.slots = vec![
            oxyloops_song::effects::Insert {
                bypass: false,
                effect: oxyloops_song::effects::Effect::ParametricEq {
                    bands: oxyloops_song::effects::EqBand::DEFAULT_SEVEN,
                },
            },
            oxyloops_song::effects::Insert {
                bypass: false,
                effect: oxyloops_song::effects::Effect::Saturator {
                    drive: 40,
                    tone: 20,
                    output: 0,
                    mix: 80,
                },
            },
        ];
        app.song.mixer_tracks[rev_bus].inserts.slots = vec![oxyloops_song::effects::Insert {
            bypass: false,
            effect: oxyloops_song::effects::Effect::Filter {
                mode: oxyloops_song::synth::FilterMode::LowPass,
                cutoff: 2200,
                resonance: 35,
                drive: 10,
                mix: 100,
            },
        }];
        app.song.mixer_tracks[6].inserts.slots = vec![oxyloops_song::effects::Insert {
            bypass: false,
            effect: oxyloops_song::effects::Effect::Compressor {
                threshold: -24,
                ratio: 6,
                attack: 5,
                release: 120,
                makeup: 2,
                sidechain: true,
            },
        }];

        // Render Mixer view on Drum Bus (Parametric EQ & Saturator), Reverb (Filter), Bass (SC Comp), and Master.
        app.view = View::Mixer;
        for (bus, slot) in [
            (Some(drum_bus), 0),
            (Some(drum_bus), 1),
            (Some(rev_bus), 0),
            (Some(6), 0),
            (None, 0),
        ] {
            app.bus = bus;
            app.slot = slot;
            run_ui(&ctx, &mut app, vec![]);
        }

        // Add automation clip in Arrange view, verify Delete removes it, and undo restores it.
        app.view = View::Arrange;
        let auto_id = app
            .song
            .add_auto_clip(
                oxyloops_song::AutomationTarget::TrackLevel {
                    track_id: drum_bus_id,
                },
                1,
                0,
                16,
                0.75,
            )
            .unwrap();
        let before = app.song.clone();
        app.selected_auto_clip = Some(auto_id);
        run_ui(&ctx, &mut app, vec![]);

        app.history.record(before.clone(), false);
        run_ui(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(app.song.auto_clips.is_empty());
        assert_eq!(app.selected_auto_clip, None);
        app.history.move_edit(&mut app.song, false);
        assert_eq!(app.song, before);

        // v7 round-trip persists routing/inserts/automation without leaking session-only UI state.
        let bytes = app.song.save();
        let loaded = oxyloops_song::Song::load(&bytes).unwrap();
        assert_eq!(loaded, app.song);
        assert_eq!(loaded.version(), 9);
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("selected_auto_clip"));
        assert!(!text.contains("auto_drag"));
        assert!(!text.contains("eq_band"));
    }

    #[test]
    fn rfc0009_audio_clip_midi_settings_and_recovery_ui_workflow() {
        let mut app = Studio::new(oxyloops_song::Song::default(), None);
        app.browser_open = false;
        let rate = oxyloops_engine::RATE as u32;
        let pcm: Vec<i16> = (0..rate as usize)
            .map(|i| (((i as f32 * 0.02).sin()) * 16000.) as i16)
            .collect();
        let asset =
            oxyloops_song::AudioAsset::from_pcm_i16(0, "Vocal Take".into(), rate, 1, pcm).unwrap();
        let trk_id = app.song.mixer_tracks[0].id;
        let ac_id = app
            .song
            .add_audio_asset_and_clip(asset, 2, trk_id, 0)
            .unwrap();
        app.selected_audio_clip = Some(ac_id);

        // Render playlist with AudioClip waveform and toolbar controls.
        let ctx = Context::default();
        run_ui(&ctx, &mut app, Vec::new());

        // Delete removes AudioClip and garbage-collects its AudioAsset.
        run_ui(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(app.song.audio_clips.is_empty());
        assert!(app.song.audio_assets.is_empty());
        assert_eq!(app.selected_audio_clip, None);

        // Audio & MIDI settings modal renders without panicking.
        app.audio_modal = true;
        app.midi_learn_target = Some(oxyloops_song::AutomationTarget::MasterLevel);
        run_ui(&ctx, &mut app, Vec::new());
        app.audio_modal = false;

        // Recovery prompt renders cleanly.
        app.recovery_prompt = Some(crate::recovery::RecoveryMeta {
            saved_unix_secs: 1_700_000_000,
            bpm: 120,
            bars: 4,
            channels: 8,
        });
        run_ui(&ctx, &mut app, Vec::new());
        app.recovery_prompt = None;

        // Live note recording writes quantized/unquantized notes into the active pattern.
        let ch_id = app.song.channels[0].id;
        app.rec_armed = true;
        app.rec_mode = crate::RecordMode::Notes;
        app.rec_notes.insert((0, 60), (12, 88));
        app.record_note_off(0, 60, 0.25);
        assert!(
            app.song.patterns[0]
                .notes(ch_id)
                .iter()
                .any(|n| n.tick == 12 && n.pitch == 60 && n.velocity == 88)
        );
        app.song.validate().unwrap();

        // Project JSON excludes session-only MIDI, recording, and audio-clip UI fields.
        let json = String::from_utf8(app.song.save()).unwrap();
        assert!(!json.contains("midi_config"));
        assert!(!json.contains("selected_audio_clip"));
        assert!(!json.contains("audio_drag"));
        assert!(!json.contains("rec_armed"));
        assert!(!json.contains("metronome"));
    }

    #[test]
    fn rfc0010_slicer_stretch_plugins_and_settings_ui_workflow() {
        let ctx = Context::default();
        theme(&ctx);
        let mut app = Studio::new(oxyloops_song::Song::default(), None);
        app.browser_open = false;

        // 1. Beat slicer: synthetic 4-hit percussive break, auto-slice, dump to pattern, render Slicer & Arrange.
        let rate = oxyloops_engine::RATE;
        let len = rate;
        let mut mono = vec![0f32; len];
        for hit in 0..4 {
            let start = hit * (len / 4);
            for i in 0..(rate / 8).min(len - start) {
                let env = (-18.0 * i as f32 / rate as f32).exp();
                mono[start + i] =
                    ((i as f32 * 0.08).sin() + (i as f32 * 0.37).sin() * 0.5) * env * 0.8;
            }
        }
        let wav = oxyloops_engine::wav(&mono);
        let sample = oxyloops_song::Sample::from_wav("break.wav".into(), &wav).unwrap();
        let ch_idx = app.song.add_sample_channel(sample).unwrap();
        app.channel = ch_idx;
        let detected = app.song.auto_slice_channel(ch_idx);
        assert!(detected >= 2);
        let placed = app.song.dump_slicer_to_pattern(ch_idx, 0, 1);
        assert!(placed >= 2);
        app.slicer_mode = true;
        app.view = View::Sampler;
        run_ui(&ctx, &mut app, vec![]);
        app.view = View::Arrange;
        run_ui(&ctx, &mut app, vec![]);

        // 2. Out-of-process plugin instrument & FX insert rendering.
        let plg_idx = app
            .song
            .add_plugin_channel(oxyloops_song::PluginSpec::default_fm_synth())
            .unwrap();
        app.channel = plg_idx;
        app.view = View::Sampler;
        run_ui(&ctx, &mut app, vec![]);
        app.song.mixer_tracks[0]
            .inserts
            .slots
            .push(oxyloops_song::effects::Insert {
                bypass: false,
                effect: oxyloops_song::effects::Effect::Plugin(
                    oxyloops_song::PluginSpec::default_chorus(),
                ),
            });
        app.song
            .master_inserts
            .slots
            .push(oxyloops_song::effects::Insert {
                bypass: false,
                effect: oxyloops_song::effects::Effect::Plugin(
                    oxyloops_song::PluginSpec::default_bitcrusher(),
                ),
            });
        app.view = View::Mixer;
        app.bus = Some(0);
        app.slot = 0;
        run_ui(&ctx, &mut app, vec![]);
        app.bus = None;
        app.slot = 0;
        run_ui(&ctx, &mut app, vec![]);

        // 3. WSOLA time-stretched & pitch-shifted AudioClip rendering.
        let pcm: Vec<i16> = mono
            .iter()
            .map(|&s| (s.clamp(-1., 1.) * 28000.) as i16)
            .collect();
        let asset =
            oxyloops_song::AudioAsset::from_pcm_i16(0, "Loop".into(), rate as u32, 1, pcm).unwrap();
        let trk_id = app.song.mixer_tracks[0].id;
        let ac_id = app
            .song
            .add_audio_asset_and_clip(asset, 2, trk_id, 0)
            .unwrap();
        assert!(app.song.fit_audio_clip_to_bars(ac_id, 2));
        if let Some(ac) = app.song.audio_clips.iter_mut().find(|c| c.id == ac_id) {
            ac.pitch_semitones = 3;
        }
        app.selected_audio_clip = Some(ac_id);
        app.view = View::Arrange;
        run_ui(&ctx, &mut app, vec![]);

        // 4. Settings modal Audio & MIDI + Plugins tabs render cleanly and keep host paths session-only.
        let custom_dir = std::path::PathBuf::from("/tmp/oxyloops-session-only-plugins");
        app.plugin_host.config.custom_dirs.push(custom_dir.clone());
        app.plugin_host.config.external_bridge =
            Some(std::path::PathBuf::from("/tmp/fake-clap-bridge"));
        app.audio_modal = true;
        app.settings_tab = SettingsTab::Plugins;
        run_ui(&ctx, &mut app, vec![]);
        app.settings_tab = SettingsTab::AudioMidi;
        run_ui(&ctx, &mut app, vec![]);
        app.audio_modal = false;

        app.song.validate().unwrap();
        let saved = app.song.save();
        let loaded = oxyloops_song::Song::load(&saved).unwrap();
        assert_eq!(loaded.version(), 9);
        assert_eq!(loaded, app.song);
        let text = String::from_utf8(saved).unwrap();
        assert!(!text.contains("oxyloops-session-only-plugins"));
        assert!(!text.contains("fake-clap-bridge"));
        assert!(!text.contains("settings_tab"));
        assert!(!text.contains("slicer_mode"));
        assert!(!text.contains("selected_slice"));
        assert!(!text.contains("slice_drag"));
    }
}
