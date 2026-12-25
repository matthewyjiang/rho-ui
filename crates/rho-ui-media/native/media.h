#pragma once
#include <cstdint>
#include <cstddef>
#include <cstring>

struct Packet {
    const uint8_t *data;
    size_t len;
};

// The Rust caller. It outlives the sound call and the picture decoder.
struct Host {
    const void *context;
    bool (*cancelled)(const void *);
    void (*entered)(const void *, const char *);
    bool stopped() const { return cancelled(context); }
    // Say which call comes next, in case it never returns. Static ASCII only.
    void enter(const char *step) const { entered(context, step); }
};

struct Sound {
    const Packet *packets;
    size_t count;
    Packet config;
    uint32_t rate, channels; // The file's own, which the output keeps.
    Host host;
};

struct Pictures {
    uint16_t width, height;
    Packet config; // The file's avcC record, of which `sps` and `pps` are parts.
    Packet sps, pps;
    bool full_range; // Of the stored values. VideoToolbox must be asked to keep it.
    Host host;
};

constexpr size_t packet_samples = 1024; // Of each channel, in AAC-LC.

// Any other value is the system's own error.
enum Status { ok, no_arch, no_library, no_avc, no_aac, no_mf, failed, hungry, ended };

// Size errors at the native boundary must distinguish a truncated timeline
// from an incompatible frame layout, even when both transforms initialize.
struct OutputError {
    size_t requested, received;
    uint32_t stride, stream_flags, changes, events;
    uint32_t minimum_input, local;
    size_t accepted;
    const char *stage; // Static ASCII literal, never media-derived.
};

extern "C" {
// The whole track: each packet yields `packet_samples` signed 16-bit samples
// of each channel, interleaved. All memory is borrowed until return.
int rho_sound_decode(const Sound *track, int16_t *pcm, OutputError *error);

// A picture decoder, for the thread that opens it alone. It borrows the
// stream's packets and host until it is closed, and `error`, which gathers
// what it did, during each call.
int rho_pictures_open(const Pictures *stream, void **decoder, OutputError *error);
// Only once `next` is hungry. A packet's `place` comes back with its picture,
// in whatever order the decoder returns them. No data means the end.
int rho_pictures_feed(void *decoder, Packet packet, size_t place, OutputError *error);
// `ok` for the next picture that is ready, `hungry`, or `ended` after the end.
int rho_pictures_next(void *decoder, size_t *place, OutputError *error);
// The picture that `next` just gave, as packed width x height NV12.
int rho_pictures_copy(void *decoder, uint8_t *frame, OutputError *error);
// Forgets every packet and picture. A keyframe comes next.
int rho_pictures_restart(void *decoder, OutputError *error);
void rho_pictures_close(void *decoder);
}
