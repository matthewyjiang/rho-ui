#include "media.h"
#include <AudioToolbox/AudioToolbox.h>
#include <VideoToolbox/VideoToolbox.h>

namespace {
template <typename T> struct Owned {
    T value = nullptr;
    ~Owned() { if (value) CFRelease(value); }
};

struct DecodedImage {
    size_t width, height;
    Frames frames;
    bool received = false;
};

// `place` is the packet's own: pictures come back in the order they are
// stored, not shown.
void receive(void *ctx, void *place, OSStatus status, VTDecodeInfoFlags, CVImageBufferRef image,
             CMTime, CMTime) {
    auto &picture = *static_cast<DecodedImage *>(ctx);
    uint8_t *dest;
    if (picture.frames.take(reinterpret_cast<uintptr_t>(place), dest) != Frames::show) return;
    if (status || !image || CVPixelBufferGetPixelFormatType(image) != kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange ||
        CVPixelBufferGetWidth(image) != picture.width || CVPixelBufferGetHeight(image) != picture.height ||
        CVPixelBufferLockBaseAddress(image, kCVPixelBufferLock_ReadOnly)) return;
    bool valid = CVPixelBufferGetPlaneCount(image) == 2;
    for (size_t plane = 0; valid && plane < 2; ++plane) {
        auto *data = static_cast<const uint8_t *>(CVPixelBufferGetBaseAddressOfPlane(image, plane));
        size_t stride = CVPixelBufferGetBytesPerRowOfPlane(image, plane);
        const size_t rows = picture.height >> plane;
        if (!data || stride < picture.width || CVPixelBufferGetHeightOfPlane(image, plane) != rows) {
            valid = false;
            break;
        }
        for (size_t y = 0; y < rows; ++y) {
            memcpy(dest, data + y * stride, picture.width);
            dest += picture.width;
        }
    }
    picture.received = !CVPixelBufferUnlockBaseAddress(image, kCVPixelBufferLock_ReadOnly) && valid;
}

int pictures(Track track, DecodedImage &picture) {
    Packet sps = track.sps, pps = track.pps;
    const uint8_t *sets[] = {sps.data, pps.data};
    const size_t sizes[] = {sps.len, pps.len};
    Owned<CMVideoFormatDescriptionRef> format;
    OSStatus rc = CMVideoFormatDescriptionCreateFromH264ParameterSets(nullptr, 2, sets, sizes, 4, &format.value);
    if (rc) return rc;
    auto dimensions = CMVideoFormatDescriptionGetDimensions(format.value);
    if (size_t(dimensions.width) != picture.width || size_t(dimensions.height) != picture.height) return failed;
    Owned<CFMutableDictionaryRef> output{CFDictionaryCreateMutable(nullptr, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks)};
    int nv12 = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
    Owned<CFNumberRef> pixel{CFNumberCreate(nullptr, kCFNumberIntType, &nv12)};
    Owned<CFMutableDictionaryRef> spec{CFDictionaryCreateMutable(nullptr, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks)};
    if (!output.value || !pixel.value || !spec.value) return failed;
    CFDictionarySetValue(output.value, kCVPixelBufferPixelFormatTypeKey, pixel.value);
    CFDictionarySetValue(spec.value, kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder, kCFBooleanFalse);
    VTDecompressionOutputCallbackRecord callback{receive, &picture};
    struct Session : Owned<VTDecompressionSessionRef> {
        ~Session() { if (value) VTDecompressionSessionInvalidate(value); }
    } session;
    if (track.stopped()) return failed;
    rc = VTDecompressionSessionCreate(nullptr, format.value, spec.value, output.value, &callback, &session.value);
    if (rc) return rc;
    // Neither asynchronous nor temporal processing is enabled. The callback
    // and all uses of the borrowed packet finish inside DecodeFrame.
    for (size_t i = 0; i < track.count; ++i) {
        if (track.stopped()) return failed;
        const Packet &packet = track.packets[i];
        Owned<CMBlockBufferRef> block;
        rc = CMBlockBufferCreateWithMemoryBlock(nullptr, const_cast<uint8_t *>(packet.data), packet.len,
            kCFAllocatorNull, nullptr, 0, packet.len, 0, &block.value);
        if (rc) return rc;
        Owned<CMSampleBufferRef> sample;
        rc = CMSampleBufferCreateReady(nullptr, block.value, format.value, 1, 0, nullptr, 1, &packet.len, &sample.value);
        if (rc) return rc;
        if (track.stopped()) return failed;
        picture.received = false;
        const size_t place = track.places[i];
        rc = VTDecompressionSessionDecodeFrame(session.value, sample.value, 0, reinterpret_cast<void *>(place), nullptr);
        if (track.slots[place] == hidden) continue; // Even one that failed.
        if (rc) return rc;
        if (!picture.received) return failed;
    }
    return picture.frames.missing() ? failed : ok;
}

struct AudioInput {
    Track track;
    size_t next = 0;
    AudioStreamPacketDescription description{};
};

OSStatus provide(AudioConverterRef, UInt32 *count, AudioBufferList *buffers,
                 AudioStreamPacketDescription **description, void *context) {
    auto &input = *static_cast<AudioInput *>(context);
    if (input.track.stopped()) { *count = 0; return failed; }
    if (input.next == input.track.count) { *count = 0; return noErr; }
    auto packet = input.track.packets[input.next++];
    *count = 1;
    input.description.mDataByteSize = UInt32(packet.len);
    if (description) *description = &input.description;
    buffers->mNumberBuffers = 1;
    buffers->mBuffers[0] = {input.track.channels, UInt32(packet.len), const_cast<uint8_t *>(packet.data)};
    return noErr;
}

int sound(Track track, int16_t *pcm) {
    // The same rate and channels on both sides: AudioToolbox only decodes. It
    // would drop a channel, not mix it.
    const Float64 rate = track.rate;
    const UInt32 channels = track.channels, frame = channels * sizeof(int16_t), block = frame * packet_samples;
    AudioStreamBasicDescription aac{rate, kAudioFormatMPEG4AAC, kMPEG4Object_AAC_LC, 0, packet_samples, 0, channels, 0, 0};
    AudioStreamBasicDescription raw{rate, kAudioFormatLinearPCM, kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
                                     frame, 1, frame, channels, 16, 0};
    AudioConverterRef decoder = nullptr;
    OSStatus rc = AudioConverterNew(&aac, &raw, &decoder);
    if (rc) return rc;
    rc = track.stopped() ? failed : AudioConverterSetProperty(decoder,
            kAudioConverterDecompressionMagicCookie, UInt32(track.config.len), track.config.data);
    AudioInput input{track};
    for (size_t i = 0; !rc && i < track.count; ++i) {
        if (track.stopped()) { rc = failed; break; }
        UInt32 frames = packet_samples;
        AudioBufferList output{1, {{channels, block, pcm + i * packet_samples * channels}}};
        rc = AudioConverterFillComplexBuffer(decoder, provide, &input, &frames, &output, nullptr);
        if (!rc && (frames != packet_samples || output.mNumberBuffers != 1 ||
                    output.mBuffers[0].mDataByteSize != block)) rc = failed;
    }
    OSStatus cleanup = AudioConverterDispose(decoder);
    return rc ? rc : cleanup;
}
}

int rho_media_decode(uint16_t w, uint16_t h, Track track, void *output, OutputError *) {
    if (track.stopped()) return failed;
    if (!w) return sound(track, static_cast<int16_t *>(output));
    DecodedImage picture{w, h, Frames(track, output, size_t(w) * h * 3 / 2)};
    return pictures(track, picture);
}
