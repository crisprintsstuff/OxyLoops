//! Session-only real-time MIDI I/O wrapper using `midir` (MIT).
//! Port names and preferences stay strictly outside project documents.
use eframe::egui;
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use oxyloops_song::midi::{MidiMessage, encode_midi_bytes, parse_midi_bytes};
use std::sync::mpsc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MidiConfig {
    pub input_port: Option<String>,
    pub output_port: Option<String>,
    /// `None` accepts Omni (all 16 channels); `Some(ch)` filters to `0..=15`.
    pub input_channel: Option<u8>,
    pub midi_thru: bool,
    pub quantize_record: bool,
}

impl MidiConfig {
    pub fn accepts_channel(&self, channel: u8) -> bool {
        self.input_channel.is_none_or(|c| c == channel)
    }
}

/// Quantize a recorded tick to the active snap grid when enabled.
pub fn quantize_tick(tick: u32, snap: u32, enabled: bool) -> u32 {
    if !enabled || snap <= 1 {
        return tick;
    }
    let s = snap as f32;
    ((tick as f32 / s).round().max(0.) * s) as u32
}

pub struct MidiHost {
    enabled: bool,
    rx: mpsc::Receiver<MidiMessage>,
    tx: mpsc::Sender<MidiMessage>,
    input_conn: Option<MidiInputConnection<()>>,
    output_conn: Option<MidiOutputConnection>,
}

impl MidiHost {
    pub fn new(enabled: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            enabled,
            rx,
            tx,
            input_conn: None,
            output_conn: None,
        }
    }

    pub fn list_inputs(&self) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let Ok(midi_in) = MidiInput::new("OxyLoops") else {
            return Vec::new();
        };
        midi_in
            .ports()
            .into_iter()
            .filter_map(|p| midi_in.port_name(&p).ok())
            .collect()
    }

    pub fn list_outputs(&self) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let Ok(midi_out) = MidiOutput::new("OxyLoops") else {
            return Vec::new();
        };
        midi_out
            .ports()
            .into_iter()
            .filter_map(|p| midi_out.port_name(&p).ok())
            .collect()
    }

    pub fn connect_input(
        &mut self,
        port_name: Option<&str>,
        ctx: egui::Context,
    ) -> Result<Option<String>, String> {
        self.input_conn = None;
        if !self.enabled {
            return Ok(None);
        }
        let Some(target) = port_name else {
            return Ok(None);
        };
        let mut midi_in = MidiInput::new("OxyLoops In").map_err(|e| e.to_string())?;
        midi_in.ignore(Ignore::Sysex);
        let ports = midi_in.ports();
        let port = ports
            .iter()
            .find(|p| midi_in.port_name(p).ok().as_deref() == Some(target))
            .ok_or_else(|| format!("MIDI input \"{target}\" unavailable"))?;
        let tx = self.tx.clone();
        let name = target.to_string();
        let conn = midi_in
            .connect(
                port,
                "oxyloops-in",
                move |_stamp, bytes, _| {
                    if let Some(msg) = parse_midi_bytes(bytes) {
                        let _ = tx.send(msg);
                        ctx.request_repaint();
                    }
                },
                (),
            )
            .map_err(|e| e.to_string())?;
        self.input_conn = Some(conn);
        Ok(Some(name))
    }

    pub fn connect_output(&mut self, port_name: Option<&str>) -> Result<Option<String>, String> {
        self.output_conn = None;
        if !self.enabled {
            return Ok(None);
        }
        let Some(target) = port_name else {
            return Ok(None);
        };
        let midi_out = MidiOutput::new("OxyLoops Out").map_err(|e| e.to_string())?;
        let ports = midi_out.ports();
        let port = ports
            .iter()
            .find(|p| midi_out.port_name(p).ok().as_deref() == Some(target))
            .ok_or_else(|| format!("MIDI output \"{target}\" unavailable"))?;
        let name = target.to_string();
        let conn = midi_out
            .connect(port, "oxyloops-out")
            .map_err(|e| e.to_string())?;
        self.output_conn = Some(conn);
        Ok(Some(name))
    }

    pub fn send_output(&mut self, msg: MidiMessage) {
        if let Some(conn) = self.output_conn.as_mut() {
            let (buf, len) = encode_midi_bytes(msg);
            let _ = conn.send(&buf[..len]);
        }
    }

    pub fn drain(&self) -> Vec<MidiMessage> {
        let mut out = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            out.push(msg);
        }
        out
    }

    pub fn input_connected(&self) -> bool {
        self.input_conn.is_some()
    }

    #[cfg(test)]
    pub fn output_connected(&self) -> bool {
        self.output_conn.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_channel_filter_and_quantize() {
        let mut cfg = MidiConfig::default();
        assert!(cfg.accepts_channel(0));
        assert!(cfg.accepts_channel(15));
        cfg.input_channel = Some(2);
        assert!(!cfg.accepts_channel(0));
        assert!(cfg.accepts_channel(2));

        assert_eq!(quantize_tick(17, 12, false), 17);
        assert_eq!(quantize_tick(17, 12, true), 12);
        assert_eq!(quantize_tick(19, 12, true), 24);
        assert_eq!(quantize_tick(7, 1, true), 7);
    }

    #[test]
    fn headless_midi_host_is_graceful() {
        let mut host = MidiHost::new(false);
        assert!(host.list_inputs().is_empty());
        assert!(host.list_outputs().is_empty());
        assert!(!host.input_connected());
        assert!(!host.output_connected());
        assert!(host.drain().is_empty());
        host.send_output(MidiMessage::Clock);
    }
}
