use super::*;
use crate::audio::{Audio, BUFFER_SIZES};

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
        let mut close = false;
        let mut apply = false;
        let mut refresh_devices = false;
        let mut reset_xruns = false;

        Modal::new("audio_settings".into()).show(ctx, |ui| {
            ui.set_min_width(560.);
            ui.set_max_width(600.);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Audio settings").strong().size(20.).color(LIME));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
            ui.colored_label(
                DIM,
                "Device and buffer preferences stay local to this session and are never stored in projects.",
            );
            ui.add_space(10.);

            panel(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("Audio output").strong().size(15.));
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    ui.label("Device");
                    let selected_label = self
                        .audio_config
                        .device
                        .clone()
                        .unwrap_or_else(|| "System default".into());
                    ComboBox::from_id_salt("audio_device")
                        .width(345.)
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
                ui.add_space(8.);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Buffer");
                    for size in BUFFER_SIZES {
                        let label = match size {
                            None => "Auto".to_string(),
                            Some(n) => format!("{n} ({:.1} ms)", f64::from(n) * 1000. / 48_000.),
                        };
                        ui.selectable_value(&mut self.audio_config.buffer_frames, size, label);
                    }
                });
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    if ui.add(accent("Apply device", LIME)).clicked() {
                        apply = true;
                    }
                    if !self.audio_notice.is_empty() {
                        ui.colored_label(COLORS[4], &self.audio_notice);
                    }
                });
            });

            ui.add_space(8.);
            panel(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Live diagnostics").strong().size(15.));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_enabled(stats.connected, Button::new("Reset xruns")).clicked() {
                            reset_xruns = true;
                        }
                    });
                });
                ui.add_space(6.);
                if stats.connected {
                    let rate_khz = stats.sample_rate as f32 / 1000.;
                    Grid::new("audio_diag").num_columns(2).spacing([24., 5.]).show(ui, |ui| {
                        ui.colored_label(DIM, "Active device");
                        ui.label(&stats.device_name);
                        ui.end_row();
                        ui.colored_label(DIM, "Stream format");
                        ui.monospace(format!(
                            "{rate_khz:.1} kHz  /  {} ch  /  {}",
                            stats.channels, stats.buffer_label
                        ));
                        ui.end_row();
                        ui.colored_label(DIM, "DSP callback load");
                        ui.monospace(format!("{:.1}%", stats.cpu_percent));
                        ui.end_row();
                        ui.colored_label(DIM, "Callbacks / xruns");
                        let xrun_color = if stats.xruns > 0 { COLORS[1] } else { TEXT };
                        ui.horizontal(|ui| {
                            ui.monospace(format!("{}  /  ", stats.callbacks));
                            ui.label(
                                RichText::new(stats.xruns.to_string())
                                    .monospace()
                                    .color(xrun_color),
                            );
                        });
                        ui.end_row();
                    });
                    if let Some(warning) = &stats.warning {
                        ui.add_space(4.);
                        ui.colored_label(COLORS[4], warning);
                    }
                } else {
                    ui.colored_label(COLORS[4], "No active audio output stream.");
                }
                ui.add_space(4.);
                ui.colored_label(
                    DIM,
                    "CPU % reports time spent inside the DSP callback, separate from OS/hardware latency.",
                );
            });

            ui.add_space(8.);
            panel(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("Typing keyboard").strong().size(15.));
                ui.add_space(4.);
                ui.checkbox(
                    &mut self.typing_keys,
                    "Play selected instrument with typing keyboard",
                );
                ui.add_space(4.);
                ui.colored_label(
                    DIM,
                    "Piano roll / Bass, Keys & Synth — lower: Z S X D C V G B H N J M   •   upper: Q 2 W 3 E R 5 T 6 Y 7 U",
                );
                ui.colored_label(DIM, "Drums in Step mode — Z X C V B N");
            });
        });

        if refresh_devices {
            self.audio_devices = Audio::list_devices();
            self.audio_notice = format!("Found {} output device(s)", self.audio_devices.len());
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
