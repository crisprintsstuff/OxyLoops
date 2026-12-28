//! Session-only index. A project never specifies a directory for us to scan.
use super::{Sample, import};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    sync::mpsc::{self, Receiver, TryRecvError},
};

const ENTRY_LIMIT: usize = 50_000;
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub folder: String,
    key: String,
}
#[derive(Default)]
pub struct Index {
    pub files: Vec<Entry>,
    pub skipped: usize,
    pub truncated: bool,
}
fn scan(root: &Path) -> Result<Index, String> {
    let mut index = Index::default();
    let mut todo = vec![root.to_path_buf()];
    let mut visited = 0;
    'dirs: while let Some(folder) = todo.pop() {
        let list = match folder.read_dir() {
            Ok(list) => list,
            Err(e) if folder == root => return Err(e.to_string()),
            Err(_) => {
                index.skipped += 1;
                continue;
            }
        };
        for file in list {
            visited += 1;
            if visited > ENTRY_LIMIT {
                index.truncated = true;
                break 'dirs;
            }
            let Ok(file) = file else {
                index.skipped += 1;
                continue;
            };
            let Ok(kind) = file.file_type() else {
                index.skipped += 1;
                continue;
            };
            if kind.is_dir() {
                todo.push(file.path());
                continue;
            }
            // Never follow a nested symbolic link out of the chosen tree.
            if !kind.is_file()
                || !file
                    .path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
            {
                continue;
            }
            let path = file.path();
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let key = relative.to_string_lossy().to_lowercase();
            let folder = relative
                .parent()
                .unwrap_or(Path::new(""))
                .to_string_lossy()
                .into_owned();
            index.files.push(Entry {
                path,
                name: file.file_name().to_string_lossy().into_owned(),
                folder,
                key,
            });
        }
    }
    index
        .files
        .sort_by(|a, b| a.key.cmp(&b.key).then_with(|| a.path.cmp(&b.path)));
    Ok(index)
}

#[derive(Default)]
pub struct Library {
    pub root: Option<PathBuf>,
    pub index: Index,
    pub query: String,
    results: Arc<[usize]>,
    pub favorites: HashSet<PathBuf>,
    pub starred: bool,
    pub auto: bool,
    pub selected: Option<usize>,
    pub sample: Option<Sample>,
    pub error: Option<String>,
    scanning: Option<Receiver<Result<Index, String>>>,
    decoding: Option<(usize, Receiver<Result<Sample, String>>)>,
}
impl Library {
    pub fn browse(&mut self, path: PathBuf) {
        let (tx, rx) = mpsc::channel();
        if self.root.as_ref() != Some(&path) {
            self.query.clear();
            self.starred = false;
        }
        self.results = Arc::default();
        self.root = Some(path.clone());
        self.index = Index::default();
        self.selected = None;
        self.sample = None;
        self.error = None;
        self.decoding = None;
        self.scanning = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(scan(&path));
        });
    }
    /// Keep the filtered list across waveform repaints.
    pub fn matches(&self) -> Arc<[usize]> {
        self.results.clone()
    }
    pub fn filter(&mut self) {
        let key = self.query.trim().to_lowercase();
        self.results = self
            .index
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                f.key.contains(&key) && (!self.starred || self.favorites.contains(&f.path))
            })
            .map(|(i, _)| i)
            .collect();
    }
    pub fn busy(&self) -> bool {
        self.scanning.is_some() || self.decoding.is_some()
    }
    pub fn clear_selection(&mut self) {
        self.selected = None;
        self.sample = None;
        self.error = None;
    }
    pub fn select(&mut self, id: usize) {
        self.selected = Some(id);
        self.sample = None;
        self.error = None;
        // Only one file decode in flight. Rapid selections collapse to the last.
        if self.decoding.is_none() {
            let path = self.index.files[id].path.clone();
            let (tx, rx) = mpsc::channel();
            self.decoding = Some((id, rx));
            std::thread::spawn(move || {
                let _ = tx.send(import(&path));
            });
        }
    }
    /// Returns true once for a fresh selection, for optional auto-audition.
    pub fn poll(&mut self) -> bool {
        if let Some(rx) = &self.scanning {
            match rx.try_recv() {
                Ok(Ok(index)) => self.index = index,
                Ok(Err(msg)) => self.error = Some(msg),
                Err(TryRecvError::Disconnected) => self.error = Some("Scan interrupted".into()),
                Err(TryRecvError::Empty) => return false,
            }
            self.scanning = None;
            self.filter();
            if let Some(i) = self.matches().first() {
                self.select(*i);
            }
        }
        if let Some((id, rx)) = &self.decoding {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Err("WAV decode interrupted".into()),
            };
            let current = Some(*id) == self.selected;
            self.decoding = None;
            if !current {
                if let Some(last) = self.selected {
                    self.select(last);
                }
            } else {
                match result {
                    Ok(sample) => {
                        self.sample = Some(sample);
                        return true;
                    }
                    Err(msg) => self.error = Some(msg),
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };
    fn wait(lib: &mut Library) {
        let start = Instant::now();
        while lib.busy() {
            lib.poll();
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    #[test]
    fn local_scan_search_favorites_and_refresh() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::create_dir(root.join("Kit")).unwrap();
        let wav = oxyloops_engine::wav(&[0.5, -0.5]);
        fs::write(root.join("Kit/Snap.WAV"), &wav).unwrap();
        fs::write(root.join("Test.wav"), &wav).unwrap();
        fs::write(root.join("notes.txt"), "ignore").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root, root.join("Kit/back")).unwrap();
        let mut lib = Library::default();
        lib.browse(root.to_owned());
        wait(&mut lib);
        assert_eq!(lib.index.files.len(), 2);
        assert_eq!(lib.sample.as_ref().unwrap().name, "Snap.WAV");
        lib.query = "kiT".into();
        lib.filter();
        assert_eq!(&*lib.matches(), &[0]);
        lib.query.clear();
        lib.starred = true;
        lib.favorites.insert(root.join("Test.wav"));
        lib.filter();
        assert_eq!(&*lib.matches(), &[1]);
        lib.select(0);
        lib.select(1);
        wait(&mut lib);
        assert_eq!(lib.sample.as_ref().unwrap().name, "Test.wav");
        fs::write(root.join("Test.wav"), b"invalid").unwrap();
        lib.browse(root.to_owned());
        wait(&mut lib);
        assert!(lib.sample.is_none() && lib.error.is_some());
    }
}
