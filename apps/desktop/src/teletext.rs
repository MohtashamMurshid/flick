//! Teletext subtitles in MPEG-TS recordings, as VLC shows them. This
//! libmpv's FFmpeg has no libzvbi, so Flick reads them itself: the PMT's
//! teletext descriptors name each subtitle page and its language
//! (EN 300 468), the PES data units carry teletext packets (EN 300 472),
//! and each packet is decoded per ETS 300 706: Hamming 8/4 addresses, odd
//! parity text, the page header's erase flag and national character set,
//! and the boxed text a subtitle page shows. Each page becomes timed cues,
//! which Flick adds to libmpv as a subtitle track.

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

/// A subtitle page a recording declares.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Page {
    pub pid: u16,
    /// Magazine 1–8 and page 0x00–0xFF, as `0x691` for page 691.
    pub number: u16,
    /// ISO 639-2, such as `nor`.
    pub language: String,
    /// For the deaf and hard of hearing.
    pub hearing_impaired: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Hamming 8/4: the eight code bytes and the nibble each carries.
const HAMMING: [(u8, u8); 16] = [
    (0x15, 0),
    (0x02, 1),
    (0x49, 2),
    (0x5E, 3),
    (0x64, 4),
    (0x73, 5),
    (0x38, 6),
    (0x2F, 7),
    (0xD0, 8),
    (0xC7, 9),
    (0x8C, 10),
    (0x9B, 11),
    (0xA1, 12),
    (0xB6, 13),
    (0xFD, 14),
    (0xEA, 15),
];

fn hamming(byte: u8) -> Option<u8> {
    HAMMING
        .iter()
        .find(|(code, _)| *code == byte)
        .map(|(_, value)| *value)
}

/// The 13 characters a national option subset replaces, at 0x23, 0x24,
/// 0x40, 0x5B–0x60, and 0x7B–0x7E.
const SUBSET_POSITIONS: [u8; 13] = [
    0x23, 0x24, 0x40, 0x5B, 0x5C, 0x5D, 0x5E, 0x5F, 0x60, 0x7B, 0x7C, 0x7D, 0x7E,
];

/// The national option subset for the page header's C12–C14 bits in the
/// western European designation, with Danish and Norwegian, which
/// broadcasters send as the Swedish subset, shown as their own letters.
fn subset(bits: u8, language: &str) -> [char; 13] {
    match (bits & 7, language) {
        (2, "nor" | "nob" | "nno" | "dan") => [
            '#', '¤', 'É', 'Æ', 'Ø', 'Å', 'Ü', '_', 'é', 'æ', 'ø', 'å', 'ü',
        ],
        (1, _) => [
            '#', '$', '§', 'Ä', 'Ö', 'Ü', '^', '_', '°', 'ä', 'ö', 'ü', 'ß',
        ],
        (2, _) => [
            '#', '¤', 'É', 'Ä', 'Ö', 'Å', 'Ü', '_', 'é', 'ä', 'ö', 'å', 'ü',
        ],
        (3, _) => [
            '£', '$', 'é', '°', 'ç', '→', '↑', '#', 'ù', 'à', 'ò', 'è', 'ì',
        ],
        (4, _) => [
            'é', 'ï', 'à', 'ë', 'ê', 'ù', 'î', '#', 'è', 'â', 'ô', 'û', 'ç',
        ],
        (5, _) => [
            'ç', '$', '¡', 'á', 'é', 'í', 'ó', 'ú', '¿', 'ü', 'ñ', 'è', 'à',
        ],
        (6, _) => [
            '#', 'ů', 'č', 'ť', 'ž', 'ý', 'í', 'ř', 'é', 'á', 'ě', 'ú', 'š',
        ],
        _ => [
            '£', '$', '@', '←', '½', '→', '↑', '#', '—', '¼', '‖', '¾', '÷',
        ],
    }
}

/// A row's text: odd-parity seven-bit characters, control codes as
/// spaces, and on a subtitle page only what is between Start Box and End
/// Box.
fn row_text(bytes: &[u8], national: &[char; 13]) -> String {
    let boxed = bytes.iter().any(|byte| byte & 0x7F == 0x0B);
    let mut inside = !boxed;
    let mut text = String::new();
    for byte in bytes {
        // Odd parity; a failed byte is shown as a space.
        let code = if byte.count_ones() % 2 == 1 {
            byte & 0x7F
        } else {
            0x20
        };
        match code {
            0x0B => {
                inside = true;
                text.push(' ');
            }
            0x0A => {
                inside = false;
                text.push(' ');
            }
            0x00..=0x1F => text.push(' '),
            _ if !inside => text.push(' '),
            _ => match SUBSET_POSITIONS.iter().position(|at| *at == code) {
                Some(index) => text.push(national[index]),
                None if code == 0x7F => text.push(' '),
                None => text.push(code as char),
            },
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a PMT section declares DVB bitmap subtitles (descriptor 0x59).
fn pmt_has_dvb_subtitles(section: &[u8]) -> bool {
    if section.len() < 12 {
        return false;
    }
    let length = (usize::from(section[1] & 0x0F) << 8) | usize::from(section[2]);
    let end = (3 + length).saturating_sub(4).min(section.len());
    let info = (usize::from(section[10] & 0x0F) << 8) | usize::from(section[11]);
    let mut at = 12 + info;
    while at + 5 <= end {
        let es_length = (usize::from(section[at + 3] & 0x0F) << 8) | usize::from(section[at + 4]);
        let mut descriptor = at + 5;
        let es_end = (at + 5 + es_length).min(end);
        while descriptor + 2 <= es_end {
            if section[descriptor] == 0x59 {
                return true;
            }
            descriptor += 2 + usize::from(section[descriptor + 1]);
        }
        at += 5 + es_length;
    }
    false
}

/// Whether a recording carries subtitles only libmpv and Flick show:
/// teletext subtitle pages or DVB bitmap subtitles, which AVFoundation
/// plays past. Reads the first tables only.
pub fn has_broadcast_subtitles(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut reader = std::io::BufReader::new(file.take(4 << 20));
    let mut packet = [0u8; 188];
    let mut pmts: Vec<u16> = Vec::new();
    while reader.read_exact(&mut packet).is_ok() {
        if packet[0] != 0x47 || packet[1] & 0x40 == 0 {
            continue;
        }
        let pid = (u16::from(packet[1] & 0x1F) << 8) | u16::from(packet[2]);
        let control = (packet[3] >> 4) & 3;
        let offset = 4 + if control & 2 != 0 {
            1 + usize::from(packet[4])
        } else {
            0
        };
        let Some(payload) = packet.get(offset..).filter(|_| control & 1 != 0) else {
            continue;
        };
        let Some(section) = payload.get(1 + usize::from(payload[0])..) else {
            continue;
        };
        if pid == 0 && section.len() >= 8 {
            let length = (usize::from(section[1] & 0x0F) << 8) | usize::from(section[2]);
            let end = (3 + length).saturating_sub(4).min(section.len());
            for entry in section[8..end].as_chunks::<4>().0 {
                if entry[0] != 0 || entry[1] != 0 {
                    pmts.push((u16::from(entry[2] & 0x1F) << 8) | u16::from(entry[3]));
                }
            }
        } else if pmts.contains(&pid) {
            return !pmt_pages(section).is_empty() || pmt_has_dvb_subtitles(section);
        }
    }
    false
}

/// Teletext pages to browse, as VLC shows them: each page's 25 rows of 40
/// columns, in each version sent, from the recording's first teletext
/// service.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pages {
    pub language: String,
    versions: std::collections::BTreeMap<u16, Vec<(f64, Vec<String>)>>,
}

/// Versions kept per page; pages that change all the time keep the last.
const VERSIONS: usize = 50;

impl Pages {
    pub fn is_empty(&self) -> bool {
        self.versions.is_empty()
    }

    /// Page numbers, such as 0x100, in order.
    pub fn numbers(&self) -> Vec<u16> {
        self.versions.keys().copied().collect()
    }

    /// The page as it was at `time` seconds: the last version sent by then,
    /// or its first.
    pub fn at(&self, number: u16, time: f64) -> Option<&[String]> {
        let versions = self.versions.get(&number)?;
        versions
            .iter()
            .rev()
            .find(|(at, _)| *at <= time)
            .or_else(|| versions.first())
            .map(|(_, rows)| rows.as_slice())
    }

    /// The page before or after `number` (`step` -1 or 1), wrapping round.
    pub fn step(&self, number: u16, step: i32) -> Option<u16> {
        let numbers = self.numbers();
        if numbers.is_empty() {
            return None;
        }
        let at = numbers
            .iter()
            .position(|page| *page >= number)
            .unwrap_or(numbers.len());
        let exact = numbers.get(at) == Some(&number);
        let next = match (exact, step < 0) {
            (true, _) | (false, true) => at as i32 + step,
            (false, false) => at as i32,
        };
        numbers
            .get(next.rem_euclid(numbers.len() as i32) as usize)
            .copied()
    }

    fn record(&mut self, number: u16, time: f64, rows: &[String]) {
        if rows.iter().skip(1).all(|row| row.trim().is_empty()) {
            return;
        }
        let versions = self.versions.entry(number).or_default();
        // Only changes; a page sent again unchanged is the same version.
        if versions
            .last()
            .is_some_and(|(_, last)| last[1..] == rows[1..])
        {
            return;
        }
        versions.push((time, rows.to_vec()));
        if versions.len() > VERSIONS {
            versions.remove(0);
        }
    }
}

/// A row as shown on a page: 40 columns, attributes as spaces, block
/// graphics as blocks, and the national letters.
fn row_columns(bytes: &[u8], national: &[char; 13]) -> String {
    let mut mosaic = false;
    bytes
        .iter()
        .map(|byte| {
            let code = if byte.count_ones() % 2 == 1 {
                byte & 0x7F
            } else {
                0x20
            };
            match code {
                0x00..=0x07 => {
                    mosaic = false;
                    ' '
                }
                0x10..=0x17 => {
                    mosaic = true;
                    ' '
                }
                0x00..=0x1F | 0x7F => ' ',
                // Mosaic characters, except the capitals that blast through.
                0x20 if mosaic => ' ',
                _ if mosaic && !(0x40..=0x5F).contains(&code) => '\u{259A}',
                _ => SUBSET_POSITIONS
                    .iter()
                    .position(|at| *at == code)
                    .map_or(code as char, |index| national[index]),
            }
        })
        .collect()
}

/// The teletext services in a PMT section's descriptors, with their
/// language, subtitles or not.
fn pmt_services(section: &[u8]) -> Vec<(u16, String)> {
    let mut services = Vec::new();
    if section.len() < 12 {
        return services;
    }
    let length = (usize::from(section[1] & 0x0F) << 8) | usize::from(section[2]);
    let end = (3 + length).saturating_sub(4).min(section.len());
    let info = (usize::from(section[10] & 0x0F) << 8) | usize::from(section[11]);
    let mut at = 12 + info;
    while at + 5 <= end {
        let pid = (u16::from(section[at + 1] & 0x1F) << 8) | u16::from(section[at + 2]);
        let es_length = (usize::from(section[at + 3] & 0x0F) << 8) | usize::from(section[at + 4]);
        let mut descriptor = at + 5;
        let es_end = (at + 5 + es_length).min(end);
        while descriptor + 2 <= es_end {
            let (tag, size) = (section[descriptor], usize::from(section[descriptor + 1]));
            if tag == 0x56 && size >= 5 {
                let language = String::from_utf8_lossy(&section[descriptor + 2..descriptor + 5])
                    .to_lowercase();
                services.push((pid, language));
            }
            descriptor += 2 + size;
        }
        at += 5 + es_length;
    }
    services
}

/// The subtitle pages in a PMT section's teletext descriptors.
fn pmt_pages(section: &[u8]) -> Vec<Page> {
    let mut pages = Vec::new();
    if section.len() < 12 {
        return pages;
    }
    let length = (usize::from(section[1] & 0x0F) << 8) | usize::from(section[2]);
    let end = (3 + length).saturating_sub(4).min(section.len());
    let info = (usize::from(section[10] & 0x0F) << 8) | usize::from(section[11]);
    let mut at = 12 + info;
    while at + 5 <= end {
        let pid = (u16::from(section[at + 1] & 0x1F) << 8) | u16::from(section[at + 2]);
        let es_length = (usize::from(section[at + 3] & 0x0F) << 8) | usize::from(section[at + 4]);
        let mut descriptor = at + 5;
        let es_end = (at + 5 + es_length).min(end);
        while descriptor + 2 <= es_end {
            let (tag, size) = (section[descriptor], usize::from(section[descriptor + 1]));
            if tag == 0x56 {
                let entries = &section[descriptor + 2..(descriptor + 2 + size).min(es_end)];
                for entry in entries.as_chunks::<5>().0 {
                    let kind = entry[3] >> 3;
                    if kind == 0x02 || kind == 0x05 {
                        let magazine = match entry[3] & 7 {
                            0 => 8,
                            magazine => u16::from(magazine),
                        };
                        pages.push(Page {
                            pid,
                            number: (magazine << 8) | u16::from(entry[4]),
                            language: String::from_utf8_lossy(&entry[..3]).to_lowercase(),
                            hearing_impaired: kind == 0x05,
                        });
                    }
                }
            }
            descriptor += 2 + size;
        }
        at += 5 + es_length;
    }
    pages
}

fn pes_pts(pes: &[u8]) -> Option<u64> {
    if pes.len() < 14 || pes[..3] != [0, 0, 1] || pes[7] & 0x80 == 0 {
        return None;
    }
    let p = &pes[9..14];
    Some(
        (u64::from((p[0] >> 1) & 7) << 30)
            | (u64::from(p[1]) << 22)
            | (u64::from(p[2] >> 1) << 15)
            | (u64::from(p[3]) << 7)
            | u64::from(p[4] >> 1),
    )
}

/// A page being received: its rows, and since when.
#[derive(Default)]
struct Receiving {
    rows: HashMap<u8, String>,
    since: Option<f64>,
}

/// Everything a scan keeps between packets.
struct Scan {
    pages: Vec<Page>,
    /// PMT PIDs from the PAT.
    pmts: Vec<u16>,
    /// Teletext PES being assembled, by PID.
    pes: HashMap<u16, Vec<u8>>,
    /// The earliest PTS in the file, which libmpv counts from.
    base: Option<u64>,
    /// The page each magazine is sending, by PID; magazine 0 holds the
    /// page in serial mode.
    current: HashMap<(u16, u8), u16>,
    national: HashMap<u16, u8>,
    receiving: HashMap<(u16, u16), Receiving>,
    cues: HashMap<(u16, u16), Vec<Cue>>,
    /// The first teletext service, browsed by page.
    browse: Option<u16>,
    browsing: HashMap<u16, Vec<String>>,
    /// When each page's current transmission began.
    browse_since: HashMap<u16, f64>,
    pages_seen: Pages,
}

impl Scan {
    fn page(&self, pid: u16, number: u16) -> Option<&Page> {
        self.pages
            .iter()
            .find(|page| page.pid == pid && page.number == number)
    }

    fn seconds(&self, pts: u64) -> f64 {
        let base = self.base.unwrap_or(pts);
        // PTS wrap at 2^33.
        let delta = pts.wrapping_sub(base) & ((1 << 33) - 1);
        delta as f64 / 90_000.
    }

    fn packet(&mut self, packet: &[u8]) {
        if packet[0] != 0x47 {
            return;
        }
        let pid = (u16::from(packet[1] & 0x1F) << 8) | u16::from(packet[2]);
        let start = packet[1] & 0x40 != 0;
        let control = (packet[3] >> 4) & 3;
        let mut offset = 4;
        if control & 2 != 0 {
            offset += 1 + usize::from(packet[4]);
        }
        if control & 1 == 0 || offset >= 188 {
            return;
        }
        let payload = &packet[offset..];
        if pid == 0 && start {
            let section = &payload[1 + usize::from(payload[0])..];
            if section.len() >= 8 {
                let length = (usize::from(section[1] & 0x0F) << 8) | usize::from(section[2]);
                let end = (3 + length).saturating_sub(4).min(section.len());
                for entry in section[8..end].as_chunks::<4>().0 {
                    let program = (u16::from(entry[0]) << 8) | u16::from(entry[1]);
                    let pmt = (u16::from(entry[2] & 0x1F) << 8) | u16::from(entry[3]);
                    if program != 0 && !self.pmts.contains(&pmt) {
                        self.pmts.push(pmt);
                    }
                }
            }
            return;
        }
        if self.pmts.contains(&pid) && start {
            let pointer = usize::from(payload[0]);
            if let Some(section) = payload.get(1 + pointer..) {
                for page in pmt_pages(section) {
                    if !self.pages.contains(&page) {
                        self.pages.push(page);
                    }
                }
                if self.browse.is_none()
                    && let Some((pid, language)) = pmt_services(section).into_iter().next()
                {
                    self.browse = Some(pid);
                    self.pages_seen.language = language;
                }
            }
            return;
        }
        // Any PES start gives a time, for the file's start.
        if start && let Some(pts) = pes_pts(payload) {
            self.base = Some(self.base.map_or(pts, |base| base.min(pts)));
        }
        if !self.pages.iter().any(|page| page.pid == pid) && self.browse != Some(pid) {
            return;
        }
        if start {
            if let Some(done) = self.pes.remove(&pid) {
                self.pes_done(pid, &done);
            }
            self.pes.insert(pid, payload.to_vec());
        } else if let Some(pes) = self.pes.get_mut(&pid) {
            pes.extend_from_slice(payload);
        }
    }

    fn pes_done(&mut self, pid: u16, pes: &[u8]) {
        let Some(pts) = pes_pts(pes) else {
            return;
        };
        let time = self.seconds(pts);
        let data = &pes[9 + usize::from(pes[8])..];
        if data.is_empty() || !(0x10..=0x1F).contains(&data[0]) {
            return;
        }
        let mut at = 1;
        while at + 2 <= data.len() {
            let (unit, length) = (data[at], usize::from(data[at + 1]));
            if (unit == 0x02 || unit == 0x03) && length == 0x2C && at + 2 + length <= data.len() {
                // Field and line, framing code, then 42 bytes sent least
                // significant bit first.
                let bytes: Vec<u8> = data[at + 4..at + 2 + length]
                    .iter()
                    .map(|byte| byte.reverse_bits())
                    .collect();
                self.teletext_packet(pid, time, &bytes);
            }
            at += 2 + length;
        }
    }

    fn teletext_packet(&mut self, pid: u16, time: f64, bytes: &[u8]) {
        let (Some(low), Some(high)) = (hamming(bytes[0]), hamming(bytes[1])) else {
            return;
        };
        let magazine = match low & 7 {
            0 => 8,
            magazine => magazine,
        };
        let row = (low >> 3) | (high << 1);
        if row == 0 {
            let (Some(units), Some(tens)) = (hamming(bytes[2]), hamming(bytes[3])) else {
                return;
            };
            let control: Vec<u8> = bytes[4..10].iter().filter_map(|b| hamming(*b)).collect();
            if control.len() < 6 {
                return;
            }
            let number = (u16::from(magazine) << 8) | (u16::from(tens) << 4) | u16::from(units);
            // C4, erase page; C11, magazine serial; C12–C14, the national
            // character set.
            let erase = control[1] & 0x08 != 0;
            let serial = control[5] & 0x01 != 0;
            let national = (control[5] >> 1) & 7;
            let slot = if serial { 0 } else { magazine };
            // Rows that follow belong to this page. A subtitle stays shown
            // until its own page is sent again, not when another page's
            // header, such as a filler, comes between.
            self.current.insert((pid, slot), number);
            if self.browse == Some(pid) {
                self.national.insert(number, national);
                let language = self.pages_seen.language.clone();
                let rows = self
                    .browsing
                    .entry(number)
                    .or_insert_with(|| vec![" ".repeat(40); 25]);
                // What was sent since the page's last header is a version
                // from then.
                let since = self.browse_since.insert(number, time).unwrap_or(time);
                self.pages_seen.record(number, since, rows);
                if erase {
                    rows.iter_mut()
                        .skip(1)
                        .for_each(|row| *row = " ".repeat(40));
                }
                let header = row_columns(&bytes[10..42], &subset(national, &language));
                rows[0] = format!("{:<8}{header}", format!("P{number:x}"));
            }
            if self.page(pid, number).is_some() {
                self.page_ends(pid, number, time);
                self.national.insert(number, national);
                let receiving = self.receiving.entry((pid, number)).or_default();
                if erase {
                    receiving.rows.clear();
                }
                receiving.since = Some(time);
            }
        } else if (1..=24).contains(&row) {
            let slot_page = self
                .current
                .get(&(pid, magazine))
                .or_else(|| self.current.get(&(pid, 0)))
                .copied();
            let Some(number) = slot_page.filter(|number| number >> 8 == u16::from(magazine)) else {
                return;
            };
            if self.browse == Some(pid) {
                let national = subset(
                    self.national.get(&number).copied().unwrap_or(0),
                    &self.pages_seen.language.clone(),
                );
                if let Some(rows) = self.browsing.get_mut(&number) {
                    rows[usize::from(row)] = row_columns(&bytes[2..42], &national);
                }
            }
            if row == 24 {
                return;
            }
            let Some(page) = self.page(pid, number) else {
                return;
            };
            let national = subset(
                self.national.get(&number).copied().unwrap_or(0),
                &page.language.clone(),
            );
            let text = row_text(&bytes[2..42], &national);
            let receiving = self.receiving.entry((pid, number)).or_default();
            if text.is_empty() {
                receiving.rows.remove(&row);
            } else {
                receiving.rows.insert(row, text);
            }
        }
    }

    /// The page's shown text, if any, as a cue up to `time`.
    fn page_ends(&mut self, pid: u16, number: u16, time: f64) {
        let Some(receiving) = self.receiving.get_mut(&(pid, number)) else {
            return;
        };
        let Some(since) = receiving.since.take() else {
            return;
        };
        let mut rows: Vec<(&u8, &String)> = receiving.rows.iter().collect();
        rows.sort();
        let text = rows
            .into_iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() || time <= since {
            return;
        }
        let cues = self.cues.entry((pid, number)).or_default();
        match cues.last_mut() {
            // Sent again unchanged: the same subtitle, shown longer.
            Some(last) if last.text == text && since - last.end < 0.5 => last.end = time,
            _ => cues.push(Cue {
                start: since,
                end: time,
                text,
            }),
        }
    }
}

/// What a recording's teletext holds.
#[derive(Debug, Default)]
pub struct Scanned {
    /// Each subtitle page with its cues, in seconds from the file's start
    /// as libmpv counts them.
    pub subtitles: Vec<(Page, Vec<Cue>)>,
    /// Pages to browse.
    pub pages: Pages,
}

/// The teletext in an MPEG-TS file.
pub fn scan(path: &Path) -> Result<Scanned> {
    let file = std::fs::File::open(path).context("Open the recording")?;
    scan_reader(std::io::BufReader::with_capacity(1 << 20, file))
}

fn scan_reader(mut reader: impl Read) -> Result<Scanned> {
    let mut scan = Scan {
        pages: Vec::new(),
        pmts: Vec::new(),
        pes: HashMap::new(),
        base: None,
        current: HashMap::new(),
        national: HashMap::new(),
        receiving: HashMap::new(),
        cues: HashMap::new(),
        browse: None,
        browsing: HashMap::new(),
        browse_since: HashMap::new(),
        pages_seen: Pages::default(),
    };
    let mut packet = [0u8; 188];
    let mut scanned = 0u64;
    loop {
        match reader.read_exact(&mut packet) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(error).context("Read the recording"),
        }
        scanned += 1;
        // A file with no teletext subtitles is known from its first tables.
        if scanned == 50_000 && scan.pages.is_empty() && scan.browse.is_none() {
            return Ok(Scanned::default());
        }
        scan.packet(&packet);
    }
    let pending: Vec<(u16, Vec<u8>)> = scan.pes.drain().collect();
    for (pid, pes) in pending {
        scan.pes_done(pid, &pes);
    }
    // What was last sent of each page is a version too, from when it began.
    let browsing: Vec<(u16, Vec<String>)> = scan.browsing.drain().collect();
    for (number, rows) in browsing {
        let since = scan.browse_since.get(&number).copied().unwrap_or(0.);
        scan.pages_seen.record(number, since, &rows);
    }
    let pages = scan.pages.clone();
    Ok(Scanned {
        subtitles: pages
            .into_iter()
            .map(|page| {
                let cues = scan
                    .cues
                    .remove(&(page.pid, page.number))
                    .unwrap_or_default();
                (page, cues)
            })
            .collect(),
        pages: scan.pages_seen,
    })
}

/// Cues as SubRip.
pub fn srt(cues: &[Cue]) -> String {
    let time = |seconds: f64| {
        let millis = (seconds.max(0.) * 1000.).round() as u64;
        format!(
            "{:02}:{:02}:{:02},{:03}",
            millis / 3_600_000,
            millis / 60_000 % 60,
            millis / 1000 % 60,
            millis % 1000
        )
    };
    cues.iter()
        .enumerate()
        .map(|(index, cue)| {
            format!(
                "{}\n{} --> {}\n{}\n\n",
                index + 1,
                time(cue.start),
                time(cue.end),
                cue.text
            )
        })
        .collect()
}

/// A track title for a page, such as `Teletext 691 (nor)`.
pub fn title(page: &Page) -> String {
    let number = format!("{:x}", page.number);
    let impaired = if page.hearing_impaired { ", SDH" } else { "" };
    format!("Teletext {number} ({}{impaired})", page.language)
}

/// Whether `path` is a recording that may carry teletext.
pub fn is_recording(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "ts" | "m2ts" | "mts" | "trp" | "tp" | "rec"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hamming_code(value: u8) -> u8 {
        HAMMING[usize::from(value)].0
    }

    fn odd(byte: u8) -> u8 {
        if byte.count_ones() % 2 == 1 {
            byte
        } else {
            byte | 0x80
        }
    }

    /// A teletext packet as sent: Hamming address, then payload, each byte
    /// bit-reversed for DVB.
    fn teletext(magazine: u8, row: u8, payload: &[u8]) -> Vec<u8> {
        let address = (magazine & 7) | ((row & 1) << 3);
        let mut bytes = vec![hamming_code(address), hamming_code(row >> 1)];
        bytes.extend_from_slice(payload);
        bytes.resize(42, odd(0x20));
        bytes.into_iter().map(u8::reverse_bits).collect()
    }

    fn header(magazine: u8, page: u8, erase: bool, national: u8) -> Vec<u8> {
        let mut payload = vec![
            hamming_code(page & 0x0F),
            hamming_code(page >> 4),
            hamming_code(0),
            hamming_code(if erase { 0x08 } else { 0 }),
            hamming_code(0),
            hamming_code(0),
            hamming_code(0),
            hamming_code(national << 1),
        ];
        payload.extend(std::iter::repeat_n(odd(0x20), 32));
        teletext(magazine, 0, &payload)
    }

    fn row(magazine: u8, row: u8, text: &str) -> Vec<u8> {
        let mut payload = vec![odd(0x0B), odd(0x0B)];
        payload.extend(text.bytes().map(odd));
        payload.push(odd(0x0A));
        teletext(magazine, row, &payload)
    }

    /// A PES with these teletext packets at `pts` (90 kHz).
    fn pes(pts: u64, packets: &[Vec<u8>]) -> Vec<u8> {
        let mut data = vec![0x10];
        for packet in packets {
            data.extend_from_slice(&[0x03, 0x2C, 0xC0 | 21, 0xE4]);
            data.extend_from_slice(packet);
        }
        let mut pes = vec![0, 0, 1, 0xBD, 0, 0, 0x84, 0x80, 5];
        pes.extend_from_slice(&[
            0x21 | (((pts >> 30) & 7) as u8) << 1,
            (pts >> 22) as u8,
            (((pts >> 15) & 0x7F) as u8) << 1 | 1,
            (pts >> 7) as u8,
            ((pts & 0x7F) as u8) << 1 | 1,
        ]);
        pes.extend_from_slice(&data);
        pes
    }

    fn ts_packets(pid: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for (index, chunk) in payload.chunks(184).enumerate() {
            let mut packet = vec![0x47, (pid >> 8) as u8 & 0x1F, pid as u8, 0x10];
            if index == 0 {
                packet[1] |= 0x40;
            }
            packet.extend_from_slice(chunk);
            packet.resize(188, 0xFF);
            out.extend_from_slice(&packet);
        }
        out
    }

    fn section(table: u8, body: &[u8]) -> Vec<u8> {
        let length = body.len() + 5 + 4;
        let mut section = vec![
            0,
            table,
            0xB0 | (length >> 8) as u8,
            length as u8,
            0,
            1,
            0xC1,
            0,
            0,
        ];
        section.extend_from_slice(body);
        section.extend_from_slice(&[0, 0, 0, 0]);
        section
    }

    fn recording() -> Vec<u8> {
        let mut file = Vec::new();
        file.extend(ts_packets(0, &section(0x00, &[0, 1, 0xE1, 0x00])));
        // PMT: PCR PID, no program info, one teletext stream on PID 0x243
        // with subtitle page 691 in Norwegian.
        let descriptor = [0x56, 5, b'n', b'o', b'r', (0x02 << 3) | 6, 0x91];
        let mut stream = vec![0x06, 0xE2, 0x43, 0xF0, descriptor.len() as u8];
        stream.extend_from_slice(&descriptor);
        let mut body = vec![0xE1, 0x00, 0xF0, 0x00];
        body.extend_from_slice(&stream);
        file.extend(ts_packets(0x100, &section(0x02, &body)));
        let start = 900_000; // 10 s
        let at = |seconds: f64| start + (seconds * 90_000.) as u64;
        // A video PES starts the file at 10 s.
        file.extend(ts_packets(0x200, &pes(start, &[])));
        let sends = [
            (
                1.0,
                vec![header(6, 0x91, true, 2), row(6, 22, "Hei p} deg")],
            ),
            (
                1.5,
                vec![header(6, 0x91, false, 2), row(6, 22, "Hei p} deg")],
            ),
            (
                3.0,
                vec![
                    header(6, 0x91, true, 2),
                    row(6, 21, "Ja,"),
                    row(6, 22, "s|ker"),
                ],
            ),
            (5.0, vec![header(6, 0x91, true, 2)]),
            (7.0, vec![header(6, 0x91, true, 2)]),
        ];
        for (seconds, packets) in sends {
            file.extend(ts_packets(0x243, &pes(at(seconds), &packets)));
        }
        file
    }

    #[test]
    fn pages_are_browsed_as_they_were_at_a_time() {
        let pages = scan_reader(&recording()[..]).unwrap().pages;
        assert_eq!(pages.language, "nor");
        assert_eq!(pages.numbers(), [0x691]);
        let shown = |time: f64| {
            pages
                .at(0x691, time)
                .unwrap()
                .iter()
                .map(|row| row.trim().to_owned())
                .filter(|row| !row.is_empty())
                .collect::<Vec<_>>()
        };
        assert!(shown(2.0)[0].starts_with("P691"));
        assert_eq!(shown(2.0)[1..], ["Hei på deg"]);
        assert_eq!(shown(4.0)[1..], ["Ja,", "søker"]);
        assert_eq!(pages.step(0x691, 1), Some(0x691));
        assert_eq!(pages.step(0x100, 1), Some(0x691));
        assert_eq!(
            // Mosaic white, then 'a' (a mosaic block) and 'B' (blasted
            // through), each with odd parity.
            row_columns(&[0x97, 0x61, 0xC2], &subset(0, "eng")),
            " \u{259A}B"
        );
    }

    #[test]
    fn hamming_decodes_every_nibble_and_rejects_errors() {
        for value in 0..16 {
            assert_eq!(hamming(hamming_code(value)), Some(value));
        }
        assert_eq!(hamming(0x00), None);
    }

    #[test]
    fn subtitle_pages_become_timed_cues_with_national_letters() {
        let pages = scan_reader(&recording()[..]).unwrap().subtitles;
        assert_eq!(pages.len(), 1);
        let (page, cues) = &pages[0];
        assert_eq!(page.number, 0x691);
        assert_eq!(page.language, "nor");
        assert_eq!(title(page), "Teletext 691 (nor)");
        assert_eq!(
            cues,
            &[
                Cue {
                    start: 1.0,
                    end: 3.0,
                    text: "Hei på deg".into()
                },
                Cue {
                    start: 3.0,
                    end: 5.0,
                    text: "Ja,\nsøker".into()
                },
            ]
        );
        assert_eq!(
            srt(cues),
            "1\n00:00:01,000 --> 00:00:03,000\nHei på deg\n\n2\n00:00:03,000 --> 00:00:05,000\nJa,\nsøker\n\n"
        );
    }

    #[test]
    fn rows_keep_boxed_text_and_parity_failures_are_blank() {
        let national = subset(0, "eng");
        let mut bytes: Vec<u8> = b"Ignored".iter().map(|b| odd(*b)).collect();
        bytes.extend([odd(0x0B), odd(0x0B)]);
        bytes.extend(b"Shown".iter().map(|b| odd(*b)));
        bytes.push(odd(0x0A));
        // 'x' has an even number of set bits: a parity failure, shown blank.
        bytes.push(b'x');
        assert_eq!(row_text(&bytes, &national), "Shown");
        assert!(is_recording(Path::new("show.TS")));
        let folder = tempfile::tempdir().unwrap();
        let with = folder.path().join("with.ts");
        std::fs::write(&with, recording()).unwrap();
        assert!(has_broadcast_subtitles(&with));
        let without = folder.path().join("without.ts");
        std::fs::write(&without, &recording()[..188]).unwrap();
        assert!(!has_broadcast_subtitles(&without));
        assert!(!is_recording(Path::new("film.mkv")));
    }

    /// A real DVB recording (`FLICK_TEST_TELETEXT`, VideoLAN's
    /// `mpegts+h264++dvbsub+NTVstream8192.ts`) declares four subtitle pages
    /// for Scandinavian languages; they carried no text while it was
    /// recorded.
    #[test]
    #[ignore = "requires FLICK_TEST_TELETEXT"]
    fn real_recording_declares_its_subtitle_pages() -> Result<()> {
        let path = std::env::var("FLICK_TEST_TELETEXT")?;
        let scanned = scan(Path::new(&path))?;
        // Its first service's pages, as a viewer browses them.
        let browsed = scanned.pages.numbers();
        assert!(browsed.contains(&0x100), "{browsed:x?}");
        assert!(browsed.len() > 50, "{} pages", browsed.len());
        let front = scanned.pages.at(0x100, 0.).unwrap();
        assert_eq!(front.len(), 25);
        assert!(front.iter().all(|row| row.chars().count() == 40));
        let mut numbers: Vec<(u16, String)> = scanned
            .subtitles
            .iter()
            .map(|(page, _)| (page.number, page.language.clone()))
            .collect();
        numbers.sort();
        assert_eq!(
            numbers,
            [
                (0x690, "swe".into()),
                (0x691, "nor".into()),
                (0x692, "dan".into()),
                (0x693, "fin".into())
            ]
        );
        Ok(())
    }
}
