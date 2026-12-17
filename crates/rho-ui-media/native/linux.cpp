#include "media.h"

#if __has_include(<libavcodec/avcodec.h>) && defined(__x86_64__)
#include <cmath>
#include <dlfcn.h>
extern "C" {
#include <libavcodec/avcodec.h>
}

// Use the build machine's real public layouts and only matching system ABIs.
#define STR_(x) #x
#define STR(x) STR_(x)
#define LIB(name, major) "/usr/lib/x86_64-linux-gnu/lib" name ".so." STR(major)
namespace {
struct Library {
    void *handle;
    explicit Library(const char *path) : handle(dlopen(path, RTLD_LOCAL | RTLD_NOW)) {}
    ~Library() { if (handle) dlclose(handle); }
};

struct Codec {
    Library util{LIB("avutil", LIBAVUTIL_VERSION_MAJOR)};
    Library av{LIB("avcodec", LIBAVCODEC_VERSION_MAJOR)};
    // Resolve through the codec handle, including its libavutil dependency.
#define API(name) decltype(&::name) name = av.handle ? reinterpret_cast<decltype(&::name)>(dlsym(av.handle,#name)) : nullptr
    API(avcodec_version);
    API(avutil_version);
    API(avcodec_find_decoder);
    API(avcodec_alloc_context3);
    API(avcodec_free_context);
    API(avcodec_open2);
    API(avcodec_send_packet);
    API(avcodec_receive_frame);
    API(av_mallocz);
    API(av_frame_alloc);
    API(av_frame_free);
    API(av_new_packet);
    API(av_packet_unref);
#undef API
    Status status() const {
        if (!util.handle || !av.handle) return no_library;
        return avcodec_version && avutil_version &&
            avcodec_version() >> 16 == LIBAVCODEC_VERSION_MAJOR && avutil_version() >> 16 == LIBAVUTIL_VERSION_MAJOR &&
            avcodec_find_decoder && avcodec_alloc_context3 && avcodec_free_context && avcodec_open2 &&
            avcodec_send_packet && avcodec_receive_frame && av_mallocz && av_frame_alloc && av_frame_free &&
            av_new_packet && av_packet_unref ? ok : failed;
    }
};

struct Decoder {
    const Codec &api;
    AVCodecContext *context = nullptr;
    AVFrame *frame = nullptr;
    ~Decoder() {
        api.av_frame_free(&frame);
        api.avcodec_free_context(&context);
    }

    template <typename Write>
    int decode(AVCodecID id, Track track, int64_t max_pixels, Write write) {
        auto *codec = api.avcodec_find_decoder(id);
        if (!codec) return id == AV_CODEC_ID_AAC ? no_aac : no_avc;
        context = api.avcodec_alloc_context3(codec);
        frame = api.av_frame_alloc();
        if (!context || !frame) return failed;
        context->thread_count = 1;
        context->max_pixels = max_pixels;
        context->extradata = static_cast<uint8_t *>(api.av_mallocz(track.config.len + AV_INPUT_BUFFER_PADDING_SIZE));
        if (!context->extradata) return failed;
        context->extradata_size = static_cast<int>(track.config.len);
        memcpy(context->extradata, track.config.data, track.config.len);
        int rc = api.avcodec_open2(context, codec, nullptr);
        if (rc < 0) return rc;
        size_t out = 0;
        for (size_t i = 0; i <= track.count; ++i) {
            if (i == track.count) {
                rc = api.avcodec_send_packet(context, nullptr);
            } else {
                Packet src = track.packets[i];
                AVPacket packet{};
                if (api.av_new_packet(&packet, static_cast<int>(src.len)) < 0) return failed;
                memcpy(packet.data, src.data, src.len);
                rc = api.avcodec_send_packet(context, &packet);
                api.av_packet_unref(&packet);
            }
            if (rc < 0) return rc;
            while ((rc = api.avcodec_receive_frame(context, frame)) == 0) {
                if (frame->decode_error_flags || (frame->flags & AV_FRAME_FLAG_CORRUPT)) return failed;
                if (out >= track.count || !write(*frame, out++)) return failed;
            }
            if (rc != (i == track.count ? AVERROR_EOF : AVERROR(EAGAIN))) return failed;
        }
        return out == track.count ? ok : failed;
    }
};
}

int rho_media_support() {
    Codec api;
    if (auto rc = api.status(); rc != ok) return rc;
    if (!api.avcodec_find_decoder(AV_CODEC_ID_H264)) return no_avc;
    if (!api.avcodec_find_decoder(AV_CODEC_ID_AAC)) return no_aac;
    return ok;
}

int rho_media_decode(uint16_t w, uint16_t h, size_t, Track video, Track audio, uint8_t *nv12, int16_t *pcm, OutputError *) {
    Codec api;
    if (auto rc = api.status(); rc != ok) return rc;
    const size_t pixels = size_t(w) * h;
    // H.264 decoders allocate whole 16x16 macroblocks even for cropped frames.
    int rc = Decoder{api}.decode(AV_CODEC_ID_H264, video, int64_t((w+15)&~15) * ((h+15)&~15),
        [&](const AVFrame &f, size_t i) {
            if (f.width != w || f.height != h || f.format != AV_PIX_FMT_YUV420P) return false;
            uint8_t *dst = nv12 + i * pixels * 3 / 2;
            for (ptrdiff_t y = 0; y < h; ++y) memcpy(dst + y*w, f.data[0] + y*f.linesize[0], w);
            for (ptrdiff_t y = 0; y < h/2; ++y) for (int x = 0; x < w/2; ++x) {
                dst[pixels+y*w+2*x] = f.data[1][y*f.linesize[1]+x];
                dst[pixels+y*w+2*x+1] = f.data[2][y*f.linesize[2]+x];
            }
            return true;
        });
    if (rc != ok) return rc;
    return Decoder{api}.decode(AV_CODEC_ID_AAC, audio, 0, [&](const AVFrame &f, size_t i) {
#if LIBAVUTIL_VERSION_MAJOR >= 57
        int channels = f.ch_layout.nb_channels;
#else
        int channels = f.channels;
#endif
        if (channels != 1 || f.sample_rate != 48000 || f.format != AV_SAMPLE_FMT_FLTP || f.nb_samples != 1024) return false;
        auto *source = reinterpret_cast<const float *>(f.data[0]);
        for (int n = 0; n < 1024; ++n) {
            if (!std::isfinite(source[n])) return false;
            pcm[i*1024+n] = static_cast<int16_t>(std::fmin(32767, std::fmax(-32768, source[n]*32768)));
        }
        return true;
    });
}
#else
int rho_media_support() { return no_headers; }
int rho_media_decode(uint16_t, uint16_t, size_t, Track, Track, uint8_t *, int16_t *, OutputError *) { return no_headers; }
#endif
