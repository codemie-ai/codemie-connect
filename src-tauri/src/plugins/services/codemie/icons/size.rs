//! How wide and high a picture is, by its head and without decoding it. A small file can hold a huge
//! picture, and whoever draws it pays for every point of it.
//!
//! This has to understand a head as browsers do. Where it can't be sure of that, the picture has no
//! size, and is none.

/// The most an icon has on a side.
const MOST: u32 = 4096;

/// The most passes a JPEG is drawn in; programs make about ten. Each goes over the whole picture, also
/// one of 29 bytes that changes nothing, so a small file could keep a window busy for minutes.
const PASSES: usize = 32;

/// Whether a picture of this type (`files::drawn`) is no larger than an icon may be.
pub(super) fn is_fair(kind: &str, bytes: &[u8]) -> bool {
    of(kind, bytes).is_some_and(|(wide, high)| wide <= MOST && high <= MOST)
}

/// How wide and high a picture of this type is, in points.
pub(in super::super) fn of(kind: &str, bytes: &[u8]) -> Option<(u32, u32)> {
    let size = match kind {
        "image/png" => png(bytes),
        "image/jpeg" => jpeg(bytes),
        "image/gif" => gif(bytes),
        "image/webp" => webp(bytes),
        _ => None,
    };
    size.filter(|(wide, high)| *wide > 0 && *high > 0)
}

/// The number in these bytes, the highest of them first.
fn down(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |n, b| n << 8 | u32::from(*b))
}

/// The number in these bytes, the lowest of them first.
fn up(bytes: &[u8]) -> u32 {
    bytes.iter().rev().fold(0, |n, b| n << 8 | u32::from(*b))
}

/// Its first part says it, and has to be the first.
fn png(b: &[u8]) -> Option<(u32, u32)> {
    if b.get(8..16)? != b"\0\0\0\rIHDR" {
        return None;
    }
    Some((down(b.get(16..20)?), down(b.get(20..24)?)))
}

/// The part that begins the picture says it. In front of that one are tables, notes and whole
/// smaller pictures, each in a part that says how long it is.
fn jpeg(b: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        if *b.get(at)? != 0xff {
            return None;
        }
        while *b.get(at)? == 0xff {
            at += 1;
        }
        let long = down(b.get(at + 1..at + 3)?);
        match b[at] {
            0xc4 | 0xcc | 0xdb | 0xdd | 0xe0..=0xef | 0xfe if long >= 2 => at += 1 + long as usize,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                // Every pass begins with these two bytes, and a pass never has them inside. All that
                // follows is looked through, notes too, so none can hide: rather a picture with
                // much else behind it is refused. What stood in front, a small picture say, was
                // passed over and doesn't count.
                let two = b[at..].windows(2);
                if two.filter(|two| two == b"\xff\xda").count() > PASSES {
                    return None;
                }
                return Some((down(b.get(at + 6..at + 8)?), down(b.get(at + 4..at + 6)?)));
            }
            _ => return None,
        }
    }
}

/// The file says a size, and its first picture another one: where that is larger, browsers go by it.
fn gif(b: &[u8]) -> Option<(u32, u32)> {
    let whole = (up(b.get(6..8)?), up(b.get(8..10)?));
    let about = *b.get(10)?;
    let colours = if about < 0x80 { 0 } else { 6 << (about & 7) };
    let mut at = 13 + colours;
    while *b.get(at)? == b'!' {
        // Some browsers read four bytes here, however many it says there are.
        if b.get(at + 1..at + 3)?[0] == 0xf9 && b[at + 2] != 4 {
            return None;
        }
        at += 2;
        while *b.get(at)? != 0 {
            at += 1 + usize::from(b[at]);
        }
        at += 1;
    }
    let first = b.get(at..at + 9).filter(|first| first[0] == b',')?;
    let (left, top) = (up(&first[1..3]), up(&first[3..5]));
    let (wide, high) = (up(&first[5..7]), up(&first[7..9]));
    Some((whole.0.max(left + wide), whole.1.max(top + high)))
}

/// Each of its three forms says it in its first part, and what follows has to agree.
fn webp(b: &[u8]) -> Option<(u32, u32)> {
    const SIDE: u32 = 0x3fff;
    match b.get(12..16)? {
        b"VP8 " if b.get(23..26)? == [0x9d, 0x01, 0x2a] => {
            Some((up(b.get(26..28)?) & SIDE, up(b.get(28..30)?) & SIDE))
        }
        b"VP8L" if *b.get(20)? == 0x2f => {
            let both = up(b.get(21..25)?);
            Some(((both & SIDE) + 1, (both >> 14 & SIDE) + 1))
        }
        b"VP8X" => Some((up(b.get(24..27)?) + 1, up(b.get(27..30)?) + 1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;

    fn size(bytes: &[u8]) -> Option<(u32, u32)> {
        match super::super::files::drawn(bytes).unwrap() {
            "image/png" => png(bytes),
            "image/jpeg" => jpeg(bytes),
            "image/gif" => gif(bytes),
            _ => webp(bytes),
        }
    }

    /// Whole ones, or their beginnings, as programs make them.
    #[test]
    fn a_real_picture_has_its_size() {
        for (picture, want) in [
            // PNG, with one of its parts.
            ("iVBORw0KGgoAAAANSUhEUgAAAGAAAAAwCAYAAADuFn/P", (96, 48)),
            // JPEG, with three notes in front.
            ("/9j/4AAQSkZJRgABAQAASABIAAD/4QBMRXhpZgAATU0AKgAAAAgAAYdpAAQAAAABAAAAGgAAAAAAA6ABAAMAAAABAAEAAKACAAQAAAABAAAAIKADAAQAAAABAAAAGAAAAAD/7QA4UGhvdG9zaG9wIDMuMAA4QklNBAQAAAAAAAA4QklNBCUAAAAAABDUHYzZjwCyBOmACZjs+EJ+/8AAEQgAGAAgAwEiAAIRAQMRAf8A", (32, 24)),
            // GIF, moving and still.
            ("R0lGODdhIAAYAJEAAAAAAChutP///wAAACH5BAQAAAAALAAAAAAgABgAAAIajI+py+0Po5y02g==", (32, 24)),
            ("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7", (1, 1)),
            // WebP: with losses, without, and with more parts.
            ("UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA", (1, 1)),
            ("UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==", (1, 1)),
            (
                "UklGRkoAAABXRUJQVlA4WAoAAAAQAAAAAAAAAAAAQUxQSAwAAAARBxAR/Q9ERP8DAABWUDggGAAAABQBAJ0BKgEAAQAAAP4AAA3AAP7mtQAAAA==",
                (1, 1),
            ),
        ] {
            let bytes = STANDARD.decode(picture).unwrap();
            assert_eq!(size(&bytes), Some(want), "{picture}");
            // Cut anywhere, it has the same size or none.
            for end in 12..bytes.len() {
                let cut = size(&bytes[..end]);
                assert!(cut.is_none() || cut == Some(want), "{picture} {end}");
            }
        }
    }

    #[test]
    fn a_large_picture_is_found_out() {
        let png = |wide: u32, high: u32| {
            let head = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
            [&head[..], &wide.to_be_bytes(), &high.to_be_bytes(), b"rest"].concat()
        };
        for (wide, high, fair) in [
            (1, 1, true),
            (4096, 4096, true),
            (4097, 1, false),
            (1, 4097, false),
            (0, 1, false),
            (1, 0, false),
            (u32::MAX, u32::MAX, false),
        ] {
            assert_eq!(
                is_fair("image/png", &png(wide, high)),
                fair,
                "{wide} {high}"
            );
        }
        let mut late = png(9, 9);
        late.splice(8..8, *b"\0\0\0\0tEXt\0\0\0\0");
        assert!(!is_fair("image/png", &late));

        // A small picture stands in a note, and the large one behind it.
        let small = b"\xff\xd8\xff\xc0\0\x0b\x08\0\x01\0\x01";
        let note = [b"\xff\xe1\0\x0d", &small[..]].concat();
        let jpeg = |parts: &[&[u8]]| [b"\xff\xd8", &parts.concat()[..], b"rest"].concat();
        let begins = |kind: u8, side: [u8; 2]| {
            [
                &[0xff, kind, 0, 11, 8][..],
                &side,
                &[0, 9],
                &[1, 1, 0x11, 0],
            ]
            .concat()
        };
        let size = |bytes: &[u8]| super::jpeg(bytes);
        assert_eq!(size(&jpeg(&[&note, &begins(0xc0, [0, 7])])), Some((9, 7)));
        assert_eq!(
            size(&jpeg(&[&note, b"\xff\xff", &begins(0xc2, [0xff, 0xff])])),
            Some((9, 65535))
        );
        for none in [
            &jpeg(&[&note]),
            // A table isn't the beginning, and a part can't be shorter than its length.
            &jpeg(&[b"\xff\xc4\0\x01", &begins(0xc0, [0, 7])]),
            &jpeg(&[b"\0", &begins(0xc0, [0, 7])]),
            &jpeg(&[b"\xff\0", &begins(0xc0, [0, 7])]),
            &jpeg(&[b"\xff\xda\0\x02", &begins(0xc0, [0, 7])]),
        ] {
            assert_eq!(size(none), None, "{none:x?}");
        }

        // Its passes: a table before each, and data that has `ff` in it as programs write that.
        let pass =
            |begins: &[u8]| [b"\xff\xc4\0\x02", begins, b"\0\x02\x11\xff\0\xda\xff\xd0"].concat();
        let begins = begins(0xc2, [0, 7]);
        let drawn = |front: &[u8], passes: &[u8], times| {
            size(&jpeg(&[front, &begins, &passes.repeat(times)]))
        };
        let plain = pass(b"\xff\xda");
        assert_eq!(drawn(b"", &plain, 32), Some((9, 7)));
        assert_eq!(drawn(b"", &plain, 33), None);
        assert_eq!(drawn(b"", &pass(b"\xff\xff\xda"), 33), None);
        // One that stands in a note counts behind the size, and not in front of it.
        let inside = [b"\xff\xfe\0\x04\xff\xda", &plain[..]].concat();
        assert_eq!(drawn(b"", &inside, 17), None);
        let small = [b"\xff\xe1\x01\x02", &b"\xff\xda".repeat(128)[..]].concat();
        assert_eq!(drawn(&small, &plain, 32), Some((9, 7)));

        // The file says 1 by 1, and its first picture is another one.
        let gif = |more: &[u8], first: [u16; 4]| {
            let first = first.map(u16::to_le_bytes).concat();
            [
                b"GIF89a\x01\0\x01\0\x80\0\0colors",
                more,
                b",",
                &first,
                b"\0rest",
            ]
            .concat()
        };
        let (control, note) = (b"!\xf9\x04\0\0\0\0\0", b"!\xfe\x03abc\x02de\0");
        let more = [&control[..], note].concat();
        assert_eq!(super::gif(&gif(&more, [0, 0, 1, 1])), Some((1, 1)));
        assert_eq!(super::gif(&gif(&more, [0, 0, 65535, 9])), Some((65535, 9)));
        assert_eq!(super::gif(&gif(b"", [4096, 0, 1, 1])), Some((4097, 1)));
        // Where one browser sees a picture and another one a note.
        assert_eq!(super::gif(&gif(b"!\xf9\x01\0\0", [0, 0, 1, 1])), None);
        assert_eq!(super::gif(&gif(b"\0", [0, 0, 1, 1])), None);

        let webp = |part: &[u8]| [b"RIFF\0\0\0\0WEBP", part, b"rest"].concat();
        let lossy = b"VP8 \0\0\0\0\0\0\0\x9d\x01\x2a\xff\xff\x02\x40";
        assert_eq!(super::webp(&webp(lossy)), Some((16383, 2)));
        let exact = b"VP8L\0\0\0\0\x2f\xff\xff\xff\xff";
        assert_eq!(super::webp(&webp(exact)), Some((16384, 16384)));
        let more = b"VP8X\0\0\0\0\0\0\0\0\xff\xff\xff\0\0\x01";
        assert_eq!(super::webp(&webp(more)), Some((1 << 24, 65537)));
        for none in [
            &b"ICCP\0\0\0\0"[..],
            b"VP8 \0\0\0\0\0\0\0\x9d\x01\x2b\x01\0\x01\0",
            b"VP8L\0\0\0\0\x2e\0\0\0\0",
        ] {
            assert_eq!(super::webp(&webp(none)), None);
        }
    }
}
