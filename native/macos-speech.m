#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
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

static int run_player(AVAudioPlayer *player, AudioDeviceID device, NSString *uid,
                      bool (*cancelled)(const void *), const void *context) {
    if (!player) return 4;
    player.currentDevice = uid;
    if (![player prepareToPlay] || ![player play]) return 3;
    while (player.isPlaying) {
        if (cancelled(context) || !mikra_audio_output_available(device)) {
            [player stop];
            return cancelled(context) ? 1 : 3;
        }
        [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:.02]];
    }
    return 0;
}

int mikra_play_file(AudioDeviceID device, const char *path,
                    bool (*cancelled)(const void *), const void *context) {
    @autoreleasepool {
        if (cancelled(context)) return 1;
        if (!mikra_audio_output_available(device)) return 3;
        NSString *uid = mikra_device_uid(device);
        if (!uid) return 3;
        NSString *file_path = [NSString stringWithUTF8String:path];
        NSURL *url = file_path ? [NSURL fileURLWithPath:file_path] : nil;
        NSError *error = nil;
        AVAudioPlayer *player = url ? [[AVAudioPlayer alloc] initWithContentsOfURL:url error:&error] : nil;
        return run_player(player, device, uid, cancelled, context);
    }
}

int mikra_play_wav_bytes(AudioDeviceID device, const void *bytes, size_t len,
                         bool (*cancelled)(const void *), const void *context) {
    @autoreleasepool {
        if (cancelled(context)) return 1;
        if (!mikra_audio_output_available(device)) return 3;
        NSString *uid = mikra_device_uid(device);
        if (!uid || !bytes || len == 0) return 3;
        NSData *data = [NSData dataWithBytes:bytes length:len];
        NSError *error = nil;
        AVAudioPlayer *player = [[AVAudioPlayer alloc] initWithData:data
                                                       fileTypeHint:AVFileTypeWAVE
                                                              error:&error];
        if (player) player.volume = 0.5f;
        return run_player(player, device, uid, cancelled, context);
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
