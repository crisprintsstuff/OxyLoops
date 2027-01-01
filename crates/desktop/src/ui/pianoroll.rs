use super::*;
use oxyloops_song::{MAX_PITCH, Note, NoteKey, TICKS_PER_BAR, TICKS_PER_STEP};
use std::collections::BTreeSet;

const KEY_W: f32 = 64.;
const RULER_H: f32 = 24.;
const LANE_H: f32 = 74.;
pub(crate) const DEFAULT_ZOOM_X: f32 = 512.;
pub(crate) const MIN_ZOOM_X: f32 = 192.;
pub(crate) const MAX_ZOOM_X: f32 = 1536.;
pub(crate) const MIN_ROW_H: f32 = 10.;
pub(crate) const MAX_ROW_H: f32 = 28.;
const TOTAL_PITCHES: usize = MAX_PITCH as usize + 1;

const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const SHARP_PCS: [u8; 5] = [1, 3, 6, 8, 10];

const PR_SNAPS: [(u32, &str); 9] = [
    (192, "Bar"),
    (48, "Beat"),
    (24, "1/8"),
    (16, "1/8T"),
    (12, "1/16"),
    (8, "1/16T"),
    (6, "1/32"),
    (4, "1/32T"),
    (1, "Off"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum NoteLane {
    #[default]
    Velocity,
    Pan,
}

#[derive(Clone, Debug)]
pub(crate) enum PrDragKind {
    Move {
        base_notes: Vec<Note>,
        selected: Vec<NoteKey>,
        grab_tick: f32,
        grab_pitch: i32,
        duplicate: bool,
        last_audition_pitch: Option<u8>,
    },
    ResizeRight {
        key: NoteKey,
    },
    ResizeLeft {
        base_notes: Vec<Note>,
        orig_key: NoteKey,
    },
    Marquee {
        origin: Pos2,
        base_selection: BTreeSet<NoteKey>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct PrDrag {
    pub(crate) pattern_id: u32,
    pub(crate) channel_id: u32,
    pub(crate) kind: PrDragKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitPart {
    LeftEdge,
    RightEdge,
    Body,
}

fn pitch_to_row(pitch: u8) -> f32 {
    f32::from(MAX_PITCH.saturating_sub(pitch))
}

fn row_to_pitch(row: f32) -> u8 {
    (i32::from(MAX_PITCH) - row.floor() as i32).clamp(0, i32::from(MAX_PITCH)) as u8
}

fn note_name(pitch: u8) -> String {
    let idx = (pitch % 12) as usize;
    let octave = i32::from(pitch / 12) - 1;
    format!("{}{octave}", NOTE_NAMES[idx])
}

fn snap_label(snap: u32) -> &'static str {
    PR_SNAPS
        .iter()
        .find(|&&(ticks, _)| ticks == snap)
        .map_or("1/16", |&(_, name)| name)
}

fn snap_floor_u32(tick: f32, snap: u32) -> u32 {
    let s = snap.max(1) as f32;
    ((tick / s).floor().max(0.) * s) as u32
}

fn snap_round_u32(tick: f32, snap: u32) -> u32 {
    let s = snap.max(1) as f32;
    ((tick / s).round().max(0.) * s) as u32
}

fn snap_round_i64(delta: f32, snap: u32) -> i64 {
    let s = snap.max(1) as f32;
    (delta / s).round() as i64 * i64::from(snap.max(1))
}

fn note_rect(gr: Rect, n: Note, px_per_tick: f32, row_h: f32) -> Rect {
    let x0 = gr.left() + n.tick as f32 * px_per_tick;
    let x1 = (gr.left() + n.tick.saturating_add(n.length) as f32 * px_per_tick).max(x0 + 4.);
    let y0 = gr.top() + pitch_to_row(n.pitch) * row_h;
    Rect::from_min_max(pos2(x0, y0 + 0.5), pos2(x1 - 0.5, y0 + row_h - 0.5))
}

fn hit_test_notes(
    notes: &[Note],
    selected: &BTreeSet<NoteKey>,
    gr: Rect,
    pos: Pos2,
    px_per_tick: f32,
    row_h: f32,
) -> Option<(Note, HitPart)> {
    // Check in reverse paint order: selected on top, then slide notes, then regular notes.
    let mut order: Vec<Note> = notes.to_vec();
    order.sort_by_key(|n| (selected.contains(&n.key()), n.slide, n.tick, n.pitch));
    for n in order.into_iter().rev() {
        let r = note_rect(gr, n, px_per_tick, row_h);
        if r.contains(pos) {
            if r.width() >= 14. {
                let edge_w = (r.width() * 0.2).clamp(4., 8.);
                if pos.x <= r.left() + edge_w {
                    return Some((n, HitPart::LeftEdge));
                }
                if pos.x >= r.right() - edge_w {
                    return Some((n, HitPart::RightEdge));
                }
            }
            return Some((n, HitPart::Body));
        }
    }
    None
}

impl Studio {
    pub(super) fn piano_roll(&mut self, ui: &mut Ui, pat_idx: usize, play_step: Option<f32>) {
        let ch_idx = self.channel;
        let ch_id = self.song.channels[ch_idx].id;
        let ch_color = COLORS[self.song.channels[ch_idx].color % 8];
        let ch_default_pitch = self.song.channels[ch_idx].default_pitch();
        let pat_id = self.song.patterns[pat_idx].id;
        let pat_bars = self.song.patterns[pat_idx].bars;
        let pat_ticks = self.song.patterns[pat_idx].ticks() as u32;

        // Toolbar row.
        ui.horizontal_wrapped(|ui| {
            ui.label("Snap");
            ComboBox::from_id_salt("pr_snap")
                .selected_text(snap_label(self.pr_snap))
                .width(56.)
                .show_ui(ui, |ui| {
                    for (ticks, text) in PR_SNAPS {
                        ui.selectable_value(&mut self.pr_snap, ticks, text);
                    }
                });

            ui.label("Len");
            ui.add(
                DragValue::new(&mut self.pr_note_ticks)
                    .range(1..=pat_ticks.max(1))
                    .suffix(" t"),
            )
            .on_hover_text("Default note length in ticks (12 ticks = 1/16, 16 = 1/8T, 48 = Beat)");

            let slide_btn = if self.pr_slide_draw {
                accent("Draw slide", COLORS[4])
            } else {
                Button::new("Draw slide")
            };
            if ui
                .add(slide_btn)
                .on_hover_text("Draw new notes as glide/slide triggers")
                .clicked()
            {
                self.pr_slide_draw = !self.pr_slide_draw;
            }
            ui.toggle_value(&mut self.pr_ghosts, "Ghosts")
                .on_hover_text("Show notes from other channels in this pattern");

            ui.separator();
            ui.label("H");
            if ui
                .add_enabled(self.pr_zoom_x > MIN_ZOOM_X + 0.5, Button::new("-"))
                .on_hover_text("Zoom out horizontally")
                .clicked()
            {
                self.pr_zoom_x = (self.pr_zoom_x / 1.25).clamp(MIN_ZOOM_X, MAX_ZOOM_X);
            }
            ui.monospace(format!(
                "{}%",
                (self.pr_zoom_x / DEFAULT_ZOOM_X * 100.).round() as usize
            ));
            if ui
                .add_enabled(self.pr_zoom_x < MAX_ZOOM_X - 0.5, Button::new("+"))
                .on_hover_text("Zoom in horizontally")
                .clicked()
            {
                self.pr_zoom_x = (self.pr_zoom_x * 1.25).clamp(MIN_ZOOM_X, MAX_ZOOM_X);
            }
            ui.label("V");
            if ui
                .add_enabled(self.pr_row_h > MIN_ROW_H + 0.1, Button::new("-"))
                .on_hover_text("Shorter note rows")
                .clicked()
            {
                self.pr_row_h = (self.pr_row_h - 2.).clamp(MIN_ROW_H, MAX_ROW_H);
            }
            if ui
                .add_enabled(self.pr_row_h < MAX_ROW_H - 0.1, Button::new("+"))
                .on_hover_text("Taller note rows")
                .clicked()
            {
                self.pr_row_h = (self.pr_row_h + 2.).clamp(MIN_ROW_H, MAX_ROW_H);
            }

            ui.separator();
            ui.selectable_value(&mut self.pr_lane, NoteLane::Velocity, "Velocity");
            ui.selectable_value(&mut self.pr_lane, NoteLane::Pan, "Pan");

            ui.separator();
            let has_sel = !self.selected_notes.is_empty();
            if ui
                .add_enabled(has_sel, Button::new("Slide"))
                .on_hover_text("Toggle slide flag on selected notes (or double-click a note)")
                .clicked()
            {
                let keys: Vec<NoteKey> = self.selected_notes.iter().copied().collect();
                let updated = self.song.toggle_notes_slide(pat_idx, ch_id, &keys);
                self.selected_notes = updated.into_iter().collect();
            }
            if ui
                .add_enabled(has_sel, Button::new("Dup"))
                .on_hover_text("Duplicate selected notes forward")
                .clicked()
            {
                let keys: Vec<NoteKey> = self.selected_notes.iter().copied().collect();
                let shift = {
                    let notes = self.song.patterns[pat_idx].notes(ch_id);
                    let mut min_t = u32::MAX;
                    let mut max_e = 0u32;
                    for n in notes {
                        if self.selected_notes.contains(&n.key()) {
                            min_t = min_t.min(n.tick);
                            max_e = max_e.max(n.tick.saturating_add(n.length));
                        }
                    }
                    if max_e > min_t {
                        snap_round_u32((max_e - min_t) as f32, self.pr_snap).max(self.pr_snap)
                    } else {
                        self.pr_snap
                    }
                };
                let duped = self.song.duplicate_notes(pat_idx, ch_id, &keys, shift);
                if !duped.is_empty() {
                    self.selected_notes = duped.into_iter().collect();
                }
            }
            if ui
                .add_enabled(has_sel, Button::new("Del"))
                .on_hover_text("Delete selected notes (Delete)")
                .clicked()
            {
                let keys: Vec<NoteKey> = self.selected_notes.iter().copied().collect();
                self.song.delete_notes(pat_idx, ch_id, &keys);
                self.selected_notes.clear();
            }
            if ui
                .button("All")
                .on_hover_text("Select all notes in this channel (Ctrl/Cmd+A)")
                .clicked()
            {
                self.selected_notes = self.song.patterns[pat_idx]
                    .notes(ch_id)
                    .iter()
                    .map(|n| n.key())
                    .collect();
            }
            if has_sel {
                ui.colored_label(DIM, format!("{} sel", self.selected_notes.len()));
            }
            ui.menu_button("MIDI", |ui| {
                if ui.button("Import .mid…").clicked() {
                    ui.close_menu();
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("MIDI file", &["mid", "midi"])
                        .pick_file()
                    {
                        self.import_midi(path);
                    }
                }
                if ui.button("Export pattern .mid…").clicked() {
                    ui.close_menu();
                    self.export_midi(Some(pat_idx));
                }
            });
        });

        ui.add_space(4.);

        let px_per_bar = self.pr_zoom_x;
        let px_per_tick = px_per_bar / TICKS_PER_BAR as f32;
        let row_h = self.pr_row_h;
        let grid_view_w = (ui.available_width() - KEY_W - 8.).max(200.);
        let grid_view_h = if self.focus {
            (ui.available_height() - RULER_H - LANE_H - 16.).clamp(240., 520.)
        } else {
            300.
        };
        let total_w = (pat_ticks as f32 * px_per_tick).max(grid_view_w);
        let total_h = TOTAL_PITCHES as f32 * row_h;

        let active_notes = self.song.patterns[pat_idx].notes(ch_id).to_vec();
        let initial_v_scroll = if self.pr_last_channel != Some(ch_id) {
            let center_pitch = if !active_notes.is_empty() {
                let lo = active_notes.iter().map(|n| n.pitch).min().unwrap_or(60);
                let hi = active_notes.iter().map(|n| n.pitch).max().unwrap_or(60);
                ((u16::from(lo) + u16::from(hi)) / 2) as u8
            } else {
                ch_default_pitch.saturating_add(7).min(MAX_PITCH)
            };
            self.pr_last_channel = Some(ch_id);
            Some(
                (pitch_to_row(center_pitch) * row_h - grid_view_h * 0.5)
                    .clamp(0., (total_h - grid_view_h).max(0.)),
            )
        } else {
            None
        };

        // Top row: corner + pinned ruler (painted after ScrollArea using live scroll_offset).
        let (ruler_row_rect, ruler_rect) = ui
            .horizontal(|ui| {
                let (corner, _) = ui.allocate_exact_size(vec2(KEY_W, RULER_H), Sense::hover());
                let (rr, _) = ui.allocate_exact_size(vec2(grid_view_w, RULER_H), Sense::hover());
                (corner, rr)
            })
            .inner;

        // Middle row: pinned piano keys + 2D scrollable 128-note grid.
        let mut keys_rect = Rect::NOTHING;
        let mut gr = Rect::NOTHING;
        let mut grid_resp_opt: Option<Response> = None;
        let mut hovered_pitch: Option<u8> = None;
        let scroll_out = ui
            .horizontal_top(|ui| {
                ui.allocate_ui(vec2(KEY_W, grid_view_h), |ui| {
                    let (kr, _) = ui.allocate_exact_size(vec2(KEY_W, grid_view_h), Sense::hover());
                    keys_rect = kr;
                });

                let mut scroll = ScrollArea::both()
                    .id_salt("pr_grid_scroll")
                    .max_width(grid_view_w)
                    .max_height(grid_view_h)
                    .auto_shrink([false, false]);
                if let Some(y_off) = initial_v_scroll {
                    scroll = scroll.vertical_scroll_offset(y_off);
                }

                scroll.show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(total_w, total_h), Sense::hover());
                    gr = rect;
                    let resp = ui.interact(gr, ui.id().with("pr_grid"), Sense::click_and_drag());
                    grid_resp_opt = Some(resp);
                })
            })
            .inner;

        let scroll_offset = scroll_out.state.offset;
        let vis_w = scroll_out.inner_rect.width().min(grid_view_w).max(1.);
        let vis_h = scroll_out.inner_rect.height().min(grid_view_h).max(1.);
        let vis_grid = Rect::from_min_size(scroll_out.inner_rect.min, vec2(vis_w, vis_h));
        self.pr_scroll = scroll_offset;

        // Zoom shortcuts while hovering the grid.
        let hovering_grid = ui
            .ctx()
            .input(|i| i.pointer.hover_pos().is_some_and(|p| vis_grid.contains(p)));
        if hovering_grid {
            let (zoom_delta, wheel_y, ctrl, alt) = ui.ctx().input(|i| {
                (
                    i.zoom_delta(),
                    i.smooth_scroll_delta.y,
                    i.modifiers.command || i.modifiers.ctrl,
                    i.modifiers.alt,
                )
            });
            if (zoom_delta - 1.).abs() > 0.001 {
                self.pr_zoom_x = (self.pr_zoom_x * zoom_delta).clamp(MIN_ZOOM_X, MAX_ZOOM_X);
            } else if alt && wheel_y.abs() > 0.1 {
                self.pr_row_h = (self.pr_row_h + wheel_y * 0.04).clamp(MIN_ROW_H, MAX_ROW_H);
            } else if ctrl && wheel_y.abs() > 0.1 {
                self.pr_zoom_x =
                    (self.pr_zoom_x * (1. + wheel_y * 0.004)).clamp(MIN_ZOOM_X, MAX_ZOOM_X);
            }
        }

        let px_per_tick = self.pr_zoom_x / TICKS_PER_BAR as f32;
        let row_h = self.pr_row_h;

        // Handle pointer interactions on the grid canvas.
        if let Some(grid_resp) = &grid_resp_opt {
            if let Some(hover_pos) = grid_resp.hover_pos()
                && vis_grid.contains(hover_pos)
            {
                hovered_pitch = Some(row_to_pitch((hover_pos.y - gr.top()) / row_h));
                if self.pr_drag.is_none() {
                    if let Some((_, part)) = hit_test_notes(
                        &active_notes,
                        &self.selected_notes,
                        gr,
                        hover_pos,
                        px_per_tick,
                        row_h,
                    ) {
                        match part {
                            HitPart::LeftEdge | HitPart::RightEdge => {
                                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                            }
                            HitPart::Body => {
                                ui.ctx().set_cursor_icon(CursorIcon::Grab);
                            }
                        }
                    } else {
                        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                    }
                }
            }

            if grid_resp.drag_started_by(PointerButton::Primary) {
                let origin = ui
                    .input(|i| i.pointer.press_origin())
                    .or_else(|| grid_resp.interact_pointer_pos());
                if let Some(pos) = origin {
                    let (shift, ctrl) =
                        ui.input(|i| (i.modifiers.shift, i.modifiers.command || i.modifiers.ctrl));
                    if !ctrl
                        && let Some((hit_note, part)) = hit_test_notes(
                            &active_notes,
                            &self.selected_notes,
                            gr,
                            pos,
                            px_per_tick,
                            row_h,
                        )
                    {
                        match part {
                            HitPart::RightEdge => {
                                self.selected_notes.clear();
                                self.selected_notes.insert(hit_note.key());
                                self.pr_drag = Some(PrDrag {
                                    pattern_id: pat_id,
                                    channel_id: ch_id,
                                    kind: PrDragKind::ResizeRight {
                                        key: hit_note.key(),
                                    },
                                });
                            }
                            HitPart::LeftEdge => {
                                self.selected_notes.clear();
                                self.selected_notes.insert(hit_note.key());
                                self.pr_drag = Some(PrDrag {
                                    pattern_id: pat_id,
                                    channel_id: ch_id,
                                    kind: PrDragKind::ResizeLeft {
                                        base_notes: active_notes.clone(),
                                        orig_key: hit_note.key(),
                                    },
                                });
                            }
                            HitPart::Body => {
                                if !self.selected_notes.contains(&hit_note.key()) {
                                    self.selected_notes.clear();
                                    self.selected_notes.insert(hit_note.key());
                                }
                                let selected: Vec<NoteKey> =
                                    self.selected_notes.iter().copied().collect();
                                self.pr_drag = Some(PrDrag {
                                    pattern_id: pat_id,
                                    channel_id: ch_id,
                                    kind: PrDragKind::Move {
                                        base_notes: active_notes.clone(),
                                        selected,
                                        grab_tick: (pos.x - gr.left()) / px_per_tick,
                                        grab_pitch: i32::from(row_to_pitch(
                                            (pos.y - gr.top()) / row_h,
                                        )),
                                        duplicate: shift,
                                        last_audition_pitch: Some(hit_note.pitch),
                                    },
                                });
                            }
                        }
                    } else {
                        let base_selection = if shift {
                            self.selected_notes.clone()
                        } else {
                            self.selected_notes.clear();
                            BTreeSet::new()
                        };
                        self.pr_drag = Some(PrDrag {
                            pattern_id: pat_id,
                            channel_id: ch_id,
                            kind: PrDragKind::Marquee {
                                origin: pos,
                                base_selection,
                            },
                        });
                    }
                }
            }

            if grid_resp.dragged_by(PointerButton::Primary)
                && let (Some(drag), Some(pos)) =
                    (self.pr_drag.clone(), grid_resp.interact_pointer_pos())
                && drag.pattern_id == pat_id
                && drag.channel_id == ch_id
            {
                match drag.kind {
                    PrDragKind::ResizeRight { key } => {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                        let raw_end = (pos.x - gr.left()) / px_per_tick;
                        let end_tick =
                            snap_round_u32(raw_end, self.pr_snap).max(key.0.saturating_add(1));
                        if let Some(new_len) =
                            self.song.resize_note_right(pat_idx, ch_id, key, end_tick)
                        {
                            self.pr_note_ticks = new_len;
                        }
                    }
                    PrDragKind::ResizeLeft {
                        ref base_notes,
                        orig_key,
                    } => {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                        let raw_start = (pos.x - gr.left()) / px_per_tick;
                        let start_tick = snap_round_u32(raw_start, self.pr_snap);
                        if let Some(updated_key) = self
                            .song
                            .resize_note_left_from(pat_idx, ch_id, base_notes, orig_key, start_tick)
                        {
                            self.selected_notes.clear();
                            self.selected_notes.insert(updated_key);
                            if let Some(n) = self.song.patterns[pat_idx]
                                .notes(ch_id)
                                .iter()
                                .find(|n| n.key() == updated_key)
                            {
                                self.pr_note_ticks = n.length;
                            }
                        }
                    }
                    PrDragKind::Move {
                        ref base_notes,
                        ref selected,
                        grab_tick,
                        grab_pitch,
                        duplicate,
                        last_audition_pitch,
                    } => {
                        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                        let cur_tick = (pos.x - gr.left()) / px_per_tick;
                        let cur_pitch = i32::from(row_to_pitch((pos.y - gr.top()) / row_h));
                        let dtick = snap_round_i64(cur_tick - grab_tick, self.pr_snap);
                        let dpitch = cur_pitch - grab_pitch;
                        let moved = self.song.move_notes_from(
                            pat_idx, ch_id, base_notes, selected, dtick, dpitch, duplicate,
                        );
                        self.selected_notes = moved.into_iter().collect();
                        let audition_p = cur_pitch.clamp(0, i32::from(MAX_PITCH)) as u8;
                        if last_audition_pitch != Some(audition_p) {
                            self.audio.audition_live(ch_idx, audition_p, self.velocity);
                            if let Some(active_drag) = &mut self.pr_drag
                                && let PrDragKind::Move {
                                    last_audition_pitch: lp,
                                    ..
                                } = &mut active_drag.kind
                            {
                                *lp = Some(audition_p);
                            }
                        }
                    }
                    PrDragKind::Marquee {
                        origin,
                        ref base_selection,
                    } => {
                        let sel_rect = Rect::from_two_pos(origin, pos);
                        let mut next = base_selection.clone();
                        for n in self.song.patterns[pat_idx].notes(ch_id) {
                            if sel_rect.intersects(note_rect(gr, *n, px_per_tick, row_h)) {
                                next.insert(n.key());
                            }
                        }
                        self.selected_notes = next;
                    }
                }
            }

            if grid_resp.drag_stopped() {
                self.pr_drag = None;
            }

            if grid_resp.double_clicked_by(PointerButton::Primary)
                && let Some(pos) = grid_resp.interact_pointer_pos()
                && let Some((hit_note, _)) = hit_test_notes(
                    &active_notes,
                    &self.selected_notes,
                    gr,
                    pos,
                    px_per_tick,
                    row_h,
                )
            {
                let updated = self
                    .song
                    .toggle_notes_slide(pat_idx, ch_id, &[hit_note.key()]);
                self.selected_notes = updated.into_iter().collect();
            } else if grid_resp.secondary_clicked()
                && let Some(pos) = grid_resp.interact_pointer_pos()
                && let Some((hit_note, _)) = hit_test_notes(
                    &active_notes,
                    &self.selected_notes,
                    gr,
                    pos,
                    px_per_tick,
                    row_h,
                )
            {
                self.song.delete_notes(pat_idx, ch_id, &[hit_note.key()]);
                self.selected_notes.remove(&hit_note.key());
            } else if grid_resp.clicked_by(PointerButton::Primary)
                && let Some(pos) = grid_resp.interact_pointer_pos()
            {
                let shift = ui.input(|i| i.modifiers.shift);
                if let Some((hit_note, _)) = hit_test_notes(
                    &active_notes,
                    &self.selected_notes,
                    gr,
                    pos,
                    px_per_tick,
                    row_h,
                ) {
                    if shift {
                        if !self.selected_notes.remove(&hit_note.key()) {
                            self.selected_notes.insert(hit_note.key());
                        }
                    } else {
                        self.selected_notes.clear();
                        self.selected_notes.insert(hit_note.key());
                        self.pr_note_ticks = hit_note.length;
                        self.audio
                            .audition_live(ch_idx, hit_note.pitch, hit_note.velocity);
                    }
                } else {
                    let tick = snap_floor_u32((pos.x - gr.left()) / px_per_tick, self.pr_snap)
                        .min(pat_ticks.saturating_sub(1));
                    let pitch = row_to_pitch((pos.y - gr.top()) / row_h);
                    let note = Note {
                        tick,
                        pitch,
                        length: self.pr_note_ticks.clamp(1, pat_ticks.saturating_sub(tick)),
                        velocity: self.velocity,
                        pan: 0,
                        slide: self.pr_slide_draw,
                    };
                    self.selected_notes.clear();
                    if let Some(key) = self.song.place_note(pat_idx, ch_id, note) {
                        self.selected_notes.insert(key);
                        self.audio.audition_live(ch_idx, pitch, self.velocity);
                    }
                }
            }
        }

        // Paint the visible grid rows, vertical lines, ghost notes, active notes, marquee and playhead.
        let gp = ui.painter().with_clip_rect(vis_grid);
        let first_row = ((scroll_offset.y) / row_h)
            .floor()
            .clamp(0., (TOTAL_PITCHES - 1) as f32) as usize;
        let last_row = ((scroll_offset.y + vis_h) / row_h)
            .ceil()
            .clamp(0., (TOTAL_PITCHES - 1) as f32) as usize;
        for r in first_row..=last_row {
            let pitch = MAX_PITCH - r as u8;
            let pc = pitch % 12;
            let sharp = SHARP_PCS.contains(&pc);
            let y0 = gr.top() + r as f32 * row_h;
            let row_rect = Rect::from_min_size(pos2(vis_grid.left(), y0), vec2(vis_w, row_h));
            let fill = if hovered_pitch == Some(pitch) {
                ch_color.gamma_multiply(0.11)
            } else if sharp {
                C::from_rgb(24, 26, 33)
            } else if pc == 0 {
                C::from_rgb(41, 44, 56)
            } else {
                C::from_rgb(33, 36, 46)
            };
            gp.rect_filled(row_rect, 0., fill);
            if pc == 0 {
                gp.hline(
                    vis_grid.x_range(),
                    y0 + row_h,
                    Stroke::new(1., C::from_rgb(66, 70, 86)),
                );
            } else {
                gp.hline(
                    vis_grid.x_range(),
                    y0 + row_h,
                    Stroke::new(0.5, C::from_rgb(20, 22, 29)),
                );
            }
        }

        // Vertical grid lines (snap subdivisions, beats, bars).
        let snap_ticks = self.pr_snap.max(1);
        let snap_px = snap_ticks as f32 * px_per_tick;
        let first_tick = ((scroll_offset.x) / px_per_tick).floor().max(0.) as u32;
        let last_tick =
            (((scroll_offset.x + vis_w) / px_per_tick).ceil().max(0.) as u32).min(pat_ticks);
        if snap_px >= 6. {
            let start = (first_tick / snap_ticks) * snap_ticks;
            let mut t = start;
            while t <= last_tick {
                let x = gr.left() + t as f32 * px_per_tick;
                if !t.is_multiple_of(TICKS_PER_BAR as u32) && !t.is_multiple_of(48) {
                    gp.vline(
                        x,
                        vis_grid.y_range(),
                        Stroke::new(0.5, C::from_rgb(42, 45, 58)),
                    );
                }
                t = t.saturating_add(snap_ticks);
            }
        }
        let start_beat = (first_tick / 48) * 48;
        let mut beat_t = start_beat;
        while beat_t <= last_tick {
            let x = gr.left() + beat_t as f32 * px_per_tick;
            if !beat_t.is_multiple_of(TICKS_PER_BAR as u32) {
                gp.vline(
                    x,
                    vis_grid.y_range(),
                    Stroke::new(1., C::from_rgb(56, 60, 74)),
                );
            }
            beat_t = beat_t.saturating_add(48);
        }
        for bar in 0..=pat_bars {
            let x = gr.left() + (bar * TICKS_PER_BAR) as f32 * px_per_tick;
            gp.vline(x, vis_grid.y_range(), Stroke::new(1.5, C::from_gray(92)));
        }

        // Ghost notes from other channels in the active pattern.
        if self.pr_ghosts {
            for other_ch in &self.song.channels {
                if other_ch.id == ch_id {
                    continue;
                }
                let oc = COLORS[other_ch.color % 8].gamma_multiply(0.20);
                for n in self.song.patterns[pat_idx].notes(other_ch.id) {
                    let r = note_rect(gr, *n, px_per_tick, row_h);
                    if !r.intersects(vis_grid) {
                        continue;
                    }
                    gp.rect_filled(r, 2., oc);
                    gp.rect_stroke(
                        r,
                        2.,
                        Stroke::new(0.75, COLORS[other_ch.color % 8].gamma_multiply(0.32)),
                        StrokeKind::Inside,
                    );
                }
            }
        }

        // Active channel notes (unselected -> selected, regular -> slide).
        let mut draw_notes = self.song.patterns[pat_idx].notes(ch_id).to_vec();
        draw_notes.sort_by_key(|n| {
            (
                self.selected_notes.contains(&n.key()),
                n.slide,
                n.tick,
                n.pitch,
            )
        });
        for n in draw_notes {
            let r = note_rect(gr, n, px_per_tick, row_h);
            if !r.intersects(vis_grid) {
                continue;
            }
            let selected = self.selected_notes.contains(&n.key());
            let vel_mix = 0.42 + 0.58 * (f32::from(n.velocity) / 100.);
            let fill = BG.lerp_to_gamma(ch_color, vel_mix);
            gp.rect_filled(r, 2.5, fill);
            if selected {
                gp.rect_stroke(r, 2.5, Stroke::new(1.8, C::WHITE), StrokeKind::Inside);
            } else if n.slide {
                gp.rect_stroke(
                    r,
                    2.5,
                    Stroke::new(1.2, COLORS[4].gamma_multiply(0.95)),
                    StrokeKind::Inside,
                );
            } else {
                gp.rect_stroke(
                    r,
                    2.5,
                    Stroke::new(0.75, BG.gamma_multiply(0.7)),
                    StrokeKind::Inside,
                );
            }
            // Vector rising-triangle icon on slide notes.
            if n.slide && r.width() >= 10. && r.height() >= 7. {
                let sz = (r.height() - 4.).clamp(4., 8.);
                let xr = r.right() - 2.5;
                let yb = r.bottom() - 2.;
                gp.add(Shape::convex_polygon(
                    vec![pos2(xr - sz, yb), pos2(xr, yb), pos2(xr, yb - sz)],
                    C::WHITE.gamma_multiply(0.92),
                    Stroke::NONE,
                ));
            }
            if r.width() >= 28. && r.height() >= 12. {
                let label_right_pad = if n.slide { 11. } else { 2. };
                let text_clip = r
                    .with_max_x((r.right() - label_right_pad).max(r.left() + 2.))
                    .intersect(vis_grid);
                let np = ui.painter().with_clip_rect(text_clip);
                np.text(
                    pos2(r.left() + 3., r.center().y),
                    Align2::LEFT_CENTER,
                    note_name(n.pitch),
                    FontId::monospace(10.),
                    BG,
                );
            }
        }

        // Marquee drag box.
        if let (Some(drag), Some(cur_pos)) = (
            &self.pr_drag,
            grid_resp_opt
                .as_ref()
                .and_then(Response::interact_pointer_pos),
        ) && let PrDragKind::Marquee { origin, .. } = drag.kind
        {
            let mr = Rect::from_two_pos(origin, cur_pos);
            gp.rect_filled(mr, 1., LIME.gamma_multiply(0.12));
            gp.rect_stroke(mr, 1., Stroke::new(1., LIME), StrokeKind::Inside);
        }

        // Playhead inside grid.
        if let Some(s) = play_step {
            let px = gr.left() + s * TICKS_PER_STEP as f32 * px_per_tick;
            gp.vline(px, vis_grid.y_range(), Stroke::new(1.5, LIME));
        }

        // Paint pinned Corner + Ruler using live scroll_offset.x (zero frame lag).
        let corner_p = ui.painter_at(ruler_row_rect);
        corner_p.rect_filled(ruler_row_rect, 2., PANEL);
        corner_p.text(
            ruler_row_rect.center(),
            Align2::CENTER_CENTER,
            "PITCH",
            FontId::monospace(10.),
            DIM,
        );

        let vis_ruler = ruler_rect.with_max_x(ruler_rect.left() + vis_w);
        let rp = ui.painter_at(vis_ruler);
        rp.rect_filled(vis_ruler, 2., PANEL);
        for bar in 0..pat_bars {
            let bx =
                vis_ruler.left() + (bar * TICKS_PER_BAR) as f32 * px_per_tick - scroll_offset.x;
            rp.vline(bx, vis_ruler.y_range(), Stroke::new(1., C::from_gray(92)));
            rp.text(
                pos2(bx + 4., vis_ruler.center().y),
                Align2::LEFT_CENTER,
                format!("{}", bar + 1),
                FontId::monospace(11.),
                TEXT,
            );
            if px_per_bar >= 192. {
                for beat in 1..4 {
                    let btx = bx + beat as f32 * 48. * px_per_tick;
                    rp.vline(
                        btx,
                        (vis_ruler.bottom() - 8.)..=vis_ruler.bottom(),
                        Stroke::new(1., GRID),
                    );
                    if px_per_bar >= 320. {
                        rp.text(
                            pos2(btx + 3., vis_ruler.center().y),
                            Align2::LEFT_CENTER,
                            format!("{}.{}", bar + 1, beat + 1),
                            FontId::monospace(10.),
                            DIM,
                        );
                    }
                }
            }
        }
        let end_x = vis_ruler.left() + pat_ticks as f32 * px_per_tick - scroll_offset.x;
        rp.vline(
            end_x,
            vis_ruler.y_range(),
            Stroke::new(1.5, COLORS[4].gamma_multiply(0.7)),
        );
        if let Some(s) = play_step {
            let px = vis_ruler.left() + s * TICKS_PER_STEP as f32 * px_per_tick - scroll_offset.x;
            rp.add(Shape::convex_polygon(
                vec![
                    pos2(px - 5., vis_ruler.top() + 2.),
                    pos2(px + 5., vis_ruler.top() + 2.),
                    pos2(px, vis_ruler.bottom() - 1.),
                ],
                LIME,
                Stroke::NONE,
            ));
        }
        let ruler_resp = ui.interact(vis_ruler, ui.id().with("pr_ruler"), Sense::click());
        if ruler_resp.clicked()
            && self.pattern_mode
            && let Some(pos) = ruler_resp.interact_pointer_pos()
        {
            let tick = ((pos.x - vis_ruler.left() + scroll_offset.x) / px_per_tick).max(0.);
            let rel = (tick / pat_ticks.max(1) as f32).clamp(0., 0.999);
            self.audio.seek(rel);
        }

        // Paint pinned Piano Keys using live scroll_offset.y (zero frame lag).
        let kp = ui.painter_at(keys_rect);
        kp.rect_filled(keys_rect, 2., BG);
        for r in first_row..=last_row {
            let pitch = MAX_PITCH - r as u8;
            let pc = pitch % 12;
            let sharp = SHARP_PCS.contains(&pc);
            let y0 = keys_rect.top() + r as f32 * row_h - scroll_offset.y;
            let kr = Rect::from_min_size(pos2(keys_rect.left(), y0), vec2(KEY_W - 4., row_h - 0.5));
            let held = self
                .held_keys
                .values()
                .any(|&(l, p)| l == ch_idx && p == pitch);
            let fill = if held {
                ch_color
            } else if hovered_pitch == Some(pitch) {
                ch_color.gamma_multiply(0.35)
            } else if sharp {
                C::from_rgb(26, 28, 36)
            } else {
                C::from_rgb(198, 204, 218)
            };
            kp.rect_filled(kr, 2., fill);
            if pc == 0 || row_h >= 15. || hovered_pitch == Some(pitch) || held {
                let text_col = if held || (!sharp && hovered_pitch != Some(pitch)) {
                    BG
                } else {
                    TEXT
                };
                kp.text(
                    pos2(kr.right() - 4., kr.center().y),
                    Align2::RIGHT_CENTER,
                    note_name(pitch),
                    FontId::monospace(if row_h >= 14. { 10. } else { 9. }),
                    text_col,
                );
            }
        }
        let keys_resp = ui.interact(keys_rect, ui.id().with("pr_keys"), Sense::click());
        if keys_resp.clicked()
            && let Some(pos) = keys_resp.interact_pointer_pos()
        {
            let pitch = row_to_pitch((pos.y - keys_rect.top() + scroll_offset.y) / row_h);
            self.audio.audition_live(ch_idx, pitch, self.velocity);
        }

        // Bottom row: synchronized per-note Velocity / Pan lane.
        ui.add_space(3.);
        ui.horizontal_top(|ui| {
            let (lh, _) = ui.allocate_exact_size(vec2(KEY_W, LANE_H), Sense::hover());
            let lp_hdr = ui.painter_at(lh);
            lp_hdr.rect_filled(lh, 4., PANEL);
            let (top_lbl, bot_lbl, title) = match self.pr_lane {
                NoteLane::Velocity => ("100", "1", "VEL"),
                NoteLane::Pan => ("R", "L", "PAN"),
            };
            lp_hdr.text(
                pos2(lh.right() - 5., lh.top() + 9.),
                Align2::RIGHT_CENTER,
                top_lbl,
                FontId::monospace(9.),
                DIM,
            );
            lp_hdr.text(
                pos2(lh.left() + 6., lh.center().y),
                Align2::LEFT_CENTER,
                title,
                FontId::monospace(10.),
                TEXT,
            );
            if self.pr_lane == NoteLane::Pan {
                lp_hdr.text(
                    pos2(lh.right() - 5., lh.center().y),
                    Align2::RIGHT_CENTER,
                    "C",
                    FontId::monospace(9.),
                    DIM,
                );
            }
            lp_hdr.text(
                pos2(lh.right() - 5., lh.bottom() - 9.),
                Align2::RIGHT_CENTER,
                bot_lbl,
                FontId::monospace(9.),
                DIM,
            );

            let (lane_rect, lane_resp) =
                ui.allocate_exact_size(vec2(vis_w, LANE_H), Sense::click_and_drag());
            let lp = ui.painter_at(lane_rect);
            lp.rect_filled(lane_rect, 4., BG);
            let mid_y = lane_rect.center().y;
            if self.pr_lane == NoteLane::Pan {
                lp.hline(
                    lane_rect.x_range(),
                    mid_y,
                    Stroke::new(1., C::from_rgb(68, 72, 88)),
                );
            }
            let mut beat_t = start_beat;
            while beat_t <= last_tick {
                let x = lane_rect.left() + beat_t as f32 * px_per_tick - scroll_offset.x;
                if !beat_t.is_multiple_of(TICKS_PER_BAR as u32) {
                    lp.vline(x, lane_rect.y_range(), Stroke::new(0.75, GRID));
                }
                beat_t = beat_t.saturating_add(48);
            }
            for bar in 0..=pat_bars {
                let x =
                    lane_rect.left() + (bar * TICKS_PER_BAR) as f32 * px_per_tick - scroll_offset.x;
                lp.vline(x, lane_rect.y_range(), Stroke::new(1.25, C::from_gray(84)));
            }

            // Lane edit interactions (click/drag sweep; double-click resets Pan to 0).
            if lane_resp.double_clicked_by(PointerButton::Primary)
                && self.pr_lane == NoteLane::Pan
                && let Some(pos) = lane_resp.interact_pointer_pos()
            {
                let notes = self.song.patterns[pat_idx].notes_mut(ch_id);
                for n in notes.iter_mut() {
                    let sx = lane_rect.left() + n.tick as f32 * px_per_tick - scroll_offset.x;
                    if (sx - pos.x).abs() <= 8. {
                        n.pan = 0;
                    }
                }
            } else if (lane_resp.clicked_by(PointerButton::Primary)
                || lane_resp.dragged_by(PointerButton::Primary))
                && let Some(pos) = lane_resp.interact_pointer_pos()
            {
                let delta = if lane_resp.dragged_by(PointerButton::Primary) {
                    lane_resp.drag_delta()
                } else {
                    Vec2::ZERO
                };
                let prev = pos - delta;
                let x_lo = prev.x.min(pos.x) - 6.;
                let x_hi = prev.x.max(pos.x) + 6.;
                let sel_set = &self.selected_notes;
                let notes = self.song.patterns[pat_idx].notes_mut(ch_id);
                let any_selected_hit = notes.iter().any(|n| {
                    let sx = lane_rect.left() + n.tick as f32 * px_per_tick - scroll_offset.x;
                    sx >= x_lo && sx <= x_hi && sel_set.contains(&n.key())
                });
                for n in notes.iter_mut() {
                    let sx = lane_rect.left() + n.tick as f32 * px_per_tick - scroll_offset.x;
                    if sx < x_lo || sx > x_hi {
                        continue;
                    }
                    if any_selected_hit && !sel_set.contains(&n.key()) {
                        continue;
                    }
                    let y = if (pos.x - prev.x).abs() > 1. {
                        let t = ((sx - prev.x) / (pos.x - prev.x)).clamp(0., 1.);
                        prev.y + (pos.y - prev.y) * t
                    } else {
                        pos.y
                    };
                    match self.pr_lane {
                        NoteLane::Velocity => {
                            let frac = ((lane_rect.bottom() - 2. - y) / (lane_rect.height() - 8.))
                                .clamp(0., 1.);
                            n.velocity = (frac * 100.).round().clamp(1., 100.) as u8;
                        }
                        NoteLane::Pan => {
                            let frac = ((lane_rect.bottom() - 5. - y) / (lane_rect.height() - 10.))
                                .clamp(0., 1.);
                            n.pan = ((frac * 200.) - 100.).round().clamp(-100., 100.) as i8;
                        }
                    }
                }
            }

            // Paint one stem + cap per note in the active channel.
            let mut lane_notes = self.song.patterns[pat_idx].notes(ch_id).to_vec();
            lane_notes.sort_by_key(|n| (self.selected_notes.contains(&n.key()), n.tick, n.pitch));
            for n in lane_notes {
                let sx = lane_rect.left() + n.tick as f32 * px_per_tick - scroll_offset.x;
                if sx < lane_rect.left() - 8. || sx > lane_rect.right() + 8. {
                    continue;
                }
                let selected = self.selected_notes.contains(&n.key());
                let stem_color = if selected {
                    ch_color
                } else {
                    ch_color.gamma_multiply(0.75)
                };
                let cap_color = if selected { C::WHITE } else { ch_color };
                match self.pr_lane {
                    NoteLane::Velocity => {
                        let top_y = lane_rect.bottom()
                            - (f32::from(n.velocity) / 100.) * (lane_rect.height() - 8.)
                            - 2.;
                        lp.vline(
                            sx,
                            top_y..=lane_rect.bottom() - 2.,
                            Stroke::new(2.5, stem_color),
                        );
                        lp.circle_filled(
                            pos2(sx, top_y),
                            if selected { 4. } else { 3. },
                            cap_color,
                        );
                    }
                    NoteLane::Pan => {
                        let norm = (f32::from(n.pan) + 100.) / 200.;
                        let y = lane_rect.bottom() - 5. - norm * (lane_rect.height() - 10.);
                        lp.vline(
                            sx,
                            y.min(mid_y)..=y.max(mid_y),
                            Stroke::new(2.5, stem_color),
                        );
                        lp.circle_filled(pos2(sx, y), if selected { 4. } else { 3. }, cap_color);
                    }
                }
            }

            if let Some(s) = play_step {
                let px =
                    lane_rect.left() + s * TICKS_PER_STEP as f32 * px_per_tick - scroll_offset.x;
                lp.vline(px, lane_rect.y_range(), Stroke::new(1.5, LIME));
            }
        });
    }
}
