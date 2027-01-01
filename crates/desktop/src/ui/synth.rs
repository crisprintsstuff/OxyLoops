use super::*;
use oxyloops_song::synth::{Envelope, FilterMode, SynthPreset, Wave};

pub(super) fn draw_envelope_curve(ui: &mut Ui, env: &Envelope, color: C, height: f32) {
    let width = ui.available_width().max(160.);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 6., BG);
    let plot = rect.shrink2(vec2(10., 16.));
    p.hline(plot.x_range(), plot.bottom(), Stroke::new(1., GRID));
    p.hline(
        plot.x_range(),
        plot.top(),
        Stroke::new(1., GRID.gamma_multiply(0.45)),
    );

    let sustain_y = plot.bottom() - plot.height() * (f32::from(env.sustain.min(100)) * 0.01);
    let active_color = if env.enabled { color } else { DIM };

    // Use sqrt-compressed stage durations so both snappy hits and multi-second pads stay readable.
    let seg = |ms: u16, floor: f32| {
        if ms == 0 {
            floor
        } else {
            (f32::from(ms) + 8.).sqrt()
        }
    };
    let d_w = seg(env.delay_ms, 0.);
    let a_w = seg(env.attack_ms, 0.5);
    let h_w = seg(env.hold_ms, 0.);
    let dec_w = seg(env.decay_ms, 0.5);
    let sus_w = 14.;
    let rel_w = seg(env.release_ms, 1.5);
    let total = (d_w + a_w + h_w + dec_w + sus_w + rel_w).max(1.);
    let scale = plot.width() / total;

    let x0 = plot.left();
    let x1 = x0 + d_w * scale;
    let x2 = x1 + a_w * scale;
    let x3 = x2 + h_w * scale;
    let x4 = x3 + dec_w * scale;
    let x5 = x4 + sus_w * scale;
    let x6 = plot.right();

    let pts = [
        pos2(x0, plot.bottom()),
        pos2(x1, plot.bottom()),
        pos2(x2, plot.top()),
        pos2(x3, plot.top()),
        pos2(x4, sustain_y),
        pos2(x5, sustain_y),
        pos2(x6, plot.bottom()),
    ];

    for x in [x1, x2, x3, x4, x5] {
        if x > plot.left() + 1. && x < plot.right() - 1. {
            p.vline(
                x,
                plot.y_range(),
                Stroke::new(1., GRID.gamma_multiply(0.45)),
            );
        }
    }

    if x2 > x1 {
        p.add(Shape::convex_polygon(
            vec![pts[1], pts[2], pos2(x2, plot.bottom())],
            active_color.gamma_multiply(0.11),
            Stroke::NONE,
        ));
    }
    if x3 > x2 {
        p.rect_filled(
            Rect::from_min_max(pos2(x2, plot.top()), pos2(x3, plot.bottom())),
            0.,
            active_color.gamma_multiply(0.11),
        );
    }
    if x4 > x3 {
        p.add(Shape::convex_polygon(
            vec![
                pts[3],
                pts[4],
                pos2(x4, plot.bottom()),
                pos2(x3, plot.bottom()),
            ],
            active_color.gamma_multiply(0.11),
            Stroke::NONE,
        ));
    }
    if x5 > x4 {
        p.rect_filled(
            Rect::from_min_max(pos2(x4, sustain_y), pos2(x5, plot.bottom())),
            0.,
            active_color.gamma_multiply(0.11),
        );
    }
    if x6 > x5 {
        p.add(Shape::convex_polygon(
            vec![pts[5], pts[6], pos2(x5, plot.bottom())],
            active_color.gamma_multiply(0.11),
            Stroke::NONE,
        ));
    }

    p.add(Shape::line(pts.to_vec(), Stroke::new(2., active_color)));

    for (label_text, lx, show) in [
        ("D", (x0 + x1) * 0.5, env.delay_ms > 0),
        ("A", (x1 + x2) * 0.5, true),
        ("H", (x2 + x3) * 0.5, env.hold_ms > 0),
        ("D", (x3 + x4) * 0.5, true),
        ("S", (x4 + x5) * 0.5, true),
        ("R", (x5 + x6) * 0.5, true),
    ] {
        if show {
            p.text(
                pos2(lx, rect.bottom() - 8.),
                Align2::CENTER_CENTER,
                label_text,
                FontId::monospace(10.),
                DIM,
            );
        }
    }
    p.text(
        pos2(rect.right() - 8., rect.top() + 8.),
        Align2::RIGHT_CENTER,
        if env.enabled { "ACTIVE" } else { "BYPASSED" },
        FontId::monospace(10.),
        if env.enabled { active_color } else { DIM },
    );
}

fn draw_wave_icon(ui: &mut Ui, wave: Wave, color: C) {
    let (rect, _) = ui.allocate_exact_size(vec2(38., 18.), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3., PANEL);
    let r = rect.shrink2(vec2(4., 3.));
    let pts: Vec<Pos2> = match wave {
        Wave::Sine => (0..=16)
            .map(|i| {
                let t = i as f32 / 16.;
                let y = r.center().y - (t * std::f32::consts::TAU).sin() * (r.height() * 0.45);
                pos2(r.left() + t * r.width(), y)
            })
            .collect(),
        Wave::Triangle => vec![
            pos2(r.left(), r.center().y),
            pos2(r.left() + r.width() * 0.25, r.top()),
            pos2(r.left() + r.width() * 0.75, r.bottom()),
            pos2(r.right(), r.center().y),
        ],
        Wave::Saw => vec![
            pos2(r.left(), r.bottom()),
            pos2(r.left() + r.width() * 0.5, r.top()),
            pos2(r.left() + r.width() * 0.5, r.bottom()),
            pos2(r.right(), r.top()),
        ],
        Wave::Square => vec![
            pos2(r.left(), r.bottom()),
            pos2(r.left(), r.top()),
            pos2(r.center().x, r.top()),
            pos2(r.center().x, r.bottom()),
            pos2(r.right(), r.bottom()),
            pos2(r.right(), r.top()),
        ],
        Wave::Noise => [0.1, -0.8, 0.65, -0.4, 0.9, -0.9, 0.3, -0.6, 0.7, -0.2, 0.5]
            .into_iter()
            .enumerate()
            .map(|(i, v)| {
                let t = i as f32 / 10.;
                pos2(
                    r.left() + t * r.width(),
                    r.center().y - v * r.height() * 0.45,
                )
            })
            .collect(),
    };
    p.add(Shape::line(pts, Stroke::new(1.5, color)));
}

impl Studio {
    pub(super) fn synth_editor(&mut self, ui: &mut Ui, index: usize) {
        let ch = &mut self.song.channels[index];
        let color = COLORS[ch.color % 8];
        let mut audition = false;

        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("3-Osc Subtractive Synth")
                    .strong()
                    .size(17.)
                    .color(color),
            );
            ui.colored_label(DIM, "  •  PolyBLEP oscillators & 2-pole SVF");
            ui.separator();
            for (preset, name) in SynthPreset::ALL {
                if ui.button(name).clicked() {
                    let (patch, env) = preset.apply();
                    ch.synth = patch;
                    ch.envelope = env;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                audition = ui
                    .add_enabled(self.audio.connected(), accent("Audition C4", color))
                    .clicked();
            });
        });

        ui.add_space(10.);
        ui.columns(3, |cols| {
            for (osc_idx, col) in cols.iter_mut().enumerate() {
                let osc = &mut ch.synth.oscs[osc_idx];
                Frame::new()
                    .fill(BG)
                    .corner_radius(8.)
                    .inner_margin(10.)
                    .show(col, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("Osc {}", osc_idx + 1))
                                    .strong()
                                    .color(if osc.level > 0 { color } else { DIM }),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                draw_wave_icon(
                                    ui,
                                    osc.wave,
                                    if osc.level > 0 { color } else { DIM },
                                );
                            });
                        });
                        ui.add_space(6.);
                        Grid::new(("synth_osc", osc_idx))
                            .num_columns(2)
                            .spacing([14., 6.])
                            .show(ui, |ui| {
                                ui.colored_label(DIM, "Wave");
                                let wave_name = Wave::ALL
                                    .iter()
                                    .find(|(w, _)| *w == osc.wave)
                                    .map_or("Saw", |(_, n)| *n);
                                ComboBox::from_id_salt(("osc_wave", osc_idx))
                                    .selected_text(wave_name)
                                    .width(96.)
                                    .show_ui(ui, |ui| {
                                        for (w, n) in Wave::ALL {
                                            ui.selectable_value(&mut osc.wave, w, n);
                                        }
                                    });
                                ui.end_row();

                                ui.colored_label(DIM, "Coarse");
                                ui.add(
                                    DragValue::new(&mut osc.coarse)
                                        .range(-24..=24)
                                        .suffix(" st"),
                                );
                                ui.end_row();

                                ui.colored_label(DIM, "Fine");
                                ui.add(DragValue::new(&mut osc.fine).range(-50..=50).suffix(" ct"));
                                ui.end_row();

                                ui.colored_label(DIM, "Level");
                                ui.add(DragValue::new(&mut osc.level).range(0..=100).suffix("%"));
                                ui.end_row();

                                ui.colored_label(DIM, "Pan");
                                ui.add(DragValue::new(&mut osc.pan).range(-100..=100));
                                ui.end_row();
                            });
                    });
            }
        });

        ui.add_space(10.);
        ui.columns(2, |cols| {
            // Left card: Filter & Filter Envelope
            Frame::new()
                .fill(BG)
                .corner_radius(8.)
                .inner_margin(10.)
                .show(&mut cols[0], |ui| {
                    ui.set_min_width(ui.available_width());
                    let filter = &mut ch.synth.filter;
                    ui.label(RichText::new("Filter").strong().color(color));
                    ui.add_space(6.);
                    ui.horizontal_wrapped(|ui| {
                        let mode_name = FilterMode::ALL
                            .iter()
                            .find(|(m, _)| *m == filter.mode)
                            .map_or("Low-pass", |(_, n)| *n);
                        ComboBox::from_id_salt("synth_filter_mode")
                            .selected_text(mode_name)
                            .width(96.)
                            .show_ui(ui, |ui| {
                                for (m, n) in FilterMode::ALL {
                                    ui.selectable_value(&mut filter.mode, m, n);
                                }
                            });
                        ui.label("Cutoff");
                        ui.add(
                            DragValue::new(&mut filter.cutoff)
                                .range(60..=18000)
                                .speed(25.)
                                .suffix(" Hz"),
                        );
                        ui.label("Res");
                        ui.add(
                            DragValue::new(&mut filter.resonance)
                                .range(0..=90)
                                .suffix("%"),
                        );
                        ui.label("Env amt");
                        ui.add(
                            DragValue::new(&mut filter.env_amount)
                                .range(-100..=100)
                                .suffix("%"),
                        );
                    });
                    ui.add_space(8.);
                    ui.colored_label(DIM, "Filter envelope");
                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Atk");
                        ui.add(
                            DragValue::new(&mut filter.attack_ms)
                                .range(0..=5000)
                                .suffix(" ms"),
                        );
                        ui.label("Dec");
                        ui.add(
                            DragValue::new(&mut filter.decay_ms)
                                .range(0..=5000)
                                .suffix(" ms"),
                        );
                        ui.label("Sus");
                        ui.add(
                            DragValue::new(&mut filter.sustain)
                                .range(0..=100)
                                .suffix("%"),
                        );
                        ui.label("Rel");
                        ui.add(
                            DragValue::new(&mut filter.release_ms)
                                .range(0..=5000)
                                .suffix(" ms"),
                        );
                    });
                });

            // Right card: Amp DAHDSR
            Frame::new()
                .fill(BG)
                .corner_radius(8.)
                .inner_margin(10.)
                .show(&mut cols[1], |ui| {
                    ui.set_min_width(ui.available_width());
                    let env = &mut ch.envelope;
                    env.enabled = true;
                    ui.label(RichText::new("Amp DAHDSR").strong().color(color));
                    ui.add_space(4.);
                    draw_envelope_curve(ui, env, color, 82.);
                    ui.add_space(6.);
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
        });

        ui.add_space(10.);
        ui.colored_label(
            DIM,
            "Channel Tune and Volume apply after synthesis. Add a WAV on this channel to switch to Sampler mode.",
        );
        if audition {
            self.audio
                .audition_live(index, oxyloops_song::ROOT_PITCH, 90);
        }
    }
}
