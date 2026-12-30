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

/// Unlike desktop's packet decoder, a phone player sees the entire file.
/// Check every track, including alternate audio. This checks the container,
/// not whether the platform can decode the samples.
pub fn accepts(bytes: &[u8]) -> bool {
    bytes.len() <= INPUT_LIMIT && movie(bytes).is_some()
}

fn movie(mut bytes: &[u8]) -> Option<()> {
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
    let mut video = false;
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
            (b"trak", track) => {
                if picture(track)? {
                    if video {
                        return None;
                    }
                    video = true;
                }
            }
            (b"udta", tags) => {
                let [meta] = children(tags, [b"meta"], &[])?;
                let [_, tags] = children(meta.strip_prefix(&[0; 4])?, [b"hdlr", b"ilst"], &[])?;
                let [encoder] = children(tags, [b"\xa9too"], &[])?;
                children(encoder, [b"data"], &[])?;
            }
            _ => return None,
        }
    }
    (header && video && !data.is_empty()).then_some(())
}

fn picture(track: &[u8]) -> Option<bool> {
    let [_, media] = children(track, [b"tkhd", b"mdia"], &[b"edts"])?;
    let [_, handler, info] = children(media, [b"mdhd", b"hdlr", b"minf"], &[])?;
    let [directory, table] = children(info, [b"dinf", b"stbl"], &[b"vmhd", b"smhd"])?;
    let [refs] = children(directory, [b"dref"], &[])?;
    let [url] = children(single_entry(refs)?, [b"url "], &[])?;
    if !self_contained(url) {
        return None;
    }
    let [descriptions, _, _, _, _] = children(
        table,
        [b"stsd", b"stts", b"stsc", b"stsz", b"stco"],
        &[b"stss", b"ctts", b"sgpd", b"sbgp"],
    )?;
    let mut entries = single_entry(descriptions)?;
    let (codec, entry) = next_box(&mut entries)?;
    if !entries.is_empty() || entry.get(6..8)? != [0, 1] {
        return None;
    }
    match (handler.get(8..12)?, codec) {
        (b"vide", b"avc1") => {
            children(entry.get(78..)?, [b"avcC"], &[b"btrt", b"pasp", b"colr"])?;
            Some(true)
        }
        (b"soun", b"mp4a") => {
            children(entry.get(28..)?, [b"esds"], &[b"btrt"])?;
            Some(false)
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
