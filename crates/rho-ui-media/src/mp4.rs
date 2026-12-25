//! Flat ISO BMFF sample tables. Resolve packet slices here, so that native
//! codecs never get a container, external reference or media source resolver.
use crate::avc::Avc;
use crate::sound::{Aac, Format, Timing, PACKET};
use crate::timeline::{Edit, Picture, Timeline};
use crate::turn::Turn;
use crate::Error::{self, Invalid};
use crate::{check, checkpoint, Payload, Refusal, MAX_SAMPLES, SECONDS};
use std::slice::ChunksExact;
use std::sync::atomic::AtomicBool;
type Result<T> = std::result::Result<T, Error>;

pub(super) struct Movie<'a> {
    pub width: u16,
    pub height: u16,
    pub turn: Turn,
    pub avcc: Avc<'a>,
    /// From a keyframe to the last packet a shown picture needs.
    pub video: Vec<&'a [u8]>,
    pub timeline: Timeline,
    /// The packets of `video` to start at, rising from the first.
    pub keys: Vec<usize>,
    pub audio: Option<Aac<'a>>,
    pub duration: usize,
}

fn word(bytes: &[u8], offset: usize) -> Result<usize> {
    let value = bytes.get(offset..offset + 4).ok_or(Invalid)?;
    usize::try_from(u32::from_be_bytes(value.try_into().map_err(|_| Invalid)?)).map_err(|_| Invalid)
}

fn long(bytes: &[u8], offset: usize) -> Result<usize> {
    let value = bytes.get(offset..offset + 8).ok_or(Invalid)?;
    usize::try_from(u64::from_be_bytes(value.try_into().map_err(|_| Invalid)?)).map_err(|_| Invalid)
}

fn tail(bytes: &[u8], skip: usize) -> Result<&[u8]> {
    bytes.get(skip..).ok_or(Invalid)
}

fn next_box<'a>(cancel: &AtomicBool, bytes: &mut &'a [u8]) -> Result<(&'a [u8], &'a [u8])> {
    checkpoint(cancel)?;
    // Size 1 stands for a 64-bit one after the name, as Android writes.
    let (size, header) = match word(bytes, 0)? {
        1 => (long(bytes, 8)?, 16),
        size => (size, 8),
    };
    let (atom, rest) = bytes.split_at_checked(size).ok_or(Invalid)?;
    *bytes = rest;
    let body = atom.get(header..).ok_or(Invalid)?;
    let name = &atom[4..8];
    if matches!(name, b"moof" | b"mvex") {
        return Err(Refusal::Fragmented.into());
    }
    Ok((name, body))
}

fn child<'a>(cancel: &AtomicBool, bytes: &'a [u8], kind: &[u8]) -> Result<&'a [u8]> {
    optional(cancel, bytes, kind)?.ok_or(Invalid)
}

fn optional<'a>(cancel: &AtomicBool, mut bytes: &'a [u8], kind: &[u8]) -> Result<Option<&'a [u8]>> {
    let mut value = None;
    while !bytes.is_empty() {
        let (name, body) = next_box(cancel, &mut bytes)?;
        if name == kind && value.replace(body).is_some() {
            return Err(Refusal::Layout.into());
        }
    }
    Ok(value)
}

/// One track's tables, and its edit: a single part of it at its own speed.
struct Track<'a> {
    table: &'a [u8],
    media: &'a [u8],
    description: &'a [u8],
    turn: Turn,
    scale: usize,
    /// Where the part starts, in the track's ticks.
    start: usize,
    /// How long it is, in the movie's ticks; the whole track where the file,
    /// like most phones', has no edit.
    length: Option<usize>,
}

/// The four letters that name a track's codec, if it is picture or sound at
/// all: others are a phone's own data, chapters or a time code.
fn codec<'a>(track: &'a [u8], cancel: &AtomicBool) -> Result<Option<&'a [u8]>> {
    let media = child(cancel, track, b"mdia")?;
    let handler = child(cancel, media, b"hdlr")?.get(8..12);
    if !matches!(handler, Some(b"vide" | b"soun")) {
        return Ok(None);
    }
    let table = child(cancel, child(cancel, media, b"minf")?, b"stbl")?;
    let codec = child(cancel, table, b"stsd")?.get(12..16);
    codec.ok_or(Invalid).map(Some)
}

/// Whether a track is enabled and part of the movie.
fn enabled(track: &[u8], cancel: &AtomicBool) -> Result<bool> {
    Ok(word(child(cancel, track, b"tkhd")?, 0)? & 0x03 == 0x03)
}

/// Why not to play a picture or sound track that is neither H.264 nor AAC.
fn foreign(track: &[u8], codec: &[u8], cancel: &AtomicBool) -> Result<Refusal> {
    let handler = child(cancel, child(cancel, track, b"mdia")?, b"hdlr")?;
    Ok(match (codec, handler.get(8..12)) {
        (b"hvc1" | b"hev1" | b"dvh1" | b"dvhe", _) => Refusal::Codec(Some("HEVC")),
        (b"av01", _) => Refusal::Codec(Some("AV1")),
        (b"vp09", _) => Refusal::Codec(Some("VP9")),
        (_, Some(b"soun")) => Refusal::Sound(None),
        _ => Refusal::Codec(None),
    })
}

impl<'a> Track<'a> {
    fn parse(bytes: &'a [u8], cancel: &AtomicBool) -> Result<Self> {
        if !enabled(bytes, cancel)? {
            return Err(Refusal::Tracks.into());
        }
        let (start, length) = if let Some(edit) = optional(cancel, bytes, b"edts")? {
            let edit = child(cancel, edit, b"elst")?;
            let start = word(edit, 12)?;
            // A start of -1 is an empty part, which delays the track.
            if word(edit, 0)? != 0
                || word(edit, 4)? != 1
                || word(edit, 16)? != 65536
                || i32::try_from(start).is_err()
            {
                return Err(Refusal::Cuts.into());
            }
            (start, Some(word(edit, 8)?))
        } else {
            (0, None)
        };
        let media = child(cancel, bytes, b"mdia")?;
        let header = child(cancel, media, b"mdhd")?;
        let info = child(cancel, media, b"minf")?;
        let refs = child(cancel, child(cancel, info, b"dinf")?, b"dref")?;
        let table = child(cancel, info, b"stbl")?;
        let description = child(cancel, table, b"stsd")?;
        // One URL entry, self-contained flag set, no location payload.
        if word(refs, 4)? != 1
            || child(cancel, tail(refs, 8)?, b"url ")? != 1_u32.to_be_bytes()
            || word(header, 0)? != 0
            || word(description, 4)? != 1
            || description.get(22..24) != Some(&[0, 1])
        {
            return Err(Refusal::Layout.into());
        }
        Ok(Self {
            table,
            media,
            description: tail(description, 8)?,
            turn: Turn::parse(child(cancel, bytes, b"tkhd")?),
            scale: word(header, 12)?,
            start,
            length,
        })
    }

    /// One size per packet.
    fn sizes(&self, cancel: &AtomicBool) -> Result<ChunksExact<'a, u8>> {
        let sizes = child(cancel, self.table, b"stsz")?;
        if word(sizes, 4)? != 0 {
            return Err(Refusal::Layout.into());
        }
        rows(sizes, 8, 4)
    }

    /// Check how many `sizes` there are before this.
    fn packets(
        &self,
        mut sizes: ChunksExact<'a, u8>,
        data: &'a [u8],
        base: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<&'a [u8]>> {
        // Android also counts its chunks from the start in 64 bits.
        let (chunks, width) = match optional(cancel, self.table, b"co64")? {
            Some(chunks) => (chunks, 8),
            None => (child(cancel, self.table, b"stco")?, 4),
        };
        let mut runs = rows(child(cancel, self.table, b"stsc")?, 4, 12)?.peekable();
        let mut packets = Vec::with_capacity(sizes.len());
        let mut count = 0;
        let mut end = 0;
        for (i, offset) in rows(chunks, 4, width)?.enumerate() {
            checkpoint(cancel)?;
            if let Some(run) = runs.peek() {
                if word(run, 0)? == i + 1 {
                    count = word(run, 4)?;
                    if word(run, 8)? != 1 {
                        return Err(Refusal::Layout.into());
                    }
                    runs.next();
                }
            }
            let offset = if width == 8 {
                long(offset, 0)?
            } else {
                word(offset, 0)?
            };
            let mut pos = offset.checked_sub(base).ok_or(Invalid)?;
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

fn rows(bytes: &[u8], count_at: usize, width: usize) -> Result<ChunksExact<'_, u8>> {
    let rows = tail(bytes, count_at + 4)?.chunks_exact(width);
    if !rows.remainder().is_empty() || rows.len() != word(bytes, count_at)? {
        return Err(Invalid);
    }
    Ok(rows)
}

// ISO 14496-1 descriptors have a base-128 length in up to four bytes.
fn descriptor(bytes: &[u8], tag: u8) -> Result<&[u8]> {
    if bytes.first() != Some(&tag) {
        return Err(Refusal::Sound(None).into());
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

/// The sound's format, and what the system's decoder is set up with.
fn audio_config<'a>(entry: &'a [u8], cancel: &AtomicBool) -> Result<(Format, &'a [u8])> {
    let esds = child(cancel, tail(entry, 28)?, b"esds")?;
    let cookie = tail(esds, 4)?;
    let es = descriptor(cookie, 3)?;
    if es.get(2).ok_or(Invalid)? & 0xe0 != 0 {
        return Err(Refusal::Sound(None).into());
    }
    let config = descriptor(tail(es, 3)?, 4)?;
    let asc = descriptor(tail(config, 13)?, 5)?;
    if config[0] != 0x40 {
        return Err(Refusal::Sound(None).into());
    }
    let format = Format::parse(asc)?;
    // AudioToolbox needs the enclosing MPEG-4 ES descriptor (without the
    // FullBox header); libavcodec and Media Foundation take its inner ASC.
    let setup = if cfg!(target_os = "macos") {
        cookie
    } else {
        asc
    };
    Ok((format, setup))
}

/// The movie's sound, or `None` where its edit leaves nothing of it.
fn sound<'a>(
    track: &Track<'a>,
    movie_scale: usize,
    data: &'a [u8],
    base: usize,
    cancel: &AtomicBool,
) -> Result<Option<Aac<'a>>> {
    let (format, config) = audio_config(child(cancel, track.description, b"mp4a")?, cancel)?;
    let sizes = track.sizes(cancel)?;
    // Up to three packets come before the first sample, and one is part empty.
    let least = (sizes.len() * PACKET).saturating_sub(4 * PACKET);
    check(Payload::Length, format.at_48k(least), MAX_SAMPLES)?;
    let packets = track.packets(sizes, data, base, cancel)?;
    let durations = runs(child(cancel, track.table, b"stts")?, packets.len(), cancel)?;
    let rate = usize::from(format.rate);
    if track.scale != rate || optional(cancel, track.table, b"ctts")?.is_some() {
        return Err(Refusal::SoundTiming.into());
    }
    let Timing { gaps, end } = Timing::new(&durations)?;
    let available = end.checked_sub(track.start).ok_or(Invalid)?;
    // FFmpeg 4.4 rounds the edit down to whole movie ticks. Only trim if
    // the packets contain more whole ticks than the edit presents.
    let ticks = available.checked_mul(movie_scale).ok_or(Invalid)? / rate;
    let playable = match track.length {
        Some(length) if length < ticks => length.checked_mul(rate).ok_or(Invalid)? / movie_scale,
        _ => available,
    };
    Ok((playable > 0).then_some(Aac {
        config,
        format,
        packets,
        gaps,
        start: track.start,
        playable,
    }))
}

impl<'a> Movie<'a> {
    pub(super) fn parse(bytes: &'a [u8], cancel: &AtomicBool) -> Result<Self> {
        if bytes.get(4..8) != Some(b"ftyp") {
            return Err(Refusal::Container.into());
        }
        let data = child(cancel, bytes, b"mdat")?;
        let base = data.as_ptr().addr() - bytes.as_ptr().addr();
        let movie = child(cancel, bytes, b"moov")?;
        let header = child(cancel, movie, b"mvhd")?;
        let scale = word(header, 12)?;
        if scale == 0 || word(header, 0)? != 0 {
            return Err(Refusal::Layout.into());
        }
        let (video_track, audio_track) = tracks(movie, cancel)?;
        let sizes = video_track.sizes(cancel)?;
        check(Payload::Pictures, sizes.len(), SECONDS * 60)?;
        let mut video = video_track.packets(sizes, data, base, cancel)?;
        let entry = child(cancel, video_track.description, b"avc1")?;
        let record = child(cancel, tail(entry, 78)?, b"avcC")?;
        let width = u16::from_be_bytes([entry[24], entry[25]]);
        let height = u16::from_be_bytes([entry[26], entry[27]]);
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err(Refusal::Layout.into());
        }
        if width.max(height) > 1920 || width.min(height) > 1080 {
            return Err(Refusal::Size(width.into(), height.into()).into());
        }
        let avcc = Avc::parse(record, width, height)?;
        let mut timeline = timeline(&video_track, scale, video.len(), cancel)?;
        let shown = timeline.shown();
        video.truncate(shown.end);
        let mut keys = Vec::new();
        for (i, packet) in video.iter().enumerate() {
            checkpoint(cancel)?;
            let key = avcc.check(packet)?; // Also those after the start.
            if key {
                if i <= shown.start {
                    keys.clear();
                }
                keys.push(i);
            }
        }
        let start = keys.first().copied().filter(|&key| key <= shown.start);
        let start = start.ok_or(Refusal::NoStart)?;
        video.drain(..start);
        for key in &mut keys {
            *key -= start;
        }
        timeline.places.truncate(shown.end);
        timeline.places.drain(..start);
        let audio = if let Some(track) = audio_track {
            sound(&track, scale, data, base, cancel)?
        } else {
            // Without sound, the picture track mustn't claim to be it.
            let handler = child(cancel, video_track.media, b"hdlr")?;
            if handler.get(8..12) != Some(b"vide") {
                return Err(Refusal::Tracks.into());
            }
            None
        };
        let sound = audio
            .as_ref()
            .map_or(0, |aac| aac.format.at_48k(aac.playable));
        let duration = timeline.end.max(sound);
        check(Payload::Length, duration, MAX_SAMPLES)?;
        Ok(Self {
            width,
            height,
            turn: video_track.turn,
            avcc,
            video,
            timeline,
            keys,
            audio,
            duration,
        })
    }
}

/// The movie's one picture track, and the first of its sound tracks that is
/// enabled, if it has any.
fn tracks<'a>(mut movie: &'a [u8], cancel: &AtomicBool) -> Result<(Track<'a>, Option<Track<'a>>)> {
    let (mut pictures, mut sound) = (Vec::new(), None);
    let mut unplayable = None;
    // The codecs first: they say most about why a clip can't be played.
    while !movie.is_empty() {
        let (name, body) = next_box(cancel, &mut movie)?;
        if name != b"trak" {
            continue;
        }
        let Some(codec) = codec(body, cancel)? else {
            continue;
        };
        match codec {
            b"avc1" => pictures.push(body),
            b"mp4a" if sound.is_some() => {}
            b"mp4a" if enabled(body, cancel)? => sound = Some(body),
            b"mp4a" => unplayable = unplayable.or(Some(Refusal::Tracks)),
            _ => match foreign(body, codec, cancel)? {
                why @ Refusal::Codec(_) => return Err(why.into()),
                why => unplayable = Some(why),
            },
        }
    }
    let sound = match (sound, unplayable) {
        (Some(sound), _) => Some(Track::parse(sound, cancel)?),
        (None, Some(why)) => return Err(why.into()),
        (None, None) => None,
    };
    match pictures[..] {
        [] => Err(Refusal::NoPicture.into()),
        [picture] => Ok((Track::parse(picture, cancel)?, sound)),
        _ => Err(Refusal::Tracks.into()),
    }
}

/// Every packet's picture on the track's clock, from its duration (`stts`)
/// and its offset (`ctts`) if it has one, which may be negative.
fn timeline(
    track: &Track<'_>,
    movie_scale: usize,
    packets: usize,
    cancel: &AtomicBool,
) -> Result<Timeline> {
    let signed = |n: usize| i64::try_from(n).map_err(|_| Invalid);
    let durations = runs(child(cancel, track.table, b"stts")?, packets, cancel)?;
    let offsets = match optional(cancel, track.table, b"ctts")? {
        Some(offsets) => runs(offsets, packets, cancel)?,
        None => vec![0; packets],
    };
    let mut decoded_at = -signed(track.start)?;
    let mut pictures = Vec::with_capacity(packets);
    for (&duration, offset) in durations.iter().zip(offsets) {
        // Version 0 calls it unsigned, but files keep negative ones there too.
        let offset = u32::try_from(offset).map_err(|_| Invalid)?.cast_signed();
        let duration = signed(duration)?;
        pictures.push(Picture {
            time: decoded_at + i64::from(offset),
            duration,
        });
        decoded_at += duration;
    }
    let scale = signed(movie_scale)?;
    let length = track.length.map(signed).transpose()?;
    let edit = length.map(|length| Edit { length, scale });
    Timeline::new(&pictures, signed(track.scale)?, edit)
}

/// Each packet's value, from a table of runs of equal ones.
fn runs(table: &[u8], packets: usize, cancel: &AtomicBool) -> Result<Vec<usize>> {
    let mut values = Vec::with_capacity(packets);
    for run in rows(table, 4, 8)? {
        checkpoint(cancel)?;
        let count = word(run, 0)?;
        if count == 0 || count > packets - values.len() {
            return Err(Invalid);
        }
        values.resize(values.len() + count, word(run, 4)?);
    }
    if values.len() != packets {
        return Err(Invalid);
    }
    Ok(values)
}

/// A bad sound track must fail before decoding, and not count as a picture.
#[test]
fn rejects_bad_audio_and_a_sound_handler_alone() {
    let bars = crate::test_decoder::BARS;
    let last = |name: &[u8]| {
        bars.windows(name.len())
            .rposition(|tag| tag == name)
            .unwrap()
    };
    let asc = last(&[0x11, 0x88, 0x56, 0xe5, 0]);
    let cancel = AtomicBool::new(false);
    for (offset, value, error) in [
        (asc, [0x12, 0x08], Refusal::SoundTiming.into()), // 44.1 kHz.
        (last(b"mp4a"), *b"XX", Refusal::Sound(None).into()),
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
    let mut bytes = bars.to_vec();
    let handler = bars.windows(4).position(|tag| tag == b"hdlr").unwrap() + 12;
    bytes[handler..handler + 4].copy_from_slice(b"soun");
    let audio = last(b"trak");
    bytes[audio..audio + 4].copy_from_slice(b"free");
    assert_eq!(
        Movie::parse(&bytes, &cancel).err(),
        Some(Refusal::Tracks.into())
    );
}

/// Phones add tracks with their own data, and editors a second sound. Only
/// another picture would leave open what to show.
#[test]
fn passes_over_tracks_it_does_not_play() {
    let bars = crate::test_decoder::BARS;
    let at = |bytes: &[u8], name: &[u8]| bytes.windows(4).position(|tag| tag == name).unwrap();
    let movie = at(bars, b"moov") - 4;
    let picture = at(bars, b"trak") - 4;
    let sound = picture + word(bars, picture).unwrap();
    let end = sound + word(bars, sound).unwrap();
    let (picture, sound) = (&bars[picture..sound], &bars[sound..end]);
    let with = |track: &[u8], name: &[u8], skip: usize, value: &[u8]| {
        let mut track = track.to_vec();
        let start = at(&track, name) + skip;
        track[start..start + value.len()].copy_from_slice(value);
        track
    };
    // Nor does it matter what such a track has inside.
    let data = with(&with(sound, b"hdlr", 12, b"meta"), b"minf", 0, b"free");
    // A quarter of the second, to tell it from the other.
    let short = with(sound, b"elst", 12, &250_u32.to_be_bytes());
    let disabled = with(sound, b"tkhd", 7, &[2]);
    let foreign = with(sound, b"mp4a", 0, b"ac-3");
    for (tracks, expected) in [
        (vec![&data[..], picture, &data, sound], Ok(Some(48_000))),
        (vec![picture, &data], Ok(None)),
        (vec![picture, &short, sound], Ok(Some(12_000))),
        (vec![picture, &disabled, &foreign, &short], Ok(Some(12_000))),
        (vec![picture, &disabled], Err(Refusal::Tracks.into())),
        (
            vec![picture, &foreign, &disabled],
            Err(Refusal::Sound(None).into()),
        ),
        (vec![picture, sound, picture], Err(Refusal::Tracks.into())),
        (vec![&data], Err(Refusal::NoPicture.into())),
    ] {
        let mut bytes = bars[..movie + 8 + word(bars, movie + 8).unwrap()].to_vec();
        bytes.extend(tracks.concat());
        let size = u32::try_from(bytes.len() - movie).unwrap();
        bytes[movie..movie + 4].copy_from_slice(&size.to_be_bytes());
        let cancel = AtomicBool::new(false);
        let parsed = Movie::parse(&bytes, &cancel);
        assert_eq!(parsed.map(|m| m.audio.map(|a| a.playable)), expected);
    }
}

/// Edits can trim sound, not extend it past the last packet. The longer
/// track sets the end, including for the presentation budget. Without any
/// edit both play whole.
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
        payload: Payload::Length,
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
    bytes[scale..scale + 4].copy_from_slice(&16_384_u32.to_be_bytes());
    for edits in [video, audio] {
        bytes[edits - 20..edits - 16].copy_from_slice(b"free");
    }
    let movie = Movie::parse(&bytes, &AtomicBool::new(false)).unwrap();
    assert_eq!(movie.timeline.end, 48_000);
    assert_eq!(
        movie.audio.map(|a| (a.start, a.playable)),
        Some((0, 49_024))
    );
}

/// Android gives every file's data a 64-bit size, in the room that others
/// leave with an empty box before it.
#[test]
fn reads_a_64_bit_box_size() {
    let mut bytes = crate::test_decoder::BARS.to_vec();
    let mdat = bytes.windows(4).position(|tag| tag == b"mdat").unwrap() - 4;
    assert_eq!(&bytes[mdat - 8..mdat], b"\0\0\0\x08free");
    let size = u64::try_from(word(&bytes, mdat).unwrap() + 8).unwrap();
    bytes[mdat - 8..mdat].copy_from_slice(b"\0\0\0\x01mdat");
    for (size, valid) in [
        (size, true),
        (size + 1, false),
        (15, false),
        (u64::MAX, false),
    ] {
        bytes[mdat..mdat + 8].copy_from_slice(&size.to_be_bytes());
        let movie = Movie::parse(&bytes, &AtomicBool::new(false));
        assert_eq!(movie.is_ok(), valid, "size {size}");
    }
}

/// Eight pictures at 24 fps span no whole number of milliseconds. The edit's
/// rounding keeps their exact length; only a shorter one cuts the end off.
#[test]
fn rounds_only_the_movie_edit_not_the_frames() {
    let mut bytes = crate::test_decoder::BARS.to_vec();
    let first = |name: &[u8]| bytes.windows(4).position(|tag| tag == name).unwrap();
    let edit = first(b"elst") + 12;
    let scale = first(b"mdhd") + 16;
    let audio = bytes.windows(4).rposition(|tag| tag == b"trak").unwrap();
    bytes[audio..audio + 4].copy_from_slice(b"free");
    for (rate, millis, expected) in [
        (24_u32, 333_u32, 16_000),
        (24, 334, 16_000),
        (24, 335, 16_000),
        (24, 332, 15_936),
        (8, 999, 47_952),
    ] {
        // Each picture in bars.mp4 lasts 2,048 media ticks.
        bytes[scale..scale + 4].copy_from_slice(&(rate * 2048).to_be_bytes());
        bytes[edit..edit + 4].copy_from_slice(&millis.to_be_bytes());
        let result = Movie::parse(&bytes, &AtomicBool::new(false));
        assert_eq!(result.map(|clip| clip.duration), Ok(expected));
    }
}
