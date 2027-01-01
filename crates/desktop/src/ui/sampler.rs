use super::*;
use oxyloops_song::Sample;

impl Studio {
    pub(super) fn sampler(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.heading("Sampler");
            ui.colored_label(DIM, "  /  Source and playback region");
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
                let title = if ch.sample.is_some() {
                    format!("{}  •", ch.name)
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
        ui.add_space(14.);
        let index = self.channel.min(self.song.channels.len().saturating_sub(1));
        let ch = &mut self.song.channels[index];
        let color = COLORS[ch.color % 8];
        let ch_name = ch.name.clone();
        let is_drum = ch.generator.drum_voice().is_some();
        let Some(sample) = &mut ch.sample else {
            Frame::new().fill(BG).corner_radius(8.).show(ui, |ui| {
                ui.set_min_size(vec2(ui.available_width(), 276.));
                ui.vertical_centered(|ui| {
                    ui.add_space(91.);
                    ui.label(
                        RichText::new(format!("Drop a WAV to replace {ch_name}"))
                            .size(20.)
                            .color(color),
                    );
                    ui.label("Mono or stereo    /    8–96 kHz    /    Up to 10 seconds");
                    ui.add_space(6.);
                    ui.colored_label(DIM, "Your notes and linked patterns stay in place.");
                });
            });
            return;
        };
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
        ui.add_space(6.);
        let phase = self.audio.preview_phase();
        if phase.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        waveform(ui, sample, color, &mut self.trim_start, phase);
        ui.add_space(8.);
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
        ui.add_space(12.);
        let mut audition = false;
        let mut remove = false;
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
        ui.add_space(12.);
        ui.colored_label(
            DIM,
            if is_drum {
                "One-shot on 1-step hits    •    Longer notes in Piano roll gate playback. Stop transport to audition."
            } else {
                "Pitched    •    Lowest key plays at root. Note length limits playback. Stop transport to audition."
            },
        );
        ui.colored_label(DIM,"Drag near either edge to trim. Edits leave the source WAV untouched. Save includes the full recording.");
        if remove {
            ch.sample = None;
            self.audio.stop();
        }
        if audition {
            self.audio.audition(&self.song, index, 0);
        }
    }
}

fn waveform(ui: &mut Ui, s: &mut Sample, color: C, left: &mut bool, phase: Option<f32>) {
    let (area, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 264.), Sense::click_and_drag());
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
