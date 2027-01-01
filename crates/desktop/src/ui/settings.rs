use super::*;
use crate::audio::{Audio, BUFFER_SIZES};
use oxyloops_song::{AutomationTarget, MAX_FADER};

impl Studio {
    pub(super) fn audio_settings_modal(&mut self, ctx: &Context) {
        if !self.audio_modal {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.audio_modal = false;
            return;
        }
        let stats = self.audio.stats();
        let in_peak = self.audio.input_peak();
        let mut close = false;
        let mut apply = false;
        let mut refresh_devices = false;
        let mut reset_xruns = false;
        let mut refresh_midi = false;
        let mut apply_midi_in = false;
        let mut apply_midi_out = false;
        let mut remove_map: Option<usize> = None;

        Modal::new("audio_settings".into()).show(ctx, |ui| {
            ui.set_min_width(840.);
            ui.set_max_width(860.);
            ui.spacing_mut().item_spacing.y = 4.;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Audio & MIDI settings")
                        .strong()
                        .size(20.)
                        .color(LIME),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
            ui.colored_label(
                DIM,
                "Device, buffer, and MIDI port preferences stay session-only. CC mappings save with the project.",
            );
            ui.add_space(4.);

            ui.columns(2, |cols| {
                // Left column: Audio output, Audio input, Live diagnostics.
                cols[0].spacing_mut().item_spacing.y = 4.;
                panel(&mut cols[0], |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new("Audio output").strong().size(15.));
                    ui.add_space(3.);
                    ui.horizontal(|ui| {
                        ui.label("Device");
                        let selected_label = self
                            .audio_config
                            .device
                            .clone()
                            .unwrap_or_else(|| "System default".into());
                        ComboBox::from_id_salt("audio_device")
                            .width(245.)
                            .selected_text(selected_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.audio_config.device,
                                    None,
                                    "System default",
                                );
                                for info in &self.audio_devices {
                                    let label = if info.is_default {
                                        format!("{} (default)", info.name)
                                    } else {
                                        info.name.clone()
                                    };
                                    ui.selectable_value(
                                        &mut self.audio_config.device,
                                        Some(info.name.clone()),
                                        label,
                                    );
                                }
                            });
                        if ui.button("Refresh").clicked() {
                            refresh_devices = true;
                        }
                    });
                    ui.add_space(4.);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Buffer");
                        for size in BUFFER_SIZES {
                            let label = match size {
                                None => "Auto".to_string(),
                                Some(n) => {
                                    format!("{n} ({:.1} ms)", f64::from(n) * 1000. / 48_000.)
                                }
                            };
                            ui.selectable_value(&mut self.audio_config.buffer_frames, size, label);
                        }
                    });
                    ui.add_space(4.);
                    ui.horizontal(|ui| {
                        if ui.add(accent("Apply device", LIME)).clicked() {
                            apply = true;
                        }
                        if !self.audio_notice.is_empty() {
                            ui.colored_label(COLORS[4], &self.audio_notice);
                        }
                    });
                });

                cols[0].add_space(6.);
                panel(&mut cols[0], |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new("Audio input (recording)").strong().size(15.));
                    ui.add_space(3.);
                    ui.horizontal(|ui| {
                        ui.label("Input");
                        let selected_in = self
                            .audio_config
                            .input_device
                            .clone()
                            .unwrap_or_else(|| "System default".into());
                        ComboBox::from_id_salt("audio_input_device")
                            .width(245.)
                            .selected_text(selected_in)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.audio_config.input_device,
                                    None,
                                    "System default",
                                );
                                for info in &self.input_devices {
                                    let label = if info.is_default {
                                        format!("{} (default)", info.name)
                                    } else {
                                        info.name.clone()
                                    };
                                    ui.selectable_value(
                                        &mut self.audio_config.input_device,
                                        Some(info.name.clone()),
                                        label,
                                    );
                                }
                            });
                        ui.push_id("in_refresh", |ui| {
                            if ui.button("Refresh").clicked() {
                                refresh_devices = true;
                            }
                        });
                    });
                    ui.add_space(4.);
                    ui.horizontal(|ui| {
                        ui.colored_label(DIM, "Input level");
                        let (mr, _) = ui.allocate_exact_size(vec2(145., 10.), Sense::hover());
                        ui.painter().rect_filled(mr, 3., BG);
                        let fill_w = mr.width() * in_peak.clamp(0., 1.);
                        if fill_w > 0. {
                            let bar = Rect::from_min_size(mr.min, vec2(fill_w, mr.height()));
                            let col = if in_peak > 0.92 { COLORS[1] } else { LIME };
                            ui.painter().rect_filled(bar, 3., col);
                        }
                        if self.audio.is_recording_audio() {
                            ui.colored_label(C::from_rgb(240, 88, 88), "Recording");
                        } else {
                            ui.colored_label(DIM, "Rec (Audio) + Play");
                        }
                    });
                });

                cols[0].add_space(6.);
                panel(&mut cols[0], |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Live diagnostics").strong().size(15.));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_enabled(stats.connected, Button::new("Reset xruns"))
                                .clicked()
                            {
                                reset_xruns = true;
                            }
                        });
                    });
                    ui.add_space(3.);
                    if stats.connected {
                        let rate_khz = stats.sample_rate as f32 / 1000.;
                        Grid::new("audio_diag")
                            .num_columns(2)
                            .spacing([18., 3.])
                            .show(ui, |ui| {
                                ui.colored_label(DIM, "Active device");
                                ui.label(&stats.device_name);
                                ui.end_row();
                                ui.colored_label(DIM, "Stream format");
                                ui.monospace(format!(
                                    "{rate_khz:.1} kHz / {} ch / {}",
                                    stats.channels, stats.buffer_label
                                ));
                                ui.end_row();
                                ui.colored_label(DIM, "DSP callback load");
                                ui.monospace(format!("{:.1}%", stats.cpu_percent));
                                ui.end_row();
                                ui.colored_label(DIM, "Callbacks / xruns");
                                let xrun_color = if stats.xruns > 0 { COLORS[1] } else { TEXT };
                                ui.horizontal(|ui| {
                                    ui.monospace(format!("{} / ", stats.callbacks));
                                    ui.label(
                                        RichText::new(stats.xruns.to_string())
                                            .monospace()
                                            .color(xrun_color),
                                    );
                                });
                                ui.end_row();
                            });
                        if let Some(warning) = &stats.warning {
                            ui.add_space(3.);
                            ui.colored_label(COLORS[4], warning);
                        }
                    } else {
                        ui.colored_label(COLORS[4], "No active audio output stream.");
                    }
                    ui.add_space(2.);
                    ui.colored_label(
                        DIM,
                        "CPU % reports DSP callback time, separate from OS/hardware latency.",
                    );
                });

                // Right column: MIDI I/O & CC learn, Typing keyboard.
                cols[1].spacing_mut().item_spacing.y = 4.;
                panel(&mut cols[1], |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("MIDI I/O & CC learn").strong().size(15.));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Refresh MIDI").clicked() {
                                refresh_midi = true;
                            }
                        });
                    });
                    ui.add_space(3.);
                    ui.horizontal(|ui| {
                        ui.add_sized([48., 22.], Label::new("Input"));
                        let in_label = self
                            .midi_config
                            .input_port
                            .clone()
                            .unwrap_or_else(|| "None".into());
                        ComboBox::from_id_salt("midi_in_port")
                            .width(260.)
                            .selected_text(in_label)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(&mut self.midi_config.input_port, None, "None")
                                    .clicked()
                                {
                                    apply_midi_in = true;
                                }
                                for name in &self.midi_inputs {
                                    if ui
                                        .selectable_value(
                                            &mut self.midi_config.input_port,
                                            Some(name.clone()),
                                            name,
                                        )
                                        .clicked()
                                    {
                                        apply_midi_in = true;
                                    }
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.add_sized([48., 22.], Label::new("Output"));
                        let out_label = self
                            .midi_config
                            .output_port
                            .clone()
                            .unwrap_or_else(|| "None".into());
                        ComboBox::from_id_salt("midi_out_port")
                            .width(260.)
                            .selected_text(out_label)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(
                                        &mut self.midi_config.output_port,
                                        None,
                                        "None",
                                    )
                                    .clicked()
                                {
                                    apply_midi_out = true;
                                }
                                for name in &self.midi_outputs {
                                    if ui
                                        .selectable_value(
                                            &mut self.midi_config.output_port,
                                            Some(name.clone()),
                                            name,
                                        )
                                        .clicked()
                                    {
                                        apply_midi_out = true;
                                    }
                                }
                            });
                    });
                    ui.add_space(3.);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Channel");
                        let ch_label = self
                            .midi_config
                            .input_channel
                            .map_or_else(|| "Omni".into(), |c| format!("Ch {}", c + 1));
                        ComboBox::from_id_salt("midi_ch")
                            .width(78.)
                            .selected_text(ch_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.midi_config.input_channel,
                                    None,
                                    "Omni",
                                );
                                for ch in 0..16u8 {
                                    ui.selectable_value(
                                        &mut self.midi_config.input_channel,
                                        Some(ch),
                                        format!("Ch {}", ch + 1),
                                    );
                                }
                            });
                        ui.checkbox(&mut self.midi_config.midi_thru, "Thru");
                        ui.checkbox(&mut self.midi_config.quantize_record, "Quantize rec");
                    });
                    ui.add_space(3.);
                    ui.horizontal_wrapped(|ui| {
                        ui.menu_button("+ Learn CC", |ui| {
                            if ui.button("Master Vol").clicked() {
                                self.midi_learn_target = Some(AutomationTarget::MasterLevel);
                                self.midi_notice = "Move a MIDI CC knob…".into();
                                ui.close_menu();
                            }
                            if let Some(ch) = self.song.channels.get(self.channel) {
                                if ui.button(format!("{} Vol", ch.name)).clicked() {
                                    self.midi_learn_target =
                                        Some(AutomationTarget::ChannelLevel { channel_id: ch.id });
                                    self.midi_notice = "Move a MIDI CC knob…".into();
                                    ui.close_menu();
                                }
                                if ch.generator == Generator::Synth
                                    && ui.button(format!("{} Cutoff", ch.name)).clicked()
                                {
                                    self.midi_learn_target =
                                        Some(AutomationTarget::SynthCutoff { channel_id: ch.id });
                                    self.midi_notice = "Move a MIDI CC knob…".into();
                                    ui.close_menu();
                                }
                            }
                            if let Some(trk) = self.song.mixer_tracks.first()
                                && ui.button(format!("Mixer 1 ({}) Vol", trk.name)).clicked()
                            {
                                self.midi_learn_target =
                                    Some(AutomationTarget::TrackLevel { track_id: trk.id });
                                self.midi_notice = "Move a MIDI CC knob…".into();
                                ui.close_menu();
                            }
                        });
                        if let Some(target) = self.midi_learn_target {
                            ui.colored_label(
                                LIME,
                                format!("Listening for {}…", target.label(&self.song)),
                            );
                            if ui.small_button("Cancel").clicked() {
                                self.midi_learn_target = None;
                                self.midi_notice.clear();
                            }
                        } else if !self.midi_notice.is_empty() {
                            ui.colored_label(COLORS[4], &self.midi_notice);
                        }
                    });
                    ui.add_space(3.);
                    ui.separator();
                    if self.song.midi_mappings.is_empty() {
                        ui.colored_label(
                            DIM,
                            format!("No CC mappings yet. (Fader scale 0–{MAX_FADER})"),
                        );
                    } else {
                        ScrollArea::vertical()
                            .id_salt("midi_cc_scroll")
                            .max_height(150.)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (idx, map) in self.song.midi_mappings.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        let ch_txt = map.midi_channel.map_or_else(
                                            || "Omni".into(),
                                            |c| format!("Ch {}", c + 1),
                                        );
                                        ui.monospace(format!("CC {:>3} ({ch_txt})", map.cc));
                                        ui.colored_label(DIM, "->");
                                        ui.label(map.target.label(&self.song));
                                        if ui.small_button("×").clicked() {
                                            remove_map = Some(idx);
                                        }
                                    });
                                }
                            });
                    }
                });

                cols[1].add_space(6.);
                panel(&mut cols[1], |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new("Typing keyboard").strong().size(15.));
                    ui.add_space(3.);
                    ui.checkbox(
                        &mut self.typing_keys,
                        "Play selected instrument with typing keyboard",
                    );
                    ui.colored_label(
                        DIM,
                        "Lower: Z S X D C V G B H N J M",
                    );
                    ui.colored_label(
                        DIM,
                        "Upper: Q 2 W 3 E R 5 T 6 Y 7 U",
                    );
                    ui.colored_label(DIM, "Drums (Step mode): Z X C V B N");
                });
            });
        });

        if refresh_devices {
            self.audio_devices = Audio::list_devices();
            self.input_devices = Audio::list_input_devices();
            self.audio_notice = format!(
                "Found {} output / {} input device(s)",
                self.audio_devices.len(),
                self.input_devices.len()
            );
        }
        if refresh_midi {
            self.midi_inputs = self.midi.list_inputs();
            self.midi_outputs = self.midi.list_outputs();
            self.midi_notice = format!(
                "Found {} MIDI in / {} out port(s)",
                self.midi_inputs.len(),
                self.midi_outputs.len()
            );
        }
        if apply_midi_in {
            match self
                .midi
                .connect_input(self.midi_config.input_port.as_deref(), ctx.clone())
            {
                Ok(Some(name)) => self.midi_notice = format!("Connected input: {name}"),
                Ok(None) => self.midi_notice = "MIDI input disconnected".into(),
                Err(err) => self.midi_notice = format!("MIDI error: {err}"),
            }
        }
        if apply_midi_out {
            match self
                .midi
                .connect_output(self.midi_config.output_port.as_deref())
            {
                Ok(Some(name)) => self.midi_notice = format!("Connected output: {name}"),
                Ok(None) => self.midi_notice = "MIDI output disconnected".into(),
                Err(err) => self.midi_notice = format!("MIDI error: {err}"),
            }
        }
        if let Some(idx) = remove_map
            && idx < self.song.midi_mappings.len()
        {
            self.song.midi_mappings.remove(idx);
        }
        if reset_xruns {
            self.audio.reset_xruns();
        }
        if apply {
            let mode = self.pattern_mode.then_some(self.pattern);
            match self
                .audio
                .reconnect(self.audio_config.clone(), &self.song, mode)
            {
                Ok(()) => {
                    let s = self.audio.stats();
                    self.audio_notice =
                        format!("Connected to {} ({})", s.device_name, s.buffer_label);
                }
                Err(err) => {
                    self.audio_notice = format!("Audio error: {err}");
                }
            }
        }
        if close {
            self.audio_modal = false;
        }
    }
}
