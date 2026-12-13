use super::*;
use crate::{config::Config, monitor::Status};
use std::collections::VecDeque;

// AVFoundation requires a completion block. No state is captured: the UI polls
// the system permission status, so a late reply cannot restart a stopped monitor.
#[repr(C)]
struct Descriptor {
    reserved: usize,
    size: usize,
}
#[repr(C)]
struct PermissionBlock {
    isa: *const u8,
    flags: u32,
    reserved: u32,
    invoke: extern "C" fn(Id, bool),
    descriptor: &'static Descriptor,
}
// Immutable global block with a process-lifetime runtime class and descriptor.
unsafe impl Sync for PermissionBlock {}
extern "C" {
    static _NSConcreteGlobalBlock: u8;
}
extern "C" fn completed(_: Id, _: bool) {}
static COMPLETION: PermissionBlock = PermissionBlock {
    isa: ptr::addr_of!(_NSConcreteGlobalBlock),
    flags: 1 << 28,
    reserved: 0,
    invoke: completed,
    descriptor: &Descriptor {
        reserved: 0,
        size: size_of::<PermissionBlock>(),
    },
};
unsafe fn permission() -> isize {
    msg!(class(c"AVCaptureDevice"),c"authorizationStatusForMediaType:",isize,Id=>AVMediaTypeAudio)
}
struct Ring {
    data: VecDeque<u8>,
    limit: usize,
    failed: bool,
}
impl Ring {
    fn capture(&mut self, bytes: &[u8]) {
        let bytes = &bytes[bytes.len().saturating_sub(self.limit)..];
        let drop = (self.data.len() + bytes.len()).saturating_sub(self.limit);
        self.data.drain(..drop);
        self.data.extend(bytes)
    }
    fn fill(&mut self, bytes: &mut [u8]) {
        let n = bytes.len().min(self.data.len());
        for (slot, value) in bytes.iter_mut().zip(self.data.drain(..n)) {
            *slot = value
        }
        bytes[n..].fill(0)
    }
}
// Both queues are serviced by the same run loop. Queue destruction precedes
// the ring drop, and the callback context is heap-stable even if Monitor moves.
unsafe extern "C" fn capture(ctx: Id, queue: Id, buf: *mut Buffer, _: Id, _: u32, _: Id) {
    let ring = &mut *ctx.cast::<Ring>();
    ring.capture(std::slice::from_raw_parts(
        (*buf).data,
        (*buf).size as usize,
    ));
    ring.failed |= AudioQueueEnqueueBuffer(queue, buf, 0, NIL) != 0;
}
unsafe extern "C" fn output(ctx: Id, queue: Id, buf: *mut Buffer) {
    let ring = &mut *ctx.cast::<Ring>();
    (*buf).size = (*buf).capacity;
    ring.fill(std::slice::from_raw_parts_mut(
        (*buf).data,
        (*buf).capacity as usize,
    ));
    ring.failed |= AudioQueueEnqueueBuffer(queue, buf, 0, NIL) != 0;
}
struct Active {
    input: Queue,
    output: Queue,
    ring: Box<Ring>,
    destination: u32,
    next: Instant,
}
unsafe fn default_device() -> Option<u32> {
    property(1, b"dOut", 0u32)
}
unsafe fn loops_back(source: u32, destination: u32) -> bool {
    if source == destination || !available(destination) {
        return true;
    }
    if AudioObjectHasProperty(destination, &address(b"grup")) == 0 {
        return false;
    }
    let (Some(list), Some(uid)) = (object(destination, b"grup"), object(source, b"uid ")) else {
        return true;
    };
    msg!(list.0,c"containsObject:",bool,Id=>uid.0)
}
impl Active {
    unsafe fn start(name: &str) -> Result<Self, &'static str> {
        let missing = "Monitoring needs an available virtual input such as BlackHole 2ch.";
        let route = "Select speakers or headphones as the system output before monitoring.";
        let error = "Core Audio could not start the monitor.";
        let source = device_named(ns(name)).ok_or(missing)?;
        if property(source, b"tran", 0u32) != Some(tag(b"virt")) {
            return Err(missing);
        }
        let destination = default_device().ok_or(route)?;
        if loops_back(source, destination) {
            return Err(route);
        }
        let rate = property(source, b"nsrt", 48000f64).unwrap_or(48000.);
        if !(8000.0..=384000.).contains(&rate) {
            return Err(error);
        }
        let format = pcm(rate);
        let bytes = (rate / 50.) as u32 * 4;
        let limit = bytes as usize * 3;
        let mut active = Self {
            input: Queue(NIL),
            output: Queue(NIL),
            ring: Box::new(Ring {
                data: VecDeque::with_capacity(limit),
                limit,
                failed: false,
            }),
            destination,
            next: Instant::now() + Duration::from_secs(1),
        };
        let ctx = ptr::from_mut(&mut *active.ring).cast();
        let runloop = CFRunLoopGetCurrent();
        if AudioQueueNewInput(
            &format,
            capture,
            ctx,
            runloop,
            kCFRunLoopDefaultMode,
            0,
            &mut active.input.0,
        ) != 0
            || !active.input.select(source)
            || AudioQueueNewOutput(
                &format,
                output,
                ctx,
                runloop,
                kCFRunLoopDefaultMode,
                0,
                &mut active.output.0,
            ) != 0
            || !active.output.select(destination)
        {
            return Err(error);
        }
        for i in 0..3 {
            let buf = active.input.buffer(bytes).ok_or(error)?;
            if AudioQueueEnqueueBuffer(active.input.0, buf, 0, NIL) != 0 {
                return Err(error);
            }
            if i < 2 {
                let buf = active.output.buffer(bytes).ok_or(error)?;
                (*buf).data.write_bytes(0, bytes as usize);
                (*buf).size = bytes;
                if AudioQueueEnqueueBuffer(active.output.0, buf, 0, NIL) != 0 {
                    return Err(error);
                }
            }
        }
        if AudioQueueStart(active.input.0, NIL) != 0 || AudioQueueStart(active.output.0, NIL) != 0 {
            return Err(error);
        }
        Ok(active)
    }
}
pub struct Monitor {
    pending: Option<String>,
    active: Option<Active>,
}
impl Monitor {
    pub fn new() -> Self {
        Self {
            pending: None,
            active: None,
        }
    }
    pub fn start(&mut self, config: &Config) -> Status {
        self.stop();
        self.pending = Some(config.device.clone());
        unsafe {
            if permission() == 0 {
                msg!(class(c"AVCaptureDevice"),c"requestAccessForMediaType:completionHandler:",(),Id=>AVMediaTypeAudio,*const PermissionBlock=>&COMPLETION);
            }
        }
        self.poll().unwrap_or_default()
    }
    pub fn poll(&mut self) -> Option<Status> {
        if self.pending.is_some() {
            let status = unsafe { permission() };
            if status == 0 {
                return Some(Status::Starting);
            }
            let name = self.pending.take()?;
            if status != 3 {
                return Some(Status::Failed(
                    "Allow Mikra microphone access in Privacy & Security.".into(),
                ));
            }
            match unsafe { Active::start(&name) } {
                Ok(active) => self.active = Some(active),
                Err(reason) => return Some(Status::Failed(reason.into())),
            }
        }
        let Some(active) = &mut self.active else {
            return Some(Status::Off);
        };
        if Instant::now() >= active.next {
            active.next = Instant::now() + Duration::from_secs(1);
            if active.ring.failed
                || unsafe {
                    default_device() != Some(active.destination)
                        || active.input.running() != Some(true)
                        || active.output.running() != Some(true)
                }
            {
                self.stop();
                return Some(Status::Failed(
                    "Audio route changed or stopped. Turn monitoring on again.".into(),
                ));
            }
        }
        Some(Status::On)
    }
    pub fn stop(&mut self) {
        self.pending = None;
        self.active = None;
    }
    pub fn shutdown(&mut self) {
        self.stop()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overflow_keeps_latest_audio_and_underrun_pads_silence() {
        let mut ring = Ring {
            data: VecDeque::new(),
            limit: 4,
            failed: false,
        };
        ring.capture(&[1, 2, 3]);
        ring.capture(&[4, 5]);
        let mut buf = [9; 6];
        ring.fill(&mut buf);
        assert_eq!(buf, [2, 3, 4, 5, 0, 0]);
        ring.capture(&[0, 1, 2, 3, 4, 5]);
        ring.fill(&mut buf);
        assert_eq!(buf, [2, 3, 4, 5, 0, 0]);
    }
}
