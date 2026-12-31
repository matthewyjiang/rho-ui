//! Flat MP4 boxes shared by the packet reader and the phone's file admission check.

/// A 30 s high-motion synthetic clip at 12 Mbit/s took 45.2 MB.
pub const INPUT_LIMIT: usize = 48 * 1024 * 1024;
/// Maximum clip length in seconds.
pub const SECONDS: usize = 30;

/// Take one complete box. Size 1 introduces a 64-bit size, as Android writes.
pub fn next_box<'a>(bytes: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let (size, header) = match word(bytes)? {
        1 => (u64::from_be_bytes(bytes.get(8..16)?.try_into().ok()?), 16),
        size => (u64::from(size), 8),
    };
    let (atom, rest) = bytes.split_at_checked(usize::try_from(size).ok()?)?;
    let body = atom.get(header..)?;
    *bytes = rest;
    Some((&atom[4..8], body))
}

fn word(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?))
}

/// A `url ` entry with the self-contained flag and no location payload.
pub fn self_contained(entry: &[u8]) -> bool {
    entry == 1_u32.to_be_bytes()
}

/// Display metadata for an admitted video. It does not decide admission.
#[derive(Debug)]
pub struct Video {
    /// Width divided by height after rotation, if the track header is usable.
    pub aspect: Option<f32>,
}

/// Unlike desktop's packet decoder, a phone player sees the entire file.
/// Check every track, including alternate audio. This checks the container,
/// not whether the platform can decode the samples.
pub fn admit(mut bytes: &[u8]) -> Option<Video> {
    if bytes.len() > INPUT_LIMIT {
        return None;
    }
    let (b"ftyp", brands) = next_box(&mut bytes)? else {
        return None;
    };
    if brands.len() < 8
        || !brands.len().is_multiple_of(4)
        || !matches!(brands.get(..4)?, b"isom" | b"mp41" | b"mp42" | b"iso2")
    {
        return None;
    }
    let [mut movie, data] = children(bytes, [b"moov", b"mdat"], &[b"free", b"skip"])?;
    let mut header = false;
    let mut video = None;
    while !movie.is_empty() {
        match next_box(&mut movie)? {
            (b"mvhd", body) if !header => {
                let scale = word(body.get(12..)?)?;
                let duration = word(body.get(16..)?)?;
                if word(body)? != 0
                    || scale == 0
                    || duration == 0
                    || u64::from(duration) > u64::from(scale) * u64::try_from(SECONDS).ok()?
                {
                    return None;
                }
                header = true;
            }
            (b"trak", track) => match check_track(track)? {
                Track::Picture(track_header) if video.is_none() => video = Some(track_header),
                Track::Picture(_) => return None,
                Track::Sound => {}
            },
            (b"udta", tags) => {
                let [meta] = children(tags, [b"meta"], &[])?;
                let [_, tags] = children(meta.strip_prefix(&[0; 4])?, [b"hdlr", b"ilst"], &[])?;
                check_text_tags(tags)?;
            }
            _ => return None,
        }
    }
    if !header || data.is_empty() {
        return None;
    }
    Some(Video {
        aspect: display_aspect(video?),
    })
}

fn check_text_tags(mut tags: &[u8]) -> Option<()> {
    const TEXT: [&[u8; 4]; 7] = [
        b"\xa9too", b"\xa9nam", b"\xa9ART", b"\xa9alb", b"\xa9day", b"\xa9cmt", b"\xa9gen",
    ];
    let mut seen = [false; TEXT.len()];
    while !tags.is_empty() {
        let (name, item) = next_box(&mut tags)?;
        let index = TEXT.iter().position(|&kind| kind == name)?;
        if seen[index] {
            return None;
        }
        seen[index] = true;
        let [data] = children(item, [b"data"], &[])?;
        let (kind, value) = data.split_first_chunk()?;
        // Any locale, then literal text rather than nested boxes.
        let value = value.get(4..)?;
        let text = match u32::from_be_bytes(*kind) {
            1 => !std::str::from_utf8(value).ok()?.contains('\0'),
            2 => {
                let (units, []) = value.as_chunks() else {
                    return None;
                };
                char::decode_utf16(units.iter().map(|&unit| u16::from_be_bytes(unit)))
                    .all(|c| c.is_ok_and(|c| c != '\0'))
            }
            _ => false,
        };
        if !text {
            return None;
        }
    }
    seen.contains(&true).then_some(())
}

enum Track<'a> {
    Picture(&'a [u8]),
    Sound,
}

fn check_track(track: &[u8]) -> Option<Track<'_>> {
    let [header, media] = children(track, [b"tkhd", b"mdia"], &[b"edts"])?;
    let [_, handler, info] = children(media, [b"mdhd", b"hdlr", b"minf"], &[])?;
    let [directory, table] = children(info, [b"dinf", b"stbl"], &[b"vmhd", b"smhd"])?;
    let [refs] = children(directory, [b"dref"], &[])?;
    let [url] = children(single_entry(refs)?, [b"url "], &[])?;
    if !self_contained(url) {
        return None;
    }
    let sample_table = |offsets| {
        children(
            table,
            [b"stsd", b"stts", b"stsc", b"stsz", offsets],
            &[b"stss", b"ctts", b"sgpd", b"sbgp"],
        )
    };
    let [descriptions, _, _, _, _] = sample_table(b"stco").or_else(|| sample_table(b"co64"))?;
    let mut entries = single_entry(descriptions)?;
    let (codec, entry) = next_box(&mut entries)?;
    if !entries.is_empty() || entry.get(6..8)? != [0, 1] {
        return None;
    }
    match (handler.get(8..12)?, codec) {
        (b"vide", b"avc1") => {
            children(entry.get(78..)?, [b"avcC"], &[b"btrt", b"pasp", b"colr"])?;
            Some(Track::Picture(header))
        }
        (b"soun", b"mp4a") => {
            children(entry.get(28..)?, [b"esds"], &[b"btrt"])?;
            Some(Track::Sound)
        }
        _ => None,
    }
}

fn single_entry(body: &[u8]) -> Option<&[u8]> {
    body.strip_prefix(&[0, 0, 0, 0, 0, 0, 0, 1])
}

/// Require each named box exactly once and reject unknown siblings.
fn children<'a, const N: usize>(
    mut bytes: &'a [u8],
    required: [&[u8; 4]; N],
    optional: &[&[u8; 4]],
) -> Option<[&'a [u8]; N]> {
    let mut found = [None; N];
    while !bytes.is_empty() {
        let (name, body) = next_box(&mut bytes)?;
        if let Some(i) = required.iter().position(|&kind| kind == name) {
            if found[i].replace(body).is_some() {
                return None;
            }
        } else {
            if !optional.iter().any(|&kind| kind == name) {
                return None;
            }
            if name == b"edts" {
                children(body, [b"elst"], &[])?;
            }
        }
    }
    let mut result = [&[][..]; N];
    for (slot, body) in result.iter_mut().zip(found) {
        *slot = body?;
    }
    Some(result)
}

// tkhd uses a 3×3 transform followed by 16.16 display dimensions.
// A translation moves the origin, not the displayed width or height.
fn display_aspect(header: &[u8]) -> Option<f32> {
    const ONE: i32 = 1 << 16;
    const NEG: i32 = -ONE;
    let start = match header.first()? {
        0 => 40,
        1 => 52,
        _ => return None,
    };
    let (words, []) = header.get(start..)?.as_chunks::<4>() else {
        return None;
    };
    let words: [[u8; 4]; 11] = words.try_into().ok()?;
    let [a, b, perspective_x, c, d, perspective_y, _, _, scale, width, height] =
        words.map(i32::from_be_bytes);
    if (perspective_x, perspective_y, scale) != (0, 0, 1 << 30) {
        return None;
    }
    let (width, height) = match (a, b, c, d) {
        (ONE, 0, 0, ONE) | (NEG, 0, 0, NEG) => (width, height),
        (0, ONE, NEG, 0) | (0, NEG, ONE, 0) => (height, width),
        _ => return None,
    };
    // Keep layout hints within an 8K frame and four-to-one panorama.
    let dimension = |value: i32| {
        if value % ONE != 0 {
            return None;
        }
        let pixels = u16::try_from(value / ONE).ok()?;
        (1..=8192).contains(&pixels).then_some(f32::from(pixels))
    };
    let aspect = dimension(width)? / dimension(height)?;
    (0.25..=4.).contains(&aspect).then_some(aspect)
}
