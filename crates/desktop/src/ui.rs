use super::{EditorMode, Studio, View};
mod browser;
mod mixer;
mod rack;
mod sampler;
mod settings;
use crate::audio::Audio;
use eframe::egui::{Color32 as C, *};
use oxyloops_engine::STEPS;
use oxyloops_song::{Clip, Generator, MAX_CHANNELS, MAX_PATTERN_BARS, MAX_PATTERNS, MAX_SONG_BARS};
use std::time::Duration;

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
const LEFT: f32 = 176.;
const PAGE: usize = 8;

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
        return (drum < channel_count).then_some((drum, 0));
    }
    let pitch = match key {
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
    Some((channel, pitch))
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

    fn handle_typing_keys(&mut self, ctx: &Context) {
        let allow = self.typing_keys
            && !ctx.wants_keyboard_input()
            && !self.close_prompt
            && !self.audio_modal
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
                }
                continue;
            }
            if repeat || modifiers.command || modifiers.ctrl || modifiers.alt {
                continue;
            }
            if let Some((ch, pitch)) = typing_key_target(key, self.channel, pitched, ch_count)
                && let std::collections::hash_map::Entry::Vacant(slot) = self.held_keys.entry(key)
            {
                slot.insert((ch, pitch));
                self.audio.live_note_on(ch, pitch, self.velocity);
            }
        }
    }

    pub(super) fn interface(&mut self, ctx: &Context) -> Option<bool> {
        self.clamp_selection();
        let (playing, phase) = self.audio.status();
        let mut history = None;
        let meters_decaying =
            self.view == View::Mixer && self.meter.iter().flatten().any(|&v| v > 0.001);
        if playing || !self.held_keys.is_empty() || meters_decaying {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        if self.job.is_none()
            && !self.close_prompt
            && let Some(path) =
                ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()))
        {
            if path.is_dir() {
                self.view = View::Library;
                self.library.browse(path);
            } else {
                self.import_wav(path)
            }
        }
        if !ctx.wants_keyboard_input()
            && !self.close_prompt
            && !self.audio_modal
            && self.job.is_none()
        {
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::Space) {
                    self.audio.toggle()
                }
                if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) {
                    history = Some(true)
                } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
                    history = Some(false)
                }
            });
        }
        self.handle_typing_keys(ctx);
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
                            .add_filter("OxyLoops", &["json"])
                            .pick_file()
                    {
                        self.load(path)
                    }
                    if ui.button("Save as…").clicked() {
                        self.save(false)
                    }
                    ui.separator();
                    for (view, title) in [
                        (View::Arrange, "Arrange"),
                        (View::Library, "Library"),
                        (View::Sampler, "Sampler"),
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
                                self.bus = Some(self.channel);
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
                            self.audio_notice.clear();
                        }
                    }
                    if self.saved != self.song && ui.available_width() > 430. {
                        ui.colored_label(LIME, "Edited");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(9.);
                        if ui
                            .add_enabled(self.job.is_none(), accent("Export song WAV", LIME))
                            .clicked()
                        {
                            self.save(true)
                        }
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
                    View::Arrange=>"Click clip to select   •   Shift-click to replace   •   Drag to move   •   Shift-drag to copy   •   Right-click to erase",
                    View::Sampler=>"Drop a WAV onto the selected channel. Saves include the complete source recording.",
                    View::Mixer=>"Select a channel header for inserts. Double-click a fader to reset it.",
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
                        .on_hover_text("Open Audio settings")
                        .clicked()
                    {
                        self.audio_modal = true;
                        self.audio_devices = Audio::list_devices();
                        self.audio_notice.clear();
                    }
                    if stats.connected && stats.xruns > 0 {
                        ui.colored_label(COLORS[1], format!("Xruns: {}", stats.xruns));
                    }
                });
            });
        });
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
                                    self.audio.toggle()
                                }
                                if ui.button("Stop").clicked() {
                                    self.audio.stop()
                                }
                                let active_bars = if self.pattern_mode {
                                    self.song.patterns[self.pattern].bars as f32
                                } else {
                                    self.song.bars as f32
                                };
                                let p = phase * active_bars;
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
                                ui.label("Swing %");
                                number(ui, &mut self.song.swing, 0..=75);
                                ui.label("Bars");
                                number(ui, &mut self.song.bars, 1..=MAX_SONG_BARS);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if self.view == View::Arrange {
                                        ui.toggle_value(&mut self.focus, "Focus editor");
                                    } else {
                                        ui.colored_label(DIM, "48 kHz   /   Stereo");
                                    }
                                    ui.toggle_value(&mut self.typing_keys, "Keys")
                                        .on_hover_text(
                                            "Play selected channel with typing keyboard",
                                        );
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

    fn timeline(&mut self, ui: &mut Ui, phase: f32) {
        let active_pat_id = self.song.patterns[self.pattern].id;
        let active_pat_name = self.song.patterns[self.pattern].name.clone();
        let active_pat_color = COLORS[self.song.patterns[self.pattern].color % 8];
        let active_pat_bars = self.song.patterns[self.pattern].bars;

        ui.horizontal(|ui| {
            ui.label(RichText::new("Arrangement").strong().size(18.));
            ui.colored_label(DIM, "   •   ");
            ui.colored_label(
                active_pat_color,
                format!("{active_pat_name} ({active_pat_bars}b)"),
            );
            ui.toggle_value(&mut self.automate, "Volume automation");
            if ui
                .add_enabled(
                    self.song.playlist_tracks.len() < oxyloops_song::MAX_PLAYLIST_TRACKS,
                    Button::new("+ Track"),
                )
                .clicked()
            {
                self.song.add_playlist_track();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(self.page + PAGE < MAX_SONG_BARS, Button::new("Next"))
                    .clicked()
                {
                    self.page += PAGE;
                }
                ui.monospace(format!("{:02} – {:02}", self.page + 1, self.page + PAGE));
                if ui.add_enabled(self.page > 0, Button::new("Prev")).clicked() {
                    self.page -= PAGE;
                }
            });
        });

        let row_h = 31.;
        let track_count = self.song.playlist_tracks.len();
        let visible_rows = track_count.min(8);
        let mut remove_track = None;
        let mut move_clip: Option<(u32, usize, usize, bool)> = None;
        let mut erase_clip: Option<u32> = None;
        let mut select_pat: Option<u32> = None;
        let mut replace_clip: Option<u32> = None;
        let mut insert_clip: Option<(usize, usize)> = None;

        ScrollArea::vertical()
            .id_salt("playlist_rows")
            .max_height(26. + row_h * visible_rows as f32 + 4.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(
                    vec2(ui.available_width(), 24. + row_h * track_count as f32),
                    Sense::hover(),
                );
                let w = (r.width() - LEFT) / PAGE as f32;
                let area = |x: f32, y: f32, width: f32, height: f32| {
                    Rect::from_min_size(r.min + vec2(x, y), vec2(width, height))
                };
                label(ui, area(0., 0., LEFT - 6., 22.), "PLAYLIST TRACK", DIM, 11.);
                for col in 0..PAGE {
                    let b = self.page + col;
                    let rect = area(LEFT + w * col as f32, 0., w - 3., 22.);
                    if tile(ui, rect, ("bar", b), PANEL).clicked()
                        && b < self.song.bars
                        && !self.pattern_mode
                    {
                        self.audio.seek(b as f32 / self.song.bars as f32);
                    }
                    label(
                        ui,
                        rect,
                        format!("{:02}", b + 1),
                        if b < self.song.bars { TEXT } else { DIM },
                        13.,
                    );
                }

                for t_idx in 0..track_count {
                    let y = 24. + row_h * t_idx as f32;
                    let t_muted = self.song.playlist_tracks[t_idx].mute;
                    let t_name = self.song.playlist_tracks[t_idx].name.clone();
                    let head = area(0., y, 108., row_h - 4.);
                    ui.painter().rect_filled(head, 4., BG);
                    ui.painter().text(
                        head.left_center() + vec2(8., 0.),
                        Align2::LEFT_CENTER,
                        t_name,
                        FontId::proportional(13.),
                        if t_muted { DIM } else { TEXT },
                    );
                    let mute_r = area(113., y + 2., 24., row_h - 8.);
                    if tile(
                        ui,
                        mute_r,
                        ("tmute", t_idx),
                        if t_muted { COLORS[1] } else { GRID },
                    )
                    .on_hover_text("Mute track")
                    .clicked()
                    {
                        self.song.playlist_tracks[t_idx].mute = !t_muted;
                    }
                    label(ui, mute_r, "M", if t_muted { BG } else { DIM }, 12.);
                    if track_count > 1 {
                        let del_r = area(142., y + 2., 24., row_h - 8.);
                        if tile(ui, del_r, ("tdel", t_idx), GRID)
                            .on_hover_text("Remove track")
                            .clicked()
                        {
                            remove_track = Some(t_idx);
                        }
                        label(ui, del_r, "×", DIM, 13.);
                    }

                    for col in 0..PAGE {
                        let b = self.page + col;
                        let cell = area(LEFT + w * col as f32, y, w - 3., row_h - 4.);
                        let bar_start = b * STEPS;
                        let bar_end = (b + 1) * STEPS;
                        let clip = self
                            .song
                            .clips
                            .iter()
                            .find(|c| {
                                c.track == t_idx
                                    && c.start_step < bar_end
                                    && c.start_step + c.length_steps > bar_start
                            })
                            .cloned();
                        let base = if clip.is_some() || b < self.song.bars {
                            GRID
                        } else {
                            C::from_rgb(34, 36, 45)
                        };
                        let resp = ui.interact(
                            cell,
                            ui.id().with(("pcell", t_idx, b)),
                            Sense::click_and_drag(),
                        );
                        ui.painter().rect_filled(
                            cell,
                            4.,
                            if resp.hovered() && clip.is_none() {
                                base.lerp_to_gamma(C::WHITE, 0.1)
                            } else {
                                base
                            },
                        );

                        if let Some(c) = clip {
                            let pat = self.song.pattern_by_id(c.pattern_id);
                            let pat_color = pat.map_or(DIM, |p| COLORS[p.color % 8]);
                            let tint = if !c.muted && !t_muted && b < self.song.bars {
                                pat_color
                            } else {
                                DIM
                            };
                            let fill = PANEL.lerp_to_gamma(tint, 0.28);
                            ui.painter().rect_filled(
                                cell,
                                4.,
                                if resp.hovered() {
                                    fill.lerp_to_gamma(C::WHITE, 0.1)
                                } else {
                                    fill
                                },
                            );
                            if c.start_step / STEPS == b {
                                let title = pat.map_or("?", |p| p.name.as_str());
                                let clipped = ui.painter().with_clip_rect(cell.shrink(2.));
                                clipped.text(
                                    cell.left_center() + vec2(6., 0.),
                                    Align2::LEFT_CENTER,
                                    title,
                                    FontId::proportional(11.),
                                    tint,
                                );
                            }
                            if resp.dragged()
                                && let Some(pos) = resp.interact_pointer_pos()
                            {
                                let ghost = Rect::from_center_size(pos, cell.size());
                                let painter = ui
                                    .ctx()
                                    .layer_painter(LayerId::new(Order::Tooltip, Id::new("cmove")));
                                painter.rect_filled(ghost, 4., tint);
                                painter.text(
                                    pos,
                                    Align2::CENTER_CENTER,
                                    pat.map_or("?", |p| p.name.as_str()),
                                    FontId::proportional(11.),
                                    BG,
                                );
                            }
                            if resp.drag_stopped()
                                && let Some(pos) = resp.interact_pointer_pos()
                            {
                                let dest_col = ((pos.x - r.left() - LEFT) / w).floor();
                                let dest_track = ((pos.y - r.top() - 24.) / row_h).floor();
                                if (0. ..PAGE as f32).contains(&dest_col)
                                    && (0. ..track_count as f32).contains(&dest_track)
                                {
                                    let dest_bar = self.page + dest_col as usize;
                                    let copy = ui.input(|i| i.modifiers.shift);
                                    move_clip =
                                        Some((c.id, dest_track as usize, dest_bar * STEPS, copy));
                                }
                            }
                            if resp.secondary_clicked() {
                                erase_clip = Some(c.id);
                            } else if resp.clicked() {
                                if ui.input(|i| i.modifiers.shift) {
                                    replace_clip = Some(c.id);
                                } else {
                                    select_pat = Some(c.pattern_id);
                                }
                            }
                        } else if resp.clicked() {
                            insert_clip = Some((t_idx, b * STEPS));
                        }
                    }
                }

                let play = phase * self.song.bars as f32 - self.page as f32;
                if !self.pattern_mode && (0. ..PAGE as f32).contains(&play) {
                    ui.painter().vline(
                        r.left() + LEFT + w * play,
                        r.y_range(),
                        Stroke::new(1.5, LIME),
                    );
                }
            });

        if let Some(t) = remove_track {
            self.song.remove_playlist_track(t);
        }
        if let Some(id) = erase_clip {
            self.song.clips.retain(|c| c.id != id);
        }
        if let Some(pat_id) = select_pat
            && let Some(idx) = self.song.pattern_index(pat_id)
        {
            self.pattern = idx;
        }
        if let Some(id) = replace_clip
            && let Some(clip) = self.song.clips.iter_mut().find(|c| c.id == id)
        {
            clip.pattern_id = active_pat_id;
            clip.length_steps = active_pat_bars * STEPS;
            clip.offset_steps = 0;
            let end_bar = (clip.start_step + clip.length_steps).div_ceil(STEPS);
            self.song.bars = self.song.bars.max(end_bar.min(MAX_SONG_BARS));
        }
        if let Some((track, start_step)) = insert_clip {
            let id = self.song.alloc_id();
            let length_steps = active_pat_bars * STEPS;
            self.song.clips.push(Clip {
                id,
                pattern_id: active_pat_id,
                track,
                start_step,
                length_steps,
                offset_steps: 0,
                muted: false,
            });
            let end_bar = (start_step + length_steps).div_ceil(STEPS);
            self.song.bars = self.song.bars.max(end_bar.min(MAX_SONG_BARS));
        }
        if let Some((id, dest_track, dest_step, copy)) = move_clip
            && let Some(src_idx) = self.song.clips.iter().position(|c| c.id == id)
        {
            let mut moved = self.song.clips[src_idx].clone();
            moved.track = dest_track;
            moved.start_step = dest_step;
            let end_bar = (moved.start_step + moved.length_steps).div_ceil(STEPS);
            self.song.bars = self.song.bars.max(end_bar.min(MAX_SONG_BARS));
            if copy {
                moved.id = self.song.alloc_id();
                self.song.clips.push(moved);
            } else {
                self.song.clips[src_idx] = moved;
            }
        }

        if self.automate {
            let ch_idx = self.channel;
            let ch = &mut self.song.channels[ch_idx];
            let color = COLORS[ch.color % 8];
            let (box_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 84.), Sense::hover());
            let w = (box_rect.width() - LEFT) / PAGE as f32;
            let plot = box_rect
                .with_min_x(box_rect.left() + LEFT)
                .shrink2(vec2(0., 9.));
            label(
                ui,
                box_rect
                    .with_max_x(box_rect.left() + 165.)
                    .with_max_y(box_rect.top() + 34.),
                format!("{} / Vol", ch.name),
                color,
                13.,
            );
            if ui
                .put(
                    Rect::from_min_size(box_rect.min + vec2(32., 40.), vec2(102., 26.)),
                    Button::new("Reset curve"),
                )
                .clicked()
            {
                ch.volume.reset();
            }
            ui.painter().rect_filled(plot, 3., BG);
            let edit = ui.interact(
                plot.expand(8.),
                ui.id().with("envelope"),
                Sense::click_and_drag(),
            );
            if (edit.clicked() || edit.dragged())
                && let Some(pos) = edit.interact_pointer_pos()
            {
                let boundary =
                    self.page + ((pos.x - plot.left()) / w).round().clamp(0., PAGE as f32) as usize;
                let value = ((plot.bottom() - pos.y) / plot.height() * 100.)
                    .round()
                    .clamp(0., 100.) as u8;
                ch.volume.set(boundary, value);
            }
            let mut last = None;
            for i in 0..=PAGE {
                let value = ch.volume.point(self.page + i);
                let p = pos2(
                    plot.left() + w * i as f32,
                    plot.bottom() - plot.height() * f32::from(value) * 0.01,
                );
                ui.painter()
                    .vline(p.x, plot.y_range(), Stroke::new(1., GRID));
                if let Some(prev) = last {
                    ui.painter().line_segment([prev, p], Stroke::new(2., color));
                }
                ui.painter().circle_filled(p, 4.5, color);
                if i < PAGE {
                    ui.painter().text(
                        pos2(p.x + 8., plot.center().y),
                        Align2::LEFT_CENTER,
                        format!("{value}%"),
                        FontId::monospace(11.),
                        DIM,
                    );
                }
                last = Some(p);
            }
        }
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
        let pat_steps = self.song.patterns[self.pattern].steps() as u16;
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
                if ui.button("Edit WAV").clicked() {
                    self.view = View::Sampler;
                }
            } else {
                ui.label("Decay");
                number(ui, &mut ch.decay, 1..=100);
            }
            ui.label("Vel");
            number(ui, &mut self.velocity, 1..=100);
            if self.editor_mode == EditorMode::PianoRoll {
                ui.label("Len");
                number(ui, &mut self.length, 1..=pat_steps);
            }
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
            self.bus = Some(idx);
        } else if clone_ch && let Some(idx) = self.song.clone_channel(ch_idx) {
            self.channel = idx;
            self.bus = Some(idx);
        } else if let Some((from, to)) = move_ch {
            self.song.move_channel(from, to);
            self.channel = to;
            self.bus = Some(to);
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
            let song_step = phase * (self.song.bars * STEPS) as f32;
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
                let color = COLORS[ch.color % 8];
                let name = ch.name.clone();
                let has_pr = self.song.patterns[pat_idx]
                    .notes(ch_id)
                    .iter()
                    .any(|n| n.pitch != 0 || n.length > 1);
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
                    self.audio.audition_live(i, 0, self.velocity);
                }
                ui.painter()
                    .rect_filled(harea(0., y + 3., 4., row_h - 9.), 2., color);
                let short: String = name.chars().take(12).collect();
                let display = if has_pr { format!("{short}*") } else { short };
                label(
                    ui,
                    head.shrink2(vec2(5., 0.)),
                    display,
                    if self.channel == i || held {
                        color
                    } else {
                        TEXT
                    },
                    12.,
                );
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
                    DragValue::new(&mut ch.level).range(0..=100).suffix("%"),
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
                    for i in 0..ch_count {
                        let y = 22. + row_h * i as f32;
                        let ch_id = self.song.channels[i].id;
                        let color = COLORS[self.song.channels[i].color % 8];
                        for step in 0..total_steps {
                            let cell = garea(step as f32 * step_w, y, step_w - 4., row_h - 3.);
                            let active = self.song.patterns[pat_idx]
                                .notes(ch_id)
                                .iter()
                                .any(|n| usize::from(n.step) == step);
                            let bg = if active {
                                color
                            } else if (step / 4) % 2 == 0 {
                                GRID
                            } else {
                                C::from_rgb(57, 60, 74)
                            };
                            if tile(ui, cell, ("s", i, step), bg).clicked() {
                                self.channel = i;
                                self.toggle_note(step as u16, 0, 1);
                                if !active {
                                    self.audio.audition_live(i, 0, self.velocity);
                                }
                            }
                        }
                    }
                    let vel_y = 22. + row_h * ch_count as f32 + 6.;
                    for step in 0..total_steps {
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
                                .filter(|n| usize::from(n.step) == step)
                            {
                                n.velocity = value;
                            }
                        }
                        ui.painter().rect_filled(rect, 3., BG);
                        if let Some(v) = self.song.patterns[pat_idx]
                            .notes(selected_ch_id)
                            .iter()
                            .filter(|n| usize::from(n.step) == step)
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

    fn piano_roll(&mut self, ui: &mut Ui, pat_idx: usize, play_step: Option<f32>) {
        let total_steps = self.song.patterns[pat_idx].steps();
        let ch_idx = self.channel;
        let ch_id = self.song.channels[ch_idx].id;
        let color = COLORS[self.song.channels[ch_idx].color % 8];
        let base_octave = if self.song.channels[ch_idx].generator == Generator::Bass {
            2
        } else {
            4
        };
        let rows = 24u8;
        let row_h = 16.;
        let vel_h = 56.;
        let key_w = 68.;
        let step_w = ((ui.available_width() - key_w - 14.) / 16.).max(32.);
        let grid_w = step_w * total_steps as f32;

        ui.horizontal_top(|ui| {
            let (kr, _) = ui.allocate_exact_size(
                vec2(key_w, 22. + row_h * rows as f32 + vel_h + 6.),
                Sense::hover(),
            );
            let karea = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(kr.min + vec2(x, y), vec2(width, height))
            };
            for row in 0..rows {
                let pitch = rows - 1 - row;
                let y = 22. + row_h * f32::from(row);
                let key = karea(0., y, key_w - 6., row_h - 1.);
                let idx = (pitch % 12) as usize;
                let sharp = [1, 3, 6, 8, 10].contains(&idx);
                let held = self
                    .held_keys
                    .values()
                    .any(|&(l, p)| l == ch_idx && p == pitch);
                let name = [
                    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                ][idx];
                let fill = if held {
                    color
                } else if sharp {
                    BG
                } else {
                    DIM
                };
                ui.painter().rect_filled(key, 2., fill);
                label(
                    ui,
                    key,
                    format!("{name}{}", base_octave + pitch / 12),
                    if held {
                        BG
                    } else if sharp {
                        DIM
                    } else {
                        BG
                    },
                    11.,
                );
                if ui
                    .interact(key, ui.id().with(("pkey", row)), Sense::click())
                    .clicked()
                {
                    self.audio.audition_live(ch_idx, pitch, self.velocity);
                }
            }
            label(
                ui,
                karea(0., 22. + row_h * rows as f32 + 6., key_w - 6., vel_h),
                "Velocity",
                DIM,
                12.,
            );

            ScrollArea::horizontal()
                .id_salt("pr_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let (gr, _) = ui.allocate_exact_size(
                        vec2(grid_w, 22. + row_h * rows as f32 + vel_h + 6.),
                        Sense::hover(),
                    );
                    let garea = |x: f32, y: f32, width: f32, height: f32| {
                        Rect::from_min_size(gr.min + vec2(x, y), vec2(width, height))
                    };
                    for step in 0..total_steps {
                        let text = if step % STEPS == 0 {
                            format!("{}.1", step / STEPS + 1)
                        } else {
                            format!("{}", step % STEPS + 1)
                        };
                        label(
                            ui,
                            garea(step as f32 * step_w, 0., step_w, 20.),
                            text,
                            if step % 4 == 0 { TEXT } else { DIM },
                            11.,
                        );
                    }
                    for row in 0..rows {
                        let pitch = rows - 1 - row;
                        let idx = (pitch % 12) as usize;
                        let sharp = [1, 3, 6, 8, 10].contains(&idx);
                        let y = 22. + row_h * f32::from(row);
                        for step in 0..total_steps {
                            let cell = garea(step as f32 * step_w, y, step_w - 1., row_h - 1.);
                            let active = self.song.patterns[pat_idx]
                                .notes(ch_id)
                                .iter()
                                .any(|n| n.covers(step as u16, pitch));
                            let bg = if active {
                                color
                            } else if sharp {
                                C::from_rgb(34, 36, 44)
                            } else if (step / 4) % 2 == 0 {
                                GRID
                            } else {
                                C::from_rgb(57, 60, 74)
                            };
                            if tile(ui, cell, ("pn", step, row), bg).clicked() {
                                self.toggle_note(step as u16, pitch, self.length);
                                if !active {
                                    self.audio.audition_live(ch_idx, pitch, self.velocity);
                                }
                            }
                        }
                    }
                    let vel_y = 22. + row_h * rows as f32 + 6.;
                    for step in 0..total_steps {
                        let rect = garea(step as f32 * step_w, vel_y, step_w - 4., vel_h);
                        let resp = ui.interact(
                            rect,
                            ui.id().with(("pvel", step)),
                            Sense::click_and_drag(),
                        );
                        if (resp.clicked() || resp.dragged())
                            && let Some(pos) = resp.interact_pointer_pos()
                        {
                            let value = ((rect.bottom() - pos.y) / rect.height() * 100.)
                                .round()
                                .clamp(1., 100.) as u8;
                            for n in self.song.patterns[pat_idx]
                                .notes_mut(ch_id)
                                .iter_mut()
                                .filter(|n| usize::from(n.step) == step)
                            {
                                n.velocity = value;
                            }
                        }
                        ui.painter().rect_filled(rect, 3., BG);
                        if let Some(v) = self.song.patterns[pat_idx]
                            .notes(ch_id)
                            .iter()
                            .filter(|n| usize::from(n.step) == step)
                            .map(|n| n.velocity)
                            .max()
                        {
                            ui.painter().rect_filled(
                                rect.with_min_y(rect.bottom() - rect.height() * v as f32 / 100.),
                                3.,
                                color.gamma_multiply(0.8),
                            );
                        }
                    }
                    for bar in 1..self.song.patterns[pat_idx].bars {
                        ui.painter().vline(
                            gr.left() + (bar * STEPS) as f32 * step_w - 1.,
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
        app.toggle_note(20, 7, 4);
        app.song.validate().unwrap();
        assert_eq!(app.song.patterns[pat2].steps(), 32);
        app.song.resize_pattern_bars(pat2, 1);
        app.clamp_selection();
        app.song.validate().unwrap();
        run_ui(&ctx, &mut app, vec![]);

        // Switch drum channel into Piano roll and add a pitched hit.
        app.channel = 0;
        app.pattern = 0;
        app.toggle_note(0, 5, 1);
        assert_eq!(
            app.song.patterns[0].notes(app.song.channels[0].id)[0].pitch,
            5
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
        app.song.channels[8]
            .inserts
            .slots
            .push(oxyloops_song::effects::Insert {
                bypass: false,
                effect: oxyloops_song::effects::Effect::DEFAULTS[0],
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
        assert_eq!(app.held_keys.get(&Key::Z), Some(&(0, 0)));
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
        assert_eq!(app.held_keys.get(&Key::X), Some(&(1, 0)));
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
}
