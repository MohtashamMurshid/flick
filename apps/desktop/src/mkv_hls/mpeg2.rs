//! MPEG-2 video for AVPlayer, from transport and program streams.
//!
//! VideoToolbox decodes MPEG-2 in software on Apple silicon, inside its
//! decoder service, and AVPlayer takes it from fMP4 HLS under an `mp4v`
//! sample entry whose `esds` carries the sequence header and its
//! extensions, as FFmpeg writes it. Each MP4 sample is one frame: a
//! picture with the sequence and GOP headers before it, or two field
//! pictures together.
//!
//! The containers give a presentation time to the first picture that
//! starts in each of their packets. DVD program streams leave many
//! pictures without one, so the times of those come from the picture's
//! place in its group of pictures (its temporal reference) and how many
//! fields each picture before it shows.

use super::nal::Bits;
use super::packets::{Stamp, Unit};
use anyhow::{Context, Result, bail, ensure};

const PICTURE: u8 = 0x00;
const USER_DATA: u8 = 0xb2;
const SEQUENCE: u8 = 0xb3;
const EXTENSION: u8 = 0xb5;
const GOP: u8 = 0xb8;

/// Frame rates by `frame_rate_code`, as numerator and denominator.
const RATES: [(u64, u64); 9] = [
    (0, 0),
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
];

/// Start codes (`00 00 01 xx`) in `data`: where each starts and its code.
pub fn start_codes(data: &[u8]) -> impl Iterator<Item = (usize, u8)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(found) = memchr::memchr(1, data.get(at..)?) {
            let one = at + found;
            at = one + 1;
            if one >= 2 && data[one - 1] == 0 && data[one - 2] == 0 {
                return data.get(one + 1).map(|&code| (one - 2, code));
            }
        }
        None
    })
}

/// What the sequence header and its extensions say.
#[derive(Clone, Debug, PartialEq)]
pub struct Sequence {
    pub width: u32,
    pub height: u32,
    /// Pixel aspect, when not square.
    pub aspect: Option<(u32, u32)>,
    pub frame_ns: Option<u64>,
    /// `progressive_sequence`: every picture is a progressive frame.
    pub progressive: bool,
    /// 1 for 4:2:0, 2 for 4:2:2, 3 for 4:4:4.
    pub chroma_format: u32,
    /// The sequence header and the extensions and user data after it, as
    /// FFmpeg puts them in the decoder configuration.
    pub config: Vec<u8>,
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The pixel aspect FFmpeg gives a sequence: the display aspect over the
/// display extension's size where that makes 4:3 or 16:9, else over the
/// coded size. Returns None for square pixels.
fn pixel_aspect(code: u32, coded: (u32, u32), display: Option<(u32, u32)>) -> Option<(u32, u32)> {
    let (num, den): (u64, u64) = match code {
        2 => (4, 3),
        3 => (16, 9),
        4 => (221, 100),
        _ => return None,
    };
    let (width, height) = (u64::from(coded.0), u64::from(coded.1));
    let over = match display {
        Some((w, h)) if w > 0 && h > 0 => {
            let (w, h) = (u64::from(w), u64::from(h));
            // The display aspect the display size would give.
            let (dn, dd) = (num * h * width, den * w * height);
            if dn * 3 == dd * 4 || dn * 9 == dd * 16 {
                (w, h)
            } else {
                (width, height)
            }
        }
        _ => (width, height),
    };
    let (n, d) = (num * over.1, den * over.0);
    let common = gcd(n, d).max(1);
    let (n, d) = (n / common, d / common);
    (n != d && n > 0 && d > 0)
        .then(|| Some((u32::try_from(n).ok()?, u32::try_from(d).ok()?)))
        .flatten()
}

/// Parses the sequence header that starts at the first sequence start
/// code in `data`, with its extensions. MPEG-1 video, which has no
/// sequence extension, is refused.
pub fn sequence(data: &[u8]) -> Result<Sequence> {
    let mut codes = start_codes(data).skip_while(|&(_, code)| code != SEQUENCE);
    let (start, _) = codes.next().context("Missing MPEG-2 sequence header")?;
    let mut b = Bits::new(data.get(start + 4..).unwrap_or_default());
    let mut width = b.u(12)?;
    let mut height = b.u(12)?;
    let aspect = b.u(4)?;
    let rate = b.u(4)? as usize;
    b.skip(18 + 1 + 10 + 1)?; // bit rate, marker, VBV size, constrained
    if b.bit()? {
        b.skip(64 * 8)?;
    }
    if b.bit()? {
        b.skip(64 * 8)?;
    }
    let mut end = data.len();
    let mut extension = None;
    let mut display = None;
    for (at, code) in codes {
        match code {
            EXTENSION => {
                let mut b = Bits::new(data.get(at + 4..).unwrap_or_default());
                match b.u(4)? {
                    1 => {
                        b.skip(8)?; // profile and level
                        let progressive = b.bit()?;
                        let chroma = b.u(2)?;
                        width |= b.u(2)? << 12;
                        height |= b.u(2)? << 12;
                        b.skip(12 + 1 + 8 + 1)?; // bit rate, marker, VBV, low delay
                        let n = b.u(2)?;
                        let d = b.u(5)?;
                        extension = Some((progressive, chroma, n, d));
                    }
                    2 => {
                        b.skip(3)?; // video format
                        if b.bit()? {
                            b.skip(24)?; // colour description
                        }
                        let w = b.u(14)?;
                        b.skip(1)?;
                        display = Some((w, b.u(14)?));
                    }
                    _ => {}
                }
            }
            USER_DATA => {}
            _ => {
                end = at;
                break;
            }
        }
    }
    let (progressive, chroma_format, n, d) =
        extension.context("MPEG-1 video has no sequence extension")?;
    ensure!(width > 0 && height > 0, "Invalid MPEG-2 picture size");
    let frame_ns = RATES
        .get(rate)
        .filter(|(num, _)| *num > 0)
        .map(|&(num, den)| 1_000_000_000 * den * (u64::from(d) + 1) / (num * (u64::from(n) + 1)));
    Ok(Sequence {
        width,
        height,
        aspect: pixel_aspect(aspect, (width, height), display),
        frame_ns,
        progressive,
        chroma_format,
        config: data[start..end].to_vec(),
    })
}

/// What a picture's headers say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    /// 1 for I, 2 for P, 3 for B.
    pub kind: u8,
    pub temporal_reference: u16,
    /// 1 for a top field, 2 for a bottom field, 3 for a frame.
    pub structure: u8,
    pub top_field_first: bool,
    pub repeat_first_field: bool,
    pub progressive_frame: bool,
    /// A sequence header comes before it.
    pub sequence: bool,
    /// A GOP header comes before it: whether that GOP is closed.
    pub gop: Option<bool>,
}

impl Picture {
    pub fn is_field(self) -> bool {
        self.structure != 3
    }

    /// Fields the picture shows, for a frame or the first of two fields.
    fn fields(self) -> i64 {
        if self.repeat_first_field { 3 } else { 2 }
    }
}

/// The first picture's headers in `data`, an access unit or the start of
/// a packet; None when no picture header starts in it.
pub fn picture(data: &[u8]) -> Option<Picture> {
    let mut picture = Picture {
        structure: 3,
        progressive_frame: true,
        ..Picture::default()
    };
    let mut seen = false;
    for (at, code) in start_codes(data) {
        let body = data.get(at + 4..).unwrap_or_default();
        match code {
            SEQUENCE if !seen => picture.sequence = true,
            GOP if !seen => {
                let mut b = Bits::new(body);
                b.skip(25).ok()?;
                picture.gop = Some(b.bit().ok()?);
            }
            PICTURE if seen => break,
            PICTURE => {
                let mut b = Bits::new(body);
                picture.temporal_reference = b.u(10).ok()? as u16;
                picture.kind = b.u(3).ok()? as u8;
                seen = true;
            }
            EXTENSION if seen => {
                let mut b = Bits::new(body);
                if b.u(4).ok()? == 8 {
                    b.skip(16 + 2).ok()?; // f codes, intra DC precision
                    picture.structure = b.u(2).ok()? as u8;
                    picture.top_field_first = b.bit().ok()?;
                    b.skip(5).ok()?;
                    picture.repeat_first_field = b.bit().ok()?;
                    b.skip(1).ok()?;
                    picture.progressive_frame = b.bit().ok()?;
                }
                // Picture data follows the coding extension.
                break;
            }
            0x01..=0xaf if seen => break,
            _ => {}
        }
    }
    (seen && (1..=3).contains(&picture.kind) && (1..=3).contains(&picture.structure))
        .then_some(picture)
}

/// One frame of a segment's elementary stream.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub start: usize,
    pub end: usize,
    pub picture: Picture,
    /// Presentation time in ns.
    pub pts: Option<i64>,
}

/// Splits `data` into frames: each picture with the sequence and GOP
/// headers before it, and a frame's two field pictures together. Bytes
/// before the first header are the end of a picture that started earlier,
/// and are left out.
pub fn frames(data: &[u8]) -> Vec<Frame> {
    // Where each access unit starts, and its picture header.
    let mut units: Vec<(usize, Option<usize>)> = Vec::new();
    for (at, code) in start_codes(data) {
        match code {
            SEQUENCE | GOP => {
                if units.last().is_none_or(|&(_, picture)| picture.is_some()) {
                    units.push((at, None));
                }
            }
            PICTURE => match units.last_mut() {
                Some((_, picture @ None)) => *picture = Some(at),
                _ => units.push((at, Some(at))),
            },
            _ => {}
        }
    }
    let mut out: Vec<Frame> = Vec::with_capacity(units.len());
    // Whether the last frame is a first field still waiting for its second.
    let mut open_field = false;
    for (index, &(start, picture_at)) in units.iter().enumerate() {
        if picture_at.is_none() {
            continue;
        }
        let end = units.get(index + 1).map_or(data.len(), |&(next, _)| next);
        let Some(picture) = picture(&data[start..end]) else {
            open_field = false;
            continue;
        };
        // The second field of a frame joins the first.
        if open_field
            && let Some(last) = out.last_mut()
            && last.end == start
            && picture.is_field()
            && picture.structure != last.picture.structure
            && last.picture.temporal_reference == picture.temporal_reference
        {
            last.end = end;
            open_field = false;
            continue;
        }
        open_field = picture.is_field();
        out.push(Frame {
            start,
            end,
            picture,
            pts: None,
        });
    }
    out
}

/// Gives each frame the time of the packet it starts in (with its sequence
/// or GOP header, where an MPEG access unit starts), when that packet has
/// one and no earlier frame started in it. `packets` are where each
/// packet's payload starts in the data, in order, with its time.
pub fn stamp(frames: &mut [Frame], packets: &[(usize, Option<i64>)]) {
    let mut used = usize::MAX;
    for frame in frames {
        let packet = packets.partition_point(|&(start, _)| start <= frame.start);
        let Some(index) = packet.checked_sub(1) else {
            continue;
        };
        if index != used {
            used = index;
            frame.pts = packets[index].1;
        }
    }
}

/// Times frames that have none from the others in their group of
/// pictures: in presentation order (temporal reference), each frame shows
/// two fields, or three with `repeat_first_field`. A group with no timed
/// frame follows the one before. Frames still untimed are dropped.
pub fn fill_times(frames: &mut Vec<Frame>, frame_ns: i64) {
    let field_ns = frame_ns / 2;
    let mut start = 0;
    // The previous group's first presentation time and its fields.
    let mut previous: Option<(i64, i64)> = None;
    while start < frames.len() {
        let mut end = start + 1;
        while end < frames.len() && frames[end].picture.gop.is_none() {
            end += 1;
        }
        let group = &mut frames[start..end];
        let mut order: Vec<usize> = (0..group.len()).collect();
        order.sort_by_key(|&index| group[index].picture.temporal_reference);
        // Fields shown before each frame of the group.
        let mut before = vec![0i64; group.len()];
        let mut fields = 0;
        for &index in &order {
            before[index] = fields;
            fields += group[index].picture.fields();
        }
        let base = group
            .iter()
            .zip(&before)
            .find_map(|(frame, &before)| frame.pts.map(|pts| pts - before * field_ns))
            .or_else(|| previous.map(|(base, fields)| base + fields * field_ns));
        if let Some(base) = base {
            for (frame, &before) in group.iter_mut().zip(&before) {
                frame.pts.get_or_insert(base + before * field_ns);
            }
            previous = Some((base, fields));
        }
        start = end;
    }
    frames.retain(|frame| frame.pts.is_some());
}

/// A segment's frames as units for MP4 samples, from the payloads of the
/// packets read, in file order, with their times in ns. Frames that start
/// at or after `stop` (a byte offset into the joined payloads: where the
/// next segment's keyframe packet starts) belong to the next segment.
pub fn units(
    packets: Vec<(Vec<u8>, Option<i64>)>,
    stop: Option<usize>,
    frame_ns: i64,
) -> Vec<Unit> {
    let mut data = Vec::with_capacity(packets.iter().map(|(data, _)| data.len()).sum());
    let mut marks = Vec::with_capacity(packets.len());
    for (payload, pts) in packets {
        marks.push((data.len(), pts));
        data.extend_from_slice(&payload);
    }
    let mut frames = frames(&data);
    stamp(&mut frames, &marks);
    if let Some(stop) = stop {
        frames.retain(|frame| frame.start < stop);
    }
    fill_times(&mut frames, frame_ns);
    frames
        .into_iter()
        .map(|frame| Unit {
            data: data[frame.start..frame.end].to_vec(),
            stamp: frame.pts.map_or(Stamp::Follows, Stamp::Frame),
            key: frame.picture.kind == 1,
        })
        .collect()
}

/// Whether a stream is interlaced, from its sequence and the first
/// pictures: VLC and libmpv deinterlace pictures not flagged progressive.
pub fn interlaced(sequence: &Sequence, pictures: &[Picture]) -> bool {
    !sequence.progressive && pictures.iter().any(|picture| !picture.progressive_frame)
}

/// Checks a later sequence header against the first: AVPlayer decodes with
/// the sample entry's.
pub fn same_format(first: &Sequence, later: &Sequence) -> Result<()> {
    if (
        first.width,
        first.height,
        first.chroma_format,
        first.progressive,
    ) != (
        later.width,
        later.height,
        later.chroma_format,
        later.progressive,
    ) {
        bail!("The MPEG-2 picture format changes");
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Bits written most significant first.
    #[derive(Default)]
    struct Writer {
        bytes: Vec<u8>,
        bits: u32,
    }

    impl Writer {
        fn u(&mut self, count: u32, value: u32) -> &mut Self {
            for bit in (0..count).rev() {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let last = self.bytes.last_mut().expect("A byte was pushed");
                *last |= (((value >> bit) & 1) as u8) << (7 - self.bits % 8);
                self.bits += 1;
            }
            self
        }

        fn done(&mut self) -> Vec<u8> {
            self.bits = 0;
            std::mem::take(&mut self.bytes)
        }
    }

    fn start(code: u8, body: &[u8]) -> Vec<u8> {
        [&[0, 0, 1, code][..], body].concat()
    }

    /// A 720×576 25 fps sequence header with a sequence extension, and a
    /// display extension when `display` is given.
    pub fn sequence_header(
        width: u32,
        height: u32,
        aspect: u32,
        rate: u32,
        progressive: bool,
        display: Option<(u32, u32)>,
    ) -> Vec<u8> {
        let mut w = Writer::default();
        w.u(12, width)
            .u(12, height)
            .u(4, aspect)
            .u(4, rate)
            .u(18, 0x3ffff)
            .u(1, 1)
            .u(10, 112)
            .u(1, 0)
            .u(1, 0)
            .u(1, 0);
        let mut out = start(SEQUENCE, &w.done());
        w.u(4, 1)
            .u(8, 0x48)
            .u(1, u32::from(progressive))
            .u(2, 1)
            .u(2, 0)
            .u(2, 0)
            .u(12, 0)
            .u(1, 1)
            .u(8, 0)
            .u(1, 0)
            .u(2, 0)
            .u(5, 0);
        out.extend(start(EXTENSION, &w.done()));
        if let Some((dw, dh)) = display {
            w.u(4, 2)
                .u(3, 1)
                .u(1, 0)
                .u(14, dw)
                .u(1, 1)
                .u(14, dh)
                .u(3, 0);
            out.extend(start(EXTENSION, &w.done()));
        }
        out
    }

    pub fn gop(closed: bool) -> Vec<u8> {
        let mut w = Writer::default();
        w.u(25, 0).u(1, u32::from(closed)).u(1, 0).u(5, 0);
        start(GOP, &w.done())
    }

    /// A picture header and coding extension, with a slice of filler.
    pub fn picture_unit(
        kind: u32,
        temporal_reference: u32,
        structure: u32,
        repeat_first_field: bool,
    ) -> Vec<u8> {
        let mut w = Writer::default();
        w.u(10, temporal_reference).u(3, kind).u(16, 0xffff).u(3, 0);
        let mut out = start(PICTURE, &w.done());
        let frame = structure == 3;
        w.u(4, 8)
            .u(16, 0xffff)
            .u(2, 0)
            .u(2, structure)
            .u(1, 1)
            .u(1, u32::from(frame))
            .u(1, 0)
            .u(1, 0)
            .u(1, 0)
            .u(1, 0)
            .u(1, u32::from(repeat_first_field))
            .u(1, 1)
            .u(1, 0)
            .u(7, 0);
        out.extend(start(EXTENSION, &w.done()));
        out.extend(start(0x01, &[0x12, 0x34, 0x56]));
        out
    }

    #[test]
    fn sequence_headers_give_size_rate_aspect_and_configuration() {
        let header = sequence_header(720, 576, 3, 3, false, None);
        let mut data = header.clone();
        data.extend(gop(false));
        let parsed = sequence(&[&[0xaa, 0xbb][..], &data].concat()).unwrap();
        assert_eq!((parsed.width, parsed.height), (720, 576));
        assert_eq!(parsed.frame_ns, Some(40_000_000));
        // 16:9 over 720×576 as FFmpeg gives it.
        assert_eq!(parsed.aspect, Some((64, 45)));
        assert!(!parsed.progressive);
        assert_eq!(parsed.chroma_format, 1);
        assert_eq!(parsed.config, header, "up to the GOP header");

        // NTSC 4:3 is 8:9 and PAL 16:15. A 4:3 display 540 wide within a
        // 720-wide frame (pan and scan) makes the whole frame 16:9.
        let ntsc = sequence(&sequence_header(720, 480, 2, 4, false, None)).unwrap();
        assert_eq!(ntsc.aspect, Some((8, 9)));
        assert_eq!(ntsc.frame_ns, Some(33_366_666));
        let pal = sequence(&sequence_header(720, 576, 2, 3, false, None)).unwrap();
        assert_eq!(pal.aspect, Some((16, 15)));
        let shown = sequence(&sequence_header(720, 576, 2, 3, false, Some((540, 576)))).unwrap();
        assert_eq!(shown.aspect, Some((64, 45)));
        let square = sequence(&sequence_header(1920, 1088, 1, 4, true, None)).unwrap();
        assert_eq!(square.aspect, None);
        assert!(square.progressive);

        // MPEG-1 has no sequence extension.
        let mpeg1 = sequence_header(352, 288, 1, 3, true, None);
        assert!(sequence(&mpeg1[..12]).is_err());
    }

    #[test]
    fn pictures_give_kind_order_and_fields() {
        let mut data = sequence_header(720, 576, 3, 3, false, None);
        data.extend(gop(true));
        data.extend(picture_unit(1, 2, 3, false));
        let picture = picture(&data).unwrap();
        assert_eq!(
            picture,
            Picture {
                kind: 1,
                temporal_reference: 2,
                structure: 3,
                top_field_first: true,
                repeat_first_field: false,
                progressive_frame: false,
                sequence: true,
                gop: Some(true),
            }
        );
        let field = super::picture(&picture_unit(3, 0, 2, true)).unwrap();
        assert_eq!((field.kind, field.structure), (3, 2));
        assert!(field.is_field() && field.repeat_first_field);
        assert_eq!(super::picture(&gop(true)), None);
    }

    /// An open GOP of field pictures: I/P fields, then two B frames shown
    /// before them, then a P frame.
    fn open_gop() -> (Vec<u8>, Vec<usize>) {
        let mut data = vec![0x99, 0x98]; // the end of an earlier picture
        let mut starts = Vec::new();
        starts.push(data.len());
        data.extend(sequence_header(720, 576, 3, 3, false, None));
        data.extend(gop(false));
        data.extend(picture_unit(1, 2, 1, false));
        data.extend(picture_unit(2, 2, 2, false));
        for (kind, reference) in [(3, 0), (3, 1), (2, 5)] {
            starts.push(data.len());
            data.extend(picture_unit(kind, reference, 3, false));
        }
        (data, starts)
    }

    #[test]
    fn frames_join_fields_and_leave_out_earlier_bytes() {
        let (data, starts) = open_gop();
        let split = frames(&data);
        assert_eq!(split.len(), 4);
        assert_eq!(split[0].start, starts[0]);
        assert_eq!(split[0].end, starts[1], "both fields in one frame");
        assert_eq!(split[0].picture.kind, 1);
        assert!(split[0].picture.sequence);
        assert!(!split[0].picture.progressive_frame);
        assert_eq!(
            split
                .iter()
                .map(|frame| frame.picture.temporal_reference)
                .collect::<Vec<_>>(),
            [2, 0, 1, 5]
        );
        assert_eq!(split[3].end, data.len());
    }

    #[test]
    fn missing_times_follow_the_temporal_reference_and_repeated_fields() {
        let (data, starts) = open_gop();
        // Only the I frame's packet has a time; the B frames' packet has
        // none, and the P frame's packet starts after the first B frame.
        let packets = [
            (0, Some(1_000_000_000)),
            (starts[1], None),
            (starts[3], None),
        ];
        let mut split = frames(&data);
        stamp(&mut split, &packets);
        assert_eq!(split[0].pts, Some(1_000_000_000));
        assert!(split[1..].iter().all(|frame| frame.pts.is_none()));
        fill_times(&mut split, 40_000_000);
        let times: Vec<_> = split.iter().map(|frame| frame.pts.unwrap()).collect();
        // The I frame is third in presentation order.
        assert_eq!(
            times,
            [1_000_000_000, 920_000_000, 960_000_000, 1_040_000_000]
        );

        // With repeat_first_field (3:2 pulldown), frames show 3 or 2 fields.
        let mut film = gop(true);
        for (kind, reference, repeat) in [(1, 0, true), (2, 3, false), (3, 1, false), (3, 2, true)]
        {
            film.extend(picture_unit(kind, reference, 3, repeat));
        }
        let mut split = frames(&film);
        split[0].pts = Some(0);
        fill_times(&mut split, 40_000_000);
        let times: Vec<_> = split.iter().map(|frame| frame.pts.unwrap()).collect();
        assert_eq!(times, [0, 160_000_000, 60_000_000, 100_000_000]);
    }

    #[test]
    fn units_stop_at_the_next_segment_and_mark_i_frames() {
        let (data, starts) = open_gop();
        let packets = vec![
            (data[..starts[1]].to_vec(), Some(1_000_000_000)),
            (data[starts[1]..starts[3]].to_vec(), Some(920_000_000)),
            (data[starts[3]..].to_vec(), Some(1_040_000_000)),
        ];
        let units = units(packets, Some(starts[3]), 40_000_000);
        assert_eq!(units.len(), 3);
        assert!(units[0].key && !units[1].key);
        assert_eq!(units[1].stamp, Stamp::Frame(920_000_000));
        // Untimed: the second B frame, from its group.
        assert_eq!(units[2].stamp, Stamp::Frame(960_000_000));
        assert_eq!(units[0].data, data[starts[0]..starts[1]]);
    }

    #[test]
    fn interlacing_follows_the_sequence_and_pictures() {
        let interlaced_sequence = sequence(&sequence_header(720, 576, 3, 3, false, None)).unwrap();
        let progressive_sequence = sequence(&sequence_header(720, 576, 3, 3, true, None)).unwrap();
        let (data, _) = open_gop();
        let pictures: Vec<_> = frames(&data).iter().map(|frame| frame.picture).collect();
        assert!(interlaced(&interlaced_sequence, &pictures));
        assert!(!interlaced(&progressive_sequence, &pictures));
        let film = Picture {
            progressive_frame: true,
            ..pictures[1]
        };
        assert!(!interlaced(&interlaced_sequence, &[film]));
    }
}
