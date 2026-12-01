//! Deinterlacing for AVFoundation playback.
//!
//! AVPlayer shows interlaced video as it is decoded, both fields woven
//! together, so motion is combed. Its own deinterlacer
//! (`AVPlayerItemTrack.videoFieldMode`) does nothing on Apple silicon for
//! MPEG-2 or for H.264 coded as frames, and AVPlayer runs no video
//! compositions on HLS, which is how Flick hands it remuxed files.
//!
//! So Flick takes each frame from an `AVPlayerItemVideoOutput` as it comes
//! due, deinterlaces it on the GPU with VLC's default method ("X", from
//! `modules/video_filter/deinterlace/algo_x.c`), and shows the result in a
//! Core Animation layer inside the AVPlayerLayer. That layer takes the
//! player layer's geometry and Core Image filters with it. X keeps the top
//! field, and works in blocks of 8×8: where a block shows no combing, the
//! other field's lines are blended lightly with their neighbors; where it
//! does, they are interpolated from the kept field along edges.
//!
//! The frames stay on the GPU: VideoToolbox's IOSurface is read by a Metal
//! compute kernel into another, which the layer shows. A thread waits for
//! each frame's display time, so nothing runs on the main thread.

use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::{CString, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

/// VLC's X deinterlacer as a Metal kernel: one threadgroup per 8×8 block of
/// a plane, one thread per pixel, each channel of the plane on its own.
const KERNEL: &str = r#"
#include <metal_stdlib>
using namespace metal;

static inline float4 px(texture2d<float, access::read> s, int x, int y) {
    int w = int(s.get_width()), h = int(s.get_height());
    return s.read(uint2(clamp(x, 0, w - 1), clamp(y, 0, h - 1))) * 255.0;
}

kernel void xdeint(texture2d<float, access::read> src [[texture(0)]],
                   texture2d<float, access::write> dst [[texture(1)]],
                   uint2 group [[threadgroup_position_in_grid]],
                   uint2 local [[thread_position_in_threadgroup]]) {
    threadgroup float4 fr[4][8];
    threadgroup float4 ff[4][8];
    threadgroup bool4 decided;
    int w = int(src.get_width()), h = int(src.get_height());
    int bx = int(group.x) * 8, by = int(group.y) * 8;
    int lx = int(local.x), ly = int(local.y);
    int x = bx + lx, y = by + ly;
    // Detection, per pair of lines: lines a field apart against
    // neighboring lines, summed over the block's columns.
    if ((ly & 1) == 0) {
        float4 r = 0.0, f = 0.0;
        if (x < w) {
            float4 l0 = px(src, x, y), l1 = px(src, x, y + 1);
            float4 l2 = px(src, x, y + 2), l3 = px(src, x, y + 3);
            r = (l0 - l1) * (l0 - l1) + (l1 - l2) * (l1 - l2);
            f = (l0 - l2) * (l0 - l2) + (l1 - l3) * (l1 - l3);
        }
        fr[ly / 2][lx] = r;
        ff[ly / 2][lx] = f;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    if (lx == 0 && ly == 0) {
        bool4 found = false;
        for (int g = 0; g < 4; g++) {
            float4 r = 0.0, f = 0.0;
            for (int i = 0; i < 8; i++) {
                r += fr[g][i];
                f += ff[g][i];
            }
            found = found || (f < 6.0 * r / 8.0 && r > 32.0);
        }
        decided = found;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    if (x >= w || y >= h) return;
    float4 cur = px(src, x, y);
    if ((y & 1) == 0) {
        dst.write(cur / 255.0, uint2(x, y));
        return;
    }
    bool4 combed = decided;
    float4 above = px(src, x, y - 1), below = px(src, x, y + 1);
    float4 merged = floor((above + 6.0 * cur + below + 4.0) / 8.0);
    if (!any(combed)) {
        dst.write(merged / 255.0, uint2(x, y));
        return;
    }
    float4 field;
    if (bx == 0 || bx + 8 >= w) {
        field = floor((above + below) / 2.0);
    } else {
        // Edge-directed: the direction whose 8 pixel pairs match best.
        float4 c0 = 0.0, c1 = 0.0, c2 = 0.0;
        for (int k = -4; k < 4; k++) {
            c0 += abs(px(src, x + k, y - 1) - px(src, x + k + 2, y + 1));
            c1 += abs(px(src, x + k + 1, y - 1) - px(src, x + k + 1, y + 1));
            c2 += abs(px(src, x + k + 2, y - 1) - px(src, x + k, y + 1));
        }
        float4 left = floor((px(src, x - 1, y - 1) + px(src, x + 1, y + 1)) / 2.0);
        float4 right = floor((px(src, x + 1, y - 1) + px(src, x - 1, y + 1)) / 2.0);
        float4 straight = floor((above + below) / 2.0);
        field = select(select(straight, right, c2 < c1 && c1 <= c0), left, c0 < c1 && c1 <= c2);
    }
    dst.write(select(merged, field, combed) / 255.0, uint2(x, y));
}
"#;

/// `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange`.
pub(crate) const NV12: u32 = u32::from_be_bytes(*b"420v");
const R8_UNORM: usize = 10;
const RG8_UNORM: usize = 30;
/// Frames kept alive after they are shown, while the compositor may still
/// read them.
pub(crate) const KEPT: usize = 3;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CMTime {
    pub(crate) value: i64,
    pub(crate) timescale: i32,
    pub(crate) flags: u32,
    pub(crate) epoch: i64,
}

// SAFETY: CoreMedia's CMTime, an anonymous struct of these four fields.
unsafe impl Encode for CMTime {
    const ENCODING: Encoding = Encoding::Struct(
        "?",
        &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING],
    );
}
// SAFETY: a pointer to the struct above.
unsafe impl RefEncode for CMTime {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct MtlSize {
    width: usize,
    height: usize,
    depth: usize,
}

// SAFETY: Metal's MTLSize, three NSUIntegers.
unsafe impl Encode for MtlSize {
    const ENCODING: Encoding =
        Encoding::Struct("?", &[usize::ENCODING, usize::ENCODING, usize::ENCODING]);
}

#[repr(C)]
struct CvBuffer {
    _private: [u8; 0],
}

// SAFETY: CVPixelBufferRef is a pointer to the opaque struct __CVBuffer.
unsafe impl RefEncode for CvBuffer {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CVBuffer", &[]));
}

type PixelBuffer = *mut CvBuffer;

#[repr(C)]
pub(crate) struct OpaqueTimebase {
    _private: [u8; 0],
}

// SAFETY: CMTimebaseRef is a pointer to the opaque struct OpaqueCMTimebase.
unsafe impl RefEncode for OpaqueTimebase {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("OpaqueCMTimebase", &[]));
}

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> *mut AnyObject;
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    pub(crate) fn CACurrentMediaTime() -> f64;
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    pub(crate) fn CMTimeGetSeconds(time: CMTime) -> f64;
    pub(crate) fn CMTimebaseGetRate(timebase: *mut OpaqueTimebase) -> f64;
    pub(crate) fn CMTimebaseGetTime(timebase: *mut OpaqueTimebase) -> CMTime;
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: *const c_void;
    static kCVPixelBufferWidthKey: *const c_void;
    static kCVPixelBufferHeightKey: *const c_void;
    static kCVPixelBufferIOSurfacePropertiesKey: *const c_void;
    static kCVPixelBufferMetalCompatibilityKey: *const c_void;
    fn CVMetalTextureCacheCreate(
        allocator: *const c_void,
        cache_attributes: *const c_void,
        device: *mut AnyObject,
        texture_attributes: *const c_void,
        cache: *mut *mut c_void,
    ) -> i32;
    fn CVMetalTextureCacheCreateTextureFromImage(
        allocator: *const c_void,
        cache: *mut c_void,
        image: *const c_void,
        texture_attributes: *const c_void,
        format: usize,
        width: usize,
        height: usize,
        plane: usize,
        texture: *mut *mut c_void,
    ) -> i32;
    fn CVMetalTextureGetTexture(texture: *mut c_void) -> *mut AnyObject;
    fn CVMetalTextureCacheFlush(cache: *mut c_void, options: u64);
    pub(crate) fn CVPixelBufferPoolCreate(
        allocator: *const c_void,
        pool_attributes: *const c_void,
        buffer_attributes: *const c_void,
        pool: *mut *mut c_void,
    ) -> i32;
    pub(crate) fn CVPixelBufferPoolCreatePixelBuffer(
        allocator: *const c_void,
        pool: *mut c_void,
        buffer: *mut *mut c_void,
    ) -> i32;
    fn CVPixelBufferGetWidth(image: *const c_void) -> usize;
    fn CVPixelBufferGetHeight(image: *const c_void) -> usize;
    fn CVPixelBufferGetWidthOfPlane(image: *const c_void, plane: usize) -> usize;
    fn CVPixelBufferGetHeightOfPlane(image: *const c_void, plane: usize) -> usize;
    fn CVPixelBufferGetPixelFormatType(image: *const c_void) -> u32;
    pub(crate) fn CVPixelBufferGetIOSurface(image: *const c_void) -> *mut c_void;
    fn CVBufferPropagateAttachments(source: *const c_void, destination: *const c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

fn ns_string(text: &str) -> *mut AnyObject {
    let text = CString::new(text).unwrap_or_default();
    // SAFETY: a NUL-terminated UTF-8 string; the result is autoreleased.
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

fn number(value: f64) -> *mut AnyObject {
    // SAFETY: NSNumber's class method returns an autoreleased number.
    unsafe { msg_send![class!(NSNumber), numberWithDouble: value] }
}

/// Pixel buffer attributes for NV12 frames Metal and Core Animation can
/// use, optionally of a given size. Autoreleased.
pub(crate) fn attributes(size: Option<(usize, usize)>) -> *mut AnyObject {
    // SAFETY: Foundation objects made and filled here; the CoreVideo keys
    // are CFStrings, toll-free bridged with NSString.
    unsafe {
        let dictionary: *mut AnyObject = msg_send![class!(NSMutableDictionary), dictionary];
        let set = |key: *const c_void, value: *mut AnyObject| {
            let _: () = msg_send![dictionary, setObject: value, forKey: key.cast::<AnyObject>()];
        };
        let format: *mut AnyObject = msg_send![class!(NSNumber), numberWithUnsignedInt: NV12];
        set(kCVPixelBufferPixelFormatTypeKey, format);
        let empty: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
        set(kCVPixelBufferIOSurfacePropertiesKey, empty);
        let yes: *mut AnyObject = msg_send![class!(NSNumber), numberWithBool: true];
        set(kCVPixelBufferMetalCompatibilityKey, yes);
        if let Some((width, height)) = size {
            set(kCVPixelBufferWidthKey, number(width as f64));
            set(kCVPixelBufferHeightKey, number(height as f64));
        }
        dictionary
    }
}

/// The player item, which the deinterlacer's owner keeps alive until the
/// thread has stopped.
pub(crate) struct Item(pub(crate) *mut AnyObject);

// SAFETY: only its thread-safe `timebase` is read off the main thread.
unsafe impl Send for Item {}

/// A retained Objective-C object or CoreFoundation value used on the
/// deinterlacing thread and released with it.
pub(crate) struct Owned(pub(crate) *mut c_void);

// SAFETY: the objects held (the video output, layer, Metal objects and
// CoreVideo caches) are thread-safe for the calls made on them, which
// happen on one thread at a time.
unsafe impl Send for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a +1 reference this value owns.
            unsafe { CFRelease(self.0) };
        }
    }
}

/// The Metal kernel and the buffers it draws into.
pub(crate) struct Gpu {
    queue: Owned,
    pipeline: Owned,
    cache: Owned,
    pool: Option<(Owned, (usize, usize))>,
}

impl Gpu {
    pub(crate) fn new() -> anyhow::Result<Self> {
        autoreleasepool(|_| {
            // SAFETY: Metal objects created here; `new…` methods return +1
            // references, which `Owned` releases.
            unsafe {
                let device = MTLCreateSystemDefaultDevice();
                anyhow::ensure!(!device.is_null(), "No Metal device");
                let device = Owned(device.cast());
                let device_object = device.0.cast::<AnyObject>();
                let queue: *mut AnyObject = msg_send![device_object, newCommandQueue];
                let mut error: *mut AnyObject = std::ptr::null_mut();
                let library: *mut AnyObject = msg_send![
                    device_object,
                    newLibraryWithSource: ns_string(KERNEL),
                    options: std::ptr::null_mut::<AnyObject>(),
                    error: &mut error
                ];
                anyhow::ensure!(
                    !library.is_null(),
                    "The deinterlacing kernel did not compile"
                );
                let library = Owned(library.cast());
                let function: *mut AnyObject = msg_send![
                    library.0.cast::<AnyObject>(),
                    newFunctionWithName: ns_string("xdeint")
                ];
                anyhow::ensure!(!function.is_null(), "The deinterlacing kernel is missing");
                let function = Owned(function.cast());
                let pipeline: *mut AnyObject = msg_send![
                    device_object,
                    newComputePipelineStateWithFunction: function.0.cast::<AnyObject>(),
                    error: &mut error
                ];
                anyhow::ensure!(!pipeline.is_null(), "The deinterlacing pipeline failed");
                let mut cache = std::ptr::null_mut();
                let status = CVMetalTextureCacheCreate(
                    std::ptr::null(),
                    std::ptr::null(),
                    device_object,
                    std::ptr::null(),
                    &mut cache,
                );
                anyhow::ensure!(status == 0 && !cache.is_null(), "No Metal texture cache");
                Ok(Self {
                    queue: Owned(queue.cast()),
                    pipeline: Owned(pipeline.cast()),
                    cache: Owned(cache),
                    pool: None,
                })
            }
        })
    }

    /// A texture over one plane of `buffer`, with the CVMetalTexture that
    /// keeps it valid.
    ///
    /// # Safety
    /// `buffer` is a live, IOSurface-backed NV12 pixel buffer.
    unsafe fn texture(
        &self,
        buffer: *const c_void,
        plane: usize,
    ) -> Option<(Owned, *mut AnyObject)> {
        // SAFETY: guaranteed by the caller; the cache is live.
        unsafe {
            let mut texture = std::ptr::null_mut();
            let status = CVMetalTextureCacheCreateTextureFromImage(
                std::ptr::null(),
                self.cache.0,
                buffer,
                std::ptr::null(),
                if plane == 0 { R8_UNORM } else { RG8_UNORM },
                CVPixelBufferGetWidthOfPlane(buffer, plane),
                CVPixelBufferGetHeightOfPlane(buffer, plane),
                plane,
                &mut texture,
            );
            (status == 0 && !texture.is_null()).then(|| {
                let owned = Owned(texture);
                let metal = CVMetalTextureGetTexture(owned.0);
                (owned, metal)
            })
        }
    }

    /// Deinterlaces `source` into a new buffer, which the caller owns.
    ///
    /// # Safety
    /// `source` is a live, IOSurface-backed NV12 pixel buffer.
    pub(crate) unsafe fn run(&mut self, source: *const c_void) -> Option<*mut c_void> {
        // SAFETY: guaranteed by the caller; Metal and CoreVideo objects are
        // live, and textures stay referenced until the GPU has finished.
        unsafe {
            if CVPixelBufferGetPixelFormatType(source) != NV12 {
                return None;
            }
            let size = (
                CVPixelBufferGetWidth(source),
                CVPixelBufferGetHeight(source),
            );
            if self.pool.as_ref().is_none_or(|(_, made)| *made != size) {
                let mut pool = std::ptr::null_mut();
                let status = CVPixelBufferPoolCreate(
                    std::ptr::null(),
                    std::ptr::null(),
                    attributes(Some(size)).cast_const().cast(),
                    &mut pool,
                );
                if status != 0 || pool.is_null() {
                    return None;
                }
                self.pool = Some((Owned(pool), size));
            }
            let (pool, _) = self.pool.as_ref()?;
            let mut target = std::ptr::null_mut();
            if CVPixelBufferPoolCreatePixelBuffer(std::ptr::null(), pool.0, &mut target) != 0
                || target.is_null()
            {
                return None;
            }
            let target = Owned(target);
            let buffer: *mut AnyObject = msg_send![self.queue.0.cast::<AnyObject>(), commandBuffer];
            let encoder: *mut AnyObject = msg_send![buffer, computeCommandEncoder];
            let _: () = msg_send![
                encoder,
                setComputePipelineState: self.pipeline.0.cast::<AnyObject>()
            ];
            let mut textures = Vec::with_capacity(4);
            for plane in 0..2 {
                let (from, from_texture) = self.texture(source, plane)?;
                let (to, to_texture) = self.texture(target.0, plane)?;
                let _: () = msg_send![encoder, setTexture: from_texture, atIndex: 0usize];
                let _: () = msg_send![encoder, setTexture: to_texture, atIndex: 1usize];
                let width: usize = msg_send![from_texture, width];
                let height: usize = msg_send![from_texture, height];
                let _: () = msg_send![
                    encoder,
                    dispatchThreadgroups: MtlSize {
                        width: width.div_ceil(8),
                        height: height.div_ceil(8),
                        depth: 1,
                    },
                    threadsPerThreadgroup: MtlSize {
                        width: 8,
                        height: 8,
                        depth: 1,
                    }
                ];
                textures.extend([from, to]);
            }
            let _: () = msg_send![encoder, endEncoding];
            let _: () = msg_send![buffer, commit];
            let _: () = msg_send![buffer, waitUntilCompleted];
            drop(textures);
            CVMetalTextureCacheFlush(self.cache.0, 0);
            CVBufferPropagateAttachments(source, target.0);
            let target = std::mem::ManuallyDrop::new(target);
            Some(target.0)
        }
    }
}

/// Deinterlaces an AVPlayerItem's frames into a layer inside its
/// AVPlayerLayer, until dropped.
pub struct Deinterlacer {
    item: *mut AnyObject,
    output: *mut AnyObject,
    layer: *mut AnyObject,
    stop: Arc<AtomicBool>,
    shown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Deinterlacer {
    /// Starts deinterlacing `item`'s frames, `frame` seconds apart, into a
    /// new layer that the caller places.
    ///
    /// # Safety
    /// `item` is a live AVPlayerItem that outlives the deinterlacer.
    pub unsafe fn start(item: *mut AnyObject, frame: f64) -> anyhow::Result<Self> {
        let gpu = Gpu::new()?;
        autoreleasepool(|_| {
            // SAFETY: AVFoundation and Core Animation objects made and
            // retained here, released in Drop; the item is live.
            unsafe {
                let output: *mut AnyObject = msg_send![class!(AVPlayerItemVideoOutput), alloc];
                let output: *mut AnyObject =
                    msg_send![output, initWithPixelBufferAttributes: attributes(None)];
                anyhow::ensure!(!output.is_null(), "No video output");
                let _: () = msg_send![item, addOutput: output];
                let layer: *mut AnyObject = msg_send![class!(CALayer), new];
                let _: () = msg_send![layer, setOpaque: true];
                let stop = Arc::new(AtomicBool::new(false));
                let shown = Arc::new(AtomicBool::new(false));
                let _: *mut AnyObject = msg_send![output, retain];
                let _: *mut AnyObject = msg_send![layer, retain];
                let thread = {
                    let (output, layer) = (Owned(output.cast()), Owned(layer.cast()));
                    let (stop, shown) = (stop.clone(), shown.clone());
                    let item = Item(item);
                    std::thread::Builder::new()
                        .name("flick-deinterlace".into())
                        .spawn(move || run(gpu, item, output, layer, frame, &stop, &shown))?
                };
                Ok(Self {
                    item,
                    output,
                    layer,
                    stop,
                    shown,
                    thread: Some(thread),
                })
            }
        })
    }

    /// The layer the deinterlaced frames are shown in.
    pub fn layer(&self) -> *mut AnyObject {
        self.layer
    }

    /// Whether a deinterlaced frame has been shown.
    pub fn shown(&self) -> bool {
        self.shown.load(Ordering::Acquire)
    }
}

impl Drop for Deinterlacer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        autoreleasepool(|_| {
            // SAFETY: the item is live (guaranteed by `start`'s caller), and
            // the output and layer are retained by this value.
            unsafe {
                let _: () = msg_send![self.item, removeOutput: self.output];
                let transaction = class!(CATransaction);
                let _: () = msg_send![transaction, begin];
                let _: () = msg_send![transaction, setDisableActions: true];
                let _: () = msg_send![self.layer, removeFromSuperlayer];
                let _: () = msg_send![transaction, commit];
                let _: () = msg_send![self.output, release];
                let _: () = msg_send![self.layer, release];
            }
        });
    }
}

/// The deinterlacing thread: shows each frame as it comes due.
fn run(
    mut gpu: Gpu,
    item: Item,
    output: Owned,
    layer: Owned,
    frame: f64,
    stop: &AtomicBool,
    shown: &AtomicBool,
) {
    let output = output.0.cast::<AnyObject>();
    let layer_object = layer.0.cast::<AnyObject>();
    let mut kept: std::collections::VecDeque<Owned> = std::collections::VecDeque::new();
    // When the next frame is due, as a host time.
    let mut due: Option<f64> = None;
    while !stop.load(Ordering::Acquire) {
        let wait = autoreleasepool(|_| {
            // SAFETY: the output and layer are retained for the thread's
            // life; pixel buffers are released once shown or skipped.
            unsafe {
                let now = CACurrentMediaTime();
                let time: CMTime = msg_send![output, itemTimeForHostTime: now];
                let ready: bool = msg_send![output, hasNewPixelBufferForItemTime: time];
                if ready {
                    let mut shown_at = CMTime::default();
                    let source: PixelBuffer = msg_send![
                        output,
                        copyPixelBufferForItemTime: time,
                        itemTimeForDisplay: &mut shown_at
                    ];
                    if !source.is_null() {
                        let source = Owned(source.cast());
                        if let Some(target) = gpu.run(source.0) {
                            let target = Owned(target);
                            let surface = CVPixelBufferGetIOSurface(target.0);
                            let transaction = class!(CATransaction);
                            let _: () = msg_send![transaction, begin];
                            let _: () = msg_send![transaction, setDisableActions: true];
                            let _: () =
                                msg_send![layer_object, setContents: surface.cast::<AnyObject>()];
                            let _: () = msg_send![transaction, commit];
                            kept.push_back(target);
                            if kept.len() > KEPT {
                                kept.pop_front();
                            }
                            shown.store(true, Ordering::Release);
                        }
                        // The next frame's display time, in host time at
                        // the item's rate.
                        let timebase: *mut OpaqueTimebase = msg_send![item.0, timebase];
                        let rate = if timebase.is_null() {
                            1.
                        } else {
                            CMTimebaseGetRate(timebase)
                        };
                        let ahead = CMTimeGetSeconds(shown_at) + frame - CMTimeGetSeconds(time);
                        due = (rate > 0. && ahead.is_finite()).then(|| now + ahead / rate);
                    }
                }
                // Wake shortly before the next frame is due; poll while
                // paused or seeking.
                let until_due = due.map_or(0.01, |due| due - CACurrentMediaTime() - 0.002);
                if until_due.is_finite() {
                    until_due.clamp(0.001, 0.01)
                } else {
                    0.01
                }
            }
        });
        std::thread::sleep(Duration::from_secs_f64(wait));
    }
    drop(kept);
    drop(layer);
}
