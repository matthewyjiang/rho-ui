#include "media.h"

#if defined(__x86_64__) && !defined(__ILP32__)
#include "ffmpeg.h"
#include "system_linux.h"
#include <cerrno>
#include <climits>
#include <cmath>
#include <memory>

namespace {
using namespace ffmpeg;
struct Place { const char *util, *codec; };
constexpr Place places[] = {
    {debian, debian},
    // RPM Fusion's complete libavcodec, beside Fedora's libavutil.
    {lib64, "/usr/lib64/ffmpeg"},
    {lib64, lib64},
    {arch, arch},
};

struct Codec {
    Library util, av;
#define API(library, name, signature) std::add_pointer_t<signature> name = nullptr
#define FUNCTIONS(API) \
    API(av, avcodec_version, unsigned()); \
    API(av, avcodec_find_decoder_by_name, const AVCodec *(const char *)); \
    API(av, avcodec_alloc_context3, AVCodecContext *(const AVCodec *)); \
    API(av, avcodec_free_context, void(AVCodecContext **)); \
    API(av, avcodec_parameters_alloc, Parameters *()); \
    API(av, avcodec_parameters_free, void(Parameters **)); \
    API(av, avcodec_parameters_from_context, int(Parameters *, const AVCodecContext *)); \
    API(av, avcodec_parameters_to_context, int(AVCodecContext *, const Parameters *)); \
    API(av, avcodec_open2, int(AVCodecContext *, const AVCodec *, AVDictionary **)); \
    API(av, avcodec_send_packet, int(AVCodecContext *, const AVPacket *)); \
    API(av, avcodec_receive_frame, int(AVCodecContext *, AVFrame *)); \
    API(av, av_packet_alloc, AVPacket *()); \
    API(av, av_packet_free, void(AVPacket **)); \
    API(av, av_packet_from_data, int(AVPacket *, uint8_t *, int)); \
    API(av, av_packet_unref, void(AVPacket *)); \
    API(util, avutil_version, unsigned()); \
    API(util, av_opt_set_int, int(void *, const char *, int64_t, int)); \
    API(util, av_opt_get_int, int(void *, const char *, int, int64_t *)); \
    API(util, av_mallocz, void *(size_t)); \
    API(util, av_free, void(void *)); \
    API(util, av_frame_alloc, AVFrame *()); \
    API(util, av_frame_free, void(AVFrame **))
    FUNCTIONS(API);
#undef API

    // Fails for libraries that load but are incomplete or not of the version
    // whose layout we read. libavutil comes first: libavcodec then binds to
    // this one, not to one it would find itself.
    int open(const Version &v, const Place &place) {
        char file[32];
        snprintf(file, sizeof file, "libavutil.so.%u", v.util);
        if (!util.open(place.util, file)) return no_library;
        snprintf(file, sizeof file, "libavcodec.so.%u", v.codec);
        if (!av.open(place.codec, file)) return no_library;
        bool complete = true;
#define LOAD(library, name, signature) complete &= bool(name = library.load<signature>(#name))
        FUNCTIONS(LOAD);
#undef LOAD
#undef FUNCTIONS
        return complete && avcodec_version() >> 16 == v.codec && avutil_version() >> 16 == v.util ? ok : failed;
    }
};

bool write_sound(const Picture &f, size_t channels, int16_t *pcm) {
    // Planar samples have one plane per channel, and none after the last.
    if (f.data[channels] || f.linesize[0] < int(packet_samples * sizeof(float)) || f.format != fltp || f.nb_samples != int(packet_samples)) return false;
    for (size_t channel = 0; channel < channels; ++channel) {
        auto *source = reinterpret_cast<const float *>(f.data[channel]);
        if (!source) return false;
        for (size_t n = 0; n < packet_samples; ++n) {
            if (!std::isfinite(source[n])) return false;
            pcm[n * channels + channel] = static_cast<int16_t>(std::fmin(32767, std::fmax(-32768, source[n]*32768)));
        }
    }
    return true;
}

bool write_picture(const Picture &f, uint16_t w, uint16_t h, uint8_t *dst) {
    if (f.width != w || f.height != h || (f.format != yuv420p && f.format != yuvj420p)) return false;
    for (int plane = 0; plane < 3; ++plane) {
        if (!f.data[plane] || f.linesize[plane] < (plane ? w/2 : w)) return false;
    }
    const size_t pixels = size_t(w) * h;
    for (ptrdiff_t y = 0; y < h; ++y) memcpy(dst + y*w, f.data[0] + y*f.linesize[0], w);
    for (ptrdiff_t y = 0; y < h/2; ++y) for (int x = 0; x < w/2; ++x) {
        dst[pixels+y*w+2*x] = f.data[1][y*f.linesize[1]+x];
        dst[pixels+y*w+2*x+1] = f.data[2][y*f.linesize[2]+x];
    }
    return true;
}

struct Decoder {
    // Its threads run in this library: it goes last.
    const std::unique_ptr<const Codec> library;
    const Version &version;
    const Host host;
    const Packet config;
    const uint16_t width, height; // Zero for sound.
    const Codec &api = *library;
    AVCodecContext *context = nullptr;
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
    // `tag` comes back with the packet's output. No data: the end.
    int send(Packet src, int64_t tag) {
        if (!src.data) return api.avcodec_send_packet(context, nullptr);
        auto *data = padded(src);
        if (!data) return failed;
        int rc = api.av_packet_from_data(packet, data, int(src.len));
        if (rc < 0) { api.av_free(data); return rc; }
        memcpy(reinterpret_cast<uint8_t *>(packet) + packet_pts, &tag, sizeof tag);
        rc = api.avcodec_send_packet(context, packet);
        api.av_packet_unref(packet);
        return rc;
    }
    int receive() {
        int rc = api.avcodec_receive_frame(context, frame);
        return rc == -EAGAIN ? hungry : rc == end_of_file ? ended : rc;
    }
    template<class T> T field(size_t offset) const {
        T value;
        memcpy(&value, reinterpret_cast<const uint8_t *>(frame) + offset, sizeof value);
        return value;
    }
    bool intact() const { return !(field<int>(version.flags) & corrupt) && !field<int>(version.decode_error_flags); }
    bool write_block(const Sound &track, int16_t *pcm) const {
        int64_t rate = 0;
        return intact() && api.av_opt_get_int(context, "ar", 0, &rate) >= 0 && rate == track.rate &&
            write_sound(field<Picture>(0), track.channels, pcm);
    }
    // The decoder's setup data. FFmpeg copies it into the context itself.
    int configure() const {
        auto *parameters = api.avcodec_parameters_alloc();
        if (!parameters) return failed;
        int rc = api.avcodec_parameters_from_context(parameters, context);
        if (rc >= 0) {
            parameters->extradata = padded(config); // Freed with the parameters.
            parameters->extradata_size = int(config.len);
            rc = parameters->extradata ? api.avcodec_parameters_to_context(context, parameters) : failed;
        }
        api.avcodec_parameters_free(&parameters);
        return rc;
    }
    int open() {
        auto *codec = api.avcodec_find_decoder_by_name(width ? "h264" : "aac");
        // Fedora and openSUSE leave out FFmpeg's own H.264 decoder. Theirs calls
        // Cisco's OpenH264, or a stub of it that fails to open until the person
        // installs the real one.
        const bool cisco = width && !codec;
        if (cisco) codec = api.avcodec_find_decoder_by_name("libopenh264");
        if (!codec) return width ? no_avc : no_aac;
        context = api.avcodec_alloc_context3(codec);
        if (!context || !frame || !packet) return failed;
        // Include aligned frame strides: libavcodec 58 requested 192x90
        // for a 160x90 clip, beyond the coded macroblock width.
        // Without `strict`, a stream that doesn't say how far its pictures are
        // reordered loses the first ones: libavcodec learns it as it goes.
        // A second thread nearly halves a jump, which decodes from a keyframe.
        // More take memory and gain little.
        if (api.av_opt_set_int(context, "threads", width ? 2 : 1, 0) < 0 || api.av_opt_set_int(context, "strict", 1, 0) < 0 ||
            (width && api.av_opt_set_int(context, "max_pixels", int64_t((width+63)&~63) * ((height+15)&~15), 0) < 0)) return failed;
        int rc = configure();
        if (rc) return rc;
        if (host.stopped()) return failed;
        rc = api.avcodec_open2(context, codec, nullptr);
        return rc < 0 && cisco ? no_avc : rc;
    }
};

// The first decoder that opens, for sound where there is no size.
int open(Packet config, uint16_t width, uint16_t height, const Host &host, std::unique_ptr<Decoder> &decoder) {
    int missing = no_library;
    // Another version or folder may have the decoder that one lacks.
    for (auto &version : versions) for (auto &place : places) {
        if (host.stopped()) return failed;
        decoder.reset();
        auto library = std::make_unique<Codec>();
        int rc = library->open(version, place);
        if (rc == no_library) continue;
        if (rc == ok) {
            decoder.reset(new Decoder{std::move(library), version, host, config, width, height});
            rc = decoder->open();
            if (rc != no_avc && rc != no_aac) return rc;
        }
        // A missing decoder says more than a library we had to reject.
        if (rc != failed || missing == no_library) missing = rc;
    }
    return missing;
}

int decode(Decoder &decoder, const Sound &track, int16_t *pcm) {
    size_t blocks = 0;
    for (size_t i = 0; i <= track.count; ++i) {
        if (track.host.stopped()) return failed;
        int rc = decoder.send(i < track.count ? track.packets[i] : Packet{}, 0);
        if (rc != 0) return rc;
        while (!(rc = decoder.receive())) {
            if (track.host.stopped()) return failed;
            if (blocks == track.count || !decoder.write_block(track, pcm + blocks++ * packet_samples * track.channels)) return failed;
        }
        if (rc != (i == track.count ? ended : hungry)) return failed;
    }
    return blocks == track.count ? ok : failed;
}
}

int rho_sound_decode(const Sound *track, int16_t *pcm, OutputError *) {
    std::unique_ptr<Decoder> decoder;
    int rc = open(track->config, 0, 0, track->host, decoder);
    return rc ? rc : decode(*decoder, *track, pcm);
}

int rho_pictures_open(const Pictures *stream, void **handle, OutputError *) {
    std::unique_ptr<Decoder> decoder;
    int rc = open(stream->config, stream->width, stream->height, stream->host, decoder);
    if (!rc) *handle = decoder.release();
    return rc;
}

int rho_pictures_feed(void *handle, Packet packet, size_t place, OutputError *) {
    return static_cast<Decoder *>(handle)->send(packet, int64_t(place));
}

int rho_pictures_next(void *handle, size_t *place, OutputError *) {
    auto &decoder = *static_cast<Decoder *>(handle);
    int rc = decoder.receive();
    if (!rc) *place = size_t(decoder.field<int64_t>(frame_pts));
    return rc;
}

int rho_pictures_copy(void *handle, uint8_t *output, OutputError *) {
    auto &decoder = *static_cast<Decoder *>(handle);
    return decoder.intact() && write_picture(decoder.field<Picture>(0), decoder.width, decoder.height, output) ? ok : failed;
}

int rho_pictures_restart(void *handle, OutputError *) {
    auto &decoder = *static_cast<Decoder *>(handle);
    decoder.api.avcodec_free_context(&decoder.context);
    return decoder.open();
}

void rho_pictures_close(void *handle) { delete static_cast<Decoder *>(handle); }
#else
int rho_sound_decode(const Sound *, int16_t *, OutputError *) { return no_arch; }
int rho_pictures_open(const Pictures *, void **, OutputError *) { return no_arch; }
int rho_pictures_feed(void *, Packet, size_t, OutputError *) { return failed; }
int rho_pictures_next(void *, size_t *, OutputError *) { return failed; }
int rho_pictures_copy(void *, uint8_t *, OutputError *) { return failed; }
int rho_pictures_restart(void *, OutputError *) { return failed; }
void rho_pictures_close(void *) {}
#endif
