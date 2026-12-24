#pragma once
#include <cstddef>
#include <cstdint>

// What this crate reads and writes of FFmpeg's structs without its headers, on
// x86-64 SysV. Only FFmpeg allocates them, so these are prefixes, not sizes.
// Prefer an exported function to a field here: a wrong offset corrupts memory.
namespace ffmpeg {
struct AVCodec;
struct AVPacket;
struct AVFrame;
struct AVDictionary;
struct AVCodecContext;

// AVCodecParameters (libavcodec/codec_par.h), the same in every version below.
struct Parameters {
    int codec_type, codec_id;
    uint32_t codec_tag;
    uint8_t *extradata;
    int extradata_size;
};

// AVFrame (libavutil/frame.h), as far as it is the same in every version below.
struct Picture {
    uint8_t *data[8];
    int linesize[8];
    uint8_t **extended_data;
    int width, height, nb_samples, format;
};

// Where AVPacket (libavcodec/packet.h) and AVFrame have the time that a
// decoder takes over from one to the other, in every version below.
constexpr size_t packet_pts = 8, frame_pts = 136;

// The later AVFrame fields have no accessor, and move between major versions.
struct Version {
    unsigned codec, util; // Major versions, as in the libraries' file names.
    size_t flags, decode_error_flags;
};
// FFmpeg 9 to 4, newest first. A major version keeps its offsets. Before
// adding one, compare every field here with offsetof in its own headers and
// decode the test clips with its real libraries. Then name it in the guide's
// attachments.md and in the app's message for a missing FFmpeg. CI decodes
// with 6 (ci.yml), 7 and 9 (media.yml) alone.
constexpr Version versions[] = {
    {63, 61, 276, 320},
    {62, 60, 276, 320},
    {61, 59, 292, 344},
    {60, 58, 316, 376},
    {59, 57, 316, 376},
    {58, 56, 380, 440},
};

// libavcodec/{avcodec,defs}.h, libavutil/{frame,pixfmt,samplefmt,error}.h
constexpr int padding = 64, corrupt = 1, yuv420p = 0, fltp = 8;
constexpr int yuvj420p = 12; // The same layout with full-range values, as phones record.
constexpr int end_of_file = -('E' | 'O' << 8 | 'F' << 16 | ' ' << 24);
}
