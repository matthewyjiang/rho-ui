#include "audio.h"
#if defined(__x86_64__) && !defined(__ILP32__)
#include <algorithm>
#include <cstdio>
#include <cstring>
#include <unistd.h>
#include "system_linux.h"

// Stable libpulse.so.0 client ABI. No development headers or startup import.
struct Loop; struct Context; struct Stream; struct Operation;
struct SampleSpec { int format; uint32_t rate; uint8_t channels; };
struct Buffer { uint32_t maximum, target, prebuffer, minimum, fragment; };
constexpr int s16le = 3, context_ready = 4, stream_ready = 2;
constexpr int no_autospawn = 1, adjust_latency = 0x2000;
constexpr SampleSpec spec{s16le, 48000, 1};
struct Pulse {
    struct Found : Library {
        bool here = false;
        Found() { for (auto *folder : {debian, lib64, arch}) if ((here = open(folder, "libpulse.so.0"))) break; }
    } lib;
#define API(name, type) std::add_pointer_t<type> name = lib.load<type>("pa_" #name)
    API(mainloop_new, Loop *());
    API(mainloop_free, void(Loop *));
    API(mainloop_get_api, void *(Loop *));
    API(mainloop_iterate, int(Loop *, int, int *));
    API(context_new, Context *(void *, const char *));
    API(context_connect, int(Context *, const char *, int, const void *));
    API(context_get_state, int(const Context *));
    API(context_disconnect, void(Context *));
    API(context_unref, void(Context *));
    API(stream_new, Stream *(Context *, const char *, const SampleSpec *, const void *));
    API(stream_connect_playback, int(Stream *, const char *, const Buffer *, int, const void *, Stream *));
    API(stream_get_state, int(const Stream *));
    API(stream_is_suspended, int(const Stream *));
    API(stream_set_underflow_callback, void(Stream *, void (*)(Stream *, void *), void *));
    API(stream_writable_size, size_t(const Stream *));
    API(stream_write, int(Stream *, const void *, size_t, void (*)(void *), int64_t, int));
    API(stream_update_timing_info, Operation *(Stream *, void (*)(Stream *, int, void *), void *));
    API(stream_get_time, int(Stream *, uint64_t *));
    API(stream_disconnect, int(Stream *));
    API(stream_unref, void(Stream *));
    API(operation_unref, void(Operation *));
#undef API
    bool ready() const {
        return mainloop_new && mainloop_free && mainloop_get_api && mainloop_iterate &&
            context_new && context_connect && context_get_state && context_disconnect && context_unref &&
            stream_new && stream_connect_playback && stream_get_state && stream_is_suspended &&
            stream_set_underflow_callback && stream_writable_size && stream_write &&
            stream_update_timing_info && stream_get_time && stream_disconnect && stream_unref && operation_unref;
    }
};

struct Output {
    Pulse api;
    Loop *loop = nullptr;
    Context *context = nullptr;
    Stream *stream = nullptr;
    uint32_t target = 0;
    bool underflow = false, pending = false, failed = false;
    size_t written = 0, position = 0;

    bool open(size_t ahead) {
        if (!api.ready()) return false;
        // Never follow PULSE_SERVER, search for network servers or spawn one.
        char server[sizeof("unix:/run/user/4294967295/pulse/native")];
        snprintf(server, sizeof server, "unix:/run/user/%u/pulse/native", getuid());
        target = static_cast<uint32_t>(ahead * sizeof(int16_t));
        loop = api.mainloop_new();
        if (loop) context = api.context_new(api.mainloop_get_api(loop), "Rho UI");
        return context && api.context_connect(context, server, no_autospawn, nullptr) == 0;
    }
    bool connect() {
        stream = api.stream_new(context, "Video", &spec, nullptr);
        if (!stream) return false;
        api.stream_set_underflow_callback(stream, [](Stream *, void *data) {
            static_cast<Output *>(data)->underflow = true;
        }, this);
        Buffer buffer{target, target, 1, UINT32_MAX, UINT32_MAX};
        return api.stream_connect_playback(stream, nullptr, &buffer, adjust_latency,
                                            nullptr, nullptr) == 0;
    }
    static void timing(Stream *s, int success, void *data) {
        auto out = static_cast<Output *>(data);
        out->pending = false;
        uint64_t usec;
        if (!success || out->api.stream_get_time(s, &usec) < 0 || usec > UINT64_MAX / 48000) {
            out->failed = true;
            return;
        }
        // get_time already compensates for transport, server and sink latency.
        out->position = usec * 48000 / 1000000;
    }
    ~Output() {
        if (stream) {
            api.stream_unref(stream);
        }
        if (context) {
            api.context_disconnect(context);
            api.context_unref(context);
        }
        if (loop) api.mainloop_free(loop);
    }
};

Output *rho_audio_open(size_t ahead, Latency *) {
    std::unique_ptr<Output> out(new(std::nothrow) Output);
    return out && out->open(ahead) ? out.release() : nullptr;
}

bool rho_audio_step(Output *out, const int16_t *samples, size_t count, bool draining,
                    size_t *accepted, size_t *presented) {
    auto &api = out->api;
    if (api.mainloop_iterate(out->loop, 0, nullptr) < 0 || out->failed) return false;
    int state = api.context_get_state(out->context);
    if (state != context_ready) return state < context_ready;
    if (!out->stream) return out->connect();
    Stream *s = out->stream;
    state = api.stream_get_state(s);
    if (state != stream_ready) return state < stream_ready;
    if (api.stream_is_suspended(s) || (!draining && (out->underflow || out->position > out->written)))
        return false;
    *presented = std::min(out->position, out->written);
    size_t space = api.stream_writable_size(s);
    if (space == SIZE_MAX) return false;
    size_t n = std::min(count, space / sizeof(int16_t));
    if (n) {
        if (api.stream_write(s, samples, n * sizeof(int16_t), nullptr, 0, 0)) return false;
        *accepted = n;
        out->written += n;
    }
    // At an odd sample boundary integer microseconds can round the final
    // clock one frame short. Keep the sink running past that boundary.
    if (draining && space && *presented < out->written) {
        static constexpr int16_t silence[48000 / 60]{};
        size_t bytes = std::min(space, sizeof silence);
        if (api.stream_write(s, silence, bytes, nullptr, 0, 0)) return false;
    }
    if (!out->pending && out->written) {
        auto op = api.stream_update_timing_info(s, Output::timing, out);
        if (!op) return false;
        out->pending = true;
        api.operation_unref(op);
    }
    return true;
}

static bool connecting(int state) { return state < stream_ready; }

bool rho_audio_close(Output *out) {
    // Creating streams have no server channel to disconnect. Closing their
    // context cancels the pending connection instead.
    bool ok = !out->stream || connecting(out->api.stream_get_state(out->stream)) ||
              out->api.stream_disconnect(out->stream) == 0;
    delete out;
    return ok;
}
// Whether a system folder has a libpulse that loads. Connects to nothing.
extern "C" bool rho_audio_library() { return Pulse().lib.here; }
// Exercise the actual library without a context, server or output stream.
extern "C" bool rho_audio_check_pcm() {
    Pulse api;
    auto name = api.lib.load<const char *(int)>("pa_sample_format_to_string");
    if (!name || !name(spec.format) || strcmp(name(spec.format), "s16le")) return false;
    auto valid = api.lib.load<int(const SampleSpec *)>("pa_sample_spec_valid");
    auto duration = api.lib.load<uint64_t(uint64_t, const SampleSpec *)>("pa_bytes_to_usec");
    // PA_STREAM_CREATING has no channel. READY and FAILED are not pending.
    if (!connecting(1) || connecting(2) || connecting(3)) return false;
    return api.ready() && valid && duration && valid(&spec) && duration(12000, &spec) == 125000;
}
#else
extern "C" bool rho_audio_library() { return true; }
Output *rho_audio_open(size_t, Latency *) { return nullptr; }
bool rho_audio_step(Output *, const int16_t *, size_t, bool, size_t *, size_t *) { return false; }
bool rho_audio_close(Output *) { return false; }
#endif
