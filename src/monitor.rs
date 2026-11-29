use crate::config::Config;

#[derive(Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Off,
    Starting,
    On,
    Failed(String),
}

impl Status {
    pub fn active(&self) -> bool {
        matches!(self, Self::Starting | Self::On)
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Off => "",
            Self::Starting => "Starting virtual microphone monitor…",
            Self::On => "Monitoring virtual microphone",
            Self::Failed(error) => error,
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::ffi::{c_char, c_int, CStr, CString};

    extern "C" {
        fn monitor_start(device: *const c_char);
        fn monitor_stop();
        fn monitor_poll() -> c_int;
        fn monitor_error() -> *const c_char;
    }

    pub struct Monitor;

    impl Monitor {
        pub fn new() -> Self {
            Self
        }

        pub fn start(&mut self, config: &Config) -> Status {
            let device = CString::new(config.device.as_str()).expect("validated device");
            unsafe { monitor_start(device.as_ptr()) };
            self.poll().unwrap_or_default()
        }

        pub fn poll(&mut self) -> Option<Status> {
            let status = match unsafe { monitor_poll() } {
                0 => Status::Off,
                1 => Status::Starting,
                2 => Status::On,
                _ => {
                    let error = unsafe { monitor_error() };
                    let error = if error.is_null() {
                        "The microphone monitor failed.".into()
                    } else {
                        unsafe { CStr::from_ptr(error) }
                            .to_string_lossy()
                            .into_owned()
                    };
                    Status::Failed(error)
                }
            };
            Some(status)
        }

        pub fn stop(&mut self) {
            unsafe { monitor_stop() };
        }

        pub fn shutdown(&mut self) {
            self.stop();
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use crate::speech::captured;
    use std::{
        io,
        os::unix::process::CommandExt,
        process::{Child, Command, Stdio},
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc, Arc,
        },
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    const SOURCE: &str = "mikra_microphone";
    const NO_FALLBACK: &str =
        "{ node.dont-fallback = true node.dont-reconnect = true node.dont-move = true }";

    struct Worker {
        cancel: Arc<AtomicBool>,
        events: mpsc::Receiver<Status>,
        thread: JoinHandle<()>,
    }

    impl Worker {
        fn shutdown(self) {
            self.cancel.store(true, Ordering::Relaxed);
            let _ = self.thread.join();
        }
    }

    #[derive(Default)]
    pub struct Monitor(Option<Worker>);

    impl Monitor {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn start(&mut self, config: &Config) -> Status {
            if config.device != "mikra_sink" {
                return Status::Failed(
                    "Select the mikra_sink virtual audio output to listen to Mikra Microphone."
                        .into(),
                );
            }
            let previous = self.0.take();
            let cancel = Arc::new(AtomicBool::new(false));
            let running = Arc::clone(&cancel);
            let (send, events) = mpsc::channel();
            let thread = thread::Builder::new()
                .name("mikra-monitor".into())
                .spawn(move || {
                    if let Some(previous) = previous {
                        previous.shutdown();
                    }
                    if let Err(error) = run(&running, &send) {
                        let _ = send.send(Status::Failed(error));
                    }
                });
            match thread {
                Ok(thread) => {
                    self.0 = Some(Worker {
                        cancel,
                        events,
                        thread,
                    });
                    Status::Starting
                }
                Err(error) => {
                    Status::Failed(format!("Could not start the microphone monitor: {error}"))
                }
            }
        }

        pub fn poll(&mut self) -> Option<Status> {
            self.0.as_ref()?.events.try_iter().last()
        }

        pub fn stop(&mut self) {
            if let Some(worker) = &self.0 {
                worker.cancel.store(true, Ordering::Relaxed);
            }
        }

        pub fn shutdown(&mut self) {
            if let Some(worker) = self.0.take() {
                worker.shutdown();
            }
        }
    }

    impl Drop for Monitor {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn run(cancel: &AtomicBool, events: &mpsc::Sender<Status>) -> Result<(), String> {
        let sources = captured(
            Command::new("pactl").args(["list", "short", "sources"]),
            "Audio inputs",
        )?;
        if !sources
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(SOURCE))
        {
            return Err(
                "Mikra Microphone is unavailable. Enable the Mikra PipeWire configuration.".into(),
            );
        }
        let output = captured(
            Command::new("pactl").arg("get-default-sink"),
            "System audio output",
        )?;
        let output = output.trim();
        if output.is_empty() || output == "mikra_sink" {
            return Err(
                "Select speakers or headphones as the system output before monitoring.".into(),
            );
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        // Independent streams keep the capture target explicit. WirePlumber can
        // otherwise route a generic loopback input to the output's own monitor.
        let mut input = stream("pw-record", SOURCE)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Could not capture the virtual microphone: {error}"))?;
        let output_stream = stream("pw-play", output)
            .stdin(input.stdout.take().expect("piped monitor audio"))
            .stdout(Stdio::null())
            .spawn();
        let mut playback = match output_stream {
            Ok(child) => child,
            Err(error) => {
                stop_child(&mut input);
                return Err(format!("Could not play the monitored audio: {error}"));
            }
        };

        let result = (|| {
            let mut announced = false;
            let mut next_route_check = Instant::now() + Duration::from_secs(1);
            thread::sleep(Duration::from_millis(60));
            while !cancel.load(Ordering::Relaxed) {
                for child in [&mut input, &mut playback] {
                    if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                        return Err(format!("The microphone monitor stopped ({status})."));
                    }
                }
                if !announced {
                    let _ = events.send(Status::On);
                    announced = true;
                }
                if Instant::now() >= next_route_check {
                    let current = captured(
                        Command::new("pactl").arg("get-default-sink"),
                        "System audio output",
                    )?;
                    if current.trim() != output {
                        return Err("The audio route changed. Turn monitoring on again to use the current output.".into());
                    }
                    next_route_check = Instant::now() + Duration::from_secs(1);
                }
                thread::sleep(Duration::from_millis(60));
            }
            Ok(())
        })();
        stop_child(&mut input);
        stop_child(&mut playback);
        result
    }

    fn stream(program: &str, target: &str) -> Command {
        let mut command = Command::new(program);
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
            target,
            "--properties",
            NO_FALLBACK,
            "-",
        ]);
        stop_with_parent(&mut command);
        command
    }

    fn stop_child(child: &mut Child) {
        let _ = child.kill();
        let _ = child.wait();
    }

    fn stop_with_parent(command: &mut Command) {
        use std::ffi::{c_int, c_ulong};

        extern "C" {
            fn prctl(option: c_int, ...) -> c_int;
            fn getppid() -> c_int;
        }

        const PR_SET_PDEATHSIG: c_int = 1;
        const SIGTERM: c_ulong = 15;
        const ZERO: c_ulong = 0;
        let parent = std::process::id() as c_int;
        // The child must stop monitoring even when Mikra is terminated without normal cleanup.
        unsafe {
            command.pre_exec(move || {
                if prctl(PR_SET_PDEATHSIG, SIGTERM, ZERO, ZERO, ZERO) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if getppid() != parent {
                    return Err(io::Error::from(io::ErrorKind::BrokenPipe));
                }
                Ok(())
            });
        }
    }
}

pub use platform::Monitor;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::{config::Paths, speech::Speech};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    #[test]
    #[ignore = "requires isolated PipeWire with Mikra Microphone and a separate default output"]
    fn monitor_real_pipeline() {
        let paths = Paths::resolve().unwrap();
        let config = Config::load(&paths).unwrap();
        let mut monitor = Monitor::new();
        assert_eq!(monitor.start(&config), Status::Starting);
        let timeout = Instant::now() + Duration::from_secs(6);
        loop {
            match monitor.poll() {
                Some(Status::On) => break,
                Some(Status::Failed(error)) => panic!("{error}"),
                _ => assert!(Instant::now() < timeout, "Monitor startup timed out"),
            }
            thread::sleep(Duration::from_millis(40));
        }
        thread::sleep(Duration::from_millis(200));
        let job = Speech::new(&config, &paths)
            .submit("Testing the virtual microphone monitor.".into(), None)
            .unwrap();
        job.result
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        thread::sleep(Duration::from_millis(250));
        monitor.shutdown();
    }
}
