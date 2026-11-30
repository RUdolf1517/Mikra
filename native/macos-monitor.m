#import <AVFoundation/AVFoundation.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreAudio/CoreAudio.h>

enum { MonitorOff, MonitorStarting, MonitorOn, MonitorFailed };

@interface MikraAudioMonitor : NSObject {
@public
    AudioQueueRef input;
    AudioQueueRef output;
    dispatch_queue_t callbacks;
    AudioDeviceID playback;
    NSMutableData *ring;
    size_t readOffset;
    size_t queued;
    int stopped;
}
@end

@implementation MikraAudioMonitor
- (void)stop {
    __atomic_store_n(&stopped, 1, __ATOMIC_SEQ_CST);
    if (input) AudioQueueStop(input, true);
    if (output) AudioQueueStop(output, true);
    if (callbacks) {
        // Let any callback already running on the serial queue finish before disposal.
        dispatch_sync(callbacks, ^{});
        callbacks = nil;
    }
    if (input) {
        AudioQueueDispose(input, true);
        input = NULL;
    }
    if (output) {
        AudioQueueDispose(output, true);
        output = NULL;
    }
}
- (void)dealloc { [self stop]; }
@end

static MikraAudioMonitor *active;
static NSString *message;
static unsigned generation;
static int state;
static NSTimeInterval checkTime;

static OSStatus property(AudioObjectID object, AudioObjectPropertySelector selector, void *value, UInt32 size) {
    AudioObjectPropertyAddress address = {selector, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    return AudioObjectGetPropertyData(object, &address, 0, NULL, &size, value);
}

static AudioDeviceID default_output(void) {
    AudioDeviceID device = kAudioObjectUnknown;
    property(kAudioObjectSystemObject, kAudioHardwarePropertyDefaultOutputDevice, &device, sizeof(device));
    return device;
}

NSString *mikra_device_uid(AudioDeviceID device) {
    CFStringRef value = NULL;
    property(device, kAudioDevicePropertyDeviceUID, &value, sizeof(value));
    return CFBridgingRelease(value);
}

static AudioDeviceID device_named(NSString *name) {
    AudioObjectPropertyAddress address = {kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal,
                                          kAudioObjectPropertyElementMain};
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &address, 0, NULL, &size) != noErr || !size) {
        return kAudioObjectUnknown;
    }
    NSMutableData *storage = [NSMutableData dataWithLength:size];
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, 0, NULL, &size, storage.mutableBytes) != noErr) {
        return kAudioObjectUnknown;
    }
    const AudioDeviceID *devices = storage.bytes;
    AudioDeviceID match = kAudioObjectUnknown;
    for (size_t i = 0; i < size / sizeof(*devices); i++) {
        CFStringRef value = NULL;
        property(devices[i], kAudioObjectPropertyName, &value, sizeof(value));
        if ([CFBridgingRelease(value) isEqualToString:name]) {
            if (match != kAudioObjectUnknown) return kAudioObjectUnknown;
            match = devices[i];
        }
    }
    return match;
}

bool mikra_audio_output_available(AudioDeviceID device) {
    AudioObjectPropertyAddress address = {kAudioDevicePropertyStreams, kAudioDevicePropertyScopeOutput,
                                          kAudioObjectPropertyElementMain};
    UInt32 size = 0;
    return device != kAudioObjectUnknown &&
        AudioObjectGetPropertyDataSize(device, &address, 0, NULL, &size) == noErr && size > 0;
}

AudioDeviceID mikra_speech_output(const char *name) {
    @autoreleasepool {
        AudioDeviceID device = device_named([NSString stringWithUTF8String:name]);
        return mikra_audio_output_available(device) ? device : kAudioObjectUnknown;
    }
}

static BOOL contains_input(AudioDeviceID output, AudioDeviceID source, NSString *sourceUID) {
    if (output == source) return YES;
    AudioObjectPropertyAddress address = {kAudioAggregateDevicePropertyFullSubDeviceList,
                                          kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    if (!AudioObjectHasProperty(output, &address)) return NO;
    CFArrayRef list = NULL;
    // If an aggregate device cannot be inspected, avoid routing back into the virtual mic.
    if (property(output, address.mSelector, &list, sizeof(list)) != noErr) return YES;
    return [CFBridgingRelease(list) containsObject:sourceUID];
}

static void failed(NSString *reason) {
    [active stop];
    active = nil;
    message = reason;
    state = MonitorFailed;
}

static OSStatus select_device(AudioQueueRef queue, NSString *uid) {
    CFStringRef value = (__bridge CFStringRef)uid;
    return AudioQueueSetProperty(queue, kAudioQueueProperty_CurrentDevice, &value, sizeof(value));
}

static void capture(MikraAudioMonitor *monitor, const void *source, size_t bytes) {
    size_t capacity = monitor->ring.length;
    if (bytes > capacity) {
        source = (const char *)source + (bytes - capacity);
        bytes = capacity;
    }
    size_t dropped = monitor->queued + bytes > capacity ? monitor->queued + bytes - capacity : 0;
    monitor->readOffset = (monitor->readOffset + dropped) % capacity;
    monitor->queued -= dropped;
    size_t write = (monitor->readOffset + monitor->queued) % capacity;
    size_t first = MIN(bytes, capacity - write);
    char *buffer = monitor->ring.mutableBytes;
    memcpy(buffer + write, source, first);
    memcpy(buffer, (const char *)source + first, bytes - first);
    monitor->queued += bytes;
}

static void play(MikraAudioMonitor *monitor, AudioQueueBufferRef buffer) {
    size_t capacity = monitor->ring.length;
    size_t bytes = MIN(monitor->queued, buffer->mAudioDataBytesCapacity);
    size_t first = MIN(bytes, capacity - monitor->readOffset);
    char *out = buffer->mAudioData;
    const char *ring = monitor->ring.bytes;
    memcpy(out, ring + monitor->readOffset, first);
    memcpy(out + first, ring, bytes - first);
    memset(out + bytes, 0, buffer->mAudioDataBytesCapacity - bytes);
    buffer->mAudioDataByteSize = buffer->mAudioDataBytesCapacity;
    monitor->readOffset = (monitor->readOffset + bytes) % capacity;
    monitor->queued -= bytes;
}

static void start_audio(NSString *name) {
    AudioDeviceID source = device_named(name);
    AudioDeviceID destination = default_output();
    UInt32 transport = 0;
    if (source == kAudioObjectUnknown ||
        property(source, kAudioDevicePropertyTransportType, &transport, sizeof(transport)) != noErr ||
        transport != kAudioDeviceTransportTypeVirtual) {
        failed(@"The monitor needs an available virtual input such as BlackHole 2ch.");
        return;
    }
    NSString *sourceUID = mikra_device_uid(source);
    NSString *destinationUID = mikra_device_uid(destination);
    if (!sourceUID || !destinationUID || contains_input(destination, source, sourceUID)) {
        failed(@"Select speakers or headphones as the system output before monitoring.");
        return;
    }

    Float64 rate = 48000;
    property(source, kAudioDevicePropertyNominalSampleRate, &rate, sizeof(rate));
    AudioStreamBasicDescription format = {
        .mSampleRate = rate, .mFormatID = kAudioFormatLinearPCM,
        .mFormatFlags = kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
        .mBytesPerPacket = 4, .mFramesPerPacket = 1, .mBytesPerFrame = 4,
        .mChannelsPerFrame = 2, .mBitsPerChannel = 16,
    };
    UInt32 packet = (UInt32)(rate / 50) * format.mBytesPerFrame;
    MikraAudioMonitor *monitor = [MikraAudioMonitor new];
    monitor->ring = [NSMutableData dataWithLength:packet * 3];
    monitor->playback = destination;
    dispatch_queue_t callbacks = dispatch_queue_create("org.mikra.monitor", DISPATCH_QUEUE_SERIAL);
    monitor->callbacks = callbacks;
    active = monitor;
    __weak MikraAudioMonitor *weakMonitor = monitor;
    OSStatus result = AudioQueueNewInputWithDispatchQueue(&monitor->input, &format, 0, callbacks,
        ^(AudioQueueRef queue, AudioQueueBufferRef buffer, const AudioTimeStamp *time,
          UInt32 count, const AudioStreamPacketDescription *packets) {
            (void)time;
            (void)count;
            (void)packets;
            MikraAudioMonitor *current = weakMonitor;
            if (!current || __atomic_load_n(&current->stopped, __ATOMIC_SEQ_CST)) return;
            capture(current, buffer->mAudioData, buffer->mAudioDataByteSize);
            AudioQueueEnqueueBuffer(queue, buffer, 0, NULL);
        });
    if (!result) result = select_device(monitor->input, sourceUID);
    if (!result) result = AudioQueueNewOutputWithDispatchQueue(&monitor->output, &format, 0, callbacks,
        ^(AudioQueueRef queue, AudioQueueBufferRef buffer) {
            MikraAudioMonitor *current = weakMonitor;
            if (!current || __atomic_load_n(&current->stopped, __ATOMIC_SEQ_CST)) return;
            play(current, buffer);
            AudioQueueEnqueueBuffer(queue, buffer, 0, NULL);
        });
    if (!result) result = select_device(monitor->output, destinationUID);
    for (unsigned i = 0; !result && i < 3; i++) {
        AudioQueueBufferRef buffer;
        result = AudioQueueAllocateBuffer(monitor->input, packet, &buffer);
        if (!result) result = AudioQueueEnqueueBuffer(monitor->input, buffer, 0, NULL);
        if (result || i == 2) continue;
        result = AudioQueueAllocateBuffer(monitor->output, packet, &buffer);
        if (!result) {
            memset(buffer->mAudioData, 0, packet);
            buffer->mAudioDataByteSize = packet;
            result = AudioQueueEnqueueBuffer(monitor->output, buffer, 0, NULL);
        }
    }
    if (!result) result = AudioQueueStart(monitor->input, NULL);
    if (!result) result = AudioQueueStart(monitor->output, NULL);
    if (result) {
        failed([NSString stringWithFormat:@"Could not monitor the virtual microphone (Core Audio %d).", (int)result]);
        return;
    }
    checkTime = NSProcessInfo.processInfo.systemUptime + 1;
    state = MonitorOn;
}

void monitor_start(const char *device) {
    NSString *name = [NSString stringWithUTF8String:device];
    unsigned token = ++generation;
    state = MonitorStarting;
    message = nil;
    switch ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio]) {
        case AVAuthorizationStatusAuthorized:
            start_audio(name);
            break;
        case AVAuthorizationStatusNotDetermined: {
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL authorized) {
                dispatch_async(dispatch_get_main_queue(), ^{
                    if (token != generation) return;
                    if (authorized) start_audio(name);
                    else failed(@"Allow microphone access for Mikra in Privacy & Security to monitor BlackHole.");
                });
            }];
            break;
        }
        default:
            failed(@"Allow microphone access for Mikra in Privacy & Security to monitor BlackHole.");
    }
}

void monitor_stop(void) {
    ++generation;
    [active stop];
    active = nil;
    message = nil;
    state = MonitorOff;
}

static BOOL running(AudioQueueRef queue) {
    UInt32 value = 0;
    UInt32 length = sizeof(value);
    return AudioQueueGetProperty(queue, kAudioQueueProperty_IsRunning, &value, &length) == noErr && value;
}

int monitor_poll(void) {
    NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
    if (active && now >= checkTime) {
        checkTime = now + 1;
        if (default_output() != active->playback || !running(active->input) || !running(active->output)) {
            failed(@"The audio route changed. Turn monitoring on again to use the current output.");
        }
    }
    return state;
}

const char *monitor_error(void) {
    return message.UTF8String;
}
