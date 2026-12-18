#pragma once
#include <cstddef>
#include <cstdint>

// x86-64 SysV public ABI prefixes, not allocation sizes. FFmpeg n4.4.2
// (avcodec 58 / avutil 56) and n6.1.1 (60 / 58), libavcodec/avcodec.h,
// libavutil/frame.h and channel_layout.h. Keep the deprecated fields enabled
// by each release's libavutil/version.h. Only the libraries allocate objects.
namespace ffmpeg {
struct AVCodec;
struct AVPacket;
struct AVFrame;
struct AVDictionary;
struct AVCodecContext;
struct ContextPrefix {
    const void *av_class;
    int log_level_offset, codec_type;
    const AVCodec *codec;
    int codec_id;
    unsigned codec_tag;
    void *priv_data, *internal, *opaque;
    int64_t bit_rate;
    int bit_rate_tolerance, global_quality, compression_level, flags, flags2;
    uint8_t *extradata;
    int extradata_size;
};

struct Timing56 {
    int64_t pkt_pts, pkt_dts;
    int coded_picture_number, display_picture_number, quality;
    void *opaque;
    uint64_t error[8];
};
struct Timing58 {
    int64_t pkt_dts;
    int time_base[2];
    int coded_picture_number, display_picture_number, quality;
    void *opaque;
};

template<class Timing> struct FramePrefix {
    uint8_t *data[8];
    int linesize[8];
    uint8_t **extended_data;
    int width, height, nb_samples, format, key_frame, pict_type, sample_aspect_ratio[2];
    int64_t pts;
    Timing timing;
    int repeat_pict, interlaced_frame, top_field_first, palette_has_changed;
    int64_t reordered_opaque;
    int sample_rate;
    uint64_t channel_layout;
    void *buf[8], **extended_buf;
    int nb_extended_buf;
    void **side_data;
    int nb_side_data, flags;
    int color_range, color_primaries, color_trc, colorspace, chroma_location;
    int64_t best_effort_timestamp, pkt_pos, pkt_duration;
    void *metadata;
    int decode_error_flags, channels;
};
using Frame56 = FramePrefix<Timing56>;
struct Frame58 {
    FramePrefix<Timing58> prefix;
    int pkt_size;
    void *hw_frames_ctx, *opaque_ref;
    size_t crop_top, crop_bottom, crop_left, crop_right;
    void *private_ref;
    int order, nb_channels; // AVChannelLayout prefix
};

// libavcodec/{avcodec,defs}.h, libavutil/{frame,pixfmt,samplefmt,error}.h
constexpr int padding = 64, corrupt = 1, yuv420p = 0, fltp = 8;
constexpr int end_of_file = -('E' | 'O' << 8 | 'F' << 16 | ' ' << 24);
}
