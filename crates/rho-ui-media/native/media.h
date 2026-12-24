#pragma once
#include <algorithm>
#include <cstdint>
#include <cstddef>
#include <cstring>
#include <vector>

struct Packet {
    const uint8_t *data;
    size_t len;
};
struct Track {
    const Packet *packets;
    size_t count;
    // Video only. A picture's place in the order of all pictures' times, by
    // packet. It goes through the decoder with the packet and comes back with
    // the picture, whatever order that decoder returns them in.
    const size_t *places;
    // By place: the output frame that picture fills, or `hidden`.
    const size_t *slots;
    size_t shown; // Output frames.
    Packet config;
    Packet sps, pps;
    // Sound only: the file's own, which the output keeps.
    uint32_t rate, channels;
    const void *context;
    bool (*cancelled)(const void *);
    void (*entered)(const void *, const char *);
    bool stopped() const { return cancelled(context); }
    // Say which call comes next, in case it never returns. Static ASCII only.
    void enter(const char *step) const { entered(context, step); }
};

constexpr size_t packet_samples = 1024; // Of each channel, in AAC-LC.
constexpr size_t hidden = SIZE_MAX; // Decoded only because others need it.

// Finds the output frame for each decoded picture. Every shown picture must
// come back exactly once. A hidden one may be missing: a file cut before a
// keyframe can start with pictures that need others it no longer has.
class Frames {
    const Track &track;
    uint8_t *const output;
    const size_t bytes;
    std::vector<bool> waiting;
    size_t left;
public:
    Frames(const Track &t, void *out, size_t size)
        : track(t), output(static_cast<uint8_t *>(out)), bytes(size), waiting(t.shown, true), left(t.shown) {}
    enum Result { show, skip, wrong };
    Result take(size_t place, uint8_t *&frame) {
        const size_t *end = track.places + track.count;
        if (std::find(track.places, end, place) == end) return wrong; // Never fed.
        const size_t slot = track.slots[place];
        if (slot == hidden) return skip;
        if (!waiting[slot]) return wrong;
        waiting[slot] = false;
        --left;
        frame = output + slot * bytes;
        return show;
    }
    size_t missing() const { return left; }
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
// Width zero selects audio: each packet yields `packet_samples` signed 16-bit
// samples of each channel, interleaved. Otherwise each shown picture yields
// one packed width x height NV12 frame.
extern "C" int rho_media_decode(uint16_t width, uint16_t height, Track track,
                                void *output, OutputError *error);
