use super::*;
use oxyloops_song::{
    MASTER_METER, MAX_SENDS, PluginKind, PluginSpec,
    effects::{BandKind, Chain, Effect, EqBand, Insert, MAX_SLOTS, parametric_eq_response_db},
    synth::FilterMode,
};

impl Studio {
    pub(super) fn rack(&mut self, ui: &mut Ui, height: f32) {
        let bus = self.bus;
        let master = bus.is_none();
        let bus_salt = bus.unwrap_or(MASTER_METER);
        let mut remove_trk = None;
        let mut add_send: Option<u32> = None;
        let mut remove_send: Option<u32> = None;

        Frame::new()
            .fill(BG)
            .corner_radius(7.)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(height - 20.);
                ui.spacing_mut().item_spacing.y = 4.;

                let (color, title, trk_id) = match bus {
                    None => (LIME, "Master".to_string(), None),
                    Some(i) => {
                        let idx = i.min(self.song.mixer_tracks.len().saturating_sub(1));
                        let trk = &self.song.mixer_tracks[idx];
                        (COLORS[trk.color % 8], trk.name.clone(), Some(trk.id))
                    }
                };

                // Header row + Track & Sends routing block for non-Master tracks.
                if let (Some(bus_idx), Some(src_id)) = (bus, trk_id) {
                    let idx = bus_idx.min(self.song.mixer_tracks.len().saturating_sub(1));
                    let can_del = self.song.mixer_tracks.len() > 1;
                    let inputs: Vec<String> = self
                        .song
                        .channels
                        .iter()
                        .filter(|c| c.mixer_track == src_id)
                        .map(|c| c.name.clone())
                        .collect();
                    let send_candidates: Vec<(u32, String, bool)> = self
                        .song
                        .mixer_tracks
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| {
                            t.id != src_id
                                && !self.song.mixer_tracks[idx]
                                    .sends
                                    .iter()
                                    .any(|s| s.to_track == t.id)
                        })
                        .map(|(ti, t)| {
                            (
                                t.id,
                                format!("{}: {}", ti + 1, t.name),
                                self.song.would_create_send_cycle(src_id, t.id),
                            )
                        })
                        .collect();
                    let dst_labels: Vec<(u32, String)> = self
                        .song
                        .mixer_tracks
                        .iter()
                        .enumerate()
                        .map(|(ti, t)| (t.id, format!("{}: {}", ti + 1, t.name)))
                        .collect();

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{}:", idx + 1))
                                .size(15.)
                                .color(color),
                        );
                        ui.add(
                            TextEdit::singleline(&mut self.song.mixer_tracks[idx].name)
                                .desired_width(118.)
                                .char_limit(128),
                        );
                        ui.checkbox(&mut self.song.mixer_tracks[idx].to_master, "To Mst");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_enabled(can_del, Button::new("Del"))
                                .on_hover_text("Delete mixer track (reassigns routed channels)")
                                .clicked()
                            {
                                remove_trk = Some(idx);
                            }
                            ui.toggle_value(
                                &mut self.song.mixer_tracks[idx].inserts.bypass,
                                "Bypass",
                            );
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        let in_txt = if inputs.is_empty() {
                            "In: (Bus / Send FX)".to_string()
                        } else {
                            format!("In: {}", inputs.join(", "))
                        };
                        ui.colored_label(DIM, in_txt);
                    });

                    // Sends section.
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Sends").size(12.).strong().color(TEXT));
                        ui.menu_button("+ Send", |ui| {
                            if send_candidates.is_empty() {
                                ui.colored_label(DIM, "No other tracks available");
                            }
                            for (dst_id, label, cyclic) in &send_candidates {
                                let enabled =
                                    !*cyclic && self.song.mixer_tracks[idx].sends.len() < MAX_SENDS;
                                let resp = ui.add_enabled(enabled, Button::new(label));
                                let resp = if *cyclic {
                                    resp.on_disabled_hover_text("Would create a feedback cycle")
                                } else {
                                    resp
                                };
                                if resp.clicked() {
                                    add_send = Some(*dst_id);
                                    ui.close_menu();
                                }
                            }
                        });
                        if self.song.mixer_tracks[idx].sends.is_empty() {
                            ui.colored_label(DIM, "None");
                        }
                    });
                    if !self.song.mixer_tracks[idx].sends.is_empty() {
                        for send in &mut self.song.mixer_tracks[idx].sends {
                            let label = dst_labels
                                .iter()
                                .find(|(id, _)| *id == send.to_track)
                                .map_or("Track", |(_, s)| s.as_str());
                            ui.horizontal(|ui| {
                                ui.colored_label(color, format!("-> {label}"));
                                ui.add(DragValue::new(&mut send.amount).range(0..=100).suffix("%"));
                                let sc_btn = if send.sidechain {
                                    accent("SC", COLORS[4])
                                } else {
                                    Button::new("SC")
                                };
                                if ui
                                    .add(sc_btn)
                                    .on_hover_text("Sidechain trigger only (no audio added)")
                                    .clicked()
                                {
                                    send.sidechain = !send.sidechain;
                                }
                                if ui.small_button("×").on_hover_text("Remove send").clicked() {
                                    remove_send = Some(send.to_track);
                                }
                            });
                        }
                    }
                    ui.separator();
                } else {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).size(17.).strong().color(color));
                        ui.label(" /  Inserts");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.toggle_value(&mut self.song.master_inserts.bypass, "Bypass all");
                        });
                    });
                    ui.add_space(4.);
                }

                let fx_catalog: Vec<PluginSpec> = self
                    .plugin_host
                    .catalog
                    .iter()
                    .filter(|p| p.descriptor.kind == PluginKind::Effect)
                    .map(|p| p.descriptor.to_spec())
                    .collect();
                let mut add_plugin_fx: Option<PluginSpec> = None;
                let mut show_plugin_panel = false;

                let chain = match bus {
                    None => &mut self.song.master_inserts,
                    Some(i) => {
                        let idx = i.min(self.song.mixer_tracks.len().saturating_sub(1));
                        &mut self.song.mixer_tracks[idx].inserts
                    }
                };

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(3., 3.);
                    ui.spacing_mut().button_padding = vec2(4.5, 2.);
                    for effect in Effect::defaults() {
                        if ui
                            .add_enabled(
                                chain.slots.len() < MAX_SLOTS,
                                Button::new(format!("+ {}", effect.short_title())),
                            )
                            .on_hover_text(format!("Insert {}", effect.title()))
                            .clicked()
                        {
                            self.slot = chain.slots.len();
                            chain.slots.push(Insert {
                                bypass: false,
                                effect,
                            });
                        }
                    }
                    ui.add_enabled_ui(chain.slots.len() < MAX_SLOTS, |ui| {
                        ui.menu_button("+ Plugin FX", |ui| {
                            if fx_catalog.is_empty() {
                                ui.colored_label(DIM, "No effect plugins discovered");
                            }
                            for candidate in &fx_catalog {
                                let label =
                                    format!("{} ({})", candidate.name, candidate.format.label());
                                if ui.button(label).clicked() {
                                    add_plugin_fx = Some(candidate.clone());
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                });
                if let Some(spec) = add_plugin_fx
                    && chain.slots.len() < MAX_SLOTS
                {
                    self.slot = chain.slots.len();
                    chain.slots.push(Insert {
                        bypass: false,
                        effect: Effect::Plugin(spec),
                    });
                }
                ui.add_space(5.);
                if chain.slots.is_empty() {
                    ui.colored_label(
                        DIM,
                        "Choose an effect above. Audio flows from slot 1 to slot 8.",
                    );
                    ui.add_space(6.);
                    ui.colored_label(
                        DIM,
                        if master {
                            "Master inserts process the full mix before soft limiting."
                        } else {
                            "Track inserts run before fader, pan, meters and sends."
                        },
                    );
                    return;
                }
                let slot_count = chain.slots.len();
                self.slot = self.slot.min(slot_count - 1);

                ScrollArea::vertical()
                    .id_salt(("fx_scroll", bus_salt))
                    .max_height(ui.available_height().max(180.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        {
                            let chain = match bus {
                                None => &mut self.song.master_inserts,
                                Some(i) => {
                                    let idx = i.min(self.song.mixer_tracks.len().saturating_sub(1));
                                    &mut self.song.mixer_tracks[idx].inserts
                                }
                            };
                            rows(ui, chain, &mut self.slot, color);
                            ui.add_space(6.);
                            if let Some(slot) = chain.slots.get_mut(self.slot) {
                                ui.separator();
                                let is_plugin = matches!(slot.effect, Effect::Plugin(_));
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(slot.effect.display_title())
                                            .color(color)
                                            .size(14.5),
                                    );
                                    if slot.bypass || chain.bypass {
                                        ui.colored_label(DIM, "Bypassed");
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button("Reset").clicked() {
                                            match &mut slot.effect {
                                                Effect::Plugin(spec) => {
                                                    for p in &mut spec.params {
                                                        p.value = p.default.clamp(p.min, p.max);
                                                    }
                                                }
                                                other => {
                                                    let kind = other.kind();
                                                    if let Some(def) = Effect::defaults()
                                                        .into_iter()
                                                        .find(|e| e.kind() == kind)
                                                    {
                                                        *other = def;
                                                    }
                                                }
                                            }
                                        }
                                    });
                                });
                                if is_plugin {
                                    show_plugin_panel = true;
                                } else {
                                    let eq_band = &mut self.eq_band;
                                    ui.push_id((bus_salt, self.slot), |ui| {
                                        parameters(ui, &mut slot.effect, eq_band, color)
                                    });
                                }
                            }
                        }
                        if show_plugin_panel {
                            let slot_idx = self.slot;
                            ui.push_id((bus_salt, slot_idx, "plg_fx"), |ui| {
                                self.plugin_fx_panel(ui, bus, slot_idx, color);
                            });
                        }
                    });
            });

        if let Some(src_idx) = bus
            && let Some(src_id) = self.song.mixer_tracks.get(src_idx).map(|t| t.id)
        {
            if let Some(dst_id) = add_send {
                let _ = self.song.set_send(src_id, dst_id, 75, false);
            }
            if let Some(dst_id) = remove_send {
                self.song.remove_send(src_id, dst_id);
            }
        }
        if let Some(idx) = remove_trk {
            self.song.remove_mixer_track(idx);
            self.clamp_selection();
        }
    }
}

fn rows(ui: &mut Ui, chain: &mut Chain, selected: &mut usize, color: C) {
    let len = chain.slots.len();
    let mut move_to = None;
    let mut remove = None;
    for (i, slot) in chain.slots.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 5.;
            ui.spacing_mut().item_spacing.x = 3.;
            let mut enabled = !slot.bypass;
            if ui
                .checkbox(&mut enabled, "")
                .on_hover_text("Enable this insert")
                .changed()
            {
                slot.bypass = !enabled;
            }
            let name = format!("{:02}  {}", i + 1, slot.effect.display_title());
            let button = if *selected == i {
                accent(&name, color)
            } else {
                Button::new(name)
            };
            if ui
                .add_sized([(ui.available_width() - 122.).max(90.), 24.], button)
                .clicked()
            {
                *selected = i
            }
            if ui
                .add_enabled(i > 0, Button::new("Up"))
                .on_hover_text("Move earlier")
                .clicked()
            {
                move_to = Some((i, i - 1))
            }
            if ui
                .add_enabled(i + 1 < len, Button::new("Down"))
                .on_hover_text("Move later")
                .clicked()
            {
                move_to = Some((i, i + 1))
            }
            if ui.button("×").on_hover_text("Remove insert").clicked() {
                remove = Some(i)
            }
        });
    }
    if let Some((from, to)) = move_to {
        chain.slots.swap(from, to);
        *selected = to;
    } else if let Some(i) = remove {
        chain.slots.remove(i);
        if i < *selected || *selected == chain.slots.len() {
            *selected = selected.saturating_sub(1);
        }
    }
}

fn slider<T: emath::Numeric>(
    ui: &mut Ui,
    name: &str,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    unit: &str,
) {
    ui.horizontal(|ui| {
        ui.add_sized([74., 22.], Label::new(name));
        ui.spacing_mut().slider_width = (ui.available_width() - 78.).max(80.);
        ui.add(Slider::new(value, range).suffix(unit));
    });
}

fn log_slider(
    ui: &mut Ui,
    name: &str,
    value: &mut u16,
    range: std::ops::RangeInclusive<u16>,
    unit: &str,
) {
    ui.horizontal(|ui| {
        ui.add_sized([74., 22.], Label::new(name));
        ui.spacing_mut().slider_width = (ui.available_width() - 78.).max(80.);
        ui.add(Slider::new(value, range).logarithmic(true).suffix(unit));
    });
}

fn freq_to_x(rect: Rect, hz: f32) -> f32 {
    let t = (hz.clamp(20., 20_000.) / 20.).ln() / (20_000f32 / 20.).ln();
    rect.left() + t * rect.width()
}

fn x_to_freq(rect: Rect, x: f32) -> u16 {
    let t = ((x - rect.left()) / rect.width().max(1.)).clamp(0., 1.);
    (20. * (20_000f32 / 20.).powf(t))
        .round()
        .clamp(20., 20_000.) as u16
}

fn db_to_y(rect: Rect, db: f32) -> f32 {
    let t = (db.clamp(-18., 18.) + 18.) / 36.;
    rect.bottom() - t * rect.height()
}

fn y_to_db(rect: Rect, y: f32) -> i8 {
    let t = ((rect.bottom() - y) / rect.height().max(1.)).clamp(0., 1.);
    (t * 36. - 18.).round().clamp(-18., 18.) as i8
}

fn eq_plot(ui: &mut Ui, bands: &mut [EqBand; 7], selected: &mut usize, color: C) {
    let w = ui.available_width().max(240.);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 116.), Sense::click_and_drag());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 4., PANEL);

    // Log-frequency and dB grid lines.
    for hz in [50.0f32, 100., 200., 500., 1000., 2000., 5000., 10_000.] {
        let x = freq_to_x(rect, hz);
        p.vline(x, rect.y_range(), Stroke::new(0.8, GRID));
        let lbl = if hz >= 1000. {
            format!("{}k", (hz / 1000.) as u32)
        } else {
            format!("{}", hz as u32)
        };
        p.text(
            pos2(x + 2., rect.bottom() - 9.),
            Align2::LEFT_CENTER,
            lbl,
            FontId::monospace(8.5),
            DIM,
        );
    }
    for db in [-12.0f32, -6., 0., 6., 12.] {
        let y = db_to_y(rect, db);
        p.hline(
            rect.x_range(),
            y,
            Stroke::new(
                if db == 0. { 1.2 } else { 0.8 },
                if db == 0. {
                    TEXT.gamma_multiply(0.32)
                } else {
                    GRID
                },
            ),
        );
    }

    // Handle node selection and drag directly on the plot.
    if (resp.drag_started() || resp.clicked())
        && let Some(pos) = resp.interact_pointer_pos()
        && let Some((idx, _)) = bands
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let ny = if matches!(b.kind, BandKind::LowCut | BandKind::HighCut) {
                    db_to_y(rect, 0.)
                } else {
                    db_to_y(rect, f32::from(b.gain_db))
                };
                let pt = pos2(freq_to_x(rect, f32::from(b.freq)), ny);
                (i, pt.distance(pos))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
        && resp.hover_pos().is_some()
    {
        *selected = idx;
    }
    let sel = (*selected).min(6);
    if resp.double_clicked() {
        bands[sel].gain_db = 0;
    } else if resp.dragged()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        bands[sel].enabled = true;
        bands[sel].freq = x_to_freq(rect, pos.x);
        if !matches!(bands[sel].kind, BandKind::LowCut | BandKind::HighCut) {
            bands[sel].gain_db = y_to_db(rect, pos.y);
        }
    }

    // Composite frequency response curve.
    let samples = 80usize;
    let zero_y = db_to_y(rect, 0.);
    let mut curve = Vec::with_capacity(samples);
    for i in 0..samples {
        let t = i as f32 / (samples - 1) as f32;
        let hz = 20. * (20_000f32 / 20.).powf(t);
        let db = parametric_eq_response_db(bands, hz);
        curve.push(pos2(rect.left() + t * rect.width(), db_to_y(rect, db)));
    }
    for pair in curve.windows(2) {
        let poly = vec![
            pair[0],
            pair[1],
            pos2(pair[1].x, zero_y),
            pos2(pair[0].x, zero_y),
        ];
        p.add(Shape::convex_polygon(
            poly,
            color.gamma_multiply(0.14),
            Stroke::NONE,
        ));
    }
    p.add(Shape::line(curve, Stroke::new(2., color)));

    // Nodes 1..7.
    for (i, band) in bands.iter().enumerate() {
        let node_color = if !band.enabled {
            DIM
        } else if i == sel {
            TEXT
        } else {
            COLORS[i % 8]
        };
        let ny = if matches!(band.kind, BandKind::LowCut | BandKind::HighCut) {
            zero_y
        } else {
            db_to_y(rect, f32::from(band.gain_db))
        };
        let center = pos2(freq_to_x(rect, f32::from(band.freq)), ny);
        p.circle_filled(center, if i == sel { 7.5 } else { 5.5 }, node_color);
        p.circle_stroke(
            center,
            if i == sel { 7.5 } else { 5.5 },
            Stroke::new(1.5, BG),
        );
        p.text(
            center,
            Align2::CENTER_CENTER,
            format!("{}", i + 1),
            FontId::monospace(8.5),
            BG,
        );
    }
    p.rect_stroke(rect, 4., Stroke::new(1., GRID), StrokeKind::Inside);

    ui.add_space(4.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        ui.spacing_mut().button_padding = vec2(6., 2.);
        for i in 0..7 {
            let label = format!("{}", i + 1);
            let btn = if sel == i {
                accent(&label, color)
            } else {
                Button::new(label)
            };
            if ui.add(btn).clicked() {
                *selected = i;
            }
        }
        ui.separator();
        let b = &mut bands[sel];
        ui.checkbox(&mut b.enabled, "On");
        ComboBox::from_id_salt(("peq_kind", sel))
            .width(86.)
            .selected_text(
                BandKind::ALL
                    .iter()
                    .find(|&&(k, _)| k == b.kind)
                    .map_or("Peak", |&(_, s)| s),
            )
            .show_ui(ui, |ui| {
                for (kind, text) in BandKind::ALL {
                    ui.selectable_value(&mut b.kind, kind, text);
                }
            });
    });
    let b = &mut bands[sel];
    log_slider(ui, "Freq", &mut b.freq, 20..=20_000, " Hz");
    let has_gain = !matches!(b.kind, BandKind::LowCut | BandKind::HighCut);
    ui.add_enabled_ui(has_gain, |ui| {
        slider(ui, "Gain", &mut b.gain_db, -18..=18, " dB");
    });
    ui.horizontal(|ui| {
        ui.add_sized([74., 22.], Label::new("Q"));
        ui.spacing_mut().slider_width = (ui.available_width() - 78.).max(80.);
        ui.add(
            Slider::new(&mut b.q_x10, 5..=100).custom_formatter(|v, _| format!("{:.1}", v * 0.1)),
        );
    });
}

fn parameters(ui: &mut Ui, effect: &mut Effect, eq_band: &mut usize, color: C) {
    match effect {
        Effect::Eq { low, mid, high } => {
            slider(ui, "Low", low, -18..=18, " dB");
            slider(ui, "Mid", mid, -18..=18, " dB");
            slider(ui, "High", high, -18..=18, " dB");
            ui.colored_label(DIM, "Crossovers at 220 Hz and 3.2 kHz");
        }
        Effect::ParametricEq { bands } => {
            eq_plot(ui, bands, eq_band, color);
        }
        Effect::Compressor {
            threshold,
            ratio,
            attack,
            release,
            makeup,
            sidechain,
        } => {
            ui.checkbox(sidechain, "Sidechain input");
            slider(ui, "Threshold", threshold, -60..=0, " dB");
            slider(ui, "Ratio", ratio, 1..=20, ":1");
            slider(ui, "Attack", attack, 1..=100, " ms");
            slider(ui, "Release", release, 10..=1000, " ms");
            slider(ui, "Makeup", makeup, 0..=18, " dB");
        }
        Effect::Saturator {
            drive,
            tone,
            output,
            mix,
        } => {
            slider(ui, "Drive", drive, 0..=100, "%");
            slider(ui, "Tone", tone, -100..=100, "");
            slider(ui, "Output", output, -12..=12, " dB");
            slider(ui, "Wet", mix, 0..=100, "%");
        }
        Effect::Filter {
            mode,
            cutoff,
            resonance,
            drive,
            mix,
        } => {
            ui.horizontal(|ui| {
                ui.add_sized([74., 22.], Label::new("Mode"));
                ComboBox::from_id_salt("insert_filter_mode")
                    .selected_text(
                        FilterMode::ALL
                            .iter()
                            .find(|&&(m, _)| m == *mode)
                            .map_or("Low-pass", |&(_, s)| s),
                    )
                    .show_ui(ui, |ui| {
                        for (m, text) in FilterMode::ALL {
                            ui.selectable_value(mode, m, text);
                        }
                    });
            });
            log_slider(ui, "Cutoff", cutoff, 40..=18_500, " Hz");
            slider(ui, "Resonance", resonance, 0..=90, "%");
            slider(ui, "Drive", drive, 0..=100, "%");
            slider(ui, "Wet", mix, 0..=100, "%");
        }
        Effect::Reverb {
            decay,
            damping,
            mix,
        } => {
            slider(ui, "Decay", decay, 100..=5000, " ms");
            slider(ui, "Damping", damping, 0..=100, "%");
            slider(ui, "Wet", mix, 0..=100, "%");
        }
        Effect::Delay {
            time,
            feedback,
            mix,
            sync,
            steps,
        } => {
            ui.checkbox(sync, "Sync to tempo");
            if *sync {
                slider(ui, "Time", steps, 1..=8, " / 16");
            } else {
                slider(ui, "Time", time, 1..=1500, " ms");
            }
            slider(ui, "Feedback", feedback, 0..=85, "%");
            slider(ui, "Wet", mix, 0..=100, "%");
        }
        Effect::Plugin(_) => {}
    }
}
