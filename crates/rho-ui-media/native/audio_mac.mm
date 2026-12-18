#import <AVFoundation/AVFoundation.h>
#include <algorithm>
#include <atomic>
#include <cmath>
#include "audio.h"

// Blocks may outlive stop. They retain only their own stream's fence, never
// the player, the clip, or a pointer into the next presentation.
struct Fence {
    std::atomic<size_t> played{0};
    std::atomic<bool> invalid{false};
};

static AVAudioFormat *mono() {
    return [[AVAudioFormat alloc] initStandardFormatWithSampleRate:48000 channels:1];
}

static AVAudioPCMBuffer *packet(AVAudioFormat *format, const int16_t *pcm, AVAudioFrameCount n) {
    AVAudioPCMBuffer *buffer = [[AVAudioPCMBuffer alloc] initWithPCMFormat:format frameCapacity:n];
    if (!buffer.floatChannelData) return nil;
    buffer.frameLength = n;
    float *dest = buffer.floatChannelData[0];
    for (size_t i = 0; i < n; ++i) dest[i] = pcm[i] / 32768.f;
    return buffer;
}

constexpr size_t packetFrames = 48000 / 60;

// Keep one packet for the first played-back fence and one for the owner's
// refill after it arrives. Never prime an incompatible route with audible PCM.
static bool canRefill(size_t ahead, double latency, Latency *budget) {
    double frames = std::ceil(latency * 48000);
    if (!(frames >= 0 && frames < static_cast<double>(SIZE_MAX)) || ahead < 2 * packetFrames) return false;
    *budget = {static_cast<size_t>(frames), ahead - 2 * packetFrames};
    return budget->requested <= budget->limit;
}

struct Output {
    AVAudioEngine *engine = [AVAudioEngine new];
    AVAudioPlayerNode *player = [AVAudioPlayerNode new];
    AVAudioFormat *format = mono();
    id observer = nil;
    std::shared_ptr<Fence> fence = std::make_shared<Fence>();
    size_t written = 0;

    bool open(size_t ahead, Latency *budget) {
        if (!engine || !player || !format) return false;
        auto state = fence;
        observer = [[NSNotificationCenter defaultCenter]
            addObserverForName:AVAudioEngineConfigurationChangeNotification object:engine queue:nil
            usingBlock:^(NSNotification *) { state->invalid = true; }];
        [engine attachNode:player];
        [engine connect:player to:engine.mainMixerNode format:format];
        if (![engine startAndReturnError:nullptr]) return false;
        return canRefill(ahead, std::max(player.outputPresentationLatency,
                                         engine.outputNode.presentationLatency), budget);
    }

    bool enqueue(const int16_t *pcm, size_t count) {
        if (!engine.running || fence->invalid) return false;
        if (written) {
            if (!player.playing) return false;
            AVAudioTime *rendered = player.lastRenderTime;
            AVAudioTime *time = rendered ? [player playerTimeForNodeTime:rendered] : nil;
            if (count && time && time.sampleTime > static_cast<int64_t>(written)) return false;
        }
        auto state = fence;
        size_t previous = written;
        while (count) {
            // A played-back fence at least once per 60 Hz picture.
            auto n = static_cast<AVAudioFrameCount>(std::min(count, packetFrames));
            AVAudioPCMBuffer *buffer = packet(format, pcm, n);
            if (!buffer) return false;
            size_t end = written + n;
            [player scheduleBuffer:buffer completionCallbackType:AVAudioPlayerNodeCompletionDataPlayedBack
                completionHandler:^(AVAudioPlayerNodeCompletionCallbackType type) {
                    if (type != AVAudioPlayerNodeCompletionDataPlayedBack) state->invalid = true;
                    else {
                        size_t expected = end - n;
                        if (!state->played.compare_exchange_strong(expected, end)) state->invalid = true;
                    }
                }];
            pcm += n;
            written = end;
            count -= n;
        }
        if (!previous && written) [player play];
        return !state->invalid;
    }
    ~Output() {
        if (observer) [[NSNotificationCenter defaultCenter] removeObserver:observer];
        [player stop];
        [engine stop];
    }
};

Output *rho_audio_open(size_t ahead, Latency *budget) {
    @autoreleasepool {
        try {
            @try {
                auto out = std::make_unique<Output>();
                return out->open(ahead, budget) ? out.release() : nullptr;
            } @catch (NSException *) { return nullptr; }
        } catch (const std::bad_alloc &) { return nullptr; }
    }
}

bool rho_audio_step(Output *out, const int16_t *samples, size_t count, bool,
                    size_t *accepted, size_t *presented) {
    @autoreleasepool {
        @try {
            if (!out->enqueue(samples, count)) return false;
            *accepted = count;
            *presented = out->fence->played.load();
            return !out->fence->invalid.load();
        } @catch (NSException *) { return false; }
    }
}

bool rho_audio_close(Output *out) {
    @autoreleasepool {
        auto state = out->fence;
        delete out;
        return !state->invalid.load();
    }
}

// Called only by the device-free native format test.
extern "C" bool rho_audio_check_pcm() {
    @autoreleasepool {
        AVAudioFormat *format = mono();
        Latency budget{};
        if (canRefill(3200, 0.060, &budget) || budget.requested != 2880 || budget.limit != 1600 ||
            !canRefill(3200, 0.010, &budget)) return false;
        const int16_t samples[] = {INT16_MIN, 0, INT16_MAX};
        AVAudioPCMBuffer *buffer = packet(format, samples, 3);
        if (buffer.frameLength != 3 || buffer.format.sampleRate != 48000 || buffer.format.channelCount != 1) return false;
        auto data = buffer.floatChannelData[0];
        return data[0] == -1.f && data[1] == 0.f && data[2] == 32767.f / 32768.f;
    }
}
