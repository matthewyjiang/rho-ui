#pragma once
#include <cstdint>
#include <cstddef>
#include <cstring>

struct Packet {
    const uint8_t *data;
    size_t len;
};
struct Track {
    const Packet *packets;
    size_t count;
    Packet config;
    Packet sps, pps;
};

enum Status { ok, no_headers, no_library, no_avc, no_aac, no_mf, failed };
extern "C" int rho_media_support();

// Size errors at the native boundary must distinguish a truncated timeline
// from an incompatible frame layout, even when both transforms initialize.
struct OutputError {
    size_t requested, received;
    int stream;
};

// All memory is borrowed until return. Output capacities: video.count packed
// NV12 frames at width x height and audio.count * 1024 mono signed samples.
extern "C" int rho_media_decode(uint16_t width, uint16_t height, size_t period, Track video, Track audio,
                                uint8_t *nv12, int16_t *pcm, OutputError *error);
