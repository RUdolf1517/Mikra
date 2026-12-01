#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreAudio/CoreAudio.h>

bool mikra_audio_output_available(AudioDeviceID device);
NSString *mikra_device_uid(AudioDeviceID device);

#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
static NSSpeechSynthesizer *create_synthesizer(const char *voice, float rate) {
    NSString *name = [NSString stringWithUTF8String:voice];
    NSString *identifier = nil;
    for (NSString *candidate in NSSpeechSynthesizer.availableVoices) {
        if ([[NSSpeechSynthesizer attributesForVoice:candidate][NSVoiceName] isEqualToString:name]) {
            identifier = candidate;
            break;
        }
    }
    if (!identifier) return nil;
    NSSpeechSynthesizer *synth = [[NSSpeechSynthesizer alloc] initWithVoice:identifier];
    if (synth) synth.rate = rate;
    return synth;
}

int mikra_synthesize_file(const char *voice, float rate, const char *text, const char *output_path,
                          bool (*cancelled)(const void *), const void *context) {
    @autoreleasepool {
        if (cancelled(context)) return 1;
        NSSpeechSynthesizer *synth = create_synthesizer(voice, rate);
        if (!synth) return 2;
        NSString *utterance = [NSString stringWithUTF8String:text];
        NSString *out_path = [NSString stringWithUTF8String:output_path];
        NSURL *url = out_path ? [NSURL fileURLWithPath:out_path] : nil;
        if (!utterance || !url || ![synth startSpeakingString:utterance toURL:url]) return 4;
        while (synth.isSpeaking) {
            if (cancelled(context)) {
                [synth stopSpeaking];
                return 1;
            }
            [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:.02]];
        }
        return 0;
    }
}

typedef struct {
    ExtAudioFileRef file;
    OSStatus error;
    bool eof;
    NSTimeInterval last_progress;
} CachedAudio;

static void refill_cached_audio(void *context, AudioQueueRef queue, AudioQueueBufferRef buffer) {
    CachedAudio *audio = context;
    audio->last_progress = NSProcessInfo.processInfo.systemUptime;
    if (audio->eof || audio->error) return;

    UInt32 frames = buffer->mAudioDataBytesCapacity / 4;
    AudioBufferList pcm = {1, {{2, buffer->mAudioDataBytesCapacity, buffer->mAudioData}}};
    audio->error = ExtAudioFileRead(audio->file, &frames, &pcm);
    if (audio->error) return;
    if (!frames) {
        audio->eof = true;
        return;
    }
    buffer->mAudioDataByteSize = frames * 4;
    audio->error = AudioQueueEnqueueBuffer(queue, buffer, 0, NULL);
}

static int play_cached_audio(ExtAudioFileRef file, AudioDeviceID device, NSString *uid,
                             bool (*cancelled)(const void *), const void *context) {
    AudioStreamBasicDescription source = {0};
    UInt32 size = sizeof(source);
    if (ExtAudioFileGetProperty(file, kExtAudioFileProperty_FileDataFormat, &size, &source) != noErr ||
        !(source.mSampleRate >= 8000 && source.mSampleRate <= 384000)) return 4;

    AudioStreamBasicDescription pcm = {
        .mSampleRate = source.mSampleRate, .mFormatID = kAudioFormatLinearPCM,
        .mFormatFlags = kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
        .mBytesPerPacket = 4, .mFramesPerPacket = 1, .mBytesPerFrame = 4,
        .mChannelsPerFrame = 2, .mBitsPerChannel = 16,
    };
    if (ExtAudioFileSetProperty(file, kExtAudioFileProperty_ClientDataFormat, sizeof(pcm), &pcm) != noErr) {
        return 4;
    }

    // Callbacks run on this worker's run loop. No callback can outlive the queue or its stack context.
    CachedAudio audio = {.file = file};
    AudioQueueRef queue = NULL;
    if (AudioQueueNewOutput(&pcm, refill_cached_audio, &audio, CFRunLoopGetCurrent(),
                            kCFRunLoopDefaultMode, 0, &queue) != noErr) return 4;

    int result = 4;
    CFStringRef cf_uid = (__bridge CFStringRef)uid;
    if (AudioQueueSetProperty(queue, kAudioQueueProperty_CurrentDevice, &cf_uid, sizeof(cf_uid)) != noErr) {
        result = 3;
        goto cleanup;
    }
    for (unsigned primed = 0; primed < 3 && !audio.eof && !audio.error; primed++) {
        AudioQueueBufferRef buffer = NULL;
        audio.error = AudioQueueAllocateBuffer(queue, 4096 * pcm.mBytesPerFrame, &buffer);
        if (!audio.error) refill_cached_audio(&audio, queue, buffer);
        if (!buffer || (primed == 0 && audio.eof)) goto cleanup;
    }
    if (audio.error) goto cleanup;
    if (cancelled(context)) {
        result = 1;
        goto cleanup;
    }
    if (!mikra_audio_output_available(device) || AudioQueueStart(queue, NULL) != noErr) {
        result = 3;
        goto cleanup;
    }

    bool draining = false;
    audio.last_progress = NSProcessInfo.processInfo.systemUptime;
    while (!audio.error) {
        if (cancelled(context)) {
            result = 1;
            break;
        }
        if (!mikra_audio_output_available(device)) {
            result = 3;
            break;
        }
        if (audio.eof && !draining) {
            if (AudioQueueStop(queue, false) != noErr) break;
            draining = true;
        }
        if (draining) {
            UInt32 running = 0;
            UInt32 length = sizeof(running);
            if (AudioQueueGetProperty(queue, kAudioQueueProperty_IsRunning, &running, &length) != noErr) break;
            if (!running) {
                result = 0;
                break;
            }
        }
        if (NSProcessInfo.processInfo.systemUptime - audio.last_progress > 5) break;
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, .02, false);
    }

cleanup:
    if (result != 0) AudioQueueStop(queue, true);
    AudioQueueDispose(queue, true);
    return result;
}

int mikra_play_file(AudioDeviceID device, const char *path,
                    bool (*cancelled)(const void *), const void *context) {
    @autoreleasepool {
        if (cancelled(context)) return 1;
        if (!mikra_audio_output_available(device)) return 3;
        NSString *uid = mikra_device_uid(device);
        if (!uid) return 3;
        NSString *file_path = [NSString stringWithUTF8String:path];
        if (!file_path) return 4;
        NSURL *url = [NSURL fileURLWithPath:file_path];
        ExtAudioFileRef file = NULL;
        if (ExtAudioFileOpenURL((__bridge CFURLRef)url, &file) != noErr) return 4;
        int result = play_cached_audio(file, device, uid, cancelled, context);
        ExtAudioFileDispose(file);
        return result;
    }
}

int mikra_play_pcm(AudioDeviceID device, uint32_t sample_rate,
                   const int16_t *samples, size_t frame_count,
                   bool (*cancelled)(const void *), const void *context) {
    @autoreleasepool {
        if (cancelled(context)) return 1;
        if (!mikra_audio_output_available(device)) return 3;
        NSString *uid = mikra_device_uid(device);
        if (!uid || !samples || frame_count == 0) return 3;

        AudioStreamBasicDescription format = {
            .mSampleRate = (Float64)sample_rate,
            .mFormatID = kAudioFormatLinearPCM,
            .mFormatFlags = kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
            .mBytesPerPacket = 4,
            .mFramesPerPacket = 1,
            .mBytesPerFrame = 4,
            .mChannelsPerFrame = 2,
            .mBitsPerChannel = 16,
        };
        dispatch_queue_t cb_queue = dispatch_queue_create("org.mikra.cue", DISPATCH_QUEUE_SERIAL);
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        AudioQueueRef queue = NULL;
        OSStatus status = AudioQueueNewOutputWithDispatchQueue(
            &queue, &format, 0, cb_queue,
            ^(AudioQueueRef q, AudioQueueBufferRef buf) {
                (void)q;
                (void)buf;
                dispatch_semaphore_signal(sem);
            });
        if (status != noErr || !queue) return 4;

        CFStringRef cf_uid = (__bridge CFStringRef)uid;
        status = AudioQueueSetProperty(queue, kAudioQueueProperty_CurrentDevice, &cf_uid, sizeof(cf_uid));
        if (status != noErr) {
            AudioQueueDispose(queue, true);
            return 3;
        }

        UInt32 cue_bytes = (UInt32)(frame_count * 4);
        UInt32 tail_bytes = (sample_rate / 10) * 4;
        AudioQueueBufferRef cue_buf = NULL;
        AudioQueueBufferRef tail_buf = NULL;
        if (AudioQueueAllocateBuffer(queue, cue_bytes, &cue_buf) != noErr ||
            AudioQueueAllocateBuffer(queue, tail_bytes, &tail_buf) != noErr) {
            AudioQueueDispose(queue, true);
            return 4;
        }

        int16_t *dst = (int16_t *)cue_buf->mAudioData;
        for (size_t i = 0; i < frame_count; i++) {
            int16_t s = samples[i];
            dst[i * 2] = s;
            dst[i * 2 + 1] = s;
        }
        cue_buf->mAudioDataByteSize = cue_bytes;

        memset(tail_buf->mAudioData, 0, tail_bytes);
        tail_buf->mAudioDataByteSize = tail_bytes;

        if (AudioQueueEnqueueBuffer(queue, cue_buf, 0, NULL) != noErr ||
            AudioQueueEnqueueBuffer(queue, tail_buf, 0, NULL) != noErr ||
            AudioQueueStart(queue, NULL) != noErr) {
            AudioQueueDispose(queue, true);
            return 3;
        }
        AudioQueueFlush(queue);

        int completed = 0;
        int rc = 0;
        int ticks = 0;
        while (completed < 2) {
            if (cancelled(context) || !mikra_audio_output_available(device)) {
                AudioQueueStop(queue, true);
                rc = cancelled(context) ? 1 : 3;
                break;
            }
            dispatch_time_t deadline = dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_MSEC);
            if (dispatch_semaphore_wait(sem, deadline) == 0) {
                completed++;
            } else if (++ticks > 200) {
                AudioQueueStop(queue, true);
                rc = 4;
                break;
            }
        }
        if (rc == 0) {
            AudioQueueStop(queue, false);
        }
        AudioQueueDispose(queue, true);
        return rc;
    }
}

int mikra_speak_words(AudioDeviceID device, const char *voice, float rate,
                      const char *const *words, size_t count,
                      bool (*cancelled)(const void *), const void *context) {
    @autoreleasepool {
        if (cancelled(context)) return 1;
        NSSpeechSynthesizer *synth = create_synthesizer(voice, rate);
        if (!synth) return 2;
        if (![synth setObject:@(device) forProperty:(__bridge NSString *)kSpeechOutputToAudioDeviceProperty error:NULL]) {
            return 3;
        }
        for (size_t i = 0; i < count; i++) {
            @autoreleasepool {
                if (cancelled(context)) return 1;
                if (!mikra_audio_output_available(device)) return 3;
                NSString *word = [NSString stringWithUTF8String:words[i]];
                if (![synth startSpeakingString:word]) return 4;
                while (synth.isSpeaking) {
                    if (cancelled(context) || !mikra_audio_output_available(device)) {
                        [synth stopSpeaking];
                        return cancelled(context) ? 1 : 3;
                    }
                    [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:.02]];
                }
            }
        }
        return 0;
    }
}

// Trigger an on-demand voice download through the system speech daemon. This is a
// private NSSpeechSynthesizer method; it is resolved at run time so the binary
// builds and runs on every macOS version, and Mikra falls back to opening System
// Settings when the method is unavailable.
@interface NSSpeechSynthesizer (MikraVoiceDownload)
- (BOOL)beginDownloadingVoice:(NSString *)voice error:(NSError **)error;
@end

bool mikra_install_voice(const char *name) {
    @autoreleasepool {
        NSString *display = [NSString stringWithUTF8String:name];
        NSString *identifier = [NSString
            stringWithFormat:@"com.apple.speech.synthesis.voice.%@",
                             [display.lowercaseString
                                 stringByReplacingOccurrencesOfString:@" "
                                                           withString:@""]];
        NSSpeechSynthesizer *synth = [[NSSpeechSynthesizer alloc] init];
        if (![synth respondsToSelector:@selector(beginDownloadingVoice:error:)]) {
            return false;
        }
        NSError *error = nil;
        return [synth beginDownloadingVoice:identifier error:&error];
    }
}
#pragma clang diagnostic pop
