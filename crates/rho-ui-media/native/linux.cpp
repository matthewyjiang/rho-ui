#include "media.h"

#if defined(__x86_64__) && !defined(__ILP32__)
#include "ffmpeg.h"
#include <cerrno>
#include <climits>
#include <cmath>
#include <dlfcn.h>
#include <sys/stat.h>
#include <type_traits>

namespace {
using namespace ffmpeg;
struct Library {
    void *handle;
    explicit Library(const char *path) : handle(dlopen(path, RTLD_LOCAL | RTLD_NOW)) {}
    ~Library() { if (handle) dlclose(handle); }
};

template<unsigned Major> struct Codec {
    Library util, av;
    using Found = std::conditional_t<Major == 58, AVCodec *, const AVCodec *>;
    template<class F> F *load(const char *name) {
        return av.handle ? reinterpret_cast<F *>(dlsym(av.handle, name)) : nullptr;
    }
#define API(name, signature) std::add_pointer_t<signature> name = load<signature>(#name)
    API(avcodec_version, unsigned());
    API(avutil_version, unsigned());
    API(avcodec_find_decoder_by_name, Found(const char *));
    API(avcodec_alloc_context3, AVCodecContext *(const AVCodec *));
    API(avcodec_free_context, void(AVCodecContext **));
    API(avcodec_open2, int(AVCodecContext *, const AVCodec *, AVDictionary **));
    API(avcodec_send_packet, int(AVCodecContext *, const AVPacket *));
    API(avcodec_receive_frame, int(AVCodecContext *, AVFrame *));
    API(av_opt_set_int, int(void *, const char *, int64_t, int));
    API(av_mallocz, void *(size_t));
    API(av_free, void(void *));
    API(av_frame_alloc, AVFrame *());
    API(av_frame_free, void(AVFrame **));
    API(av_packet_alloc, AVPacket *());
    API(av_packet_free, void(AVPacket **));
    API(av_packet_from_data, int(AVPacket *, uint8_t *, int));
    API(av_packet_unref, void(AVPacket *));
#undef API
    bool valid(unsigned util_major) const {
        return util.handle && avcodec_version && avutil_version &&
            avcodec_version() >> 16 == Major && avutil_version() >> 16 == util_major &&
            avcodec_find_decoder_by_name && avcodec_alloc_context3 && avcodec_free_context &&
            avcodec_open2 && avcodec_send_packet && avcodec_receive_frame && av_opt_set_int &&
            av_mallocz && av_free && av_frame_alloc && av_frame_free && av_packet_alloc &&
            av_packet_free && av_packet_from_data && av_packet_unref;
    }
};

template<class Frame>
bool write_frame(const Frame &f, int channels, uint16_t w, uint16_t h, void *dest, size_t i) {
    if (f.decode_error_flags || (f.flags & corrupt)) return false;
    if (!w) {
        if (!f.data[0] || f.linesize[0] < 1024 * int(sizeof(float)) || channels != 1 || f.sample_rate != 48000 || f.format != fltp || f.nb_samples != 1024) return false;
        auto *source = reinterpret_cast<const float *>(f.data[0]);
        auto *pcm = static_cast<int16_t *>(dest) + i * 1024;
        for (int n = 0; n < 1024; ++n) {
            if (!std::isfinite(source[n])) return false;
            pcm[n] = static_cast<int16_t>(std::fmin(32767, std::fmax(-32768, source[n]*32768)));
        }
        return true;
    }
    if (f.width != w || f.height != h || f.format != yuv420p) return false;
    for (int plane = 0; plane < 3; ++plane) {
        if (!f.data[plane] || f.linesize[plane] < (plane ? w/2 : w)) return false;
    }
    const size_t pixels = size_t(w) * h;
    auto *dst = static_cast<uint8_t *>(dest) + i * pixels * 3 / 2;
    for (ptrdiff_t y = 0; y < h; ++y) memcpy(dst + y*w, f.data[0] + y*f.linesize[0], w);
    for (ptrdiff_t y = 0; y < h/2; ++y) for (int x = 0; x < w/2; ++x) {
        dst[pixels+y*w+2*x] = f.data[1][y*f.linesize[1]+x];
        dst[pixels+y*w+2*x+1] = f.data[2][y*f.linesize[2]+x];
    }
    return true;
}

template<unsigned Major> struct Decoder {
    const Codec<Major> &api;
    AVCodecContext *context;
    AVFrame *frame = api.av_frame_alloc();
    AVPacket *packet = api.av_packet_alloc();
    ~Decoder() {
        api.av_packet_free(&packet);
        api.av_frame_free(&frame);
        api.avcodec_free_context(&context);
    }
    uint8_t *padded(Packet src) const {
        if (src.len > INT_MAX - padding) return nullptr;
        auto *data = static_cast<uint8_t *>(api.av_mallocz(src.len + padding));
        if (data) memcpy(data, src.data, src.len);
        return data;
    }
    int send(Packet src, const Track &track) {
        auto *data = padded(src);
        if (!data) return failed;
        int rc = api.av_packet_from_data(packet, data, int(src.len));
        if (rc < 0) { api.av_free(data); return rc; }
        rc = track.stopped() ? failed : api.avcodec_send_packet(context, packet);
        api.av_packet_unref(packet);
        return rc;
    }
    bool write(uint16_t w, uint16_t h, void *dest, size_t i) {
        if constexpr (Major == 58) {
            Frame56 f;
            memcpy(&f, frame, sizeof f);
            return write_frame(f, f.channels, w, h, dest, i);
        } else {
            Frame58 f;
            memcpy(&f, frame, sizeof f);
            return write_frame(f.prefix, f.nb_channels, w, h, dest, i);
        }
    }
    int decode(const AVCodec *codec, uint16_t w, uint16_t h, Track track, void *dest) {
        if (!context || !frame || !packet) return failed;
        // Include aligned frame strides: libavcodec 58 requested 192x90
        // for a 160x90 clip, beyond the coded macroblock width.
        if (api.av_opt_set_int(context, "threads", 1, 0) < 0 ||
            (w && api.av_opt_set_int(context, "max_pixels", int64_t((w+63)&~63) * ((h+15)&~15), 0) < 0)) return failed;
        auto *extra = padded(track.config);
        if (!extra) return failed;
        int len = int(track.config.len);
        auto *bytes = reinterpret_cast<uint8_t *>(context);
        memcpy(bytes + offsetof(ContextPrefix, extradata), &extra, sizeof extra);
        memcpy(bytes + offsetof(ContextPrefix, extradata_size), &len, sizeof len);
        if (track.stopped()) return failed;
        int rc = api.avcodec_open2(context, codec, nullptr);
        if (rc < 0) return rc;
        size_t out = 0;
        for (size_t i = 0; i <= track.count; ++i) {
            if (track.stopped()) return failed;
            rc = i == track.count ? api.avcodec_send_packet(context, nullptr) : send(track.packets[i], track);
            if (rc != 0) return rc;
            for (;;) {
                if (track.stopped()) return failed;
                rc = api.avcodec_receive_frame(context, frame);
                if (rc != 0) break;
                if (track.stopped() || out >= track.count || !write(w, h, dest, out++)) return failed;
            }
            if (rc != (i == track.count ? end_of_file : -EAGAIN)) return failed;
        }
        return out == track.count ? ok : failed;
    }
};

template<unsigned Major>
int run(const char *av, const char *util, unsigned util_major, uint16_t w, uint16_t h, Track track, void *dest) {
    struct stat st;
    if (stat(av, &st)) return errno == ENOENT ? no_library : failed;
    Codec<Major> api{Library(util), Library(av)};
    if (!api.valid(util_major)) return failed;
    if (track.stopped()) return failed;
    auto *codec = api.avcodec_find_decoder_by_name(w ? "h264" : "aac");
    if (!codec) return w ? no_avc : no_aac;
    return Decoder<Major>{api, api.avcodec_alloc_context3(codec)}.decode(codec, w, h, track, dest);
}
}

int rho_media_decode(uint16_t w, uint16_t h, size_t, Track track, void *dest, OutputError *) {
#define LIB(name) "/usr/lib/x86_64-linux-gnu/lib" name
    int rc = run<60>(LIB("avcodec.so.60"), LIB("avutil.so.58"), 58, w, h, track, dest);
    if (rc != no_library) return rc;
    return run<58>(LIB("avcodec.so.58"), LIB("avutil.so.56"), 56, w, h, track, dest);
#undef LIB
}
#else
int rho_media_decode(uint16_t, uint16_t, size_t, Track, void *, OutputError *) { return no_arch; }
#endif
