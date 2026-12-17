use super::{
    process::Process, AtomicBool, Audio, Cache, Command, Duration, Path, PathBuf, MAX_ENTRY_BYTES,
};
use std::{
    collections::VecDeque,
    fs,
    os::unix::fs::MetadataExt,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Instant,
};

type Stamp = (u64, u64, i64, i64);
fn stamp(m: &fs::Metadata) -> Stamp {
    (m.ino(), m.len(), m.mtime(), m.mtime_nsec())
}

pub(super) fn rhvoice_stamp(binary: &Path, data: Option<&Path>, profile: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    binary.hash(&mut hash);
    fs::metadata(binary).ok().map(|m| stamp(&m)).hash(&mut hash);
    let roots = match data {
        Some(dir) => vec![dir.join("voices")],
        None => vec![
            PathBuf::from("/usr/share/RHVoice/voices"),
            PathBuf::from("/usr/local/share/RHVoice/voices"),
        ],
    };
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut files = Vec::new();
        for entry in entries.flatten() {
            if !profile
                .split('+')
                .any(|p| entry.file_name().to_string_lossy().eq_ignore_ascii_case(p))
            {
                continue;
            }
            if let Ok(items) = fs::read_dir(entry.path()) {
                for f in items.flatten() {
                    files.push((f.path(), f.metadata().ok().map(|m| stamp(&m))));
                }
            }
        }
        files.sort();
        files.hash(&mut hash);
    }
    hash.finish()
}

#[derive(Default)]
struct Memory {
    entries: VecDeque<(PathBuf, Stamp, Audio)>,
    bytes: usize,
    limit: usize,
}
impl Memory {
    fn insert(&mut self, path: &Path, audio: &Audio, meta: &fs::Metadata) {
        let size = audio.pcm.len();
        if size > self.limit {
            return;
        }
        if let Some(i) = self.entries.iter().position(|(p, _, _)| p == path) {
            self.bytes -= self.entries.remove(i).unwrap().2.pcm.len();
        }
        while self.bytes + size > self.limit {
            self.bytes -= self.entries.pop_front().unwrap().2.pcm.len();
        }
        self.entries
            .push_back((path.into(), stamp(meta), audio.clone()));
        self.bytes += size;
    }
}

type WriteJob = (Cache, PathBuf, Audio);
pub(super) struct Runtime {
    idle: Mutex<VecDeque<(String, Process)>>,
    route: Mutex<Option<(Instant, String)>>,
    memory: Arc<Mutex<Memory>>,
    sender: Option<mpsc::SyncSender<WriteJob>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Runtime {
    pub fn new(limit: u32) -> Self {
        let memory = Arc::new(Mutex::new(Memory {
            limit: limit.min(8) as usize * 1024 * 1024,
            ..Memory::default()
        }));
        let (sender, rx) = mpsc::sync_channel::<WriteJob>(2);
        let shared = memory.clone();
        let worker = if limit == 0 {
            None
        } else {
            thread::Builder::new()
                .name("mikra-cache".into())
                .spawn(move || {
                    for (cache, path, audio) in rx {
                        if cache.store_wav_pcm(&path, audio.rate, &audio.pcm).is_ok() {
                            if let Ok(meta) = fs::symlink_metadata(&path) {
                                shared.lock().unwrap().insert(&path, &audio, &meta);
                            }
                        }
                    }
                })
                .ok()
        };
        Self {
            memory,
            worker,
            sender: Some(sender),
            idle: Mutex::default(),
            route: Mutex::default(),
        }
    }

    pub fn route(
        &self,
        resolve: impl FnOnce() -> Result<String, String>,
    ) -> Result<String, String> {
        if let Some((at, name)) = &*self.route.lock().unwrap() {
            if at.elapsed() < Duration::from_secs(2) {
                return Ok(name.clone());
            }
        }
        let name = resolve()?;
        *self.route.lock().unwrap() = Some((Instant::now(), name.clone()));
        Ok(name)
    }

    pub fn piper(
        &self,
        id: String,
        mut command: Command,
        line: &str,
        rate: u32,
        cancel: &AtomicBool,
    ) -> Result<Audio, String> {
        // Check out an idle engine without holding the pool lock during synthesis.
        let existing = {
            let mut idle = self.idle.lock().unwrap();
            idle.iter()
                .position(|(key, _)| key == &id)
                .and_then(|i| idle.remove(i))
        };
        let reused = existing.is_some();
        let mut proc = match existing {
            Some((_, proc)) => proc,
            None => Process::spawn(&mut command, "Piper", true)?,
        };
        // An idle child can exit between requests, even after a liveness check.
        // No samples have reached the player yet, so one replay is safe.
        let started = Instant::now();
        let data = match proc.wav(line, cancel) {
            Err(_)
                if reused
                    && !cancel.load(std::sync::atomic::Ordering::Relaxed)
                    && started.elapsed() < super::process::WAV_TIMEOUT =>
            {
                drop(proc);
                proc = Process::spawn(&mut command, "Piper", true)?;
                proc.wav(line, cancel)?
            }
            result => result?,
        };
        let mut samples = &data[..];
        if super::wav_rate(&mut samples, "Piper")? != Some(rate) {
            return Err("Piper sample rate differs from model configuration.".into());
        }
        let audio = Audio::checked(rate, samples.to_vec(), "Piper")?;
        let mut idle = self.idle.lock().unwrap();
        idle.retain(|(key, _)| key != &id);
        idle.push_back((id, proc));
        if idle.len() > 2 {
            idle.pop_front();
        }
        Ok(audio)
    }
    pub fn store(&self, cache: &Cache, path: PathBuf, audio: &Audio) {
        if audio.pcm.len() <= MAX_ENTRY_BYTES && cache.fits(audio.pcm.len() + 44) {
            // A full queue skips the cache write, never the spoken words.
            let _ = self
                .sender
                .as_ref()
                .unwrap()
                .try_send((cache.clone(), path, audio.clone()));
        }
    }
    pub fn remember(&self, path: &Path, audio: &Audio, meta: &fs::Metadata) {
        self.memory.lock().unwrap().insert(path, audio, meta);
    }
    pub fn recall(&self, path: &Path) -> Option<Audio> {
        let meta = fs::symlink_metadata(path).ok()?;
        let mut mem = self.memory.lock().unwrap();
        let i = mem
            .entries
            .iter()
            .position(|(p, s, _)| p == path && *s == stamp(&meta))?;
        let entry = mem.entries.remove(i)?;
        let result = entry.2.clone();
        mem.entries.push_back(entry);
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restarts_a_one_shot_engine() {
        let root = std::env::temp_dir().join(format!("mikra-restart-{}", std::process::id()));
        let cache = Cache::new(root.clone(), 2);
        let path = cache.entry_path("v", "en", "175", false, "one");
        cache.store_wav_pcm(&path, 22050, &[4; 8192]).unwrap();
        let rt = Runtime::new(0);
        for _ in 0..2 {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", r#"read -r line && cat "$1""#, "speaker"])
                .arg(&path);
            rt.piper(
                "voice".into(),
                cmd,
                "test\n",
                22050,
                &AtomicBool::new(false),
            )
            .unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn memory_is_bounded_and_clear_invalidates_hits() {
        let root = std::env::temp_dir().join(format!("mikra-memory-{}", std::process::id()));
        let cache = Cache::new(root.clone(), 2);
        let rt = Runtime::new(1);
        let first = cache.entry_path("v", "en", "175", false, "one");
        let second = cache.entry_path("v", "en", "175", false, "two");
        let audio = Audio::checked(22050, vec![2; 600_000], "test").unwrap();
        for path in [&first, &second] {
            cache.store_wav_pcm(path, audio.rate, &audio.pcm).unwrap();
            rt.remember(path, &audio, &fs::metadata(path).unwrap());
            assert!(rt.recall(path).is_some());
        }
        assert!(rt.recall(&first).is_none());
        cache.clear().unwrap();
        assert!(rt.recall(&second).is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn detects_rhvoice_model_replacement() {
        let root = std::env::temp_dir().join(format!("mikra-voice-change-{}", std::process::id()));
        let dir = root.join("voices/yuriy");
        fs::create_dir_all(&dir).unwrap();
        let fingerprint = || rhvoice_stamp(Path::new("RHVoice-test"), Some(&root), "Yuriy");
        fs::write(dir.join("voice.data"), b"before").unwrap();
        let before = fingerprint();
        fs::write(dir.join("voice.data"), b"new").unwrap();
        assert_ne!(before, fingerprint());
        fs::remove_dir_all(root).unwrap();
    }
}
