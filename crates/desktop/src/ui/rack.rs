use super::*;
use oxyloops_song::{
    MASTER_METER,
    effects::{Chain, Effect, Insert, MAX_SLOTS},
};

impl Studio {
    pub(super) fn rack(&mut self, ui: &mut Ui, height: f32) {
        let bus = self.bus;
        let master = bus.is_none();
        let (color, title, chain) = match bus {
            None => (LIME, "Master".to_string(), &mut self.song.master_inserts),
            Some(i) => {
                let idx = i.min(self.song.channels.len().saturating_sub(1));
                let ch = &mut self.song.channels[idx];
                (COLORS[ch.color % 8], ch.name.clone(), &mut ch.inserts)
            }
        };
        let bus_salt = bus.unwrap_or(MASTER_METER);
        Frame::new()
            .fill(BG)
            .corner_radius(7.)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(height - 24.);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(18.).strong().color(color));
                    ui.label(" /  Inserts");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.toggle_value(&mut chain.bypass, "Bypass all");
                    });
                });
                ui.add_space(7.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    ui.spacing_mut().button_padding.x = 7.;
                    for effect in Effect::DEFAULTS {
                        if ui
                            .add_enabled(
                                chain.slots.len() < MAX_SLOTS,
                                Button::new(format!("+ {}", effect.title())),
                            )
                            .clicked()
                        {
                            self.slot = chain.slots.len();
                            chain.slots.push(Insert {
                                bypass: false,
                                effect,
                            });
                        }
                    }
                });
                ui.add_space(8.);
                if chain.slots.is_empty() {
                    ui.colored_label(
                        DIM,
                        "Choose an effect above. Audio flows from the first insert to the last.",
                    );
                    ui.add_space(10.);
                    ui.colored_label(
                        DIM,
                        if master {
                            "Master inserts process the full mix before limiting."
                        } else {
                            "Channel inserts process the instrument before level, automation and pan."
                        },
                    );
                    return;
                }
                self.slot = self.slot.min(chain.slots.len() - 1);
                let list_height = (height - 365.).max(120.);
                ScrollArea::vertical()
                    .id_salt(("fx", bus_salt))
                    .auto_shrink([false, true])
                    .max_height(list_height)
                    .show(ui, |ui| {
                        rows(ui, chain, &mut self.slot, color);
                    });
                ui.add_space(6.);
                if let Some(slot) = chain.slots.get_mut(self.slot) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(slot.effect.title()).color(color).size(16.));
                        if slot.bypass || chain.bypass {
                            ui.colored_label(DIM, "Bypassed");
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Reset").clicked() {
                                slot.effect = Effect::DEFAULTS
                                    .into_iter()
                                    .find(|e| e.title() == slot.effect.title())
                                    .unwrap();
                            }
                        });
                    });
                    ui.push_id((bus_salt, self.slot), |ui| parameters(ui, &mut slot.effect));
                }
            });
    }
}

fn rows(ui: &mut Ui, chain: &mut Chain, selected: &mut usize, color: C) {
    let len = chain.slots.len();
    let mut move_to = None;
    let mut remove = None;
    for (i, slot) in chain.slots.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 6.;
            ui.spacing_mut().item_spacing.x = 4.;
            let mut enabled = !slot.bypass;
            if ui
                .checkbox(&mut enabled, "")
                .on_hover_text("Enable this insert")
                .changed()
            {
                slot.bypass = !enabled;
            }
            let name = format!("{:02}   {}", i + 1, slot.effect.title());
            let button = if *selected == i {
                accent(&name, color)
            } else {
                Button::new(name)
            };
            if ui
                .add_sized([ui.available_width() - 132., 28.], button)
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
        ui.add_sized([81., 25.], Label::new(name));
        ui.spacing_mut().slider_width = ui.available_width().min(247.) - 86.;
        ui.add(Slider::new(value, range).suffix(unit));
    });
}
fn parameters(ui: &mut Ui, effect: &mut Effect) {
    match effect {
        Effect::Eq { low, mid, high } => {
            slider(ui, "Low", low, -18..=18, " dB");
            slider(ui, "Mid", mid, -18..=18, " dB");
            slider(ui, "High", high, -18..=18, " dB");
            ui.colored_label(DIM, "Crossovers at 220 Hz and 3.2 kHz");
        }
        Effect::Compressor {
            threshold,
            ratio,
            attack,
            release,
            makeup,
        } => {
            slider(ui, "Threshold", threshold, -60..=0, " dB");
            slider(ui, "Ratio", ratio, 1..=20, ":1");
            slider(ui, "Attack", attack, 1..=100, " ms");
            slider(ui, "Release", release, 10..=1000, " ms");
            slider(ui, "Makeup", makeup, 0..=18, " dB");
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
    }
}
