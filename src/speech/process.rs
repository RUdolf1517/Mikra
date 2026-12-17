//! The worker owns both ends of each exchange. Wait on the descriptor, never
//! join an unbounded reader, and reap the whole process group on cancellation.
use std::{
    io::{Read, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub(super) const WAV_TIMEOUT: Duration = Duration::from_secs(30);
const LIMIT: usize = 32 * 1024 * 1024;
const READ: i16 = 1;
const WRITE: i16 = 4;
#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}
extern "C" {
    fn poll(fds: *mut PollFd, count: usize, timeout: i32) -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
}

pub(super) struct Process {
    child: Child,
    label: String,
    reaped: bool,
}
impl Drop for Process {
    fn drop(&mut self) {
        if !self.reaped {
            // SAFETY: process_group(0) made this unreaped child the leader of
            // its own group. Its PID cannot be reused until wait returns.
            unsafe {
                kill(-(self.child.id() as i32), 9);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Process {
    pub fn spawn(command: &mut Command, label: &str, read: bool) -> Result<Self, String> {
        let child = command
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(if read { Stdio::piped() } else { Stdio::null() })
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("{label}: {e}"))?;
        Ok(Self {
            child,
            label: label.into(),
            reaped: false,
        })
    }

    fn check(&self, until: Instant, cancel: &AtomicBool) -> Result<(), String> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Speech cancelled".into());
        }
        if Instant::now() >= until {
            return Err(format!("{} timed out", self.label));
        }
        Ok(())
    }

    fn ready(
        &self,
        fd: i32,
        events: i16,
        until: Instant,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut item = PollFd {
            fd,
            events,
            revents: 0,
        };
        loop {
            self.check(until, cancel)?;
            // SAFETY: one live pollfd, no other reader or writer on our end.
            let n = unsafe { poll(&mut item, 1, 20) };
            if n > 0 {
                return Ok(());
            } // Includes HUP: read EOF or report broken pipe.
            if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() != std::io::ErrorKind::Interrupted {
                    return Err(format!("{}: {err}", self.label));
                }
            }
        }
    }

    pub fn send(
        &mut self,
        mut input: &[u8],
        until: Instant,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        while !input.is_empty() {
            let fd = self.child.stdin.as_ref().unwrap().as_raw_fd();
            self.ready(fd, WRITE, until, cancel)?;
            // Linux pipe writes up to PIPE_BUF are atomic after POLLOUT.
            let n = input.len().min(4096);
            self.child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(&input[..n])
                .map_err(|e| format!("{} input: {e}", self.label))?;
            input = &input[n..];
        }
        Ok(())
    }

    pub fn read(
        &mut self,
        buf: &mut [u8],
        until: Instant,
        cancel: &AtomicBool,
    ) -> Result<usize, String> {
        let fd = self.child.stdout.as_ref().unwrap().as_raw_fd();
        self.ready(fd, READ, until, cancel)?;
        self.child
            .stdout
            .as_mut()
            .unwrap()
            .read(buf)
            .map_err(|e| format!("{} output: {e}", self.label))
    }

    // Piper -f - emits a complete WAV per input line. Consume exactly one
    // frame so that a later request cannot pick up the tail of this one.
    pub fn wav(
        &mut self,
        line: &str,
        cancel: &AtomicBool,
        until: Instant,
    ) -> Result<Vec<u8>, String> {
        self.send(line.as_bytes(), until, cancel)?;
        let mut data = vec![0; 44];
        let mut used = 0;
        loop {
            let n = self.read(&mut data[used..], until, cancel)?;
            if n == 0 {
                return Err("Piper stopped before completing the WAV.".into());
            }
            used += n;
            if used == 44 {
                super::wav_rate(&mut data.as_slice(), "Piper")?;
                let size = u32::from_le_bytes(data[40..44].try_into().unwrap()) as usize;
                if !(2..=LIMIT).contains(&size) || size % 2 != 0 {
                    return Err("Invalid Piper audio length.".into());
                }
                data.resize(44 + size, 0);
            }
            if used == data.len() {
                return Ok(data);
            }
        }
    }

    pub fn finish(mut self, until: Instant, cancel: &AtomicBool) -> Result<(), String> {
        self.child.stdin.take();
        loop {
            self.check(until, cancel)?;
            if let Some(status) = self
                .child
                .try_wait()
                .map_err(|e| format!("{}: {e}", self.label))?
            {
                self.reaped = true;
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("{} exited with {status}", self.label))
                };
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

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
    let mut child = Process::spawn(command, label, true)?;
    let until = Instant::now() + timeout;
    child.send(input, until, cancel)?;
    child.child.stdin.take();
    let mut data = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let n = child.read(&mut buf, until, cancel)?;
        if n == 0 {
            break;
        }
        if data.len() + n > LIMIT {
            return Err(format!("{label} output too large"));
        }
        data.extend_from_slice(&buf[..n]);
    }
    child.finish(until, cancel)?;
    Ok(data)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times_out_if_a_descendant_keeps_stdout_open() {
        let t = Instant::now();
        let err = run(
            Command::new("sh").args(["-c", "sleep 8 & exit 0"]),
            "wrapper",
            &[],
            Duration::from_millis(150),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(err.contains("timed out") && t.elapsed() < Duration::from_secs(3));
    }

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
