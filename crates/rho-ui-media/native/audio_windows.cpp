#define NOMINMAX
#include <windows.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <wrl/client.h>
#include <algorithm>
#include "audio.h"
using Microsoft::WRL::ComPtr;

static WAVEFORMATEX pcm() { return {WAVE_FORMAT_PCM, 1, 48000, 96000, 2, 16, 0}; }

static size_t frames(UINT64 ticks, UINT64 frequency) {
    return static_cast<size_t>(ticks * pcm().nSamplesPerSec / frequency);
}

static bool continuous(size_t written, size_t position, UINT32 padding, bool draining) {
    if (padding > written) return false;
    if (draining && !padding) return true;
    if (written && !padding) return false;
    return position <= written - padding;
}

// Immediately after ReleaseBuffer there must still be frames from the
// previous packet ahead of the refill. Otherwise a scheduling gap may have
// let the endpoint run through silence between the two submissions.
static bool overlapped(UINT32 queued, UINT32 refill) { return queued > refill; }

struct Output {
    struct Apartment {
        HRESULT result = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        ~Apartment() { if (SUCCEEDED(result)) CoUninitialize(); }
    } apartment;
    ComPtr<IAudioClient> client;
    ComPtr<IAudioRenderClient> render;
    ComPtr<IAudioClock> clock;
    UINT32 capacity = 0;
    UINT64 frequency = 0;
    size_t written = 0, position = 0;

    bool open(size_t ahead) {
        ComPtr<IMMDeviceEnumerator> devices;
        ComPtr<IMMDevice> device;
        auto format = pcm();
        return SUCCEEDED(apartment.result) &&
            SUCCEEDED(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_INPROC_SERVER,
                                       IID_PPV_ARGS(&devices))) &&
            SUCCEEDED(devices->GetDefaultAudioEndpoint(eRender, eMultimedia, &device)) &&
            SUCCEEDED(device->Activate(__uuidof(IAudioClient), CLSCTX_INPROC_SERVER, nullptr,
                                        reinterpret_cast<void **>(client.GetAddressOf()))) &&
            SUCCEEDED(client->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                                          ahead * 10000000 / 48000, 0, &format, nullptr)) &&
            SUCCEEDED(client->GetBufferSize(&capacity)) && capacity &&
            SUCCEEDED(client->GetService(IID_PPV_ARGS(&render))) &&
            SUCCEEDED(client->GetService(IID_PPV_ARGS(&clock))) &&
            SUCCEEDED(clock->GetFrequency(&frequency)) && frequency;
    }

};

Output *rho_audio_open(size_t ahead, Latency *) {
    std::unique_ptr<Output> out(new(std::nothrow) Output);
    return out && out->open(ahead) ? out.release() : nullptr;
}

bool rho_audio_step(Output *out, const int16_t *samples, size_t count, bool draining,
                    size_t *accepted, size_t *presented) {
    size_t now = out->position;
    if (out->written) {
        UINT64 ticks;
        HRESULT hr = out->clock->GetPosition(&ticks, nullptr);
        if (FAILED(hr)) return false;
        if (hr == S_OK) {
            if (ticks > UINT64_MAX / 48000) return false;
            now = frames(ticks, out->frequency);
        }
    }
    // Read padding *after* the clock. A clock running through starvation
    // must not retire samples that are still in the endpoint buffer.
    UINT32 padding;
    if (FAILED(out->client->GetCurrentPadding(&padding)) || padding > out->capacity) return false;
    if (!continuous(out->written, now, padding, draining)) return false;
    out->position = std::min(now, out->written);
    *presented = out->position;
    UINT32 frames = static_cast<UINT32>(std::min<size_t>(count, out->capacity - padding));
    if (frames) {
        BYTE *buffer;
        if (FAILED(out->render->GetBuffer(frames, &buffer))) return false;
        memcpy(buffer, samples, frames * sizeof(int16_t));
        if (FAILED(out->render->ReleaseBuffer(frames, 0))) return false;
        if (!out->written) {
            if (FAILED(out->client->Start())) return false;
        } else {
            if (FAILED(out->client->GetCurrentPadding(&padding)) ||
                !overlapped(padding, frames)) return false;
        }
        *accepted = frames;
        out->written += frames;
    }
    return true;
}

bool rho_audio_close(Output *out) {
    bool ok = !out->written || (SUCCEEDED(out->client->Stop()) && SUCCEEDED(out->client->Reset()));
    delete out;
    return ok;
}

// WASAPI positions are device units, not frame counts or QPC timestamps.
extern "C" bool rho_audio_check_pcm() {
    auto format = pcm();
    if (format.wFormatTag != WAVE_FORMAT_PCM || format.nChannels != 1 ||
        format.wBitsPerSample != 16 || format.nBlockAlign != 2 || format.nSamplesPerSec != 48000)
        return false;
    LARGE_INTEGER hz;
    if (!QueryPerformanceFrequency(&hz)) return false;
    auto rate = static_cast<UINT64>(hz.QuadPart);
    if (!continuous(6000, 5800, 100, false) || overlapped(100, 100) ||
        !overlapped(200, 100)) return false;
    if (continuous(6000, 6100, 100, true) || !continuous(6000, 6100, 0, true)) return false;
    return frames(rate, rate) * sizeof(int16_t) == pcm().nAvgBytesPerSec &&
           frames(1249999, 10000000) == 5999 && frames(1250000, 10000000) == 6000;
}
