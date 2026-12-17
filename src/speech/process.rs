//! Bound both directions of the pipe. A stalled synth or disconnected
//! player must never block cancellation of the previous utterance.
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const LIMIT: u64 = 32 * 1024 * 1024;

pub(super) fn run(
    command: &mut Command,
    label: &str,
    input: &[u8],
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Speech cancelled".into());
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("{label}: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let start = Instant::now();
    thread::scope(|scope| {
        let run_child = || -> Result<Vec<u8>, String> {
            let writer = thread::Builder::new()
                .spawn_scoped(scope, move || stdin.write_all(input))
                .map_err(|e| format!("{label} input: {e}"))?;
            let reader = thread::Builder::new()
                .spawn_scoped(scope, move || {
                    let mut out = Vec::new();
                    stdout.take(LIMIT + 1).read_to_end(&mut out)?;
                    Ok::<_, std::io::Error>(out)
                })
                .map_err(|e| format!("{label} output: {e}"))?;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Speech cancelled".into());
                }
                if start.elapsed() >= timeout {
                    return Err(format!("{label} timed out after {} s", timeout.as_secs()));
                }
                if let Some(status) = child.try_wait().map_err(|e| format!("{label}: {e}"))? {
                    if !status.success() {
                        return Err(format!("{label} exited with {status}"));
                    }
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            writer
                .join()
                .map_err(|_| format!("{label} input worker failed"))?
                .map_err(|e| format!("{label} input: {e}"))?;
            let out = reader
                .join()
                .map_err(|_| format!("{label} output worker failed"))?
                .map_err(|e| format!("{label} output: {e}"))?;
            if out.len() as u64 > LIMIT {
                return Err(format!("{label} output too large"));
            }
            Ok(out)
        };
        let result = run_child();
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancels_a_stalled_engine_even_when_stdin_is_full() {
        let cancelled = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(100));
                cancelled.store(true, Ordering::Relaxed);
            });
            let then = Instant::now();
            let result = run(
                Command::new("sleep").arg("8"),
                "test",
                &vec![0; 1024 * 1024],
                Duration::from_secs(5),
                &cancelled,
            );
            assert_eq!(result.unwrap_err(), "Speech cancelled");
            assert!(then.elapsed() < Duration::from_secs(3));
        });
    }

    #[test]
    fn times_out_and_discards_partial_output_on_failure() {
        let cancel = AtomicBool::new(false);
        let err = run(
            Command::new("sleep").arg("8"),
            "test",
            &[],
            Duration::from_millis(80),
            &cancel,
        )
        .unwrap_err();
        assert!(err.contains("timed out"));
        let err = run(
            Command::new("sh").args(["-c", "printf partial; exit 1"]),
            "test",
            &[],
            Duration::from_secs(2),
            &cancel,
        )
        .unwrap_err();
        assert!(err.contains("exited"));
    }
}
