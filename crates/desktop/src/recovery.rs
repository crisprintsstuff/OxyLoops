//! Atomic crash-recovery autosave store using `.oxyloops.zip` bundles in a private local directory.
use oxyloops_song::Song;
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const BUNDLE_FILE: &str = "autosave.oxyloops.zip";
const META_FILE: &str = "recovery.meta.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryMeta {
    pub saved_unix_secs: u64,
    pub bpm: u16,
    pub bars: usize,
    pub channels: usize,
}

impl RecoveryMeta {
    fn to_json(&self) -> Vec<u8> {
        format!(
            "{{\n  \"saved_unix_secs\": {},\n  \"bpm\": {},\n  \"bars\": {},\n  \"channels\": {}\n}}\n",
            self.saved_unix_secs, self.bpm, self.bars, self.channels
        )
        .into_bytes()
    }

    fn from_json(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?.trim();
        let inner = text.strip_prefix('{')?.strip_suffix('}')?;
        let mut saved_unix_secs = None;
        let mut bpm = None;
        let mut bars = None;
        let mut channels = None;
        for part in inner.split(',') {
            let (k, v) = part.split_once(':')?;
            let key = k.trim().trim_matches('"');
            let val = v.trim();
            match key {
                "saved_unix_secs" => saved_unix_secs = Some(val.parse::<u64>().ok()?),
                "bpm" => bpm = Some(val.parse::<u16>().ok()?),
                "bars" => bars = Some(val.parse::<usize>().ok()?),
                "channels" => channels = Some(val.parse::<usize>().ok()?),
                _ => return None,
            }
        }
        Some(Self {
            saved_unix_secs: saved_unix_secs?,
            bpm: bpm?,
            bars: bars?,
            channels: channels?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct RecoveryStore {
    dir: PathBuf,
}

impl RecoveryStore {
    pub fn default_dir() -> Self {
        let base = if cfg!(target_os = "macos") {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|h| h.join("Library/Application Support/OxyLoops/recovery"))
        } else if cfg!(target_os = "windows") {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .map(|d| d.join("OxyLoops").join("recovery"))
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .map(|h| h.join(".local/share"))
                })
                .map(|d| d.join("oxyloops/recovery"))
        };
        let dir = base.unwrap_or_else(|| std::env::temp_dir().join("oxyloops-recovery"));
        Self { dir }
    }

    #[cfg(test)]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn bundle_path(&self) -> PathBuf {
        self.dir.join(BUNDLE_FILE)
    }

    fn meta_path(&self) -> PathBuf {
        self.dir.join(META_FILE)
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir).map_err(|e| e.to_string())?;
        tmp.write_all(bytes).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn write_snapshot(&self, song: &Song) -> Result<RecoveryMeta, String> {
        let bundle = song.save_bundle()?;
        let saved_unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let meta = RecoveryMeta {
            saved_unix_secs,
            bpm: song.bpm,
            bars: song.bars,
            channels: song.channels.len(),
        };
        self.write_atomic(&self.bundle_path(), &bundle)?;
        self.write_atomic(&self.meta_path(), &meta.to_json())?;
        Ok(meta)
    }

    pub fn pending(&self) -> Option<RecoveryMeta> {
        if !self.bundle_path().is_file() {
            return None;
        }
        let bytes = std::fs::read(self.meta_path()).ok()?;
        let meta = RecoveryMeta::from_json(&bytes)?;
        (meta.bars > 0 && meta.channels > 0 && (40..=240).contains(&meta.bpm)).then_some(meta)
    }

    pub fn load_snapshot(&self) -> Result<Song, String> {
        let bytes = std::fs::read(self.bundle_path()).map_err(|e| e.to_string())?;
        Song::load_bundle(&bytes)
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_file(self.meta_path());
        let _ = std::fs::remove_file(self.bundle_path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_snapshot_round_trip_and_clear() {
        let dir = tempfile::tempdir().unwrap();
        let store = RecoveryStore::new(dir.path().to_path_buf());
        assert!(store.pending().is_none());

        let mut song = Song::default();
        song.bpm = 135;
        let meta = store.write_snapshot(&song).unwrap();
        assert_eq!(meta.bpm, 135);
        assert_eq!(store.pending(), Some(meta));
        assert_eq!(store.load_snapshot().unwrap(), song);

        // Corrupt metadata suppresses recovery prompt cleanly.
        std::fs::write(store.meta_path(), b"not-json").unwrap();
        assert!(store.pending().is_none());

        store.clear();
        assert!(!store.bundle_path().exists());
        assert!(!store.meta_path().exists());
    }
}
