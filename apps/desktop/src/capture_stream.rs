//! A bounded, non-seekable Matroska stream for AVFoundation samples. Each
//! reader (player, encoder) has its own cursor and can be cancelled by mpv.

use crate::playback::MediaStream;
use std::collections::VecDeque;
use std::io::{self, ErrorKind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const MAX_PACKETS: usize = 32;
const MAX_VIDEO_FRAMES: usize = 8;
const MAX_BYTES: usize = 32 << 20;
const START_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Format {
    Nv12 { width: usize, height: usize },
    Pcm { rate: u32, channels: u32 },
}

impl Format {
    fn track(self) -> usize {
        match self {
            Self::Nv12 { .. } => 0,
            Self::Pcm { .. } => 1,
        }
    }
}

struct Packet {
    track: usize,
    timestamp_ms: i64,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct State {
    formats: [Option<Format>; 2],
    packets: VecDeque<Arc<Packet>>,
    first: u64,
    bytes: usize,
    video_frames: usize,
    closed: bool,
    failure: Option<String>,
}

impl State {
    fn push(&mut self, packet: Packet) {
        self.bytes += packet.bytes.len();
        self.video_frames += usize::from(packet.track == 0);
        self.packets.push_back(Arc::new(packet));
        while self.packets.len() > 1
            && (self.bytes > MAX_BYTES
                || self.video_frames > MAX_VIDEO_FRAMES
                || self.packets.len() > MAX_PACKETS)
        {
            let dropped = self.packets.pop_front().unwrap();
            self.bytes -= dropped.bytes.len();
            self.video_frames -= usize::from(dropped.track == 0);
            self.first += 1;
        }
    }
}

pub(super) struct CaptureStream {
    state: Mutex<State>,
    ready: Condvar,
    tracks: [bool; 2],
    frame_duration_ns: Option<u64>,
}

impl CaptureStream {
    pub(super) fn new(video: bool, audio: bool, frames_per_second: Option<u64>) -> Self {
        Self {
            state: Mutex::new(State::default()),
            ready: Condvar::new(),
            tracks: [video, audio],
            frame_duration_ns: frames_per_second.map(|fps| 1_000_000_000 / fps),
        }
    }

    pub(super) fn push(&self, format: Format, timestamp_ms: i64, bytes: Vec<u8>) {
        let track = format.track();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed || !self.tracks[track] {
            return;
        }
        if *state.formats[track].get_or_insert(format) != format {
            // The Matroska header is already published. A different format
            // requires a new stream so the old header can't describe it.
            state.failure = Some(crate::capture_mac::unavailable().into());
            state.closed = true;
        } else {
            state.push(Packet {
                track,
                timestamp_ms,
                bytes,
            });
        }
        self.ready.notify_all();
    }

    pub(super) fn close(&self, failure: Option<String>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        if state.failure.is_none() {
            state.failure = failure;
        }
        self.ready.notify_all();
    }

    pub(super) fn failure(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .failure
            .clone()
    }

    pub(super) fn subscribe(self: &Arc<Self>) -> Box<dyn MediaStream> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        Box::new(Reader {
            stream: self.clone(),
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: Instant::now() + START_TIMEOUT,
            // Begin with the latest packet, then read live.
            next: state.first + state.packets.len().saturating_sub(1) as u64,
            mux: None,
            header: Vec::new(),
            packet: None,
            offset: 0,
        })
    }
}

struct Reader {
    stream: Arc<CaptureStream>,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
    next: u64,
    mux: Option<Matroska>,
    header: Vec<u8>,
    packet: Option<Arc<Packet>>,
    offset: usize,
}

impl Reader {
    fn next_packet(&mut self) -> io::Result<bool> {
        let stream = &self.stream;
        let mut state = stream.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err(ErrorKind::Interrupted.into());
            }
            self.next = self.next.max(state.first);
            let index = (self.next - state.first) as usize;
            if let Some(mux) = self.mux.as_mut() {
                if let Some(packet) = state.packets.get(index).cloned() {
                    self.next += 1;
                    // Release the queue lock before writing the block header
                    // or copying its payload into mpv's buffer.
                    drop(state);
                    mux.block(&mut self.header, &packet);
                    self.packet = Some(packet);
                    return Ok(true);
                }
                if state.closed {
                    return Ok(false);
                }
                state = stream.ready.wait(state).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            let has_formats = stream
                .tracks
                .iter()
                .zip(state.formats)
                .all(|(&required, format)| !required || format.is_some());
            if has_formats
                && let Some(origin) = state
                    .packets
                    .iter()
                    .skip(index)
                    .map(|p| p.timestamp_ms)
                    .min()
            {
                self.mux = Some(Matroska {
                    origin,
                    cluster_ms: 0,
                });
                self.header = header(state.formats, stream.frame_duration_ns);
                return Ok(true);
            }
            if state.closed {
                return Ok(false);
            }
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let message = crate::capture_mac::unavailable().to_owned();
                state.failure = Some(message.clone());
                state.closed = true;
                stream.ready.notify_all();
                return Err(io::Error::new(ErrorKind::TimedOut, message));
            }
            (state, _) = stream
                .ready
                .wait_timeout(state, left)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl MediaStream for Reader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(ErrorKind::Interrupted.into());
        }
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            let (part, offset) = if self.offset < self.header.len() {
                (&self.header[..], self.offset)
            } else if let Some(packet) = &self.packet {
                (&packet.bytes[..], self.offset - self.header.len())
            } else {
                (&[][..], 0)
            };
            let n = buffer.len().min(part.len() - offset);
            if n > 0 {
                buffer[..n].copy_from_slice(&part[offset..offset + n]);
                self.offset += n;
                return Ok(n);
            }
            self.packet = None;
            self.header.clear();
            self.offset = 0;
            if !self.next_packet()? {
                return Ok(0);
            }
        }
    }

    fn seek(&mut self, _: u64) -> io::Result<u64> {
        Err(ErrorKind::Unsupported.into())
    }

    fn size(&self) -> Option<u64> {
        None
    }

    fn canceller(&self) -> Arc<dyn Fn() + Send + Sync> {
        let stream = self.stream.clone();
        let cancelled = self.cancelled.clone();
        Arc::new(move || {
            // Serialize with the condition check in next_packet.
            let _state = stream.state.lock().unwrap_or_else(|e| e.into_inner());
            cancelled.store(true, Ordering::Relaxed);
            stream.ready.notify_all();
        })
    }
}

fn header(formats: [Option<Format>; 2], frame_duration_ns: Option<u64>) -> Vec<u8> {
    let mut out = Vec::new();
    master(&mut out, 0x1a45dfa3, |ebml| {
        uint(ebml, 0x4286, 1); // EBMLVersion
        uint(ebml, 0x42f7, 1);
        uint(ebml, 0x42f2, 4);
        uint(ebml, 0x42f3, 8);
        element(ebml, 0x4282, b"matroska");
        uint(ebml, 0x4287, 4); // DocTypeVersion
        uint(ebml, 0x4285, 2);
    });
    id(&mut out, 0x18538067); // Segment with unknown length
    out.push(0xff);
    master(&mut out, 0x1549a966, |info| {
        uint(info, 0x2ad7b1, 1_000_000); // TimestampScale, 1 ms
        element(info, 0x4d80, b"Flick");
        element(info, 0x5741, b"Flick");
    });
    master(&mut out, 0x1654ae6b, |tracks| {
        for format in formats.into_iter().flatten() {
            master(tracks, 0xae, |track| {
                let number = format.track() as u64 + 1;
                uint(track, 0xd7, number); // TrackNumber
                uint(track, 0x73c5, number); // TrackUID
                uint(track, 0x9c, 0); // FlagLacing
                match format {
                    Format::Nv12 { width, height } => {
                        uint(track, 0x83, 1); // Video
                        element(track, 0x86, b"V_UNCOMPRESSED");
                        if let Some(duration) = frame_duration_ns {
                            uint(track, 0x23e383, duration);
                        }
                        master(track, 0xe0, |video| {
                            uint(video, 0xb0, width as u64);
                            uint(video, 0xba, height as u64);
                            element(video, 0x2eb524, b"NV12");
                        });
                    }
                    Format::Pcm { rate, channels } => {
                        uint(track, 0x83, 2); // Audio
                        element(track, 0x86, b"A_PCM/INT/LIT");
                        master(track, 0xe1, |audio| {
                            element(audio, 0xb5, &f64::from(rate).to_be_bytes());
                            uint(audio, 0x9f, u64::from(channels));
                            uint(audio, 0x6264, 16);
                        });
                    }
                }
            });
        }
    });
    out
}

struct Matroska {
    origin: i64,
    cluster_ms: u64,
}

impl Matroska {
    /// One cluster per packet lets the reader copy the frame directly from
    /// the shared queue. Interleaved tracks can arrive slightly out of PTS
    /// order, represented by the block's signed offset within the cluster.
    fn block(&mut self, out: &mut Vec<u8>, packet: &Packet) {
        let timestamp = packet.timestamp_ms.saturating_sub(self.origin).max(0) as u64;
        self.cluster_ms = self.cluster_ms.max(timestamp);
        let offset = -((self.cluster_ms - timestamp).min(i16::MAX as u64) as i16);
        let mut timecode = Vec::new();
        uint(&mut timecode, 0xe7, self.cluster_ms);
        let block_size = 4 + packet.bytes.len();
        id(out, 0x1f43b675);
        size(
            out,
            timecode.len() + 1 + size_width(block_size) + block_size,
        );
        out.extend(timecode);
        id(out, 0xa3); // SimpleBlock
        size(out, block_size);
        out.push(0x81 + packet.track as u8);
        out.extend_from_slice(&offset.to_be_bytes());
        out.push(0x80); // Keyframe
    }
}

fn size_width(value: usize) -> usize {
    // The all-ones value denotes unknown size.
    (1..=8)
        .find(|width| (value as u64) < (1u64 << (7 * width)) - 1)
        .unwrap()
}

fn size(out: &mut Vec<u8>, value: usize) {
    let width = size_width(value);
    let encoded = (value as u64 | (1 << (7 * width))).to_be_bytes();
    out.extend_from_slice(&encoded[8 - width..]);
}

fn id(out: &mut Vec<u8>, id: u32) {
    let bytes = id.to_be_bytes();
    out.extend_from_slice(&bytes[id.leading_zeros() as usize / 8..]);
}

fn element(out: &mut Vec<u8>, tag: u32, bytes: &[u8]) {
    id(out, tag);
    size(out, bytes.len());
    out.extend_from_slice(bytes);
}

fn uint(out: &mut Vec<u8>, tag: u32, value: u64) {
    element(
        out,
        tag,
        &value.to_be_bytes()[(value.leading_zeros() as usize / 8).min(7)..],
    );
}

fn master(out: &mut Vec<u8>, tag: u32, write: impl FnOnce(&mut Vec<u8>)) {
    let mut bytes = Vec::new();
    write(&mut bytes);
    element(out, tag, &bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: Format = Format::Nv12 {
        width: 64,
        height: 48,
    };
    const AUDIO: Format = Format::Pcm {
        rate: 48_000,
        channels: 2,
    };

    #[test]
    fn writes_nv12_and_pcm_with_sample_timestamps() {
        let stream = Arc::new(CaptureStream::new(true, true, Some(30)));
        let mut reader = stream.subscribe();
        for n in 0..4 {
            stream.push(VIDEO, 1000 + n * 33, vec![128; 64 * 48 * 3 / 2]);
            // Audio can arrive after a video sample with a later PTS.
            let delta = if n == 0 { 2 } else { -2 };
            stream.push(AUDIO, 1000 + n * 33 + delta, vec![0; 960 * 4]);
        }
        stream.close(None);
        let mut bytes = Vec::new();
        let mut buffer = [0; 151];
        loop {
            let n = reader.read(&mut buffer).unwrap();
            if n == 0 {
                break;
            }
            bytes.extend(&buffer[..n]);
        }
        assert!(bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]));
        assert!(bytes.windows(4).any(|bytes| bytes == b"NV12"));
        assert!(
            bytes
                .windows(4)
                .any(|bytes| bytes == [0xe7, 0x81, 99, 0xa3])
        );
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("capture.mkv");
        std::fs::write(&path, bytes).unwrap();
        let output = match std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_streams",
                "-show_packets",
                "-of",
                "json",
            ])
            .arg(path)
            .output()
        {
            Ok(output) => output,
            Err(error) if error.kind() == ErrorKind::NotFound => return,
            Err(error) => panic!("{error}"),
        };
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let probe: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(probe["streams"][0]["pix_fmt"], "nv12");
        assert_eq!(probe["streams"][1]["codec_name"], "pcm_s16le");
        let packets = probe["packets"].as_array().unwrap();
        assert_eq!(packets.len(), 8);
        assert_eq!(packets[0]["pts"], 0);
        assert_eq!(packets[1]["pts"], 2);
        assert_eq!(packets[6]["pts"], 99);
        assert_eq!(packets[7]["pts"], 97);
    }

    #[test]
    fn slow_reader_skips_old_frames_and_cancellation_wakes_a_read() {
        let stream = Arc::new(CaptureStream::new(true, false, None));
        let mut slow = stream.subscribe();
        for n in 0..40 {
            stream.push(VIDEO, i64::from(n), vec![n; 64 * 48 * 3 / 2]);
        }
        let state = stream.state.lock().unwrap();
        assert_eq!(state.packets.len(), MAX_VIDEO_FRAMES);
        assert_eq!(state.first, 32);
        drop(state);
        let mut bytes = [0; 10_000];
        slow.read(&mut bytes).unwrap(); // tracks
        slow.read(&mut bytes).unwrap(); // cluster header
        let n = slow.read(&mut bytes).unwrap();
        assert_eq!(n, 64 * 48 * 3 / 2);
        assert_eq!(bytes[0], 32);

        let waiting = Arc::new(CaptureStream::new(false, true, None));
        let mut reader = waiting.subscribe();
        let cancel = reader.canceller();
        let blocked = std::thread::spawn(move || reader.read(&mut [0]).unwrap_err());
        cancel();
        assert_eq!(blocked.join().unwrap().kind(), ErrorKind::Interrupted);
    }
}
