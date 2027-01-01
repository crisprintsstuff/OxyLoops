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
    pub(super) fn browser_sidebar(&mut self, ui: &mut Ui) {
        let panel_w = ui.available_width();
        let lib = &mut self.library;
        let mut play = lib.poll() && lib.auto;
        if lib.busy() {
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        }
        let stopped = !self.audio.status().0;
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Browser").strong().size(16.));
            if ui.button("Folder…").clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                lib.browse(path);
            }
            if let Some(root) = lib.root.clone()
                && ui
                    .button("Reload")
                    .on_hover_text("Refresh folder")
                    .clicked()
            {
                lib.browse(root);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("×")
                    .on_hover_text("Close browser sidebar (F8)")
                    .clicked()
                {
                    close = true;
                }
            });
        });
        if close {
            self.browser_open = false;
            return;
        }
        ui.add_space(4.);
        let Some(root) = lib.root.clone() else {
            Frame::new()
                .fill(BG)
                .corner_radius(7.)
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.add_space(28.);
                        ui.label(RichText::new("No folder selected").color(LIME).strong());
                        ui.add_space(4.);
                        ui.colored_label(
                            DIM,
                            "Choose a WAV folder or drop one here to browse while arranging.",
                        );
                        ui.add_space(8.);
                        ui.colored_label(DIM, "Local files only  •  Session only");
                        ui.add_space(24.);
                    });
                });
            return;
        };
        ui.add(Label::new(RichText::new(root.to_string_lossy()).size(11.).color(DIM)).truncate());
        ui.horizontal(|ui| {
            let search = ui.add(
                TextEdit::singleline(&mut lib.query)
                    .desired_width((panel_w - 78.).max(80.))
                    .hint_text("Search WAVs"),
            );
            let clear = ui.button("Clear").clicked();
            if clear {
                lib.query.clear();
            }
            if search.changed() || clear {
                lib.filter();
            }
        });
        ui.horizontal(|ui| {
            let star = ui.toggle_value(&mut lib.starred, "Fav");
            ui.checkbox(&mut lib.auto, "Auto");
            if star.changed() {
                lib.filter();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let matches = lib.matches();
                ui.colored_label(
                    DIM,
                    RichText::new(format!("{}/{}", matches.len(), lib.index.files.len())).size(11.),
                );
            });
        });
        if lib.index.truncated {
            ui.colored_label(COLORS[4], RichText::new("Scan limit reached").size(11.));
        }
        if lib.index.skipped > 0 {
            ui.colored_label(
                COLORS[4],
                RichText::new(format!("{} skipped", lib.index.skipped)).size(11.),
            );
        }

        let matches = lib.matches();
        if lib
            .selected
            .is_some_and(|id| matches.binary_search(&id).is_err())
        {
            lib.clear_selection();
            if stopped {
                self.audio.stop();
            }
            play = false;
        }
        if lib.selected.is_none()
            && let Some(id) = matches.first()
        {
            lib.select(*id);
        }

        ui.add_space(4.);
        let footer_reserve = if lib.sample.is_some() || lib.error.is_some() {
            174.
        } else {
            28.
        };
        let list_h = (ui.available_height() - footer_reserve).max(120.);
        let mut pick = None;
        let mut load = false;
        let mut add_new = false;
        let mut stop = false;
        if matches.is_empty() && !lib.busy() {
            ui.colored_label(DIM, "No matching WAV files.");
        }
        ScrollArea::vertical()
            .id_salt("sidebar_files")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show_rows(ui, 34., matches.len(), |ui, range| {
                for row in range {
                    let i = matches[row];
                    let entry = &lib.index.files[i];
                    let (r, _) = ui.allocate_exact_size(
                        vec2((ui.available_width() - 4.).max(140.), 34.),
                        Sense::hover(),
                    );
                    let selected = lib.selected == Some(i);
                    let hit = tile(
                        ui,
                        r.with_max_x(r.right() - 30.),
                        ("sbwav", i),
                        if selected {
                            C::from_rgb(52, 67, 47)
                        } else {
                            BG
                        },
                    );
                    if hit.clicked() {
                        pick = Some(i);
                    }
                    if hit.double_clicked() {
                        pick = Some(i);
                        load = true;
                    }
                    let p = ui
                        .painter()
                        .with_clip_rect(hit.rect.intersect(ui.clip_rect()));
                    p.text(
                        r.min + vec2(8., 11.),
                        Align2::LEFT_CENTER,
                        &entry.name,
                        FontId::proportional(13.),
                        if selected { LIME } else { TEXT },
                    );
                    p.text(
                        r.min + vec2(8., 25.),
                        Align2::LEFT_CENTER,
                        if entry.folder.is_empty() {
                            "Root"
                        } else {
                            &entry.folder
                        },
                        FontId::proportional(10.5),
                        DIM,
                    );
                    let star_r = r.with_min_x(r.right() - 27.);
                    let fav = lib.favorites.contains(&entry.path);
                    if tile(ui, star_r, ("sbfav", i), GRID)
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
                    paint_star(
                        ui.painter(),
                        star_r.center(),
                        6.5,
                        fav,
                        if fav { COLORS[4] } else { DIM },
                    );
                }
            });

        if let Some(i) = pick {
            if stopped {
                self.audio.stop();
            }
            play = false;
            lib.select(i);
        }

        ui.separator();
        let ch_idx = self.channel.min(self.song.channels.len().saturating_sub(1));
        if let Some(msg) = &lib.error {
            ui.colored_label(COLORS[1], msg);
        } else if let Some(sample) = &lib.sample {
            let target = &self.song.channels[ch_idx];
            let color = COLORS[target.color % 8];
            ui.add(
                Label::new(RichText::new(&sample.name).size(13.).strong().color(color)).truncate(),
            );
            let duration = sample.frames() as f32 / sample.rate as f32;
            let mode = if sample.channels == 1 {
                "Mono"
            } else {
                "Stereo"
            };
            ui.colored_label(
                DIM,
                RichText::new(format!("{duration:.2} s  •  {} Hz  •  {mode}", sample.rate))
                    .size(11.),
            );
            let phase = self.audio.preview_phase();
            if phase.is_some() {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            }
            overview_sized(
                ui,
                sample,
                color,
                phase,
                56.,
                ui.available_width().min(panel_w).max(80.),
            );
            ui.horizontal_wrapped(|ui| {
                play |= ui
                    .add_enabled(stopped && self.audio.connected(), Button::new("Play"))
                    .clicked();
                stop = ui
                    .add_enabled(phase.is_some(), Button::new("Stop"))
                    .clicked();
                let short: String = target.name.chars().take(10).collect();
                load |= ui
                    .add(accent(&format!("Load -> {short}"), color))
                    .on_hover_text("Load WAV into selected channel (keeps current view)")
                    .clicked();
                add_new = ui
                    .add_enabled(
                        self.song.channels.len() < oxyloops_song::MAX_CHANNELS,
                        Button::new("+ Chan"),
                    )
                    .on_hover_text("Add WAV as a new sampler channel")
                    .clicked();
            });
        } else {
            ui.colored_label(
                DIM,
                if lib.busy() {
                    "Reading library…"
                } else {
                    "Select a WAV to preview."
                },
            );
        }

        if stop {
            self.audio.stop();
        }
        if let Some(sample) = &lib.sample {
            if add_new {
                self.audio.stop();
                if let Some(idx) = self.song.add_sample_channel(sample.clone()) {
                    self.channel = idx;
                    self.status = format!("Added sampler channel {}", self.song.channels[idx].name);
                }
            } else if load {
                self.audio.stop();
                let dest = self.channel.min(self.song.channels.len().saturating_sub(1));
                self.song.channels[dest].sample = Some(sample.clone());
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
    let w = ui.available_width();
    overview_sized(ui, sample, color, phase, 195., w);
}

fn overview_sized(
    ui: &mut Ui,
    sample: &Sample,
    color: C,
    phase: Option<f32>,
    height: f32,
    width: f32,
) {
    let (r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 7., BG);
    let r = r.shrink(6.);
    let peaks = sample.overview();
    let width = (r.width() as usize).max(1);
    let mid = r.center().y;
    let amp = (r.height() * 0.48).max(4.);
    p.hline(r.x_range(), mid, Stroke::new(1., GRID));
    for i in 0..width {
        let slice = &peaks[i * peaks.len() / width..((i + 1) * peaks.len()).div_ceil(width)];
        let (lo, hi) = slice
            .iter()
            .fold((0f32, 0f32), |(lo, hi), v| (lo.min(v[0]), hi.max(v[1])));
        p.vline(
            r.left() + i as f32,
            mid - hi * amp..=mid - lo * amp + 1.,
            Stroke::new(1., color),
        );
    }
    if let Some(t) = phase {
        p.vline(r.left() + t * r.width(), r.y_range(), Stroke::new(2., TEXT));
    }
}

fn paint_star(painter: &Painter, center: Pos2, outer_r: f32, filled: bool, color: C) {
    let inner_r = outer_r * 0.45;
    let pts: [Pos2; 10] = std::array::from_fn(|i| {
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.;
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        center + vec2(angle.cos() * r, angle.sin() * r)
    });
    if filled {
        for i in 0..10 {
            painter.add(Shape::convex_polygon(
                vec![center, pts[i], pts[(i + 1) % 10]],
                color,
                Stroke::NONE,
            ));
        }
    } else {
        painter.add(Shape::closed_line(pts.to_vec(), Stroke::new(1.2, color)));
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
            paint_star(
                ui.painter(),
                star.center(),
                8.,
                fav,
                if fav { COLORS[4] } else { DIM },
            );
        }
    });
    if let Some(i) = pick {
        cancel = true;
        lib.select(i);
    }

    cancel
}
