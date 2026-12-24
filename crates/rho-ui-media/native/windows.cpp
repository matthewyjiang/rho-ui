#define NOMINMAX
#include <windows.h>
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mftransform.h>
#include <wmcodecdsp.h>
#include <wrl/client.h>
#include <memory>
#include "media.h"
using Microsoft::WRL::ComPtr;

namespace {
// Do not import MF at startup: Windows N may have no media platform at all.
struct Platform {
    HMODULE module = LoadLibraryExW(L"mfplat.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    DWORD load_error = module ? ERROR_SUCCESS : GetLastError();
    int load_failure() const {
        // ERROR_MOD_NOT_FOUND can refer to a dependency of a present DLL.
        if (load_error == ERROR_MOD_NOT_FOUND) {
            WCHAR path[MAX_PATH];
            constexpr WCHAR suffix[] = L"\\mfplat.dll";
            UINT len = GetSystemDirectoryW(path, MAX_PATH);
            if (len && len <= MAX_PATH - ARRAYSIZE(suffix)) {
                memcpy(path + len, suffix, sizeof suffix);
                if (GetFileAttributesW(path) == INVALID_FILE_ATTRIBUTES && GetLastError() == ERROR_FILE_NOT_FOUND)
                    return no_mf;
            }
        }
        return load_error ? HRESULT_FROM_WIN32(load_error) : E_FAIL;
    }
#define API(name) decltype(&::name) name = module ? reinterpret_cast<decltype(&::name)>(GetProcAddress(module, #name)) : nullptr
    API(MFStartup);
    API(MFShutdown);
    API(MFCreateMediaType);
    API(MFCreateSample);
    API(MFCreateMemoryBuffer);
    API(MFCreateAlignedMemoryBuffer);
#undef API
    ~Platform() { if (module) FreeLibrary(module); }
    bool present() const { return MFStartup && MFShutdown && MFCreateMediaType && MFCreateSample && MFCreateMemoryBuffer && MFCreateAlignedMemoryBuffer; }
};

#define TRY(expr) do { HRESULT result_ = (expr); if (FAILED(result_)) return result_; } while (0)

// COM and Media Foundation, for the thread that starts them.
struct Runtime {
    const Host &host;
    const Platform &api;
    bool com = false, started = false;
    int start() {
        if (!api.module) return api.load_failure();
        if (!api.present()) return failed;
        host.enter("CoInitializeEx");
        TRY(CoInitializeEx(nullptr, COINIT_MULTITHREADED));
        com = true;
        host.enter("MFStartup");
        if (host.stopped()) return E_ABORT;
        TRY(api.MFStartup(MF_VERSION, MFSTARTUP_LITE));
        started = true;
        return ok;
    }
    ~Runtime() {
        if (started) {
            host.enter("MFShutdown");
            api.MFShutdown();
        }
        if (com) {
            host.enter("CoUninitialize");
            CoUninitialize();
        }
        host.enter("unload mfplat.dll");
    }
};

// The inbox transform consumes Annex B, not the length-prefixed MP4 NALs.
bool annex_b(Packet src, const Pictures &stream, bool first, BYTE *dest, DWORD &written, bool &keyframe) {
    written = 0;
    auto append = [&](Packet nal) {
        memcpy(dest + written, "\0\0\0\1", 4);
        written += 4;
        memcpy(dest + written, nal.data, nal.len);
        // The inbox MFT drains High profile Level 1b (level_idc 9) without
        // a picture. Signal the enclosing Level 1.1 on the copied SPS only.
        if (nal.len >= 4 && (nal.data[0] & 31) == 7 && nal.data[1] == 100 && nal.data[3] == 9)
            dest[written + 3] = 11;
        written += DWORD(nal.len);
    };
    size_t start = 0;
    for (size_t i = 0; src.len - i >= 4;) {
        if (stream.host.stopped()) return false;
        auto *p = src.data + i;
        size_t n = (size_t(p[0]) << 24) | (size_t(p[1]) << 16) | (size_t(p[2]) << 8) | p[3];
        i += 4;
        if (!n || n > src.len - i) return false;
        int kind = src.data[i] & 31;
        if (kind == 5) keyframe = true;
        // An access-unit delimiter, if present, must precede parameter sets.
        if (kind == 9 && i == 4) start = n + 4;
        append({src.data + i, n});
        i += n;
    }
    if (keyframe || first) {
        const DWORD nals = written, extra = DWORD(8 + stream.sps.len + stream.pps.len);
        memmove(dest + start + extra, dest + start, nals - start);
        written = DWORD(start);
        append(stream.sps);
        append(stream.pps);
        written = nals + extra;
    }
    return true;
}

// Both planes use the same pitch. UV starts after all coded Y rows, not
// just the visible ones. The aperture origin is in luma pixels.
struct Nv12 {
    size_t stride, rows, left, top;

    size_t bytes() const { return stride * (rows + rows / 2); }

    void copy(BYTE *dest, const BYTE *src, size_t width, size_t height) const {
        if (stride == width && rows == height) {
            memcpy(dest, src, bytes());
            return;
        }
        const BYTE *y = src + top * stride + left;
        const BYTE *uv = src + (rows + top / 2) * stride + left;
        for (size_t i = 0; i < height; ++i)
            memcpy(dest + i * width, y + i * stride, width);
        for (size_t i = 0; i < height / 2; ++i)
            memcpy(dest + (height + i) * width, uv + i * stride, width);
    }
};

// The time a picture is fed with says its place, not when it is shown: each
// has its own, and they rise evenly as at 30 a second. It comes back with the
// picture, also from clips of 10 pictures and ones without reorder limits.
constexpr LONGLONG period = 10000000 / 30;

struct Decoder {
    const Pictures stream; // Empty for sound.
    const Sound *const track; // Null for pictures.
    OutputError *error; // The current call's.
    const Host host = track ? track->host : stream.host;
    Platform api{};
    Runtime runtime{host, api};
    ComPtr<IMFTransform> transform{};
    ComPtr<IMFSample> output{}; // The last one decoded.
    Nv12 layout{};
    bool as_stored = false; // The sound comes at the file's rate and channels.
    bool begun = false, draining = false;
    // Names the step for an error and for a call that doesn't return.
    void enter(const char *stage) const {
        error->stage = stage;
        host.enter(stage);
    }
    HRESULT reject(const char *stage) const {
        error->stage = stage;
        error->local = 1;
        return E_FAIL;
    }
    HRESULT mismatch(size_t expected, size_t actual) const {
        error->requested = expected;
        error->received = actual;
        return reject(error->stage);
    }
    bool video() const { return !track; }
    ~Decoder() { host.enter("transform release"); }

    HRESULT configure(Packet config) {
        ComPtr<IMFMediaType> type;
        TRY(api.MFCreateMediaType(&type));
        TRY(type->SetGUID(MF_MT_MAJOR_TYPE, video() ? MFMediaType_Video : MFMediaType_Audio));
        if (video()) {
            TRY(type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_H264));
            TRY(type->SetUINT64(MF_MT_FRAME_RATE, (UINT64(30)<<32) | 1));
            TRY(type->SetUINT64(MF_MT_FRAME_SIZE, (UINT64(stream.width)<<32) | stream.height));
            TRY(type->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive));
        } else {
            TRY(type->SetGUID(MF_MT_SUBTYPE, MFAudioFormat_AAC));
            TRY(type->SetUINT32(MF_MT_AUDIO_NUM_CHANNELS, track->channels));
            TRY(type->SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE, 16));
            TRY(type->SetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, track->rate));
            // HEAACWAVEINFO extension: raw AAC, unspecified profile, then ASC.
            BYTE user[17] = {0,0,0xfe};
            if (config.len > sizeof(user)-12) return reject("AAC configuration");
            memcpy(user + 12, config.data, config.len);
            TRY(type->SetBlob(MF_MT_USER_DATA, user, DWORD(12 + config.len)));
        }
        if (host.stopped()) return E_ABORT;
        host.enter("SetInputType");
        TRY(transform->SetInputType(0, type.Get(), 0));
        host.enter("output type");
        return output_type();
    }

    HRESULT video_layout(IMFMediaType *type) {
        error->stride = 0;
        enter("frame dimensions");
        UINT64 size;
        TRY(type->GetUINT64(MF_MT_FRAME_SIZE, &size));
        const UINT32 columns = UINT32(size >> 32), rows = UINT32(size);
        if ((columns | rows) & 1) return reject("frame dimensions");

        MFVideoArea area{};
        auto aperture = [&](const GUID &key) {
            UINT32 n;
            HRESULT rc = type->GetBlob(key, reinterpret_cast<BYTE *>(&area), sizeof area, &n);
            return SUCCEEDED(rc) && n != sizeof area ? E_INVALIDARG : rc;
        };
        HRESULT rc = aperture(MF_MT_MINIMUM_DISPLAY_APERTURE);
        if (rc == MF_E_ATTRIBUTENOTFOUND) rc = aperture(MF_MT_GEOMETRIC_APERTURE);
        if (rc == MF_E_ATTRIBUTENOTFOUND) {
            if (columns != stream.width || rows != stream.height) return reject("frame dimensions");
        } else {
            TRY(rc);
            if (area.Area.cx != stream.width || area.Area.cy != stream.height) return reject("frame dimensions");
        }
        const auto x = area.OffsetX, y = area.OffsetY;
        if (x.fract || y.fract || x.value < 0 || y.value < 0 || ((x.value | y.value) & 1) ||
            UINT32(x.value) + stream.width > columns || UINT32(y.value) + stream.height > rows)
            return reject("frame aperture");

        enter("frame stride");
        UINT32 stride;
        rc = type->GetUINT32(MF_MT_DEFAULT_STRIDE, &stride);
        if (rc == MF_E_ATTRIBUTENOTFOUND) {
            stride = columns;
        } else {
            TRY(rc);
            error->stride = stride;
        }
        // Stride is a signed pitch; NV12 is top-down. A locked buffer's
        // length is a DWORD, including the half-height plane.
        if (stride < columns || stride > INT32_MAX ||
            UINT64(stride) * (UINT64(rows) + rows / 2) > UINT32_MAX)
            return reject("frame stride");
        layout = {stride, rows, size_t(x.value), size_t(y.value)};
        return S_OK;
    }

    HRESULT output_type() {
        for (DWORD i = 0;; ++i) {
            ComPtr<IMFMediaType> type;
            if (host.stopped()) return E_ABORT;
            TRY(transform->GetOutputAvailableType(0, i, &type));
            GUID subtype;
            TRY(type->GetGUID(MF_MT_SUBTYPE, &subtype));
            if (video()) {
                if (subtype != MFVideoFormat_NV12) continue;
            } else {
                if (subtype != MFAudioFormat_PCM || MFGetAttributeUINT32(type.Get(), MF_MT_AUDIO_BITS_PER_SAMPLE, 0) != 16) continue;
                // At 24 kHz and below it first offers stereo at twice the
                // rate, in case the packets turn out to be HE-AAC. Before the
                // first samples it then changes to what they are.
                as_stored = MFGetAttributeUINT32(type.Get(), MF_MT_AUDIO_NUM_CHANNELS, 0) == track->channels &&
                    MFGetAttributeUINT32(type.Get(), MF_MT_AUDIO_SAMPLES_PER_SECOND, 0) == track->rate;
            }
            if (host.stopped()) return E_ABORT;
            host.enter("SetOutputType");
            TRY(transform->SetOutputType(0, type.Get(), 0));
            if (video()) {
                ComPtr<IMFMediaType> current;
                if (host.stopped()) return E_ABORT;
                TRY(transform->GetOutputCurrentType(0, &current));
                return video_layout(current.Get());
            }
            return S_OK;
        }
    }

    HRESULT feed(Packet packet, LONGLONG time, LONGLONG duration) {
        if (host.stopped()) return E_ABORT;
        if (!packet.data) {
            draining = true;
            enter("end of stream");
            TRY(transform->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0));
            if (host.stopped()) return E_ABORT;
            enter("drain");
            TRY(transform->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0));
            return S_OK;
        }
        enter("input buffer");
        MFT_INPUT_STREAM_INFO info{};
        TRY(transform->GetInputStreamInfo(0, &info));
        error->minimum_input = info.cbSize;
        size_t capacity = packet.len + (video() ? 8 + stream.sps.len + stream.pps.len : 0);
        if (capacity > UINT32_MAX) return mismatch(UINT32_MAX, capacity);
        DWORD size = capacity < info.cbSize ? info.cbSize : DWORD(capacity);
        ComPtr<IMFSample> sample;
        ComPtr<IMFMediaBuffer> buffer;
        TRY(api.MFCreateSample(&sample));
        TRY(api.MFCreateAlignedMemoryBuffer(size, info.cbAlignment ? info.cbAlignment - 1 : 0, &buffer));
        BYTE *ptr;
        TRY(buffer->Lock(&ptr, nullptr, nullptr));
        DWORD written = DWORD(packet.len);
        bool keyframe = false;
        bool valid = !video() || annex_b(packet, stream, !begun, ptr, written, keyframe);
        if (!video()) memcpy(ptr, packet.data, written);
        TRY(buffer->Unlock());
        if (!valid) return reject("Annex B conversion");
        TRY(buffer->SetCurrentLength(written));
        TRY(sample->AddBuffer(buffer.Get()));
        if (keyframe) TRY(sample->SetUINT32(MFSampleExtension_CleanPoint, TRUE));
        if (!begun) TRY(sample->SetUINT32(MFSampleExtension_Discontinuity, TRUE));
        TRY(sample->SetSampleTime(time));
        TRY(sample->SetSampleDuration(duration));
        if (host.stopped()) return E_ABORT;
        enter("ProcessInput");
        TRY(transform->ProcessInput(0, sample.Get(), 0));
        begun = true;
        ++error->accepted;
        return S_OK;
    }

    HRESULT pull() {
        enter("output buffer");
        MFT_OUTPUT_STREAM_INFO info{};
        TRY(transform->GetOutputStreamInfo(0, &info));
        error->stream_flags = info.dwFlags;
        MFT_OUTPUT_DATA_BUFFER slot{};
        ComPtr<IMFSample> sample;
        if (!(info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES)) {
            ComPtr<IMFMediaBuffer> buffer;
            TRY(api.MFCreateSample(&sample));
            if (info.cbAlignment) {
                TRY(api.MFCreateAlignedMemoryBuffer(info.cbSize, info.cbAlignment - 1, &buffer));
            } else {
                TRY(api.MFCreateMemoryBuffer(info.cbSize, &buffer));
            }
            TRY(sample->AddBuffer(buffer.Get()));
            slot.pSample = sample.Get();
        }
        DWORD status;
        enter(draining ? "ProcessOutput (drain)" : "ProcessOutput");
        if (host.stopped()) return E_ABORT;
        HRESULT rc = transform->ProcessOutput(0, 1, &slot, &status);
        ComPtr<IMFCollection> events;
        events.Attach(slot.pEvents);
        if (!sample) sample.Attach(slot.pSample);
        if (FAILED(rc)) return rc;
        // NO_SAMPLE is a per-stream flag, not the end of a synchronous
        // drain. An event-only call consumed output and must be pumped again.
        if ((slot.dwStatus & MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE) == MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE) {
            if (!events) return reject("no sample or events");
            DWORD count;
            TRY(events->GetElementCount(&count));
            if (!count || count > UINT32_MAX - error->events) return reject("invalid event count");
            error->events += count;
            return S_FALSE;
        }
        if (!sample) return reject("missing sample");
        output = sample;
        return S_OK;
    }

    // The next `output`, or whether the transform needs input or has ended.
    int next() {
        for (bool changed = false;;) {
            if (host.stopped()) return E_ABORT;
            HRESULT rc = pull();
            if (rc == MF_E_TRANSFORM_NEED_MORE_INPUT) return draining ? ended : hungry;
            if (rc == S_FALSE) continue; // Consumed events, no sample.
            if (rc != MF_E_TRANSFORM_STREAM_CHANGE) return rc;
            // This single, fixed-format stream can announce its format,
            // but must then make progress before negotiating again.
            if (changed) return reject("repeated format change");
            enter("format change");
            changed = true;
            ++error->changes;
            if (host.stopped()) return E_ABORT;
            TRY(output_type());
        }
    }

    // Gives `write` the bytes of `output`.
    template<class Write> HRESULT read(Write write) {
        enter("output sample");
        ComPtr<IMFMediaBuffer> buffer;
        TRY(output->ConvertToContiguousBuffer(&buffer));
        BYTE *data;
        DWORD n;
        TRY(buffer->Lock(&data, nullptr, &n));
        HRESULT rc = write(data, n);
        TRY(buffer->Unlock());
        return rc;
    }

    int open() {
        int unready = runtime.start();
        if (unready) return unready;
        host.enter("CoCreateInstance");
        if (host.stopped()) return E_ABORT;
        const CLSID &cls = video() ? __uuidof(CMSH264DecoderMFT) : __uuidof(CMSAACDecMFT);
        HRESULT rc = CoCreateInstance(cls, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&transform));
        if (rc == REGDB_E_CLASSNOTREG) return video() ? no_avc : no_aac;
        TRY(rc);
        enter("configure");
        if (host.stopped()) return E_ABORT;
        TRY(configure(video() ? stream.config : track->config));
        enter("begin streaming");
        if (host.stopped()) return E_ABORT;
        TRY(transform->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0));
        enter("start of stream");
        if (host.stopped()) return E_ABORT;
        TRY(transform->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0));
        return ok;
    }

    // All the sound. `used` counts the bytes that came.
    int sound(BYTE *dest, size_t capacity, size_t &used) {
        auto block = [this](size_t i) { return LONGLONG(i * packet_samples) * 10000000 / track->rate; };
        for (size_t i = 0; i <= track->count; ++i) {
            TRY(feed(i < track->count ? track->packets[i] : Packet{}, block(i), block(i+1)-block(i)));
            int rc;
            while (!(rc = next())) {
                TRY(read([&](const BYTE *data, DWORD n) -> HRESULT {
                    const size_t remaining = capacity - used;
                    if (!as_stored) return reject("sound format");
                    if (!n || n > remaining) return mismatch(remaining, n);
                    memcpy(dest + used, data, n);
                    used += n;
                    return S_OK;
                }));
            }
            TRY(rc);
        }
        error->stage = "incomplete after drain";
        return used == capacity ? S_OK : mismatch(capacity, used);
    }
};

Decoder &use(void *handle, OutputError *error) {
    auto &decoder = *static_cast<Decoder *>(handle);
    decoder.error = error;
    return decoder;
}
}

int rho_sound_decode(const Sound *track, int16_t *pcm, OutputError *error) {
    track->host.enter("load mfplat.dll");
    Decoder decoder{{}, track, error};
    const size_t capacity = track->count * packet_samples * track->channels * sizeof(int16_t);
    size_t used = 0;
    int rc = decoder.open();
    if (!rc) rc = decoder.sound(reinterpret_cast<BYTE *>(pcm), capacity, used);
    if (rc < 0 && !error->requested && !error->received) {
        error->requested = capacity;
        error->received = used;
    }
    return rc;
}

int rho_pictures_open(const Pictures *stream, void **handle, OutputError *error) {
    stream->host.enter("load mfplat.dll");
    std::unique_ptr<Decoder> decoder(new Decoder{*stream, nullptr, error});
    int rc = decoder->open();
    if (!rc) *handle = decoder.release();
    return rc;
}

int rho_pictures_feed(void *handle, Packet packet, size_t place, OutputError *error) {
    return use(handle, error).feed(packet, LONGLONG(place) * period, period);
}

int rho_pictures_next(void *handle, size_t *place, OutputError *error) {
    auto &decoder = use(handle, error);
    int rc = decoder.next();
    if (rc) return rc;
    LONGLONG time;
    TRY(decoder.output->GetSampleTime(&time));
    if (time < 0 || time % period) return decoder.reject("picture time");
    *place = size_t(time / period);
    return ok;
}

int rho_pictures_copy(void *handle, uint8_t *frame, OutputError *error) {
    auto &decoder = use(handle, error);
    return decoder.read([&](const BYTE *data, DWORD n) -> HRESULT {
        const auto &layout = decoder.layout;
        if (n != layout.bytes()) return decoder.mismatch(layout.bytes(), n);
        layout.copy(frame, data, decoder.stream.width, decoder.stream.height);
        return S_OK;
    });
}

int rho_pictures_restart(void *handle, OutputError *error) {
    auto &decoder = use(handle, error);
    decoder.begun = decoder.draining = false;
    decoder.output.Reset();
    decoder.enter("flush");
    TRY(decoder.transform->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0));
    decoder.enter("start of stream");
    TRY(decoder.transform->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0));
    return ok;
}

void rho_pictures_close(void *handle) { delete static_cast<Decoder *>(handle); }
