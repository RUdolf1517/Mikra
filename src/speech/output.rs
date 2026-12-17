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
pub fn verify(play: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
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
        let capture = scope.spawn(move || -> Result<usize, String> {
            let until = Instant::now() + Duration::from_secs(60);
            let mut buf = [0; 4096];
            let mut low = None;
            let mut voiced = 0;
            while voiced < 512 {
                let count = source.read(&mut buf, until, flag)?;
                if count == 0 {
                    break;
                }
                for &b in &buf[..count] {
                    if let Some(lo) = low.take() {
                        voiced += usize::from(i16::from_le_bytes([lo, b]).unsigned_abs() > 256);
                    } else {
                        low = Some(b);
                    }
                }
            }
            Ok(voiced)
        });
        let result = play();
        if result.is_ok() && !capture.is_finished() {
            thread::sleep(Duration::from_millis(250));
        }
        stop.store(true, Ordering::Relaxed);
        let detected = capture.join().map_err(|_| "Audio probe failed.")?;
        result?;
        match detected {
            Ok(512..)=>{println!("Detected audio on Mikra Microphone."); Ok(())},
            Err(e) if e!="Speech cancelled"=>Err(e),
            _=>Err("No signal on Mikra Microphone. Check sink/source mute, volume and PipeWire links with mikra check.".into()),
        }
    })
}
