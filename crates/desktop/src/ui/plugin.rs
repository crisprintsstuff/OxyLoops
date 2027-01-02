use super::*;
use crate::plugin_host::BindingStatus;
use oxyloops_song::{
    AutomationTarget, PluginKind, PluginSpec,
    plugin::{channel_binding_id, master_insert_binding_id, track_insert_binding_id},
};

impl Studio {
    pub(super) fn plugin_instrument_editor(&mut self, ui: &mut Ui, ch_idx: usize) {
        let ch_id = self.song.channels[ch_idx].id;
        let color = COLORS[self.song.channels[ch_idx].color % 8];
        let binding_id = channel_binding_id(ch_id);
        let status = self.plugin_host.binding_status(binding_id);
        let (worker_alive, _, worker_err) = self.plugin_host.bridge_summary();
        let instruments: Vec<PluginSpec> = self
            .plugin_host
            .catalog
            .iter()
            .filter(|p| p.descriptor.kind == PluginKind::Instrument)
            .map(|p| p.descriptor.to_spec())
            .collect();

        let mut restart = false;
        let mut create_auto: Option<(AutomationTarget, f32)> = None;
        let mut learn_target: Option<AutomationTarget> = None;

        Frame::new()
            .fill(BG)
            .corner_radius(8.)
            .inner_margin(12.)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let ch = &mut self.song.channels[ch_idx];
                let spec = ch.plugin.get_or_insert_with(PluginSpec::default_fm_synth);

                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Out-of-process Plugin Instrument")
                            .strong()
                            .size(16.)
                            .color(color),
                    );
                    let badge_col = match status {
                        BindingStatus::Running => LIME,
                        BindingStatus::Crashed => COLORS[1],
                        BindingStatus::Bypassed => DIM,
                        BindingStatus::Missing => COLORS[4],
                    };
                    Frame::new()
                        .fill(badge_col.gamma_multiply(0.18))
                        .corner_radius(4.)
                        .inner_margin(vec2(6., 2.))
                        .show(ui, |ui| {
                            ui.colored_label(
                                badge_col,
                                format!("{}  |  {}", spec.format.label(), status.label()),
                            );
                        });
                    if (!worker_alive || status == BindingStatus::Crashed)
                        && ui.button("Restart bridge").clicked()
                    {
                        restart = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Plugin settings").clicked() {
                            self.audio_modal = true;
                            self.settings_tab = SettingsTab::Plugins;
                        }
                    });
                });

                if let Some(err) = &worker_err {
                    ui.colored_label(COLORS[1], err);
                }
                ui.add_space(6.);

                ui.horizontal(|ui| {
                    ui.label("Plugin");
                    let cur_name = spec.name.clone();
                    ComboBox::from_id_salt(("plg_inst_sel", ch_id))
                        .width(260.)
                        .selected_text(cur_name)
                        .show_ui(ui, |ui| {
                            for candidate in &instruments {
                                let label =
                                    format!("{} ({})", candidate.name, candidate.format.label());
                                if ui
                                    .selectable_label(spec.plugin_id == candidate.plugin_id, label)
                                    .clicked()
                                {
                                    *spec = candidate.clone();
                                    ch.name = candidate.name.chars().take(28).collect();
                                }
                            }
                        });
                    ui.colored_label(DIM, format!("ID: {}", spec.plugin_id));
                });

                ui.add_space(8.);
                ui.separator();
                ui.add_space(6.);

                if spec.params.is_empty() {
                    ui.colored_label(DIM, "No automatable parameters reported.");
                } else {
                    for p in &mut spec.params {
                        let target = AutomationTarget::ChannelPluginParam {
                            channel_id: ch_id,
                            param_id: p.id,
                        };
                        let norm = p.normalized();
                        ui.horizontal(|ui| {
                            ui.allocate_ui_with_layout(
                                vec2(120., 22.),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.label(&p.name);
                                },
                            );
                            ui.add(Slider::new(&mut p.value, p.min..=p.max));
                            if ui.small_button("+ Auto").clicked() {
                                create_auto = Some((target, norm));
                            }
                            let learning = self.midi_learn_target == Some(target);
                            let btn = if learning {
                                accent("Listening", COLORS[4])
                            } else {
                                Button::new("Learn")
                            };
                            if ui.add(btn).clicked() {
                                learn_target = Some(target);
                            }
                        });
                    }
                }
            });

        if restart {
            self.plugin_host.restart_bridge(&self.song);
            self.status = "Restarted out-of-process plugin bridge".into();
        }
        if let Some(target) = learn_target {
            self.midi_learn_target = if self.midi_learn_target == Some(target) {
                None
            } else {
                Some(target)
            };
        }
        if let Some((target, val)) = create_auto {
            let track = (self.song.playlist_tracks.len().saturating_sub(1)).min(self.channel);
            if let Some(id) = self.song.add_auto_clip(target, track, 0, 64, val) {
                self.selected_auto_clip = Some(id);
                self.status = format!("Created automation clip for {}", target.label(&self.song));
            }
        }
    }

    pub(super) fn plugin_fx_panel(
        &mut self,
        ui: &mut Ui,
        bus: Option<usize>,
        slot_idx: usize,
        color: C,
    ) {
        let binding_id = match bus {
            None => master_insert_binding_id(slot_idx),
            Some(i) => {
                let id = self.song.mixer_tracks.get(i).map_or(0, |t| t.id);
                track_insert_binding_id(id, slot_idx)
            }
        };
        let status = self.plugin_host.binding_status(binding_id);
        let trk_id = bus.and_then(|i| self.song.mixer_tracks.get(i).map(|t| t.id));
        let mut restart = false;
        let mut create_auto: Option<(AutomationTarget, f32)> = None;

        let chain = match bus {
            None => &mut self.song.master_inserts,
            Some(i) => &mut self.song.mixer_tracks[i].inserts,
        };
        let Some(oxyloops_song::effects::Effect::Plugin(spec)) =
            chain.slots.get_mut(slot_idx).map(|s| &mut s.effect)
        else {
            return;
        };

        ui.horizontal_wrapped(|ui| {
            let badge_col = match status {
                BindingStatus::Running => LIME,
                BindingStatus::Crashed => COLORS[1],
                BindingStatus::Bypassed => DIM,
                BindingStatus::Missing => COLORS[4],
            };
            ui.colored_label(
                badge_col,
                format!("{}  |  {}", spec.format.label(), status.label()),
            );
            if status == BindingStatus::Crashed && ui.small_button("Restart bridge").clicked() {
                restart = true;
            }
            ui.colored_label(DIM, &spec.vendor);
        });
        ui.add_space(4.);
        for p in &mut spec.params {
            let norm = p.normalized();
            ui.horizontal(|ui| {
                ui.label(RichText::new(&p.name).color(color).size(12.5));
                ui.add(Slider::new(&mut p.value, p.min..=p.max).show_value(true));
                if let Some(tid) = trk_id
                    && ui.small_button("+ Auto").clicked()
                {
                    create_auto = Some((
                        AutomationTarget::InsertPluginParam {
                            track_id: tid,
                            slot: slot_idx as u8,
                            param_id: p.id,
                        },
                        norm,
                    ));
                }
            });
        }
        if restart {
            self.plugin_host.restart_bridge(&self.song);
            self.status = "Restarted out-of-process plugin bridge".into();
        }
        if let Some((target, val)) = create_auto {
            let track = self.song.playlist_tracks.len().saturating_sub(1);
            if let Some(id) = self.song.add_auto_clip(target, track, 0, 64, val) {
                self.selected_auto_clip = Some(id);
                self.status = format!("Created automation clip for {}", target.label(&self.song));
            }
        }
    }
}
