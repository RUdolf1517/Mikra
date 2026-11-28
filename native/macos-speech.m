#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <CoreAudio/CoreAudio.h>

bool mikra_audio_output_available(AudioDeviceID device);

#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
int mikra_speak_words(AudioDeviceID device, const char *voice, float rate,
                      const char *const *words, size_t count,
                      bool (*cancelled)(const void *), const void *context) {
    @autoreleasepool {
        if (cancelled(context)) return 1;
        NSString *name = [NSString stringWithUTF8String:voice];
        NSString *identifier = nil;
        for (NSString *candidate in NSSpeechSynthesizer.availableVoices) {
            if ([[NSSpeechSynthesizer attributesForVoice:candidate][NSVoiceName] isEqualToString:name]) {
                identifier = candidate;
                break;
            }
        }
        if (!identifier) return 2;
        NSSpeechSynthesizer *synth = [[NSSpeechSynthesizer alloc] initWithVoice:identifier];
        if (!synth) return 2;
        synth.rate = rate;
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
