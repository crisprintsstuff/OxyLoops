use super::*;
use oxyloops_song::{MASTER_METER, MAX_FADER, MAX_MIXER_TRACKS, format_db};

impl Studio {
    pub(super) fn mixer(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.heading("Mixer");
            ui.colored_label(
                DIM,
                format!(
                    "   /   {} mixer tracks + Master   /   Stereo peaks after inserts, fader and pan",
                    self.song.mixer_tracks.len()
                ),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Clear solos").clicked() {
                    for trk in &mut self.song.mixer_tracks {
                        trk.solo = false;
                    }
                }
                if ui.button("Unmute all").clicked() {
                    for trk in &mut self.song.mixer_tracks {
                        trk.mute = false;
                    }
                }
                if ui
                    .add_enabled(
                        self.song.mixer_tracks.len() < MAX_MIXER_TRACKS,
                        Button::new("+ Bus"),
                    )
                    .on_hover_text("Add a new mixer bus track")
                    .clicked()
                    && let Some(idx) = self.song.add_mixer_track(None)
                {
                    self.bus = Some(idx);
                    self.slot = 0;
                }
            });
        });
        ui.add_space(10.);
        let h = (ui.available_height() - 12.).clamp(455., 760.);
        if ui.available_width() >= 1150. {
            ui.horizontal_top(|ui| {
                let rack_w = 416.;
                let w = ui.available_width() - rack_w - 8.;
                ui.allocate_ui_with_layout(vec2(w, h), Layout::top_down(Align::Min), |ui| {
                    self.strips(ui, h)
                });
                ui.allocate_ui_with_layout(vec2(rack_w, h), Layout::top_down(Align::Min), |ui| {
                    self.rack(ui, h)
                });
            });
        } else {
            self.strips(ui, 410.);
            ui.add_space(10.);
            self.rack(ui, 640.);
        }
    }

    fn strips(&mut self, ui: &mut Ui, h: f32) {
        let playing = self.audio.status().0;
        let levels = self.audio.levels();
        let fall = 0.05f32.powf(ui.input(|i| i.stable_dt));
        let trk_count = self.song.mixer_tracks.len();
        let avail = ui.available_width();
        let master_w = 94.;
        let gap = 7.;
        let tracks_avail = (avail - master_w - gap).max(160.);
        let strip_w = ((tracks_avail - gap * trk_count.saturating_sub(1) as f32)
            / trk_count.max(1) as f32)
            .clamp(82., 114.);
        let scroll_h = h;

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                vec2(tracks_avail, scroll_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ScrollArea::horizontal()
                        .id_salt("mixer_tracks")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let total_w = trk_count as f32 * strip_w
                                + trk_count.saturating_sub(1) as f32 * gap;
                            let (area, _) =
                                ui.allocate_exact_size(vec2(total_w, h - 14.), Sense::hover());
                            for (i, peaks) in levels.iter().copied().enumerate().take(trk_count) {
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
        track_idx: Option<usize>,
        peaks: [f32; 2],
        playing: bool,
        fall: f32,
    ) {
        let master = track_idx.is_none();
        let meter_idx = track_idx.unwrap_or(MASTER_METER);
        let h = strip.height();
        let w = strip.width();
        let rect = |y: f32, width: f32, height: f32| {
            Rect::from_center_size(pos2(strip.center().x, strip.top() + y), vec2(width, height))
        };

        let (color, active, name, count, bypassed, chain_active, badge, reset_val) = match track_idx
        {
            None => (
                LIME,
                true,
                "Master".to_string(),
                self.song.master_inserts.slots.len(),
                self.song.master_inserts.bypass,
                self.song.master_inserts.active(),
                "Main Out".to_string(),
                100u8,
            ),
            Some(i) => {
                let trk = &self.song.mixer_tracks[i];
                let has_channel = self.song.channels.iter().any(|c| c.mixer_track == trk.id);
                let send_badge = if let Some(first) = trk.sends.first() {
                    let dst_num = self
                        .song
                        .mixer_track_index(first.to_track)
                        .map_or(0, |d| d + 1);
                    if first.sidechain {
                        format!("SC {dst_num}")
                    } else if trk.sends.len() > 1 {
                        format!("-> {dst_num}+{}", trk.sends.len() - 1)
                    } else {
                        format!("-> {dst_num}")
                    }
                } else if !has_channel {
                    "Bus".to_string()
                } else if trk.to_master {
                    "Mst".to_string()
                } else {
                    "Off".to_string()
                };
                (
                    COLORS[trk.color % 8],
                    self.song.track_audible(i),
                    trk.name.clone(),
                    trk.inserts.slots.len(),
                    trk.inserts.bypass,
                    trk.inserts.active(),
                    send_badge,
                    if has_channel { 80u8 } else { 100u8 },
                )
            }
        };

        ui.painter()
            .rect_filled(strip, 7., if master { C::from_rgb(39, 49, 39) } else { BG });
        ui.painter()
            .rect_filled(rect(2., w - 8., 3.), 2., if active { color } else { GRID });
        let header = rect(28., w - 6., 44.);
        if tile(
            ui,
            header,
            ("bus", meter_idx),
            if self.bus == track_idx {
                color.gamma_multiply(0.2)
            } else {
                C::TRANSPARENT
            },
        )
        .on_hover_text("Edit inserts and sends")
        .clicked()
        {
            self.bus = track_idx;
            self.slot = 0;
        }
        let title_str = if let Some(i) = track_idx {
            let short: String = name.chars().take(8).collect();
            format!("{} {short}", i + 1)
        } else {
            name
        };
        label(ui, rect(17., w - 4., 16.), title_str, color, 12.);
        let fx_hint = if count == 0 {
            "+ FX".to_string()
        } else if bypassed {
            "Bypass".to_string()
        } else {
            format!("{count} FX")
        };
        label(
            ui,
            rect(32., w - 4., 13.),
            fx_hint,
            if chain_active { color } else { DIM },
            10.5,
        );
        label(ui, rect(44., w - 4., 12.), badge, DIM, 9.5);

        let level = match track_idx {
            None => &mut self.song.master,
            Some(i) => {
                let trk = &mut self.song.mixer_tracks[i];
                let btn_w = (w - 22.) / 3.;
                for (j, (text, flag, tip)) in [
                    ("M", &mut trk.mute, "Mute track"),
                    ("S", &mut trk.solo, "Solo track"),
                    ("Mst", &mut trk.to_master, "Route to Master"),
                ]
                .into_iter()
                .enumerate()
                {
                    let r = rect(68., btn_w - 2., 22.).translate(vec2(btn_w * (j as f32 - 1.), 0.));
                    let fill = if *flag {
                        if j == 2 { LIME } else { color }
                    } else {
                        GRID
                    };
                    if tile(ui, r, ("mix", i, j), fill)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        *flag = !*flag;
                    }
                    label(
                        ui,
                        r,
                        text,
                        if *flag { BG } else { TEXT },
                        if j == 2 { 9.5 } else { 11.5 },
                    );
                }
                ui.put(
                    rect(98., w - 18., 24.),
                    DragValue::new(&mut trk.pan).range(-100..=100).prefix("P "),
                );
                &mut trk.level
            }
        };
        if master {
            label(ui, rect(78., w, 24.), "L  /  R", DIM, 13.);
        }

        let track = rect((h + 52.) * 0.5, 26., (h - 216.).max(120.)).translate(vec2(-2., 0.));
        let response = ui.interact(
            track.expand(6.),
            ui.id().with(("fader", meter_idx)),
            Sense::click_and_drag(),
        );
        if response.double_clicked() {
            *level = reset_val;
        } else if (response.clicked() || response.dragged())
            && let Some(pos) = response.interact_pointer_pos()
        {
            *level = (((track.bottom() - pos.y) / track.height()) * f32::from(MAX_FADER))
                .round()
                .clamp(0., f32::from(MAX_FADER)) as u8;
        }
        let norm_y = |lvl: f32| track.bottom() - track.height() * (lvl / f32::from(MAX_FADER));
        let y = norm_y(f32::from(*level));
        let p = ui.painter();

        // dB scale tick marks aligned to piecewise fader_to_gain curve (+6, 0, -6, -12, -24, -48).
        for (lvl, txt, bright) in [
            (125.0f32, "+6", false),
            (100.0, "0", true),
            (50.1, "-6", false),
            (25.1, "-12", false),
            (6.3, "-24", false),
            (0.4, "-48", false),
        ] {
            let pos = norm_y(lvl);
            p.hline(
                track.x_range(),
                pos,
                Stroke::new(
                    if bright { 1.2 } else { 0.8 },
                    if bright {
                        TEXT.gamma_multiply(0.35)
                    } else {
                        GRID
                    },
                ),
            );
            if w >= 80. && txt != "-48" {
                p.text(
                    pos2(track.left() - 3., pos),
                    Align2::RIGHT_CENTER,
                    txt,
                    FontId::monospace(8.5),
                    if bright { TEXT } else { DIM },
                );
            }
        }

        p.vline(track.center().x, track.y_range(), Stroke::new(4., GRID));
        p.vline(track.center().x, y..=track.bottom(), Stroke::new(4., color));
        p.rect_filled(
            Rect::from_center_size(pos2(track.center().x, y), vec2(24., 12.)),
            3.,
            color,
        );
        p.hline(
            track.center().x - 8. ..=track.center().x + 8.,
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
                            track.right() + 6. + ch_i as f32 * 7.5,
                            bottom - (segment + 1) as f32 * size,
                        ),
                        vec2(5.5, size - 1.),
                    ),
                    1.,
                    tint,
                );
            }
        }
        let peak = self.meter[meter_idx][0].max(self.meter[meter_idx][1]);
        let peak_txt = if peak < 0.001 {
            "pk —".to_string()
        } else {
            format!("pk {:.1}", 20. * peak.log10())
        };
        label(
            ui,
            rect(h - 62., w, 16.),
            peak_txt,
            if peak >= 1. { COLORS[1] } else { DIM },
            10.,
        );
        label(
            ui,
            rect(h - 46., w, 16.),
            format_db(*level),
            if *level > 100 { COLORS[4] } else { TEXT },
            11.,
        );
        ui.put(
            rect(h - 22., w - 18., 24.),
            DragValue::new(level).range(0..=MAX_FADER).suffix("%"),
        );
    }
}
