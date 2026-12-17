#define NOMINMAX
#include <windows.h>
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mftransform.h>
#include <wmcodecdsp.h>
#include <wrl/client.h>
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

// The inbox transform consumes Annex B, not the length-prefixed MP4 NALs.
HRESULT annex_b(Packet src, const Track *config, BYTE *dest, DWORD &written, bool &keyframe) {
    written = 0;
    auto append = [&](Packet nal) {
        memcpy(dest + written, "\0\0\0\1", 4);
        written += 4;
        memcpy(dest + written, nal.data, nal.len);
        written += DWORD(nal.len);
    };
    if (config) {
        append(config->sps);
        append(config->pps);
    }
    for (size_t i = 0; i < src.len;) {
        if (src.len - i < 4) return E_INVALIDARG;
        auto *p = src.data + i;
        size_t n = (size_t(p[0]) << 24) | (size_t(p[1]) << 16) | (size_t(p[2]) << 8) | p[3];
        i += 4;
        if (!n || n > src.len - i) return E_INVALIDARG;
        if ((src.data[i] & 31) == 5) keyframe = true;
        append({src.data + i, n});
        i += n;
    }
    return S_OK;
}

struct Decoder {
    const Platform &api;
    ComPtr<IMFTransform> transform;
    uint8_t *dest;
    size_t capacity;
    size_t used = 0;
    uint16_t width, height;
    OutputError *error;
    HRESULT mismatch(size_t expected, size_t actual) const {
        error->requested = expected;
        error->received = actual;
        return MF_E_INVALID_STREAM_DATA;
    }
    bool video() const { return width != 0; }

    HRESULT configure(Packet config, size_t period) {
        ComPtr<IMFMediaType> type;
        TRY(api.MFCreateMediaType(&type));
        TRY(type->SetGUID(MF_MT_MAJOR_TYPE, video() ? MFMediaType_Video : MFMediaType_Audio));
        if (video()) {
            ComPtr<IMFAttributes> attributes;
            TRY(transform->GetAttributes(&attributes));
            TRY(attributes->SetUINT32(MF_LOW_LATENCY, TRUE));
            TRY(type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_H264));
            TRY(type->SetUINT64(MF_MT_FRAME_RATE, (UINT64(48000)<<32) | period));
            TRY(type->SetUINT64(MF_MT_FRAME_SIZE, (UINT64(width)<<32) | height));
            TRY(type->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive));
        } else {
            TRY(type->SetGUID(MF_MT_SUBTYPE, MFAudioFormat_AAC));
            TRY(type->SetUINT32(MF_MT_AUDIO_NUM_CHANNELS, 1));
            TRY(type->SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE, 16));
            TRY(type->SetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000));
            // HEAACWAVEINFO extension: raw AAC, unspecified profile, then ASC.
            BYTE user[17] = {0,0,0xfe};
            if (config.len > sizeof(user)-12) return E_INVALIDARG;
            memcpy(user + 12, config.data, config.len);
            TRY(type->SetBlob(MF_MT_USER_DATA, user, DWORD(12 + config.len)));
        }
        TRY(transform->SetInputType(0, type.Get(), 0));
        return output_type();
    }

    HRESULT output_type() {
        for (DWORD i = 0;; ++i) {
            ComPtr<IMFMediaType> type;
            TRY(transform->GetOutputAvailableType(0, i, &type));
            GUID subtype;
            TRY(type->GetGUID(MF_MT_SUBTYPE, &subtype));
            if (video()) {
                if (subtype != MFVideoFormat_NV12) continue;
                UINT64 size;
                TRY(type->GetUINT64(MF_MT_FRAME_SIZE, &size));
                if (size != ((UINT64(width)<<32) | height)) return MF_E_INVALIDMEDIATYPE;
            } else {
                if (subtype != MFAudioFormat_PCM || MFGetAttributeUINT32(type.Get(), MF_MT_AUDIO_BITS_PER_SAMPLE, 0) != 16 ||
                    MFGetAttributeUINT32(type.Get(), MF_MT_AUDIO_NUM_CHANNELS, 0) != 1 ||
                    MFGetAttributeUINT32(type.Get(), MF_MT_AUDIO_SAMPLES_PER_SECOND, 0) != 48000) continue;
            }
            TRY(transform->SetOutputType(0, type.Get(), 0));
            if (video()) {
                ComPtr<IMFMediaType> current;
                TRY(transform->GetOutputCurrentType(0, &current));
                error->stride = MFGetAttributeUINT32(current.Get(), MF_MT_DEFAULT_STRIDE, 0);
                if (error->stride && error->stride != width) return mismatch(width, error->stride);
            }
            return S_OK;
        }
    }

    HRESULT feed(Packet packet, const Track *config, LONGLONG time, LONGLONG duration) {
        ComPtr<IMFSample> sample;
        ComPtr<IMFMediaBuffer> buffer;
        TRY(api.MFCreateSample(&sample));
        TRY(api.MFCreateMemoryBuffer(DWORD(packet.len + (config ? 8 + config->sps.len + config->pps.len : 0)), &buffer));
        BYTE *ptr;
        TRY(buffer->Lock(&ptr, nullptr, nullptr));
        DWORD written = DWORD(packet.len);
        HRESULT rc = S_OK;
        bool keyframe = false;
        if (video()) rc = annex_b(packet, config, ptr, written, keyframe);
        else memcpy(ptr, packet.data, written);
        TRY(buffer->Unlock());
        TRY(rc);
        TRY(buffer->SetCurrentLength(written));
        TRY(sample->AddBuffer(buffer.Get()));
        if (keyframe) TRY(sample->SetUINT32(MFSampleExtension_CleanPoint, TRUE));
        if (time == 0) TRY(sample->SetUINT32(MFSampleExtension_Discontinuity, TRUE));
        TRY(sample->SetSampleTime(time));
        TRY(sample->SetSampleDuration(duration));
        return transform->ProcessInput(0, sample.Get(), 0);
    }

    HRESULT pull() {
        MFT_OUTPUT_STREAM_INFO info{};
        TRY(transform->GetOutputStreamInfo(0, &info));
        error->stream_flags = info.dwFlags;
        MFT_OUTPUT_DATA_BUFFER output{};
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
            output.pSample = sample.Get();
        }
        DWORD status;
        HRESULT rc = transform->ProcessOutput(0, 1, &output, &status);
        ComPtr<IMFCollection> events;
        events.Attach(output.pEvents);
        if (!sample) sample.Attach(output.pSample);
        if (FAILED(rc)) return rc;
        // NO_SAMPLE is a per-stream flag, not the end of a synchronous
        // drain. An event-only call consumed output and must be pumped again.
        if ((output.dwStatus & MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE) == MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE) {
            if (!events) return MF_E_INVALID_STREAM_DATA;
            DWORD count;
            TRY(events->GetElementCount(&count));
            if (!count || count > UINT32_MAX - error->events) return MF_E_INVALID_STREAM_DATA;
            error->events += count;
            return S_FALSE;
        }
        if (!sample) return MF_E_INVALID_STREAM_DATA;
        ComPtr<IMFMediaBuffer> buffer;
        TRY(sample->ConvertToContiguousBuffer(&buffer));
        BYTE *data;
        DWORD n;
        TRY(buffer->Lock(&data, nullptr, &n));
        const size_t remaining = capacity - used;
        const size_t limit = video() && n <= remaining ? size_t(width)*height*3/2 : remaining;
        bool valid = n && n <= remaining && (!video() || n == limit);
        if (valid) {
            memcpy(dest + used, data, n);
            used += n;
        }
        TRY(buffer->Unlock());
        return valid ? S_OK : mismatch(limit, n);
    }

    HRESULT decode(Track track, size_t period) {
        TRY(configure(track.config, period));
        TRY(transform->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0));
        TRY(transform->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0));
        auto pts = [period](size_t i) { return LONGLONG(i * period) * 10000000 / 48000; };
        for (size_t i = 0; i <= track.count; ++i) {
            if (i < track.count) {
                auto *config = video() && i == 0 ? &track : nullptr;
                TRY(feed(track.packets[i], config, pts(i), pts(i+1)-pts(i)));
            } else {
                TRY(transform->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0));
                TRY(transform->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0));
            }
            bool changed = false;
            for (;;) {
                HRESULT rc = pull();
                if (rc == MF_E_TRANSFORM_NEED_MORE_INPUT) break;
                if (rc == S_FALSE) continue; // Consumed events, no sample.
                if (rc == MF_E_TRANSFORM_STREAM_CHANGE) {
                    // This single, fixed-format stream can announce its format,
                    // but must then make progress before negotiating again.
                    if (changed) return MF_E_INVALIDMEDIATYPE;
                    changed = true;
                    ++error->changes;
                    TRY(output_type());
                    continue;
                }
                TRY(rc);
                changed = false;
            }
        }
        return used == capacity ? S_OK : mismatch(capacity, used);
    }
};

int decode(const Platform &api, uint16_t w, uint16_t h, size_t period, Track track,
           void *output, OutputError *error) {
    size_t bytes = w ? size_t(w)*h*3/2 : 1024*sizeof(int16_t);
    Decoder decoder{api, {}, static_cast<uint8_t *>(output), bytes*track.count, 0, w, h, error};
    const CLSID &cls = w ? __uuidof(CMSH264DecoderMFT) : __uuidof(CMSAACDecMFT);
    HRESULT rc = CoCreateInstance(cls, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&decoder.transform));
    if (rc == REGDB_E_CLASSNOTREG) return w ? no_avc : no_aac;
    TRY(rc);
    if (!track.count) return ok;
    rc = decoder.decode(track, period);
    if (FAILED(rc) && !error->requested && !error->received) {
        error->requested = decoder.capacity;
        error->received = decoder.used;
    }
    return rc;
}
}

int rho_media_decode(uint16_t w, uint16_t h, size_t period, Track track, void *output, OutputError *error) {
    Platform api;
    if (!api.module) return api.load_failure();
    if (!api.present()) return failed;
    TRY(CoInitializeEx(nullptr, COINIT_MULTITHREADED));
    int rc = api.MFStartup(MF_VERSION, MFSTARTUP_LITE);
    if (SUCCEEDED(rc)) {
        rc = decode(api, w, h, period, track, output, error);
        api.MFShutdown();
    }
    CoUninitialize();
    return rc;
}
