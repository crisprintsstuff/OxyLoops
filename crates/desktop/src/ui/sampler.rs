use super::*;
use oxyloops_song::Sample;

impl Studio {
    pub(super) fn sampler(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.heading("Instrument");
            ui.colored_label(DIM, "  /  Sampler, Slicer, DAHDSR, 3-Osc Synth & Plugins");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(accent("Import WAV…", LIME)).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Wave audio", &["wav"])
                        .pick_file()
                {
                    self.import_wav(path)
                }
            });
        });
        ui.add_space(10.);
        ui.horizontal_wrapped(|ui| {
            for (i, ch) in self.song.channels.iter().enumerate() {
                let title = if ch.sample.is_some() && ch.slicer.enabled {
                    format!("{}  SL", ch.name)
                } else if ch.sample.is_some() {
                    format!("{}  •", ch.name)
                } else if ch.generator == Generator::Synth {
                    format!("{}  ~", ch.name)
                } else if ch.generator == Generator::Plugin {
                    format!("{}  P", ch.name)
                } else {
                    ch.name.clone()
                };
                let button = if self.channel == i {
                    accent(&title, COLORS[ch.color % 8])
                } else {
                    Button::new(title)
                };
                if ui.add(button).clicked() {
                    self.channel = i;
                    if !self.audio.status().0 {
                        self.audio.stop();
                    }
                }
            }
        });
        ui.add_space(10.);
        let index = self.channel.min(self.song.channels.len().saturating_sub(1));
        let used_groups: u32 = self
            .song
            .channels
            .iter()
            .fold(0, |acc, c| acc | (1u32 << c.cut) | (1u32 << c.cut_by));
        let suggested_group = (1u8..=oxyloops_song::MAX_CHOKE_GROUP)
            .find(|&g| used_groups & (1u32 << g) == 0)
            .unwrap_or((index as u8 + 1).clamp(1, oxyloops_song::MAX_CHOKE_GROUP));
        let ch_color = COLORS[self.song.channels[index].color % 8];
        Frame::new()
            .fill(BG)
            .corner_radius(6.)
            .inner_margin(8.)
            .show(ui, |ui| {
                let ch = &mut self.song.channels[index];
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Choke group").strong().color(ch_color));
                    ui.label("Cut");
                    ui.add(DragValue::new(&mut ch.cut).range(0..=oxyloops_song::MAX_CHOKE_GROUP));
                    ui.label("Cut by");
                    ui.add(
                        DragValue::new(&mut ch.cut_by).range(0..=oxyloops_song::MAX_CHOKE_GROUP),
                    );
                    ui.colored_label(DIM, "0 = Off");
                    if ui
                        .button("Cut self")
                        .on_hover_text("Assign Cut and Cut by to the same choke group")
                        .clicked()
                    {
                        let g = if ch.cut > 0 {
                            ch.cut
                        } else if ch.cut_by > 0 {
                            ch.cut_by
                        } else {
                            suggested_group
                        };
                        ch.cut = g;
                        ch.cut_by = g;
                    }
                    if (ch.cut > 0 || ch.cut_by > 0) && ui.button("Clear").clicked() {
                        ch.cut = 0;
                        ch.cut_by = 0;
                    }
                });
            });

        ui.add_space(12.);
        let ch_name = self.song.channels[index].name.clone();
        let ch_gen = self.song.channels[index].generator;
        let is_drum = ch_gen.drum_voice().is_some();
        let default_pitch = self.song.channels[index].default_pitch();
        let has_sample = self.song.channels[index].sample.is_some();
        if !has_sample {
            if ch_gen == Generator::Synth {
                self.synth_editor(ui, index);
                return;
            }
            if ch_gen == Generator::Plugin {
                self.plugin_instrument_editor(ui, index);
                return;
            }
            Frame::new().fill(BG).corner_radius(8.).show(ui, |ui| {
                ui.set_min_size(vec2(ui.available_width(), 276.));
                ui.vertical_centered(|ui| {
                    ui.add_space(91.);
                    ui.label(
                        RichText::new(format!("Drop a WAV to replace {ch_name}"))
                            .size(20.)
                            .color(ch_color),
                    );
                    ui.label("Mono or stereo    /    8–96 kHz    /    Up to 10 seconds");
                    ui.add_space(6.);
                    ui.colored_label(DIM, "Your notes and linked patterns stay in place.");
                });
            });
            return;
        }
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.slicer_mode, false, "Sampler");
            ui.selectable_value(&mut self.slicer_mode, true, "Slicer");
        });
        ui.add_space(6.);
        if self.slicer_mode {
            self.slicer_editor(ui, index, ch_color);
            return;
        }
        let phase = self.audio.preview_phase();
        if phase.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        let mut audition = false;
        let mut remove = false;
        let ch = &mut self.song.channels[index];
        let color = COLORS[ch.color % 8];
        if let Some(sample) = &mut ch.sample {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&sample.name).strong().size(17.).color(color));
                ui.colored_label(
                    DIM,
                    format!(
                        "{} Hz   /   {}   /   {:.3} s",
                        sample.rate,
                        if sample.channels == 1 {
                            "Mono"
                        } else {
                            "Stereo"
                        },
                        sample.frames() as f32 / sample.rate as f32
                    ),
                );
            });
            ui.add_space(4.);
            waveform(ui, sample, color, &mut self.trim_start, phase);
            ui.add_space(6.);
            ui.horizontal_wrapped(|ui| {
                ui.label("In");
                ui.add(
                    DragValue::new(&mut sample.start)
                        .range(0..=sample.end - 1)
                        .suffix(" fr"),
                );
                ui.label("Out");
                let frames = sample.frames();
                ui.add(
                    DragValue::new(&mut sample.end)
                        .range(sample.start + 1..=frames)
                        .suffix(" fr"),
                );
                ui.separator();
                ui.label("Fade in");
                ui.add(
                    DragValue::new(&mut sample.fade_in)
                        .range(0..=5000)
                        .suffix(" ms"),
                );
                ui.label("Fade out");
                ui.add(
                    DragValue::new(&mut sample.fade_out)
                        .range(0..=5000)
                        .suffix(" ms"),
                );
                ui.separator();
                ui.label("Tune");
                ui.add(DragValue::new(&mut ch.tune).range(-12..=12).suffix(" st"));
                ui.toggle_value(&mut sample.reverse, "Reverse");
            });
            ui.add_space(6.);
            ui.horizontal(|ui| {
                audition = ui
                    .add_enabled(
                        self.audio.connected() && !self.audio.status().0,
                        accent("Audition region", color),
                    )
                    .clicked();
                if ui.button("Reset region").clicked() {
                    sample.reset();
                }
                remove = ui.button("Restore synth").clicked();
                let seconds = (sample.end - sample.start) as f32
                    / sample.rate as f32
                    / 2f32.powf(f32::from(ch.tune) / 12.);
                ui.monospace(format!("{seconds:.3} s at root"));
            });
            ui.add_space(4.);
        }
        Frame::new()
            .fill(BG)
            .corner_radius(8.)
            .inner_margin(8.)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let env = &mut ch.envelope;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("DAHDSR Amplitude Envelope")
                            .strong()
                            .color(color),
                    );
                    ui.checkbox(&mut env.enabled, "Enable envelope");
                });
                ui.add_space(4.);
                super::synth::draw_envelope_curve(ui, env, color, 72.);
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Del");
                    ui.add(
                        DragValue::new(&mut env.delay_ms)
                            .range(0..=2000)
                            .suffix(" ms"),
                    );
                    ui.label("Atk");
                    ui.add(
                        DragValue::new(&mut env.attack_ms)
                            .range(0..=5000)
                            .suffix(" ms"),
                    );
                    ui.label("Hold");
                    ui.add(
                        DragValue::new(&mut env.hold_ms)
                            .range(0..=5000)
                            .suffix(" ms"),
                    );
                    ui.label("Dec");
                    ui.add(
                        DragValue::new(&mut env.decay_ms)
                            .range(0..=5000)
                            .suffix(" ms"),
                    );
                    ui.label("Sus");
                    ui.add(DragValue::new(&mut env.sustain).range(0..=100).suffix("%"));
                    ui.label("Rel");
                    ui.add(
                        DragValue::new(&mut env.release_ms)
                            .range(0..=5000)
                            .suffix(" ms"),
                    );
                });
            });
        ui.add_space(6.);
        ui.colored_label(
            DIM,
            if is_drum {
                "One-shot on 1-step hits unless DAHDSR is enabled    •    Longer notes in Piano roll gate playback. Stop transport to audition."
            } else {
                "Pitched    •    C4 plays at root. Note length gates playback; DAHDSR shapes attack, sustain & release. Stop transport to audition."
            },
        );
        ui.colored_label(
            DIM,
            "Drag near either edge to trim. Edits leave the source WAV untouched. Save includes the full recording.",
        );
        if remove {
            ch.sample = None;
            ch.slicer.slices.clear();
            ch.slicer.enabled = false;
            self.slicer_mode = false;
            self.selected_slice = 0;
            self.slice_drag = None;
            self.audio.stop();
        }
        if audition {
            self.audio.audition(&self.song, index, default_pitch);
        }
    }
}

fn waveform(ui: &mut Ui, s: &mut Sample, color: C, left: &mut bool, phase: Option<f32>) {
    let (area, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 164.), Sense::click_and_drag());
    let plot = area.shrink2(vec2(12., 24.));
    let frames = s.frames();
    if (response.clicked() || response.dragged())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let frame =
            (((pos.x - plot.left()) / plot.width()).clamp(0., 1.) * frames as f32).round() as usize;
        if response.clicked() || response.drag_started() {
            let pressed = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            let origin = (((pressed.x - plot.left()) / plot.width()).clamp(0., 1.) * frames as f32)
                .round() as usize;
            *left = origin.abs_diff(s.start) < origin.abs_diff(s.end);
        }
        if *left {
            s.start = frame.min(s.end - 1);
        } else {
            s.end = frame.max(s.start + 1);
        }
    }
    let p = ui.painter();
    p.rect_filled(area, 6., BG);
    let x = |frame: usize| plot.left() + plot.width() * frame as f32 / frames as f32;
    let a = x(s.start);
    let b = x(s.end);
    let region = plot.with_min_x(a).with_max_x(b);
    p.rect_filled(region, 0., color.gamma_multiply(0.09));
    for tick in 0..=8 {
        let at = plot.left() + plot.width() * tick as f32 / 8.;
        p.vline(at, plot.y_range(), Stroke::new(1., GRID));
        let align = match tick {
            0 => Align2::LEFT_CENTER,
            8 => Align2::RIGHT_CENTER,
            _ => Align2::CENTER_CENTER,
        };
        p.text(
            pos2(at, area.bottom() - 12.),
            align,
            format!("{:.2}s", frames as f32 / s.rate as f32 * tick as f32 / 8.),
            FontId::monospace(11.),
            DIM,
        );
    }
    let peaks = s.overview();
    let center = plot.center().y;
    p.hline(plot.x_range(), center, Stroke::new(1., GRID));
    let columns = plot.width() as usize;
    for i in 0..columns {
        let start = i * peaks.len() / columns;
        let end = ((i + 1) * peaks.len()).div_ceil(columns);
        let (min, max) = peaks[start..end]
            .iter()
            .fold((0f32, 0f32), |(lo, hi), v| (lo.min(v[0]), hi.max(v[1])));
        let px = plot.left() + i as f32;
        let stroke = if (a..=b).contains(&px) {
            color
        } else {
            C::from_gray(72)
        };
        p.vline(
            px,
            center - max * plot.height() * 0.48..=center - min * plot.height() * 0.48 + 1.,
            Stroke::new(1., stroke),
        );
    }
    for (at, title) in [(a, "IN"), (b, "OUT")] {
        p.vline(at, plot.y_range(), Stroke::new(2., color));
        p.text(
            pos2(at, area.top() + 12.),
            Align2::CENTER_CENTER,
            title,
            FontId::monospace(12.),
            color,
        );
    }
    if let Some(t) = phase {
        p.vline(
            a + (b - a) * if s.reverse { 1. - t } else { t },
            plot.y_range(),
            Stroke::new(2., C::WHITE),
        );
    }
}
