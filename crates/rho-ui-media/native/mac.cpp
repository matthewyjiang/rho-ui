#include "media.h"
#include <AudioToolbox/AudioToolbox.h>
#include <VideoToolbox/VideoToolbox.h>
#include <memory>

extern "C" void *objc_autoreleasePoolPush();
extern "C" void objc_autoreleasePoolPop(void *);

namespace {
// Without one, what the system releases later stays until the thread ends,
// which is when the clip is closed.
struct Pool {
    void *const start = objc_autoreleasePoolPush();
    ~Pool() { objc_autoreleasePoolPop(start); }
};

template <typename T> struct Owned {
    T value = nullptr;
    ~Owned() { if (value) CFRelease(value); }
};

// One picture is out at a time: neither asynchronous nor temporal processing
// is enabled, so a packet's picture comes back inside the call that feeds it.
// Pictures come in the order they are stored, not shown.
struct Decoder {
    const Pictures stream;
    Owned<CMVideoFormatDescriptionRef> format;
    VTDecompressionSessionRef session = nullptr;
    CVImageBufferRef image = nullptr;
    size_t place = 0;
    bool given = false; // `next` has said that `image` is there.
    bool finished = false;
    OSStatus status = 0; // Of the last packet. The session may be gone, as after a sleep.

    explicit Decoder(const Pictures &s) : stream(s) {}
    ~Decoder() {
        close();
        drop();
    }
    void close() {
        if (!session) return;
        VTDecompressionSessionInvalidate(session);
        CFRelease(session);
        session = nullptr;
    }
    void drop() {
        if (image) CFRelease(image);
        image = nullptr;
    }
    static void receive(void *context, void *, OSStatus status, VTDecodeInfoFlags, CVImageBufferRef image, CMTime, CMTime) {
        auto &decoder = *static_cast<Decoder *>(context);
        decoder.drop();
        decoder.status = status;
        if (!status && image) decoder.image = CVBufferRetain(image);
    }
    int open() {
        const uint8_t *sets[] = {stream.sps.data, stream.pps.data};
        const size_t sizes[] = {stream.sps.len, stream.pps.len};
        OSStatus rc = CMVideoFormatDescriptionCreateFromH264ParameterSets(nullptr, 2, sets, sizes, 4, &format.value);
        if (rc) return rc;
        auto dimensions = CMVideoFormatDescriptionGetDimensions(format.value);
        if (dimensions.width != stream.width || dimensions.height != stream.height) return failed;
        return start();
    }
    int start() {
        Owned<CFMutableDictionaryRef> output{CFDictionaryCreateMutable(nullptr, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks)};
        int nv12 = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
        Owned<CFNumberRef> pixel{CFNumberCreate(nullptr, kCFNumberIntType, &nv12)};
        Owned<CFMutableDictionaryRef> spec{CFDictionaryCreateMutable(nullptr, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks)};
        if (!output.value || !pixel.value || !spec.value) return failed;
        CFDictionarySetValue(output.value, kCVPixelBufferPixelFormatTypeKey, pixel.value);
        CFDictionarySetValue(spec.value, kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder, kCFBooleanFalse);
        VTDecompressionOutputCallbackRecord callback{receive, this};
        if (stream.host.stopped()) return failed;
        return VTDecompressionSessionCreate(nullptr, format.value, spec.value, output.value, &callback, &session);
    }
    int feed(Packet packet, size_t at) {
        const Pool pool;
        drop();
        if (!packet.data) {
            finished = true;
            return ok;
        }
        Owned<CMBlockBufferRef> block;
        OSStatus rc = CMBlockBufferCreateWithMemoryBlock(nullptr, const_cast<uint8_t *>(packet.data), packet.len,
            kCFAllocatorNull, nullptr, 0, packet.len, 0, &block.value);
        if (rc) return rc;
        Owned<CMSampleBufferRef> sample;
        rc = CMSampleBufferCreateReady(nullptr, block.value, format.value, 1, 0, nullptr, 1, &packet.len, &sample.value);
        if (rc) return rc;
        place = at;
        given = false;
        status = 0;
        rc = VTDecompressionSessionDecodeFrame(session, sample.value, 0, nullptr, nullptr);
        if (rc) status = rc;
        return status;
    }
    int copy(uint8_t *dest) const {
        const size_t width = stream.width;
        if (!image || CVPixelBufferGetPixelFormatType(image) != kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange ||
            CVPixelBufferGetWidth(image) != width || CVPixelBufferGetHeight(image) != stream.height ||
            CVPixelBufferLockBaseAddress(image, kCVPixelBufferLock_ReadOnly)) return failed;
        bool valid = CVPixelBufferGetPlaneCount(image) == 2;
        for (size_t plane = 0; valid && plane < 2; ++plane) {
            auto *data = static_cast<const uint8_t *>(CVPixelBufferGetBaseAddressOfPlane(image, plane));
            const size_t stride = CVPixelBufferGetBytesPerRowOfPlane(image, plane), rows = stream.height >> plane;
            if (!data || stride < width || CVPixelBufferGetHeightOfPlane(image, plane) != rows) {
                valid = false;
                break;
            }
            for (size_t y = 0; y < rows; ++y, dest += width) memcpy(dest, data + y * stride, width);
        }
        return !CVPixelBufferUnlockBaseAddress(image, kCVPixelBufferLock_ReadOnly) && valid ? ok : failed;
    }
};

struct AudioInput {
    const Sound &track;
    size_t next = 0;
    AudioStreamPacketDescription description{};
};

OSStatus provide(AudioConverterRef, UInt32 *count, AudioBufferList *buffers,
                 AudioStreamPacketDescription **description, void *context) {
    auto &input = *static_cast<AudioInput *>(context);
    if (input.track.host.stopped()) { *count = 0; return failed; }
    if (input.next == input.track.count) { *count = 0; return noErr; }
    auto packet = input.track.packets[input.next++];
    *count = 1;
    input.description.mDataByteSize = UInt32(packet.len);
    if (description) *description = &input.description;
    buffers->mNumberBuffers = 1;
    buffers->mBuffers[0] = {input.track.channels, UInt32(packet.len), const_cast<uint8_t *>(packet.data)};
    return noErr;
}

int sound(const Sound &track, int16_t *pcm) {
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
    rc = track.host.stopped() ? failed : AudioConverterSetProperty(decoder,
            kAudioConverterDecompressionMagicCookie, UInt32(track.config.len), track.config.data);
    AudioInput input{track};
    for (size_t i = 0; !rc && i < track.count; ++i) {
        if (track.host.stopped()) { rc = failed; break; }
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

int rho_sound_decode(const Sound *track, int16_t *pcm, OutputError *) {
    return track->host.stopped() ? failed : sound(*track, pcm);
}

int rho_pictures_open(const Pictures *stream, void **handle, OutputError *) {
    auto decoder = std::make_unique<Decoder>(*stream);
    int rc = decoder->open();
    if (!rc) *handle = decoder.release();
    return rc;
}

int rho_pictures_feed(void *handle, Packet packet, size_t place, OutputError *) {
    return static_cast<Decoder *>(handle)->feed(packet, place);
}

int rho_pictures_next(void *handle, size_t *place, OutputError *) {
    auto &decoder = *static_cast<Decoder *>(handle);
    if (!decoder.image || decoder.given) return decoder.finished ? ended : hungry;
    decoder.given = true;
    *place = decoder.place;
    return ok;
}

int rho_pictures_copy(void *handle, uint8_t *output, OutputError *) {
    return static_cast<Decoder *>(handle)->copy(output);
}

int rho_pictures_restart(void *handle, OutputError *) {
    auto &decoder = *static_cast<Decoder *>(handle);
    decoder.drop();
    decoder.finished = false;
    if (!decoder.status) return ok; // Its next packet is a keyframe.
    decoder.close();
    decoder.status = 0;
    return decoder.start();
}

void rho_pictures_close(void *handle) { delete static_cast<Decoder *>(handle); }
