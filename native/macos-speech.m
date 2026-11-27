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
#pragma clang diagnostic pop
