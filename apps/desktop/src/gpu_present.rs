//! GPU video presentation on macOS.
//!
//! libmpv's OpenGL renderer draws each frame into an IOSurface, and a Core
//! Animation layer beneath GPUI's view shows that surface as its contents.
//! VideoToolbox frames stay on the GPU from the decoder to the screen: no
//! copy back to memory, no software scaling, no per-frame image upload, and
//! no GPUI repaint for each video frame. GPUI draws only the interface, over
//! the layer, with its own layer made non-opaque so the video shows through
//! wherever the player paints nothing.
//!
//! The render thread owns the OpenGL context and the surfaces; the main
//! thread owns the view and moves it between the player and picture in
//! picture. They share only the layer, whose `contents` is set inside an
//! explicit Core Animation transaction, which is safe from any thread.

use anyhow::{Result, bail, ensure};
use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::{CStr, c_char, c_void};
use std::ptr;
use std::sync::Mutex;

type CglContext = *mut c_void;
type CglPixelFormat = *mut c_void;
type SurfaceRef = *mut c_void;

#[repr(C)]
struct Opaque {
    _private: [u8; 0],
}

#[repr(C)]
struct CGColor {
    _private: [u8; 0],
}

// SAFETY: CGColorRef is `^{CGColor=}` in Objective-C method signatures.
unsafe impl RefEncode for CGColor {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

// SAFETY: these match CoreGraphics' struct layouts and type encodings.
unsafe impl Encode for CGPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for CGSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for CGRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]);
}

#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(
        attributes: *const i32,
        format: *mut CglPixelFormat,
        count: *mut i32,
    ) -> i32;
    fn CGLCreateContext(format: CglPixelFormat, share: CglContext, context: *mut CglContext)
    -> i32;
    fn CGLDestroyPixelFormat(format: CglPixelFormat) -> i32;
    fn CGLSetCurrentContext(context: CglContext) -> i32;
    fn CGLDestroyContext(context: CglContext) -> i32;
    fn CGLTexImageIOSurface2D(
        context: CglContext,
        target: u32,
        internal_format: u32,
        width: i32,
        height: i32,
        format: u32,
        kind: u32,
        surface: SurfaceRef,
        plane: u32,
    ) -> i32;
    fn glGenTextures(count: i32, textures: *mut u32);
    fn glDeleteTextures(count: i32, textures: *const u32);
    fn glBindTexture(target: u32, texture: u32);
    fn glTexParameteri(target: u32, name: u32, value: i32);
    fn glGenFramebuffers(count: i32, framebuffers: *mut u32);
    fn glDeleteFramebuffers(count: i32, framebuffers: *const u32);
    fn glBindFramebuffer(target: u32, framebuffer: u32);
    fn glFramebufferTexture2D(
        target: u32,
        attachment: u32,
        texture_target: u32,
        texture: u32,
        level: i32,
    );
    fn glCheckFramebufferStatus(target: u32) -> u32;
    fn glFlush();
}

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    static kIOSurfaceWidth: *const c_void;
    static kIOSurfaceHeight: *const c_void;
    static kIOSurfaceBytesPerElement: *const c_void;
    static kIOSurfaceBytesPerRow: *const c_void;
    static kIOSurfacePixelFormat: *const c_void;
    fn IOSurfaceCreate(properties: *const c_void) -> SurfaceRef;
    fn IOSurfaceAlignProperty(property: *const c_void, value: usize) -> usize;
    fn IOSurfaceIsInUse(surface: SurfaceRef) -> u8;
    #[cfg(test)]
    fn IOSurfaceLock(surface: SurfaceRef, options: u32, seed: *mut u32) -> i32;
    #[cfg(test)]
    fn IOSurfaceUnlock(surface: SurfaceRef, options: u32, seed: *mut u32) -> i32;
    #[cfg(test)]
    fn IOSurfaceGetBaseAddress(surface: SurfaceRef) -> *mut c_void;
    #[cfg(test)]
    fn IOSurfaceGetBytesPerRow(surface: SurfaceRef) -> usize;
    #[cfg(test)]
    fn IOSurfaceGetWidth(surface: SurfaceRef) -> usize;
    #[cfg(test)]
    fn IOSurfaceGetHeight(surface: SurfaceRef) -> usize;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: Opaque;
    static kCFTypeDictionaryValueCallBacks: Opaque;
    fn CFDictionaryCreateMutable(
        allocator: *const c_void,
        capacity: isize,
        keys: *const Opaque,
        values: *const Opaque,
    ) -> *mut c_void;
    fn CFDictionarySetValue(dictionary: *mut c_void, key: *const c_void, value: *const c_void);
    fn CFNumberCreate(allocator: *const c_void, kind: isize, value: *const c_void)
    -> *const c_void;
    fn CFRelease(object: *const c_void);
    fn CFRetain(object: *const c_void) -> *const c_void;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorCreateSRGB(red: f64, green: f64, blue: f64, alpha: f64) -> *mut CGColor;
    fn CGColorRelease(color: *mut CGColor);
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGDataProviderCreateWithData(
        info: *mut c_void,
        data: *const c_void,
        size: usize,
        release: Option<unsafe extern "C" fn(*mut c_void, *const c_void, usize)>,
    ) -> *mut c_void;
    fn CGDataProviderRelease(provider: *mut c_void);
    #[allow(clippy::too_many_arguments)]
    fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: *mut c_void,
        bitmap_info: u32,
        provider: *mut c_void,
        decode: *const f64,
        should_interpolate: bool,
        intent: i32,
    ) -> *mut c_void;
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

const GL_TEXTURE_RECTANGLE: u32 = 0x84F5;
const GL_RGBA: u32 = 0x1908;
const GL_BGRA: u32 = 0x80E1;
const GL_UNSIGNED_INT_8_8_8_8_REV: u32 = 0x8367;
const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
const GL_LINEAR: i32 = 0x2601;
/// `'BGRA'`, kCVPixelFormatType_32BGRA.
const PIXEL_FORMAT_BGRA: u32 = 0x4247_5241;
#[cfg(test)]
const IOSURFACE_LOCK_READ_ONLY: u32 = 1;
/// More than this many surfaces all in use means the compositor has fallen
/// behind; the oldest is then reused rather than allocating without bound.
const MAX_SURFACES: usize = 4;

/// An OpenGL 3.2 core context, current on the thread that made it.
pub struct GlContext {
    context: CglContext,
}

impl GlContext {
    /// Makes a hardware-accelerated context and makes it current here.
    pub fn new() -> Result<Self> {
        // kCGLPFAOpenGLProfile = 3.2 core, kCGLPFAAccelerated,
        // kCGLPFAAllowOfflineRenderers, and
        // kCGLPFASupportsAutomaticGraphicsSwitching, so a Mac with two GPUs
        // can stay on the integrated one.
        let attributes = [99, 0x3200, 73, 96, 101, 0];
        let mut format = ptr::null_mut();
        let mut count = 0;
        // SAFETY: the attribute list is zero-terminated; outputs are valid.
        let code = unsafe { CGLChoosePixelFormat(attributes.as_ptr(), &mut format, &mut count) };
        ensure!(
            code == 0 && !format.is_null(),
            "No accelerated OpenGL renderer (CGL error {code})"
        );
        let mut context = ptr::null_mut();
        // SAFETY: `format` is the pixel format just made; released after.
        let code = unsafe { CGLCreateContext(format, ptr::null_mut(), &mut context) };
        unsafe { CGLDestroyPixelFormat(format) };
        ensure!(
            code == 0 && !context.is_null(),
            "Could not create an OpenGL context (CGL error {code})"
        );
        // SAFETY: the context is live.
        let code = unsafe { CGLSetCurrentContext(context) };
        if code != 0 {
            unsafe { CGLDestroyContext(context) };
            bail!("Could not use the OpenGL context (CGL error {code})");
        }
        Ok(Self { context })
    }

    /// libmpv's `get_proc_address`: every GL entry point is exported by
    /// OpenGL.framework, which this binary links.
    pub extern "C" fn proc_address(_context: *mut c_void, name: *const c_char) -> *mut c_void {
        if name.is_null() {
            return ptr::null_mut();
        }
        // libmpv times every render pass with GPU timer queries, which only
        // feed its statistics overlay, and which Apple's OpenGL emulates on
        // Metal at a measurable CPU cost each frame. Reporting OpenGL 3.2,
        // without the timer extension, makes libmpv skip them; it needs
        // nothing newer than 3.2 from macOS's OpenGL.
        // SAFETY: as below.
        match unsafe { CStr::from_ptr(name) }.to_bytes() {
            b"glGetString" => return gl_string as *mut c_void,
            b"glGetStringi" => return gl_string_at as *mut c_void,
            _ => {}
        }
        // SAFETY: libmpv passes a NUL-terminated symbol name.
        unsafe { libc::dlsym(libc::RTLD_DEFAULT, name) }
    }
}

impl Drop for GlContext {
    fn drop(&mut self) {
        // SAFETY: the context is live and no longer used after this.
        unsafe {
            CGLSetCurrentContext(ptr::null_mut());
            CGLDestroyContext(self.context);
        }
    }
}

/// One IOSurface with the texture and framebuffer that draw into it.
struct Surface {
    surface: SurfaceRef,
    texture: u32,
    framebuffer: u32,
}

impl Surface {
    fn new(context: CglContext, width: u32, height: u32) -> Result<Self> {
        let surface = create_surface(width, height)?;
        let mut texture = 0;
        let mut framebuffer = 0;
        // SAFETY: the context is current on this thread; the surface is live.
        unsafe {
            glGenTextures(1, &mut texture);
            glBindTexture(GL_TEXTURE_RECTANGLE, texture);
            glTexParameteri(GL_TEXTURE_RECTANGLE, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            glTexParameteri(GL_TEXTURE_RECTANGLE, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            let code = CGLTexImageIOSurface2D(
                context,
                GL_TEXTURE_RECTANGLE,
                GL_RGBA,
                width as i32,
                height as i32,
                GL_BGRA,
                GL_UNSIGNED_INT_8_8_8_8_REV,
                surface,
                0,
            );
            glBindTexture(GL_TEXTURE_RECTANGLE, 0);
            let fail = |message: String| {
                glDeleteTextures(1, &texture);
                CFRelease(surface);
                Err(anyhow::anyhow!(message))
            };
            if code != 0 {
                return fail(format!("Could not bind a video surface (CGL error {code})"));
            }
            glGenFramebuffers(1, &mut framebuffer);
            glBindFramebuffer(GL_FRAMEBUFFER, framebuffer);
            glFramebufferTexture2D(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_RECTANGLE,
                texture,
                0,
            );
            let status = glCheckFramebufferStatus(GL_FRAMEBUFFER);
            glBindFramebuffer(GL_FRAMEBUFFER, 0);
            if status != GL_FRAMEBUFFER_COMPLETE {
                glDeleteFramebuffers(1, &framebuffer);
                return fail(format!(
                    "The video surface cannot be drawn into ({status:#x})"
                ));
            }
        }
        Ok(Self {
            surface,
            texture,
            framebuffer,
        })
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: made on this thread's current context; Core Animation keeps
        // its own reference to a surface it is still showing.
        unsafe {
            glDeleteFramebuffers(1, &self.framebuffer);
            glDeleteTextures(1, &self.texture);
            CFRelease(self.surface);
        }
    }
}

fn create_surface(width: u32, height: u32) -> Result<SurfaceRef> {
    ensure!(width > 0 && height > 0, "A video surface needs a size");
    // SAFETY: CoreFoundation objects made, used, and released here; the
    // IOSurface keys are framework constants.
    unsafe {
        let properties = CFDictionaryCreateMutable(
            ptr::null(),
            0,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        ensure!(!properties.is_null(), "Out of memory for a video surface");
        let row = IOSurfaceAlignProperty(kIOSurfaceBytesPerRow, width as usize * 4);
        let values: [(*const c_void, i64); 5] = [
            (kIOSurfaceWidth, i64::from(width)),
            (kIOSurfaceHeight, i64::from(height)),
            (kIOSurfaceBytesPerElement, 4),
            (kIOSurfaceBytesPerRow, row as i64),
            (kIOSurfacePixelFormat, i64::from(PIXEL_FORMAT_BGRA)),
        ];
        for (key, value) in values {
            // kCFNumberSInt64Type.
            let number = CFNumberCreate(ptr::null(), 4, (&raw const value).cast());
            CFDictionarySetValue(properties, key, number);
            CFRelease(number);
        }
        let surface = IOSurfaceCreate(properties);
        CFRelease(properties);
        ensure!(
            !surface.is_null(),
            "Could not allocate a {width}×{height} video surface"
        );
        Ok(surface)
    }
}

/// The surfaces the render thread draws into, in turn. Drop only on the
/// render thread, with its context current.
pub struct Presenter {
    context: GlContext,
    surfaces: Vec<Surface>,
    size: (u32, u32),
    next: usize,
    /// The surface last drawn into, shown by [`Presenter::present`].
    drawn: Option<usize>,
}

impl Presenter {
    pub fn new(context: GlContext) -> Self {
        Self {
            context,
            surfaces: Vec::new(),
            size: (0, 0),
            next: 0,
            drawn: None,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// A framebuffer to draw the next frame into at `size`: one Core
    /// Animation isn't using, else a new one, else the oldest.
    pub fn begin(&mut self, size: (u32, u32)) -> Result<u32> {
        if size != self.size {
            self.surfaces.clear();
            self.size = size;
            self.next = 0;
            self.drawn = None;
        }
        let free = (0..self.surfaces.len())
            .map(|offset| (self.next + offset) % self.surfaces.len())
            // SAFETY: each surface is live.
            .find(|&index| {
                Some(index) != self.drawn
                    && unsafe { IOSurfaceIsInUse(self.surfaces[index].surface) } == 0
            });
        let index = match free {
            Some(index) => index,
            None if self.surfaces.len() < MAX_SURFACES => {
                self.surfaces
                    .push(Surface::new(self.context.context, size.0, size.1)?);
                self.surfaces.len() - 1
            }
            None => (0..self.surfaces.len())
                .map(|offset| (self.next + offset) % self.surfaces.len())
                .find(|&index| Some(index) != self.drawn)
                .unwrap_or(0),
        };
        self.next = (index + 1) % MAX_SURFACES.min(self.surfaces.len().max(1));
        self.drawn = Some(index);
        Ok(self.surfaces[index].framebuffer)
    }

    /// Submits the drawing. The GPU finishes it before Core Animation reads
    /// the surface: IOSurface accesses are ordered by the driver.
    pub fn finish(&self) {
        // SAFETY: the context is current on this thread.
        unsafe { glFlush() };
    }

    /// Shows the surface last drawn into on `layer`.
    pub fn present(&self, layer: &SharedLayer) {
        if let Some(index) = self.drawn {
            layer.show(self.surfaces[index].surface);
        }
    }
}

/// Copies a BGRA IOSurface out as tightly packed rows, top first.
#[cfg(test)]
fn read_surface(surface: SurfaceRef) -> (u32, u32, Vec<u8>) {
    // SAFETY: the surface is live; locked read-only while copying.
    unsafe {
        let mut seed = 0;
        IOSurfaceLock(surface, IOSURFACE_LOCK_READ_ONLY, &mut seed);
        let width = IOSurfaceGetWidth(surface);
        let height = IOSurfaceGetHeight(surface);
        let stride = IOSurfaceGetBytesPerRow(surface);
        let base = IOSurfaceGetBaseAddress(surface).cast::<u8>();
        let mut pixels = Vec::with_capacity(width * height * 4);
        for row in 0..height {
            pixels.extend_from_slice(std::slice::from_raw_parts(
                base.add(row * stride),
                width * 4,
            ));
        }
        IOSurfaceUnlock(surface, IOSURFACE_LOCK_READ_ONLY, &mut seed);
        (width as u32, height as u32, pixels)
    }
}

/// The Core Animation layer video is shown on, shared by the main thread,
/// which places it, and the render thread, which fills it.
pub struct SharedLayer {
    layer: *mut AnyObject,
    /// The surface on screen, kept so tests and screenshots can read it.
    shown: Mutex<Option<SurfaceHandle>>,
    /// More layers showing each frame, such as the video wall's windows.
    mirrors: Mutex<Vec<LayerHandle>>,
}

/// A retained layer that may be changed from any thread inside a Core
/// Animation transaction.
struct LayerHandle(*mut AnyObject);

// SAFETY: retained while held; only changed inside explicit transactions.
unsafe impl Send for LayerHandle {}

struct SurfaceHandle(SurfaceRef);

// SAFETY: a retained IOSurfaceRef may be used from any thread.
unsafe impl Send for SurfaceHandle {}

impl Drop for SurfaceHandle {
    fn drop(&mut self) {
        // SAFETY: retained when stored.
        unsafe { CFRelease(self.0) };
    }
}

// SAFETY: the layer is only changed inside explicit Core Animation
// transactions, which may be committed from any thread.
unsafe impl Send for SharedLayer {}
unsafe impl Sync for SharedLayer {}

impl SharedLayer {
    /// A black layer with nothing to show yet.
    pub fn new() -> Result<Self> {
        autoreleasepool(|_| {
            // SAFETY: standard CALayer API; `new` returns a +1 reference.
            unsafe {
                let layer: *mut AnyObject = msg_send![class!(CALayer), new];
                ensure!(!layer.is_null(), "Could not create the video layer");
                let black = CGColorCreateSRGB(0., 0., 0., 1.);
                let _: () = msg_send![layer, setBackgroundColor: black.cast_const()];
                CGColorRelease(black);
                let gravity = ns_string(c"resize");
                let _: () = msg_send![layer, setContentsGravity: gravity];
                let _: () = msg_send![layer, setOpaque: true];
                Ok(Self {
                    layer,
                    shown: Mutex::new(None),
                    mirrors: Mutex::new(Vec::new()),
                })
            }
        })
    }

    fn show(&self, surface: SurfaceRef) {
        autoreleasepool(|_| {
            // SAFETY: an explicit transaction around one property change of a
            // live layer; IOSurfaceRef is a valid layer `contents` object.
            unsafe {
                let transaction = class!(CATransaction);
                let _: () = msg_send![transaction, begin];
                let _: () = msg_send![transaction, setDisableActions: true];
                let _: () = msg_send![self.layer, setContents: surface.cast::<AnyObject>()];
                for mirror in self
                    .mirrors
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                {
                    let _: () = msg_send![mirror.0, setContents: surface.cast::<AnyObject>()];
                }
                let _: () = msg_send![transaction, commit];
                CFRetain(surface);
            }
        });
        *self.shown.lock().unwrap_or_else(|e| e.into_inner()) = Some(SurfaceHandle(surface));
    }

    /// Shows every frame on `layer` too, starting with the one on screen.
    /// Main thread; `layer` is retained until [`Self::remove_mirror`].
    pub fn add_mirror(&self, layer: *mut AnyObject) {
        // SAFETY: a live layer, retained here and released on removal.
        unsafe {
            let _: *mut AnyObject = msg_send![layer, retain];
        }
        self.mirrors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(LayerHandle(layer));
        let shown = self.shown.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(surface) = shown.as_ref() {
            autoreleasepool(|_| {
                // SAFETY: as in `show`; the surface stays retained while
                // `shown` is locked.
                unsafe {
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    let _: () = msg_send![layer, setContents: surface.0.cast::<AnyObject>()];
                    let _: () = msg_send![transaction, commit];
                }
            });
        }
    }

    pub fn remove_mirror(&self, layer: *mut AnyObject) {
        let mut mirrors = self.mirrors.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = mirrors.iter().position(|mirror| mirror.0 == layer) {
            let mirror = mirrors.remove(index);
            // SAFETY: balances the retain in `add_mirror`.
            unsafe {
                let _: () = msg_send![mirror.0, release];
            }
        }
    }

    /// Fits the whole frame inside the layer, letterboxed, instead of
    /// filling it: for while libmpv draws at another shape, for the wall.
    pub fn set_aspect_fit(&self, fit: bool) {
        autoreleasepool(|_| {
            // SAFETY: one property change of a live layer in a transaction.
            unsafe {
                let transaction = class!(CATransaction);
                let _: () = msg_send![transaction, begin];
                let _: () = msg_send![transaction, setDisableActions: true];
                let gravity = ns_string(if fit { c"resizeAspect" } else { c"resize" });
                let _: () = msg_send![self.layer, setContentsGravity: gravity];
                let _: () = msg_send![transaction, commit];
            }
        });
    }

    /// The pixels on screen, top row first, as packed BGRA.
    #[cfg(test)]
    pub fn read_shown(&self) -> Option<(u32, u32, Vec<u8>)> {
        let shown = self.shown.lock().unwrap_or_else(|e| e.into_inner());
        shown.as_ref().map(|surface| read_surface(surface.0))
    }

    pub(crate) fn raw(&self) -> *mut AnyObject {
        self.layer
    }
}

impl Drop for SharedLayer {
    fn drop(&mut self) {
        // SAFETY: balances `new` and `add_mirror`.
        unsafe {
            for mirror in self
                .mirrors
                .get_mut()
                .unwrap_or_else(|e| e.into_inner())
                .drain(..)
            {
                let _: () = msg_send![mirror.0, release];
            }
            let _: () = msg_send![self.layer, release];
        }
    }
}

fn ns_string(text: &CStr) -> *mut AnyObject {
    // SAFETY: a NUL-terminated UTF-8 string; the result is autoreleased.
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

/// The view that hosts the video layer, beneath GPUI's view in whichever
/// window shows the video. Main thread only.
pub struct VideoView {
    view: *mut AnyObject,
    /// GPUI's view the video view sits under, if attached.
    host: std::cell::Cell<*mut AnyObject>,
    frame: std::cell::Cell<CGRect>,
    hidden: std::cell::Cell<bool>,
    subtitles: std::cell::RefCell<SubtitleLayers>,
}

/// Subtitle images in their own layers above AVPlayer's and beneath GPUI's
/// view, so a changing subtitle recomposites only these layers, not the
/// window. They move with the video view into picture in picture.
#[derive(Default)]
struct SubtitleLayers {
    /// Flipped, so frames count from the top like GPUI's; made on first use.
    container: Option<*mut AnyObject>,
    shown: Vec<(SubtitleImage, *mut AnyObject)>,
}

/// Premultiplied BGRA pixels and where they go, in points from the video
/// view's top-left corner.
#[derive(Clone)]
pub struct SubtitleImage {
    pub pixels: std::sync::Arc<Vec<u8>>,
    pub width: usize,
    pub height: usize,
    pub frame: CGRect,
}

impl SubtitleImage {
    /// A CGImage that holds the pixels without copying them.
    unsafe fn cg_image(&self) -> *mut c_void {
        unsafe extern "C" fn release(info: *mut c_void, _: *const c_void, _: usize) {
            // SAFETY: balances `Arc::into_raw` below, once.
            drop(unsafe { std::sync::Arc::from_raw(info.cast_const().cast::<Vec<u8>>()) });
        }
        if self.pixels.len() != self.width * self.height * 4 {
            return ptr::null_mut();
        }
        // SAFETY: the provider keeps the pixels alive until it releases them.
        unsafe {
            let info = std::sync::Arc::into_raw(self.pixels.clone());
            let provider = CGDataProviderCreateWithData(
                info.cast_mut().cast(),
                self.pixels.as_ptr().cast(),
                self.pixels.len(),
                Some(release),
            );
            if provider.is_null() {
                return ptr::null_mut();
            }
            let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            // kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst: BGRA.
            let image = CGImageCreate(
                self.width,
                self.height,
                8,
                32,
                self.width * 4,
                space,
                (2 << 12) | 2,
                provider,
                ptr::null(),
                true,
                0,
            );
            CGColorSpaceRelease(space);
            CGDataProviderRelease(provider);
            image
        }
    }
}

impl VideoView {
    pub fn new(layer: &SharedLayer) -> Result<Self> {
        autoreleasepool(|_| {
            // SAFETY: standard NSView API on the main thread. Setting the
            // layer before `wantsLayer` makes a layer-hosting view, whose
            // layer AppKit never draws into.
            unsafe {
                let view: *mut AnyObject = msg_send![class!(NSView), alloc];
                let view: *mut AnyObject = msg_send![view, initWithFrame: CGRect::default()];
                ensure!(!view.is_null(), "Could not create the video view");
                let _: () = msg_send![view, setLayer: layer.raw()];
                let _: () = msg_send![view, setWantsLayer: true];
                let _: () = msg_send![view, setHidden: true];
                Ok(Self {
                    view,
                    host: std::cell::Cell::new(ptr::null_mut()),
                    frame: std::cell::Cell::new(CGRect::default()),
                    hidden: std::cell::Cell::new(true),
                    subtitles: Default::default(),
                })
            }
        })
    }

    /// Moves the video beneath `gpui_view`, GPUI's NSView for a window, and
    /// lets the video show through GPUI's layer there.
    pub fn attach(&self, gpui_view: *mut c_void) -> Result<()> {
        let gpui_view = gpui_view.cast::<AnyObject>();
        if self.host.get() == gpui_view {
            return Ok(());
        }
        autoreleasepool(|_| {
            // SAFETY: live views on the main thread.
            unsafe {
                let superview: *mut AnyObject = msg_send![gpui_view, superview];
                ensure!(!superview.is_null(), "The window has no content view");
                let _: () = msg_send![self.view, removeFromSuperview];
                // NSWindowBelow.
                let _: () = msg_send![superview, addSubview: self.view, positioned: -1isize, relativeTo: gpui_view];
                let gpui_layer: *mut AnyObject = msg_send![gpui_view, layer];
                if !gpui_layer.is_null() {
                    // GPUI clears to transparent black on a non-opaque layer.
                    let _: () = msg_send![gpui_layer, setOpaque: false];
                }
                self.host.set(gpui_view);
                self.frame.set(CGRect::default());
                Ok(())
            }
        })
    }

    /// Places the video at `bounds`, in points from the window content's
    /// top-left corner.
    pub fn place(&self, left: f64, top: f64, width: f64, height: f64) {
        let host = self.host.get();
        if host.is_null() {
            return;
        }
        // SAFETY: live views on the main thread.
        unsafe {
            let superview: *mut AnyObject = msg_send![self.view, superview];
            if superview.is_null() {
                return;
            }
            let content: CGRect = msg_send![superview, bounds];
            let flipped: bool = msg_send![superview, isFlipped];
            let y = if flipped {
                top
            } else {
                content.size.height - top - height
            };
            let frame = CGRect {
                origin: CGPoint { x: left, y },
                size: CGSize { width, height },
            };
            if frame != self.frame.get() {
                let transaction = class!(CATransaction);
                let _: () = msg_send![transaction, begin];
                let _: () = msg_send![transaction, setDisableActions: true];
                let _: () = msg_send![self.view, setFrame: frame];
                let _: () = msg_send![transaction, commit];
                self.frame.set(frame);
            }
        }
    }

    /// Shows `images` over the video, in this order, replacing those shown
    /// before. Unchanged images keep their layers.
    pub fn show_subtitles(&self, images: &[SubtitleImage]) {
        let mut layers = self.subtitles.borrow_mut();
        let same = |(old, _): &(SubtitleImage, _), new: &SubtitleImage| {
            std::sync::Arc::ptr_eq(&old.pixels, &new.pixels) && old.frame == new.frame
        };
        if layers.shown.len() == images.len()
            && layers
                .shown
                .iter()
                .zip(images)
                .all(|(old, new)| same(old, new))
        {
            return;
        }
        autoreleasepool(|_| {
            // SAFETY: layers made, changed and released on the main thread,
            // inside one transaction; each layer is retained once, here.
            unsafe {
                let transaction = class!(CATransaction);
                let _: () = msg_send![transaction, begin];
                let _: () = msg_send![transaction, setDisableActions: true];
                let container = *layers.container.get_or_insert_with(|| {
                    let container: *mut AnyObject = msg_send![class!(CALayer), new];
                    let _: () = msg_send![container, setGeometryFlipped: true];
                    // Above AVPlayer's layer, which is added for each video.
                    let _: () = msg_send![container, setZPosition: 1f64];
                    let video: *mut AnyObject = msg_send![self.view, layer];
                    let bounds: CGRect = msg_send![video, bounds];
                    let _: () = msg_send![container, setFrame: bounds];
                    // Width and height follow the video layer's.
                    let _: () = msg_send![container, setAutoresizingMask: 18u32];
                    let _: () = msg_send![video, addSublayer: container];
                    container
                });
                let mut old = std::mem::take(&mut layers.shown);
                for (order, image) in images.iter().enumerate() {
                    let layer = match old
                        .iter()
                        .position(|(shown, _)| std::sync::Arc::ptr_eq(&shown.pixels, &image.pixels))
                    {
                        Some(index) => old.swap_remove(index).1,
                        None => {
                            let layer: *mut AnyObject = msg_send![class!(CALayer), new];
                            let contents = image.cg_image();
                            if !contents.is_null() {
                                let _: () =
                                    msg_send![layer, setContents: contents.cast::<AnyObject>()];
                                CFRelease(contents.cast_const());
                            }
                            let _: () = msg_send![container, addSublayer: layer];
                            layer
                        }
                    };
                    let _: () = msg_send![layer, setFrame: image.frame];
                    let _: () = msg_send![layer, setZPosition: order as f64];
                    layers.shown.push((image.clone(), layer));
                }
                for (_, layer) in old {
                    let _: () = msg_send![layer, removeFromSuperlayer];
                    let _: () = msg_send![layer, release];
                }
                let _: () = msg_send![transaction, commit];
            }
        });
    }

    pub fn set_visible(&self, visible: bool) {
        if self.hidden.get() == !visible {
            return;
        }
        // SAFETY: a live view on the main thread.
        unsafe {
            let _: () = msg_send![self.view, setHidden: !visible];
        }
        self.hidden.set(!visible);
    }
}

impl Drop for VideoView {
    fn drop(&mut self) {
        // SAFETY: balances `alloc`/`init` and the subtitle layers' `new`;
        // removed from its window first.
        unsafe {
            let layers = self.subtitles.get_mut();
            for (_, layer) in layers.shown.drain(..) {
                let _: () = msg_send![layer, release];
            }
            if let Some(container) = layers.container.take() {
                let _: () = msg_send![container, release];
            }
            let _: () = msg_send![self.view, removeFromSuperview];
            let _: () = msg_send![self.view, release];
        }
    }
}

unsafe extern "C" {
    fn glGetString(name: u32) -> *const c_char;
    fn glGetStringi(name: u32, index: u32) -> *const c_char;
}

/// `GL_VERSION`.
const GL_VERSION: u32 = 0x1F02;

/// `glGetString` as libmpv sees it: OpenGL 3.2.
extern "C" fn gl_string(name: u32) -> *const c_char {
    if name == GL_VERSION {
        return c"3.2 Flick (Metal)".as_ptr();
    }
    // SAFETY: called by libmpv on the render thread, its context current.
    unsafe { glGetString(name) }
}

/// `glGetStringi` as libmpv sees it: without `GL_ARB_timer_query`.
extern "C" fn gl_string_at(name: u32, index: u32) -> *const c_char {
    // SAFETY: as in `gl_string`.
    let value = unsafe { glGetStringi(name, index) };
    if !value.is_null() && unsafe { CStr::from_ptr(value) } == c"GL_ARB_timer_query" {
        return c"GL_FLICK_timer_query_hidden".as_ptr();
    }
    value
}
