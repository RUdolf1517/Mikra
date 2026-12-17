//! Core Audio queues use the creating thread's run loop. Dispose them
//! synchronously before releasing buffers, callback data or audio files.
use super::*;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
mod ffi;
use ffi::*;
mod monitor;
pub use monitor::Monitor;
fn tag(bytes: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*bytes)
}
fn address(selector: &[u8; 4]) -> Address {
    Address {
        selector: tag(selector),
        scope: tag(b"glob"),
        element: 0,
    }
}
unsafe fn property<T>(device: u32, key: &[u8; 4], mut value: T) -> Option<T> {
    let mut size = size_of::<T>() as u32;
    let status = AudioObjectGetPropertyData(
        device,
        &address(key),
        0,
        NIL,
        &mut size,
        ptr::from_mut(&mut value).cast(),
    );
    (status == 0 && size as usize == size_of::<T>()).then_some(value)
}
unsafe fn object(device: u32, key: &[u8; 4]) -> Option<Owned> {
    let value = property(device, key, NIL)?;
    (!value.is_null()).then_some(Owned(value))
}
unsafe fn available(device: u32) -> bool {
    let mut size = 0;
    let addr = Address {
        scope: tag(b"outp"),
        ..address(b"stm#")
    };
    device != 0 && AudioObjectGetPropertyDataSize(device, &addr, 0, NIL, &mut size) == 0 && size > 0
}
unsafe fn device_named(name: Id) -> Option<u32> {
    let addr = address(b"dev#");
    let mut bytes = 0;
    if AudioObjectGetPropertyDataSize(1, &addr, 0, NIL, &mut bytes) != 0
        || bytes == 0
        || bytes % 4 != 0
    {
        return None;
    }
    let mut devices = vec![0u32; (bytes / 4) as usize];
    if AudioObjectGetPropertyData(1, &addr, 0, NIL, &mut bytes, devices.as_mut_ptr().cast()) != 0 {
        return None;
    }
    let mut matches = devices
        .into_iter()
        .take((bytes / 4) as usize)
        .filter(|&id| {
            object(id, b"lnam").is_some_and(|s| msg!(s.0,c"isEqualToString:",bool,Id=>name))
        });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}
pub unsafe fn mikra_speech_output(name: Str) -> u32 {
    let _pool = Pool::new();
    device_named(string(name))
        .filter(|&id| available(id))
        .unwrap_or(0)
}
pub unsafe fn mikra_install_voice(name: Str) -> bool {
    let _pool = Pool::new();
    let display = CStr::from_ptr(name)
        .to_string_lossy()
        .to_lowercase()
        .replace(' ', "");
    let id = ns(&format!("com.apple.speech.synthesis.voice.{display}"));
    let synth = Owned(msg!(class(c"NSSpeechSynthesizer"), c"new", Id));
    let selector = sel_registerName(c"beginDownloadingVoice:error:".as_ptr());
    msg!(synth.0,c"respondsToSelector:",bool,Id=>selector)
        && msg!(synth.0,c"beginDownloadingVoice:error:",bool,Id=>id,Id=>NIL)
}
// Query the same API that will synthesize the text. The labels printed by
// say can differ from NSSpeechSynthesizer names for enhanced voices.
pub fn installed_voices() -> Vec<(String, String, String)> {
    unsafe fn copy(value: Id) -> Option<String> {
        let bytes = msg!(value, c"UTF8String", Str);
        if bytes.is_null() {
            return None;
        }
        Some(CStr::from_ptr(bytes).to_string_lossy().into_owned())
    }
    unsafe {
        let _pool = Pool::new();
        let cls = class(c"NSSpeechSynthesizer");
        let voices = msg!(cls, c"availableVoices", Id);
        (0..msg!(voices, c"count", usize))
            .filter_map(|i| {
                let candidate = msg!(voices,c"objectAtIndex:",Id,usize=>i);
                let attrs = msg!(cls,c"attributesForVoice:",Id,Id=>candidate);
                let name = copy(msg!(attrs,c"objectForKey:",Id,Id=>NSVoiceName))?;
                let locale = copy(msg!(attrs,c"objectForKey:",Id,Id=>NSVoiceLocaleIdentifier))
                    .unwrap_or_default();
                Some((name, locale, copy(candidate)?))
            })
            .collect()
    }
}
unsafe fn synthesizer(identifier: Str, rate: f32) -> Option<Owned> {
    let alloc = msg!(class(c"NSSpeechSynthesizer"), c"alloc", Id);
    let synth = Owned(msg!(alloc,c"initWithVoice:",Id,Id=>string(identifier)));
    if synth.0.is_null() {
        return None;
    }
    msg!(synth.0,c"setRate:",(),f32=>rate);
    Some(synth)
}
unsafe fn wait(synth: Id, device: Option<u32>, cancel: &AtomicBool) -> i32 {
    let started = Instant::now();
    while msg!(synth, c"isSpeaking", bool) {
        if started.elapsed() >= Duration::from_secs(120) {
            msg!(synth, c"stopSpeaking", ());
            return 5;
        }
        let cancelled = cancel.load(Ordering::Relaxed);
        if cancelled || device.is_some_and(|d| !available(d)) {
            msg!(synth, c"stopSpeaking", ());
            return if cancelled { 1 } else { 3 };
        }
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.02, 0);
    }
    0
}
unsafe fn url(path: Str) -> Id {
    msg!(class(c"NSURL"),c"fileURLWithPath:",Id,Id=>string(path))
}
pub unsafe fn mikra_synthesize_file(
    voice: Str,
    rate: f32,
    text: Str,
    path: Str,
    cancel: &AtomicBool,
) -> i32 {
    let _pool = Pool::new();
    if cancel.load(Ordering::Relaxed) {
        return 1;
    }
    let Some(synth) = synthesizer(voice, rate) else {
        return 2;
    };
    if !msg!(synth.0,c"startSpeakingString:toURL:",bool,Id=>string(text),Id=>url(path)) {
        return 4;
    }
    wait(synth.0, None, cancel)
}
pub unsafe fn mikra_speak_text(
    device: u32,
    voice: Str,
    rate: f32,
    text: Str,
    cancel: &AtomicBool,
) -> i32 {
    let _pool = Pool::new();
    let Some(synth) = synthesizer(voice, rate) else {
        return 2;
    };
    let number = msg!(class(c"NSNumber"),c"numberWithUnsignedInt:",Id,u32=>device);
    if !msg!(synth.0,c"setObject:forProperty:error:",bool,Id=>number,Id=>kSpeechOutputToAudioDeviceProperty,Id=>NIL)
    {
        return 3;
    }
    if cancel.load(Ordering::Relaxed) {
        return 1;
    }
    if !available(device) {
        return 3;
    }
    if !msg!(synth.0,c"startSpeakingString:",bool,Id=>string(text)) {
        return 4;
    }
    wait(synth.0, Some(device), cancel)
}
fn pcm(rate: f64) -> Format {
    Format {
        rate,
        id: tag(b"lpcm"),
        flags: 12,
        packet_bytes: 4,
        packet_frames: 1,
        frame_bytes: 4,
        channels: 2,
        bits: 16,
        reserved: 0,
    }
}
struct Queue(Id);
impl Drop for Queue {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                AudioQueueStop(self.0, 1);
                AudioQueueDispose(self.0, 1);
            }
        }
    }
}
impl Queue {
    unsafe fn select(&self, device: u32) -> bool {
        let Some(uid) = object(device, b"uid ") else {
            return false;
        };
        AudioQueueSetProperty(
            self.0,
            tag(b"aqcd"),
            ptr::from_ref(&uid.0).cast_mut().cast(),
            size_of::<Id>() as u32,
        ) == 0
    }
    unsafe fn buffer(&self, size: u32) -> Option<*mut Buffer> {
        let mut buf = ptr::null_mut();
        (AudioQueueAllocateBuffer(self.0, size, &mut buf) == 0 && !buf.is_null()).then_some(buf)
    }
    unsafe fn running(&self) -> Option<bool> {
        let mut value = 0u32;
        let mut size = 4;
        (AudioQueueGetProperty(
            self.0,
            tag(b"aqrn"),
            ptr::from_mut(&mut value).cast(),
            &mut size,
        ) == 0)
            .then_some(value != 0)
    }
}
struct File(Id);
impl Drop for File {
    fn drop(&mut self) {
        unsafe {
            ExtAudioFileDispose(self.0);
        }
    }
}
enum Source<'a> {
    File(File),
    Cue(&'a [i16]),
}
struct Playback<'a> {
    source: Source<'a>,
    eof: bool,
    error: bool,
    last: Instant,
}
unsafe extern "C" fn refill(ctx: Id, queue: Id, buffer: *mut Buffer) {
    let audio = &mut *ctx.cast::<Playback<'_>>();
    if audio.eof || audio.error {
        return;
    }
    audio.last = Instant::now();
    let mut frames = (*buffer).capacity / 4;
    let data = (*buffer).data;
    match &mut audio.source {
        Source::File(file) => {
            let mut list = BufferList {
                count: 1,
                channels: 2,
                size: frames * 4,
                data,
            };
            if ExtAudioFileRead(file.0, &mut frames, &mut list) != 0 {
                audio.error = true;
                return;
            }
        }
        Source::Cue(samples) => {
            let n = samples.len().min(frames as usize);
            for (i, &sample) in samples[..n].iter().enumerate() {
                data.cast::<[i16; 2]>().add(i).write([sample, sample]);
            }
            *samples = &samples[n..];
            frames = n as u32;
        }
    }
    if frames == 0 {
        audio.eof = true;
        return;
    }
    (*buffer).size = frames * 4;
    audio.error = AudioQueueEnqueueBuffer(queue, buffer, 0, NIL) != 0;
}
unsafe fn play(device: u32, format: &Format, source: Source<'_>, cancel: &AtomicBool) -> i32 {
    if !available(device) {
        return 3;
    }
    let mut audio = Playback {
        source,
        eof: false,
        error: false,
        last: Instant::now(),
    };
    let ctx = ptr::from_mut(&mut audio).cast();
    let mut queue = Queue(NIL);
    if AudioQueueNewOutput(
        format,
        refill,
        ctx,
        CFRunLoopGetCurrent(),
        kCFRunLoopDefaultMode,
        0,
        &mut queue.0,
    ) != 0
    {
        return 4;
    }
    if !queue.select(device) {
        return 3;
    }
    for i in 0..3 {
        let Some(buf) = queue.buffer(16384) else {
            return 4;
        };
        refill(ctx, queue.0, buf);
        if audio.error || i == 0 && audio.eof {
            return 4;
        }
        if audio.eof {
            break;
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return 1;
    }
    if AudioQueueStart(queue.0, NIL) != 0 {
        return 3;
    }
    let mut draining = false;
    while !audio.error && audio.last.elapsed() < Duration::from_secs(5) {
        if cancel.load(Ordering::Relaxed) {
            return 1;
        }
        if !available(device) {
            return 3;
        }
        if audio.eof && !draining {
            if AudioQueueStop(queue.0, 0) != 0 {
                return 4;
            }
            draining = true;
        }
        if draining {
            match queue.running() {
                Some(false) => return 0,
                None => return 4,
                _ => {}
            }
        }
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.02, 0);
    }
    4
}
pub unsafe fn mikra_play_pcm(device: u32, rate: u32, samples: &[i16], cancel: &AtomicBool) -> i32 {
    let _pool = Pool::new();
    play(device, &pcm(rate.into()), Source::Cue(samples), cancel)
}
pub unsafe fn mikra_play_file(device: u32, path: Str, cancel: &AtomicBool) -> i32 {
    let _pool = Pool::new();
    let mut file = NIL;
    if ExtAudioFileOpenURL(url(path), &mut file) != 0 {
        return 4;
    }
    let file = File(file);
    let mut format = Format::default();
    let mut size = size_of::<Format>() as u32;
    if ExtAudioFileGetProperty(file.0, tag(b"ffmt"), &mut size, &mut format) != 0
        || !(8000.0..=384000.0).contains(&format.rate)
    {
        return 4;
    }
    let format = pcm(format.rate);
    if ExtAudioFileSetProperty(file.0, tag(b"cfmt"), size_of::<Format>() as u32, &format) != 0 {
        return 4;
    }
    play(device, &format, Source::File(file), cancel)
}
