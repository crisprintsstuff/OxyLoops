use super::*;
use oxyloops_song::MASTER_METER;

impl Studio {
    pub(super) fn mixer(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.heading("Mixer");
            ui.colored_label(
                DIM,
                format!(
                    "   /   {} channels + Master   /   Stereo peaks after level and pan",
                    self.song.channels.len()
                ),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Clear solos").clicked() {
                    for ch in &mut self.song.channels {
                        ch.solo = false;
                    }
                }
                if ui.button("Unmute all").clicked() {
                    for ch in &mut self.song.channels {
                        ch.mute = false;
                    }
                }
            });
        });
        ui.add_space(10.);
        let h = (ui.available_height() - 28.).clamp(455., 590.);
        if ui.available_width() >= 1110. {
            ui.horizontal_top(|ui| {
                let w = ui.available_width() - 372.;
                ui.allocate_ui_with_layout(vec2(w, h), Layout::top_down(Align::Min), |ui| {
                    self.strips(ui, h)
                });
                ui.allocate_ui_with_layout(vec2(365., h), Layout::top_down(Align::Min), |ui| {
                    self.rack(ui, h)
                });
            });
        } else {
            self.strips(ui, 410.);
            ui.add_space(10.);
            self.rack(ui, 565.);
        }
    }

    fn strips(&mut self, ui: &mut Ui, h: f32) {
        let playing = self.audio.status().0;
        let levels = self.audio.levels();
        let fall = 0.05f32.powf(ui.input(|i| i.stable_dt));
        let ch_count = self.song.channels.len();
        let avail = ui.available_width();
        let master_w = 88.;
        let gap = 7.;
        let channels_avail = (avail - master_w - gap).max(160.);
        let strip_w = ((channels_avail - gap * ch_count.saturating_sub(1) as f32)
            / ch_count.max(1) as f32)
            .clamp(78., 110.);
        let scroll_h = h;

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                vec2(channels_avail, scroll_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ScrollArea::horizontal()
                        .id_salt("mixer_channels")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let total_w =
                                ch_count as f32 * strip_w + ch_count.saturating_sub(1) as f32 * gap;
                            let (area, _) =
                                ui.allocate_exact_size(vec2(total_w, h - 14.), Sense::hover());
                            for (i, peaks) in levels.iter().copied().enumerate().take(ch_count) {
                                let strip = Rect::from_min_size(
                                    area.min + vec2((strip_w + gap) * i as f32, 0.),
                                    vec2(strip_w, h - 14.),
                                );
                                self.draw_strip(ui, strip, Some(i), peaks, playing, fall);
                            }
                        });
                },
            );
            let (m_rect, _) = ui.allocate_exact_size(vec2(master_w, h - 14.), Sense::hover());
            self.draw_strip(ui, m_rect, None, levels[MASTER_METER], playing, fall);
        });
    }

    fn draw_strip(
        &mut self,
        ui: &mut Ui,
        strip: Rect,
        channel_idx: Option<usize>,
        peaks: [f32; 2],
        playing: bool,
        fall: f32,
    ) {
        let master = channel_idx.is_none();
        let meter_idx = channel_idx.unwrap_or(MASTER_METER);
        let h = strip.height();
        let w = strip.width();
        let rect = |y: f32, width: f32, height: f32| {
            Rect::from_center_size(pos2(strip.center().x, strip.top() + y), vec2(width, height))
        };
        let (color, active, name, count, bypassed, chain_active) = match channel_idx {
            None => (
                LIME,
                true,
                "Master".to_string(),
                self.song.master_inserts.slots.len(),
                self.song.master_inserts.bypass,
                self.song.master_inserts.active(),
            ),
            Some(i) => {
                let ch = &self.song.channels[i];
                (
                    COLORS[ch.color % 8],
                    self.song.audible(i),
                    ch.name.clone(),
                    ch.inserts.slots.len(),
                    ch.inserts.bypass,
                    ch.inserts.active(),
                )
            }
        };
        ui.painter()
            .rect_filled(strip, 7., if master { C::from_rgb(39, 49, 39) } else { BG });
        ui.painter()
            .rect_filled(rect(2., w - 8., 3.), 2., if active { color } else { GRID });
        let header = rect(26., w - 6., 39.);
        if tile(
            ui,
            header,
            ("bus", meter_idx),
            if self.bus == channel_idx {
                color.gamma_multiply(0.2)
            } else {
                C::TRANSPARENT
            },
        )
        .on_hover_text("Edit inserts")
        .clicked()
        {
            self.bus = channel_idx;
            self.slot = 0;
            if let Some(i) = channel_idx {
                self.channel = i;
            }
        }
        let short_name: String = name.chars().take(10).collect();
        label(ui, rect(18., w - 4., 18.), short_name, color, 13.);
        let hint = if count == 0 {
            "+ FX".to_string()
        } else if bypassed {
            "Bypassed".to_string()
        } else {
            format!("{count} FX")
        };
        label(
            ui,
            rect(36., w, 14.),
            hint,
            if chain_active { color } else { DIM },
            11.,
        );
        let level = match channel_idx {
            None => &mut self.song.master,
            Some(i) => {
                let ch = &mut self.song.channels[i];
                let button_width = (w - 24.) * 0.5;
                for (j, (text, flag)) in [("M", &mut ch.mute), ("S", &mut ch.solo)]
                    .into_iter()
                    .enumerate()
                {
                    let r = rect(65., button_width, 26.)
                        .translate(vec2((button_width + 5.) * (j as f32 - 0.5), 0.));
                    if tile(ui, r, ("mix", i, j), if *flag { color } else { GRID }).clicked() {
                        *flag = !*flag;
                    }
                    label(ui, r, text, if *flag { BG } else { TEXT }, 13.);
                }
                ui.put(
                    rect(103., w - 18., 26.),
                    DragValue::new(&mut ch.pan).range(-100..=100).prefix("P "),
                );
                &mut ch.level
            }
        };
        if master {
            label(ui, rect(76., w, 24.), "L  /  R", DIM, 14.);
        }
        let track = rect((h + 60.) * 0.5, 42., h - 210.).translate(vec2(-11., 0.));
        let response = ui.interact(
            track.expand(6.),
            ui.id().with(("fader", meter_idx)),
            Sense::click_and_drag(),
        );
        if response.double_clicked() {
            *level = if master { 100 } else { 80 }
        } else if (response.clicked() || response.dragged())
            && let Some(pos) = response.interact_pointer_pos()
        {
            *level = (((track.bottom() - pos.y) / track.height()) * 100.)
                .round()
                .clamp(0., 100.) as u8;
        }
        let y = track.bottom() - track.height() * f32::from(*level) / 100.;
        let p = ui.painter();
        for tick in 0..=10 {
            let pos = track.bottom() - track.height() * tick as f32 / 10.;
            p.hline(track.x_range(), pos, Stroke::new(1., GRID));
        }
        p.vline(track.center().x, track.y_range(), Stroke::new(4., GRID));
        p.vline(track.center().x, y..=track.bottom(), Stroke::new(4., color));
        p.rect_filled(
            Rect::from_center_size(pos2(track.center().x, y), vec2(31., 13.)),
            3.,
            color,
        );
        p.hline(
            track.center().x - 11. ..=track.center().x + 11.,
            y,
            Stroke::new(1., BG),
        );
        for (ch_i, peak) in peaks.into_iter().enumerate() {
            let value = &mut self.meter[meter_idx][ch_i];
            let active_meters =
                playing || !self.held_keys.is_empty() || peak > 0. || *value > 0.001;
            *value = if active_meters {
                peak.max(*value * fall)
            } else {
                0.
            };
            let db = 20. * value.max(0.001).log10();
            let bottom = track.bottom();
            for segment in 0..36 {
                let lit = db > -60. + segment as f32 * (60. / 36.);
                let tint = if !lit {
                    GRID
                } else if segment >= 35 {
                    COLORS[1]
                } else if segment >= 30 {
                    COLORS[4]
                } else {
                    LIME
                };
                let size = track.height() / 36.;
                p.rect_filled(
                    Rect::from_min_size(
                        pos2(
                            track.right() + 9. + ch_i as f32 * 8.,
                            bottom - (segment + 1) as f32 * size,
                        ),
                        vec2(6., size - 1.),
                    ),
                    1.,
                    tint,
                );
            }
        }
        let peak = self.meter[meter_idx][0].max(self.meter[meter_idx][1]);
        let readout = if peak < 0.001 {
            "— dB".to_string()
        } else {
            format!("{:.1} dB", 20. * peak.log10())
        };
        label(
            ui,
            rect(h - 54., w, 22.),
            readout,
            if peak >= 1. { COLORS[1] } else { DIM },
            12.,
        );
        ui.put(
            rect(h - 24., w - 18., 26.),
            DragValue::new(level).range(0..=100).suffix("%"),
        );
    }
}
