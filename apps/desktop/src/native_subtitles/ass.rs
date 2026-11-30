//! Render the authored ASS script with the same libass ABI used by libmpv.

use super::bitmap::{Bitmap, Fit, over, premultiply, scale};
use crate::subtitles::{Caption, Cue, Frame, Timeline};
use anyhow::{Result, ensure};
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, OnceLock};

pub struct Font {
    pub name: String,
    pub data: Vec<u8>,
}

pub enum Source {
    Script(Vec<u8>),
    Matroska {
        header: Arc<[u8]>,
        fonts: Arc<[Font]>,
    },
}

pub struct Packet {
    start: i64,
    duration: i64,
    data: Vec<u8>,
}

impl Packet {
    pub fn new(start: f64, end: f64, data: Vec<u8>) -> Result<Self> {
        ensure!(
            !data.contains(&0) && std::str::from_utf8(&data)?.splitn(9, ',').count() == 9,
            "Invalid Matroska ASS event"
        );
        let start_ms = (start * 1000.).round() as i64;
        let end_ms = (end * 1000.).round() as i64;
        Ok(Self {
            start: start_ms,
            duration: end_ms.saturating_sub(start_ms).max(0),
            data,
        })
    }
}

type Handle = *mut c_void;

/// The shortest interval between two drawings of an animated frame.
const ANIMATION_FRAME_MS: i64 = 20;

/// `ASS_OVERRIDE_BIT_SELECTIVE_FONT_SCALE` in libass's public header.
const SELECTIVE_FONT_SCALE: c_int = 1 << 1;

/// libass's message callback. Its `va_list` is passed as a pointer on both
/// macOS architectures, so it goes straight on to `vsnprintf`.
type MessageCallback = unsafe extern "C" fn(c_int, *const c_char, *mut c_void, *mut c_void);

unsafe extern "C" {
    fn vsnprintf(
        buffer: *mut c_char,
        size: usize,
        format: *const c_char,
        args: *mut c_void,
    ) -> c_int;
}

/// Sends libass's messages to Flick's log, as libmpv sends them to its own,
/// instead of to standard error.
unsafe extern "C" fn log_message(
    level: c_int,
    format: *const c_char,
    args: *mut c_void,
    _: *mut c_void,
) {
    if level > 4 || format.is_null() {
        return;
    }
    let mut buffer = [0 as c_char; 512];
    // SAFETY: libass passes a format and its arguments; vsnprintf writes at
    // most the buffer's length, NUL included.
    let message = unsafe {
        vsnprintf(buffer.as_mut_ptr(), buffer.len(), format, args);
        CStr::from_ptr(buffer.as_ptr()).to_string_lossy()
    };
    if level <= 1 {
        tracing::warn!(target: "libass", "{message}");
    } else {
        tracing::debug!(target: "libass", "{message}");
    }
}

// Public libass 9 structs. Only the prefix of ASS_Track and ASS_Image is
// used. ASS_Event's full layout is needed to index its contiguous array.
#[repr(C)]
struct Track {
    n_styles: c_int,
    max_styles: c_int,
    n_events: c_int,
    max_events: c_int,
    styles: Handle,
    events: *const Event,
}

#[repr(C)]
struct Event {
    start: i64,
    duration: i64,
    read_order: c_int,
    layer: c_int,
    style: c_int,
    name: *const c_char,
    margin_l: c_int,
    margin_r: c_int,
    margin_v: c_int,
    effect: *const c_char,
    text: *const c_char,
    render_priv: Handle,
}

#[repr(C)]
struct Image {
    width: c_int,
    height: c_int,
    stride: c_int,
    bitmap: *const u8,
    color: u32,
    x: c_int,
    y: c_int,
    next: *const Image,
}

struct Api {
    _library: Library,
    library_init: unsafe extern "C" fn() -> Handle,
    set_message_cb: unsafe extern "C" fn(Handle, Option<MessageCallback>, *mut c_void),
    library_done: unsafe extern "C" fn(Handle),
    renderer_init: unsafe extern "C" fn(Handle) -> Handle,
    renderer_done: unsafe extern "C" fn(Handle),
    new_track: unsafe extern "C" fn(Handle) -> *mut Track,
    free_track: unsafe extern "C" fn(*mut Track),
    read_memory: unsafe extern "C" fn(Handle, *mut c_char, usize, *mut c_char) -> *mut Track,
    process_codec_private: unsafe extern "C" fn(*mut Track, *const c_char, c_int),
    process_chunk: unsafe extern "C" fn(*mut Track, *const c_char, c_int, i64, i64),
    add_font: unsafe extern "C" fn(Handle, *const c_char, *const c_char, c_int),
    set_extract_fonts: unsafe extern "C" fn(Handle, c_int),
    set_fonts:
        unsafe extern "C" fn(Handle, *const c_char, *const c_char, c_int, *const c_char, c_int),
    set_frame_size: unsafe extern "C" fn(Handle, c_int, c_int),
    set_storage_size: unsafe extern "C" fn(Handle, c_int, c_int),
    set_font_scale: unsafe extern "C" fn(Handle, f64),
    set_line_position: unsafe extern "C" fn(Handle, f64),
    set_selective_style_override_enabled: unsafe extern "C" fn(Handle, c_int),
    render_frame: unsafe extern "C" fn(Handle, *mut Track, i64, *mut c_int) -> *const Image,
}

fn api() -> Result<&'static Api> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| load().map_err(|err| format!("{err:#}")))
        .as_ref()
        .map_err(|err| anyhow::anyhow!("{err}"))
}

fn load() -> Result<Api> {
    let name = "libass.9.dylib";
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(directory) = exe.parent()
    {
        candidates.push(directory.join("../Frameworks").join(name));
    }
    if let Some(mpv) = std::env::var_os("FLICK_MPV_LIBRARY")
        && let Some(directory) = std::path::Path::new(&mpv).parent()
    {
        candidates.push(directory.join(name));
    }
    candidates.push(PathBuf::from("/opt/homebrew/lib").join(name));
    let mut errors = Vec::new();
    for path in candidates {
        // SAFETY: load a versioned libass dylib from the app or configured library directory.
        match unsafe { load_api(&path) } {
            Ok(api) => return Ok(api),
            Err(error) => errors.push(format!("{}: {error:#}", path.display())),
        }
    }
    anyhow::bail!("Could not load libass: {}", errors.join(", "))
}

unsafe fn load_api(path: &std::path::Path) -> Result<Api> {
    // SAFETY: symbols below are the public C ABI of libass 9. The library
    // remains loaded for as long as any of the function pointers are used.
    unsafe {
        let library = Library::new(path)?;
        macro_rules! symbol {
            ($name:ident) => {
                *library.get(concat!("ass_", stringify!($name), "\0").as_bytes())?
            };
        }
        Ok(Api {
            library_init: symbol!(library_init),
            set_message_cb: symbol!(set_message_cb),
            library_done: symbol!(library_done),
            renderer_init: symbol!(renderer_init),
            renderer_done: symbol!(renderer_done),
            new_track: symbol!(new_track),
            free_track: symbol!(free_track),
            read_memory: symbol!(read_memory),
            process_codec_private: symbol!(process_codec_private),
            process_chunk: symbol!(process_chunk),
            add_font: symbol!(add_font),
            set_extract_fonts: symbol!(set_extract_fonts),
            set_fonts: symbol!(set_fonts),
            set_frame_size: symbol!(set_frame_size),
            set_storage_size: symbol!(set_storage_size),
            set_font_scale: symbol!(set_font_scale),
            set_line_position: symbol!(set_line_position),
            set_selective_style_override_enabled: symbol!(set_selective_style_override_enabled),
            render_frame: symbol!(render_frame),
            _library: library,
        })
    }
}

struct Timing {
    start: i64,
    end: i64,
    animated: bool,
}

pub struct Renderer {
    api: &'static Api,
    library: Handle,
    renderer: Handle,
    track: *mut Track,
    size: (u32, u32),
    /// libmpv's `sub-scale` and `sub-pos` as last given to libass.
    style: (f32, u32),
    frame: Vec<Bitmap>,
    static_interval: Option<(i64, i64)>,
    /// When an animated frame was last drawn, in script milliseconds.
    drawn_at: Option<i64>,
    events: Vec<Timing>,
    ends: Vec<i64>,
    secondary: Timeline,
}

impl Renderer {
    pub fn new(source: &Source, storage: Option<(u32, u32)>) -> Result<Self> {
        let api = api()?;
        // SAFETY: handles are created and owned by this renderer. Each
        // allocation is checked and Drop releases any successful allocations.
        unsafe {
            let mut this = Self {
                api,
                library: (api.library_init)(),
                renderer: ptr::null_mut(),
                track: ptr::null_mut(),
                size: (0, 0),
                style: (1., 100),
                frame: Vec::new(),
                static_interval: None,
                drawn_at: None,
                events: Vec::new(),
                ends: Vec::new(),
                secondary: Timeline::default(),
            };
            ensure!(!this.library.is_null(), "Could not initialize libass");
            (api.set_message_cb)(this.library, Some(log_message), ptr::null_mut());
            (api.set_extract_fonts)(this.library, 1);
            this.track = match source {
                Source::Script(bytes) => {
                    let mut bytes = bytes.clone();
                    (api.read_memory)(
                        this.library,
                        bytes.as_mut_ptr().cast(),
                        bytes.len(),
                        ptr::null_mut(),
                    )
                }
                Source::Matroska { header, fonts } => {
                    for font in fonts.iter() {
                        if let Ok(name) = CString::new(font.name.as_str()) {
                            (api.add_font)(
                                this.library,
                                name.as_ptr(),
                                font.data.as_ptr().cast(),
                                font.data.len().try_into()?,
                            );
                        }
                    }
                    let track = (api.new_track)(this.library);
                    if !track.is_null() {
                        (api.process_codec_private)(
                            track,
                            header.as_ptr().cast(),
                            header.len() as c_int,
                        );
                    }
                    track
                }
            };
            ensure!(!this.track.is_null(), "Could not open ASS track");
            this.renderer = (api.renderer_init)(this.library);
            ensure!(
                !this.renderer.is_null(),
                "Could not initialize ASS renderer"
            );
            // AUTODETECT uses Core Text on macOS, with embedded fonts
            // available for fonts declared or referenced by the subtitle.
            (api.set_fonts)(
                this.renderer,
                ptr::null(),
                c"Arial".as_ptr(),
                1,
                ptr::null(),
                1,
            );
            if let Some((w, h)) = storage {
                (api.set_storage_size)(this.renderer, w as c_int, h as c_int);
            }
            // As libmpv with sub-ass-override=scale, Flick's default: the
            // user's size applies to events the script doesn't position.
            (api.set_selective_style_override_enabled)(this.renderer, SELECTIVE_FONT_SCALE);
            this.index(0);
            Ok(this)
        }
    }

    pub fn append(&mut self, packets: Vec<Packet>) {
        // SAFETY: track and packet pointers are live for these calls.
        unsafe {
            let first = (*self.track).n_events;
            for packet in packets {
                (self.api.process_chunk)(
                    self.track,
                    packet.data.as_ptr().cast(),
                    packet.data.len() as c_int,
                    packet.start,
                    packet.duration,
                );
            }
            self.index(first);
        }
    }

    fn index(&mut self, start: c_int) {
        self.static_interval = None;
        let mut secondary = Vec::new();
        // SAFETY: libass owns the event array and strings, which remain
        // stable until the next libass call that modifies the track.
        unsafe {
            for i in start..(*self.track).n_events {
                let event = &*(*self.track).events.add(i as usize);
                let text = string(event.text);
                let effect = string(event.effect);
                let end = event.start.saturating_add(event.duration);
                if end <= event.start {
                    continue;
                }
                let (plain, animated) = dialogue(text);
                self.events.push(Timing {
                    start: event.start,
                    end,
                    animated: animated || !effect.is_empty(),
                });
                secondary.extend(Cue::new(
                    event.start as f64 / 1000.,
                    end as f64 / 1000.,
                    Caption::plain(&plain),
                ));
            }
        }
        self.secondary.extend(secondary);
        self.events.sort_by_key(|event| event.start);
        self.ends.clear();
        let mut end = i64::MIN;
        self.ends.extend(self.events.iter().map(|event| {
            end = end.max(event.end);
            end
        }));
    }

    pub fn secondary(&self, time: f64) -> (Vec<Arc<Caption>>, Option<f64>) {
        self.secondary.at(time, 0.)
    }

    pub fn at(&mut self, time: f64, frame: Frame) -> (Vec<Bitmap>, Option<f64>, bool) {
        let ms = (time * 1000.).floor() as i64;
        let size = frame.size;
        let style = (frame.scale, frame.position.min(100));
        if self.size == size
            && self.style == style
            && let Some((start, end)) = self.static_interval
            && (start..end).contains(&ms)
        {
            return (self.frame.clone(), Some(end as f64 / 1000.), false);
        }
        self.static_interval = None;
        let first = self.ends.partition_point(|end| *end <= ms);
        let last = self.events.partition_point(|event| event.start <= ms);
        let mut next = self.events.get(last).map(|event| event.start);
        let mut animated = false;
        for event in self.events[first..last]
            .iter()
            .filter(|event| event.end > ms)
        {
            next = Some(next.map_or(event.end, |next| next.min(event.end)));
            animated |= event.animated;
        }
        if first == last || size.0 == 0 || size.1 == 0 {
            return (Vec::new(), next.map(|ms| ms as f64 / 1000.), false);
        }
        // Several callers refresh the overlay; draw animation at most about
        // once a video frame, as libmpv does, not on each call.
        if animated
            && self.size == size
            && self.style == style
            && self
                .drawn_at
                .is_some_and(|drawn| (0..ANIMATION_FRAME_MS).contains(&(ms - drawn)))
        {
            return (self.frame.clone(), next.map(|ms| ms as f64 / 1000.), true);
        }
        self.drawn_at = animated.then_some(ms);
        // SAFETY: the renderer and track are live. libass owns the linked
        // image list until the next render call. Read it only on changes.
        unsafe {
            let resized = self.size != size || self.style != style;
            if self.size != size {
                (self.api.set_frame_size)(self.renderer, size.0 as c_int, size.1 as c_int);
            }
            if self.style != style {
                (self.api.set_font_scale)(self.renderer, f64::from(style.0));
                (self.api.set_line_position)(self.renderer, f64::from(100 - style.1));
            }
            let mut changed = 0;
            let images = (self.api.render_frame)(self.renderer, self.track, ms, &mut changed);
            if changed != 0 || resized {
                self.frame = composite(images, size);
            }
        }
        self.size = size;
        self.style = style;
        if !animated {
            self.static_interval = next.map(|end| (ms, end));
        }
        (
            self.frame.clone(),
            next.map(|ms| ms as f64 / 1000.),
            animated,
        )
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: free each live handle once, with the library last.
        unsafe {
            if !self.track.is_null() {
                (self.api.free_track)(self.track);
            }
            if !self.renderer.is_null() {
                (self.api.renderer_done)(self.renderer);
            }
            if !self.library.is_null() {
                (self.api.library_done)(self.library);
            }
        }
    }
}

unsafe fn string<'a>(value: *const c_char) -> &'a str {
    if value.is_null() {
        ""
    } else {
        // SAFETY: caller supplies a libass-owned, NUL-terminated string.
        unsafe { CStr::from_ptr(value) }
            .to_str()
            .unwrap_or_default()
    }
}

/// libmpv presents the secondary ASS track as text with styling stripped.
fn dialogue(mut text: &str) -> (String, bool) {
    let mut plain = String::new();
    let mut animated = false;
    let mut drawing = false;
    while let Some((before, rest)) = text.split_once('{') {
        let Some((tags, after)) = rest.split_once('}') else {
            break;
        };
        if !drawing {
            plain.push_str(before);
        }
        for tag in tags.split('\\').skip(1) {
            animated |= ["move", "t", "fad", "k", "K"]
                .iter()
                .any(|key| tag.starts_with(key));
            if let Some(mode) = tag.strip_prefix('p')
                && let Some(digit) = mode.as_bytes().first().filter(|b| b.is_ascii_digit())
            {
                drawing = *digit != b'0';
            }
        }
        text = after;
    }
    if !drawing {
        plain.push_str(text);
    }
    (
        plain
            .replace("\\N", "\n")
            .replace("\\n", " ")
            .replace("\\h", "\u{a0}"),
        animated,
    )
}

/// Composites libass's glyph, border and shadow masks, which arrive
/// clipped and back to front, into premultiplied BGRA. Rows apart become
/// separate images, so a sign at the top and dialogue at the bottom are two
/// small images rather than one mostly empty one.
unsafe fn composite(mut images: *const Image, plane: (u32, u32)) -> Vec<Bitmap> {
    let mut layers = Vec::new();
    // SAFETY: caller holds a live libass image list from ass_render_frame.
    while let Some(image) = unsafe { images.as_ref() } {
        images = image.next;
        if image.width <= 0
            || image.height <= 0
            || image.stride < image.width
            || image.bitmap.is_null()
        {
            continue;
        }
        let bounds = (
            image.x.max(0),
            image.y.max(0),
            image.x.saturating_add(image.width).min(plane.0 as i32),
            image.y.saturating_add(image.height).min(plane.1 as i32),
        );
        if bounds.0 < bounds.2 && bounds.1 < bounds.3 {
            layers.push((image, bounds));
        }
    }
    let mut rows: Vec<_> = layers.iter().map(|(_, b)| (b.1, b.3)).collect();
    rows.sort_unstable();
    let mut bands: Vec<(i32, i32)> = Vec::new();
    for (top, bottom) in rows {
        match bands.last_mut() {
            Some(band) if top <= band.1 => band.1 = band.1.max(bottom),
            _ => bands.push((top, bottom)),
        }
    }
    bands
        .into_iter()
        .filter_map(|(y, bottom)| {
            let inside = || {
                layers
                    .iter()
                    .filter(move |(_, b)| b.1 >= y && b.3 <= bottom)
            };
            let x = inside().map(|(_, b)| b.0).min()?;
            let right = inside().map(|(_, b)| b.2).max()?;
            let w = (right - x) as usize;
            let h = (bottom - y) as usize;
            let mut bgra = vec![0; w * h * 4];
            for (image, (left, top, right, bottom)) in inside() {
                let [r, g, b, transparency] = image.color.to_be_bytes();
                let alpha = 255 - transparency;
                for row in *top..*bottom {
                    let width = (right - left) as usize;
                    let source = (row - image.y) as usize * image.stride as usize
                        + (left - image.x) as usize;
                    let target = ((row - y) as usize * w + (left - x) as usize) * 4;
                    // SAFETY: this row stops at its width, including the last
                    // row which libass may allocate without stride padding.
                    let mask =
                        unsafe { std::slice::from_raw_parts(image.bitmap.add(source), width) };
                    for (dest, &coverage) in bgra[target..target + width * 4]
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(mask)
                    {
                        match scale(coverage, alpha) {
                            0 => {}
                            255 => *dest = [b, g, r, 255],
                            alpha => over(dest, premultiply([b, g, r], alpha)),
                        }
                    }
                }
            }
            Bitmap::new(
                plane,
                (x as u32, y as u32, w as u32, h as u32),
                Fit::Rendered,
                bgra,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composites_libass_masks_with_clipping_stride_and_inverted_alpha() {
        let shadow_mask = [255u8, 255];
        let character_mask = [128u8];
        let shadow = Image {
            width: 2,
            height: 1,
            stride: 8,
            bitmap: shadow_mask.as_ptr(),
            color: 0xff00_007f,
            x: -1,
            y: 0,
            next: ptr::null(),
        };
        let character = Image {
            width: 1,
            height: 1,
            stride: 1,
            bitmap: character_mask.as_ptr(),
            color: 0x0000_ffff,
            x: 0,
            y: 0,
            next: &shadow,
        };
        let images = unsafe { composite(&character, (2, 2)) };
        let [image] = images.as_slice() else {
            panic!("expected one image")
        };
        assert_eq!((image.x, image.y, image.width), (0, 0, 1));
        assert_eq!(*image.pixels, [0, 0, 128, 128]);

        // Rows apart become separate images; overlapping rows share one.
        let white = |x, y, next| Image {
            width: 1,
            height: 2,
            stride: 1,
            bitmap: shadow_mask.as_ptr(),
            color: 0xffff_ff00,
            x,
            y,
            next,
        };
        let sign = white(0, 0, ptr::null());
        let dialogue = white(1, 5, &sign);
        let border = white(3, 6, &dialogue);
        let images = unsafe { composite(&border, (4, 8)) };
        assert_eq!(
            images
                .iter()
                .map(|image| (image.x, image.y, image.width, image.height))
                .collect::<Vec<_>>(),
            [(0, 0, 1, 2), (1, 5, 3, 3)]
        );
        assert_eq!(images[0].pixels[..4], [255; 4]);

        let mut premultiplied = [0; 4];
        over(&mut premultiplied, premultiply([0, 0, 255], 128));
        over(&mut premultiplied, premultiply([255, 0, 0], 128));
        assert_eq!(premultiplied, [128, 0, 64, 192]);
    }

    #[test]
    fn strips_ass_formatting_and_detects_dynamic_overrides() {
        assert_eq!(
            dialogue(r"{\move(1,2,3,4)\kf30}one\N{\p1}m 1 2{\p0}two"),
            ("one\ntwo".into(), true)
        );
        assert_eq!(dialogue(r"{\pos(1,2)\b1}still"), ("still".into(), false));
    }
}
