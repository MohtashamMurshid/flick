//! Video Flick decodes itself while AVFoundation plays the sound.
//!
//! VideoToolbox on Apple silicon has no hardware decoder for MPEG-2 or for
//! interlaced H.264 (it refuses `RequireHardwareAcceleratedVideoDecoder`
//! for both), so AVPlayer decodes them with Apple's software decoders, in
//! `VTDecoderXPCService`. For 1080i H.264 that took 2.4 s of CPU for 300
//! frames where FFmpeg's decoder took 0.92 s on one core, and while
//! playing, 1080i MPEG-2 cost AVPlayer's decoder 18.7% of a core against
//! 10% for all of this. For such files the HLS server gives AVPlayer only
//! the sound
//! (`Local::without_video`), since AVPlayer decodes any video it gets,
//! with its track turned off or its layer detached, and Flick decodes the
//! same remuxed samples with the bundled libavcodec on a thread of its
//! own, timed by the item's clock. Each picture is copied into an IOSurface
//! as NV12 and shown in a Core Animation layer inside the AVPlayerLayer
//! when the clock reaches it, through the Metal deinterlacer
//! (`av_deinterlace`) when it holds two fields and automatic
//! deinterlacing is on.
//!
//! Decoding runs in bursts: the queue is refilled at full speed once it is
//! low, rather than a picture as each leaves. Paced a picture at a time,
//! the core slowed down between pictures and each took five times the CPU
//! time it takes back to back (12 ms against 2.5 ms for 1080i).
//!
//! If decoding fails, the engine reports it and libmpv takes over.

use crate::av_deinterlace::{
    self as shared, CMTimeGetSeconds, CMTimebaseGetRate, CMTimebaseGetTime,
    CVPixelBufferGetIOSurface, CVPixelBufferPoolCreate, CVPixelBufferPoolCreatePixelBuffer, Gpu,
    Item, KEPT, OpaqueTimebase, Owned,
};
use crate::ffmpeg_rt::{Decoder, Picture, PixelFormat};
use crate::mkv_hls::Local;
use anyhow::{Context, Result, ensure};
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Pictures decoded ahead of the clock, at most: under a second at 25 or
/// 30 fps, about 75 MB at 1080i.
const AHEAD: usize = 24;

/// The decoder refills the queue only once it is down to this many: a
/// burst of decoding at full speed every half second took 19% of a core
/// for 1080i H.264 in all, against 42% decoding each picture as the last
/// left.
const REFILL: usize = 8;

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVImageBufferYCbCrMatrixKey: *const c_void;
    static kCVImageBufferYCbCrMatrix_ITU_R_709_2: *const c_void;
    static kCVImageBufferYCbCrMatrix_ITU_R_601_4: *const c_void;
    static kCVImageBufferColorPrimariesKey: *const c_void;
    static kCVImageBufferColorPrimaries_ITU_R_709_2: *const c_void;
    static kCVImageBufferColorPrimaries_EBU_3213: *const c_void;
    static kCVImageBufferColorPrimaries_SMPTE_C: *const c_void;
    static kCVImageBufferTransferFunctionKey: *const c_void;
    static kCVImageBufferTransferFunction_ITU_R_709_2: *const c_void;
    // As `capture_mac` declares them.
    fn CVPixelBufferLockBaseAddress(image: *const c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(image: *const c_void, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddressOfPlane(image: *const c_void, plane: usize) -> *const c_void;
    fn CVPixelBufferGetBytesPerRowOfPlane(image: *const c_void, plane: usize) -> usize;
    fn CVBufferSetAttachment(
        buffer: *mut c_void,
        key: *const c_void,
        value: *const c_void,
        mode: u32,
    );
}

/// `kCVAttachmentMode_ShouldPropagate`.
const PROPAGATE: u32 = 1;

/// A decoded picture waiting for its time.
struct Frame {
    /// Presentation time on the item's clock, in seconds.
    time: f64,
    buffer: Owned,
    interlaced: bool,
}

/// A seek, asked for by the engine and taken by the decoder.
#[derive(Default)]
struct Seek {
    /// Where it goes, in item seconds, until the decoder takes it.
    target: Option<f64>,
    /// Counts the seeks asked for.
    generation: u64,
    /// Whether AVPlayer has finished it, and when it began: until then its
    /// clock can still read the old position, which would show the
    /// pictures around it (a step back would show the frame it stepped
    /// from).
    done: Option<(Arc<AtomicBool>, Instant)>,
}

/// What the decoding and showing threads share with the engine.
#[derive(Default)]
struct State {
    stop: AtomicBool,
    /// Automatic deinterlacing is on.
    deinterlace: AtomicBool,
    /// A picture has been shown.
    shown: AtomicBool,
    /// Decoding stopped on an error.
    failed: AtomicBool,
    /// The latest seek, as one generation.
    seek: Mutex<Seek>,
    /// The generation of the seek the queued pictures follow, which the
    /// decoder sets as it clears the queue for it, so the showing thread
    /// shows the first picture after a seek, even while paused, and none
    /// from an older seek while a newer one is pending.
    seeks: AtomicU64,
    frames: Mutex<VecDeque<Frame>>,
    /// Wakes the decoder when a picture leaves the queue or a seek comes.
    room: Condvar,
}

/// Decodes a remuxed file's video with libavcodec into a layer, timed by
/// an AVPlayerItem's clock, until dropped.
pub struct SoftwareVideo {
    layer: *mut AnyObject,
    state: Arc<State>,
    threads: Vec<JoinHandle<()>>,
}

impl SoftwareVideo {
    /// Starts decoding `path`'s video for `item`, whose frames are `frame`
    /// seconds apart, into a new layer the caller places.
    ///
    /// # Safety
    /// `item` is a live AVPlayerItem that outlives the value.
    pub unsafe fn start(
        path: &Path,
        item: *mut AnyObject,
        frame: f64,
        deinterlace: bool,
    ) -> Result<Self> {
        let gpu = Gpu::new()?;
        let state = Arc::new(State::default());
        state.deinterlace.store(deinterlace, Ordering::Release);
        autoreleasepool(|_| {
            // SAFETY: a Core Animation layer made and retained here,
            // released in Drop; the item is live (guaranteed by the caller).
            unsafe {
                let layer: *mut AnyObject = msg_send![class!(CALayer), new];
                let _: () = msg_send![layer, setOpaque: true];
                // Built first, so that if a thread can't start, Drop stops
                // the other before the caller releases the item.
                let mut video = Self {
                    layer,
                    state: state.clone(),
                    threads: Vec::new(),
                };
                let decoder = {
                    let (path, state, item) = (path.to_owned(), state.clone(), Item(item));
                    std::thread::Builder::new()
                        .name("flick-video-decode".into())
                        .spawn(move || decode(path, item, frame, &state))?
                };
                video.threads.push(decoder);
                let shower = {
                    let _: *mut AnyObject = msg_send![layer, retain];
                    let (state, item, owned) = (state.clone(), Item(item), Owned(layer.cast()));
                    std::thread::Builder::new()
                        .name("flick-video-show".into())
                        .spawn(move || show(gpu, item, owned, &state))?
                };
                video.threads.push(shower);
                Ok(video)
            }
        })
    }

    /// The layer the pictures are shown in.
    pub fn layer(&self) -> *mut AnyObject {
        self.layer
    }

    /// Whether a picture has been shown.
    pub fn shown(&self) -> bool {
        self.state.shown.load(Ordering::Acquire)
    }

    /// Whether decoding stopped on an error.
    pub fn failed(&self) -> bool {
        self.state.failed.load(Ordering::Acquire)
    }

    pub fn set_deinterlace(&self, automatic: bool) {
        self.state.deinterlace.store(automatic, Ordering::Release);
    }

    /// Decodes from `time` on, in item seconds, for a seek that AVPlayer
    /// marks `done` when its clock has got there.
    pub fn seek(&self, time: f64, done: Arc<AtomicBool>) {
        // Under the queue's lock, which the showing thread holds from
        // choosing a picture to showing it, so a seek lands before or
        // after that, never during it.
        let frames = self.state.frames.lock().unwrap_or_else(|e| e.into_inner());
        let mut seek = self.state.seek.lock().unwrap_or_else(|e| e.into_inner());
        seek.target = Some(time);
        seek.generation += 1;
        seek.done = Some((done, Instant::now()));
        drop(seek);
        drop(frames);
        self.state.room.notify_all();
    }
}

impl Drop for SoftwareVideo {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        self.state.room.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        autoreleasepool(|_| {
            // SAFETY: the layer is retained by this value.
            unsafe {
                let transaction = class!(CATransaction);
                let _: () = msg_send![transaction, begin];
                let _: () = msg_send![transaction, setDisableActions: true];
                let _: () = msg_send![self.layer, removeFromSuperlayer];
                let _: () = msg_send![transaction, commit];
                let _: () = msg_send![self.layer, release];
            }
        });
    }
}

/// The item's clock and rate.
///
/// # Safety
/// `item` is a live AVPlayerItem.
unsafe fn clock(item: &Item) -> Option<(f64, f64)> {
    // SAFETY: guaranteed by the caller; the timebase is thread-safe.
    unsafe {
        let timebase: *mut OpaqueTimebase = msg_send![item.0, timebase];
        if timebase.is_null() {
            return None;
        }
        let now = CMTimeGetSeconds(CMTimebaseGetTime(timebase));
        now.is_finite().then(|| (now, CMTimebaseGetRate(timebase)))
    }
}

/// The segment holding `time`, from segment starts in ns.
fn segment_at(cuts: &[i64], time: f64) -> usize {
    let ns = (time * 1e9) as i64;
    cuts.partition_point(|&start| start <= ns).saturating_sub(1)
}

/// The decoding thread.
fn decode(path: PathBuf, item: Item, frame: f64, state: &State) {
    if let Err(error) = decode_until_stopped(&path, &item, frame, state) {
        tracing::warn!(error = %format!("{error:#}"), "Flick's video decoder stopped");
        state.failed.store(true, Ordering::Release);
    }
}

fn decode_until_stopped(path: &Path, item: &Item, frame: f64, state: &State) -> Result<()> {
    let mut local = Local::open(path)?;
    let (name, extradata) = local
        .video_decoder()
        .context("No libavcodec decoder for this video")?;
    let cuts = local.cuts().to_vec();
    ensure!(!cuts.is_empty(), "No video segments");
    let mut decoder = Decoder::video(name, &extradata)?;
    let mut pool = Pool::default();
    let mut next = 0;
    let mut pending: VecDeque<(i64, Vec<u8>)> = VecDeque::new();
    let mut drained = false;
    // Pictures before this time are dropped, after a seek.
    let mut floor = f64::NEG_INFINITY;
    // A seek's target and when it was taken, until the clock gets there:
    // until then the clock may still read the old position.
    let mut settling: Option<(f64, Instant)> = None;
    let mut refilling = true;
    while !state.stop.load(Ordering::Acquire) {
        let taken = {
            let mut seek = state.seek.lock().unwrap_or_else(|e| e.into_inner());
            seek.target.take().map(|target| (target, seek.generation))
        };
        if let Some((target, generation)) = taken {
            tracing::debug!(
                target,
                segment = segment_at(&cuts, target),
                "Flick's video decoder seeks"
            );
            decoder.flush();
            pending.clear();
            drained = false;
            next = segment_at(&cuts, target);
            floor = target - frame;
            settling = Some((target, Instant::now()));
            refilling = true;
            // Cleared and tagged together, so the showing thread never
            // sees the new seek's pictures under the old generation.
            let mut frames = state.frames.lock().unwrap_or_else(|e| e.into_inner());
            frames.clear();
            state.seeks.store(generation, Ordering::Release);
        }
        {
            let frames = state.frames.lock().unwrap_or_else(|e| e.into_inner());
            if frames.len() >= AHEAD {
                refilling = false;
            } else if frames.len() <= REFILL {
                refilling = true;
            }
            if !refilling || (drained && pending.is_empty()) {
                // Full, or at the end: wait for room or a seek.
                let _ = state
                    .room
                    .wait_timeout(frames, Duration::from_millis(20))
                    .unwrap_or_else(|e| e.into_inner());
                continue;
            }
        }
        if pending.is_empty() {
            if next < cuts.len() {
                pending = local.video_frames(next)?.into();
                next += 1;
            } else {
                decoder.send(None, None)?;
                drained = true;
            }
        }
        if let Some((pts, data)) = pending.pop_front() {
            decoder.send(Some(&data), Some(pts))?;
        }
        while let Some(picture) = decoder.receive_picture()? {
            let Some(pts) = picture.pts else {
                continue;
            };
            let time = pts as f64 / 1e9;
            if time < floor {
                continue;
            }
            // SAFETY: CoreVideo buffers made from the pool and filled here.
            let buffer = unsafe { pool.copy(&picture) }?;
            let interlaced = picture.interlaced;
            state
                .frames
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_back(Frame {
                    time,
                    buffer,
                    interlaced,
                });
        }
        // The clock ran past everything decoded (decoding fell behind, or
        // a seek went unannounced): start again where it is.
        // SAFETY: the item outlives this thread.
        if let Some((now, _)) = unsafe { clock(item) } {
            if let Some((target, since)) = settling {
                if (now - target).abs() < 1.0 || since.elapsed() > Duration::from_secs(3) {
                    settling = None;
                } else {
                    continue;
                }
            }
            let behind = {
                let frames = state.frames.lock().unwrap_or_else(|e| e.into_inner());
                frames.back().is_some_and(|last| last.time < now - 1.0)
                    || frames.front().is_some_and(|first| first.time > now + 2.0)
            };
            if behind {
                tracing::debug!(now, "Flick's video decoder fell behind the clock");
                // Its own restart, not a seek: the same generation.
                state
                    .seek
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .target
                    .get_or_insert(now);
            }
        }
    }
    Ok(())
}

/// The showing thread: shows each picture as the item's clock reaches it,
/// and the last one again when deinterlacing is turned on or off.
fn show(mut gpu: Gpu, item: Item, layer: Owned, state: &State) {
    let layer_object = layer.0.cast::<AnyObject>();
    // Buffers shown recently, kept while the compositor may still read them.
    let mut kept: VecDeque<Owned> = VecDeque::new();
    // The last picture as decoded, whether it holds fields, and whether it
    // was shown deinterlaced.
    let mut last: Option<(Owned, bool, bool)> = None;
    let mut seeks_shown = u64::MAX;
    while !state.stop.load(Ordering::Acquire) {
        let wait = autoreleasepool(|_| {
            // SAFETY: the item outlives this thread, the layer is retained
            // for its life, and buffers stay referenced while shown.
            unsafe {
                // In this order, under the queue's lock: the generation
                // of the queued pictures, which the decoder sets as it
                // clears the queue for a seek; the latest seek asked for,
                // and whether AVPlayer has finished it (until then, or for
                // 3 s, its clock may still read the old position); and
                // last the clock, so a seek finishing in between can't pair
                // a settled state with a reading from before it.
                let mut frames = state.frames.lock().unwrap_or_else(|e| e.into_inner());
                let seeks = state.seeks.load(Ordering::Acquire);
                let (latest, settled) = {
                    let seek = state.seek.lock().unwrap_or_else(|e| e.into_inner());
                    let settled = seek.done.as_ref().is_none_or(|(done, since)| {
                        done.load(Ordering::Acquire) || since.elapsed() > Duration::from_secs(3)
                    });
                    (seek.generation, settled)
                };
                let Some((now, rate)) = clock(&item) else {
                    return 0.01;
                };
                // Pictures from before a seek the decoder hasn't taken yet
                // are never shown.
                let current = seeks == latest;
                let (due, next) = {
                    let mut due = None;
                    while current
                        && settled
                        && frames.front().is_some_and(|f| f.time <= now + 0.002)
                    {
                        due = frames.pop_front();
                    }
                    // After opening or a seek, the first picture shows at
                    // once, as AVPlayer shows its first frame: ahead of a
                    // paused clock, or of a recording's sound when its
                    // picture starts later.
                    if due.is_none() && current && seeks != seeks_shown {
                        due = frames.pop_front();
                    }
                    (due, frames.front().filter(|_| current).map(|f| f.time))
                };
                if due.is_some() {
                    state.room.notify_all();
                }
                let deinterlace = state.deinterlace.load(Ordering::Acquire);
                let picture = match due {
                    Some(due) => {
                        seeks_shown = seeks;
                        if let Some((previous, ..)) = last.take() {
                            kept.push_back(previous);
                        }
                        Some((due.buffer, due.interlaced))
                    }
                    // The setting changed: the same picture again.
                    None => last
                        .take_if(|(_, interlaced, was)| *interlaced && *was != deinterlace)
                        .map(|(buffer, interlaced, _)| (buffer, interlaced)),
                };
                if let Some((buffer, interlaced)) = picture {
                    let deinterlaced = interlaced && deinterlace;
                    let output = if deinterlaced {
                        gpu.run(buffer.0).map(Owned)
                    } else {
                        None
                    };
                    let surface = CVPixelBufferGetIOSurface(output.as_ref().unwrap_or(&buffer).0);
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    let _: () = msg_send![layer_object, setContents: surface.cast::<AnyObject>()];
                    let _: () = msg_send![transaction, commit];
                    kept.extend(output);
                    while kept.len() > KEPT * 2 {
                        kept.pop_front();
                    }
                    last = Some((buffer, interlaced, deinterlaced));
                    state.shown.store(true, Ordering::Release);
                }
                // Held until the picture is shown: seeks are published
                // under this lock, so none can come between choosing a
                // picture and showing it.
                drop(frames);
                // Wake just before the next picture; poll while paused or
                // waiting for the decoder.
                match next {
                    Some(time) if rate > 0. => {
                        let until = (time - now) / rate - 0.001;
                        if until.is_finite() {
                            until.clamp(0.001, 0.01)
                        } else {
                            0.005
                        }
                    }
                    _ if rate == 0. => 0.01,
                    _ => 0.005,
                }
            }
        });
        std::thread::sleep(Duration::from_secs_f64(wait));
    }
    drop(last);
    drop(kept);
    drop(layer);
}

/// NV12 IOSurfaces for decoded pictures, from a pool of the pictures' size.
#[derive(Default)]
struct Pool {
    pool: Option<(Owned, (usize, usize))>,
}

impl Pool {
    /// Copies `picture` into a new NV12 buffer tagged with its colors.
    ///
    /// # Safety
    /// Called on one thread at a time.
    unsafe fn copy(&mut self, picture: &Picture<'_>) -> Result<Owned> {
        let size = (picture.width, picture.height);
        // SAFETY: CoreVideo objects made here and owned by `Owned`; each
        // plane is written within its locked rows and bytes per row.
        unsafe {
            if self.pool.as_ref().is_none_or(|(_, made)| *made != size) {
                let mut pool = std::ptr::null_mut();
                let status = CVPixelBufferPoolCreate(
                    std::ptr::null(),
                    std::ptr::null(),
                    shared::attributes(Some(size)).cast_const().cast(),
                    &mut pool,
                );
                ensure!(status == 0 && !pool.is_null(), "No pixel buffer pool");
                self.pool = Some((Owned(pool), size));
            }
            let (pool, _) = self.pool.as_ref().context("No pixel buffer pool")?;
            let mut buffer = std::ptr::null_mut();
            ensure!(
                CVPixelBufferPoolCreatePixelBuffer(std::ptr::null(), pool.0, &mut buffer) == 0
                    && !buffer.is_null(),
                "No pixel buffer"
            );
            let buffer = Owned(buffer);
            ensure!(
                CVPixelBufferLockBaseAddress(buffer.0, 0) == 0,
                "Could not lock a pixel buffer"
            );
            let luma = CVPixelBufferGetBaseAddressOfPlane(buffer.0, 0)
                .cast_mut()
                .cast::<u8>();
            let luma_stride = CVPixelBufferGetBytesPerRowOfPlane(buffer.0, 0);
            let chroma = CVPixelBufferGetBaseAddressOfPlane(buffer.0, 1)
                .cast_mut()
                .cast::<u8>();
            let chroma_stride = CVPixelBufferGetBytesPerRowOfPlane(buffer.0, 1);
            let filled = !luma.is_null() && !chroma.is_null();
            if filled {
                let (width, height) = size;
                let luma_out = std::slice::from_raw_parts_mut(luma, luma_stride * height);
                let chroma_rows = height.div_ceil(2);
                let chroma_out =
                    std::slice::from_raw_parts_mut(chroma, chroma_stride * chroma_rows);
                fill_nv12(
                    picture,
                    (luma_out, luma_stride),
                    (chroma_out, chroma_stride),
                    width,
                );
            }
            CVPixelBufferUnlockBaseAddress(buffer.0, 0);
            ensure!(filled, "A pixel buffer has no planes");
            let (matrix, primaries) = if picture.height > 576 {
                (
                    kCVImageBufferYCbCrMatrix_ITU_R_709_2,
                    kCVImageBufferColorPrimaries_ITU_R_709_2,
                )
            } else if picture.height > 480 {
                (
                    kCVImageBufferYCbCrMatrix_ITU_R_601_4,
                    kCVImageBufferColorPrimaries_EBU_3213,
                )
            } else {
                (
                    kCVImageBufferYCbCrMatrix_ITU_R_601_4,
                    kCVImageBufferColorPrimaries_SMPTE_C,
                )
            };
            CVBufferSetAttachment(buffer.0, kCVImageBufferYCbCrMatrixKey, matrix, PROPAGATE);
            CVBufferSetAttachment(
                buffer.0,
                kCVImageBufferColorPrimariesKey,
                primaries,
                PROPAGATE,
            );
            CVBufferSetAttachment(
                buffer.0,
                kCVImageBufferTransferFunctionKey,
                kCVImageBufferTransferFunction_ITU_R_709_2,
                PROPAGATE,
            );
            Ok(buffer)
        }
    }
}

/// Writes a planar 4:2:0 or 4:2:2 picture as NV12: the luma rows as they
/// are, and Cb and Cr interleaved, 4:2:2 keeping every other chroma row.
fn fill_nv12(
    picture: &Picture<'_>,
    (luma, luma_stride): (&mut [u8], usize),
    (chroma, chroma_stride): (&mut [u8], usize),
    width: usize,
) {
    let [(y, y_stride), (cb, cb_stride), (cr, cr_stride)] = picture.planes;
    for (row, out) in luma
        .chunks_mut(luma_stride)
        .take(picture.height)
        .enumerate()
    {
        let from = &y[row * y_stride..][..width];
        out[..width].copy_from_slice(from);
    }
    let pairs = width.div_ceil(2);
    let step = match picture.format {
        PixelFormat::Yuv420 => 1,
        PixelFormat::Yuv422 => 2,
    };
    for (row, out) in chroma
        .chunks_mut(chroma_stride)
        .take(picture.height.div_ceil(2))
        .enumerate()
    {
        let source = row * step;
        let cb = &cb[source * cb_stride..][..pairs];
        let cr = &cr[source * cr_stride..][..pairs];
        for ((pair, b), r) in out[..pairs * 2]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(cb)
            .zip(cr)
        {
            pair[0] = *b;
            pair[1] = *r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_are_found_by_their_start() {
        let cuts = [0, 4_000_000_000, 8_000_000_000];
        assert_eq!(segment_at(&cuts, 0.), 0);
        assert_eq!(segment_at(&cuts, 3.99), 0);
        assert_eq!(segment_at(&cuts, 4.), 1);
        assert_eq!(segment_at(&cuts, 100.), 2);
        // Before the first keyframe: the first segment.
        assert_eq!(segment_at(&[500_000_000, 4_000_000_000], 0.1), 0);
    }

    #[test]
    fn planar_pictures_become_nv12() {
        // 4×4 luma counting up, 2×2 chroma (4:2:0) or 2×4 (4:2:2), in
        // planes with padded strides.
        let y: Vec<u8> = (0..4 * 8).map(|i| i as u8).collect();
        let cb: Vec<u8> = (0..4 * 4).map(|i| 100 + i as u8).collect();
        let cr: Vec<u8> = (0..4 * 4).map(|i| 200 + i as u8).collect();
        for (format, expected) in [
            (
                PixelFormat::Yuv420,
                [100, 200, 101, 201, 104, 204, 105, 205],
            ),
            // 4:2:2 keeps chroma rows 0 and 2.
            (
                PixelFormat::Yuv422,
                [100, 200, 101, 201, 108, 208, 109, 209],
            ),
        ] {
            let picture = Picture {
                width: 4,
                height: 4,
                format,
                pts: None,
                interlaced: true,
                planes: [(&y, 8), (&cb, 4), (&cr, 4)],
            };
            let mut luma = vec![0u8; 6 * 4];
            let mut chroma = vec![0u8; 6 * 2];
            fill_nv12(&picture, (&mut luma, 6), (&mut chroma, 6), 4);
            assert_eq!(&luma[..4], &[0, 1, 2, 3]);
            assert_eq!(&luma[6..10], &[8, 9, 10, 11]);
            assert_eq!(&luma[18..22], &[24, 25, 26, 27]);
            assert_eq!(&chroma[..4], &expected[..4], "{format:?}");
            assert_eq!(&chroma[6..10], &expected[4..], "{format:?}");
        }
    }
}
