use super::*;
use oxyloops_song::Sample;

impl Studio {
    pub(super) fn browser(&mut self, ui: &mut Ui) {
        let lib = &mut self.library;
        let mut play = lib.poll() && lib.auto;
        if lib.busy() {
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        }
        let stopped = !self.audio.status().0;
        ui.horizontal(|ui| {
            ui.heading("Sample library");
            if ui.add(accent("Choose folder…", LIME)).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                lib.browse(path);
            }
            if let Some(root) = lib.root.clone() {
                if ui.button("Refresh").clicked() {
                    lib.browse(root.clone());
                }
                ui.add(Label::new(RichText::new(root.to_string_lossy()).color(DIM)).truncate());
            }
        });
        ui.add_space(9.);
        if lib.root.is_none() {
            Frame::new().fill(BG).corner_radius(7.).show(ui, |ui| {
                ui.set_min_size(vec2(ui.available_width(), 310.));
                ui.vertical_centered(|ui| {
                    ui.add_space(107.);
                    ui.label(
                        RichText::new("Drop a folder of WAV files here")
                            .size(21.)
                            .color(LIME),
                    );
                    ui.label(
                        "Search subfolders, preview recordings and load one onto any instrument.",
                    );
                    ui.colored_label(DIM, "Local files only   /   Up to 10 seconds per sample");
                });
            });
            return;
        }
        let mut load = false;
        let mut add_new = false;
        let mut stop = false;
        let ch_idx = self.channel.min(self.song.channels.len().saturating_sub(1));
        ui.columns(2, |columns| {
            if file_list(&mut columns[0], lib) {
                if stopped {
                    self.audio.stop();
                }
                play = false;
            }
            let ui = &mut columns[1];
            ui.add_space(2.);
            ui.horizontal(|ui| {
                ui.label("Destination");
                ComboBox::from_id_salt("destination")
                    .selected_text(&self.song.channels[ch_idx].name)
                    .show_ui(ui, |ui| {
                        for (id, ch) in self.song.channels.iter().enumerate() {
                            ui.selectable_value(&mut self.channel, id, &ch.name);
                        }
                    });
                ui.checkbox(&mut lib.auto, "Auto-preview");
            });
            ui.add_space(16.);
            if let Some(msg) = &lib.error {
                ui.colored_label(COLORS[1], msg);
            } else if let Some(sample) = &lib.sample {
                let target = &self.song.channels[ch_idx];
                let color = COLORS[target.color % 8];
                ui.add(Label::new(RichText::new(&sample.name).size(20.).color(color)).truncate());
                let duration = sample.frames() as f32 / sample.rate as f32;
                let mode = if sample.channels == 1 {
                    "Mono"
                } else {
                    "Stereo"
                };
                let summary = format!(
                    "{duration:.3} s     /     {} Hz     /     {mode}",
                    sample.rate
                );
                ui.colored_label(DIM, summary);
                ui.add_space(12.);
                let phase = self.audio.preview_phase();
                if phase.is_some() {
                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                }
                overview(ui, sample, color, phase);
                ui.add_space(14.);
                ui.horizontal_wrapped(|ui| {
                    play |= ui
                        .add_enabled(stopped && self.audio.connected(), Button::new("Preview"))
                        .clicked();
                    stop = ui
                        .add_enabled(phase.is_some(), Button::new("Stop"))
                        .clicked();
                    load = ui
                        .add(accent(&format!("Load into {}", target.name), color))
                        .clicked();
                    add_new = ui
                        .add_enabled(
                            self.song.channels.len() < oxyloops_song::MAX_CHANNELS,
                            Button::new("New channel"),
                        )
                        .clicked();
                });
                if !stopped {
                    ui.colored_label(DIM, "Stop song playback to preview files.");
                }
                if let Some(old) = &target.sample {
                    ui.add(Label::new(format!("Replaces {}", old.name)).truncate());
                }
                ui.add_space(12.);
                let info = "Load keeps the pattern and effects. Saves include the full WAV.";
                ui.colored_label(DIM, info);
            } else {
                ui.colored_label(
                    DIM,
                    if lib.busy() {
                        "Reading library…"
                    } else {
                        "Choose a WAV from the list."
                    },
                );
            }
        });
        if stop {
            self.audio.stop();
        }
        if let Some(sample) = &lib.sample {
            if add_new {
                self.audio.stop();
                if let Some(idx) = self.song.add_sample_channel(sample.clone()) {
                    self.channel = idx;
                    self.view = View::Sampler;
                    self.status = format!("Added sampler channel {}", self.song.channels[idx].name);
                }
            } else if load {
                self.audio.stop();
                let dest = self.channel.min(self.song.channels.len().saturating_sub(1));
                self.song.channels[dest].sample = Some(sample.clone());
                self.view = View::Sampler;
                self.status = format!(
                    "Loaded {} into {}",
                    sample.name, self.song.channels[dest].name
                );
            } else if play && stopped && !stop {
                self.audio.audition_sample(sample.clone());
                ui.ctx().request_repaint();
            }
        }
    }
}
fn overview(ui: &mut Ui, sample: &Sample, color: C, phase: Option<f32>) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 195.), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 7., BG);
    let r = r.shrink(10.);
    let peaks = sample.overview();
    let width = r.width() as usize;
    let mid = r.center().y;
    p.hline(r.x_range(), mid, Stroke::new(1., GRID));
    for i in 0..width {
        let slice = &peaks[i * peaks.len() / width..((i + 1) * peaks.len()).div_ceil(width)];
        let (lo, hi) = slice
            .iter()
            .fold((0f32, 0f32), |(lo, hi), v| (lo.min(v[0]), hi.max(v[1])));
        p.vline(
            r.left() + i as f32,
            mid - hi * 85. ..=mid - lo * 85. + 1.,
            Stroke::new(1., color),
        );
    }
    if let Some(t) = phase {
        p.vline(r.left() + t * r.width(), r.y_range(), Stroke::new(2., TEXT));
    }
}

fn file_list(ui: &mut Ui, lib: &mut crate::library::Library) -> bool {
    let mut cancel = false;

    ui.horizontal(|ui| {
        let search = ui.add(
            TextEdit::singleline(&mut lib.query)
                .desired_width(ui.available_width() - 154.)
                .hint_text("Search filename or folder"),
        );
        let clear = ui.button("Clear").clicked();
        if clear {
            lib.query.clear();
        }
        let star = ui.toggle_value(&mut lib.starred, "Favorites");
        if search.changed() || clear || star.changed() {
            lib.filter();
        }
    });
    let matches = lib.matches();
    if lib
        .selected
        .is_some_and(|id| matches.binary_search(&id).is_err())
    {
        lib.clear_selection();
        cancel = true;
    }
    if lib.selected.is_none()
        && let Some(id) = matches.first()
    {
        lib.select(*id);
    }
    ui.horizontal(|ui| {
        ui.colored_label(
            DIM,
            format!("{} of {} WAV files", matches.len(), lib.index.files.len()),
        );
        if lib.index.truncated {
            ui.colored_label(COLORS[4], "Scan limit reached");
        }
        if lib.index.skipped > 0 {
            ui.colored_label(COLORS[4], format!("{} skipped", lib.index.skipped));
        }
    });
    if matches.is_empty() && !lib.busy() {
        ui.colored_label(DIM, "No matching WAV files.");
    }
    let mut pick = None;
    let mut scroll = None;
    if !ui.ctx().wants_keyboard_input() && !matches.is_empty() {
        let direction = ui.input(|i| {
            i.key_pressed(Key::ArrowDown) as isize - i.key_pressed(Key::ArrowUp) as isize
        });
        if direction != 0 {
            let pos = matches
                .iter()
                .position(|&id| Some(id) == lib.selected)
                .map_or(0, |pos| {
                    pos.saturating_add_signed(direction).min(matches.len() - 1)
                });
            pick = Some(matches[pos]);
            scroll = Some(pos as f32 * 49.);
        }
    }
    let mut list = ScrollArea::vertical()
        .id_salt("files")
        .max_height(451.)
        .auto_shrink([false, false]);
    if let Some(y) = scroll {
        list = list.vertical_scroll_offset((y - 180.).max(0.));
    }
    list.show_rows(ui, 44., matches.len(), |ui, range| {
        for row in range {
            let i = matches[row];
            let entry = &lib.index.files[i];
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::hover());
            let selected = lib.selected == Some(i);
            let hit = tile(
                ui,
                r.with_max_x(r.right() - 48.),
                ("wav", i),
                if selected {
                    C::from_rgb(52, 67, 47)
                } else {
                    BG
                },
            );
            if hit.clicked() {
                pick = Some(i)
            }
            let p = ui
                .painter()
                .with_clip_rect(hit.rect.intersect(ui.clip_rect()));
            p.text(
                r.min + vec2(12., 13.),
                Align2::LEFT_CENTER,
                &entry.name,
                FontId::proportional(15.),
                if selected { LIME } else { TEXT },
            );
            p.text(
                r.min + vec2(12., 31.),
                Align2::LEFT_CENTER,
                if entry.folder.is_empty() {
                    "Root folder"
                } else {
                    &entry.folder
                },
                FontId::proportional(12.),
                DIM,
            );
            let star = r.with_min_x(r.right() - 43.);
            let fav = lib.favorites.contains(&entry.path);
            if tile(ui, star, ("favorite", i), GRID)
                .on_hover_text("Toggle session favorite")
                .clicked()
            {
                if fav {
                    lib.favorites.remove(&entry.path);
                } else {
                    lib.favorites.insert(entry.path.clone());
                }
                if lib.starred {
                    lib.filter();
                }
            }
            label(
                ui,
                star,
                if fav { "★" } else { "☆" },
                if fav { COLORS[4] } else { DIM },
                18.,
            );
        }
    });
    if let Some(i) = pick {
        cancel = true;
        lib.select(i);
    }

    cancel
}
