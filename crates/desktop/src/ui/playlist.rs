use super::*;
use oxyloops_song::{
    AudioClip, AutoPoint, AutomationClip, AutomationTarget, Clip, MAX_AUDIO_ASSETS,
    MAX_AUDIO_CLIPS, MAX_AUTO_CLIPS, MAX_AUTO_POINTS, MAX_CLIPS, MAX_FADER, MAX_PLAYLIST_TRACKS,
    MAX_SONG_BARS, Pattern, Song, StretchMode, TICKS_PER_BAR, TICKS_PER_STEP, effects, stretch,
};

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

#[derive(Clone, Copy, Debug)]
pub(crate) enum AutoDrag {
    Move {
        clip_id: u32,
        grab_step_offset: isize,
    },
    ResizeRight {
        clip_id: u32,
    },
    Point {
        clip_id: u32,
        point_idx: usize,
    },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum AudioDragKind {
    Move {
        grab_tick_offset: isize,
    },
    ResizeLeft {
        orig_start_tick: usize,
        orig_end_tick: usize,
        orig_offset_frames: usize,
    },
    ResizeRight,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct AudioDrag {
    pub(crate) clip_id: u32,
    pub(crate) kind: AudioDragKind,
}

enum AudioAction {
    ToggleMute(u32),
    ToggleStretch(u32),
    FitBars(u32, usize),
    SetMixerTrack(u32, u32),
    ResetGainFades(u32),
    Delete(u32),
}

enum AutoAction {
    ToggleMute(u32),
    ResetFlat(u32),
    Delete(u32),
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
        let mut auto_action: Option<AutoAction> = None;
        let mut audio_action: Option<AudioAction> = None;
        let mut create_auto: Option<(AutomationTarget, f32)> = None;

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

            // Universal automation clip creator menu.
            let can_auto = self.song.auto_clips.len() < MAX_AUTO_CLIPS;
            ui.add_enabled_ui(can_auto, |ui| {
                ui.menu_button("+ Auto", |ui| {
                    let ch = &self.song.channels[self.channel];
                    ui.label(
                        RichText::new(format!("Channel: {}", ch.name))
                            .small()
                            .color(DIM),
                    );
                    if ui.button("Channel Volume").clicked() {
                        create_auto = Some((
                            AutomationTarget::ChannelLevel { channel_id: ch.id },
                            f32::from(ch.level) / f32::from(MAX_FADER),
                        ));
                        ui.close_menu();
                    }
                    if ui.button("Channel Pan").clicked() {
                        create_auto = Some((
                            AutomationTarget::ChannelPan { channel_id: ch.id },
                            (f32::from(ch.pan) + 100.) / 200.,
                        ));
                        ui.close_menu();
                    }
                    if ch.generator == Generator::Synth {
                        if ui.button("Synth Cutoff").clicked() {
                            let hz = f32::from(ch.synth.filter.cutoff).clamp(60., 18_000.);
                            let norm = (hz / 60.).ln() / (18_000f32 / 60.).ln();
                            create_auto = Some((
                                AutomationTarget::SynthCutoff { channel_id: ch.id },
                                norm.clamp(0., 1.),
                            ));
                            ui.close_menu();
                        }
                        if ui.button("Synth Resonance").clicked() {
                            create_auto = Some((
                                AutomationTarget::SynthResonance { channel_id: ch.id },
                                (f32::from(ch.synth.filter.resonance) / 90.).clamp(0., 1.),
                            ));
                            ui.close_menu();
                        }
                    }
                    if ch.generator == Generator::Plugin
                        && ch.sample.is_none()
                        && let Some(spec) = &ch.plugin
                    {
                        for p in &spec.params {
                            if ui.button(&p.name).clicked() {
                                create_auto = Some((
                                    AutomationTarget::ChannelPluginParam {
                                        channel_id: ch.id,
                                        param_id: p.id,
                                    },
                                    p.normalized(),
                                ));
                                ui.close_menu();
                            }
                        }
                    }
                    ui.separator();
                    ui.menu_button("Mixer Tracks", |ui| {
                        for (ti, trk) in self.song.mixer_tracks.iter().enumerate() {
                            ui.menu_button(format!("{}: {}", ti + 1, trk.name), |ui| {
                                if ui.button("Track Volume").clicked() {
                                    create_auto = Some((
                                        AutomationTarget::TrackLevel { track_id: trk.id },
                                        f32::from(trk.level) / f32::from(MAX_FADER),
                                    ));
                                    ui.close_menu();
                                }
                                if ui.button("Track Pan").clicked() {
                                    create_auto = Some((
                                        AutomationTarget::TrackPan { track_id: trk.id },
                                        (f32::from(trk.pan) + 100.) / 200.,
                                    ));
                                    ui.close_menu();
                                }
                                for send in &trk.sends {
                                    let dst_name = self
                                        .song
                                        .mixer_tracks
                                        .iter()
                                        .find(|t| t.id == send.to_track)
                                        .map_or("Track", |t| t.name.as_str());
                                    if ui.button(format!("Send -> {dst_name}")).clicked() {
                                        create_auto = Some((
                                            AutomationTarget::TrackSend {
                                                track_id: trk.id,
                                                to_track: send.to_track,
                                            },
                                            f32::from(send.amount) * 0.01,
                                        ));
                                        ui.close_menu();
                                    }
                                }
                                for (si, slot) in trk.inserts.slots.iter().enumerate() {
                                    if let oxyloops_song::effects::Effect::Plugin(spec) =
                                        &slot.effect
                                    {
                                        if spec.params.is_empty() {
                                            continue;
                                        }
                                        ui.menu_button(
                                            format!("S{} {}", si + 1, slot.effect.short_label()),
                                            |ui| {
                                                for p in &spec.params {
                                                    if ui.button(&p.name).clicked() {
                                                        create_auto = Some((
                                                            AutomationTarget::InsertPluginParam {
                                                                track_id: trk.id,
                                                                slot: si as u8,
                                                                param_id: p.id,
                                                            },
                                                            p.normalized(),
                                                        ));
                                                        ui.close_menu();
                                                    }
                                                }
                                            },
                                        );
                                        continue;
                                    }
                                    let params = effects::automatable_params(&slot.effect);
                                    if params.is_empty() {
                                        continue;
                                    }
                                    ui.menu_button(
                                        format!("S{} {}", si + 1, slot.effect.short_label()),
                                        |ui| {
                                            for &(param, label) in params {
                                                if ui.button(label).clicked() {
                                                    create_auto = Some((
                                                        AutomationTarget::InsertParam {
                                                            track_id: trk.id,
                                                            slot: si as u8,
                                                            param,
                                                        },
                                                        0.5,
                                                    ));
                                                    ui.close_menu();
                                                }
                                            }
                                        },
                                    );
                                }
                            });
                        }
                    });
                    ui.separator();
                    if ui.button("Master Volume").clicked() {
                        create_auto = Some((
                            AutomationTarget::MasterLevel,
                            f32::from(self.song.master) / f32::from(MAX_FADER),
                        ));
                        ui.close_menu();
                    }
                });
            });

            let can_audio = self.song.audio_assets.len() < MAX_AUDIO_ASSETS
                && self.song.audio_clips.len() < MAX_AUDIO_CLIPS;
            if ui
                .add_enabled(can_audio, Button::new("+ Audio"))
                .on_hover_text("Import WAV audio clip (up to 180 s) onto Playlist")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("WAV audio", &["wav"])
                    .pick_file()
            {
                self.import_audio_asset(path);
            }

            ui.toggle_value(&mut self.automate, "Vol auto")
                .on_hover_text("Toggle legacy bar volume curve");

            if self.selected_audio_clip.is_none() {
                ui.separator();
                if let Some(auto_id) = self.selected_auto_clip
                    && let Some(auto_idx) =
                        self.song.auto_clips.iter().position(|c| c.id == auto_id)
                {
                    let a_muted = self.song.auto_clips[auto_idx].muted;
                    let mute_btn = if a_muted {
                        accent("Muted", COLORS[4])
                    } else {
                        Button::new("Mute")
                    };
                    if ui
                        .add(mute_btn)
                        .on_hover_text("Mute or unmute automation clip")
                        .clicked()
                    {
                        auto_action = Some(AutoAction::ToggleMute(auto_id));
                    }
                    if let Some(first_pt) = self.song.auto_clips[auto_idx].points.first() {
                        let mut tension = first_pt.tension;
                        ui.label("Tens");
                        if ui
                            .add(Slider::new(&mut tension, -1.0..=1.0).max_decimals(2))
                            .on_hover_text("Segment curve tension (0 = linear)")
                            .changed()
                        {
                            for pt in &mut self.song.auto_clips[auto_idx].points {
                                pt.tension = tension;
                            }
                        }
                    }
                    if ui
                        .button("Del")
                        .on_hover_text("Delete selected automation clip (Delete)")
                        .clicked()
                    {
                        auto_action = Some(AutoAction::Delete(auto_id));
                    }
                } else {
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
                }
            }
        });

        if let Some(ac_id) = self.selected_audio_clip
            && let Some(ac_idx) = self.song.audio_clips.iter().position(|c| c.id == ac_id)
        {
            ui.add_space(2.);
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(DIM, "Audio clip");
                let cur_trk = self.song.audio_clips[ac_idx].mixer_track;
                let cur_idx = self.song.mixer_track_index(cur_trk).unwrap_or(0);
                ComboBox::from_id_salt("audio_clip_trk")
                    .width(58.)
                    .selected_text(format!("T{}", cur_idx + 1))
                    .show_ui(ui, |ui| {
                        for (ti, t) in self.song.mixer_tracks.iter().enumerate() {
                            if ui
                                .selectable_label(
                                    cur_trk == t.id,
                                    format!("T{} {}", ti + 1, t.name),
                                )
                                .clicked()
                            {
                                audio_action = Some(AudioAction::SetMixerTrack(ac_id, t.id));
                            }
                        }
                    });
                ui.label("Gain");
                ui.add(
                    DragValue::new(&mut self.song.audio_clips[ac_idx].gain)
                        .range(0..=MAX_FADER)
                        .suffix("%"),
                );
                let is_stretched =
                    self.song.audio_clips[ac_idx].stretch_mode == StretchMode::Stretch;
                let wsola_btn = if is_stretched {
                    accent("WSOLA", COLORS[4])
                } else {
                    Button::new("WSOLA")
                };
                if ui
                    .add(wsola_btn)
                    .on_hover_text("Pitch-independent WSOLA time stretching")
                    .clicked()
                {
                    audio_action = Some(AudioAction::ToggleStretch(ac_id));
                }
                ui.label("Ratio");
                ui.add(
                    DragValue::new(&mut self.song.audio_clips[ac_idx].stretch_ratio)
                        .range(stretch::MIN_STRETCH_RATIO..=stretch::MAX_STRETCH_RATIO)
                        .speed(0.01)
                        .max_decimals(2)
                        .suffix("x"),
                );
                ui.label("Pitch");
                ui.add(
                    DragValue::new(&mut self.song.audio_clips[ac_idx].pitch_semitones)
                        .range(-stretch::MAX_PITCH_SEMITONES..=stretch::MAX_PITCH_SEMITONES)
                        .suffix(" st"),
                );
                for bars in [1usize, 2, 4] {
                    if ui
                        .small_button(format!("Fit {bars}b"))
                        .on_hover_text(format!("Stretch clip to fit {bars} bar(s) at project BPM"))
                        .clicked()
                    {
                        audio_action = Some(AudioAction::FitBars(ac_id, bars));
                    }
                }
                let muted = self.song.audio_clips[ac_idx].muted;
                let mute_btn = if muted {
                    accent("Muted", COLORS[4])
                } else {
                    Button::new("Mute")
                };
                if ui.add(mute_btn).clicked() {
                    audio_action = Some(AudioAction::ToggleMute(ac_id));
                }
                if ui.button("Del").clicked() {
                    audio_action = Some(AudioAction::Delete(ac_id));
                }
            });
        }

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
                                        self.selected_auto_clip = None;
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
                                        self.selected_auto_clip = None;
                                        clip_interacted = true;
                                    }
                                }

                                // Right-edge resize / tile drag.
                                if let Some(rr) = &right_resp {
                                    if rr.drag_started() {
                                        self.selected_clip = Some(c.id);
                                        self.selected_auto_clip = None;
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
                                        self.selected_auto_clip = None;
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
                                        self.selected_auto_clip = None;
                                    clip_interacted = true;
                                } else if body_resp.clicked() {
                                    clip_interacted = true;
                                    self.selected_clip = Some(c.id);
                                        self.selected_auto_clip = None;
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

                            // Render universal automation clips on playlist tracks.
                            let mut auto_draw_order: Vec<AutomationClip> =
                                self.song.auto_clips.clone();
                            auto_draw_order
                                .sort_by_key(|a| Some(a.id) == self.selected_auto_clip);
                            for a in auto_draw_order {
                                let t_muted = self
                                    .song
                                    .playlist_tracks
                                    .get(a.track)
                                    .is_some_and(|t| t.mute);
                                let base_color = COLORS[a.color % 8];
                                let tint = if !a.muted && !t_muted {
                                    base_color
                                } else {
                                    DIM
                                };
                                let selected = self.selected_auto_clip == Some(a.id);
                                let x0 = gr.left() + a.start_step as f32 * px_per_step;
                                let x1 = gr.left()
                                    + (a.start_step + a.length_steps) as f32 * px_per_step;
                                let y0 = gr.top() + RULER_H + a.track as f32 * ROW_H + 2.;
                                let rect =
                                    Rect::from_min_max(pos2(x0, y0), pos2(x1, y0 + ROW_H - 5.));
                                let header_h = 11.;
                                let header_rect = Rect::from_min_max(
                                    rect.min,
                                    pos2(rect.right(), rect.top() + header_h),
                                );
                                let body_rect = Rect::from_min_max(
                                    pos2(rect.left(), rect.top() + header_h),
                                    rect.max,
                                );

                                let body_resp = ui.interact(
                                    body_rect,
                                    ui.id().with(("auto_body", a.id)),
                                    Sense::click(),
                                );
                                let head_resp = ui.interact(
                                    header_rect,
                                    ui.id().with(("auto_head", a.id)),
                                    Sense::click_and_drag(),
                                );
                                let right_resp = if rect.width() >= 14. {
                                    let edge_w = (rect.width() * 0.15).clamp(4., 8.);
                                    Some(ui.interact(
                                        Rect::from_min_max(
                                            pos2(rect.right() - edge_w, rect.top()),
                                            rect.max,
                                        ),
                                        ui.id().with(("auto_r", a.id)),
                                        Sense::click_and_drag(),
                                    ))
                                } else {
                                    None
                                };

                                let ap = ui.painter().with_clip_rect(ui.clip_rect().intersect(gr));
                                ap.rect_filled(
                                    rect,
                                    3.,
                                    PANEL.lerp_to_gamma(tint, if a.muted { 0.10 } else { 0.18 }),
                                );
                                ap.rect_filled(header_rect, 2., tint.gamma_multiply(0.55));
                                if rect.width() >= 20. {
                                    let caption = if a.muted {
                                        format!("{} [M]", a.name)
                                    } else {
                                        a.name.clone()
                                    };
                                    let tp = ui.painter().with_clip_rect(
                                        header_rect
                                            .shrink2(vec2(3., 0.))
                                            .intersect(ui.clip_rect()),
                                    );
                                    tp.text(
                                        pos2(header_rect.left() + 3., header_rect.center().y),
                                        Align2::LEFT_CENTER,
                                        caption,
                                        FontId::proportional(9.5),
                                        if selected { BG } else { TEXT },
                                    );
                                }

                                // Curve plot area inside lower body of the clip.
                                let plot = body_rect.shrink2(vec2(2., 2.));
                                let start_tick = (a.start_step * TICKS_PER_STEP) as f32;
                                let len_ticks = (a.length_steps * TICKS_PER_STEP).max(1) as f32;
                                let samples = ((plot.width() / 6.).ceil() as usize).clamp(16, 64);
                                let mut curve_pts = Vec::with_capacity(samples);
                                let mut active_eval = a.clone();
                                active_eval.muted = false;
                                for s_i in 0..samples {
                                    let u = s_i as f32 / (samples - 1) as f32;
                                    let abs_t = start_tick + (u * (len_ticks - 0.01)).max(0.);
                                    let val = active_eval.eval_at_tick(abs_t).unwrap_or(0.);
                                    let px = plot.left() + u * plot.width();
                                    let py = plot.bottom() - val * plot.height();
                                    curve_pts.push(pos2(px, py));
                                }
                                for pair in curve_pts.windows(2) {
                                    let poly = vec![
                                        pair[0],
                                        pair[1],
                                        pos2(pair[1].x, plot.bottom()),
                                        pos2(pair[0].x, plot.bottom()),
                                    ];
                                    ap.add(Shape::convex_polygon(
                                        poly,
                                        tint.gamma_multiply(0.18),
                                        Stroke::NONE,
                                    ));
                                }
                                ap.add(Shape::line(curve_pts, Stroke::new(1.5, tint)));

                                // Breakpoint handles: drag to move, right-click to delete.
                                let mut pt_interacted = false;
                                let mut remove_pt: Option<usize> = None;
                                for (p_idx, pt) in a.points.iter().enumerate() {
                                    let px = plot.left()
                                        + (pt.tick as f32 / len_ticks).clamp(0., 1.) * plot.width();
                                    let py = plot.bottom() - pt.value.clamp(0., 1.) * plot.height();
                                    let center = pos2(px, py);
                                    let hit = Rect::from_center_size(center, vec2(10., 10.));
                                    let pr = ui.interact(
                                        hit,
                                        ui.id().with(("auto_pt", a.id, p_idx)),
                                        Sense::click_and_drag(),
                                    );
                                    if pr.secondary_clicked() && a.points.len() > 1 {
                                        remove_pt = Some(p_idx);
                                        pt_interacted = true;
                                        clip_interacted = true;
                                    }
                                    if pr.drag_started() || pr.clicked() {
                                        self.selected_auto_clip = Some(a.id);
                                        self.selected_clip = None;
                                        if pr.drag_started() {
                                            self.auto_drag = Some(AutoDrag::Point {
                                                clip_id: a.id,
                                                point_idx: p_idx,
                                            });
                                        }
                                        pt_interacted = true;
                                        clip_interacted = true;
                                    }
                                    if pr.dragged()
                                        && let (Some(AutoDrag::Point { clip_id, point_idx }), Some(pos)) =
                                            (self.auto_drag, pr.interact_pointer_pos())
                                        && clip_id == a.id
                                        && point_idx == p_idx
                                        && let Some(target) = self
                                            .song
                                            .auto_clips
                                            .iter_mut()
                                            .find(|c| c.id == a.id)
                                    {
                                        let max_t = (target.length_steps * TICKS_PER_STEP) as u32;
                                        let min_t = if p_idx > 0 {
                                            target.points[p_idx - 1].tick
                                        } else {
                                            0
                                        };
                                        let upper_t = if p_idx + 1 < target.points.len() {
                                            target.points[p_idx + 1].tick
                                        } else {
                                            max_t
                                        };
                                        let new_t = (((pos.x - plot.left()) / plot.width().max(1.))
                                            .clamp(0., 1.)
                                            * max_t as f32)
                                            .round() as u32;
                                        let new_v = ((plot.bottom() - pos.y)
                                            / plot.height().max(1.))
                                        .clamp(0., 1.);
                                        if let Some(mp) = target.points.get_mut(p_idx) {
                                            mp.tick = new_t.clamp(min_t, upper_t);
                                            mp.value = new_v;
                                        }
                                        pt_interacted = true;
                                        clip_interacted = true;
                                    }
                                    if pr.drag_stopped() {
                                        self.auto_drag = None;
                                        clip_interacted = true;
                                    }
                                    let is_hot = pr.hovered() || pr.dragged();
                                    ap.circle_filled(
                                        center,
                                        if is_hot || selected { 4.2 } else { 3.2 },
                                        if is_hot { TEXT } else { tint },
                                    );
                                    ap.circle_stroke(center, 3.8, Stroke::new(1., BG));
                                }
                                if let Some(rm) = remove_pt
                                    && let Some(target) =
                                        self.song.auto_clips.iter_mut().find(|c| c.id == a.id)
                                    && target.points.len() > 1
                                {
                                    target.points.remove(rm);
                                }

                                // Right-edge resize scaling breakpoints proportionally.
                                if let Some(rr) = &right_resp {
                                    if rr.hovered() || rr.dragged() {
                                        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                                    }
                                    if rr.drag_started() {
                                        self.selected_auto_clip = Some(a.id);
                                        self.selected_clip = None;
                                        self.auto_drag =
                                            Some(AutoDrag::ResizeRight { clip_id: a.id });
                                        clip_interacted = true;
                                    }
                                    if rr.dragged()
                                        && let (Some(AutoDrag::ResizeRight { clip_id }), Some(pos)) =
                                            (self.auto_drag, rr.interact_pointer_pos())
                                        && clip_id == a.id
                                        && let Some(target) = self
                                            .song
                                            .auto_clips
                                            .iter_mut()
                                            .find(|c| c.id == a.id)
                                    {
                                        let end_step = snap_round(
                                            (pos.x - gr.left()) / px_per_step,
                                            self.playlist_snap,
                                        );
                                        let max_end = MAX_SONG_BARS * STEPS;
                                        let min_end = (target.start_step + 1).min(max_end);
                                        let new_len =
                                            end_step.clamp(min_end, max_end) - target.start_step;
                                        if new_len != target.length_steps && new_len > 0 {
                                            let old_max =
                                                (target.length_steps * TICKS_PER_STEP).max(1)
                                                    as f64;
                                            let new_max_u = (new_len * TICKS_PER_STEP) as u32;
                                            let new_max = new_max_u as f64;
                                            let last_i = target.points.len().saturating_sub(1);
                                            for (pi, pt) in target.points.iter_mut().enumerate() {
                                                if pi == 0 && pt.tick == 0 {
                                                    pt.tick = 0;
                                                } else if pi == last_i
                                                    && pt.tick == old_max as u32
                                                {
                                                    pt.tick = new_max_u;
                                                } else {
                                                    pt.tick = ((pt.tick as f64 * new_max / old_max)
                                                        .round()
                                                        as u32)
                                                        .min(new_max_u);
                                                }
                                            }
                                            target.length_steps = new_len;
                                            self.song.bars = self.song.bars.max(
                                                (target.start_step + new_len)
                                                    .div_ceil(STEPS)
                                                    .min(MAX_SONG_BARS),
                                            );
                                        }
                                        clip_interacted = true;
                                    }
                                    if rr.drag_stopped() {
                                        self.auto_drag = None;
                                        clip_interacted = true;
                                    }
                                }

                                // Header move drag & selection.
                                if head_resp.drag_started()
                                    && let Some(pos) = head_resp.interact_pointer_pos()
                                {
                                    let pointer_step =
                                        ((pos.x - gr.left()) / px_per_step).floor() as isize;
                                    let grab_offset = pointer_step - a.start_step as isize;
                                    self.selected_auto_clip = Some(a.id);
                                    self.selected_clip = None;
                                    self.auto_drag = Some(AutoDrag::Move {
                                        clip_id: a.id,
                                        grab_step_offset: grab_offset,
                                    });
                                    clip_interacted = true;
                                }
                                if head_resp.dragged()
                                    && let (
                                        Some(AutoDrag::Move {
                                            clip_id,
                                            grab_step_offset,
                                        }),
                                        Some(pos),
                                    ) = (self.auto_drag, head_resp.interact_pointer_pos())
                                    && clip_id == a.id
                                    && let Some(target) = self
                                        .song
                                        .auto_clips
                                        .iter_mut()
                                        .find(|c| c.id == a.id)
                                {
                                    let raw = ((pos.x - gr.left()) / px_per_step).floor() as isize
                                        - grab_step_offset;
                                    let dest_step =
                                        snap_round(raw.max(0) as f32, self.playlist_snap);
                                    let dest_track = (((pos.y - gr.top() - RULER_H) / ROW_H).floor()
                                        as isize)
                                        .clamp(0, track_count.saturating_sub(1) as isize)
                                        as usize;
                                    let max_start =
                                        (MAX_SONG_BARS * STEPS).saturating_sub(target.length_steps);
                                    target.start_step = dest_step.min(max_start);
                                    target.track = dest_track;
                                    self.song.bars = self.song.bars.max(
                                        (target.start_step + target.length_steps)
                                            .div_ceil(STEPS)
                                            .min(MAX_SONG_BARS),
                                    );
                                    clip_interacted = true;
                                }
                                if head_resp.drag_stopped() {
                                    self.auto_drag = None;
                                    clip_interacted = true;
                                }
                                if head_resp.clicked() || head_resp.secondary_clicked() {
                                    self.selected_auto_clip = Some(a.id);
                                    self.selected_clip = None;
                                    clip_interacted = true;
                                }

                                // Double-click body to insert a new breakpoint.
                                if !pt_interacted && body_resp.double_clicked()
                                    && let Some(pos) = body_resp.interact_pointer_pos()
                                    && let Some(target) = self
                                        .song
                                        .auto_clips
                                        .iter_mut()
                                        .find(|c| c.id == a.id)
                                    && target.points.len() < MAX_AUTO_POINTS
                                {
                                    let max_t = (target.length_steps * TICKS_PER_STEP) as u32;
                                    let tick = (((pos.x - plot.left()) / plot.width().max(1.))
                                        .clamp(0., 1.)
                                        * max_t as f32)
                                        .round() as u32;
                                    let value = ((plot.bottom() - pos.y) / plot.height().max(1.))
                                        .clamp(0., 1.);
                                    target.points.push(AutoPoint {
                                        tick: tick.min(max_t),
                                        value,
                                        tension: 0.,
                                    });
                                    target.points.sort_by_key(|p| p.tick);
                                    self.selected_auto_clip = Some(a.id);
                                    self.selected_clip = None;
                                    clip_interacted = true;
                                } else if !pt_interacted
                                    && (body_resp.clicked() || body_resp.secondary_clicked())
                                {
                                    self.selected_auto_clip = Some(a.id);
                                    self.selected_clip = None;
                                    clip_interacted = true;
                                }

                                body_resp.context_menu(|ui| {
                                    let ml = if a.muted { "Unmute" } else { "Mute" };
                                    if ui.button(ml).clicked() {
                                        auto_action = Some(AutoAction::ToggleMute(a.id));
                                        ui.close_menu();
                                    }
                                    if ui.button("Reset flat").clicked() {
                                        auto_action = Some(AutoAction::ResetFlat(a.id));
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("Delete automation clip").clicked() {
                                        auto_action = Some(AutoAction::Delete(a.id));
                                        ui.close_menu();
                                    }
                                });

                                let border = if selected {
                                    Stroke::new(1.5, LIME)
                                } else {
                                    Stroke::new(1., tint.gamma_multiply(0.55))
                                };
                                ap.rect_stroke(rect, 3., border, StrokeKind::Inside);
                            }

                            // Render long waveform audio clips on playlist tracks.
                            let mut audio_draw_order: Vec<AudioClip> =
                                self.song.audio_clips.clone();
                            audio_draw_order
                                .sort_by_key(|a| Some(a.id) == self.selected_audio_clip);
                            let px_per_tick = px_per_bar / TICKS_PER_BAR as f32;
                            let snap_ticks = self.playlist_snap.max(1) * TICKS_PER_STEP;
                            let max_song_ticks = MAX_SONG_BARS * TICKS_PER_BAR;
                            let trk_options: Vec<(u32, String)> = self
                                .song
                                .mixer_tracks
                                .iter()
                                .enumerate()
                                .map(|(ti, t)| (t.id, format!("T{} {}", ti + 1, t.name)))
                                .collect();
                            for ac in audio_draw_order {
                                let t_muted = self
                                    .song
                                    .playlist_tracks
                                    .get(ac.track)
                                    .is_some_and(|t| t.mute);
                                let trk_idx =
                                    self.song.mixer_track_index(ac.mixer_track).unwrap_or(0);
                                let base_color = COLORS[(trk_idx + 2) % 8];
                                let tint = if !ac.muted && !t_muted {
                                    base_color
                                } else {
                                    DIM
                                };
                                let selected = self.selected_audio_clip == Some(ac.id);
                                let x0 = gr.left() + ac.start_tick as f32 * px_per_tick;
                                let x1 = gr.left()
                                    + (ac.start_tick + ac.length_ticks) as f32 * px_per_tick;
                                let y0 = gr.top() + RULER_H + ac.track as f32 * ROW_H + 2.;
                                let rect =
                                    Rect::from_min_max(pos2(x0, y0), pos2(x1.max(x0 + 8.), y0 + ROW_H - 5.));
                                let header_h = 11.;
                                let header_rect = Rect::from_min_max(
                                    rect.min,
                                    pos2(rect.right(), rect.top() + header_h),
                                );
                                let body_rect = Rect::from_min_max(
                                    pos2(rect.left(), rect.top() + header_h),
                                    rect.max,
                                );
                                let edge_w = (rect.width() * 0.15).clamp(4., 8.);
                                let left_resp = (rect.width() >= 18.).then(|| {
                                    ui.interact(
                                        Rect::from_min_max(
                                            rect.min,
                                            pos2(rect.left() + edge_w, rect.max.y),
                                        ),
                                        ui.id().with(("audio_left", ac.id)),
                                        Sense::click_and_drag(),
                                    )
                                });
                                let right_resp = (rect.width() >= 14.).then(|| {
                                    ui.interact(
                                        Rect::from_min_max(
                                            pos2(rect.right() - edge_w, rect.min.y),
                                            rect.max,
                                        ),
                                        ui.id().with(("audio_right", ac.id)),
                                        Sense::click_and_drag(),
                                    )
                                });
                                let resp = ui.interact(
                                    rect,
                                    ui.id().with(("audio_clip", ac.id)),
                                    Sense::click_and_drag(),
                                );

                                let mut interacted = resp.hovered()
                                    || resp.clicked()
                                    || resp.dragged()
                                    || resp.secondary_clicked();
                                if let Some(lr) = &left_resp {
                                    interacted |= lr.hovered() || lr.dragged();
                                    if lr.drag_started() {
                                        self.selected_audio_clip = Some(ac.id);
                                        self.selected_clip = None;
                                        self.selected_auto_clip = None;
                                        self.audio_drag = Some(AudioDrag {
                                            clip_id: ac.id,
                                            kind: AudioDragKind::ResizeLeft {
                                                orig_start_tick: ac.start_tick,
                                                orig_end_tick: ac.start_tick + ac.length_ticks,
                                                orig_offset_frames: ac.offset_frames,
                                            },
                                        });
                                    } else if lr.dragged()
                                        && let Some(pos) = lr.interact_pointer_pos()
                                        && let Some(AudioDrag {
                                            clip_id,
                                            kind:
                                                AudioDragKind::ResizeLeft {
                                                    orig_start_tick,
                                                    orig_end_tick,
                                                    orig_offset_frames,
                                                },
                                        }) = self.audio_drag
                                        && clip_id == ac.id
                                    {
                                        let raw = ((pos.x - gr.left()) / px_per_tick).max(0.);
                                        let snapped =
                                            ((raw / snap_ticks as f32).round() as usize) * snap_ticks;
                                        self.song.trim_audio_clip_left_from(
                                            ac.id,
                                            orig_start_tick,
                                            orig_end_tick,
                                            orig_offset_frames,
                                            snapped,
                                        );
                                    }
                                }
                                if let Some(rr) = &right_resp {
                                    interacted |= rr.hovered() || rr.dragged();
                                    if rr.drag_started() {
                                        self.selected_audio_clip = Some(ac.id);
                                        self.selected_clip = None;
                                        self.selected_auto_clip = None;
                                        self.audio_drag = Some(AudioDrag {
                                            clip_id: ac.id,
                                            kind: AudioDragKind::ResizeRight,
                                        });
                                    } else if rr.dragged()
                                        && let Some(pos) = rr.interact_pointer_pos()
                                        && let Some(AudioDrag {
                                            clip_id,
                                            kind: AudioDragKind::ResizeRight,
                                        }) = self.audio_drag
                                        && clip_id == ac.id
                                    {
                                        let raw = ((pos.x - gr.left()) / px_per_tick).max(0.);
                                        let snapped =
                                            ((raw / snap_ticks as f32).round() as usize) * snap_ticks;
                                        if let Some(target) =
                                            self.song.audio_clips.iter_mut().find(|c| c.id == ac.id)
                                        {
                                            let max_len = max_song_ticks.saturating_sub(target.start_tick);
                                            target.length_ticks = snapped
                                                .saturating_sub(target.start_tick)
                                                .clamp(snap_ticks.min(max_len).max(1), max_len.max(1));
                                            let end_bar =
                                                (target.start_tick + target.length_ticks).div_ceil(TICKS_PER_BAR);
                                            self.song.bars = self.song.bars.max(end_bar.min(MAX_SONG_BARS));
                                        }
                                    }
                                }
                                if resp.clicked() || resp.drag_started() {
                                    self.selected_audio_clip = Some(ac.id);
                                    self.selected_clip = None;
                                    self.selected_auto_clip = None;
                                }
                                if resp.drag_started()
                                    && let Some(pos) = resp.interact_pointer_pos()
                                {
                                    let grab_tick = ((pos.x - gr.left()) / px_per_tick) as isize;
                                    self.audio_drag = Some(AudioDrag {
                                        clip_id: ac.id,
                                        kind: AudioDragKind::Move {
                                            grab_tick_offset: grab_tick - ac.start_tick as isize,
                                        },
                                    });
                                } else if resp.dragged()
                                    && let Some(pos) = resp.interact_pointer_pos()
                                    && let Some(AudioDrag {
                                        clip_id,
                                        kind: AudioDragKind::Move { grab_tick_offset },
                                    }) = self.audio_drag
                                    && clip_id == ac.id
                                {
                                    let raw =
                                        ((pos.x - gr.left()) / px_per_tick) as isize - grab_tick_offset;
                                    let snapped = ((raw.max(0) as f32 / snap_ticks as f32).round()
                                        as usize)
                                        * snap_ticks;
                                    let new_track = ((pos.y - gr.top() - RULER_H) / ROW_H)
                                        .floor()
                                        .clamp(0., self.song.playlist_tracks.len().saturating_sub(1) as f32)
                                        as usize;
                                    if let Some(target) =
                                        self.song.audio_clips.iter_mut().find(|c| c.id == ac.id)
                                    {
                                        target.start_tick = snapped
                                            .min(max_song_ticks.saturating_sub(target.length_ticks));
                                        target.track = new_track;
                                        let end_bar =
                                            (target.start_tick + target.length_ticks).div_ceil(TICKS_PER_BAR);
                                        self.song.bars = self.song.bars.max(end_bar.min(MAX_SONG_BARS));
                                    }
                                }
                                if !ui.input(|i| i.pointer.primary_down()) {
                                    self.audio_drag = None;
                                }
                                if interacted {
                                    clip_interacted = true;
                                }

                                let ap = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
                                ap.rect_filled(rect, 3., tint.gamma_multiply(0.2));
                                ap.rect_filled(header_rect, 3., tint.gamma_multiply(0.55));
                                let is_wsola = ac.stretch_mode == StretchMode::Stretch
                                    || ac.pitch_semitones != 0;
                                let asset_name = self
                                    .song
                                    .audio_asset(ac.asset_id)
                                    .map_or("Audio", |a| a.name.as_str());
                                let badge_w = if is_wsola && header_rect.width() >= 72. {
                                    40.
                                } else {
                                    0.
                                };
                                let title_clip = Rect::from_min_max(
                                    header_rect.min,
                                    pos2((header_rect.right() - badge_w).max(header_rect.left()), header_rect.bottom()),
                                );
                                let tp = ui.painter().with_clip_rect(ui.clip_rect().intersect(title_clip));
                                tp.text(
                                    pos2(header_rect.left() + 4., header_rect.center().y),
                                    Align2::LEFT_CENTER,
                                    format!("{asset_name} [T{}]", trk_idx + 1),
                                    FontId::proportional(9.5),
                                    BG,
                                );
                                if badge_w > 0. {
                                    let badge_r = Rect::from_min_max(
                                        pos2(header_rect.right() - badge_w + 2., header_rect.top() + 1.),
                                        pos2(header_rect.right() - 2., header_rect.bottom() - 1.),
                                    );
                                    ap.rect_filled(badge_r, 2., BG.gamma_multiply(0.82));
                                    ap.text(
                                        badge_r.center(),
                                        Align2::CENTER_CENTER,
                                        "WSOLA",
                                        FontId::proportional(8.),
                                        COLORS[4],
                                    );
                                }

                                // Waveform peaks sliced by offset_frames (scaled by stretch ratio).
                                if let Some(asset) = self.song.audio_asset(ac.asset_id) {
                                    let peaks = asset.overview();
                                    let total_frames = asset.frames().max(1) as f32;
                                    let clip_secs = ac.length_ticks as f32 * 240.
                                        / (f32::from(self.song.bpm.max(40)) * TICKS_PER_BAR as f32);
                                    let ratio = if ac.stretch_mode == StretchMode::Stretch {
                                        ac.stretch_ratio.clamp(
                                            stretch::MIN_STRETCH_RATIO,
                                            stretch::MAX_STRETCH_RATIO,
                                        )
                                    } else {
                                        1.0
                                    };
                                    let visible_frames = clip_secs * asset.rate as f32 * ratio;
                                    let start_frac = (ac.offset_frames as f32 / total_frames).clamp(0., 1.);
                                    let end_frac =
                                        ((ac.offset_frames as f32 + visible_frames) / total_frames)
                                            .clamp(start_frac, 1.);
                                    if !peaks.is_empty() && body_rect.width() > 2. {
                                        let cols = (body_rect.width() as usize).clamp(1, 220);
                                        let mid_y = body_rect.center().y;
                                        let half_h = (body_rect.height() * 0.44).max(1.);
                                        for col in 0..cols {
                                            let u = col as f32 / cols as f32;
                                            let frac = start_frac + u * (end_frac - start_frac);
                                            let idx = ((frac * peaks.len() as f32) as usize)
                                                .min(peaks.len() - 1);
                                            let [lo, hi] = peaks[idx];
                                            let x = body_rect.left()
                                                + u * body_rect.width();
                                            ap.vline(
                                                x,
                                                (mid_y - hi * half_h)..=(mid_y - lo * half_h),
                                                Stroke::new(1., tint.gamma_multiply(0.9)),
                                            );
                                        }
                                    }
                                }

                                resp.context_menu(|ui| {
                                    if ui
                                        .button(if ac.muted { "Unmute" } else { "Mute" })
                                        .clicked()
                                    {
                                        audio_action = Some(AudioAction::ToggleMute(ac.id));
                                        ui.close_menu();
                                    }
                                    if ui
                                        .button(if ac.stretch_mode == StretchMode::Stretch {
                                            "Disable WSOLA stretch"
                                        } else {
                                            "Enable WSOLA stretch"
                                        })
                                        .clicked()
                                    {
                                        audio_action = Some(AudioAction::ToggleStretch(ac.id));
                                        ui.close_menu();
                                    }
                                    ui.menu_button("Fit to bars", |ui| {
                                        for bars in [1usize, 2, 4, 8] {
                                            if ui.button(format!("{bars} bar(s)")).clicked() {
                                                audio_action =
                                                    Some(AudioAction::FitBars(ac.id, bars));
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                    ui.menu_button("Mixer track", |ui| {
                                        for (tid, label) in &trk_options {
                                            if ui.selectable_label(ac.mixer_track == *tid, label).clicked() {
                                                audio_action =
                                                    Some(AudioAction::SetMixerTrack(ac.id, *tid));
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                    if ui.button("Reset gain & fades").clicked() {
                                        audio_action = Some(AudioAction::ResetGainFades(ac.id));
                                        ui.close_menu();
                                    }
                                    if ui.button("Delete").clicked() {
                                        audio_action = Some(AudioAction::Delete(ac.id));
                                        ui.close_menu();
                                    }
                                });

                                let border = if selected {
                                    Stroke::new(1.5, LIME)
                                } else {
                                    Stroke::new(1., tint.gamma_multiply(0.6))
                                };
                                ap.rect_stroke(rect, 3., border, StrokeKind::Inside);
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
        if let Some((target, initial)) = create_auto {
            let free_track = (0..self.song.playlist_tracks.len()).find(|&t| {
                !self.song.clips.iter().any(|c| c.track == t)
                    && !self.song.auto_clips.iter().any(|a| a.track == t)
            });
            let track = free_track
                .or_else(|| self.song.add_playlist_track())
                .unwrap_or_else(|| self.song.playlist_tracks.len().saturating_sub(1));
            let len_steps = (self.song.bars * STEPS).clamp(STEPS, 4 * STEPS);
            if let Some(id) = self
                .song
                .add_auto_clip(target, track, 0, len_steps, initial)
            {
                self.selected_auto_clip = Some(id);
                self.selected_clip = None;
                self.status = format!("Added automation clip: {}", target.label(&self.song));
            }
        }
        if let Some(action) = auto_action {
            match action {
                AutoAction::ToggleMute(id) => {
                    if let Some(auto) = self.song.auto_clips.iter_mut().find(|a| a.id == id) {
                        auto.muted = !auto.muted;
                    }
                }
                AutoAction::ResetFlat(id) => {
                    if let Some(auto) = self.song.auto_clips.iter_mut().find(|a| a.id == id) {
                        let val = auto.points.first().map_or(0.5, |p| p.value);
                        let end_tick = (auto.length_steps * TICKS_PER_STEP) as u32;
                        auto.points = vec![
                            AutoPoint {
                                tick: 0,
                                value: val,
                                tension: 0.,
                            },
                            AutoPoint {
                                tick: end_tick,
                                value: val,
                                tension: 0.,
                            },
                        ];
                    }
                }
                AutoAction::Delete(id) => {
                    self.song.remove_auto_clip(id);
                    if self.selected_auto_clip == Some(id) {
                        self.selected_auto_clip = None;
                    }
                }
            }
        }
        if let Some(action) = audio_action {
            match action {
                AudioAction::ToggleMute(id) => {
                    if let Some(ac) = self.song.audio_clips.iter_mut().find(|c| c.id == id) {
                        ac.muted = !ac.muted;
                    }
                }
                AudioAction::ToggleStretch(id) => {
                    if let Some(ac) = self.song.audio_clips.iter_mut().find(|c| c.id == id) {
                        ac.stretch_mode = match ac.stretch_mode {
                            StretchMode::Off => StretchMode::Stretch,
                            StretchMode::Stretch => StretchMode::Off,
                        };
                    }
                }
                AudioAction::FitBars(id, bars) => {
                    if self.song.fit_audio_clip_to_bars(id, bars) {
                        self.status = format!("Stretched audio clip to fit {bars} bar(s)");
                    }
                }
                AudioAction::SetMixerTrack(id, trk_id) => {
                    if let Some(ac) = self.song.audio_clips.iter_mut().find(|c| c.id == id) {
                        ac.mixer_track = trk_id;
                    }
                }
                AudioAction::ResetGainFades(id) => {
                    if let Some(ac) = self.song.audio_clips.iter_mut().find(|c| c.id == id) {
                        ac.gain = 100;
                        ac.fade_in_ms = 0;
                        ac.fade_out_ms = 0;
                    }
                }
                AudioAction::Delete(id) => {
                    self.song.remove_audio_clip(id);
                    if self.selected_audio_clip == Some(id) {
                        self.selected_audio_clip = None;
                    }
                }
            }
        }
    }
}
