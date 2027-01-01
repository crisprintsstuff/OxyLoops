use super::*;
use oxyloops_song::{Clip, MAX_CLIPS, MAX_PLAYLIST_TRACKS, Pattern, Song};

const HEAD_W: f32 = 166.;
const RULER_H: f32 = 28.;
const ROW_H: f32 = 34.;
const AUTO_H: f32 = 84.;
const DEFAULT_ZOOM: f32 = 136.;
const MIN_ZOOM: f32 = 48.;
const MAX_ZOOM: f32 = 320.;

#[derive(Clone, Copy, Debug)]
pub(crate) enum ClipDragKind {
    Move {
        grab_step_offset: isize,
    },
    ResizeLeft {
        orig_start: usize,
        orig_end: usize,
        orig_offset: usize,
    },
    ResizeRight,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ClipDrag {
    pub(crate) clip_id: u32,
    pub(crate) kind: ClipDragKind,
}

enum ClipAction {
    MakeUnique(u32),
    Split(u32),
    ToggleMute(u32),
    Replace(u32),
    Duplicate(u32),
    Delete(u32),
}

fn snap_floor(step: usize, snap: usize) -> usize {
    let s = snap.max(1);
    (step / s) * s
}

fn snap_round(step: f32, snap: usize) -> usize {
    let s = snap.max(1) as f32;
    ((step / s).round() as isize * snap.max(1) as isize).max(0) as usize
}

fn snap_label(snap: usize) -> &'static str {
    match snap {
        1 => "1/16",
        4 => "Beat",
        _ => "Bar",
    }
}

fn active_channels_in_pattern(song: &Song, pattern_id: u32) -> usize {
    song.pattern_by_id(pattern_id).map_or(0, |pat| {
        song.channels
            .iter()
            .filter(|ch| pat.tracks.get(&ch.id).is_some_and(|n| !n.is_empty()))
            .count()
    })
}

impl Studio {
    pub(super) fn timeline(&mut self, ui: &mut Ui, phase: f32) {
        let active_pat_id = self.song.patterns[self.pattern].id;
        let active_pat_name = self.song.patterns[self.pattern].name.clone();
        let active_pat_color = COLORS[self.song.patterns[self.pattern].color % 8];
        let active_pat_bars = self.song.patterns[self.pattern].bars;

        let mut clip_action: Option<ClipAction> = None;

        // Toolbar row: Arrangement info, snap, zoom, loop, track, automation & clip actions.
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Arrangement").strong().size(18.));
            ui.colored_label(DIM, "•");
            ui.colored_label(
                active_pat_color,
                format!("{active_pat_name} ({active_pat_bars}b)"),
            );
            ui.separator();

            ui.label("Snap");
            ComboBox::from_id_salt("playlist_snap")
                .selected_text(snap_label(self.playlist_snap))
                .width(56.)
                .show_ui(ui, |ui| {
                    for (val, text) in [(16, "Bar"), (4, "Beat"), (1, "1/16")] {
                        ui.selectable_value(&mut self.playlist_snap, val, text);
                    }
                });

            if ui
                .add_enabled(self.playlist_zoom > MIN_ZOOM + 0.5, Button::new("-"))
                .on_hover_text("Zoom out timeline")
                .clicked()
            {
                self.playlist_zoom = (self.playlist_zoom / 1.25).clamp(MIN_ZOOM, MAX_ZOOM);
            }
            ui.monospace(format!(
                "{}%",
                (self.playlist_zoom / DEFAULT_ZOOM * 100.).round() as usize
            ));
            if ui
                .add_enabled(self.playlist_zoom < MAX_ZOOM - 0.5, Button::new("+"))
                .on_hover_text("Zoom in timeline")
                .clicked()
            {
                self.playlist_zoom = (self.playlist_zoom * 1.25).clamp(MIN_ZOOM, MAX_ZOOM);
            }

            if let Some((ls, le)) = self.song.loop_range {
                if ui
                    .add(accent(&format!("Loop {}–{} ×", ls + 1, le), LIME))
                    .on_hover_text("Clear loop range (or double-click bar ruler)")
                    .clicked()
                {
                    self.song.loop_range = None;
                }
            } else if ui
                .button("Loop")
                .on_hover_text("Set loop range (or drag on bar ruler)")
                .clicked()
            {
                self.song
                    .set_loop_range(Some((0, self.song.bars.clamp(1, 4))));
            }

            if ui
                .add_enabled(
                    self.song.playlist_tracks.len() < MAX_PLAYLIST_TRACKS,
                    Button::new("+ Track"),
                )
                .clicked()
            {
                self.song.add_playlist_track();
            }
            ui.toggle_value(&mut self.automate, "Vol auto")
                .on_hover_text("Toggle channel volume automation");

            ui.separator();
            let sel = self
                .selected_clip
                .and_then(|id| self.song.clips.iter().find(|c| c.id == id))
                .cloned();
            let can_unique = sel.is_some() && self.song.patterns.len() < MAX_PATTERNS;
            let can_split = sel.as_ref().is_some_and(|c| {
                self.song.patterns.len() < MAX_PATTERNS
                    && active_channels_in_pattern(&self.song, c.pattern_id) >= 2
            });
            let sel_muted = sel.as_ref().is_some_and(|c| c.muted);
            if ui
                .add_enabled(can_unique, Button::new("Unique"))
                .on_hover_text("Make selected clip reference a unique pattern copy")
                .clicked()
                && let Some(c) = &sel
            {
                clip_action = Some(ClipAction::MakeUnique(c.id));
            }
            if ui
                .add_enabled(can_split, Button::new("Split"))
                .on_hover_text("Split selected clip into one pattern per active channel")
                .clicked()
                && let Some(c) = &sel
            {
                clip_action = Some(ClipAction::Split(c.id));
            }
            let mute_btn = if sel_muted {
                accent("Muted", COLORS[4])
            } else {
                Button::new("Mute")
            };
            if ui
                .add_enabled(sel.is_some(), mute_btn)
                .on_hover_text("Mute or unmute selected clip")
                .clicked()
                && let Some(c) = &sel
            {
                clip_action = Some(ClipAction::ToggleMute(c.id));
            }
            if ui
                .add_enabled(sel.is_some(), Button::new("Del"))
                .on_hover_text("Delete selected clip (Delete)")
                .clicked()
                && let Some(c) = &sel
            {
                clip_action = Some(ClipAction::Delete(c.id));
            }
        });

        ui.add_space(4.);

        let track_count = self.song.playlist_tracks.len();
        let display_bars = (self.song.bars + 4).clamp(16, MAX_SONG_BARS);
        let px_per_bar = self.playlist_zoom;
        let px_per_step = px_per_bar / STEPS as f32;
        let total_w = display_bars as f32 * px_per_bar;
        let auto_extra = if self.automate { AUTO_H } else { 0. };
        let total_h = RULER_H + track_count as f32 * ROW_H + auto_extra;
        let visible_rows = track_count.min(8);
        let max_v_h = RULER_H + visible_rows as f32 * ROW_H + auto_extra + 18.;

        let mut remove_track = None;
        let mut insert_clip: Option<(usize, usize)> = None;
        let mut clip_interacted = false;
        let mut reset_curve = false;

        ScrollArea::vertical()
            .id_salt("playlist_v")
            .max_height(max_v_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    // Fixed left track headers aligned 1:1 with scrollable grid.
                    ui.allocate_ui(vec2(HEAD_W, total_h), |ui| {
                        let (hr, _) = ui.allocate_exact_size(vec2(HEAD_W, total_h), Sense::hover());
                        let harea = |x: f32, y: f32, w: f32, h: f32| {
                            Rect::from_min_size(hr.min + vec2(x, y), vec2(w, h))
                        };
                        ui.painter().text(
                            harea(4., 0., HEAD_W - 8., RULER_H).left_center(),
                            Align2::LEFT_CENTER,
                            "PLAYLIST TRACK",
                            FontId::proportional(11.),
                            DIM,
                        );
                        for t_idx in 0..track_count {
                            let y = RULER_H + t_idx as f32 * ROW_H;
                            let name_rect = harea(0., y + 3., 106., ROW_H - 6.);
                            ui.put(
                                name_rect,
                                TextEdit::singleline(&mut self.song.playlist_tracks[t_idx].name)
                                    .desired_width(100.)
                                    .char_limit(128),
                            );
                            let t_muted = self.song.playlist_tracks[t_idx].mute;
                            let mute_r = harea(111., y + 4., 24., ROW_H - 8.);
                            if tile(
                                ui,
                                mute_r,
                                ("tmute", t_idx),
                                if t_muted { COLORS[1] } else { GRID },
                            )
                            .on_hover_text("Mute track")
                            .clicked()
                            {
                                self.song.playlist_tracks[t_idx].mute = !t_muted;
                            }
                            label(ui, mute_r, "M", if t_muted { BG } else { DIM }, 12.);
                            if track_count > 1 {
                                let del_r = harea(139., y + 4., 23., ROW_H - 8.);
                                if tile(ui, del_r, ("tdel", t_idx), GRID)
                                    .on_hover_text("Remove track")
                                    .clicked()
                                {
                                    remove_track = Some(t_idx);
                                }
                                label(ui, del_r, "×", DIM, 13.);
                            }
                        }
                        if self.automate {
                            let ch = &self.song.channels[self.channel];
                            let ch_color = COLORS[ch.color % 8];
                            let ay = RULER_H + track_count as f32 * ROW_H;
                            ui.painter().text(
                                harea(4., ay + 8., HEAD_W - 8., 28.).left_center(),
                                Align2::LEFT_CENTER,
                                format!("{} / Vol", ch.name),
                                FontId::proportional(13.),
                                ch_color,
                            );
                            if ui
                                .put(harea(4., ay + 40., 102., 26.), Button::new("Reset curve"))
                                .clicked()
                            {
                                reset_curve = true;
                            }
                        }
                    });

                    // Right horizontally scrollable ruler, lanes, clips & automation lane.
                    ScrollArea::horizontal()
                        .id_salt("playlist_h")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let (gr, _) =
                                ui.allocate_exact_size(vec2(total_w, total_h), Sense::hover());

                            // Ctrl/Cmd + scroll wheel zoom while hovering the grid.
                            let hovered_grid = ui.ctx().input(|i| {
                                i.pointer
                                    .hover_pos()
                                    .is_some_and(|p| ui.clip_rect().contains(p))
                            });
                            if hovered_grid {
                                let (zoom_factor, wheel_y) = ui.ctx().input(|i| {
                                    let wheel = if i.modifiers.command || i.modifiers.ctrl {
                                        i.smooth_scroll_delta.y
                                    } else {
                                        0.
                                    };
                                    (i.zoom_delta(), wheel)
                                });
                                if (zoom_factor - 1.).abs() > 0.001 {
                                    self.playlist_zoom = (self.playlist_zoom * zoom_factor)
                                        .clamp(MIN_ZOOM, MAX_ZOOM);
                                } else if wheel_y.abs() > 0.1 {
                                    self.playlist_zoom = (self.playlist_zoom
                                        * (1. + wheel_y * 0.004))
                                        .clamp(MIN_ZOOM, MAX_ZOOM);
                                }
                            }

                            let lanes_bottom = gr.top() + RULER_H + track_count as f32 * ROW_H;
                            let ruler_rect = Rect::from_min_size(gr.min, vec2(total_w, RULER_H));
                            let ruler_resp = ui.interact(
                                ruler_rect,
                                ui.id().with("playlist_ruler"),
                                Sense::click_and_drag(),
                            );

                            // Background paints for ruler and track lanes.
                            let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(gr));
                            let song_end_x = gr.left() + self.song.bars as f32 * px_per_bar;
                            p.rect_filled(ruler_rect, 2., PANEL);
                            if song_end_x < ruler_rect.right() {
                                p.rect_filled(
                                    Rect::from_min_max(
                                        pos2(song_end_x.max(ruler_rect.left()), ruler_rect.top()),
                                        ruler_rect.max,
                                    ),
                                    0.,
                                    C::from_rgb(20, 21, 28),
                                );
                            }

                            // Track backgrounds registered before clips so clips win clicks.
                            let mut clicked_bg: Option<(usize, usize)> = None;
                            for t_idx in 0..track_count {
                                let y = gr.top() + RULER_H + t_idx as f32 * ROW_H;
                                let lane_rect = Rect::from_min_size(
                                    pos2(gr.left(), y),
                                    vec2(total_w, ROW_H - 1.),
                                );
                                let resp = ui.interact(
                                    lane_rect,
                                    ui.id().with(("plane", t_idx)),
                                    Sense::click(),
                                );
                                let row_fill = if t_idx % 2 == 0 {
                                    C::from_rgb(35, 37, 47)
                                } else {
                                    C::from_rgb(31, 33, 42)
                                };
                                p.rect_filled(lane_rect, 0., row_fill);
                                if song_end_x < lane_rect.right() {
                                    p.rect_filled(
                                        Rect::from_min_max(
                                            pos2(song_end_x.max(lane_rect.left()), lane_rect.top()),
                                            lane_rect.max,
                                        ),
                                        0.,
                                        C::from_rgb(22, 24, 31),
                                    );
                                }
                                p.hline(
                                    lane_rect.x_range(),
                                    lane_rect.bottom(),
                                    Stroke::new(1., BG),
                                );
                                if resp.clicked()
                                    && let Some(pos) = resp.interact_pointer_pos()
                                {
                                    let raw_step =
                                        ((pos.x - gr.left()) / px_per_step).floor().max(0.)
                                            as usize;
                                    let snapped = snap_floor(raw_step, self.playlist_snap)
                                        .min(MAX_SONG_BARS * STEPS - 1);
                                    clicked_bg = Some((t_idx, snapped));
                                }
                            }

                            // Loop range tint and ruler brackets.
                            if let Some((ls, le)) = self.song.loop_range {
                                let lx0 = gr.left() + ls as f32 * px_per_bar;
                                let lx1 = gr.left() + le as f32 * px_per_bar;
                                let loop_tracks = Rect::from_min_max(
                                    pos2(lx0, gr.top() + RULER_H),
                                    pos2(lx1, lanes_bottom),
                                );
                                p.rect_filled(loop_tracks, 0., LIME.gamma_multiply(0.055));
                                let loop_ruler = Rect::from_min_max(
                                    pos2(lx0, ruler_rect.top() + 1.),
                                    pos2(lx1, ruler_rect.bottom() - 1.),
                                );
                                p.rect_filled(loop_ruler, 2., LIME.gamma_multiply(0.18));
                                p.hline(lx0..=lx1, ruler_rect.top() + 1.5, Stroke::new(2., LIME));
                                p.hline(
                                    lx0..=lx1,
                                    ruler_rect.bottom() - 1.5,
                                    Stroke::new(2., LIME),
                                );
                                // Inward '[' and ']' bracket caps.
                                p.vline(lx0 + 1., ruler_rect.y_range(), Stroke::new(3., LIME));
                                p.hline(
                                    lx0..=(lx0 + 8.).min(lx1),
                                    ruler_rect.top() + 2.,
                                    Stroke::new(2.5, LIME),
                                );
                                p.hline(
                                    lx0..=(lx0 + 8.).min(lx1),
                                    ruler_rect.bottom() - 2.,
                                    Stroke::new(2.5, LIME),
                                );
                                p.vline(lx1 - 1., ruler_rect.y_range(), Stroke::new(3., LIME));
                                p.hline(
                                    (lx1 - 8.).max(lx0)..=lx1,
                                    ruler_rect.top() + 2.,
                                    Stroke::new(2.5, LIME),
                                );
                                p.hline(
                                    (lx1 - 8.).max(lx0)..=lx1,
                                    ruler_rect.bottom() - 2.,
                                    Stroke::new(2.5, LIME),
                                );
                            }

                            // Vertical grid lines and bar numbers.
                            let clip_x = ui.clip_rect().intersect(gr).x_range();
                            let first_bar =
                                ((clip_x.min - gr.left()) / px_per_bar).floor().max(0.) as usize;
                            let last_bar = ((clip_x.max - gr.left()) / px_per_bar)
                                .ceil()
                                .clamp(0., display_bars as f32)
                                as usize;
                            for bar in first_bar..=last_bar {
                                let x = gr.left() + bar as f32 * px_per_bar;
                                let bar_stroke = if bar % 4 == 0 {
                                    Stroke::new(1., C::from_rgb(76, 80, 96))
                                } else {
                                    Stroke::new(1., GRID)
                                };
                                p.vline(x, gr.top()..=lanes_bottom, bar_stroke);
                                if bar < display_bars {
                                    if px_per_bar >= 96. {
                                        for beat in 1..4 {
                                            let bx = x + beat as f32 * px_per_bar * 0.25;
                                            p.vline(
                                                bx,
                                                ruler_rect.bottom() - 7. ..=ruler_rect.bottom(),
                                                Stroke::new(1., GRID),
                                            );
                                            if self.playlist_snap <= 4 && px_per_bar >= 72. {
                                                p.vline(
                                                    bx,
                                                    (gr.top() + RULER_H)..=lanes_bottom,
                                                    Stroke::new(0.5, C::from_rgb(44, 46, 58)),
                                                );
                                            }
                                        }
                                    }
                                    if self.playlist_snap == 1 && px_per_bar >= 192. {
                                        for step in 1..STEPS {
                                            if step % 4 == 0 {
                                                continue;
                                            }
                                            let sx = x + step as f32 * px_per_step;
                                            p.vline(
                                                sx,
                                                (gr.top() + RULER_H)..=lanes_bottom,
                                                Stroke::new(0.5, C::from_rgb(38, 40, 50)),
                                            );
                                        }
                                    }
                                    p.text(
                                        pos2(x + 5., ruler_rect.center().y),
                                        Align2::LEFT_CENTER,
                                        format!("{}", bar + 1),
                                        FontId::monospace(12.),
                                        if bar < self.song.bars { TEXT } else { DIM },
                                    );
                                }
                            }
                            p.vline(
                                song_end_x,
                                gr.top()..=lanes_bottom,
                                Stroke::new(1.5, COLORS[4].gamma_multiply(0.65)),
                            );

                            // Ruler seek & loop-range drag interactions.
                            if ruler_resp.double_clicked() || ruler_resp.secondary_clicked() {
                                self.song.loop_range = None;
                            }
                            if ruler_resp.drag_started()
                                && let Some(pos) = ruler_resp.interact_pointer_pos()
                            {
                                let bar =
                                    ((pos.x - gr.left()) / px_per_bar).floor().max(0.) as usize;
                                self.ruler_drag_bar =
                                    Some(bar.min(self.song.bars.saturating_sub(1)));
                            }
                            if ruler_resp.dragged()
                                && let (Some(a), Some(pos)) =
                                    (self.ruler_drag_bar, ruler_resp.interact_pointer_pos())
                            {
                                let b = ((pos.x - gr.left()) / px_per_bar).floor().max(0.) as usize;
                                let b = b.min(self.song.bars.saturating_sub(1));
                                self.song.set_loop_range(Some((a.min(b), a.max(b) + 1)));
                            }
                            if ruler_resp.drag_stopped() {
                                self.ruler_drag_bar = None;
                            } else if ruler_resp.clicked()
                                && !self.pattern_mode
                                && let Some(pos) = ruler_resp.interact_pointer_pos()
                            {
                                let bar_pos = ((pos.x - gr.left()) / px_per_bar).max(0.);
                                let (loop_start, loop_bars) = self.song.song_loop_bars();
                                let rel = ((bar_pos - loop_start as f32) / loop_bars.max(1) as f32)
                                    .clamp(0., 0.999);
                                self.audio.seek(rel);
                            }

                            // Render clips (selected clip last so its border/handles sit on top).
                            let mut draw_order: Vec<Clip> = self.song.clips.clone();
                            draw_order.sort_by_key(|c| Some(c.id) == self.selected_clip);
                            for c in draw_order {
                                let t_muted = self
                                    .song
                                    .playlist_tracks
                                    .get(c.track)
                                    .is_some_and(|t| t.mute);
                                let pat = self.song.pattern_by_id(c.pattern_id);
                                let pat_steps = pat.map_or(STEPS, Pattern::steps).max(1);
                                let pat_color = pat.map_or(DIM, |pat| COLORS[pat.color % 8]);
                                let tint = if !c.muted && !t_muted { pat_color } else { DIM };
                                let selected = self.selected_clip == Some(c.id);
                                let x0 = gr.left() + c.start_step as f32 * px_per_step;
                                let x1 = gr.left()
                                    + (c.start_step + c.length_steps) as f32 * px_per_step;
                                let y0 = gr.top() + RULER_H + c.track as f32 * ROW_H + 2.;
                                let rect =
                                    Rect::from_min_max(pos2(x0, y0), pos2(x1, y0 + ROW_H - 5.));

                                let body_resp = ui.interact(
                                    rect,
                                    ui.id().with(("clip_body", c.id)),
                                    Sense::click_and_drag(),
                                );
                                let (left_resp, right_resp) = if rect.width() >= 14. {
                                    let edge_w = (rect.width() * 0.2).clamp(4., 9.);
                                    let lr = ui.interact(
                                        Rect::from_min_max(
                                            rect.min,
                                            pos2(rect.left() + edge_w, rect.bottom()),
                                        ),
                                        ui.id().with(("clip_l", c.id)),
                                        Sense::click_and_drag(),
                                    );
                                    let rr = ui.interact(
                                        Rect::from_min_max(
                                            pos2(rect.right() - edge_w, rect.top()),
                                            rect.max,
                                        ),
                                        ui.id().with(("clip_r", c.id)),
                                        Sense::click_and_drag(),
                                    );
                                    (Some(lr), Some(rr))
                                } else {
                                    (None, None)
                                };

                                let hovered = body_resp.hovered()
                                    || left_resp.as_ref().is_some_and(Response::hovered)
                                    || right_resp.as_ref().is_some_and(Response::hovered);
                                let fill_base =
                                    PANEL.lerp_to_gamma(tint, if c.muted { 0.14 } else { 0.28 });
                                let fill = if hovered {
                                    fill_base.lerp_to_gamma(C::WHITE, 0.08)
                                } else {
                                    fill_base
                                };
                                let cp = ui.painter().with_clip_rect(ui.clip_rect().intersect(gr));
                                cp.rect_filled(rect, 3., fill);
                                cp.rect_filled(
                                    Rect::from_min_size(rect.min, vec2(rect.width(), 4.)),
                                    2.,
                                    tint,
                                );

                                // Loop-seam markers where tiled pattern wraps.
                                if c.length_steps > 0 {
                                    let first_seam = pat_steps - (c.offset_steps % pat_steps);
                                    let mut off = first_seam;
                                    while off < c.length_steps {
                                        let sx = rect.left() + off as f32 * px_per_step;
                                        cp.vline(
                                            sx,
                                            (rect.top() + 5.)..=(rect.bottom() - 1.),
                                            Stroke::new(1., tint.gamma_multiply(0.45)),
                                        );
                                        off += pat_steps;
                                    }
                                }

                                // Miniature note preview inside the lower half of the clip.
                                if let Some(pat) = pat
                                    && rect.width() >= 10.
                                {
                                    let mini = ui.painter().with_clip_rect(
                                        rect.shrink2(vec2(1., 1.)).intersect(ui.clip_rect()),
                                    );
                                    let note_top = rect.top() + 17.5;
                                    let note_h = (rect.bottom() - 2. - note_top).max(4.);
                                    let pat_ticks = pat_steps * oxyloops_song::TICKS_PER_STEP;
                                    let clip_offset_ticks =
                                        c.offset_steps * oxyloops_song::TICKS_PER_STEP;
                                    let clip_len_ticks =
                                        c.length_steps * oxyloops_song::TICKS_PER_STEP;
                                    let px_per_tick =
                                        px_per_step / oxyloops_song::TICKS_PER_STEP as f32;
                                    for (ch_i, ch) in self.song.channels.iter().enumerate() {
                                        let notes = pat.notes(ch.id);
                                        if notes.is_empty() {
                                            continue;
                                        }
                                        let ch_y_frac = if self.song.channels.len() <= 1 {
                                            0.5
                                        } else {
                                            ch_i as f32 / (self.song.channels.len() - 1) as f32
                                        };
                                        for n in notes {
                                            let ns = n.tick as usize;
                                            let nl = (n.length as usize).max(1);
                                            let mut tile_base = 0usize;
                                            while tile_base < clip_len_ticks + pat_ticks {
                                                let rel = tile_base as isize + ns as isize
                                                    - clip_offset_ticks as isize;
                                                let rel_end = rel + nl as isize;
                                                if rel_end > 0 && rel < clip_len_ticks as isize {
                                                    let a = rel.max(0) as f32;
                                                    let b =
                                                        rel_end.min(clip_len_ticks as isize) as f32;
                                                    let nx0 = rect.left() + a * px_per_tick;
                                                    let nx1 = (rect.left() + b * px_per_tick)
                                                        .max(nx0 + 2.);
                                                    let ny = note_top
                                                        + note_h * (1. - ch_y_frac).clamp(0., 1.);
                                                    mini.hline(
                                                        nx0..=nx1,
                                                        ny,
                                                        Stroke::new(1.5, tint.gamma_multiply(0.8)),
                                                    );
                                                }
                                                tile_base += pat_ticks;
                                            }
                                        }
                                    }
                                }

                                // Clip title text.
                                if rect.width() >= 20. {
                                    let title = pat.map_or("?", |pat| pat.name.as_str());
                                    let caption = if c.muted {
                                        format!("{title} [M]")
                                    } else {
                                        title.to_string()
                                    };
                                    let tp = ui.painter().with_clip_rect(
                                        rect.shrink2(vec2(4., 1.)).intersect(ui.clip_rect()),
                                    );
                                    tp.text(
                                        pos2(rect.left() + 4., rect.top() + 9.5),
                                        Align2::LEFT_CENTER,
                                        caption,
                                        FontId::proportional(11.),
                                        if selected { TEXT } else { tint },
                                    );
                                }

                                let border_stroke = if selected {
                                    Stroke::new(1.5, LIME)
                                } else {
                                    Stroke::new(1., tint.gamma_multiply(0.5))
                                };
                                cp.rect_stroke(rect, 3., border_stroke, StrokeKind::Inside);

                                // Handle resize cursor feedback.
                                let edge_hover = left_resp
                                    .as_ref()
                                    .is_some_and(|r| r.hovered() || r.dragged())
                                    || right_resp
                                        .as_ref()
                                        .is_some_and(|r| r.hovered() || r.dragged());
                                if edge_hover {
                                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                                } else if body_resp.dragged() {
                                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                                } else if body_resp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                                }

                                // Left-edge trim drag.
                                if let Some(lr) = &left_resp {
                                    if lr.drag_started() {
                                        self.selected_clip = Some(c.id);
                                        self.clip_drag = Some(ClipDrag {
                                            clip_id: c.id,
                                            kind: ClipDragKind::ResizeLeft {
                                                orig_start: c.start_step,
                                                orig_end: c.start_step + c.length_steps,
                                                orig_offset: c.offset_steps,
                                            },
                                        });
                                        clip_interacted = true;
                                    }
                                    if lr.dragged()
                                        && let (Some(drag), Some(pos)) =
                                            (self.clip_drag, lr.interact_pointer_pos())
                                        && drag.clip_id == c.id
                                        && let ClipDragKind::ResizeLeft {
                                            orig_start,
                                            orig_end,
                                            orig_offset,
                                        } = drag.kind
                                    {
                                        let step = snap_round(
                                            (pos.x - gr.left()) / px_per_step,
                                            self.playlist_snap,
                                        );
                                        self.song.trim_clip_left_from(
                                            c.id,
                                            orig_start,
                                            orig_end,
                                            orig_offset,
                                            step,
                                        );
                                        clip_interacted = true;
                                    }
                                    if lr.drag_stopped() {
                                        self.clip_drag = None;
                                        clip_interacted = true;
                                    }
                                    if lr.clicked() || lr.secondary_clicked() {
                                        self.selected_clip = Some(c.id);
                                        clip_interacted = true;
                                    }
                                }

                                // Right-edge resize / tile drag.
                                if let Some(rr) = &right_resp {
                                    if rr.drag_started() {
                                        self.selected_clip = Some(c.id);
                                        self.clip_drag = Some(ClipDrag {
                                            clip_id: c.id,
                                            kind: ClipDragKind::ResizeRight,
                                        });
                                        clip_interacted = true;
                                    }
                                    if rr.dragged()
                                        && let (Some(drag), Some(pos)) =
                                            (self.clip_drag, rr.interact_pointer_pos())
                                        && drag.clip_id == c.id
                                        && matches!(drag.kind, ClipDragKind::ResizeRight)
                                    {
                                        let step = snap_round(
                                            (pos.x - gr.left()) / px_per_step,
                                            self.playlist_snap,
                                        );
                                        self.song.resize_clip_right(c.id, step);
                                        clip_interacted = true;
                                    }
                                    if rr.drag_stopped() {
                                        self.clip_drag = None;
                                        clip_interacted = true;
                                    }
                                    if rr.clicked() || rr.secondary_clicked() {
                                        self.selected_clip = Some(c.id);
                                        clip_interacted = true;
                                    }
                                }

                                // Body move / Shift-copy drag & clicks.
                                if body_resp.drag_started()
                                    && let Some(pos) = body_resp.interact_pointer_pos()
                                {
                                    let pointer_step =
                                        ((pos.x - gr.left()) / px_per_step).floor() as isize;
                                    let grab_offset = pointer_step - c.start_step as isize;
                                    let shift = ui.input(|i| i.modifiers.shift);
                                    let target_id = if shift && self.song.clips.len() < MAX_CLIPS {
                                        let mut dup = c.clone();
                                        dup.id = self.song.alloc_id();
                                        let id = dup.id;
                                        self.song.clips.push(dup);
                                        id
                                    } else {
                                        c.id
                                    };
                                    self.selected_clip = Some(target_id);
                                    self.clip_drag = Some(ClipDrag {
                                        clip_id: target_id,
                                        kind: ClipDragKind::Move {
                                            grab_step_offset: grab_offset,
                                        },
                                    });
                                    clip_interacted = true;
                                }
                                if body_resp.dragged()
                                    && let (Some(drag), Some(pos)) =
                                        (self.clip_drag, body_resp.interact_pointer_pos())
                                    && let ClipDragKind::Move { grab_step_offset } = drag.kind
                                {
                                    let raw = ((pos.x - gr.left()) / px_per_step).floor() as isize
                                        - grab_step_offset;
                                    let dest_step =
                                        snap_round(raw.max(0) as f32, self.playlist_snap);
                                    let dest_track = (((pos.y - gr.top() - RULER_H) / ROW_H).floor()
                                        as isize)
                                        .clamp(0, track_count.saturating_sub(1) as isize)
                                        as usize;
                                    if let Some(target) = self
                                        .song
                                        .clips
                                        .iter_mut()
                                        .find(|item| item.id == drag.clip_id)
                                    {
                                        let max_start = (MAX_SONG_BARS * STEPS)
                                            .saturating_sub(target.length_steps);
                                        target.start_step = dest_step.min(max_start);
                                        target.track = dest_track;
                                        let end_bar = (target.start_step + target.length_steps)
                                            .div_ceil(STEPS);
                                        self.song.bars =
                                            self.song.bars.max(end_bar.min(MAX_SONG_BARS));
                                    }
                                    clip_interacted = true;
                                }
                                if body_resp.drag_stopped() {
                                    self.clip_drag = None;
                                    clip_interacted = true;
                                }
                                if body_resp.secondary_clicked() {
                                    self.selected_clip = Some(c.id);
                                    clip_interacted = true;
                                } else if body_resp.clicked() {
                                    clip_interacted = true;
                                    self.selected_clip = Some(c.id);
                                    let mods = ui.input(|i| i.modifiers);
                                    if mods.alt {
                                        clip_action = Some(ClipAction::ToggleMute(c.id));
                                    } else if mods.shift {
                                        clip_action = Some(ClipAction::Replace(c.id));
                                    } else if let Some(idx) = self.song.pattern_index(c.pattern_id)
                                    {
                                        self.pattern = idx;
                                    }
                                }

                                let split_enabled = self.song.patterns.len() < MAX_PATTERNS
                                    && active_channels_in_pattern(&self.song, c.pattern_id) >= 2;
                                body_resp.context_menu(|ui| {
                                    if ui
                                        .add_enabled(
                                            self.song.patterns.len() < MAX_PATTERNS,
                                            Button::new("Make unique"),
                                        )
                                        .clicked()
                                    {
                                        clip_action = Some(ClipAction::MakeUnique(c.id));
                                        ui.close_menu();
                                    }
                                    if ui
                                        .add_enabled(split_enabled, Button::new("Split by channel"))
                                        .clicked()
                                    {
                                        clip_action = Some(ClipAction::Split(c.id));
                                        ui.close_menu();
                                    }
                                    let mute_label =
                                        if c.muted { "Unmute clip" } else { "Mute clip" };
                                    if ui.button(mute_label).clicked() {
                                        clip_action = Some(ClipAction::ToggleMute(c.id));
                                        ui.close_menu();
                                    }
                                    if ui
                                        .button(format!("Replace with {active_pat_name}"))
                                        .clicked()
                                    {
                                        clip_action = Some(ClipAction::Replace(c.id));
                                        ui.close_menu();
                                    }
                                    if ui
                                        .add_enabled(
                                            self.song.clips.len() < MAX_CLIPS,
                                            Button::new("Duplicate clip"),
                                        )
                                        .clicked()
                                    {
                                        clip_action = Some(ClipAction::Duplicate(c.id));
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("Delete clip").clicked() {
                                        clip_action = Some(ClipAction::Delete(c.id));
                                        ui.close_menu();
                                    }
                                });
                            }

                            if !clip_interacted && let Some(hit) = clicked_bg {
                                insert_clip = Some(hit);
                            }

                            // Aligned volume automation lane sharing horizontal scroll & zoom.
                            if self.automate {
                                let ch_idx = self.channel;
                                let ch = &mut self.song.channels[ch_idx];
                                let color = COLORS[ch.color % 8];
                                let plot = Rect::from_min_size(
                                    pos2(gr.left(), lanes_bottom + 6.),
                                    vec2(self.song.bars as f32 * px_per_bar, AUTO_H - 12.),
                                );
                                let ap = ui.painter().with_clip_rect(ui.clip_rect().intersect(gr));
                                ap.rect_filled(plot, 3., BG);
                                let edit = ui.interact(
                                    plot.expand(6.),
                                    ui.id().with("envelope"),
                                    Sense::click_and_drag(),
                                );
                                if (edit.clicked() || edit.dragged())
                                    && let Some(pos) = edit.interact_pointer_pos()
                                {
                                    let boundary = ((pos.x - plot.left()) / px_per_bar)
                                        .round()
                                        .clamp(0., self.song.bars as f32)
                                        as usize;
                                    let value = ((plot.bottom() - pos.y) / plot.height() * 100.)
                                        .round()
                                        .clamp(0., 100.)
                                        as u8;
                                    ch.volume.set(boundary, value);
                                }
                                let mut last = None;
                                for b in 0..=self.song.bars {
                                    let value = ch.volume.point(b);
                                    let pt = pos2(
                                        plot.left() + px_per_bar * b as f32,
                                        plot.bottom() - plot.height() * f32::from(value) * 0.01,
                                    );
                                    ap.vline(pt.x, plot.y_range(), Stroke::new(1., GRID));
                                    if let Some(prev) = last {
                                        ap.line_segment([prev, pt], Stroke::new(2., color));
                                    }
                                    ap.circle_filled(pt, 4., color);
                                    if b < self.song.bars && px_per_bar >= 56. {
                                        ap.text(
                                            pos2(pt.x + 6., plot.center().y),
                                            Align2::LEFT_CENTER,
                                            format!("{value}%"),
                                            FontId::monospace(10.),
                                            DIM,
                                        );
                                    }
                                    last = Some(pt);
                                }
                            }

                            // Playhead vertical line in Song mode across ruler, tracks & automation.
                            if !self.pattern_mode {
                                let (loop_start, loop_bars) = self.song.song_loop_bars();
                                let play_x = gr.left()
                                    + (loop_start as f32 + phase * loop_bars as f32) * px_per_bar;
                                p.vline(play_x, gr.y_range(), Stroke::new(1.5, LIME));
                            }
                        });
                });
            });

        if reset_curve {
            self.song.channels[self.channel].volume.reset();
        }
        if let Some(t) = remove_track {
            self.song.remove_playlist_track(t);
        }
        if let Some((track, start_step)) = insert_clip
            && self.song.clips.len() < MAX_CLIPS
        {
            let id = self.song.alloc_id();
            let length_steps = active_pat_bars * STEPS;
            self.song.clips.push(Clip {
                id,
                pattern_id: active_pat_id,
                track,
                start_step,
                length_steps,
                offset_steps: 0,
                muted: false,
            });
            self.selected_clip = Some(id);
            let end_bar = (start_step + length_steps).div_ceil(STEPS);
            self.song.bars = self.song.bars.max(end_bar.min(MAX_SONG_BARS));
        }
        if let Some(action) = clip_action {
            match action {
                ClipAction::MakeUnique(id) => {
                    if let Some(new_pat) = self.song.make_clip_unique(id) {
                        self.pattern = new_pat;
                        self.status = format!("Made unique: {}", self.song.patterns[new_pat].name);
                    }
                }
                ClipAction::Split(id) => {
                    let created = self.song.split_clip_by_channel(id);
                    if let Some(&first) = created.first() {
                        self.pattern = first;
                        self.status = format!("Split into {} channel patterns", created.len());
                    }
                }
                ClipAction::ToggleMute(id) => {
                    if let Some(clip) = self.song.clips.iter_mut().find(|c| c.id == id) {
                        clip.muted = !clip.muted;
                    }
                }
                ClipAction::Replace(id) => {
                    if let Some(clip) = self.song.clips.iter_mut().find(|c| c.id == id) {
                        clip.pattern_id = active_pat_id;
                        clip.length_steps = active_pat_bars * STEPS;
                        clip.offset_steps = 0;
                        let end_bar = (clip.start_step + clip.length_steps).div_ceil(STEPS);
                        self.song.bars = self.song.bars.max(end_bar.min(MAX_SONG_BARS));
                    }
                }
                ClipAction::Duplicate(id) => {
                    if self.song.clips.len() < MAX_CLIPS
                        && let Some(src) = self.song.clips.iter().find(|c| c.id == id).cloned()
                    {
                        let new_id = self.song.alloc_id();
                        let start_step = (src.start_step + src.length_steps)
                            .min((MAX_SONG_BARS * STEPS).saturating_sub(src.length_steps));
                        let end_bar = (start_step + src.length_steps).div_ceil(STEPS);
                        self.song.clips.push(Clip {
                            id: new_id,
                            start_step,
                            ..src
                        });
                        self.song.bars = self.song.bars.max(end_bar.min(MAX_SONG_BARS));
                        self.selected_clip = Some(new_id);
                    }
                }
                ClipAction::Delete(id) => {
                    self.song.clips.retain(|c| c.id != id);
                    if self.selected_clip == Some(id) {
                        self.selected_clip = None;
                    }
                }
            }
        }
    }
}
