//! Picture adjustments for the playing video, as in VLC's Effects and
//! Filters and IINA's Video panel: aspect ratio, crop, zoom and pan,
//! rotation, flip and mirror, deinterlacing, a color equalizer, and video
//! effects. They last until another video opens.
//!
//! How each is done depends on the renderer:
//!
//! - **AVFoundation** (macOS, see `video_geometry`): Core Animation
//!   places the picture and applies the supported Core Image filters.
//! - **GPU presentation** (macOS, see `gpu_present`; Wayland, see
//!   `wayland_video`; X11, see `x11_video`; and Windows, see
//!   `windows_video`): libmpv's OpenGL or
//!   Direct3D 11 renderer applies the color equalizer, rotation
//!   (`video-rotate`), crop (`video-crop`), zoom, and pan itself, and the
//!   effects, flip, and mirror are small GLSL shaders at its `OUTPUT` hook,
//!   after scaling and before subtitles, so they cost a little GPU time at
//!   the window's size and leave subtitles readable. Decoded frames never
//!   leave the GPU, except for deinterlacing with an FFmpeg filter other than
//!   the GPU's own (`GPU_DEINTERLACER`).
//! - **Software presentation**: libmpv's software renderer
//!   (`video/out/libmpv_sw.c`) has no color equalizer and does not rotate;
//!   `vo_libmpv` declares `VO_CAP_ROTATE90`, so mpv never inserts a rotation
//!   filter either. Rotation, crop, flip, mirror, the equalizer, and most
//!   effects are therefore FFmpeg filters in mpv's `vf` chain, which cost
//!   CPU time on large videos while they are on. The software renderer also
//!   aborts in `mp_image_crop` when a file's rotation metadata reaches it,
//!   so those players run with `video-rotate=no` and the file's rotation
//!   from `demux-rotation` joins the user's turns in the same filter.

use crate::i18n::tr;
use crate::video_geometry::Geometry;

/// The deinterlacer that works on the GPU decoder's frames where they are:
/// VideoToolbox's Yadif on macOS, VAAPI's on Linux (where frames reach the
/// GPU renderer; see `wayland_video` and `x11_video`), and Direct3D 11's video
/// processor on Windows.
const GPU_DEINTERLACER: &str = if cfg!(target_os = "linux") {
    "vavpp"
} else if cfg!(target_os = "windows") {
    "d3d11vpp=deint=yes"
} else {
    "yadif_videotoolbox"
};

/// Automatic deinterlacing where libmpv's frames are in memory: Bob Weaver
/// at the frame rate, on frames flagged interlaced only. libmpv's own
/// automatic choice there is Bob Weaver at the field rate, which draws
/// twice as many pictures; VLC's default deinterlacer and Flick's on
/// AVFoundation give one picture a frame, as this does. The field-rate
/// filters stay a choice away (Bwdif, Yadif 2×).
const AUTO_DEINTERLACER: &str = "bwdif=mode=send_frame:deint=interlaced";

/// Aspect ratios offered, with their `video-aspect-override` values. The
/// first keeps the video's own.
pub const ASPECTS: [(&str, &str); 8] = [
    ("Default", "no"),
    ("16:9", "16:9"),
    ("4:3", "4:3"),
    ("16:10", "16:10"),
    ("21:9", "21:9"),
    ("2.35:1", "2.35"),
    ("5:4", "5:4"),
    ("1:1", "1"),
];

/// Crops offered, as width-to-height ratios of the picture shown. The first
/// keeps the whole picture.
pub const CROPS: [(&str, Option<f64>); 8] = [
    ("None", None),
    ("16:9", Some(16. / 9.)),
    ("4:3", Some(4. / 3.)),
    ("16:10", Some(16. / 10.)),
    ("21:9", Some(21. / 9.)),
    ("2.35:1", Some(2.35)),
    ("1:1", Some(1.)),
    ("9:16", Some(9. / 16.)),
];

pub fn aspect_label(index: usize) -> &'static str {
    if index == 0 {
        tr("Default")
    } else {
        ASPECTS[index].0
    }
}

pub fn crop_label(index: usize) -> &'static str {
    if index == 0 {
        tr("None")
    } else {
        CROPS[index].0
    }
}

/// How the picture fills the video area, as in VLC's Zoom menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Zoom {
    /// The whole picture, as large as fits.
    #[default]
    Fit,
    /// Fills the area, cutting off what doesn't fit.
    Fill,
    /// Half the video's own size: VLC's 1:2.
    Half,
    /// One video pixel per screen pixel: VLC's 1:1 Original.
    Original,
    /// Twice the video's own size: VLC's 2:1.
    Double,
}

impl Zoom {
    pub const ALL: [Self; 5] = [
        Self::Fit,
        Self::Fill,
        Self::Half,
        Self::Original,
        Self::Double,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Fit => tr("Fit"),
            Self::Fill => tr("Fill"),
            Self::Half => "1:2",
            Self::Original => "1:1",
            Self::Double => "2:1",
        }
    }
}

/// Deinterlacing, as in VLC's Deinterlace menu. Automatic, as VLC's is,
/// unless the user turns it off or chooses a filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Deinterlace {
    Off,
    /// Only video flagged as interlaced: libmpv's choice of filter, or on
    /// AVFoundation, VLC's default method on the GPU (`av_deinterlace`).
    #[default]
    Auto,
    /// The GPU's own deinterlacer, [`GPU_DEINTERLACER`]; only with GPU
    /// decoding.
    Gpu,
    /// Yadif at the frame rate.
    Yadif,
    /// Yadif at the field rate (double rate), VLC's "Yadif (2x)" and "Bob".
    Yadif2x,
    /// Bob Weaver: motion adaptive, double rate.
    Bwdif,
    /// The BBC's weighted field filter.
    W3fdif,
    /// Edge slope tracing.
    Estdif,
    /// Donald Graft's kernel deinterlacer.
    Kernel,
    /// Inverse telecine for film transferred to NTSC, VLC's "Film NTSC".
    Ivtc,
    /// Keeps one field and drops the other, VLC's "Discard".
    Discard,
}

impl Deinterlace {
    pub const ALL: [Self; 11] = [
        Self::Off,
        Self::Auto,
        Self::Gpu,
        Self::Yadif,
        Self::Yadif2x,
        Self::Bwdif,
        Self::W3fdif,
        Self::Estdif,
        Self::Kernel,
        Self::Ivtc,
        Self::Discard,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => tr("Off"),
            Self::Auto => tr("Auto"),
            Self::Gpu => "GPU",
            Self::Yadif => "Yadif",
            Self::Yadif2x => "Yadif 2×",
            Self::Bwdif => "Bwdif",
            Self::W3fdif => "W3FDIF",
            Self::Estdif => tr("Edge"),
            Self::Kernel => tr("Kernel"),
            Self::Ivtc => tr("Film (IVTC)"),
            Self::Discard => tr("Discard"),
        }
    }

    /// The FFmpeg filters for an explicit choice; None for Off and Auto,
    /// which are libmpv's `deinterlace` property.
    fn filter(self) -> Option<&'static str> {
        match self {
            Self::Off | Self::Auto => None,
            Self::Gpu => Some(GPU_DEINTERLACER),
            Self::Yadif => Some("yadif"),
            Self::Yadif2x => Some("yadif=mode=send_field"),
            Self::Bwdif => Some("bwdif"),
            Self::W3fdif => Some("w3fdif"),
            Self::Estdif => Some("estdif"),
            Self::Kernel => Some("kerndeint"),
            Self::Ivtc => Some("fieldmatch,yadif=deint=interlaced,decimate"),
            Self::Discard => Some("field=type=top"),
        }
    }
}

/// Video effects, as in VLC's Effects and Filters › Video Effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effect {
    Sharpen,
    Denoise,
    Deband,
    Grain,
    Blur,
    Grayscale,
    Sepia,
    Invert,
    Posterize,
    Edges,
    Vignette,
    Psychedelic,
    Wave,
    Ripple,
}

impl Effect {
    pub const ALL: [Self; 14] = [
        Self::Sharpen,
        Self::Denoise,
        Self::Deband,
        Self::Grain,
        Self::Blur,
        Self::Grayscale,
        Self::Sepia,
        Self::Invert,
        Self::Posterize,
        Self::Edges,
        Self::Vignette,
        Self::Psychedelic,
        Self::Wave,
        Self::Ripple,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sharpen => tr("Sharpen"),
            Self::Denoise => tr("Denoise"),
            Self::Deband => tr("Deband"),
            Self::Grain => tr("Film grain"),
            Self::Blur => tr("Blur"),
            Self::Grayscale => tr("Grayscale"),
            Self::Sepia => tr("Sepia"),
            Self::Invert => tr("Invert"),
            Self::Posterize => tr("Posterize"),
            Self::Edges => tr("Edges"),
            Self::Vignette => tr("Vignette"),
            Self::Psychedelic => tr("Psychedelic"),
            Self::Wave => tr("Wave"),
            Self::Ripple => tr("Ripple"),
        }
    }

    /// The FFmpeg filter for the software renderer; None where FFmpeg has
    /// no equivalent, so the effect needs GPU presentation.
    fn filter(self) -> Option<&'static str> {
        match self {
            Self::Sharpen => Some("unsharp=5:5:0.8"),
            Self::Denoise => Some("hqdn3d"),
            Self::Deband => Some("deband"),
            Self::Grain => Some("noise=alls=12:allf=t"),
            Self::Blur => Some("gblur=sigma=3"),
            Self::Grayscale => Some("hue=s=0"),
            Self::Sepia => {
                Some("colorchannelmixer=.393:.769:.189:0:.349:.686:.168:0:.272:.534:.131")
            }
            Self::Invert => Some("negate"),
            Self::Edges => Some("edgedetect=mode=colormix"),
            Self::Vignette => Some("vignette"),
            Self::Psychedelic => Some("hue=H=2*PI*t"),
            Self::Posterize | Self::Wave | Self::Ripple => None,
        }
    }

    /// Whether the software renderer can show this effect.
    pub fn in_software(self) -> bool {
        self.filter().is_some()
    }

    /// The body of the GLSL `hook()` for libmpv's renderer, at the `OUTPUT`
    /// hook. Deband is libmpv's own `deband` instead.
    fn shader(self) -> Option<&'static str> {
        Some(match self {
            Self::Deband => return None,
            Self::Sharpen => {
                "vec4 c = HOOKED_texOff(0.0);
    vec3 blur = (HOOKED_texOff(vec2(-1.0, 0.0)).rgb + HOOKED_texOff(vec2(1.0, 0.0)).rgb
        + HOOKED_texOff(vec2(0.0, -1.0)).rgb + HOOKED_texOff(vec2(0.0, 1.0)).rgb) * 0.25;
    return vec4(clamp(c.rgb + 0.8 * (c.rgb - blur), 0.0, 1.0), c.a);"
            }
            Self::Denoise => {
                // A 3×3 bilateral filter: neighbours that differ a lot,
                // such as edges, count for little.
                "vec4 c = HOOKED_texOff(0.0);
    vec3 sum = c.rgb;
    float weight = 1.0;
    for (int x = -1; x <= 1; x++) {
        for (int y = -1; y <= 1; y++) {
            if (x == 0 && y == 0) continue;
            vec3 s = HOOKED_texOff(vec2(float(x), float(y))).rgb;
            float w = exp(-dot(s - c.rgb, s - c.rgb) * 60.0);
            sum += s * w;
            weight += w;
        }
    }
    return vec4(sum / weight, c.a);"
            }
            Self::Grain => {
                "vec4 c = HOOKED_texOff(0.0);
    vec2 p = HOOKED_pos * HOOKED_size + vec2(float(frame) * 17.0, float(frame) * 31.0);
    float n = fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453) - 0.5;
    return vec4(clamp(c.rgb + n * 0.08, 0.0, 1.0), c.a);"
            }
            Self::Blur => {
                "vec4 sum = vec4(0.0);
    for (int x = -2; x <= 2; x++) {
        for (int y = -2; y <= 2; y++) {
            sum += HOOKED_texOff(vec2(float(x), float(y)) * 1.5);
        }
    }
    return sum / 25.0;"
            }
            Self::Grayscale => {
                "vec4 c = HOOKED_texOff(0.0);
    return vec4(vec3(dot(c.rgb, vec3(0.2126, 0.7152, 0.0722))), c.a);"
            }
            Self::Sepia => {
                "vec4 c = HOOKED_texOff(0.0);
    vec3 s = vec3(dot(c.rgb, vec3(0.393, 0.769, 0.189)),
                  dot(c.rgb, vec3(0.349, 0.686, 0.168)),
                  dot(c.rgb, vec3(0.272, 0.534, 0.131)));
    return vec4(min(s, 1.0), c.a);"
            }
            Self::Invert => {
                "vec4 c = HOOKED_texOff(0.0);
    return vec4(1.0 - c.rgb, c.a);"
            }
            Self::Posterize => {
                "vec4 c = HOOKED_texOff(0.0);
    return vec4(floor(c.rgb * 5.0 + 0.5) / 5.0, c.a);"
            }
            Self::Edges => {
                "#define L(x, y) dot(HOOKED_texOff(vec2(x, y)).rgb, vec3(0.299, 0.587, 0.114))
    float gx = -L(-1.0, -1.0) - 2.0 * L(-1.0, 0.0) - L(-1.0, 1.0)
        + L(1.0, -1.0) + 2.0 * L(1.0, 0.0) + L(1.0, 1.0);
    float gy = -L(-1.0, -1.0) - 2.0 * L(0.0, -1.0) - L(1.0, -1.0)
        + L(-1.0, 1.0) + 2.0 * L(0.0, 1.0) + L(1.0, 1.0);
    vec4 c = HOOKED_texOff(0.0);
    return vec4(c.rgb * clamp(length(vec2(gx, gy)) * 3.0, 0.0, 1.0), c.a);"
            }
            Self::Vignette => {
                "vec4 c = HOOKED_texOff(0.0);
    float d = distance(HOOKED_pos, vec2(0.5));
    return vec4(c.rgb * mix(0.2, 1.0, smoothstep(0.75, 0.3, d)), c.a);"
            }
            Self::Psychedelic => {
                "vec4 c = HOOKED_texOff(0.0);
    float a = float(frame) * 0.05;
    mat3 toYiq = mat3(0.299, 0.596, 0.211, 0.587, -0.274, -0.523, 0.114, -0.322, 0.312);
    mat3 toRgb = mat3(1.0, 1.0, 1.0, 0.956, -0.272, -1.106, 0.621, -0.647, 1.703);
    vec3 yiq = toYiq * c.rgb;
    yiq.yz = mat2(cos(a), sin(a), -sin(a), cos(a)) * yiq.yz;
    return vec4(clamp(toRgb * yiq, 0.0, 1.0), c.a);"
            }
            Self::Wave => {
                "vec2 p = HOOKED_pos;
    p.x += 0.012 * sin(p.y * 28.0 + float(frame) * 0.12);
    return HOOKED_tex(p);"
            }
            Self::Ripple => {
                "vec2 p = HOOKED_pos;
    vec2 d = p - vec2(0.5);
    float r = max(length(d), 0.001);
    p += d / r * 0.006 * sin(r * 70.0 - float(frame) * 0.25);
    return HOOKED_tex(p);"
            }
        })
    }
}

/// Where a 360° video is looked at: degrees right and up, and the field
/// of view across the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View360 {
    pub yaw: i32,
    pub pitch: i32,
    pub fov: i32,
}

impl Default for View360 {
    fn default() -> Self {
        Self {
            yaw: 0,
            pitch: 0,
            fov: 100,
        }
    }
}

/// VLC's Puzzle: the picture in a 4×4 grid of shuffled tiles, which a
/// click picks and a second click swaps, until it is whole again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Puzzle {
    /// The source tile drawn at each place, row by row.
    pub order: [u8; 16],
    /// The tile picked to swap.
    pub selected: Option<u8>,
}

impl Puzzle {
    /// A shuffle that isn't already solved, from `seed`.
    pub fn shuffled(seed: u64) -> Self {
        let mut order: [u8; 16] = std::array::from_fn(|index| index as u8);
        let mut state = seed | 1;
        loop {
            for index in (1..16).rev() {
                // xorshift64
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                order.swap(index, (state % (index as u64 + 1)) as usize);
            }
            if !order
                .iter()
                .enumerate()
                .all(|(index, tile)| index == *tile as usize)
            {
                return Self {
                    order,
                    selected: None,
                };
            }
        }
    }

    /// Picks `place`, or swaps it with the place picked before.
    pub fn click(&mut self, place: u8) {
        let place = place.min(15);
        match self.selected.take() {
            Some(first) if first != place => {
                self.order.swap(usize::from(first), usize::from(place))
            }
            Some(_) => {}
            None => self.selected = Some(place),
        }
    }

    pub fn solved(&self) -> bool {
        self.order
            .iter()
            .enumerate()
            .all(|(index, tile)| index == usize::from(*tile))
    }

    /// The order as shader parameters: libmpv allows a shader only a few,
    /// so four-bit tile numbers are packed six to a number, exactly within
    /// a float's 24-bit mantissa.
    fn options(&self) -> String {
        let pack = |tiles: &[u8]| {
            tiles
                .iter()
                .enumerate()
                .fold(0u32, |packed, (index, tile)| {
                    packed | u32::from(*tile) << (4 * index)
                })
        };
        format!(
            "ta={},tb={},tc={},pick={}",
            pack(&self.order[..6]),
            pack(&self.order[6..12]),
            pack(&self.order[12..]),
            self.selected.map_or(-1, i32::from)
        )
    }
}

/// The puzzle on the picture as decoded, so its tiles are the video's.
const PUZZLE_SHADER: &str = "//!PARAM ta\n//!TYPE float\n0.0\n\n//!PARAM tb\n//!TYPE float\n0.0\n\n//!PARAM tc\n//!TYPE float\n0.0\n\n//!PARAM pick\n//!TYPE float\n-1.0\n\n//!HOOK MAIN\n//!BIND HOOKED\n//!DESC Flick puzzle\nvec4 hook() {\n    vec2 cell = floor(HOOKED_pos * 4.0);\n    int place = int(cell.y) * 4 + int(cell.x);\n    int packed = place < 6 ? int(ta) : (place < 12 ? int(tb) : int(tc));\n    int shift = 4 * (place < 6 ? place : (place < 12 ? place - 6 : place - 12));\n    float tile = float((packed >> shift) & 15);\n    vec2 source = vec2(mod(tile, 4.0), floor(tile / 4.0));\n    vec2 inside = fract(HOOKED_pos * 4.0);\n    vec4 color = HOOKED_tex((source + inside) / 4.0);\n    vec2 edge = min(inside, 1.0 - inside) * HOOKED_size / 4.0;\n    if (min(edge.x, edge.y) < 1.5) color.rgb *= 0.35;\n    if (float(place) == pick && min(edge.x, edge.y) < 6.0) color.rgb = vec3(1.0, 0.8, 0.1);\n    return color;\n}\n";

/// The 360° viewer for libmpv's GPU renderer. The first pass keeps the
/// panorama as decoded; the second draws the view at the window's size, so
/// its shape is the window's. `yaw`, `pitch`, and `fov` are parameters set
/// through `glsl-shader-opts`, so looking around never rebuilds the shader.
const VIEW360_SHADER: &str = "//!HOOK MAIN
//!BIND HOOKED
//!SAVE FLICK360
//!DESC Flick 360 source
vec4 hook() { return HOOKED_texOff(0.0); }

//!PARAM yaw
//!TYPE float
0.0

//!PARAM pitch
//!TYPE float
0.0

//!PARAM fov
//!TYPE float
1.745

//!HOOK OUTPUT
//!BIND HOOKED
//!BIND FLICK360
//!DESC Flick 360 view
vec4 hook() {
    const float PI = 3.14159265;
    vec2 p = HOOKED_pos * 2.0 - 1.0;
    float aspect = HOOKED_size.x / HOOKED_size.y;
    float f = tan(fov * 0.5);
    vec3 d = normalize(vec3(p.x * f, -p.y * f / aspect, 1.0));
    float cp = cos(pitch), sp = sin(pitch);
    d = vec3(d.x, d.y * cp + d.z * sp, -d.y * sp + d.z * cp);
    float cy = cos(yaw), sy = sin(yaw);
    d = vec3(d.x * cy + d.z * sy, d.y, -d.x * sy + d.z * cy);
    float lon = atan(d.x, d.z);
    float lat = asin(clamp(d.y, -1.0, 1.0));
    return FLICK360_tex(vec2(lon / (2.0 * PI) + 0.5, 0.5 - lat / PI));
}
";

/// The filter that turns a picture `degrees` clockwise; None for none.
pub fn rotation_filter(degrees: u16) -> Option<&'static str> {
    match degrees % 360 {
        90 => Some("transpose=clock"),
        180 => Some("hflip,vflip"),
        270 => Some("transpose=cclock"),
        _ => None,
    }
}

/// Equalizer steps, in the −100 to 100 range of each color setting.
pub const COLOR_STEP: i32 = 10;
/// Zoom steps, in powers of two, for zooming in and out by key.
pub const ZOOM_STEP: f64 = 0.25;
/// Pan steps, as a fraction of the picture, for panning by key.
pub const PAN_STEP: f64 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Brightness,
    Contrast,
    Saturation,
    Gamma,
    Hue,
}

impl Color {
    pub const ALL: [Self; 5] = [
        Self::Brightness,
        Self::Contrast,
        Self::Saturation,
        Self::Gamma,
        Self::Hue,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Brightness => tr("Brightness"),
            Self::Contrast => tr("Contrast"),
            Self::Saturation => tr("Saturation"),
            Self::Gamma => tr("Gamma"),
            Self::Hue => tr("Hue"),
        }
    }

    /// libmpv's property for this color, which its GPU renderer applies.
    fn property(self) -> &'static str {
        match self {
            Self::Brightness => "brightness",
            Self::Contrast => "contrast",
            Self::Saturation => "saturation",
            Self::Gamma => "gamma",
            Self::Hue => "hue",
        }
    }
}

/// What the adjustments are applied to: the renderer, and the file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Target {
    /// libmpv's GPU renderer draws the picture; see the module docs.
    pub gpu: bool,
    /// Clockwise degrees the file's metadata asks for.
    pub file_rotation: u16,
    /// The video's stored size before rotation, when known.
    pub size: Option<(u32, u32)>,
    /// The video area's width over its height, for a 360° view, which
    /// takes the window's shape.
    pub area_aspect: Option<f32>,
    /// libmpv decodes the video on the CPU, so the GPU renderer's frames
    /// are in memory too, where a CPU filter costs no copy. Interlaced
    /// H.264, MPEG-2, and VC-1 decode this way on Apple silicon, whose
    /// VideoToolbox decodes none of them in hardware.
    pub software_decoding: bool,
}

/// A Core Image filter and its numeric inputs, for a Core Animation layer
/// to apply as it is composited; see [`VideoAdjust::layer_filters`].
#[derive(Clone, Debug, PartialEq)]
pub struct LayerFilter {
    pub name: &'static str,
    pub inputs: Vec<(&'static str, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoAdjust {
    /// An index into [`ASPECTS`].
    pub aspect: usize,
    /// An index into [`CROPS`].
    pub crop: usize,
    pub zoom: Zoom,
    /// Extra zoom in [`ZOOM_STEP`]s, from the zoom keys.
    pub zoom_steps: i32,
    /// Pan in [`PAN_STEP`]s, right and down.
    pub pan: (i32, i32),
    /// Clockwise degrees: 0, 90, 180, or 270.
    pub rotation: u16,
    /// Upside down.
    pub flip: bool,
    /// Left to right.
    pub mirror: bool,
    pub deinterlace: Deinterlace,
    /// The effects that are on, in [`Effect::ALL`] order.
    effects: Vec<Effect>,
    /// A 360° video looked at through a window, as VLC shows spherical
    /// video, instead of the whole stretched panorama.
    pub view360: Option<View360>,
    /// VLC's Puzzle effect, while it is on.
    pub puzzle: Option<Puzzle>,
    /// Each from −100 to 100; 0 leaves the picture unchanged.
    brightness: i32,
    contrast: i32,
    saturation: i32,
    gamma: i32,
    hue: i32,
}

impl VideoAdjust {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn geometry(&self) -> Geometry {
        Geometry {
            aspect: self.aspect,
            crop: self.crop,
            zoom: self.zoom,
            zoom_steps: self.zoom_steps,
            pan: self.pan,
            rotation: self.rotation,
            flip: self.flip,
            mirror: self.mirror,
        }
    }

    /// The colors and effects Core Image can apply alongside layer geometry.
    /// A chosen deinterlacing filter, 360°, the puzzle, and other effects
    /// use libmpv; automatic deinterlacing works on AVFoundation too.
    pub fn layer_filters(&self) -> Option<Vec<LayerFilter>> {
        if self.deinterlace.filter().is_some() || self.view360.is_some() || self.puzzle.is_some() {
            return None;
        }
        let filter = |name, inputs: &[(&'static str, f64)]| LayerFilter {
            name,
            inputs: inputs.to_vec(),
        };
        let mut filters = Vec::new();
        // As libmpv's video equalizer: brightness adds, contrast and
        // saturation scale from 0 to 2, gamma is a power of 8, and hue
        // turns up to half a circle either way.
        if (self.brightness, self.contrast, self.saturation) != (0, 0, 0) {
            filters.push(filter(
                "CIColorControls",
                &[
                    ("inputBrightness", f64::from(self.brightness) / 100.),
                    ("inputContrast", f64::from(self.contrast + 100) / 100.),
                    ("inputSaturation", f64::from(self.saturation + 100) / 100.),
                ],
            ));
        }
        if self.gamma != 0 {
            filters.push(filter(
                "CIGammaAdjust",
                &[("inputPower", 8f64.powf(-f64::from(self.gamma) / 100.))],
            ));
        }
        if self.hue != 0 {
            filters.push(filter(
                "CIHueAdjust",
                &[(
                    "inputAngle",
                    f64::from(self.hue) / 100. * std::f64::consts::PI,
                )],
            ));
        }
        for effect in Effect::ALL
            .into_iter()
            .filter(|&effect| self.effect(effect))
        {
            filters.push(match effect {
                Effect::Sharpen => filter("CISharpenLuminance", &[("inputSharpness", 0.8)]),
                Effect::Denoise => filter(
                    "CINoiseReduction",
                    &[("inputNoiseLevel", 0.02), ("inputSharpness", 0.4)],
                ),
                Effect::Blur => filter("CIGaussianBlur", &[("inputRadius", 3.)]),
                Effect::Grayscale => filter("CIColorControls", &[("inputSaturation", 0.)]),
                Effect::Sepia => filter("CISepiaTone", &[("inputIntensity", 1.)]),
                Effect::Invert => filter("CIColorInvert", &[]),
                Effect::Posterize => filter("CIColorPosterize", &[("inputLevels", 6.)]),
                Effect::Edges => filter("CIEdges", &[("inputIntensity", 4.)]),
                Effect::Vignette => {
                    filter("CIVignette", &[("inputIntensity", 1.), ("inputRadius", 2.)])
                }
                Effect::Deband
                | Effect::Grain
                | Effect::Psychedelic
                | Effect::Wave
                | Effect::Ripple => return None,
            });
        }
        Some(filters)
    }

    pub fn color(&self, color: Color) -> i32 {
        match color {
            Color::Brightness => self.brightness,
            Color::Contrast => self.contrast,
            Color::Saturation => self.saturation,
            Color::Gamma => self.gamma,
            Color::Hue => self.hue,
        }
    }

    /// Moves a color setting by `steps` of [`COLOR_STEP`], within −100 to 100.
    pub fn step_color(&mut self, color: Color, steps: i32) {
        let value = (self.color(color) + steps * COLOR_STEP).clamp(-100, 100);
        *match color {
            Color::Brightness => &mut self.brightness,
            Color::Contrast => &mut self.contrast,
            Color::Saturation => &mut self.saturation,
            Color::Gamma => &mut self.gamma,
            Color::Hue => &mut self.hue,
        } = value;
    }

    /// A quarter turn clockwise.
    pub fn rotate(&mut self) {
        self.rotation = (self.rotation + 90) % 360;
    }

    pub fn effect(&self, effect: Effect) -> bool {
        self.effects.contains(&effect)
    }

    pub fn toggle_effect(&mut self, effect: Effect) {
        if let Some(index) = self.effects.iter().position(|on| *on == effect) {
            self.effects.remove(index);
        } else {
            self.effects.push(effect);
            self.effects.sort();
        }
    }

    /// Zooms in (positive) or out by [`ZOOM_STEP`]s, within ¼× and 8×.
    pub fn step_zoom(&mut self, steps: i32) {
        self.zoom_steps = (self.zoom_steps + steps).clamp(-8, 12);
    }

    /// Pans by [`PAN_STEP`]s, within half the picture either way.
    pub fn step_pan(&mut self, x: i32, y: i32) {
        self.pan = (
            (self.pan.0 + x).clamp(-10, 10),
            (self.pan.1 + y).clamp(-10, 10),
        );
    }

    /// Turns the 360° view on, facing forward, or off.
    /// Turns the puzzle on, shuffled by `seed`, or off.
    pub fn toggle_puzzle(&mut self, seed: u64) {
        self.puzzle = match self.puzzle {
            Some(_) => None,
            None => Some(Puzzle::shuffled(seed)),
        };
    }

    pub fn toggle_view360(&mut self) {
        self.view360 = match self.view360 {
            Some(_) => None,
            None => Some(View360::default()),
        };
    }

    /// Looks right (positive) and up by degrees, within straight up and
    /// down; turning right keeps going round.
    pub fn look(&mut self, yaw: i32, pitch: i32) {
        if let Some(view) = &mut self.view360 {
            view.yaw = (view.yaw + yaw).rem_euclid(360);
            view.pitch = (view.pitch + pitch).clamp(-90, 90);
        }
    }

    /// Narrows (positive) or widens the 360° field of view, in degrees.
    pub fn zoom_view360(&mut self, degrees: i32) {
        if let Some(view) = &mut self.view360 {
            view.fov = (view.fov - degrees).clamp(30, 150);
        }
    }

    /// Back to the whole picture, unzoomed and centered.
    pub fn reset_zoom(&mut self) {
        self.zoom = Zoom::Fit;
        self.zoom_steps = 0;
        self.pan = (0, 0);
    }

    /// The software renderer's `vf` filter chain for a file whose metadata
    /// asks for `file_rotation` clockwise degrees; empty when nothing needs
    /// a filter. Deinterlacing comes first, on the frames as decoded.
    pub fn filters(&self, file_rotation: u16) -> String {
        let mut filters = Vec::new();
        if let Some(filter) = self
            .deinterlace
            .filter()
            .filter(|_| self.deinterlace != Deinterlace::Gpu)
        {
            filters.push(filter.to_owned());
        }
        // Turn first, so crop, flip, and mirror act on the picture as shown.
        if let Some(turn) = rotation_filter(file_rotation + self.rotation) {
            filters.push(turn.to_owned());
        }
        if let Some((_, Some(ratio))) = CROPS.get(self.crop) {
            // The largest centered area of that shape; brackets keep the
            // commas inside FFmpeg's expressions out of mpv's filter list.
            let ratio = number(*ratio);
            filters.push(format!(
                "crop=w=[min(iw,ih*{ratio})]:h=[min(ih,iw/{ratio})]"
            ));
        }
        if self.flip {
            filters.push("vflip".to_owned());
        }
        if self.mirror {
            filters.push("hflip".to_owned());
        }
        let (b, c, s, g) = (self.brightness, self.contrast, self.saturation, self.gamma);
        if b != 0 || c != 0 || s != 0 || g != 0 {
            // FFmpeg's eq: brightness −1 to 1 around 0, contrast and
            // saturation around 1, gamma 0.1 to 10 around 1. Half its
            // brightness range, doubling of contrast and saturation, and a
            // factor of two in gamma keep each end of the range usable.
            filters.push(format!(
                "eq=brightness={}:contrast={}:saturation={}:gamma={}",
                number(f64::from(b) / 200.),
                number(1. + f64::from(c) / 100.),
                number(1. + f64::from(s) / 100.),
                number(2f64.powf(f64::from(g) / 100.)),
            ));
        }
        if self.hue != 0 {
            // ±100 turns the hue up to half the color wheel either way.
            filters.push(format!("hue=h={}", number(f64::from(self.hue) * 1.8)));
        }
        filters.extend(
            self.effects
                .iter()
                .filter_map(|effect| effect.filter())
                .map(str::to_owned),
        );
        if let Some(view) = self.view360 {
            // FFmpeg's v360, on the CPU: a 16:9 window at 1920×1080.
            filters.push(format!(
                "v360=input=e:output=flat:yaw={}:pitch={}:h_fov={}:v_fov={}:w=1920:h=1080",
                view.yaw,
                view.pitch,
                view.fov,
                number(f64::from(view.fov) * 9. / 16.)
            ));
        }
        filters.join(",")
    }

    /// The GPU renderer's `vf` chain: only deinterlacing, which is the one
    /// adjustment that needs a filter there.
    fn gpu_filters(&self, target: Target) -> String {
        if self.auto_in_memory(target) {
            return AUTO_DEINTERLACER.to_owned();
        }
        self.deinterlace.filter().unwrap_or_default().to_owned()
    }

    /// Automatic deinterlacing on frames in memory, which Flick does with
    /// [`AUTO_DEINTERLACER`] rather than libmpv's `deinterlace`: always for
    /// the software renderer, which copies frames back from the decoder,
    /// and for the GPU renderer once the video decodes in software.
    fn auto_in_memory(&self, target: Target) -> bool {
        self.deinterlace == Deinterlace::Auto && (!target.gpu || target.software_decoding)
    }

    /// `video-crop` for the GPU renderer, in the stored picture's pixels:
    /// the largest centered area of the crop's shape as shown, so a quarter
    /// turn inverts the shape. Empty for no crop or an unknown size.
    fn gpu_crop(&self, target: Target) -> String {
        let Some((x, y, width, height)) = target
            .size
            .and_then(|size| crop_pixels(size, self.crop, target.file_rotation + self.rotation))
        else {
            return String::new();
        };
        format!("{width}x{height}+{x}+{y}")
    }

    /// The GLSL shaders for the GPU renderer, as (name, source): flip and
    /// mirror, then the effects. Each is a complete libmpv user shader.
    pub fn shaders(&self) -> Vec<(&'static str, String)> {
        let view360 = self
            .view360
            .map(|_| ("view360", VIEW360_SHADER.to_owned()))
            .into_iter()
            .chain(self.puzzle.map(|_| ("puzzle", PUZZLE_SHADER.to_owned())));
        let mut bodies: Vec<(&'static str, &'static str)> = Vec::new();
        if self.flip {
            bodies.push((
                "flip",
                "return HOOKED_tex(vec2(HOOKED_pos.x, 1.0 - HOOKED_pos.y));",
            ));
        }
        if self.mirror {
            bodies.push((
                "mirror",
                "return HOOKED_tex(vec2(1.0 - HOOKED_pos.x, HOOKED_pos.y));",
            ));
        }
        for effect in &self.effects {
            if let Some(body) = effect.shader() {
                bodies.push((effect.shader_name(), body));
            }
        }
        view360
            .into_iter()
            .chain(bodies.into_iter().map(|(name, body)| {
                (
                    name,
                    format!(
                        "//!HOOK OUTPUT\n//!BIND HOOKED\n//!DESC Flick {name}\nvec4 hook() {{\n    {body}\n}}\n"
                    ),
                )
            }))
            .collect()
    }

    /// The mpv properties that carry these adjustments, with their values.
    /// `glsl-shaders` is left to the caller, which writes [`Self::shaders`]
    /// to files.
    pub fn properties(&self, target: Target) -> Vec<(&'static str, String)> {
        let aspect = match (self.view360, target.area_aspect) {
            // The view fills the video area rather than the panorama's 2:1.
            (Some(_), Some(area)) if target.gpu && area > 0. => number(f64::from(area)),
            _ => ASPECTS
                .get(self.aspect)
                .map_or(ASPECTS[0].1, |(_, value)| value)
                .to_owned(),
        };
        let deinterlace = match self.deinterlace {
            Deinterlace::Auto if !self.auto_in_memory(target) => "auto",
            _ => "no",
        };
        let (unscaled, zoom) = match self.zoom {
            Zoom::Fit | Zoom::Fill => ("no", 0.),
            Zoom::Half => ("yes", -1.),
            Zoom::Original => ("yes", 0.),
            Zoom::Double => ("yes", 1.),
        };
        let mut properties = vec![
            ("video-aspect-override", aspect),
            ("deinterlace", deinterlace.to_owned()),
            ("video-unscaled", unscaled.to_owned()),
            (
                "panscan",
                if self.zoom == Zoom::Fill { "1" } else { "0" }.to_owned(),
            ),
            (
                "video-zoom",
                number(zoom + f64::from(self.zoom_steps) * ZOOM_STEP),
            ),
            ("video-pan-x", number(f64::from(self.pan.0) * PAN_STEP)),
            ("video-pan-y", number(f64::from(self.pan.1) * PAN_STEP)),
        ];
        if target.gpu {
            properties.extend([
                ("video-rotate", self.rotation.to_string()),
                ("video-crop", self.gpu_crop(target)),
                (
                    "deband",
                    if self.effect(Effect::Deband) {
                        "yes"
                    } else {
                        "no"
                    }
                    .to_owned(),
                ),
                ("vf", self.gpu_filters(target)),
                (
                    "glsl-shader-opts",
                    self.view360
                        .map(|view| {
                            format!(
                                "yaw={},pitch={},fov={}",
                                number(f64::from(view.yaw).to_radians()),
                                number(f64::from(view.pitch).to_radians()),
                                number(f64::from(view.fov).to_radians())
                            )
                        })
                        .into_iter()
                        .chain(self.puzzle.map(|puzzle| puzzle.options()))
                        .collect::<Vec<_>>()
                        .join(","),
                ),
            ]);
            properties.extend(
                Color::ALL
                    .into_iter()
                    .map(|color| (color.property(), self.color(color).to_string())),
            );
        } else {
            let filters = self.filters(target.file_rotation);
            let chain = if !self.auto_in_memory(target) {
                filters
            } else if filters.is_empty() {
                AUTO_DEINTERLACER.to_owned()
            } else {
                format!("{AUTO_DEINTERLACER},{filters}")
            };
            properties.push(("vf", chain));
        }
        properties
    }
}

/// The largest centered rectangle with the requested shape, in stored
/// pixels. The crop ratio describes the picture after rotation.
pub fn crop_pixels(
    (width, height): (u32, u32),
    crop: usize,
    rotation: u16,
) -> Option<(u32, u32, u32, u32)> {
    let ratio = CROPS.get(crop)?.1?;
    if width == 0 || height == 0 {
        return None;
    }
    let ratio = if rotation % 180 == 90 {
        1. / ratio
    } else {
        ratio
    };
    let (w, h) = (f64::from(width), f64::from(height));
    let (cw, ch) = if w / h > ratio {
        ((h * ratio).round(), h)
    } else {
        (w, (w / ratio).round())
    };
    let (cw, ch) = (cw.max(1.) as u32, ch.max(1.) as u32);
    Some(((width - cw) / 2, (height - ch) / 2, cw, ch))
}

impl Effect {
    fn shader_name(self) -> &'static str {
        match self {
            Self::Sharpen => "sharpen",
            Self::Denoise => "denoise",
            Self::Deband => "deband",
            Self::Grain => "grain",
            Self::Blur => "blur",
            Self::Grayscale => "grayscale",
            Self::Sepia => "sepia",
            Self::Invert => "invert",
            Self::Posterize => "posterize",
            Self::Edges => "edges",
            Self::Vignette => "vignette",
            Self::Psychedelic => "psychedelic",
            Self::Wave => "wave",
            Self::Ripple => "ripple",
        }
    }
}

/// A filter argument with at most three decimals and no trailing zeros.
fn number(value: f64) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_and_core_image_effects_become_layer_filters() {
        assert_eq!(VideoAdjust::default().layer_filters(), Some(Vec::new()));
        let mut adjust = VideoAdjust {
            brightness: 10,
            contrast: -50,
            gamma: 100,
            ..Default::default()
        };
        adjust.toggle_effect(Effect::Sepia);
        adjust.toggle_effect(Effect::Grayscale);
        let filters = adjust.layer_filters().unwrap();
        let names: Vec<_> = filters.iter().map(|filter| filter.name).collect();
        assert_eq!(
            names,
            [
                "CIColorControls",
                "CIGammaAdjust",
                "CIColorControls",
                "CISepiaTone"
            ]
        );
        assert_eq!(
            filters[0].inputs,
            [
                ("inputBrightness", 0.1),
                ("inputContrast", 0.5),
                ("inputSaturation", 1.)
            ]
        );
        assert!((filters[1].inputs[0].1 - 0.125).abs() < 1e-9);
    }

    #[test]
    fn geometry_combines_with_layer_filters_and_other_effects_use_libmpv() {
        let mut adjust = VideoAdjust {
            mirror: true,
            brightness: 20,
            ..Default::default()
        };
        adjust.rotate();
        adjust.toggle_effect(Effect::Sepia);
        assert_eq!(adjust.layer_filters().unwrap().len(), 2);
        adjust.toggle_effect(Effect::Wave);
        assert_eq!(adjust.layer_filters(), None);
        adjust.toggle_effect(Effect::Wave);

        adjust.deinterlace = Deinterlace::Yadif;
        assert_eq!(adjust.layer_filters(), None);
        adjust.deinterlace = Deinterlace::Auto;
        assert_eq!(adjust.layer_filters().unwrap().len(), 2);
        adjust.deinterlace = Deinterlace::Off;
        adjust.toggle_view360();
        assert_eq!(adjust.layer_filters(), None);
        adjust.toggle_view360();
        adjust.toggle_puzzle(7);
        assert_eq!(adjust.layer_filters(), None);
    }

    #[test]
    fn the_puzzle_shuffles_swaps_and_solves() {
        let mut puzzle = Puzzle::shuffled(42);
        assert!(!puzzle.solved());
        let mut order = puzzle.order;
        order.sort_unstable();
        assert_eq!(order, std::array::from_fn(|index| index as u8));
        // Put every tile back by swapping, as a viewer would.
        for place in 0..16u8 {
            let at = puzzle.order.iter().position(|tile| *tile == place).unwrap() as u8;
            if at != place {
                puzzle.click(place);
                assert_eq!(puzzle.selected, Some(place));
                puzzle.click(at);
                assert_eq!(puzzle.selected, None);
            }
        }
        assert!(puzzle.solved());
        let mut adjust = VideoAdjust::default();
        adjust.toggle_puzzle(7);
        assert!(adjust.shaders().iter().any(|(name, _)| *name == "puzzle"));
        let options = adjust
            .properties(Target {
                gpu: true,
                ..Default::default()
            })
            .into_iter()
            .find(|(name, _)| *name == "glsl-shader-opts")
            .unwrap()
            .1;
        assert!(
            options.starts_with("ta=") && options.ends_with("pick=-1"),
            "{options}"
        );
        let solved = Puzzle {
            order: std::array::from_fn(|index| index as u8),
            selected: Some(3),
        };
        // 0..5 packed: 0x543210; 6..11: 0xBA9876; 12..15: 0xFEDC.
        assert_eq!(
            solved.options(),
            format!("ta={},tb={},tc={},pick=3", 0x54_3210, 0xBA_9876, 0xFEDC)
        );
    }

    fn software() -> Target {
        Target::default()
    }

    fn gpu(size: (u32, u32)) -> Target {
        Target {
            gpu: true,
            file_rotation: 0,
            size: Some(size),
            area_aspect: None,
            software_decoding: false,
        }
    }

    fn property(properties: &[(&'static str, String)], name: &str) -> String {
        properties
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn default_adjustments_need_no_filters_and_restore_mpv_defaults() {
        let adjust = VideoAdjust::default();
        assert!(adjust.is_default());
        assert_eq!(adjust.filters(0), "");
        assert!(adjust.shaders().is_empty());
        let properties = adjust.properties(software());
        for (name, value) in [
            ("video-aspect-override", "no"),
            // Interlaced video is deinterlaced by default, as in VLC, by
            // Flick's filter on frames in memory.
            ("deinterlace", "no"),
            ("video-unscaled", "no"),
            ("panscan", "0"),
            ("video-zoom", "0"),
            ("video-pan-x", "0"),
            ("vf", AUTO_DEINTERLACER),
        ] {
            assert_eq!(property(&properties, name), value, "{name}");
        }
        let properties = adjust.properties(gpu((1920, 1080)));
        for (name, value) in [
            ("video-rotate", "0"),
            ("video-crop", ""),
            ("deband", "no"),
            ("brightness", "0"),
            ("hue", "0"),
            // libmpv picks the deinterlacer for frames on the GPU.
            ("deinterlace", "auto"),
            ("vf", ""),
        ] {
            assert_eq!(property(&properties, name), value, "{name}");
        }
    }

    #[test]
    fn colors_step_within_their_range_and_build_one_filter_chain() {
        let mut adjust = VideoAdjust::default();
        adjust.step_color(Color::Brightness, 1);
        adjust.step_color(Color::Contrast, 25);
        adjust.step_color(Color::Gamma, -5);
        adjust.flip = true;
        adjust.mirror = true;
        assert_eq!(adjust.color(Color::Contrast), 100);
        assert_eq!(
            adjust.filters(0),
            "vflip,hflip,eq=brightness=0.05:contrast=2:saturation=1:gamma=0.707"
        );
        adjust.step_color(Color::Hue, -11);
        assert_eq!(adjust.color(Color::Hue), -100);
        assert!(adjust.filters(0).ends_with(",hue=h=-180"));
        // The GPU renderer takes the colors as properties, unfiltered.
        let properties = adjust.properties(gpu((1920, 1080)));
        assert_eq!(property(&properties, "contrast"), "100");
        assert_eq!(property(&properties, "gamma"), "-50");
        assert_eq!(property(&properties, "vf"), "");
        for color in Color::ALL {
            let value = adjust.color(color);
            adjust.step_color(color, -value / COLOR_STEP);
        }
        assert_eq!(adjust.filters(0), "vflip,hflip");
    }

    #[test]
    fn rotation_turns_a_quarter_at_a_time_before_flipping() {
        let mut adjust = VideoAdjust {
            mirror: true,
            ..Default::default()
        };
        let turns: Vec<_> = (0..4)
            .map(|_| {
                adjust.rotate();
                (adjust.rotation, adjust.filters(0))
            })
            .collect();
        assert_eq!(
            turns,
            [
                (90, "transpose=clock,hflip".to_owned()),
                (180, "hflip,vflip,hflip".to_owned()),
                (270, "transpose=cclock,hflip".to_owned()),
                (0, "hflip".to_owned()),
            ]
        );
        // On the GPU libmpv turns the picture and adds the file's turn.
        adjust.rotate();
        assert_eq!(
            property(&adjust.properties(gpu((1920, 1080))), "video-rotate"),
            "90"
        );
    }

    #[test]
    fn the_files_rotation_adds_to_the_users() {
        let mut adjust = VideoAdjust::default();
        assert_eq!(adjust.filters(270), "transpose=cclock");
        adjust.rotate();
        // 270 + 90 is upright again.
        assert_eq!(adjust.filters(270), "");
        adjust.rotate();
        assert_eq!(adjust.filters(270), "transpose=clock");
        assert_eq!(rotation_filter(450), Some("transpose=clock"));
        assert_eq!(rotation_filter(45), None);
    }

    #[test]
    fn crops_follow_the_turn_and_quote_their_expressions() {
        let mut adjust = VideoAdjust {
            crop: 2,
            ..Default::default()
        };
        assert_eq!(
            adjust.filters(90),
            "transpose=clock,crop=w=[min(iw,ih*1.333)]:h=[min(ih,iw/1.333)]"
        );
        // A 4:3 window into a 1920×1080 picture, then the same shape as
        // shown on a phone video stored sideways.
        assert_eq!(adjust.gpu_crop(gpu((1920, 1080))), "1440x1080+240+0");
        let turned = Target {
            file_rotation: 90,
            ..gpu((1920, 1080))
        };
        assert_eq!(adjust.gpu_crop(turned), "810x1080+555+0");
        adjust.crop = 7; // 9:16, taller than the picture.
        assert_eq!(adjust.gpu_crop(gpu((1920, 1080))), "608x1080+656+0");
        adjust.crop = 0;
        assert_eq!(adjust.filters(0), "");
        assert_eq!(adjust.gpu_crop(gpu((1920, 1080))), "");
        adjust.crop = 1;
        assert_eq!(
            adjust.gpu_crop(Target {
                gpu: true,
                ..Default::default()
            }),
            "",
            "Without the video's size there is no crop to compute"
        );
    }

    #[test]
    fn zoom_and_pan_map_to_libmpv_and_stay_in_range() {
        let mut adjust = VideoAdjust {
            zoom: Zoom::Double,
            ..Default::default()
        };
        adjust.step_zoom(2);
        adjust.step_pan(3, -40);
        let properties = adjust.properties(software());
        assert_eq!(property(&properties, "video-unscaled"), "yes");
        assert_eq!(property(&properties, "video-zoom"), "1.5");
        assert_eq!(property(&properties, "video-pan-x"), "0.15");
        assert_eq!(property(&properties, "video-pan-y"), "-0.5");
        adjust.zoom = Zoom::Fill;
        assert_eq!(property(&adjust.properties(software()), "panscan"), "1");
        adjust.reset_zoom();
        assert!(adjust.is_default());
        adjust.step_zoom(-100);
        assert_eq!(adjust.zoom_steps, -8);
    }

    #[test]
    fn deinterlacing_uses_libmpv_or_a_chosen_filter() {
        let mut adjust = VideoAdjust {
            deinterlace: Deinterlace::Auto,
            ..Default::default()
        };
        // Hardware frames: libmpv's own choice, on the GPU where it has one.
        let hardware = adjust.properties(gpu((1920, 1080)));
        assert_eq!(property(&hardware, "deinterlace"), "auto");
        assert_eq!(property(&hardware, "vf"), "");
        // Frames in memory: one picture a frame, from interlaced frames only,
        // ahead of the software renderer's other filters.
        let decoded_in_software = adjust.properties(Target {
            software_decoding: true,
            ..gpu((1920, 1080))
        });
        assert_eq!(property(&decoded_in_software, "deinterlace"), "no");
        assert_eq!(property(&decoded_in_software, "vf"), AUTO_DEINTERLACER);
        adjust.flip = true;
        assert_eq!(
            property(&adjust.properties(software()), "vf"),
            format!("{AUTO_DEINTERLACER},vflip")
        );
        adjust.flip = false;
        adjust.deinterlace = Deinterlace::Ivtc;
        adjust.rotate();
        assert_eq!(
            adjust.filters(0),
            "fieldmatch,yadif=deint=interlaced,decimate,transpose=clock"
        );
        let properties = adjust.properties(gpu((720, 480)));
        assert_eq!(property(&properties, "deinterlace"), "no");
        assert_eq!(
            property(&properties, "vf"),
            "fieldmatch,yadif=deint=interlaced,decimate"
        );
        // The GPU's deinterlacer needs GPU frames, so the software
        // renderer, which decodes into memory, leaves it out.
        adjust.deinterlace = Deinterlace::Gpu;
        assert_eq!(adjust.filters(0), "transpose=clock");
        assert_eq!(
            property(&adjust.properties(gpu((720, 480))), "vf"),
            GPU_DEINTERLACER
        );
    }

    #[test]
    fn effects_are_shaders_on_the_gpu_and_filters_in_software() {
        let mut adjust = VideoAdjust::default();
        adjust.toggle_effect(Effect::Sepia);
        adjust.toggle_effect(Effect::Sharpen);
        adjust.toggle_effect(Effect::Wave);
        adjust.toggle_effect(Effect::Deband);
        adjust.mirror = true;
        let names: Vec<_> = adjust.shaders().iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["mirror", "sharpen", "sepia", "wave"]);
        for (_, source) in adjust.shaders() {
            assert!(source.starts_with("//!HOOK OUTPUT\n//!BIND HOOKED\n"));
            assert!(source.contains("vec4 hook() {"));
        }
        assert_eq!(
            property(&adjust.properties(gpu((1920, 1080))), "deband"),
            "yes"
        );
        // FFmpeg has no wave; the other effects become filters.
        assert_eq!(
            adjust.filters(0),
            "hflip,unsharp=5:5:0.8,deband,colorchannelmixer=.393:.769:.189:0:.349:.686:.168:0:.272:.534:.131"
        );
        assert!(!Effect::Wave.in_software());
        adjust.toggle_effect(Effect::Sepia);
        assert!(!adjust.effect(Effect::Sepia));
        for effect in Effect::ALL {
            assert!(effect.shader().is_some() || effect == Effect::Deband);
        }
    }

    #[test]
    fn a_360_view_looks_around_and_zooms_within_limits() {
        let mut adjust = VideoAdjust::default();
        adjust.look(30, 10);
        assert_eq!(
            adjust.view360, None,
            "Looking does nothing until 360° is on"
        );
        adjust.toggle_view360();
        adjust.look(-30, 200);
        adjust.zoom_view360(200);
        assert_eq!(
            adjust.view360,
            Some(View360 {
                yaw: 330,
                pitch: 90,
                fov: 30
            })
        );
        let properties = adjust.properties(gpu((3840, 1920)));
        assert_eq!(
            property(&properties, "glsl-shader-opts"),
            "yaw=5.76,pitch=1.571,fov=0.524"
        );
        assert_eq!(adjust.shaders()[0].0, "view360");
        let wide = Target {
            area_aspect: Some(1.6),
            ..gpu((3840, 1920))
        };
        assert_eq!(
            property(&adjust.properties(wide), "video-aspect-override"),
            "1.6"
        );
        assert!(adjust.shaders()[0].1.contains("//!SAVE FLICK360"));
        assert!(
            adjust
                .filters(0)
                .starts_with("v360=input=e:output=flat:yaw=330:pitch=90")
        );
        adjust.toggle_view360();
        assert!(adjust.is_default());
        assert_eq!(
            property(&adjust.properties(gpu((1, 1))), "glsl-shader-opts"),
            ""
        );
    }

    #[test]
    fn numbers_drop_trailing_zeros() {
        assert_eq!(number(1.0), "1");
        assert_eq!(number(-0.0001), "0");
        assert_eq!(number(0.25), "0.25");
        assert_eq!(number(-180.), "-180");
    }
}
