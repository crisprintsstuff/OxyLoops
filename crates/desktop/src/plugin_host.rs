//! Session-only out-of-process plugin scanner, IPC host thread, and offline renderer.
//!
//! Host paths (`custom_dirs`, `external_bridge`, bundle paths) are strictly session-only
//! and never serialized into project JSON.

use oxyloops_song::{
    Generator, Song,
    effects::Effect,
    plugin::{
        IpcMessage, MAX_PLUGIN_SLOTS, PluginDescriptor, PluginFormat, PluginKind, PluginNoteEvent,
        PluginProcessor, PluginRtBridge, PluginSpec, channel_binding_id, master_insert_binding_id,
        read_frame, track_insert_binding_id, write_frame,
    },
};
use std::{
    collections::{HashMap, HashSet},
    io::{BufReader, BufWriter},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Duration,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginConfig {
    pub custom_dirs: Vec<PathBuf>,
    pub external_bridge: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct ScannedPlugin {
    pub descriptor: PluginDescriptor,
    pub builtin: bool,
    pub bridge_ready: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingStatus {
    Running,
    Missing,
    Crashed,
    Bypassed,
}

impl BindingStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Missing => "Missing",
            Self::Crashed => "Crashed",
            Self::Bypassed => "Bypassed",
        }
    }
}

pub fn builtin_plugins() -> Vec<ScannedPlugin> {
    let fm = PluginSpec::default_fm_synth();
    let ch = PluginSpec::default_chorus();
    let bc = PluginSpec::default_bitcrusher();
    vec![
        ScannedPlugin {
            descriptor: PluginDescriptor {
                format: fm.format,
                kind: PluginKind::Instrument,
                plugin_id: fm.plugin_id,
                name: fm.name,
                vendor: fm.vendor,
                params: fm.params,
            },
            builtin: true,
            bridge_ready: true,
        },
        ScannedPlugin {
            descriptor: PluginDescriptor {
                format: ch.format,
                kind: PluginKind::Effect,
                plugin_id: ch.plugin_id,
                name: ch.name,
                vendor: ch.vendor,
                params: ch.params,
            },
            builtin: true,
            bridge_ready: true,
        },
        ScannedPlugin {
            descriptor: PluginDescriptor {
                format: bc.format,
                kind: PluginKind::Effect,
                plugin_id: bc.plugin_id,
                name: bc.name,
                vendor: bc.vendor,
                params: bc.params,
            },
            builtin: true,
            bridge_ready: true,
        },
    ]
}

pub fn standard_plugin_dirs() -> Vec<(PluginFormat, PathBuf)> {
    let mut dirs = Vec::new();
    if let Ok(clap_env) = std::env::var("CLAP_PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for part in clap_env.split(sep).filter(|s| !s.trim().is_empty()) {
            dirs.push((PluginFormat::Clap, PathBuf::from(part.trim())));
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push((PluginFormat::Clap, home.join(".clap")));
            dirs.push((PluginFormat::Vst3, home.join(".vst3")));
        }
        dirs.push((PluginFormat::Clap, PathBuf::from("/usr/lib/clap")));
        dirs.push((PluginFormat::Vst3, PathBuf::from("/usr/lib/vst3")));
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push((PluginFormat::Clap, home.join("Library/Audio/Plug-Ins/CLAP")));
            dirs.push((PluginFormat::Vst3, home.join("Library/Audio/Plug-Ins/VST3")));
        }
        dirs.push((
            PluginFormat::Clap,
            PathBuf::from("/Library/Audio/Plug-Ins/CLAP"),
        ));
        dirs.push((
            PluginFormat::Vst3,
            PathBuf::from("/Library/Audio/Plug-Ins/VST3"),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(common) = std::env::var_os("CommonProgramFiles").map(PathBuf::from) {
            dirs.push((PluginFormat::Clap, common.join("CLAP")));
            dirs.push((PluginFormat::Vst3, common.join("VST3")));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push((PluginFormat::Clap, local.join("Programs/Common/CLAP")));
            dirs.push((PluginFormat::Vst3, local.join("Programs/Common/VST3")));
        }
    }
    dirs
}

pub fn find_worker_binary() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "oxyloops-plugin-worker.exe"
    } else {
        "oxyloops-plugin-worker"
    };
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let cand = dir.join(exe_name);
    if cand.is_file() {
        return Some(cand);
    }
    if let Some(parent) = dir.parent() {
        let cand2 = parent.join(exe_name);
        if cand2.is_file() {
            return Some(cand2);
        }
    }
    None
}

pub fn scan_plugins(config: &PluginConfig) -> Vec<ScannedPlugin> {
    let mut out = builtin_plugins();
    let has_external = config.external_bridge.as_ref().is_some_and(|p| p.is_file());
    let mut dirs = standard_plugin_dirs();
    for custom in &config.custom_dirs {
        dirs.push((PluginFormat::Clap, custom.clone()));
        dirs.push((PluginFormat::Vst3, custom.clone()));
    }
    let mut seen_paths = HashSet::new();
    for (fmt, dir) in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let matched = matches!(
                (fmt, ext.as_str()),
                (PluginFormat::Clap, "clap") | (PluginFormat::Vst3, "vst3")
            );
            if !matched || !seen_paths.insert(path.clone()) {
                continue;
            }
            let stem = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let sanitized_id: String = stem
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .collect();
            let plugin_id = format!("external.{}.{}", fmt.label().to_lowercase(), sanitized_id);
            out.push(ScannedPlugin {
                descriptor: PluginDescriptor {
                    format: fmt,
                    kind: PluginKind::Effect,
                    plugin_id,
                    name: stem,
                    vendor: "External Bundle".into(),
                    params: Vec::new(),
                },
                builtin: false,
                bridge_ready: has_external,
            });
        }
    }
    out
}

#[derive(Clone, Debug)]
struct ActiveBinding {
    binding_id: u64,
    spec: PluginSpec,
    bypassed: bool,
}

fn collect_active_bindings(song: &Song) -> Vec<ActiveBinding> {
    let mut out = Vec::new();
    for ch in &song.channels {
        if ch.generator == Generator::Plugin
            && ch.sample.is_none()
            && let Some(spec) = &ch.plugin
        {
            out.push(ActiveBinding {
                binding_id: channel_binding_id(ch.id),
                spec: spec.clone(),
                bypassed: ch.mute,
            });
        }
    }
    for trk in &song.mixer_tracks {
        for (slot_idx, ins) in trk.inserts.slots.iter().enumerate() {
            if let Effect::Plugin(spec) = &ins.effect {
                out.push(ActiveBinding {
                    binding_id: track_insert_binding_id(trk.id, slot_idx),
                    spec: spec.clone(),
                    bypassed: trk.inserts.bypass || ins.bypass,
                });
            }
        }
    }
    for (slot_idx, ins) in song.master_inserts.slots.iter().enumerate() {
        if let Effect::Plugin(spec) = &ins.effect {
            out.push(ActiveBinding {
                binding_id: master_insert_binding_id(slot_idx),
                spec: spec.clone(),
                bypassed: song.master_inserts.bypass || ins.bypass,
            });
        }
    }
    out
}

struct WorkerConn {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    loaded: HashMap<u64, PluginSpec>,
}

impl WorkerConn {
    fn spawn(bin: &Path) -> Result<Self, String> {
        let mut child = Command::new(bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not launch plugin worker: {e}"))?;
        let stdin = BufWriter::new(
            child
                .stdin
                .take()
                .ok_or_else(|| "Missing worker stdin".to_string())?,
        );
        let stdout = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| "Missing worker stdout".to_string())?,
        );
        let mut conn = Self {
            child,
            stdin,
            stdout,
            loaded: HashMap::new(),
        };
        write_frame(
            &mut conn.stdin,
            &IpcMessage::Hello {
                client: "oxyloops-desktop".into(),
                sample_rate: oxyloops_engine::RATE as u32,
                block_size: oxyloops_song::realtime::BLOCK as u32,
            },
        )?;
        match read_frame(&mut conn.stdout)? {
            IpcMessage::HelloAck {
                protocol_version: 1,
                ..
            } => Ok(conn),
            other => Err(format!("Unexpected plugin handshake: {other:?}")),
        }
    }

    fn sync_binding(&mut self, binding_id: u64, spec: &PluginSpec) -> Result<(), String> {
        if let Some(prev) = self.loaded.get(&binding_id) {
            if prev.plugin_id == spec.plugin_id && prev.state_b64 == spec.state_b64 {
                for p in &spec.params {
                    let changed = prev
                        .params
                        .iter()
                        .find(|x| x.id == p.id)
                        .is_none_or(|x| (x.value - p.value).abs() > 1e-5);
                    if changed {
                        write_frame(
                            &mut self.stdin,
                            &IpcMessage::SetParam {
                                instance_id: binding_id,
                                param_id: p.id,
                                value: p.value,
                            },
                        )?;
                    }
                }
                self.loaded.insert(binding_id, spec.clone());
                return Ok(());
            }
            let _ = write_frame(
                &mut self.stdin,
                &IpcMessage::Unload {
                    instance_id: binding_id,
                },
            );
        }
        write_frame(
            &mut self.stdin,
            &IpcMessage::Load {
                instance_id: binding_id,
                spec: spec.clone(),
            },
        )?;
        match read_frame(&mut self.stdout)? {
            IpcMessage::LoadResult { ok: true, .. } => {
                self.loaded.insert(binding_id, spec.clone());
                Ok(())
            }
            IpcMessage::LoadResult {
                ok: false, error, ..
            } => Err(error.unwrap_or_else(|| "Plugin load rejected".into())),
            other => Err(format!("Unexpected load reply: {other:?}")),
        }
    }

    fn shutdown(mut self) {
        let _ = write_frame(&mut self.stdin, &IpcMessage::Shutdown);
        let _ = self.child.wait();
    }
}

enum HostMsg {
    Sync(Vec<ActiveBinding>),
    Restart(Option<PathBuf>),
    Shutdown,
}

#[derive(Default)]
struct SharedStatuses {
    worker_alive: bool,
    worker_path: Option<PathBuf>,
    last_error: Option<String>,
    bindings: HashMap<u64, BindingStatus>,
}

pub struct PluginHost {
    pub config: PluginConfig,
    pub catalog: Vec<ScannedPlugin>,
    bridge: Arc<PluginRtBridge>,
    tx: Option<mpsc::Sender<HostMsg>>,
    statuses: Arc<Mutex<SharedStatuses>>,
    shutdown: Arc<AtomicBool>,
    worker_thread: Option<JoinHandle<()>>,
}

impl PluginHost {
    pub fn new(live: bool) -> Self {
        let config = PluginConfig::default();
        let catalog = scan_plugins(&config);
        let bridge = Arc::new(PluginRtBridge::new());
        let worker_bin = if live { find_worker_binary() } else { None };
        let statuses = Arc::new(Mutex::new(SharedStatuses {
            worker_alive: false,
            worker_path: worker_bin.clone(),
            last_error: None,
            bindings: HashMap::new(),
        }));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let worker_thread = if live {
            let t_bridge = bridge.clone();
            let t_statuses = statuses.clone();
            let t_shutdown = shutdown.clone();
            Some(
                std::thread::Builder::new()
                    .name("oxyloops-plugin-ipc".into())
                    .spawn(move || {
                        run_ipc_loop(worker_bin, rx, t_bridge, t_statuses, t_shutdown);
                    })
                    .expect("spawn plugin ipc thread"),
            )
        } else {
            None
        };
        Self {
            config,
            catalog,
            bridge,
            tx: live.then_some(tx),
            statuses,
            shutdown,
            worker_thread,
        }
    }

    pub fn rt_bridge(&self) -> Arc<PluginRtBridge> {
        self.bridge.clone()
    }

    pub fn rescan(&mut self) {
        self.catalog = scan_plugins(&self.config);
    }

    pub fn sync_song(&self, song: &Song) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(HostMsg::Sync(collect_active_bindings(song)));
        }
    }

    pub fn restart_bridge(&self, song: &Song) {
        if let Some(tx) = &self.tx {
            let bin = find_worker_binary();
            let _ = tx.send(HostMsg::Restart(bin));
            let _ = tx.send(HostMsg::Sync(collect_active_bindings(song)));
        }
    }

    pub fn binding_status(&self, binding_id: u64) -> BindingStatus {
        self.statuses
            .lock()
            .ok()
            .and_then(|s| s.bindings.get(&binding_id).copied())
            .unwrap_or(BindingStatus::Missing)
    }

    pub fn bridge_summary(&self) -> (bool, Option<String>, Option<String>) {
        let Ok(s) = self.statuses.lock() else {
            return (false, None, None);
        };
        (
            s.worker_alive,
            s.worker_path.as_ref().map(|p| p.display().to_string()),
            s.last_error.clone(),
        )
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(HostMsg::Shutdown);
        }
        if let Some(handle) = self.worker_thread.take() {
            let _ = handle.join();
        }
    }
}

fn run_ipc_loop(
    mut worker_bin: Option<PathBuf>,
    rx: mpsc::Receiver<HostMsg>,
    bridge: Arc<PluginRtBridge>,
    statuses: Arc<Mutex<SharedStatuses>>,
    shutdown: Arc<AtomicBool>,
) {
    let mut conn: Option<WorkerConn> = None;
    let mut slot_bindings = [0u64; MAX_PLUGIN_SLOTS];
    let mut active_bindings: Vec<ActiveBinding> = Vec::new();

    while !shutdown.load(Ordering::Relaxed) {
        let mut need_sync = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                HostMsg::Sync(list) => {
                    active_bindings = list;
                    need_sync = true;
                }
                HostMsg::Restart(bin) => {
                    if let Some(old) = conn.take() {
                        old.shutdown();
                    }
                    worker_bin = bin;
                    for (idx, b) in slot_bindings.iter_mut().enumerate() {
                        *b = 0;
                        bridge.unbind_slot(idx);
                    }
                    if let Ok(mut s) = statuses.lock() {
                        s.worker_alive = false;
                        s.last_error = None;
                        s.bindings.clear();
                    }
                    need_sync = true;
                }
                HostMsg::Shutdown => {
                    if let Some(old) = conn.take() {
                        old.shutdown();
                    }
                    return;
                }
            }
        }

        if need_sync {
            if !active_bindings.is_empty()
                && conn.is_none()
                && let Some(bin) = &worker_bin
            {
                match WorkerConn::spawn(bin) {
                    Ok(c) => {
                        conn = Some(c);
                        if let Ok(mut s) = statuses.lock() {
                            s.worker_alive = true;
                            s.worker_path = Some(bin.clone());
                            s.last_error = None;
                        }
                    }
                    Err(err) => {
                        if let Ok(mut s) = statuses.lock() {
                            s.worker_alive = false;
                            s.last_error = Some(err);
                        }
                    }
                }
            }

            let mut next_statuses = HashMap::new();
            let mut desired_slots = [0u64; MAX_PLUGIN_SLOTS];
            let mut slot_cursor = 0usize;
            for ab in &active_bindings {
                if ab.bypassed {
                    next_statuses.insert(ab.binding_id, BindingStatus::Bypassed);
                    continue;
                }
                if slot_cursor >= MAX_PLUGIN_SLOTS {
                    next_statuses.insert(ab.binding_id, BindingStatus::Missing);
                    continue;
                }
                if let Some(c) = conn.as_mut() {
                    match c.sync_binding(ab.binding_id, &ab.spec) {
                        Ok(()) => {
                            desired_slots[slot_cursor] = ab.binding_id;
                            if slot_bindings[slot_cursor] != ab.binding_id {
                                slot_bindings[slot_cursor] = ab.binding_id;
                                bridge.bind_slot(slot_cursor, ab.binding_id);
                            }
                            slot_cursor += 1;
                            next_statuses.insert(ab.binding_id, BindingStatus::Running);
                        }
                        Err(_) => {
                            next_statuses.insert(ab.binding_id, BindingStatus::Missing);
                        }
                    }
                } else {
                    next_statuses.insert(ab.binding_id, BindingStatus::Missing);
                }
            }
            for idx in slot_cursor..MAX_PLUGIN_SLOTS {
                if slot_bindings[idx] != 0 {
                    slot_bindings[idx] = 0;
                    bridge.unbind_slot(idx);
                }
                let _ = desired_slots[idx];
            }
            if let Ok(mut s) = statuses.lock() {
                s.bindings = next_statuses;
            }
        }

        let mut did_work = false;
        if let Some(c) = conn.as_mut() {
            let mut crashed = false;
            for (idx, &binding_id) in slot_bindings.iter().enumerate() {
                if binding_id == 0 {
                    continue;
                }
                let Some(req) = bridge.poll_slot_request(idx) else {
                    continue;
                };
                did_work = true;
                let msg = IpcMessage::Process {
                    instance_id: req.binding_id,
                    frames: req.frames as u32,
                    bpm: req.bpm,
                    playing: req.playing,
                    notes: req.notes,
                    in_l: req.in_l,
                    in_r: req.in_r,
                };
                if write_frame(&mut c.stdin, &msg).is_err() {
                    crashed = true;
                    break;
                }
                match read_frame(&mut c.stdout) {
                    Ok(IpcMessage::ProcessResult {
                        ok: true,
                        out_l,
                        out_r,
                        ..
                    }) => {
                        bridge.complete_slot_response(idx, req.binding_id, &out_l, &out_r);
                    }
                    Ok(IpcMessage::ProcessResult { ok: false, .. }) => {
                        let zeros = vec![0f32; req.frames];
                        bridge.complete_slot_response(idx, req.binding_id, &zeros, &zeros);
                    }
                    Err(_) => {
                        crashed = true;
                        break;
                    }
                    _ => {}
                }
            }
            if crashed {
                if let Some(mut dead) = conn.take() {
                    let _ = dead.child.wait();
                }
                for &b in &slot_bindings {
                    if b != 0 {
                        bridge.mark_crashed(b);
                    }
                }
                if let Ok(mut s) = statuses.lock() {
                    s.worker_alive = false;
                    s.last_error = Some("Plugin bridge exited unexpectedly".into());
                    for ab in &active_bindings {
                        if !ab.bypassed {
                            s.bindings.insert(ab.binding_id, BindingStatus::Crashed);
                        }
                    }
                }
            }
        }

        if !did_work {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    if let Some(old) = conn.take() {
        old.shutdown();
    }
}

pub struct OfflinePluginSession {
    conn: WorkerConn,
}

impl OfflinePluginSession {
    pub fn open(bin: &Path) -> Result<Self, String> {
        Ok(Self {
            conn: WorkerConn::spawn(bin)?,
        })
    }
}

impl Drop for OfflinePluginSession {
    fn drop(&mut self) {
        let _ = write_frame(&mut self.conn.stdin, &IpcMessage::Shutdown);
        let _ = self.conn.child.wait();
    }
}

impl PluginProcessor for OfflinePluginSession {
    fn process_instrument(
        &mut self,
        channel_id: u32,
        spec: &PluginSpec,
        bpm: u16,
        playing: bool,
        notes: &[PluginNoteEvent],
        out: &mut [[f32; 2]],
    ) -> bool {
        let binding_id = channel_binding_id(channel_id);
        if self.conn.sync_binding(binding_id, spec).is_err() {
            return false;
        }
        let n = out.len();
        if write_frame(
            &mut self.conn.stdin,
            &IpcMessage::Process {
                instance_id: binding_id,
                frames: n as u32,
                bpm,
                playing,
                notes: notes.to_vec(),
                in_l: Vec::new(),
                in_r: Vec::new(),
            },
        )
        .is_err()
        {
            return false;
        }
        match read_frame(&mut self.conn.stdout) {
            Ok(IpcMessage::ProcessResult {
                ok: true,
                out_l,
                out_r,
                ..
            }) => {
                for i in 0..n.min(out_l.len()).min(out_r.len()) {
                    out[i] = [out_l[i], out_r[i]];
                }
                true
            }
            _ => false,
        }
    }

    fn process_effect(
        &mut self,
        binding_id: u64,
        spec: &PluginSpec,
        bpm: u16,
        playing: bool,
        buf: &mut [[f32; 2]],
    ) -> bool {
        if self.conn.sync_binding(binding_id, spec).is_err() {
            return false;
        }
        let n = buf.len();
        let in_l: Vec<f32> = buf.iter().map(|f| f[0]).collect();
        let in_r: Vec<f32> = buf.iter().map(|f| f[1]).collect();
        if write_frame(
            &mut self.conn.stdin,
            &IpcMessage::Process {
                instance_id: binding_id,
                frames: n as u32,
                bpm,
                playing,
                notes: Vec::new(),
                in_l,
                in_r,
            },
        )
        .is_err()
        {
            return false;
        }
        match read_frame(&mut self.conn.stdout) {
            Ok(IpcMessage::ProcessResult {
                ok: true,
                out_l,
                out_r,
                ..
            }) => {
                for i in 0..n.min(out_l.len()).min(out_r.len()) {
                    buf[i] = [out_l[i], out_r[i]];
                }
                true
            }
            _ => false,
        }
    }
}
