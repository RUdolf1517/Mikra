use crate::{
    config::{Config, Paths},
    speech::Speech,
};
#[cfg(any(target_os = "linux", test))]
use std::io::Write;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

static STAGING_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(any(target_os = "linux", test))]
pub const MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone)]
pub struct Cache {
    dir: PathBuf,
    max_bytes: u64,
    usage: std::sync::Arc<std::sync::Mutex<Option<(SystemTime, u64)>>>,
}

impl Cache {
    pub fn new(dir: PathBuf, limit_mb: u32) -> Self {
        Self {
            dir,
            usage: Default::default(),
            max_bytes: u64::from(limit_mb) * 1024 * 1024,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn fits(&self, size: usize) -> bool {
        size as u64 <= self.max_bytes
    }

    pub fn enabled(&self) -> bool {
        self.max_bytes > 0
    }

    pub fn entry_path(
        &self,
        engine_id: &str,
        language: &str,
        rate: &str,
        robotic: bool,
        text: &str,
    ) -> PathBuf {
        let ext = if cfg!(target_os = "macos") {
            "aiff"
        } else {
            "wav"
        };
        let key = key_hex(engine_id, language, rate, robotic, text);
        self.dir.join(format!("{key}.{ext}"))
    }

    pub fn lookup(&self, path: &Path) -> Option<PathBuf> {
        if !self.enabled() {
            return None;
        }
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || meta.len() <= 44 {
            return None;
        }
        if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(path.to_path_buf())
    }

    pub fn staged_path(&self, destination: &Path) -> Result<PathBuf, String> {
        let pending = self.dir.join(".pending");
        fs::create_dir_all(&pending).map_err(|e| e.to_string())?;
        if !fs::symlink_metadata(&pending).is_ok_and(|m| m.is_dir()) {
            return Err("Invalid cache staging directory".into());
        }
        let seq = STAGING_ID.fetch_add(1, Ordering::Relaxed);
        Ok(pending
            .join(destination.file_name().unwrap())
            .with_extension(format!("part.{}.{seq}", std::process::id())))
    }

    // Work on a private staging path until commit. Keep the directory timestamp
    // stable during synthesis, so writes from other processes invalidate usage.
    fn lock(&self) -> Result<fs::File, String> {
        use std::os::fd::AsRawFd;
        extern "C" {
            fn flock(fd: i32, operation: i32) -> i32;
        }
        let file = fs::File::open(&self.dir).map_err(|e| e.to_string())?;
        // SAFETY: fd stays open for the duration of LOCK_EX and is unlocked on close.
        if unsafe { flock(file.as_raw_fd(), 2) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(file)
    }

    pub fn finalize_staged(&self, staged: &Path, destination: &Path) -> Result<(), String> {
        if !self.enabled() {
            let _ = fs::remove_file(staged);
            return Ok(());
        }
        let len = match fs::metadata(staged) {
            Ok(meta) if meta.is_file() => meta.len(),
            _ => {
                let _ = fs::remove_file(staged);
                return Err("Synthesized cache file is missing.".into());
            }
        };
        if len <= 44 || len > self.max_bytes {
            let _ = fs::remove_file(staged);
            return Ok(());
        }
        let guard = self.lock().inspect_err(|_| {
            let _ = fs::remove_file(staged);
        })?;
        let modified = || guard.metadata().and_then(|m| m.modified()).ok();
        let mut usage = self.usage.lock().unwrap();
        let old = fs::symlink_metadata(destination)
            .ok()
            .filter(|m| m.is_file())
            .map_or(0, |m| m.len());
        let next = usage
            .filter(|(stamp, _)| Some(*stamp) == modified())
            .map(|(_, size)| size.saturating_sub(old).saturating_add(len));
        fs::rename(staged, destination).map_err(|error| {
            let _ = fs::remove_file(staged);
            format!("{}: {error}", destination.display())
        })?;
        let total = match next {
            Some(size) if size <= self.max_bytes => Some(size),
            _ => self.evict(destination),
        };
        *usage = modified().zip(total);
        Ok(())
    }

    #[cfg(any(target_os = "linux", test))]
    pub fn store_wav_pcm(
        &self,
        destination: &Path,
        sample_rate: u32,
        pcm: &[u8],
    ) -> Result<(), String> {
        if !self.enabled() || pcm.is_empty() || pcm.len() > MAX_ENTRY_BYTES {
            return Ok(());
        }
        let even_len = pcm.len() & !1;
        if even_len == 0 || (even_len as u64 + 44) > self.max_bytes {
            return Ok(());
        }
        let staged = self.staged_path(destination)?;
        let header = wav_header(sample_rate, even_len as u32);
        let write = (|| -> std::io::Result<()> {
            let mut file = fs::File::create(&staged)?;
            file.write_all(&header)?;
            file.write_all(&pcm[..even_len])?;
            file.flush()
        })();
        if let Err(error) = write {
            let _ = fs::remove_file(&staged);
            return Err(format!("{}: {error}", staged.display()));
        }
        self.finalize_staged(&staged, destination)
    }

    fn evict(&self, newest: &Path) -> Option<u64> {
        let read_dir = fs::read_dir(&self.dir).ok()?;
        let mut entries = Vec::new();
        let mut total = 0u64;
        for entry in read_dir.flatten() {
            let path = entry.path();
            if !is_cached_audio(&path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let size = meta.len();
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            total = total.saturating_add(size);
            entries.push((modified, path, size));
        }
        if total <= self.max_bytes {
            return Some(total);
        }
        entries.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
        // Leave some room so a full cache does not require a scan per utterance.
        let goal = self.max_bytes - self.max_bytes / 10;
        for (_, path, size) in entries {
            if path == newest {
                continue;
            }
            if total <= goal {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
        Some(total)
    }

    pub fn stats(&self) -> Result<(usize, u64), String> {
        let read_dir = match fs::read_dir(&self.dir) {
            Ok(read_dir) => read_dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
            Err(error) => return Err(format!("{}: {error}", self.dir.display())),
        };
        let mut count = 0usize;
        let mut bytes = 0u64;
        for entry in read_dir.flatten() {
            let path = entry.path();
            if !is_cached_audio(&path) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    count += 1;
                    bytes = bytes.saturating_add(meta.len());
                }
            }
        }
        Ok((count, bytes))
    }

    pub fn clear(&self) -> Result<(usize, u64), String> {
        if !self.dir.try_exists().map_err(|e| e.to_string())? {
            return Ok((0, 0));
        }
        let _guard = self.lock()?;
        *self.usage.lock().unwrap() = None;
        let pending = self.dir.join(".pending");
        if fs::symlink_metadata(&pending).is_ok_and(|m| m.is_dir()) {
            if let Ok(files) = fs::read_dir(pending) {
                for file in files.flatten() {
                    if is_staged_audio(&file.path()) {
                        let _ = fs::remove_file(file.path());
                    }
                }
            }
        }
        let read_dir = match fs::read_dir(&self.dir) {
            Ok(read_dir) => read_dir,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
            Err(error) => return Err(format!("{}: {error}", self.dir.display())),
        };
        let mut count = 0usize;
        let mut bytes = 0u64;
        for entry in read_dir.flatten() {
            let path = entry.path();
            let is_part = is_staged_audio(&path);
            if (!is_cached_audio(&path) && !is_part)
                || !entry.file_type().is_ok_and(|ty| ty.is_file())
            {
                continue;
            }
            let size = entry.metadata().map_or(0, |meta| meta.len());
            if fs::remove_file(&path).is_ok() && !is_part {
                count += 1;
                bytes = bytes.saturating_add(size);
            }
        }
        Ok((count, bytes))
    }
}

pub fn command(paths: &Paths, args: &[String]) -> Result<(), String> {
    let config = Config::load(paths)?;
    let cache = Cache::new(paths.cache.clone(), config.cache_mb);
    match args.first().map(String::as_str) {
        None | Some("status" | "list" | "ls") if args.len() <= 1 => {
            let (count, bytes) = cache.stats()?;
            println!("Cache directory: {}", paths.cache.display());
            if config.cache_mb == 0 {
                println!("Limit:           disabled (cache_mb = 0)");
            } else {
                println!("Limit:           {} MiB", config.cache_mb);
            }
            println!(
                "Warmup on start: {}",
                if config.cache_warmup { "on" } else { "off" }
            );
            println!("Cached entries:  {count} ({})", format_bytes(bytes));
            Ok(())
        }
        Some("clear" | "clean") if args.len() == 1 => {
            let (count, bytes) = cache.clear()?;
            println!(
                "Cleared {count} cached speech file(s) ({}).",
                format_bytes(bytes)
            );
            Ok(())
        }
        Some("warm") if args.len() == 1 => {
            if !cache.enabled() {
                return Err("Speech cache is disabled (cache_mb = 0 in config.conf).".into());
            }
            let texts = config.warmup_texts();
            let speech = Speech::new(&config, paths);
            let warmed = speech.warm_blocking(&texts)?;
            println!(
                "Cached {warmed} phrase(s) ({} total checked) in {}.",
                texts.len(),
                paths.cache.display()
            );
            Ok(())
        }
        _ => Err("Usage: mikra cache [status | clear | warm]".into()),
    }
}

fn is_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_staged_audio(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some((key, suffix)) = name.split_once(".part.") else {
        return false;
    };
    let Some((pid, seq)) = suffix.split_once('.') else {
        return false;
    };
    is_key(key) && pid.parse::<u32>().is_ok() && seq.parse::<u64>().is_ok()
}

fn is_cached_audio(path: &Path) -> bool {
    path.file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(is_key)
        && matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("wav" | "aiff")
        )
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn wav_header(sample_rate: u32, data_bytes: u32) -> [u8; 44] {
    let mut header = [0u8; 44];
    let riff_size = data_bytes.saturating_add(36);
    let byte_rate = sample_rate.saturating_mul(2);
    header[..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&riff_size.to_le_bytes());
    header[8..16].copy_from_slice(b"WAVEfmt ");
    header[16..24].copy_from_slice(b"\x10\0\0\0\x01\0\x01\0");
    header[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    header[32..40].copy_from_slice(b"\x02\0\x10\0data");
    header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    header
}

pub fn key_hex(engine_id: &str, language: &str, rate: &str, robotic: bool, text: &str) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let flags = [u8::from(robotic)];
    let parts: [&[u8]; 6] = [
        b"mikra-speech-v1",
        engine_id.as_bytes(),
        language.as_bytes(),
        rate.as_bytes(),
        &flags,
        normalized.as_bytes(),
    ];
    let mut message = Vec::with_capacity(128 + normalized.len());
    for part in parts {
        message.extend_from_slice(&(part.len() as u64).to_le_bytes());
        message.extend_from_slice(part);
    }
    sha256_bytes(&message)
}

fn sha256_bytes(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (input.len() as u64) * 8;
    let mut padded = Vec::with_capacity((input.len() + 72) & !63);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut schedule = [0u32; 64];
        for (word, bytes) in schedule[..16].iter_mut().zip(chunk.chunks_exact(4)) {
            *word = u32::from_be_bytes(bytes.try_into().unwrap());
        }
        for index in 16..64 {
            let s0 = schedule[index - 15].rotate_right(7)
                ^ schedule[index - 15].rotate_right(18)
                ^ (schedule[index - 15] >> 3);
            let s1 = schedule[index - 2].rotate_right(17)
                ^ schedule[index - 2].rotate_right(19)
                ^ (schedule[index - 2] >> 10);
            schedule[index] = schedule[index - 16]
                .wrapping_add(s0)
                .wrapping_add(schedule[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for (round, &k) in K.iter().enumerate() {
            let sum1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(sum1)
                .wrapping_add(choice)
                .wrapping_add(k)
                .wrapping_add(schedule[round]);
            let sum0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = sum0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut hex = String::with_capacity(64);
    for word in state {
        use std::fmt::Write as _;
        let _ = write!(hex, "{word:08x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn sha256_matches_nist_vector_and_separates_all_speech_parameters() {
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let base = key_hex("piper:dmitri", "ru", "175", false, "Добрый день!");
        assert_eq!(
            base,
            key_hex("piper:dmitri", "ru", "175", false, "  Добрый   день! ")
        );
        assert_ne!(
            base,
            key_hex("piper:denis", "ru", "175", false, "Добрый день!")
        );
        assert_ne!(
            base,
            key_hex("piper:dmitri", "en", "175", false, "Добрый день!")
        );
        assert_ne!(
            base,
            key_hex("piper:dmitri", "ru", "200", false, "Добрый день!")
        );
        assert_ne!(
            base,
            key_hex("piper:dmitri", "ru", "175", true, "Добрый день!")
        );
        assert_ne!(
            base,
            key_hex("piper:dmitri", "ru", "175", false, "Добрый вечер!")
        );
    }

    #[test]
    fn stores_evicts_oldest_entries_and_clears_cache() {
        let dir = std::env::temp_dir().join(format!("mikra-cache-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cache = Cache {
            dir: dir.clone(),
            max_bytes: 2500,
            usage: Default::default(),
        };
        let first = cache.entry_path("test", "en", "175", false, "first");
        let second = cache.entry_path("test", "en", "175", false, "second");
        let third = cache.entry_path("test", "en", "175", false, "third");

        let unrelated = [
            dir.join("memo.wav"),
            dir.join("song.aiff"),
            dir.join("a.part.txt"),
        ];
        fs::create_dir_all(&dir).unwrap();
        for path in &unrelated {
            fs::write(path, vec![0; 3000]).unwrap();
        }
        let staged = cache.staged_path(&first).unwrap();
        fs::write(&staged, b"partial").unwrap();
        let pcm = vec![1u8; 1000];
        cache.store_wav_pcm(&first, 22050, &pcm).unwrap();
        let older = SystemTime::now() - Duration::from_secs(30);
        fs::OpenOptions::new()
            .write(true)
            .open(&first)
            .unwrap()
            .set_modified(older)
            .unwrap();

        cache.store_wav_pcm(&second, 22050, &pcm).unwrap();
        assert_eq!(cache.stats().unwrap().0, 2);

        // Touch `first` so `second` becomes the oldest entry before adding `third`.
        let newer = SystemTime::now() + Duration::from_secs(5);
        fs::OpenOptions::new()
            .write(true)
            .open(&first)
            .unwrap()
            .set_modified(newer)
            .unwrap();
        let older_second = SystemTime::now() - Duration::from_secs(60);
        fs::OpenOptions::new()
            .write(true)
            .open(&second)
            .unwrap()
            .set_modified(older_second)
            .unwrap();

        cache.store_wav_pcm(&third, 22050, &pcm).unwrap();
        assert!(cache.lookup(&first).is_some());
        assert!(cache.lookup(&third).is_some());
        assert!(cache.lookup(&second).is_none());

        let (removed, _) = cache.clear().unwrap();
        assert_eq!(removed, 2);
        assert!(!staged.exists());
        assert!(unrelated.iter().all(|path| path.exists()));
        assert_eq!(cache.stats().unwrap(), (0, 0));
        let _ = fs::remove_dir_all(&dir);
    }
}
