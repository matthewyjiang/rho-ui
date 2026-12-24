//! Flat ISO BMFF sample tables. Resolve packet slices here, so that native
//! codecs never get a container, external reference or media source resolver.
use crate::Error::{self, Invalid, Unsupported};
use crate::{check, checkpoint, MAX_SAMPLES, SECONDS};
use std::sync::atomic::AtomicBool;
type Result<T> = std::result::Result<T, Error>;

pub(super) struct Movie<'a> {
    pub width: u16,
    pub height: u16,
    pub avcc: Avc<'a>,
    pub video: Vec<&'a [u8]>,
    pub audio: Option<Aac<'a>>,
    pub samples_per_frame: usize,
    pub duration: usize,
}

pub(super) struct Aac<'a> {
    pub config: &'a [u8],
    pub packets: Vec<&'a [u8]>,
    pub priming: usize,
    pub playable: usize,
}

fn word(bytes: &[u8], offset: usize) -> Result<usize> {
    let value = bytes.get(offset..offset + 4).ok_or(Invalid)?;
    usize::try_from(u32::from_be_bytes(value.try_into().map_err(|_| Invalid)?)).map_err(|_| Invalid)
}

fn tail(bytes: &[u8], skip: usize) -> Result<&[u8]> {
    bytes.get(skip..).ok_or(Invalid)
}

fn next_box<'a>(cancel: &AtomicBool, bytes: &mut &'a [u8]) -> Result<(&'a [u8], &'a [u8])> {
    checkpoint(cancel)?;
    let size = word(bytes, 0)?;
    let (atom, rest) = bytes.split_at_checked(size).ok_or(Invalid)?;
    *bytes = rest;
    let name = atom.get(4..8).ok_or(Invalid)?;
    if matches!(name, b"moof" | b"mvex") {
        return Err(Unsupported);
    }
    Ok((name, &atom[8..]))
}

fn child<'a>(cancel: &AtomicBool, mut bytes: &'a [u8], kind: &[u8]) -> Result<&'a [u8]> {
    let mut value = None;
    while !bytes.is_empty() {
        let (name, body) = next_box(cancel, &mut bytes)?;
        if name == kind && value.replace(body).is_some() {
            return Err(Unsupported);
        }
    }
    value.ok_or(Invalid)
}

// Only a single, normal-rate edit is representable. media_time is the
// number of priming samples to remove from the beginning of the AAC track.
struct Track<'a> {
    table: &'a [u8],
    media: &'a [u8],
    description: &'a [u8],
    scale: usize,
    start: usize,
    length: usize,
}

impl<'a> Track<'a> {
    fn parse(bytes: &'a [u8], cancel: &AtomicBool) -> Result<Self> {
        // Every track must be enabled and part of the movie.
        let flags = word(child(cancel, bytes, b"tkhd")?, 0)?;
        if flags & 0x03 != 0x03 {
            return Err(Unsupported);
        }
        let edit = child(cancel, child(cancel, bytes, b"edts")?, b"elst")?;
        if word(edit, 0)? != 0 || word(edit, 4)? != 1 || word(edit, 16)? != 65536 {
            return Err(Unsupported);
        }
        let media = child(cancel, bytes, b"mdia")?;
        let header = child(cancel, media, b"mdhd")?;
        let info = child(cancel, media, b"minf")?;
        let refs = child(cancel, child(cancel, info, b"dinf")?, b"dref")?;
        // One URL entry, self-contained flag set, no location payload.
        if word(refs, 4)? != 1
            || child(cancel, tail(refs, 8)?, b"url ")? != 1_u32.to_be_bytes()
            || word(header, 0)? != 0
        {
            return Err(Unsupported);
        }
        let table = child(cancel, info, b"stbl")?;
        let mut rest = table;
        while !rest.is_empty() {
            if next_box(cancel, &mut rest)?.0 == b"ctts" {
                return Err(Unsupported);
            }
        }
        let description = child(cancel, table, b"stsd")?;
        if word(description, 4)? != 1 || description.get(22..24) != Some(&[0, 1]) {
            return Err(Unsupported);
        }
        Ok(Self {
            table,
            media,
            description: tail(description, 8)?,
            scale: word(header, 12)?,
            start: word(edit, 12)?,
            length: word(edit, 8)?,
        })
    }

    fn packets(
        &self,
        data: &'a [u8],
        base: usize,
        cancel: &AtomicBool,
        limit: usize,
    ) -> Result<Vec<&'a [u8]>> {
        let sizes = child(cancel, self.table, b"stsz")?;
        if word(sizes, 4)? != 0 {
            return Err(Unsupported);
        }
        let mut sizes = rows(sizes, 8, 4)?;
        check("track packets", sizes.len(), limit)?;
        let chunks = rows(child(cancel, self.table, b"stco")?, 4, 4)?;
        let mut runs = rows(child(cancel, self.table, b"stsc")?, 4, 12)?.peekable();
        let mut packets = Vec::with_capacity(sizes.len());
        let mut count = 0;
        let mut end = 0;
        for (i, offset) in chunks.enumerate() {
            checkpoint(cancel)?;
            if let Some(run) = runs.peek() {
                if word(run, 0)? == i + 1 {
                    count = word(run, 4)?;
                    if word(run, 8)? != 1 {
                        return Err(Unsupported);
                    }
                    runs.next();
                }
            }
            let mut pos = word(offset, 0)?.checked_sub(base).ok_or(Invalid)?;
            if pos < end || count == 0 || count > sizes.len() {
                return Err(Invalid);
            }
            for size in sizes.by_ref().take(count) {
                let n = word(size, 0)?;
                if n == 0 || i32::try_from(n).is_err() {
                    return Err(Invalid);
                }
                end = pos.checked_add(n).ok_or(Invalid)?;
                packets.push(data.get(pos..end).ok_or(Invalid)?);
                pos = end;
            }
        }
        if packets.is_empty() || sizes.len() != 0 || runs.peek().is_some() {
            return Err(Invalid);
        }
        Ok(packets)
    }
}

fn rows(bytes: &[u8], count_at: usize, width: usize) -> Result<std::slice::ChunksExact<'_, u8>> {
    let rows = tail(bytes, count_at + 4)?.chunks_exact(width);
    if !rows.remainder().is_empty() || rows.len() != word(bytes, count_at)? {
        return Err(Invalid);
    }
    Ok(rows)
}

// ISO 14496-1 descriptors have a base-128 length in up to four bytes.
fn descriptor(bytes: &[u8], tag: u8) -> Result<&[u8]> {
    if bytes.first() != Some(&tag) {
        return Err(Unsupported);
    }
    let mut len = 0;
    for (i, &b) in bytes.iter().skip(1).take(4).enumerate() {
        len = len * 128 + usize::from(b & 127);
        if b & 128 == 0 {
            return bytes.get(i + 2..i + 2 + len).ok_or(Invalid);
        }
    }
    Err(Invalid)
}

pub(super) struct Avc<'a> {
    pub record: &'a [u8],
    pub sps: &'a [u8],
    pub pps: &'a [u8],
}

fn parameter(bytes: &[u8], kind: u8) -> Result<(&[u8], &[u8])> {
    let (size, bytes) = bytes.split_first_chunk::<2>().ok_or(Invalid)?;
    let (set, rest) = bytes
        .split_at_checked(usize::from(u16::from_be_bytes(*size)))
        .ok_or(Invalid)?;
    if set.first().ok_or(Invalid)? & 31 != kind {
        return Err(Invalid);
    }
    Ok((set, rest))
}

fn video_config(record: &[u8]) -> Result<Avc<'_>> {
    // Four-byte NAL lengths, one sequence and one picture parameter set.
    if !(8..=usize::from(u16::MAX)).contains(&record.len())
        || record[0] != 1
        || record[4] != 255
        || record[5] & 31 != 1
    {
        return Err(Unsupported);
    }
    let (sps, rest) = parameter(&record[6..], 7)?;
    if rest.first() != Some(&1) {
        return Err(Unsupported);
    }
    let (pps, _) = parameter(&rest[1..], 8)?;
    Ok(Avc { record, sps, pps })
}

fn audio_config<'a>(entry: &'a [u8], cancel: &AtomicBool) -> Result<&'a [u8]> {
    let esds = child(cancel, tail(entry, 28)?, b"esds")?;
    let cookie = tail(esds, 4)?;
    let es = descriptor(cookie, 3)?;
    if es.get(2).ok_or(Invalid)? & 0xe0 != 0 {
        return Err(Unsupported);
    }
    let config = descriptor(tail(es, 3)?, 4)?;
    let asc = descriptor(tail(config, 13)?, 5)?;
    if config[0] != 0x40 || !matches!(asc, [0x11, 0x88] | [0x11, 0x88, 0x56, 0xe5, 0]) {
        return Err(Unsupported);
    }
    // AudioToolbox needs the enclosing MPEG-4 ES descriptor (without the
    // FullBox header); libavcodec and Media Foundation take its inner ASC.
    Ok(if cfg!(target_os = "macos") {
        cookie
    } else {
        asc
    })
}

impl<'a> Movie<'a> {
    pub(super) fn parse(bytes: &'a [u8], cancel: &AtomicBool) -> Result<Self> {
        if bytes.get(4..8) != Some(b"ftyp") {
            return Err(Unsupported);
        }
        let data = child(cancel, bytes, b"mdat")?;
        let base = data.as_ptr().addr() - bytes.as_ptr().addr();
        let mut movie = child(cancel, bytes, b"moov")?;
        let header = child(cancel, movie, b"mvhd")?;
        let scale = word(header, 12)?;
        if scale == 0 || word(header, 0)? != 0 {
            return Err(Unsupported);
        }
        let (mut v, mut a) = (None, None);
        while !movie.is_empty() {
            let (name, body) = next_box(cancel, &mut movie)?;
            if name != b"trak" {
                continue;
            }
            let track = Track::parse(body, cancel)?;
            let slot = match track.description.get(4..8) {
                Some(b"avc1") => &mut v,
                Some(b"mp4a") => &mut a,
                _ => return Err(Unsupported),
            };
            if slot.replace(track).is_some() {
                return Err(Unsupported);
            }
        }
        let video_track = v.ok_or(Unsupported)?;
        let video = video_track.packets(data, base, cancel, SECONDS * 60)?;
        let entry = child(cancel, video_track.description, b"avc1")?;
        let avcc = video_config(child(cancel, tail(entry, 78)?, b"avcC")?)?;
        let width = u16::from_be_bytes([entry[24], entry[25]]);
        let height = u16::from_be_bytes([entry[26], entry[27]]);
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err(Unsupported);
        }
        check("long edge pixels", usize::from(width.max(height)), 1920)?;
        check("short edge pixels", usize::from(width.min(height)), 1080)?;
        let (samples_per_frame, picture) = timeline(&video_track, scale, video.len(), cancel)?;
        let audio = if let Some(track) = a {
            let config = audio_config(child(cancel, track.description, b"mp4a")?, cancel)?;
            // One extra 1024-sample AAC packet covers encoder priming.
            let packets = track.packets(data, base, cancel, MAX_SAMPLES.div_ceil(1024) + 1)?;
            let playable = playable_samples(&track, scale, packets.len(), cancel)?;
            (playable > 0).then_some(Aac {
                config,
                packets,
                priming: track.start,
                playable,
            })
        } else {
            // The only track must describe video, not claim a sound handler.
            let handler = child(cancel, video_track.media, b"hdlr")?;
            if handler.get(8..12) != Some(b"vide") || word(header, 16)? != video_track.length {
                return Err(Unsupported);
            }
            None
        };
        let duration = picture.max(audio.as_ref().map_or(0, |aac| aac.playable));
        check("presentation samples", duration, MAX_SAMPLES)?;
        Ok(Self {
            width,
            height,
            avcc,
            video,
            audio,
            samples_per_frame,
            duration,
        })
    }
}

fn timeline(
    video_track: &Track<'_>,
    scale: usize,
    frames: usize,
    cancel: &AtomicBool,
) -> Result<(usize, usize)> {
    let timing = child(cancel, video_track.table, b"stts")?;
    let ticks = word(timing, 12)?.checked_mul(48000).ok_or(Invalid)?;
    let samples_per_frame = ticks.checked_div(video_track.scale).ok_or(Invalid)?;
    if samples_per_frame == 0
        || ticks % video_track.scale != 0
        || word(timing, 4)? != 1
        || word(timing, 8)? != frames
        || video_track.start != 0
    {
        return Err(Unsupported);
    }
    let duration = samples_per_frame.checked_mul(frames).ok_or(Invalid)?;
    // The edit has whole movie ticks. For example, libavformat writes
    // 4,167 ms for 100 pictures at 24 fps. Keep the exact frame duration.
    let edit = video_track.length.checked_mul(48000).ok_or(Invalid)?;
    let picture = duration.checked_mul(scale).ok_or(Invalid)?;
    if edit == 0 || edit.abs_diff(picture) >= 48000 {
        return Err(Unsupported);
    }
    Ok((samples_per_frame, duration))
}

fn playable_samples(
    audio_track: &Track<'_>,
    movie_scale: usize,
    packets: usize,
    cancel: &AtomicBool,
) -> Result<usize> {
    let times = rows(child(cancel, audio_track.table, b"stts")?, 4, 8)?;
    let mut remaining = packets;
    let mut samples = 0usize;
    for row in times {
        checkpoint(cancel)?;
        let count = word(row, 0)?;
        if count == 0 {
            return Err(Invalid);
        }
        let ticks = word(row, 4)?;
        remaining = remaining.checked_sub(count).ok_or(Invalid)?;
        samples = samples
            .checked_add(count.checked_mul(ticks).ok_or(Invalid)?)
            .ok_or(Invalid)?;
        if ticks != 1024 && !(ticks > 0 && ticks < 1024 && remaining == 0 && count == 1) {
            return Err(Unsupported);
        }
    }
    if remaining != 0 {
        return Err(Invalid);
    }
    if audio_track.scale != 48000 {
        return Err(Unsupported);
    }
    let available = samples.checked_sub(audio_track.start).ok_or(Invalid)?;
    // FFmpeg 4.4 rounds the edit down to whole movie ticks. Only trim if
    // the packets contain more whole ticks than the edit presents.
    let ticks = available.checked_mul(movie_scale).ok_or(Invalid)? / 48_000;
    if audio_track.length < ticks {
        return Ok(audio_track.length.checked_mul(48_000).ok_or(Invalid)? / movie_scale);
    }
    Ok(available)
}

/// A bad sound track or inconsistent silent movie must fail before decoding.
#[test]
fn rejects_bad_audio_and_inconsistent_silent_timing() {
    let bars = crate::test_decoder::BARS;
    let last = |name: &[u8]| {
        bars.windows(name.len())
            .rposition(|tag| tag == name)
            .unwrap()
    };
    let asc = last(&[0x11, 0x88, 0x56, 0xe5, 0]);
    let cancel = AtomicBool::new(false);
    for (offset, value, error) in [
        (asc, [0x11, 0x90], Unsupported), // stereo
        (asc, [0x12, 0x08], Unsupported), // 44.1 kHz
        (last(b"mp4a"), *b"XX", Unsupported),
        (last(b"stts") + 14, [0, 0], Invalid),
    ] {
        let mut bytes = bars.to_vec();
        bytes[offset..offset + 2].copy_from_slice(&value);
        assert_eq!(
            Movie::parse(&bytes, &cancel).err(),
            Some(error),
            "at {offset}"
        );
    }
    for (name, offset, value) in [
        (b"hdlr", 12, *b"soun"),
        (b"mvhd", 20, 500_u32.to_be_bytes()),
    ] {
        let mut bytes = bars.to_vec();
        let start = bars.windows(4).position(|tag| tag == name).unwrap() + offset;
        bytes[start..start + 4].copy_from_slice(&value);
        let audio = last(b"trak");
        bytes[audio..audio + 4].copy_from_slice(b"free");
        assert_eq!(Movie::parse(&bytes, &cancel).err(), Some(Unsupported));
    }
}

/// Edits can trim sound, not extend it past the last packet. The longer
/// track sets the end, including for the presentation budget.
#[test]
fn presentation_follows_the_longer_track() {
    let mut bytes = crate::test_decoder::BARS.to_vec();
    let first = |name: &[u8]| bytes.windows(4).position(|tag| tag == name).unwrap();
    let last = |name: &[u8]| bytes.windows(4).rposition(|tag| tag == name).unwrap();
    let scale = first(b"mdhd") + 16;
    let video = first(b"elst") + 12;
    let audio = last(b"elst") + 12;
    let priming = audio + 4;
    let over = Error::Budget {
        payload: "presentation samples",
        requested: 32 * 48_000,
        limit: MAX_SAMPLES,
    };
    // Picture and sound edits (ms), samples after priming, (sound, end).
    for (millis, length, available, expected) in [
        (1000_u32, 1000_u32, 48_000_u32, Ok((Some(48_000), 48_000))),
        (1000, 999, 47_999, Ok((Some(47_999), 48_000))),
        (1000, 250, 48_000, Ok((Some(12_000), 48_000))),
        (500, 1000, 48_000, Ok((Some(48_000), 48_000))),
        (500, 7_200_000, 47_105, Ok((Some(47_105), 47_105))),
        (1000, 0, 47, Ok((Some(47), 48_000))),
        (1000, 0, 48, Ok((None, 48_000))),
        (1000, 1000, 0, Ok((None, 48_000))),
        (32_000, 1000, 48_000, Err(over)),
    ] {
        // The eight pictures in bars.mp4 span 16,384 media ticks.
        bytes[scale..scale + 4].copy_from_slice(&(16_384_000 / millis).to_be_bytes());
        bytes[video..video + 4].copy_from_slice(&millis.to_be_bytes());
        bytes[audio..audio + 4].copy_from_slice(&length.to_be_bytes());
        // 47 full AAC packets and a final 896 samples.
        bytes[priming..priming + 4].copy_from_slice(&(49_024 - available).to_be_bytes());
        let movie = Movie::parse(&bytes, &AtomicBool::new(false));
        assert_eq!(
            movie.map(|m| (m.audio.map(|a| a.playable), m.duration)),
            expected
        );
    }
}

/// The eight pictures span 8/24 seconds. Only the two adjacent whole
/// millisecond edits can represent this duration, not an extra tick.
#[test]
fn rounds_only_the_movie_edit_not_the_frames() {
    let mut bytes = crate::test_decoder::BARS.to_vec();
    let first = |name: &[u8]| bytes.windows(4).position(|tag| tag == name).unwrap();
    let movie = first(b"mvhd") + 20;
    let edit = first(b"elst") + 12;
    let scale = first(b"mdhd") + 16;
    let audio = bytes.windows(4).rposition(|tag| tag == b"trak").unwrap();
    bytes[audio..audio + 4].copy_from_slice(b"free");
    for (rate, millis, expected) in [
        (24_u32, 333_u32, Ok(16_000)),
        (24, 334, Ok(16_000)),
        (24, 335, Err(Unsupported)),
        (8, 999, Err(Unsupported)),
    ] {
        // Each picture in bars.mp4 lasts 2,048 media ticks.
        bytes[scale..scale + 4].copy_from_slice(&(rate * 2048).to_be_bytes());
        for offset in [movie, edit] {
            bytes[offset..offset + 4].copy_from_slice(&millis.to_be_bytes());
        }
        let result = Movie::parse(&bytes, &AtomicBool::new(false));
        assert_eq!(result.map(|clip| clip.duration), expected);
    }
}
