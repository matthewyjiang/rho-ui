//! File admission only: no player or resolver receives these bytes.

use rho_ui_mp4::admit;

fn accepts(bytes: &[u8]) -> bool {
    admit(bytes).is_some()
}

const BARS: &[u8] = include_bytes!("../../rho-ui-media/tests/bars.mp4");

fn at(bytes: &[u8], kind: &[u8]) -> usize {
    bytes
        .windows(4)
        .position(|tag| tag == kind)
        .expect("fixture box")
}

fn external(mut bytes: Vec<u8>, track: usize) -> Vec<u8> {
    let location = b"https://example.invalid/clip.mp4\0";
    let url = track + at(&bytes[track..], b"url ");
    for name in [
        b"moov", b"trak", b"mdia", b"minf", b"dinf", b"dref", b"url ",
    ] {
        let start = if name == b"moov" { 0 } else { track };
        let end = start + at(&bytes[start..], name);
        let field = &mut bytes[end - 4..end];
        let size = u32::from_be_bytes(field[..].try_into().expect("four-byte box size"));
        field.copy_from_slice(
            &(size + u32::try_from(location.len()).expect("short location")).to_be_bytes(),
        );
    }
    bytes[url + 7] = 0;
    bytes.splice(url + 8..url + 8, location.iter().copied());
    bytes
}

#[test]
fn checks_the_picture_and_even_the_audio_desktop_skips() {
    assert!(accepts(BARS));
    assert!(!accepts(&external(BARS.to_vec(), at(BARS, b"trak"))));

    let mut alternate = BARS.to_vec();
    let movie = at(BARS, b"moov") - 4;
    let sound = BARS.windows(4).rposition(|tag| tag == b"trak").unwrap() - 4;
    let length = usize::try_from(u32::from_be_bytes(
        BARS[sound..sound + 4].try_into().unwrap(),
    ))
    .unwrap();
    let track = &BARS[sound..sound + length];
    alternate.extend_from_slice(track);
    let size = u32::try_from(alternate.len() - movie).unwrap();
    alternate[movie..movie + 4].copy_from_slice(&size.to_be_bytes());
    assert!(accepts(&alternate));
    assert!(!accepts(&external(alternate, BARS.len())));
}

#[test]
fn an_mp4_name_does_not_admit_a_playlist_or_another_container() {
    assert!(!accepts(b"#EXTM3U\n#EXT-X-ENDLIST\n"));
    assert!(!accepts(&BARS[..BARS.len() - 1]));
    for extra in [b"moov", b"rmra", b"moof", b"mvex"] {
        let mut bytes = BARS.to_vec();
        bytes.extend(8_u32.to_be_bytes());
        bytes.extend(extra);
        assert!(!accepts(&bytes));
    }
}

#[test]
fn bounds_the_declared_movie_duration_and_input_bytes() {
    let mut clip = BARS.to_vec();
    let scale = at(BARS, b"mvhd") + 16;
    clip[scale..scale + 4].copy_from_slice(&1000_u32.to_be_bytes());
    for (ticks, ok) in [(0_u32, false), (30_001, false), (30_000, true)] {
        clip[scale + 4..scale + 8].copy_from_slice(&ticks.to_be_bytes());
        assert_eq!(accepts(&clip), ok);
    }
    let padding = 48 * 1024 * 1024 - clip.len();
    clip.extend(u32::try_from(padding).unwrap().to_be_bytes());
    clip.extend(b"free");
    clip.resize(clip.len() + padding - 8, 0);
    assert!(accepts(&clip));
    clip.extend(b"\0\0\0\x08free");
    assert!(!accepts(&clip));
}

/// Phone clips can be stored sideways. A bad layout hint must not change admission.
#[test]
fn display_shape_follows_the_video_track() {
    let shape = |version: u8, matrix: [i32; 4], width: i32, height: i32| {
        let mut bytes = BARS.to_vec();
        let header = at(&bytes, b"tkhd") + 4;
        bytes[header] = version;
        let mut start = header + 40;
        if version == 1 {
            for tag in [b"moov", b"trak", b"tkhd"] {
                let end = at(&bytes, tag);
                let size = &mut bytes[end - 4..end];
                let len = u32::from_be_bytes(size[..].try_into().unwrap());
                size.copy_from_slice(&(len + 12).to_be_bytes());
            }
            bytes.splice(start..start, [0; 12]);
            start += 12;
        }
        let [a, b, c, d] = matrix;
        for (index, value) in [
            (0, a),
            (1, b),
            (3, c),
            (4, d),
            (6, height),
            (7, width),
            (9, width),
            (10, height),
        ] {
            let at = start + index * 4;
            bytes[at..at + 4].copy_from_slice(&(value << 16).to_be_bytes());
        }
        admit(&bytes).expect("the same local tracks").aspect
    };
    let upright = [1, 0, 0, 1];
    for version in [0, 1] {
        assert_eq!(shape(version, upright, 1920, 1080), Some(16. / 9.));
        assert_eq!(shape(version, upright, 1080, 1920), Some(9. / 16.));
        for rotation in [[0, 1, -1, 0], [0, -1, 1, 0]] {
            assert_eq!(shape(version, rotation, 1920, 1080), Some(9. / 16.));
        }
    }
    assert_eq!(shape(0, [1, 1, 0, 1], 640, 480), None);
    assert_eq!(shape(2, upright, 640, 480), None);
    for (w, h) in [(0, 720), (1280, 0), (16384, 16384), (1, 1920)] {
        assert_eq!(shape(1, upright, w, h), None);
    }
}

#[test]
fn requires_one_chunk_offset_table_per_track() {
    let mut clip = BARS.to_vec();
    let offsets = at(BARS, b"stco");
    let optional = at(BARS, b"stss");
    clip[offsets..offsets + 4].copy_from_slice(b"ctts");
    assert!(!accepts(&clip));
    clip[offsets..offsets + 4].copy_from_slice(b"co64");
    assert!(accepts(&clip));
    for extra in [b"stco", b"co64"] {
        clip[optional..optional + 4].copy_from_slice(extra);
        assert!(!accepts(&clip));
    }
}

#[test]
fn accepts_text_metadata_but_not_binary_or_nested_boxes() {
    let tag = at(BARS, b"\xa9too");
    let data = tag + 8;
    let room = usize::try_from(u32::from_be_bytes(
        BARS[data - 4..data].try_into().expect("four-byte box size"),
    ))
    .expect("short tag")
        - 16;
    let tagged = |kind: u8, locale: u32, value: &[u8]| {
        let mut clip = BARS.to_vec();
        clip[tag..tag + 4].copy_from_slice(b"\xa9nam");
        clip[data + 7] = kind;
        clip[data + 8..data + 12].copy_from_slice(&locale.to_be_bytes());
        clip.splice(data + 12..data + 12 + room, value.iter().copied());
        for name in [b"moov", b"udta", b"meta", b"ilst", b"\xa9nam", b"data"] {
            let end = at(BARS, if name == b"\xa9nam" { b"\xa9too" } else { name });
            let field = &mut clip[end - 4..end];
            let size = u32::from_be_bytes(field[..].try_into().expect("four-byte box size"));
            let size = usize::try_from(size).expect("small box") - room + value.len();
            field.copy_from_slice(&u32::try_from(size).expect("small box").to_be_bytes());
        }
        accepts(&clip)
    };
    let wide = "Rotor \u{1f680}"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect::<Vec<_>>();
    for (kind, locale, value, ok) in [
        (1, 0, &b"Rotor"[..], true),
        (1, 0x409, b"Rotor", true),
        (2, 0, &wide, true),
        (2, 0x409, &wide, true),
        (13, 0, b"JPEG", false),
        (1, 0, b"\xff", false),
        (1, 0, b"\0\0\0\x0cdata1234", false),
        (2, 0, b"\0\0\0\x0cdata1234", false),
        (2, 0, b"\0ab", false),
        (2, 0, b"\xd8\0", false),
    ] {
        assert_eq!(tagged(kind, locale, value), ok, "{kind} {locale} {value:?}");
    }
}
