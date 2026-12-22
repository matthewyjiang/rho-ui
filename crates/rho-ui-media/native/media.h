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
    const void *context;
    bool (*cancelled)(const void *);
    void (*entered)(const void *, const char *);
    bool stopped() const { return cancelled(context); }
    // Say which call comes next, in case it never returns. Static ASCII only.
    void enter(const char *step) const { entered(context, step); }
};

enum Status { ok, no_arch, no_library, no_avc, no_aac, no_mf, failed };

// Size errors at the native boundary must distinguish a truncated timeline
// from an incompatible frame layout, even when both transforms initialize.
struct OutputError {
    size_t requested, received;
    uint32_t stride, stream_flags, changes, events;
    uint32_t minimum_input, local;
    size_t accepted;
    const char *stage; // Static ASCII literal, never media-derived.
};

// All memory, including cancellation state, is borrowed until return.
// Width zero selects audio (1024 signed samples per
// packet); otherwise each packet yields one packed width x height NV12 frame.
extern "C" int rho_media_decode(uint16_t width, uint16_t height, size_t period,
                                Track track, void *output, OutputError *error);
