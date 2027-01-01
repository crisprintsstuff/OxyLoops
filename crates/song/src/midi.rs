//! Clean-room MIDI 1.0 message codec, CC mapping model, and Standard MIDI File (Format 0/1) I/O.
use crate::{
    AutomationTarget, MAX_PATTERN_BARS, MAX_PITCH, Note, Song, TICKS_PER_BAR, TICKS_PER_STEP,
};
use oxyloops_engine::STEPS;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Internal ticks per quarter note (48 ticks/quarter * 4 beats = 192 ticks/bar).
pub const SMF_PPQN: u16 = (TICKS_PER_BAR / 4) as u16;
const MAX_SMF_BYTES: usize = 8 * 1024 * 1024;
const MAX_SMF_TRACKS: usize = 128;
const MAX_SMF_NOTES_PER_TRACK: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiMessage {
    NoteOn {
        channel: u8,
        pitch: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        pitch: u8,
    },
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    PitchBend {
        channel: u8,
        value: i16,
    },
    Clock,
    Start,
    Continue,
    Stop,
}

/// Parse a single raw MIDI 1.0 message. `NoteOn` with velocity 0 is normalized to `NoteOff`.
pub fn parse_midi_bytes(bytes: &[u8]) -> Option<MidiMessage> {
    let &status = bytes.first()?;
    match status {
        0xF8 => return Some(MidiMessage::Clock),
        0xFA => return Some(MidiMessage::Start),
        0xFB => return Some(MidiMessage::Continue),
        0xFC => return Some(MidiMessage::Stop),
        _ => {}
    }
    let kind = status & 0xF0;
    let channel = status & 0x0F;
    match kind {
        0x80 => {
            let pitch = *bytes.get(1)? & 0x7F;
            Some(MidiMessage::NoteOff { channel, pitch })
        }
        0x90 => {
            let pitch = *bytes.get(1)? & 0x7F;
            let velocity = *bytes.get(2)? & 0x7F;
            if velocity == 0 {
                Some(MidiMessage::NoteOff { channel, pitch })
            } else {
                Some(MidiMessage::NoteOn {
                    channel,
                    pitch,
                    velocity,
                })
            }
        }
        0xB0 => {
            let controller = *bytes.get(1)? & 0x7F;
            let value = *bytes.get(2)? & 0x7F;
            Some(MidiMessage::ControlChange {
                channel,
                controller,
                value,
            })
        }
        0xE0 => {
            let lsb = i16::from(*bytes.get(1)? & 0x7F);
            let msb = i16::from(*bytes.get(2)? & 0x7F);
            let value = ((msb << 7) | lsb) - 8192;
            Some(MidiMessage::PitchBend { channel, value })
        }
        _ => None,
    }
}

/// Encode a `MidiMessage` into up to 3 MIDI 1.0 wire bytes and return `(buf, len)`.
pub fn encode_midi_bytes(msg: MidiMessage) -> ([u8; 3], usize) {
    match msg {
        MidiMessage::NoteOn {
            channel,
            pitch,
            velocity,
        } => ([0x90 | (channel & 0x0F), pitch & 0x7F, velocity & 0x7F], 3),
        MidiMessage::NoteOff { channel, pitch } => ([0x80 | (channel & 0x0F), pitch & 0x7F, 0], 3),
        MidiMessage::ControlChange {
            channel,
            controller,
            value,
        } => (
            [0xB0 | (channel & 0x0F), controller & 0x7F, value & 0x7F],
            3,
        ),
        MidiMessage::PitchBend { channel, value } => {
            let raw = (value + 8192).clamp(0, 16383) as u16;
            (
                [
                    0xE0 | (channel & 0x0F),
                    (raw & 0x7F) as u8,
                    ((raw >> 7) & 0x7F) as u8,
                ],
                3,
            )
        }
        MidiMessage::Clock => ([0xF8, 0, 0], 1),
        MidiMessage::Start => ([0xFA, 0, 0], 1),
        MidiMessage::Continue => ([0xFB, 0, 0], 1),
        MidiMessage::Stop => ([0xFC, 0, 0], 1),
    }
}

/// Convert MIDI velocity (`1..=127`) to OxyLoops note velocity (`1..=100`).
pub fn midi_velocity_to_note(vel: u8) -> u8 {
    ((u16::from(vel.clamp(1, 127)) * 100 + 63) / 127).clamp(1, 100) as u8
}

/// Convert OxyLoops note velocity (`1..=100`) to MIDI velocity (`1..=127`).
pub fn note_velocity_to_midi(vel: u8) -> u8 {
    ((u16::from(vel.clamp(1, 100)) * 127 + 50) / 100).clamp(1, 127) as u8
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct MidiCcMapping {
    pub cc: u8,
    #[serde(default)]
    pub midi_channel: Option<u8>,
    pub target: AutomationTarget,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SmfTrack {
    pub name: Option<String>,
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SmfImport {
    pub bpm: Option<u16>,
    pub bars: usize,
    pub tracks: Vec<SmfTrack>,
}

fn read_be_u16(data: &[u8], pos: usize) -> Result<u16, String> {
    let slice = data
        .get(pos..pos + 2)
        .ok_or_else(|| "Truncated MIDI file".to_string())?;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_be_u32(data: &[u8], pos: usize) -> Result<u32, String> {
    let slice = data
        .get(pos..pos + 4)
        .ok_or_else(|| "Truncated MIDI file".to_string())?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_vlq(data: &[u8], pos: &mut usize) -> Result<u32, String> {
    let mut val = 0u32;
    for _ in 0..4 {
        let &b = data
            .get(*pos)
            .ok_or_else(|| "Truncated MIDI variable-length integer".to_string())?;
        *pos += 1;
        val = (val << 7) | u32::from(b & 0x7F);
        if b & 0x80 == 0 {
            return Ok(val);
        }
    }
    Err("Invalid MIDI variable-length integer".into())
}

fn write_vlq(out: &mut Vec<u8>, mut value: u32) {
    let mut buf = [0u8; 4];
    let mut len = 1usize;
    buf[0] = (value & 0x7F) as u8;
    value >>= 7;
    while value > 0 && len < 4 {
        buf[len] = ((value & 0x7F) as u8) | 0x80;
        value >>= 7;
        len += 1;
    }
    for i in (0..len).rev() {
        out.push(buf[i]);
    }
}

/// Remove/trim overlaps on identical `(slide, pitch)` intervals so imported tracks always validate.
pub(crate) fn sanitize_track_notes(mut notes: Vec<Note>, max_ticks: u32) -> Vec<Note> {
    if max_ticks == 0 {
        return Vec::new();
    }
    notes.retain(|n| n.tick < max_ticks && n.length > 0 && n.pitch <= MAX_PITCH);
    for n in &mut notes {
        n.length = n.length.min(max_ticks - n.tick).max(1);
        n.velocity = n.velocity.clamp(1, 100);
        n.pan = n.pan.clamp(-100, 100);
    }
    notes.sort_by_key(|n| (n.slide, n.pitch, n.tick, std::cmp::Reverse(n.length)));
    let mut cleaned: Vec<Note> = Vec::with_capacity(notes.len());
    for note in notes {
        if let Some(prev) = cleaned.last_mut()
            && prev.slide == note.slide
            && prev.pitch == note.pitch
        {
            let prev_end = prev.tick.saturating_add(prev.length);
            if note.tick < prev_end {
                if note.tick == prev.tick {
                    // Keep the later/stronger note when starting on the exact same tick.
                    if note.velocity >= prev.velocity {
                        *prev = note;
                    }
                    continue;
                }
                prev.length = (note.tick - prev.tick).max(1);
            }
        }
        cleaned.push(note);
    }
    cleaned.sort_by_key(|n| (n.tick, n.pitch, n.slide));
    cleaned
}

/// Parse a Standard MIDI File (Format 0 or 1) into normalized OxyLoops pattern tracks.
pub fn import_smf(bytes: &[u8]) -> Result<SmfImport, String> {
    if bytes.len() > MAX_SMF_BYTES {
        return Err("MIDI file exceeds 8 MiB limit".into());
    }
    if bytes.get(0..4) != Some(b"MThd") {
        return Err("Not a Standard MIDI File (missing MThd header)".into());
    }
    let header_len = read_be_u32(bytes, 4)? as usize;
    if header_len < 6 {
        return Err("Invalid MIDI header length".into());
    }
    let format = read_be_u16(bytes, 8)?;
    if format > 1 {
        return Err(format!("Unsupported MIDI format {format}; expected 0 or 1"));
    }
    let track_count = read_be_u16(bytes, 10)? as usize;
    if track_count == 0 || track_count > MAX_SMF_TRACKS {
        return Err("MIDI track count out of supported range".into());
    }
    let division = read_be_u16(bytes, 12)?;
    if division & 0x8000 != 0 || division == 0 {
        return Err("SMPTE timecode MIDI files are not supported; use PPQN timing".into());
    }
    let ppqn = f64::from(division);
    let max_ticks = (MAX_PATTERN_BARS * TICKS_PER_BAR) as u32;
    let tick_scale = f64::from(SMF_PPQN) / ppqn;

    let mut pos = 8usize
        .checked_add(header_len)
        .ok_or("MIDI header overflow")?;
    let mut bpm: Option<u16> = None;
    let mut tracks = Vec::new();
    let mut max_end_tick = 0u32;

    for _ in 0..track_count {
        if pos + 8 > bytes.len() {
            break;
        }
        if bytes.get(pos..pos + 4) != Some(b"MTrk") {
            return Err("Invalid MIDI track chunk header".into());
        }
        let chunk_len = read_be_u32(bytes, pos + 4)? as usize;
        pos += 8;
        let chunk_end = pos
            .checked_add(chunk_len)
            .filter(|&e| e <= bytes.len())
            .ok_or_else(|| "Truncated MIDI track chunk".to_string())?;
        let track_data = &bytes[pos..chunk_end];
        pos = chunk_end;

        let mut tp = 0usize;
        let mut abs_raw_tick = 0u64;
        let mut running_status: u8 = 0;
        let mut name: Option<String> = None;
        let mut active: BTreeMap<(u8, u8), (u64, u8)> = BTreeMap::new();
        let mut raw_notes: Vec<Note> = Vec::new();

        while tp < track_data.len() {
            let delta = u64::from(read_vlq(track_data, &mut tp)?);
            abs_raw_tick = abs_raw_tick.saturating_add(delta);
            let &first = track_data
                .get(tp)
                .ok_or_else(|| "Unexpected end of MIDI track".to_string())?;
            let status = if first & 0x80 != 0 {
                tp += 1;
                if first < 0xF0 {
                    running_status = first;
                }
                first
            } else if running_status != 0 {
                running_status
            } else {
                return Err("MIDI data byte without running status".into());
            };

            match status {
                0xFF => {
                    let meta_type = *track_data
                        .get(tp)
                        .ok_or_else(|| "Truncated MIDI meta event".to_string())?;
                    tp += 1;
                    let len = read_vlq(track_data, &mut tp)? as usize;
                    let meta_end = tp
                        .checked_add(len)
                        .filter(|&e| e <= track_data.len())
                        .ok_or_else(|| "Truncated MIDI meta payload".to_string())?;
                    let payload = &track_data[tp..meta_end];
                    tp = meta_end;
                    match meta_type {
                        0x03 if name.is_none() => {
                            let s = String::from_utf8_lossy(payload).trim().to_string();
                            if !s.is_empty() {
                                name = Some(s.chars().take(128).collect());
                            }
                        }
                        0x51 if payload.len() == 3 && bpm.is_none() => {
                            let us_per_q = (u32::from(payload[0]) << 16)
                                | (u32::from(payload[1]) << 8)
                                | u32::from(payload[2]);
                            if us_per_q > 0 {
                                let derived = (60_000_000. / f64::from(us_per_q)).round();
                                bpm = Some(derived.clamp(40., 240.) as u16);
                            }
                        }
                        0x2F => break,
                        _ => {}
                    }
                }
                0xF0 | 0xF7 => {
                    let len = read_vlq(track_data, &mut tp)? as usize;
                    tp = tp
                        .checked_add(len)
                        .filter(|&e| e <= track_data.len())
                        .ok_or_else(|| "Truncated MIDI SysEx event".to_string())?;
                }
                0xF8..=0xFF => {}
                0xF1 | 0xF3 => {
                    tp = tp.saturating_add(1).min(track_data.len());
                }
                0xF2 => {
                    tp = tp.saturating_add(2).min(track_data.len());
                }
                _ => {
                    let kind = status & 0xF0;
                    let ch = status & 0x0F;
                    let data_len = if matches!(kind, 0xC0 | 0xD0) { 1 } else { 2 };
                    let d_end = tp
                        .checked_add(data_len)
                        .filter(|&e| e <= track_data.len())
                        .ok_or_else(|| "Truncated MIDI channel event".to_string())?;
                    let d0 = track_data[tp] & 0x7F;
                    let d1 = if data_len == 2 {
                        track_data[tp + 1] & 0x7F
                    } else {
                        0
                    };
                    tp = d_end;

                    match kind {
                        0x90 if d1 > 0 => {
                            if let Some((start_raw, prev_vel)) =
                                active.insert((ch, d0), (abs_raw_tick, d1))
                                && raw_notes.len() < MAX_SMF_NOTES_PER_TRACK
                            {
                                let start_t = ((start_raw as f64) * tick_scale).round() as u32;
                                let end_t = ((abs_raw_tick as f64) * tick_scale).round() as u32;
                                if start_t < max_ticks {
                                    raw_notes.push(Note {
                                        tick: start_t,
                                        pitch: d0,
                                        length: end_t.saturating_sub(start_t).max(1),
                                        velocity: midi_velocity_to_note(prev_vel),
                                        pan: 0,
                                        slide: false,
                                    });
                                }
                            }
                        }
                        0x80 | 0x90 => {
                            if let Some((start_raw, vel)) = active.remove(&(ch, d0))
                                && raw_notes.len() < MAX_SMF_NOTES_PER_TRACK
                            {
                                let start_t = ((start_raw as f64) * tick_scale).round() as u32;
                                let end_t = ((abs_raw_tick as f64) * tick_scale).round() as u32;
                                if start_t < max_ticks {
                                    raw_notes.push(Note {
                                        tick: start_t,
                                        pitch: d0,
                                        length: end_t.saturating_sub(start_t).max(1),
                                        velocity: midi_velocity_to_note(vel),
                                        pan: 0,
                                        slide: false,
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        // Close any dangling note-on events at end of track.
        for ((_, pitch), (start_raw, vel)) in active {
            if raw_notes.len() >= MAX_SMF_NOTES_PER_TRACK {
                break;
            }
            let start_t = ((start_raw as f64) * tick_scale).round() as u32;
            let end_t = ((abs_raw_tick as f64) * tick_scale)
                .round()
                .max(f64::from(start_t + TICKS_PER_STEP as u32)) as u32;
            if start_t < max_ticks {
                raw_notes.push(Note {
                    tick: start_t,
                    pitch,
                    length: end_t.saturating_sub(start_t).max(1),
                    velocity: midi_velocity_to_note(vel),
                    pan: 0,
                    slide: false,
                });
            }
        }

        if !raw_notes.is_empty() {
            let notes = sanitize_track_notes(raw_notes, max_ticks);
            for n in &notes {
                max_end_tick = max_end_tick.max(n.tick.saturating_add(n.length));
            }
            tracks.push(SmfTrack { name, notes });
        }
    }

    let bars = ((max_end_tick as usize).max(1))
        .div_ceil(TICKS_PER_BAR)
        .clamp(1, MAX_PATTERN_BARS);
    Ok(SmfImport { bpm, bars, tracks })
}

fn push_track_chunk(out: &mut Vec<u8>, track_bytes: &[u8]) {
    out.extend_from_slice(b"MTrk");
    out.extend_from_slice(&(track_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(track_bytes);
}

/// Export either a single pattern (`Some(idx)`) or the flattened song arrangement (`None`) as SMF Format 1.
pub fn export_smf(song: &Song, pattern_idx: Option<usize>) -> Vec<u8> {
    let mut channel_tracks: Vec<(String, u8, Vec<Note>)> = Vec::new();
    let max_ticks = match pattern_idx {
        Some(idx) => song
            .patterns
            .get(idx)
            .map_or(TICKS_PER_BAR as u32, |p| p.ticks() as u32),
        None => (song.bars * TICKS_PER_BAR) as u32,
    };

    for (ci, ch) in song.channels.iter().enumerate() {
        let mut notes = Vec::new();
        match pattern_idx {
            Some(idx) => {
                if let Some(pat) = song.patterns.get(idx) {
                    notes.extend_from_slice(pat.notes(ch.id));
                }
            }
            None => {
                let song_steps = song.bars * STEPS;
                for clip in &song.clips {
                    if clip.muted
                        || clip.track >= song.playlist_tracks.len()
                        || song.playlist_tracks[clip.track].mute
                        || clip.start_step >= song_steps
                    {
                        continue;
                    }
                    let Some(pat) = song.pattern_by_id(clip.pattern_id) else {
                        continue;
                    };
                    let src = pat.notes(ch.id);
                    if src.is_empty() {
                        continue;
                    }
                    let pat_ticks = pat.ticks();
                    let clip_start = clip.start_step * TICKS_PER_STEP;
                    let clip_end =
                        (clip.start_step + clip.length_steps).min(song_steps) * TICKS_PER_STEP;
                    let clip_off = clip.offset_steps * TICKS_PER_STEP;
                    let clip_len = clip_end.saturating_sub(clip_start);
                    let mut base = 0usize;
                    while base < clip_len + clip_off {
                        for &n in src {
                            if n.slide {
                                continue;
                            }
                            let rel = base as isize + n.tick as isize - clip_off as isize;
                            if rel >= 0 && (rel as usize) < clip_len {
                                let start = clip_start + rel as usize;
                                let len = (n.length as usize).min(clip_len - rel as usize).max(1);
                                notes.push(Note {
                                    tick: start as u32,
                                    length: len as u32,
                                    ..n
                                });
                            }
                        }
                        base += pat_ticks;
                    }
                }
            }
        }
        notes.retain(|n| !n.slide);
        if !notes.is_empty() {
            let cleaned = sanitize_track_notes(notes, max_ticks);
            if !cleaned.is_empty() {
                let midi_ch = if ch.generator.drum_voice().is_some() {
                    9
                } else {
                    let c = (ci % 15) as u8;
                    if c >= 9 { c + 1 } else { c }
                };
                channel_tracks.push((ch.name.clone(), midi_ch, cleaned));
            }
        }
    }

    let num_tracks = 1 + channel_tracks.len();
    let mut out = Vec::with_capacity(256 + channel_tracks.len() * 128);
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // Format 1
    out.extend_from_slice(&(num_tracks as u16).to_be_bytes());
    out.extend_from_slice(&SMF_PPQN.to_be_bytes());

    // Track 0: tempo & 4/4 time signature.
    let mut meta = Vec::with_capacity(32);
    let us_per_q = (60_000_000u32 / u32::from(song.bpm.max(40))).min(0x00FF_FFFF);
    write_vlq(&mut meta, 0);
    meta.extend_from_slice(&[
        0xFF,
        0x51,
        0x03,
        ((us_per_q >> 16) & 0xFF) as u8,
        ((us_per_q >> 8) & 0xFF) as u8,
        (us_per_q & 0xFF) as u8,
    ]);
    write_vlq(&mut meta, 0);
    meta.extend_from_slice(&[0xFF, 0x58, 0x04, 0x04, 0x02, 0x18, 0x08]);
    write_vlq(&mut meta, 0);
    meta.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    push_track_chunk(&mut out, &meta);

    // One track per non-empty channel.
    for (name, midi_ch, notes) in channel_tracks {
        let mut trk = Vec::with_capacity(64 + notes.len() * 10);
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len().min(128);
        write_vlq(&mut trk, 0);
        trk.extend_from_slice(&[0xFF, 0x03]);
        write_vlq(&mut trk, name_len as u32);
        trk.extend_from_slice(&name_bytes[..name_len]);

        let mut events: Vec<(u32, u8, u8, u8)> = Vec::with_capacity(notes.len() * 2);
        for n in notes {
            events.push((n.tick, 1, n.pitch & 0x7F, note_velocity_to_midi(n.velocity)));
            events.push((n.tick.saturating_add(n.length), 0, n.pitch & 0x7F, 0));
        }
        // Emit NoteOff before NoteOn on the same tick.
        events.sort_by_key(|&(tick, is_on, pitch, _)| (tick, is_on, pitch));

        let mut prev_tick = 0u32;
        for (tick, is_on, pitch, vel) in events {
            let delta = tick.saturating_sub(prev_tick);
            prev_tick = tick;
            write_vlq(&mut trk, delta);
            if is_on == 1 {
                trk.extend_from_slice(&[0x90 | (midi_ch & 0x0F), pitch, vel]);
            } else {
                trk.extend_from_slice(&[0x80 | (midi_ch & 0x0F), pitch, 0]);
            }
        }
        write_vlq(&mut trk, 0);
        trk.extend_from_slice(&[0xFF, 0x2F, 0x00]);
        push_track_chunk(&mut out, &trk);
    }

    out
}
