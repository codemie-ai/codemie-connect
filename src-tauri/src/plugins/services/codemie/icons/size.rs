//! How wide and high a picture is, by its head and without decoding it. A small file can hold a huge
//! picture, and whoever draws it pays for every point of it.
//!
//! This has to understand a head as browsers do. Where it can't be sure of that, the picture has no
//! size, and is none. And only what was measured is shown (`Picture`).
use base64::engine::general_purpose::STANDARD;
use base64::Engine;

/// The most an icon has on a side.
const MOST: u32 = 4096;

/// The most passes a JPEG is drawn in; programs make about ten. Each goes over the whole picture, also
/// one of 29 bytes that changes nothing, so a small file could keep a window busy for minutes.
const PASSES: usize = 32;

/// The name of the part of a JPEG that says where other pictures lie in the file: phones put one there
/// with what a bright screen adds.
const OTHERS: &[u8] = b"MPF\0";

/// A picture to be shown. Nobody gets at its bytes in another way than as they were measured.
pub(in super::super) struct Picture {
    kind: &'static str,
    bytes: Vec<u8>,
    /// How wide and high it is, in points.
    pub size: (u32, u32),
}

impl Picture {
    /// The one in `bytes`, of this type (`files::drawn`); `None`: they don't say how large it is, or
    /// not clearly.
    pub fn of(kind: &'static str, mut bytes: Vec<u8>) -> Option<Picture> {
        let size = match kind {
            "image/png" => png(&bytes),
            "image/jpeg" => jpeg(&mut bytes),
            "image/gif" => gif(&bytes),
            "image/webp" => webp(&bytes),
            _ => None,
        };
        let size = size.filter(|(wide, high)| *wide > 0 && *high > 0)?;
        // Icons are kept, and counted by their length.
        bytes.shrink_to_fit();
        Some(Picture { kind, bytes, size })
    }

    /// Whether it is no larger than an icon may be.
    pub fn is_icon(&self) -> bool {
        self.size.0.max(self.size.1) <= MOST
    }

    /// How many bytes it has.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// The `src` of an `<img>`.
    pub fn src(&self) -> String {
        format!("data:{};base64,{}", self.kind, STANDARD.encode(&self.bytes))
    }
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

/// The part that begins the picture says it. Around that one are tables, notes and whole smaller
/// pictures, each in a part that says how long it is, and behind it the passes, whose data ends where
/// the next part begins. Of two beginnings browsers don't all take the same, so there may be only one.
/// What stands behind the end of the picture, a video say, is no part of it and is cut off. Another
/// picture could lie there, or in a note, of any size and drawn too: nobody finds it any more when
/// the part that says where it is has lost its name.
fn jpeg(b: &mut Vec<u8>) -> Option<(u32, u32)> {
    let (mut size, mut passes) = (None, 0);
    let mut at = 2;
    loop {
        if *b.get(at)? != 0xff {
            return None;
        }
        // It may stand there more than once.
        while *b.get(at)? == 0xff {
            at += 1;
        }
        let kind = b[at];
        if kind == 0xd9 && passes > 0 {
            b.truncate(at + 1);
            return size;
        }
        let long = down(b.get(at + 1..at + 3)?) as usize;
        match kind {
            _ if long < 2 => return None,
            0xe2 => {
                let inside = b.get_mut(at + 3..at + 1 + long)?;
                if inside.starts_with(OTHERS) {
                    inside[..OTHERS.len()].fill(0);
                }
            }
            0xc4 | 0xcc | 0xdb | 0xdd | 0xe0..=0xef | 0xfe => {}
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf if size.is_none() => {
                size = Some((down(b.get(at + 6..at + 8)?), down(b.get(at + 4..at + 6)?)));
            }
            0xda if size.is_some() && passes < PASSES => passes += 1,
            // Among them the marks that have no length, and one that says the height later on.
            _ => return None,
        }
        at += 1 + long;
        if kind == 0xda {
            // In its data `ff` is followed by a zero, or it is a mark between two stretches.
            let mut data = b.get(at..)?.windows(2);
            let ends = |two: &[u8]| two[0] == 0xff && !matches!(two[1], 0 | 0xd0..=0xd7 | 0xff);
            match data.position(ends) {
                Some(on) => at += on,
                // Browsers draw what there is of it.
                None => return size,
            }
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

    fn picture(bytes: &[u8]) -> Option<Picture> {
        Picture::of(super::super::files::drawn(bytes)?, bytes.to_vec())
    }

    fn size(bytes: &[u8]) -> Option<(u32, u32)> {
        picture(bytes).map(|picture| picture.size)
    }

    /// Whole ones, or their beginnings, as programs make them.
    #[test]
    fn a_real_picture_has_its_size() {
        for (picture, want) in [
            // PNG, with one of its parts.
            ("iVBORw0KGgoAAAANSUhEUgAAAGAAAAAwCAYAAADuFn/P", (96, 48)),
            // JPEG, with three notes in front, and a pass of our own.
            ("/9j/4AAQSkZJRgABAQAASABIAAD/4QBMRXhpZgAATU0AKgAAAAgAAYdpAAQAAAABAAAAGgAAAAAAA6ABAAMAAAABAAEAAKACAAQAAAABAAAAIKADAAQAAAABAAAAGAAAAAD/7QA4UGhvdG9zaG9wIDMuMAA4QklNBAQAAAAAAAA4QklNBCUAAAAAABDUHYzZjwCyBOmACZjs+EJ+/8AAEQgAGAAgAwEiAAIRAQMRAf/EAAQAAP/aAAwDAQACEQMRAD8AEv8ANP/QVv/Z", (32, 24)),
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
                picture(&png(wide, high)).is_some_and(|picture| picture.is_icon()),
                fair,
                "{wide} {high}"
            );
        }
        let mut late = png(9, 9);
        late.splice(8..8, *b"\0\0\0\0tEXt\0\0\0\0");
        assert_eq!(size(&late), None);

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

    /// Every way through a JPEG that could end at another size than the one it is drawn in.
    #[test]
    fn a_jpeg_has_one_size_wherever_it_is_said() {
        let begins = |kind: u8, high: u16| {
            let high = high.to_be_bytes();
            [&[0xff, kind, 0, 11, 8][..], &high, &[0, 9, 1, 1, 0x11, 0]].concat()
        };
        let (small, large) = (begins(0xc0, 7), begins(0xc2, 10_000));
        let (small, large) = (&small[..], &large[..]);
        // Data has `ff` in it as programs write that, and marks between its stretches.
        let pass = &b"\xff\xda\0\x08\x01\x01\0\0\x3f\0\x11\xff\0\xda\xff\xd0\x22\xff\xff\0"[..];
        let end = &b"\xff\xd9"[..];
        let table = &b"\xff\xc4\0\x04\0\0"[..];
        let note = |inside: &[u8]| {
            let long = (inside.len() as u16 + 2).to_be_bytes();
            [b"\xff\xe1", &long[..], inside].concat()
        };
        let other = note(&[b"\xff\xd8", large, pass, end].concat());
        let other = &other[..];
        let passes = |times| [table, pass].concat().repeat(times);
        let is = Some((9, 7));
        let mut wrong = Vec::new();
        for (what, parts, want) in [
            ("plain", vec![small, pass, end], is),
            ("a note with another one", vec![other, small, pass, end], is),
            ("the same behind it", vec![small, other, pass, end], is),
            (
                "the same after a pass",
                vec![small, pass, other, pass, end],
                is,
            ),
            (
                "one and a half marks",
                vec![b"\xff\xff", small, b"\xff", pass, b"\xff\xff", end],
                is,
            ),
            (
                "a table and an interval",
                vec![small, pass, table, b"\xff\xdd\0\x04\0\x09", pass, end],
                is,
            ),
            (
                "another file behind it",
                vec![small, pass, end, b"\xff\xd8", large, pass, end],
                is,
            ),
            (
                "a video behind it",
                vec![small, pass, end, &b"\xff\xda\0\x02odd".repeat(300_000)],
                is,
            ),
            (
                "notes that look like passes",
                vec![small, &note(&b"\xff\xda".repeat(99)), pass, end],
                is,
            ),
            ("cut in a pass", vec![small, pass], is),
            ("cut in a mark", vec![small, pass, b"\xff"], is),
            ("32 passes", vec![small, &passes(32), end], is),
            // Browsers don't agree on which one counts.
            ("the larger last", vec![small, large, pass, end], None),
            ("the larger first", vec![large, small, pass, end], None),
            (
                "the larger after a pass",
                vec![small, pass, large, pass, end],
                None,
            ),
            ("the same, and no pass", vec![small, pass, large, end], None),
            (
                "the same, in a mark",
                vec![small, pass, b"\xff", large, pass, end],
                None,
            ),
            (
                "odd bytes and the larger",
                vec![small, b"odd", large, pass, end],
                None,
            ),
            ("33 passes", vec![small, &passes(33), end], None),
            (
                "33, with longer marks",
                vec![small, &[b"\xff", pass].concat().repeat(33), end],
                None,
            ),
            (
                "its height later",
                vec![small, pass, b"\xff\xdc\0\x04\x27\x10", end],
                None,
            ),
            (
                "its height in front",
                vec![b"\xff\xdc\0\x04\0\x07", small, pass, end],
                None,
            ),
            ("no height", vec![&begins(0xc0, 0), pass, end], None),
            ("no picture", vec![other], None),
            ("no pass", vec![small, end], None),
            ("a pass first", vec![pass, small, pass, end], None),
            ("cut before a pass", vec![small], None),
            ("cut in the head of a pass", vec![small, &pass[..7]], None),
            ("cut in a table", vec![small, pass, &table[..5]], None),
            // A part is never shorter than its length, and these have none.
            (
                "a short table",
                vec![b"\xff\xc4\0\x01", small, pass, end],
                None,
            ),
            ("a short pass", vec![small, b"\xff\xda\0\x01", end], None),
            ("a zero", vec![b"\0", small, pass, end], None),
            ("a mark of data", vec![b"\xff\0", small, pass, end], None),
            (
                "a mark without a length",
                vec![small, b"\xff\x01", pass, end],
                None,
            ),
            (
                "a second beginning",
                vec![b"\xff\xd8", small, pass, end],
                None,
            ),
        ] {
            let picture = [&b"\xff\xd8"[..], &parts.concat()].concat();
            let got = size(&picture);
            if got != want {
                wrong.push((what, got));
            }
        }
        assert_eq!(wrong, []);
    }

    /// However it is made, every byte is looked at once.
    #[test]
    fn a_long_jpeg_takes_no_longer_than_its_length() {
        const LONG: usize = 8 * 1024 * 1024;
        let begins = b"\xff\xd8\xff\xc0\0\x0b\x08\0\x07\0\x09\x01\x01\x11\0";
        let (done, is_done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (front, again) in [
                (&b""[..], &b"\xff"[..]),
                (b"", b"\xff\xe1\0\x02"),
                (b"\xff\xda\0\x02", b"\xff"),
                (b"\xff\xda\0\x02", b"\xff\0"),
                (b"\xff\xda\0\x02", b"\xff\xd0"),
                (b"\xff\xda\0\x02", b"\xff\xe1\0\x02"),
                (b"\xff\xda\0\x02\xff\xd9", b"\xff\xda"),
                (b"", b"\xff\xda\0\x02"),
            ] {
                let picture = [begins, front, &again.repeat(LONG / again.len())].concat();
                size(&picture);
            }
            let _ = done.send(());
        });
        let wait = std::time::Duration::from_secs(60);
        is_done.recv_timeout(wait).expect("it takes too long");
    }

    /// A second picture in the file is drawn too, on a bright screen, and nobody measured that one.
    #[test]
    fn a_jpeg_is_shown_without_what_else_is_in_its_file() {
        let part = |kind: u8, inside: &[u8]| {
            let long = (inside.len() as u16 + 2).to_be_bytes();
            [&[0xff, kind][..], &long, inside].concat()
        };
        let small = &b"\xff\xc0\0\x0b\x08\0\x07\0\x09\x01\x01\x11\0"[..];
        let large = &b"\xff\xc2\0\x0b\x08\x27\x10\x27\x10\x01\x01\x11\0"[..];
        let pass = &b"\xff\xda\0\x08\x01\x01\0\0\x3f\0\x11\xff\0\x22\xff\xd0\x33"[..];
        let end = &b"\xff\xd9"[..];
        let map = &[b"\xff\xd8", large, pass, end].concat()[..];
        let says = &part(0xe2, b"MPF\0MM\0*and where")[..];
        let blank = &part(0xe2, b"\0\0\0\0MM\0*and where")[..];
        let note = &part(0xfe, map)[..];
        let colours = &part(0xe2, b"ICC_PROFILE\0\x01\x01MPF\0")[..];
        let others = &[part(0xe1, b"MPF\0"), part(0xe2, b"MPF"), part(0xe2, b"")].concat()[..];
        let video = &b"\0\0\0\x18ftypmp42\xff\xda\xff\xd9".repeat(9)[..];
        let mut wrong = Vec::new();
        for (what, came, shown) in [
            ("plain", vec![small, pass, end], vec![small, pass, end]),
            (
                "a map behind it",
                vec![says, small, pass, end, map],
                vec![blank, small, pass, end],
            ),
            (
                "one in a note",
                vec![says, note, small, pass, end],
                vec![blank, note, small, pass, end],
            ),
            (
                "said between two passes",
                vec![small, pass, says, pass, end, map],
                vec![small, pass, blank, pass, end],
            ),
            (
                "said twice",
                vec![says, small, says, pass, end, map],
                vec![blank, small, blank, pass, end],
            ),
            (
                "a longer mark in front",
                vec![b"\xff\xff", says, small, pass, b"\xff", end, map],
                vec![b"\xff\xff", blank, small, pass, b"\xff", end],
            ),
            (
                "its colours",
                vec![colours, small, pass, end],
                vec![colours, small, pass, end],
            ),
            (
                "other parts",
                vec![others, small, pass, end],
                vec![others, small, pass, end],
            ),
            (
                "a video behind it",
                vec![small, pass, end, video],
                vec![small, pass, end],
            ),
            ("cut in a pass", vec![small, pass], vec![small, pass]),
            (
                "cut, with a map",
                vec![says, note, small, pass],
                vec![blank, note, small, pass],
            ),
        ] {
            let whole = |parts: &[&[u8]]| [b"\xff\xd8", &parts.concat()[..]].concat();
            let picture = picture(&whole(&came)).unwrap();
            assert_eq!(picture.size, (9, 7), "{what}");
            assert!(picture.bytes.capacity() < 2 * picture.len(), "{what}");
            if picture.bytes != whole(&shown) {
                wrong.push(what);
            }
        }
        assert_eq!(wrong, [""; 0]);
    }
}
