use super::*;
use oxyloops_song::{MAX_FADER, Sample};

impl Studio {
    pub(super) fn slicer_editor(&mut self, ui: &mut Ui, ch_idx: usize, color: C) {
        let mut auto_slice = false;
        let mut snap_zero = false;
        let mut add_mid = false;
        let mut del_slice: Option<usize> = None;
        let mut dump_bars: Option<usize> = None;
        let mut audition_pitch: Option<u8> = None;
        let mut new_slice_at: Option<usize> = None;

        // Top slicer controls bar.
        Frame::new()
            .fill(BG)
            .corner_radius(8.)
            .inner_margin(8.)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let ch = &mut self.song.channels[ch_idx];
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Beat Slicer").strong().color(color));
                    if ui.add(accent("Auto-slice", color)).clicked() {
                        auto_slice = true;
                    }
                    ui.label("Sens");
                    ui.add(DragValue::new(&mut ch.slicer.sensitivity).range(0..=100));
                    ui.label("Min");
                    ui.add(
                        DragValue::new(&mut ch.slicer.min_slice_ms)
                            .range(15..=500)
                            .suffix(" ms"),
                    );
                    ui.label("De-click");
                    ui.add(
                        DragValue::new(&mut ch.slicer.declick_ms)
                            .range(0..=20)
                            .suffix(" ms"),
                    );
                    ui.label("Root");
                    ui.add(DragValue::new(&mut ch.slicer.root_note).range(0..=127));
                    ui.checkbox(&mut ch.slicer.enabled, "Active");
                });
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Snap zero-X").clicked() {
                        snap_zero = true;
                    }
                    if ui.button("+ Slice").clicked() {
                        add_mid = true;
                    }
                    let has_slices = !ch.slicer.slices.is_empty();
                    if ui
                        .add_enabled(has_slices, Button::new("Del slice"))
                        .clicked()
                    {
                        del_slice = Some(self.selected_slice.min(ch.slicer.slices.len() - 1));
                    }
                    ui.separator();
                    ui.label("Fit");
                    ui.add(
                        DragValue::new(&mut ch.slicer.fit_bars)
                            .range(1..=16)
                            .suffix(" b"),
                    );
                    if ui
                        .add_enabled(has_slices, accent("Dump to pattern", LIME))
                        .on_hover_text("Write slice trigger notes across the active pattern")
                        .clicked()
                    {
                        dump_bars = Some(usize::from(ch.slicer.fit_bars));
                    }
                    ui.monospace(format!("{} slices", ch.slicer.slices.len()));
                });
            });

        ui.add_space(8.);

        // Interactive waveform with amber slice markers & draggable handles.
        let ch = &self.song.channels[ch_idx];
        let Some(sample) = ch.sample.clone() else {
            return;
        };
        let slice_count = ch.slicer.slices.len();
        if slice_count > 0 {
            self.selected_slice = self.selected_slice.min(slice_count - 1);
        } else {
            self.selected_slice = 0;
        }
        let sel = self.selected_slice;
        let phase = self.audio.preview_phase();
        if phase.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }

        let (rect, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), 220.), Sense::click_and_drag());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 8., BG);
        p.rect_stroke(rect, 8., Stroke::new(1., GRID), StrokeKind::Inside);

        let frames = sample.frames().max(1);
        let to_x = |f: usize| rect.left() + rect.width() * (f as f32 / frames as f32);
        let x_to_frame = |x: f32| {
            let norm = ((x - rect.left()) / rect.width().max(1.)).clamp(0., 1.);
            (norm * frames as f32).round() as usize
        };

        // Highlight selected slice region.
        if let Some((s_start, s_end)) = ch.slicer.slice_bounds(&sample, sel) {
            let hi = Rect::from_min_max(
                pos2(to_x(s_start), rect.top() + 2.),
                pos2(to_x(s_end), rect.bottom() - 2.),
            );
            p.rect_filled(hi, 0., color.gamma_multiply(0.14));
        }

        // Shade outside sample start..end trim region.
        let trim_l = to_x(sample.start);
        let trim_r = to_x(sample.end);
        if trim_l > rect.left() {
            p.rect_filled(
                Rect::from_min_max(rect.min, pos2(trim_l, rect.bottom())),
                0.,
                C::from_rgba_unmultiplied(10, 12, 16, 175),
            );
        }
        if trim_r < rect.right() {
            p.rect_filled(
                Rect::from_min_max(pos2(trim_r, rect.top()), rect.max),
                0.,
                C::from_rgba_unmultiplied(10, 12, 16, 175),
            );
        }

        draw_overview(&p, rect, &sample, color);

        // Draw slice marker lines and badges.
        let amber = COLORS[4];
        for (i, s) in ch.slicer.slices.iter().enumerate() {
            let x = to_x(s.start);
            let active = i == sel;
            let col = if active { LIME } else { amber };
            p.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(if active { 2.2 } else { 1.3 }, col),
            );
            let tag_rect = Rect::from_min_size(pos2(x + 2., rect.top() + 4.), vec2(26., 16.));
            p.rect_filled(tag_rect, 3., col.gamma_multiply(0.88));
            p.text(
                tag_rect.center(),
                Align2::CENTER_CENTER,
                format!("S{}", i + 1),
                FontId::proportional(10.5),
                BG,
            );
        }

        if let Some(ph) = phase
            && let Some((s_start, s_end)) = ch.slicer.slice_bounds(&sample, sel)
        {
            let cur = s_start as f32 + (s_end - s_start) as f32 * ph;
            let x = rect.left() + rect.width() * (cur / frames as f32);
            p.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(1.5, TEXT),
            );
        }

        // Interaction: drag nearest marker handle or click slice to select/audition.
        if resp.drag_started()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            self.slice_drag = ch
                .slicer
                .slices
                .iter()
                .enumerate()
                .filter(|(_, s)| (to_x(s.start) - pos.x).abs() <= 10.)
                .min_by(|(_, a), (_, b)| {
                    (to_x(a.start) - pos.x)
                        .abs()
                        .total_cmp(&(to_x(b.start) - pos.x).abs())
                })
                .map(|(i, _)| i);
        }
        let mut move_slice: Option<(usize, usize)> = None;
        if resp.dragged()
            && let Some(drag_idx) = self.slice_drag
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let target_frame = x_to_frame(pos.x);
            move_slice = Some((drag_idx, target_frame));
            self.selected_slice = drag_idx;
        }
        if resp.drag_stopped() {
            self.slice_drag = None;
        }
        if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let clicked_frame = x_to_frame(pos.x);
            if let Some(found) = (0..ch.slicer.slices.len()).find(|&i| {
                ch.slicer
                    .slice_bounds(&sample, i)
                    .is_some_and(|(a, b)| clicked_frame >= a && clicked_frame < b)
            }) {
                self.selected_slice = found;
                audition_pitch = Some(ch.slicer.root_note.saturating_add(found as u8).min(127));
            } else {
                new_slice_at = Some(clicked_frame);
            }
        }
        if let Some((drag_idx, target_frame)) = move_slice {
            self.song.move_slice_marker(ch_idx, drag_idx, target_frame);
        }

        ui.add_space(8.);

        // Selected slice inspector + quick slice chips.
        Frame::new()
            .fill(BG)
            .corner_radius(8.)
            .inner_margin(8.)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let ch = &mut self.song.channels[ch_idx];
                if ch.slicer.slices.is_empty() {
                    ui.colored_label(
                        DIM,
                        "Click Auto-slice to detect transients, or click the waveform to place a marker.",
                    );
                    return;
                }
                let s_idx = self.selected_slice.min(ch.slicer.slices.len() - 1);
                let bounds = ch.slicer.slice_bounds(&sample, s_idx);
                let root = ch.slicer.root_note;
                let s = &mut ch.slicer.slices[s_idx];
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("Slice S{}", s_idx + 1))
                            .strong()
                            .color(LIME),
                    );
                    if let Some((a, b)) = bounds {
                        let ms = (b - a) as f32 * 1000. / sample.rate.max(1) as f32;
                        ui.colored_label(DIM, format!("{a}..{b} fr ({ms:.0} ms)"));
                    }
                    ui.separator();
                    ui.label("Pitch");
                    ui.add(DragValue::new(&mut s.pitch).range(-24..=24).suffix(" st"));
                    ui.label("Gain");
                    ui.add(DragValue::new(&mut s.gain).range(0..=MAX_FADER).suffix("%"));
                    ui.toggle_value(&mut s.reverse, "Reverse");
                    if ui.add(accent("Audition slice", color)).clicked() {
                        audition_pitch = Some(root.saturating_add(s_idx as u8).min(127));
                    }
                });
                ui.add_space(5.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4., 4.);
                    for i in 0..ch.slicer.slices.len() {
                        let label = format!("S{}", i + 1);
                        let btn = if i == s_idx {
                            accent(&label, LIME)
                        } else {
                            Button::new(label)
                        };
                        if ui.add(btn).clicked() {
                            self.selected_slice = i;
                            audition_pitch = Some(root.saturating_add(i as u8).min(127));
                        }
                    }
                });
            });

        // Apply deferred mutations.
        if auto_slice {
            let count = self.song.auto_slice_channel(ch_idx);
            self.selected_slice = 0;
            self.status = format!("Detected {count} slice(s)");
        } else if snap_zero {
            self.song.snap_slices_zero_crossing(ch_idx);
            self.status = "Snapped slice markers to zero crossings".into();
        } else if add_mid {
            let mid = (sample.start + sample.end) / 2;
            let frame = self.song.channels[ch_idx]
                .slicer
                .slice_bounds(&sample, self.selected_slice)
                .map_or(mid, |(a, b)| (a + b) / 2);
            if let Some(idx) = self.song.add_slice_marker(ch_idx, frame) {
                self.selected_slice = idx;
                self.status = format!("Added slice S{}", idx + 1);
            }
        } else if let Some(frame) = new_slice_at {
            if let Some(idx) = self.song.add_slice_marker(ch_idx, frame) {
                self.selected_slice = idx;
            }
        } else if let Some(idx) = del_slice {
            self.song.delete_slice_marker(ch_idx, idx);
            self.selected_slice = self.selected_slice.min(
                self.song.channels[ch_idx]
                    .slicer
                    .slices
                    .len()
                    .saturating_sub(1),
            );
        } else if let Some(bars) = dump_bars {
            let placed = self.song.dump_slicer_to_pattern(ch_idx, self.pattern, bars);
            self.status = format!("Dumped {placed} slice note(s) into pattern");
        }
        if let Some(pitch) = audition_pitch
            && self.audio.connected()
            && !self.audio.status().0
        {
            self.audio.audition_live(ch_idx, pitch, 100);
        }
    }
}

fn draw_overview(p: &Painter, rect: Rect, sample: &Sample, color: C) {
    let peaks = sample.overview();
    if peaks.is_empty() {
        return;
    }
    let mid = rect.center().y;
    let half = rect.height() * 0.42;
    let n = peaks.len();
    for (i, &[lo, hi]) in peaks.iter().enumerate() {
        let x = rect.left() + rect.width() * (i as f32 / n as f32);
        let y0 = mid - hi.clamp(-1., 1.) * half;
        let y1 = mid - lo.clamp(-1., 1.) * half;
        p.line_segment(
            [pos2(x, y0), pos2(x, y1)],
            Stroke::new(1., color.gamma_multiply(0.85)),
        );
    }
    p.line_segment(
        [pos2(rect.left(), mid), pos2(rect.right(), mid)],
        Stroke::new(0.8, GRID),
    );
}
