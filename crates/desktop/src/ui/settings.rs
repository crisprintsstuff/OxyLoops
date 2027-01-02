use super::*;
use crate::audio::{Audio, BUFFER_SIZES};
use crate::plugin_host::{PluginHost, standard_plugin_dirs};
use oxyloops_song::{AutomationTarget, MAX_FADER};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    AudioMidi,
    Plugins,
}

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
        let mut rescan_plugins = false;
        let mut restart_bridge = false;
        let mut add_plugin_dir: Option<std::path::PathBuf> = None;
        let mut remove_plugin_dir: Option<usize> = None;
        let mut set_external_bridge: Option<Option<std::path::PathBuf>> = None;

        Modal::new("audio_settings".into()).show(ctx, |ui| {
            ui.set_min_width(840.);
            ui.set_max_width(860.);
            ui.spacing_mut().item_spacing.y = 4.;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Settings").strong().size(20.).color(LIME));
                ui.add_space(14.);
                ui.selectable_value(
                    &mut self.settings_tab,
                    SettingsTab::AudioMidi,
                    "Audio & MIDI",
                );
                ui.selectable_value(&mut self.settings_tab, SettingsTab::Plugins, "Plugins");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
            ui.colored_label(
                DIM,
                match self.settings_tab {
                    SettingsTab::AudioMidi => {
                        "Device, buffer, and MIDI port preferences stay session-only. CC mappings save with the project."
                    }
                    SettingsTab::Plugins => {
                        "Plugin scan folders and external bridge helper paths stay session-only and never enter project JSON."
                    }
                },
            );
            ui.add_space(4.);

            if self.settings_tab == SettingsTab::Plugins {
                plugins_tab(
                    ui,
                    &self.plugin_host,
                    &mut rescan_plugins,
                    &mut restart_bridge,
                    &mut add_plugin_dir,
                    &mut remove_plugin_dir,
                    &mut set_external_bridge,
                );
                return;
            }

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
        if rescan_plugins {
            self.plugin_host.rescan();
            self.status = format!("Scanned {} plugin(s)", self.plugin_host.catalog.len());
        }
        if restart_bridge {
            self.plugin_host.restart_bridge(&self.song);
            self.status = "Restarted out-of-process plugin bridge".into();
        }
        if let Some(dir) = add_plugin_dir {
            if !self.plugin_host.config.custom_dirs.contains(&dir) {
                self.plugin_host.config.custom_dirs.push(dir);
            }
            self.plugin_host.rescan();
            self.status = format!(
                "Added plugin folder; {} plugin(s) discovered",
                self.plugin_host.catalog.len()
            );
        }
        if let Some(idx) = remove_plugin_dir
            && idx < self.plugin_host.config.custom_dirs.len()
        {
            self.plugin_host.config.custom_dirs.remove(idx);
            self.plugin_host.rescan();
        }
        if let Some(helper) = set_external_bridge {
            self.plugin_host.config.external_bridge = helper;
            self.plugin_host.rescan();
            self.status = if self.plugin_host.config.external_bridge.is_some() {
                "Updated external bridge helper path (session-only)".into()
            } else {
                "Cleared external bridge helper path".into()
            };
        }
        if close {
            self.audio_modal = false;
        }
    }
}

fn display_short_path(path: &std::path::Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from)
        && let Ok(rest) = path.strip_prefix(&home)
    {
        if rest.as_os_str().is_empty() {
            return "~".into();
        }
        return format!("~/{}", rest.display());
    }
    path.display().to_string()
}

fn plugins_tab(
    ui: &mut Ui,
    host: &PluginHost,
    rescan: &mut bool,
    restart: &mut bool,
    add_dir: &mut Option<std::path::PathBuf>,
    remove_dir: &mut Option<usize>,
    set_bridge: &mut Option<Option<std::path::PathBuf>>,
) {
    let (alive, worker_label, worker_err) = host.bridge_summary();
    ui.columns(2, |cols| {
        panel(&mut cols[0], |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Out-of-process bridge").strong().size(15.));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Restart bridge").clicked() {
                        *restart = true;
                    }
                });
            });
            ui.add_space(3.);
            let status_color = if alive { LIME } else { COLORS[4] };
            ui.horizontal(|ui| {
                ui.colored_label(DIM, "Worker status");
                ui.colored_label(
                    status_color,
                    if alive {
                        "Running (OXYP v1)"
                    } else {
                        "Offline / standby"
                    },
                );
            });
            if let Some(label) = worker_label {
                let short = std::path::Path::new(&label)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(label);
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(DIM, "Worker:");
                    ui.monospace(short);
                });
            }
            if let Some(err) = worker_err {
                ui.colored_label(COLORS[1], err);
            }
            ui.add_space(4.);
            ui.colored_label(DIM, "External CLAP bridge helper (session-only)");
            ui.horizontal_wrapped(|ui| {
                let helper_txt = host
                    .config
                    .external_bridge
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "None configured".into());
                ui.monospace(helper_txt);
                if ui.button("Choose helper…").clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_file()
                {
                    *set_bridge = Some(Some(path));
                }
                if host.config.external_bridge.is_some() && ui.button("Clear").clicked() {
                    *set_bridge = Some(None);
                }
            });
            ui.add_space(2.);
            ui.colored_label(
                DIM,
                "Native plugin FFI stays outside the Rust workspace (unsafe_code = \"forbid\").",
            );
        });

        panel(&mut cols[1], |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Scan directories").strong().size(15.));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(accent("Rescan", LIME)).clicked() {
                        *rescan = true;
                    }
                    if ui.button("Add folder…").clicked()
                        && let Some(dir) = rfd::FileDialog::new().pick_folder()
                    {
                        *add_dir = Some(dir);
                    }
                });
            });
            ui.add_space(3.);
            ScrollArea::vertical()
                .id_salt("plugin_dirs_scroll")
                .min_scrolled_height(96.)
                .max_height(120.)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (fmt, path) in standard_plugin_dirs() {
                        ui.horizontal(|ui| {
                            ui.monospace(format!("{:<4}", fmt.label()));
                            ui.colored_label(DIM, display_short_path(&path));
                        });
                    }
                    for (idx, path) in host.config.custom_dirs.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.colored_label(LIME, "USER");
                            ui.label(display_short_path(path));
                            if ui
                                .small_button("×")
                                .on_hover_text("Remove folder")
                                .clicked()
                            {
                                *remove_dir = Some(idx);
                            }
                        });
                    }
                });
        });
    });

    ui.add_space(6.);
    panel(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Discovered plugins").strong().size(15.));
            ui.colored_label(DIM, format!("{} item(s)", host.catalog.len()));
        });
        ui.add_space(4.);
        let desired_h = (40. + host.catalog.len() as f32 * 34.).clamp(144., 240.);
        ui.set_min_height(desired_h);
        ScrollArea::vertical()
            .id_salt("plugin_catalog_scroll")
            .min_scrolled_height(desired_h)
            .max_height(240.)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Grid::new("plugin_catalog_grid")
                    .num_columns(5)
                    .striped(true)
                    .spacing([18., 6.])
                    .show(ui, |ui| {
                        ui.strong("Name");
                        ui.strong("Format");
                        ui.strong("Kind");
                        ui.strong("Vendor");
                        ui.strong("Status");
                        ui.end_row();
                        for entry in &host.catalog {
                            ui.label(&entry.descriptor.name);
                            ui.monospace(entry.descriptor.format.label());
                            ui.label(entry.descriptor.kind.label());
                            ui.colored_label(DIM, &entry.descriptor.vendor);
                            let (status_txt, col) = if entry.builtin {
                                ("Built-in (OXYP)", LIME)
                            } else if entry.bridge_ready {
                                ("Bridge ready", LIME)
                            } else {
                                ("Helper needed", COLORS[4])
                            };
                            ui.colored_label(col, status_txt);
                            ui.end_row();
                        }
                    });
            });
    });
}
