use super::Id;
#[repr(C)]
pub struct Address {
    pub selector: u32,
    pub scope: u32,
    pub element: u32,
}
#[repr(C)]
#[derive(Default)]
pub struct Format {
    pub rate: f64,
    pub id: u32,
    pub flags: u32,
    pub packet_bytes: u32,
    pub packet_frames: u32,
    pub frame_bytes: u32,
    pub channels: u32,
    pub bits: u32,
    pub reserved: u32,
}
#[repr(C)]
pub struct Buffer {
    pub capacity: u32,
    pub data: *mut u8,
    pub size: u32,
    user: Id,
    packet_capacity: u32,
    packets: Id,
    packet_count: u32,
}
#[repr(C)]
pub struct BufferList {
    pub count: u32,
    pub channels: u32,
    pub size: u32,
    pub data: *mut u8,
}
pub type Output = unsafe extern "C" fn(Id, Id, *mut Buffer);
pub type Input = unsafe extern "C" fn(Id, Id, *mut Buffer, Id, u32, Id);
extern "C" {
    pub static NSVoiceName: Id;
    pub static NSVoiceLocaleIdentifier: Id;
    pub static kSpeechOutputToAudioDeviceProperty: Id;
    pub static AVMediaTypeAudio: Id;
    pub static kCFRunLoopDefaultMode: Id;
    pub fn CFRunLoopGetCurrent() -> Id;
    pub fn CFRunLoopRunInMode(mode: Id, seconds: f64, once: u8) -> i32;
    pub fn AudioObjectGetPropertyDataSize(
        id: u32,
        address: *const Address,
        n: u32,
        extra: Id,
        size: *mut u32,
    ) -> i32;
    pub fn AudioObjectHasProperty(id: u32, address: *const Address) -> u8;
    pub fn AudioObjectGetPropertyData(
        id: u32,
        address: *const Address,
        n: u32,
        extra: Id,
        size: *mut u32,
        out: Id,
    ) -> i32;
    pub fn AudioQueueNewOutput(
        format: *const Format,
        callback: Output,
        context: Id,
        runloop: Id,
        mode: Id,
        flags: u32,
        out: *mut Id,
    ) -> i32;
    pub fn AudioQueueNewInput(
        format: *const Format,
        callback: Input,
        context: Id,
        runloop: Id,
        mode: Id,
        flags: u32,
        out: *mut Id,
    ) -> i32;
    pub fn AudioQueueSetProperty(queue: Id, key: u32, data: Id, size: u32) -> i32;
    pub fn AudioQueueGetProperty(queue: Id, key: u32, data: Id, size: *mut u32) -> i32;
    pub fn AudioQueueAllocateBuffer(queue: Id, size: u32, out: *mut *mut Buffer) -> i32;
    pub fn AudioQueueEnqueueBuffer(queue: Id, buffer: *mut Buffer, n: u32, desc: Id) -> i32;
    pub fn AudioQueueStart(queue: Id, when: Id) -> i32;
    pub fn AudioQueueStop(queue: Id, immediate: u8) -> i32;
    pub fn AudioQueueDispose(queue: Id, immediate: u8) -> i32;
    pub fn ExtAudioFileOpenURL(url: Id, out: *mut Id) -> i32;
    pub fn ExtAudioFileDispose(file: Id) -> i32;
    pub fn ExtAudioFileGetProperty(file: Id, key: u32, size: *mut u32, out: *mut Format) -> i32;
    pub fn ExtAudioFileSetProperty(file: Id, key: u32, size: u32, value: *const Format) -> i32;
    pub fn ExtAudioFileRead(file: Id, frames: *mut u32, buffers: *mut BufferList) -> i32;
}
