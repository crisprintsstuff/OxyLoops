use super::{Studio, View};
mod browser;
mod mixer;
mod rack;
mod sampler;
mod settings;
use crate::audio::Audio;
use eframe::egui::{Color32 as C, *};
use oxyloops_song::{BARS, NAMES};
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
const BANK: [&str; 4] = ["A", "B", "C", "D"];
const LEFT: f32 = 326.;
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

fn typing_key_target(key: Key, lane: usize) -> Option<(usize, u8)> {
    if lane < 6 {
        let drum = match key {
            Key::Z => 0,
            Key::X => 1,
            Key::C => 2,
            Key::V => 3,
            Key::B => 4,
            Key::N => 5,
            _ => return None,
        };
        return Some((drum, 0));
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
    Some((lane, pitch))
}

impl Studio {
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
        let lane_kind_changed = self
            .held_keys
            .values()
            .any(|&(l, _)| (l < 6) != (self.lane < 6));
        if !allow || lost_focus || lane_kind_changed {
            self.release_held_keys();
            return;
        }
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
                if let Some((lane, pitch)) = self.held_keys.remove(&key) {
                    self.audio.live_note_off(lane, pitch);
                }
                continue;
            }
            if repeat || modifiers.command || modifiers.ctrl || modifiers.alt {
                continue;
            }
            if let Some((lane, pitch)) = typing_key_target(key, self.lane)
                && let std::collections::hash_map::Entry::Vacant(slot) = self.held_keys.entry(key)
            {
                slot.insert((lane, pitch));
                self.audio.live_note_on(lane, pitch, self.velocity);
            }
        }
    }

    pub(super) fn interface(&mut self, ctx: &Context) -> Option<bool> {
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
                                self.bus = self.lane;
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
                    View::Arrange=>"Click to select   •   Shift-click to replace   •   Drag to move   •   Shift-drag to copy   •   Right-click to erase",
                    View::Sampler=>"Drop a WAV onto the selected instrument. Saves include the complete source recording.",
                    View::Mixer=>"Select a channel header for inserts. Double-click a fader to reset it.",
                    View::Library=>"Preview plays the dry sample. Load assigns it to the destination and keeps the lane’s notes."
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
                                let p = phase
                                    * if self.pattern_mode {
                                        1.
                                    } else {
                                        self.song.bars as f32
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
                                ui.label("Swing %");
                                number(ui, &mut self.song.swing, 0..=75);
                                ui.label("Bars");
                                number(ui, &mut self.song.bars, 1..=BARS);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if self.view == View::Arrange {
                                        ui.toggle_value(&mut self.focus, "Focus editor");
                                    } else {
                                        ui.colored_label(DIM, "48 kHz   /   Stereo");
                                    }
                                    ui.toggle_value(&mut self.typing_keys, "Keys")
                                        .on_hover_text(
                                            "Play selected instrument with typing keyboard",
                                        );
                                });
                            })
                            .inner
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
        ui.horizontal(|ui| {
            ui.label(RichText::new("Arrangement").strong().size(18.));
            ui.colored_label(DIM, "   •   Linked clips");
            ui.toggle_value(&mut self.automate, "Volume automation");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(self.page + PAGE < BARS, Button::new("Next"))
                    .clicked()
                {
                    self.page += PAGE
                }
                ui.monospace(format!("{:02} – {:02}", self.page + 1, self.page + PAGE));
                if ui.add_enabled(self.page > 0, Button::new("Prev")).clicked() {
                    self.page -= PAGE
                }
            });
        });
        let h = 33.;
        let (r, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 26. + h * 8.), Sense::hover());
        let w = (r.width() - LEFT) / PAGE as f32;
        let area = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(r.min + vec2(x, y), vec2(width, height))
        };
        for (x, width, text) in [
            (0., 108., "INSTRUMENT"),
            (108., 62., "MIX"),
            (170., 74., "LEVEL"),
            (244., 74., "PAN"),
        ] {
            label(ui, area(x, 0., width, 24.), text, DIM, 11.);
        }
        for col in 0..PAGE {
            let b = self.page + col;
            let rect = area(LEFT + w * col as f32, 0., w - 3., 24.);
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
        for (i, &name) in NAMES.iter().enumerate() {
            let color = COLORS[i];
            let y = 26. + h * i as f32;
            let head = area(0., y, 108., h - 4.);
            if tile(
                ui,
                head,
                ("lane", i),
                if self.lane == i {
                    color.gamma_multiply(0.19)
                } else {
                    PANEL
                },
            )
            .clicked()
            {
                self.lane = i
            }
            ui.painter()
                .rect_filled(area(1., y + 4., 4., h - 12.), 2., color);
            label(
                ui,
                head,
                name,
                if i == self.lane { color } else { TEXT },
                14.,
            );
            let audible = self.song.audible(i);
            let lane = &mut self.song.lanes[i];
            for (j, (text, flag)) in [("M", &mut lane.mute), ("S", &mut lane.solo)]
                .into_iter()
                .enumerate()
            {
                let cell = area(113. + j as f32 * 28., y + 3., 24., h - 10.);
                if tile(ui, cell, ("flag", i, j), if *flag { color } else { GRID })
                    .on_hover_text(if j == 0 { "Mute" } else { "Solo" })
                    .clicked()
                {
                    *flag = !*flag;
                }
                label(ui, cell, text, if *flag { BG } else { DIM }, 12.);
            }
            ui.put(
                area(177., y + 2., 60., h - 8.),
                DragValue::new(&mut lane.level).range(0..=100).suffix("%"),
            );
            ui.put(
                area(251., y + 2., 60., h - 8.),
                DragValue::new(&mut lane.pan).range(-100..=100),
            );
            for col in 0..PAGE {
                let b = self.page + col;
                let cell = area(LEFT + w * col as f32, y, w - 3., h - 4.);
                let clip = lane.clips[b];
                let tint = if audible && b < self.song.bars {
                    color
                } else {
                    DIM
                };
                let base = if clip.is_some() {
                    PANEL.lerp_to_gamma(tint, 0.25)
                } else if b < self.song.bars {
                    GRID
                } else {
                    C::from_rgb(34, 36, 45)
                };
                let response =
                    ui.interact(cell, ui.id().with(("clip", i, b)), Sense::click_and_drag());
                ui.painter().rect_filled(
                    cell,
                    4.,
                    if response.hovered() {
                        base.lerp_to_gamma(C::WHITE, 0.12)
                    } else {
                        base
                    },
                );
                if let Some(id) = clip
                    && response.dragged()
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    let ghost = Rect::from_center_size(pos, cell.size());
                    let painter = ui
                        .ctx()
                        .layer_painter(LayerId::new(Order::Tooltip, Id::new("moving")));
                    painter.rect_filled(ghost, 4., tint);
                    painter.text(
                        pos,
                        Align2::CENTER_CENTER,
                        BANK[id],
                        FontId::proportional(14.),
                        BG,
                    );
                }
                if let Some(id) = clip
                    && response.drag_stopped()
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    let target = ((pos.x - r.left() - LEFT) / w).floor();
                    if (0. ..PAGE as f32).contains(&target)
                        && (cell.top()..=cell.bottom()).contains(&pos.y)
                    {
                        let dest = self.page + target as usize;
                        if !ui.input(|input| input.modifiers.shift) {
                            lane.clips[b] = None;
                        }
                        lane.clips[dest] = Some(id);
                        self.song.bars = self.song.bars.max(dest + 1);
                        self.lane = i;
                        self.bank = id;
                    }
                }
                if response.secondary_clicked() {
                    lane.clips[b] = None;
                }
                if response.clicked() {
                    self.lane = i;
                    if let Some(id) = clip
                        && !ui.input(|input| input.modifiers.shift)
                    {
                        self.bank = id;
                    } else {
                        lane.clips[b] = Some(self.bank);
                    }
                    self.song.bars = self.song.bars.max(b + 1);
                }
                if let Some(id) = clip {
                    label(ui, cell.with_max_x(cell.left() + 21.), BANK[id], tint, 13.);
                    let scale = (cell.width() - 27.) / 16.;
                    for n in &lane.patterns[id] {
                        let x = cell.left() + 22. + scale * f32::from(n.step);
                        let y = if i < 6 {
                            cell.center().y + 7.
                        } else {
                            cell.bottom() - 6. - f32::from(n.pitch) * 0.85
                        };
                        let height = if i < 6 {
                            f32::from(n.velocity) * 0.16
                        } else {
                            2.5
                        };
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                pos2(x, y - height),
                                vec2((scale * n.length as f32 - 0.8).max(1.), height),
                            ),
                            1.,
                            tint,
                        );
                    }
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
        if self.automate {
            let lane = self.lane;
            let env = &mut self.song.lanes[lane].volume;
            let (box_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 86.), Sense::hover());
            let plot = box_rect.with_min_x(r.left() + LEFT).shrink2(vec2(0., 9.));
            label(
                ui,
                box_rect.with_max_x(r.left() + 170.),
                format!("{}  /  Volume", NAMES[lane]),
                COLORS[lane],
                15.,
            );
            if ui
                .put(
                    Rect::from_min_size(box_rect.min + vec2(185., 28.), vec2(100., 28.)),
                    Button::new("Reset curve"),
                )
                .clicked()
            {
                *env = Default::default();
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
                env.set(boundary, value);
            }
            let mut last = None;
            for i in 0..=PAGE {
                let value = env.point(self.page + i);
                let p = pos2(
                    plot.left() + w * i as f32,
                    plot.bottom() - plot.height() * f32::from(value) * 0.01,
                );
                ui.painter()
                    .vline(p.x, plot.y_range(), Stroke::new(1., GRID));
                if let Some(prev) = last {
                    ui.painter()
                        .line_segment([prev, p], Stroke::new(2., COLORS[lane]));
                }
                ui.painter().circle_filled(p, 4.5, COLORS[lane]);
                if i < PAGE {
                    ui.painter().text(
                        pos2(p.x + 8., plot.center().y),
                        Align2::LEFT_CENTER,
                        format!("{value}%"),
                        FontId::monospace(12.),
                        DIM,
                    );
                }
                last = Some(p);
            }
        }
    }
    fn editor(&mut self, ui: &mut Ui, phase: f32) {
        let lane = self.lane;
        let color = COLORS[lane];
        let pitched = lane >= 6;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(if pitched {
                    "Piano roll"
                } else {
                    "Step sequencer"
                })
                .size(18.)
                .strong(),
            );
            ui.colored_label(color, NAMES[lane]);
            ui.separator();
            for (i, name) in BANK.iter().enumerate() {
                let b = if i == self.bank {
                    accent(name, color)
                } else {
                    Button::new(*name)
                };
                if ui.add(b).clicked() {
                    self.bank = i;
                }
            }
            ui.add_space(4.);
            let l = &mut self.song.lanes[lane];
            ui.label("Tune");
            number(ui, &mut l.tune, -12..=12);
            if l.sample.is_some() {
                if ui.button("Edit WAV").clicked() {
                    self.view = View::Sampler;
                }
            } else {
                ui.label("Decay");
                number(ui, &mut l.decay, 1..=100);
            }
            ui.label("Velocity");
            number(ui, &mut self.velocity, 1..=100);
            if pitched {
                ui.label("Length");
                number(ui, &mut self.length, 1..=16);
            }
            if ui
                .button("Duplicate")
                .on_hover_text("Copy this lane into its next empty bank")
                .clicked()
            {
                if let Some(empty) = (1..4)
                    .map(|i| (self.bank + i) % 4)
                    .find(|&i| l.patterns[i].is_empty() && !l.clips.contains(&Some(i)))
                {
                    l.patterns[empty] = l.patterns[self.bank].clone();
                    self.bank = empty;
                } else {
                    self.status = "All four banks are in use on this lane".into();
                }
            }
            if ui.button("Clear").clicked() {
                l.patterns[self.bank].clear();
            }
        });
        let bank = self.bank;
        let l = &self.song.lanes[lane];
        if !l.clips[..self.song.bars].contains(&Some(bank)) {
            ui.colored_label(
                COLORS[4],
                "Unplaced pattern    •    Click a bar in this lane to include it in the song.",
            );
        }
        let bar = phase * self.song.bars as f32;
        let play = if self.pattern_mode {
            Some(phase)
        } else if l.clips[(bar as usize).min(BARS - 1)] == Some(bank) {
            Some(bar.fract())
        } else {
            None
        };
        let rows = if pitched { 24 } else { 6 };
        let h = if pitched { 16. } else { 24. };
        let (r, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), 24. + h * rows as f32 + 72.),
            Sense::hover(),
        );
        let w = (r.width() - 88.) / 16.;
        let area = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(r.min + vec2(x, y), vec2(width, height))
        };
        let x = |step: u8| 88. + step as f32 * w;
        for step in 0..16 {
            label(
                ui,
                area(x(step), 0., w, 24.),
                step + 1,
                if step % 4 == 0 { TEXT } else { DIM },
                12.,
            );
        }
        for row in 0..rows {
            let target = if pitched { lane } else { row as usize };
            let pitch = if pitched { rows - 1 - row } else { 0 };
            let y = 24. + h * f32::from(row);
            let key = area(0., y, 80., h - 1.);
            let index = (pitch % 12) as usize;
            let sharp = [1, 3, 6, 8, 10].contains(&index);
            let held = self
                .held_keys
                .values()
                .any(|&(l, p)| l == target && p == pitch);
            if pitched {
                let name = [
                    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                ][index];
                let octave = if lane == 6 { 2 } else { 4 } + pitch / 12;
                let fill = if held {
                    COLORS[target]
                } else if sharp {
                    BG
                } else {
                    DIM
                };
                ui.painter().rect_filled(key, 2., fill);
                label(
                    ui,
                    key,
                    format!("{name}{octave}"),
                    if held {
                        BG
                    } else if sharp {
                        DIM
                    } else {
                        BG
                    },
                    11.,
                );
            } else {
                if held {
                    ui.painter()
                        .rect_filled(key, 3., COLORS[target].gamma_multiply(0.25));
                }
                label(
                    ui,
                    key,
                    NAMES[target],
                    if held || target == lane { color } else { DIM },
                    13.,
                );
            }
            if ui
                .interact(key, ui.id().with(("key", row)), Sense::click())
                .clicked()
            {
                self.lane = target;
                self.audio.audition_live(target, pitch, self.velocity);
            }
            for step in 0..16 {
                let cell = area(x(step), y, w - if pitched { 1. } else { 5. }, h - 1.);
                let active = self.song.lanes[target].patterns[bank]
                    .iter()
                    .any(|n| n.covers(step, pitch));
                let bg = if active {
                    COLORS[target]
                } else if sharp {
                    C::from_rgb(34, 36, 44)
                } else if (step / 4) % 2 == 0 {
                    GRID
                } else {
                    C::from_rgb(57, 60, 74)
                };
                if tile(ui, cell, ("note", step, row), bg).clicked() {
                    self.lane = target;
                    self.toggle_note(step, pitch);
                    if !active {
                        self.audio.audition_live(target, pitch, self.velocity);
                    }
                }
            }
        }
        let bottom = r.height() - 62.;
        label(ui, area(0., bottom, 80., 62.), "Velocity", DIM, 13.);
        for step in 0..16 {
            let rect = area(x(step), bottom, w - 4., 62.);
            let response = ui.interact(
                rect,
                ui.id().with(("velocity", step)),
                Sense::click_and_drag(),
            );
            let notes = &mut self.song.lanes[lane].patterns[bank];
            if (response.clicked() || response.dragged())
                && let Some(pos) = response.interact_pointer_pos()
            {
                let value = ((rect.bottom() - pos.y) / rect.height() * 100.)
                    .round()
                    .clamp(1., 100.) as u8;
                for n in notes.iter_mut().filter(|n| n.step == step) {
                    n.velocity = value
                }
            }
            ui.painter().rect_filled(rect, 3., BG);
            if let Some(v) = notes
                .iter()
                .filter(|n| n.step == step)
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
        if let Some(p) = play {
            ui.painter().vline(
                r.left() + 88. + p * 16. * w,
                r.y_range(),
                Stroke::new(1.5, LIME),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn gestures() -> impl Fn(&mut Studio, Pos2, Pos2) {
        let ctx = Context::default();
        theme(&ctx);
        let frame = move |studio: &mut Studio, events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 860.))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                studio.interface(ctx);
            });
        };
        move |studio: &mut Studio, start: Pos2, end: Pos2| {
            frame(studio, vec![]);
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(
                studio,
                vec![Event::PointerMoved(start), button(start, true)],
            );
            frame(studio, vec![Event::PointerMoved(end)]);
            frame(studio, vec![button(end, false)]);
        }
    }

    #[test]
    fn sampler_trim_and_mixer_controls() {
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        let drag = gestures();
        let wav = oxyloops_engine::wav(&[0.25; 1000]);
        app.song.lanes[0].sample =
            Some(oxyloops_song::Sample::from_wav("sample.wav".into(), &wav).unwrap());
        app.view = View::Sampler;
        drag(&mut app, pos2(40., 400.), pos2(340., 400.));
        assert_eq!(app.song.lanes[0].sample.as_ref().unwrap().start, 250);
        app.view = View::Mixer;
        drag(&mut app, pos2(61., 410.), pos2(61., 516.));
        assert!((47..=53).contains(&app.song.lanes[0].level));
        drag(&mut app, pos2(825., 335.), pos2(825., 516.));
        assert!((47..=53).contains(&app.song.master));
        let mute = pos2(53., 264.);
        drag(&mut app, mute, mute);
        assert!(app.song.lanes[0].mute);
    }

    #[test]
    fn change_chain_and_switch_bus() {
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        let drag = gestures();
        let click = |app: &mut Studio, x, y| drag(app, pos2(x, y), pos2(x, y));
        app.view = View::Mixer;
        for x in [920., 997., 1090., 1158.] {
            click(&mut app, x, 265.);
        }
        assert_eq!(app.song.lanes[0].inserts.slots.len(), 4);
        click(&mut app, 1171., 306.);
        assert_eq!(
            app.song.lanes[0].inserts.slots[0].effect.title(),
            "Compressor"
        );
        click(&mut app, 906., 306.);
        assert!(app.song.lanes[0].inserts.slots[0].bypass);
        click(&mut app, 1198., 226.);
        assert!(app.song.lanes[0].inserts.bypass);
        click(&mut app, 1210., 306.);
        assert_eq!(app.song.lanes[0].inserts.slots.len(), 3);
        click(&mut app, 835., 216.);
        click(&mut app, 920., 265.);
        assert_eq!(app.song.master_inserts.slots.len(), 1);
        assert!(app.song.validate().is_ok());
    }

    #[test]
    fn browser_load_is_explicit_and_undoable() {
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("source.wav"),
            oxyloops_engine::wav(&[0.5; 480]),
        )
        .unwrap();
        app.library.browse(dir.path().to_owned());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while app.library.busy() {
            assert!(std::time::Instant::now() < deadline);
            app.library.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        app.view = View::Library;
        app.lane = 1;
        let dry = app.song.clone();
        let drag = gestures();
        drag(&mut app, pos2(614., 285.), pos2(614., 285.));
        assert_eq!(app.library.favorites.len(), 1);
        assert_eq!(app.song, dry);
        drag(&mut app, pos2(825., 538.), pos2(825., 538.));
        assert_eq!(
            app.song.lanes[1].sample.as_ref().unwrap().name,
            "source.wav"
        );
        assert!(app.song.lanes[0].sample.is_none());
        app.history.record(dry.clone(), false);
        app.history.move_edit(&mut app.song, false);
        assert_eq!(app.song, dry);
    }

    #[test]
    fn place_edit_and_move_clip() {
        let drag = gestures();
        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        let hit = pos2(146., 608.);
        drag(&mut app, hit, hit);
        assert_eq!(app.lane, 1);
        assert_eq!(app.song.lanes[1].patterns[0].len(), 1);
        let second = pos2(520., 263.);
        drag(&mut app, second, second);
        assert_eq!(app.song.bars, 2);
        assert_eq!(app.song.lanes[1].clips[1], Some(0));
        drag(&mut app, second, pos2(640., 263.));
        assert_eq!(app.song.lanes[1].clips[1], None);
        assert_eq!(app.song.lanes[1].clips[2], Some(0));
        assert_eq!(app.song.bars, 3);
        let keys = pos2(70., 460.);
        drag(&mut app, keys, keys);
        assert_eq!(app.lane, 7);
        let key = pos2(146., 583.);
        drag(&mut app, key, key);
        assert_eq!(app.song.lanes[7].patterns[0][0].pitch, 23);
        assert!(app.song.validate().is_ok());
    }

    #[test]
    fn typing_keyboard_triggers_and_ignores_shortcuts() {
        let ctx = Context::default();
        theme(&ctx);
        let run_events = |app: &mut Studio, events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 860.))),
                events,
                ..Default::default()
            };
            let mut result = None;
            let _ = ctx.run(input, |ctx| {
                result = app.interface(ctx);
            });
            result
        };
        let key_event = |key, pressed, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };

        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        let original = app.song.clone();
        app.lane = 7;

        let undo = run_events(&mut app, vec![key_event(Key::Z, true, Modifiers::NONE)]);
        assert_eq!(undo, None);
        assert_eq!(app.held_keys.get(&Key::Z), Some(&(7, 0)));
        assert_eq!(app.song, original);

        run_events(&mut app, vec![key_event(Key::Z, false, Modifiers::NONE)]);
        assert!(app.held_keys.is_empty());

        let undo = run_events(&mut app, vec![key_event(Key::Z, true, Modifiers::COMMAND)]);
        assert_eq!(undo, Some(false));
        assert!(app.held_keys.is_empty());

        app.lane = 0;
        run_events(&mut app, vec![key_event(Key::X, true, Modifiers::NONE)]);
        assert_eq!(app.held_keys.get(&Key::X), Some(&(1, 0)));
        assert_eq!(app.song, original);

        // Switching from drum lane to pitched lane releases held drum notes.
        app.lane = 7;
        run_events(&mut app, vec![]);
        assert!(app.held_keys.is_empty());
    }

    #[test]
    fn audio_modal_opens_and_closes() {
        let ctx = Context::default();
        theme(&ctx);
        let run_events = |app: &mut Studio, events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 860.))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                app.interface(ctx);
            });
        };

        let mut app = Studio::new(Default::default(), Some("unused.png".into()));
        app.audio_modal = true;
        run_events(&mut app, vec![]);
        assert!(app.audio_modal);

        run_events(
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
