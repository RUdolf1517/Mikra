use super::{process::Process, AtomicBool, Audio, Command, Duration};
use std::time::Instant;

// Keep one explicitly routed player through contiguous audio at the same
// native rate. Drain on submission boundaries so cancellation and errors
// retain their meaning. No leading or trailing padding between chunks.
pub(super) struct Output {
    device: String,
    player: Option<(u32, Process)>,
}
impl Output {
    pub fn new(device: String) -> Self {
        Self {
            device,
            player: None,
        }
    }
    pub fn push(&mut self, audio: &Audio, cancel: &AtomicBool) -> Result<(), String> {
        let rate = audio.rate;
        if self.player.as_ref().is_some_and(|(r, _)| *r != rate) {
            self.finish(cancel)?;
        }
        if self.player.is_none() {
            let mut command = Command::new("pw-play");
            command.args([
                "--raw",
                "--rate",
                &rate.to_string(),
                "--channels",
                "1",
                "--format",
                "s16",
                "--latency",
                "50ms",
                "--target",
                &self.device,
                "--properties",
                "{ node.dont-fallback = true node.dont-reconnect = true node.dont-move = true }",
                "-",
            ]);
            let mut player = Process::spawn(&mut command, "pw-play", false)?;
            player.send(
                &vec![0; rate as usize * 60 / 1000 * 2],
                Instant::now() + Duration::from_secs(5),
                cancel,
            )?;
            self.player = Some((rate, player));
        }
        let duration = audio.pcm.len() as u64 / (2 * u64::from(rate));
        self.player.as_mut().unwrap().1.send(
            &audio.pcm,
            Instant::now() + Duration::from_secs(duration + 8),
            cancel,
        )
    }
    pub fn finish(&mut self, cancel: &AtomicBool) -> Result<(), String> {
        if let Some((rate, mut player)) = self.player.take() {
            let until = Instant::now() + Duration::from_secs(8);
            player.send(&vec![0; rate as usize * 120 / 1000 * 2], until, cancel)?;
            player.finish(until, cancel)?;
        }
        Ok(())
    }
}

// Only probe Mikra's own virtual source. Disable fallback so that losing the
// source can never silently switch the probe to a hardware microphone.
pub fn verify(play: impl FnOnce(&mut Vec<f32>) -> Result<(), String>) -> Result<(), String> {
    use std::{sync::atomic::Ordering, thread};
    let mut command = Command::new("pw-record");
    command.args([
        "--raw",
        "--rate",
        "48000",
        "--channels",
        "1",
        "--format",
        "s16",
        "--latency",
        "25ms",
        "--target",
        "mikra_microphone",
        "--properties",
        "{ node.dont-fallback = true node.dont-reconnect = true node.dont-move = true }",
        "-",
    ]);
    let mut source = Process::spawn(&mut command, "pw-record", true)?;
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let flag = &stop;
        let capture = scope.spawn(move || -> Result<Vec<u8>, String> {
            let until = Instant::now() + Duration::from_secs(60);
            let mut buf = [0; 4096];
            let mut pcm = Vec::new();
            while pcm.len() < 60 * 48000 * 2 {
                match source.read(&mut buf, until, flag) {
                    Ok(0) => break,
                    Ok(count) => pcm.extend_from_slice(&buf[..count]),
                    Err(_) if flag.load(Ordering::Relaxed) => break,
                    Err(err) => return Err(err),
                }
            }
            Ok(pcm)
        });
        let mut reference = Vec::new();
        let result = play(&mut reference);
        if result.is_ok() && !capture.is_finished() {
            thread::sleep(Duration::from_millis(250));
        }
        stop.store(true, Ordering::Relaxed);
        let detected = capture.join().map_err(|_| "Audio probe failed.")?;
        result?;
        let pcm = detected?;
        // Search all four 5 ms phases of the 20 ms frames. Recording and
        // playback start independently, so their frame edges rarely align.
        let mut received = Vec::new();
        let matched = (0..4).any(|phase| {
            let Some(samples) = pcm.get(phase * 240 * 2..) else {
                return false;
            };
            received.clear();
            levels(&mut received, samples, 48000);
            matches_speech(&reference, &received)
        });
        if !matched {
            return Err("Test speech not detected on Mikra Microphone. Check mute, volume and PipeWire links with mikra check.".into());
        }
        println!("Detected audio on Mikra Microphone.");
        Ok(())
    })
}

// Mean absolute amplitude per 20 ms. Use exact frame boundaries even
// for rates that aren't multiples of 50. Only used for check --audio.
pub(super) fn levels(out: &mut Vec<f32>, pcm: &[u8], rate: u32) {
    let mut start = 0;
    for frame in 1.. {
        let end = (frame * rate as usize / 50) * 2;
        if end > pcm.len() {
            break;
        }
        let sum: f32 = pcm[start..end]
            .chunks_exact(2)
            .map(|v| i16::from_le_bytes([v[0], v[1]]).unsigned_abs() as f32)
            .sum();
        out.push(sum * 2.0 / (end - start) as f32);
        start = end;
    }
}

// Normalized envelope correlation tolerates routing delay and gain changes.
// Reject silence, constant noise and short transient peaks.
fn matches_speech(reference: &[f32], received: &[f32]) -> bool {
    if reference.len() < 8 {
        return false;
    }
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let base = mean(reference);
    let energy = reference.iter().map(|x| (x - base).powi(2)).sum::<f32>();
    received.windows(reference.len()).any(|window| {
        if window.iter().filter(|x| **x > 32.0).take(4).count() < 4 {
            return false;
        }
        let offset = mean(window);
        let mut dot = 0.0;
        let mut power = 0.0;
        for (x, y) in reference.iter().zip(window) {
            dot += (x - base) * (y - offset);
            power += (y - offset).powi(2);
        }
        dot > 0.72 * (energy * power).sqrt()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_the_played_signal_with_delay_and_gain() {
        let pattern = [
            0i16, 8, 2, 7, 1, 1, 6, 0, 9, 2, 8, 0, 4, 0, 0, 7, 0, 3, 7, 0,
        ];
        let signal = |rate, gain| {
            let mut out = Vec::new();
            for level in pattern {
                let frame = i16::to_le_bytes(level * gain).repeat(rate as usize / 50);
                levels(&mut out, &frame, rate);
            }
            out
        };
        let expected = signal(22050, 500);
        let mut actual = vec![0.0; 37];
        actual.extend(signal(48000, 100));
        assert!(matches_speech(&expected, &actual));
        assert!(!matches_speech(&expected, &[1024.0; 100]));
        actual.reverse();
        assert!(!matches_speech(&expected, &actual));
    }
}
