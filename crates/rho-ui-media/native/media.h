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
};

enum Status { ok, no_headers, no_library, no_avc, no_aac, no_mf, failed };
extern "C" int rho_media_support();

// All memory is borrowed until return. Output capacities: video.count packed
// NV12 frames at width x height and audio.count * 1024 mono signed samples.
extern "C" int rho_media_decode(uint16_t width, uint16_t height, size_t period, Track video, Track audio,
                                uint8_t *nv12, int16_t *pcm);

// Parameter sets in an AVCDecoderConfigurationRecord with one SPS and PPS.
inline bool parameters(Packet config, Packet &sps, Packet &pps) {
    size_t pos = 6;
    auto read = [&](Packet &out) {
        if (pos + 2 > config.len) return false;
        size_t n = config.data[pos] * 256 + config.data[pos + 1];
        pos += 2;
        if (!n || n > config.len - pos) return false;
        out = {config.data + pos, n};
        pos += n;
        return true;
    };
    return read(sps) && pos < config.len && config.data[pos++] == 1 && read(pps);
}
