//! Placement shared by the native video layers and subtitle overlay. The
//! layout uses backing pixels, with the origin at the top left, as libmpv
//! does for the render target.

use crate::video_adjust::{ASPECTS, PAN_STEP, ZOOM_STEP, Zoom, crop_pixels};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Geometry {
    pub aspect: usize,
    pub crop: usize,
    pub zoom: Zoom,
    pub zoom_steps: i32,
    pub pan: (i32, i32),
    pub rotation: u16,
    pub flip: bool,
    pub mirror: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoSize {
    /// Stored dimensions, before applying the pixel aspect ratio or rotation.
    pub pixels: (u32, u32),
    /// Width of a pixel relative to its height.
    pub pixel_aspect: f64,
    /// Clockwise metadata rotation, already applied by AVPlayer.
    pub rotation: u16,
}

impl VideoSize {
    pub fn supports_layout(self) -> bool {
        self.pixels.0 > 0 && self.pixels.1 > 0 && self.rotation.is_multiple_of(90)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// Destination of the visible picture. Used to clip the AVPlayerLayer.
    pub visible: Rect,
    /// AVPlayerLayer bounds size before the user's rotation.
    pub layer_size: (f64, f64),
    /// AVPlayerLayer center, relative to the video area.
    pub position: (f64, f64),
    /// The four terms of an affine transform, in Core Graphics order and
    /// top-left coordinates.
    pub transform: [f64; 4],
    pub clips: bool,
}

/// A requested aspect changes the pixel aspect ratio of the stored frame.
/// Rotation and crop then act on that frame, as in libmpv.
pub fn layout(host: (u32, u32), video: VideoSize, geometry: Geometry) -> Option<Layout> {
    let (width, height) = video.pixels;
    if host.0 == 0 || host.1 == 0 || !video.supports_layout() {
        return None;
    }
    let rotation = (video.rotation + geometry.rotation) % 360;
    let (x, y, w, h) =
        crop_pixels(video.pixels, geometry.crop, rotation).unwrap_or((0, 0, width, height));
    let mut crop = match rotation {
        90 => (height - y - h, x, h, w),
        180 => (width - x - w, height - y - h, w, h),
        270 => (y, width - x - w, h, w),
        _ => (x, y, w, h),
    };
    let full = if rotation % 180 == 90 {
        (height, width)
    } else {
        (width, height)
    };

    let pixel_aspect = ASPECTS
        .get(geometry.aspect)
        .and_then(|(_, value)| {
            if let Some((w, h)) = value.split_once(':') {
                Some(w.parse::<f64>().ok()? / h.parse::<f64>().ok()?)
            } else {
                value.parse::<f64>().ok()
            }
        })
        .map_or(video.pixel_aspect, |aspect| {
            aspect * f64::from(height) / f64::from(width)
        });
    // libmpv expands only the narrower pixel dimension, rounding down to
    // whole display pixels before it fits the result to the window.
    let display = (
        (f64::from(w) * pixel_aspect.max(1.)).trunc(),
        (f64::from(h) / pixel_aspect.min(1.)).trunc(),
    );
    let display = if rotation % 180 == 90 {
        (display.1, display.0)
    } else {
        display
    };
    let (scaled, zoom) = match geometry.zoom {
        Zoom::Fit | Zoom::Fill => {
            let mut fit = (
                host.0,
                (host.0 as f32 / display.0 as f32 * display.1 as f32) as u32,
            );
            if fit.1 > host.1 || fit.1 < full.1 {
                let width = (host.1 as f32 / display.1 as f32 * display.0 as f32) as u32;
                if width <= host.0 {
                    fit = (width, host.1);
                }
            }
            let fit = (f64::from(fit.0), f64::from(fit.1));
            let scaled = if geometry.zoom == Zoom::Fit {
                fit
            } else if fit.1 < f64::from(host.1) {
                (
                    (f64::from(host.1) * fit.0 / fit.1.max(1.)).trunc(),
                    f64::from(host.1),
                )
            } else {
                (
                    f64::from(host.0),
                    (f64::from(host.0) * fit.1 / fit.0.max(1.)).trunc(),
                )
            };
            (scaled, 0.)
        }
        Zoom::Half => (display, -1.),
        Zoom::Original => (display, 0.),
        Zoom::Double => (display, 1.),
    };
    let zoom = (zoom + geometry.zoom_steps as f32 * ZOOM_STEP as f32).exp2();
    let x = axis(host.0, scaled.0, crop.0, crop.2, zoom, geometry.pan.0);
    let y = axis(host.1, scaled.1, crop.1, crop.3, zoom, geometry.pan.1);
    crop = (x.source.0, y.source.0, x.source.1, y.source.1);

    // The GPU renderer flips the result of scaling and clipping the source.
    // Reflect the full layer around the *visible rectangle* to show the
    // same part of the image even with pan and an asymmetric crop.
    let (mx, my) = (sign(geometry.mirror), sign(geometry.flip));
    let size = (
        x.visible.1 * f64::from(full.0) / f64::from(crop.2),
        y.visible.1 * f64::from(full.1) / f64::from(crop.3),
    );
    let offset = |full, start, length| {
        (f64::from(full) - f64::from(length) - 2. * f64::from(start)) / (2. * f64::from(full))
    };
    let position = (
        x.visible.0 + x.visible.1 / 2. + mx * size.0 * offset(full.0, crop.0, crop.2),
        y.visible.0 + y.visible.1 / 2. + my * size.1 * offset(full.1, crop.1, crop.3),
    );
    // AVPlayer has already applied the file's preferred transform.
    let (layer_size, transform) = match geometry.rotation % 360 {
        90 => ((size.1, size.0), [0., my, -mx, 0.]),
        180 => (size, [-mx, 0., 0., -my]),
        270 => ((size.1, size.0), [0., -my, mx, 0.]),
        _ => (size, [mx, 0., 0., my]),
    };
    Some(Layout {
        visible: Rect {
            x: x.visible.0,
            y: y.visible.0,
            width: x.visible.1,
            height: y.visible.1,
        },
        layer_size,
        position,
        transform,
        clips: crop != (0, 0, full.0, full.1),
    })
}

fn sign(reflected: bool) -> f64 {
    if reflected { -1. } else { 1. }
}

struct Axis {
    source: (u32, u32),
    visible: (f64, f64),
}

fn axis(host: u32, fit: f64, offset: u32, length: u32, zoom: f32, pan: i32) -> Axis {
    let size = (fit as f32 * zoom).trunc().max(1.);
    let start = ((host as f32 - size) / 2. + pan as f32 * PAN_STEP as f32 * size).trunc();
    let end = start + size;
    let (start, end, size) = (f64::from(start), f64::from(end), f64::from(size));
    let host = f64::from(host);
    let removed = |distance: f64| (distance.max(0.) * f64::from(length) / size) as u32;
    let before = removed(-start).min(length - 1);
    let after = removed(end - host).min(length - 1 - before);
    let visible_start = start.clamp(0., host - 1.);
    let visible_end = end.clamp(visible_start + 1., host);
    Axis {
        source: (offset + before, length - before - after),
        visible: (visible_start, visible_end - visible_start),
    }
}

#[cfg(target_os = "macos")]
pub mod mac {
    use super::{Geometry, Rect, VideoSize, layout};
    use crate::gpu_present::{CGPoint, CGRect, CGSize};
    use objc2::encode::{Encode, Encoding, RefEncode};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::cell::Cell;

    #[repr(C)]
    pub struct AffineTransform {
        pub a: f64,
        pub b: f64,
        pub c: f64,
        pub d: f64,
        tx: f64,
        ty: f64,
    }

    // SAFETY: this matches CoreGraphics' CGAffineTransform.
    unsafe impl Encode for AffineTransform {
        const ENCODING: Encoding = Encoding::Struct("CGAffineTransform", &[f64::ENCODING; 6]);
    }

    #[repr(C)]
    struct CGColor {
        _private: [u8; 0],
    }

    // SAFETY: CGColorRef is a pointer to the opaque CGColor struct.
    unsafe impl RefEncode for CGColor {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGColorCreateSRGB(red: f64, green: f64, blue: f64, alpha: f64) -> *mut CGColor;
        fn CGColorRelease(color: *mut CGColor);
    }

    pub struct PlayerLayer {
        /// Covers the shared video surface's last libmpv frame with black.
        stage: *mut AnyObject,
        clip: *mut AnyObject,
        pub video: *mut AnyObject,
        /// A layer inside the AVPlayerLayer that covers its picture, sized
        /// with it: deinterlaced frames. Null when there is none.
        overlay: Cell<*mut AnyObject>,
        shown: Cell<Option<(CGRect, f64, VideoSize, Geometry)>>,
    }

    impl PlayerLayer {
        /// The layer tree is created and updated on the main thread.
        ///
        /// # Safety
        /// The caller must supply a live AVPlayer.
        pub unsafe fn new(player: *mut AnyObject) -> Self {
            autoreleasepool(|_| {
                // SAFETY: the player is live, and the stage retains its sublayers.
                unsafe {
                    let stage: *mut AnyObject = msg_send![class!(CALayer), new];
                    let clip: *mut AnyObject = msg_send![class!(CALayer), layer];
                    let video: *mut AnyObject =
                        msg_send![class!(AVPlayerLayer), playerLayerWithPlayer: player];
                    let black = CGColorCreateSRGB(0., 0., 0., 1.);
                    let _: () = msg_send![stage, setBackgroundColor: black.cast_const()];
                    CGColorRelease(black);
                    let _: () = msg_send![clip, addSublayer: video];
                    let _: () = msg_send![stage, addSublayer: clip];
                    Self {
                        stage,
                        clip,
                        video,
                        overlay: Cell::new(std::ptr::null_mut()),
                        shown: Cell::new(None),
                    }
                }
            })
        }

        pub fn root(&self) -> *mut AnyObject {
            self.stage
        }

        /// Puts `overlay` over the picture, inside the AVPlayerLayer, so it
        /// takes the same place, transform, and filters; null removes it.
        /// The caller keeps `overlay` alive while it is set.
        pub fn set_overlay(&self, overlay: *mut AnyObject) {
            let old = self.overlay.replace(overlay);
            autoreleasepool(|_| {
                // SAFETY: main-thread Core Animation transaction and live
                // layers.
                unsafe {
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    if !old.is_null() && old != overlay {
                        let _: () = msg_send![old, removeFromSuperlayer];
                    }
                    if !overlay.is_null() {
                        let _: () = msg_send![self.video, addSublayer: overlay];
                        self.fit_overlay();
                    }
                    let _: () = msg_send![transaction, commit];
                }
            });
        }

        /// Sizes the overlay as the AVPlayerLayer shows its picture.
        ///
        /// # Safety
        /// Called on the main thread inside a transaction.
        unsafe fn fit_overlay(&self) {
            let overlay = self.overlay.get();
            if overlay.is_null() {
                return;
            }
            // SAFETY: guaranteed by the caller; the layers are live.
            unsafe {
                let bounds: CGRect = msg_send![self.video, bounds];
                let gravity: *mut AnyObject = msg_send![self.video, videoGravity];
                let resize: bool = msg_send![
                    gravity,
                    isEqualToString: crate::av_engine::mac::ns_string("AVLayerVideoGravityResize")
                ];
                let contents = crate::av_engine::mac::ns_string(if resize {
                    "resize"
                } else {
                    "resizeAspect"
                });
                let _: () = msg_send![overlay, setFrame: bounds];
                let _: () = msg_send![overlay, setContentsGravity: contents];
            }
        }

        /// Places the main stage in its current host and applies the layout.
        pub fn place(&self, scale: f64, video: VideoSize, geometry: Geometry) {
            // SAFETY: the stage is live. Its superlayer can be nil.
            let area = unsafe {
                let host: *mut AnyObject = msg_send![self.stage, superlayer];
                if host.is_null() {
                    return;
                }
                msg_send![host, bounds]
            };
            self.place_in(area, scale, video, geometry, true);
        }

        /// Places the same picture across the wall-sized layer of a tile.
        pub fn place_in_tile(&self, scale: f64, video: VideoSize, geometry: Geometry) {
            // SAFETY: the stage is live and its frame follows the tile's constraints.
            let area = unsafe {
                let host: *mut AnyObject = msg_send![self.stage, superlayer];
                if host.is_null() {
                    return;
                }
                let needs_layout: bool = msg_send![host, needsLayout];
                if needs_layout {
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    let _: () = msg_send![host, layoutIfNeeded];
                    let _: () = msg_send![transaction, commit];
                }
                msg_send![self.stage, bounds]
            };
            self.place_in(area, scale, video, geometry, false);
        }

        fn place_in(
            &self,
            area: CGRect,
            scale: f64,
            video: VideoSize,
            geometry: Geometry,
            move_stage: bool,
        ) {
            let pixels = (
                (area.size.width * scale).round() as u32,
                (area.size.height * scale).round() as u32,
            );
            let shown = Some((area, scale, video, geometry));
            if self.shown.replace(shown) == shown {
                return;
            }
            let layout = layout(pixels, video, geometry);
            autoreleasepool(|_| {
                // SAFETY: main-thread Core Animation transaction and live layers.
                unsafe {
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    if move_stage {
                        let _: () = msg_send![self.stage, setFrame: area];
                    }
                    let (clip, size, center, [a, b, c, d], clips, gravity) = match layout {
                        Some(layout) => (
                            layout.visible,
                            layout.layer_size,
                            layout.position,
                            layout.transform,
                            layout.clips,
                            "AVLayerVideoGravityResize",
                        ),
                        None => {
                            let (w, h) = (area.size.width * scale, area.size.height * scale);
                            (
                                Rect {
                                    x: 0.,
                                    y: 0.,
                                    width: w,
                                    height: h,
                                },
                                (w, h),
                                (w / 2., h / 2.),
                                [1., 0., 0., 1.],
                                false,
                                "AVLayerVideoGravityResizeAspect",
                            )
                        }
                    };
                    let clip_frame = CGRect {
                        origin: CGPoint {
                            x: clip.x / scale,
                            // CALayer's y axis grows up.
                            y: area.size.height - (clip.y + clip.height) / scale,
                        },
                        size: CGSize {
                            width: clip.width / scale,
                            height: clip.height / scale,
                        },
                    };
                    let bounds = CGRect {
                        origin: CGPoint::default(),
                        size: CGSize {
                            width: size.0 / scale,
                            height: size.1 / scale,
                        },
                    };
                    let position = CGPoint {
                        x: (center.0 - clip.x) / scale,
                        y: (clip.y + clip.height - center.1) / scale,
                    };
                    let transform = AffineTransform {
                        a,
                        b: -b,
                        c: -c,
                        d,
                        tx: 0.,
                        ty: 0.,
                    };
                    let gravity = crate::av_engine::mac::ns_string(gravity);
                    let _: () = msg_send![self.clip, setFrame: clip_frame];
                    let _: () = msg_send![self.clip, setMasksToBounds: clips];
                    let _: () = msg_send![self.video, setBounds: bounds];
                    let _: () = msg_send![self.video, setPosition: position];
                    let _: () = msg_send![self.video, setAffineTransform: transform];
                    let _: () = msg_send![self.video, setVideoGravity: gravity];
                    self.fit_overlay();
                    let _: () = msg_send![transaction, commit];
                }
            });
        }
    }

    impl Drop for PlayerLayer {
        fn drop(&mut self) {
            autoreleasepool(|_| {
                // SAFETY: balances new, on the main thread.
                unsafe {
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    let _: () = msg_send![self.stage, removeFromSuperlayer];
                    let _: () = msg_send![transaction, commit];
                    let _: () = msg_send![self.stage, release];
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video_adjust::CROPS;

    const LANDSCAPE: VideoSize = VideoSize {
        pixels: (1920, 1080),
        pixel_aspect: 1.,
        rotation: 0,
    };
    const PORTRAIT: VideoSize = VideoSize {
        pixels: (1080, 1920),
        ..LANDSCAPE
    };

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn aspect_overrides_are_applied_before_rotation() {
        let widths = [853., 853., 640., 768., 1120., 1128., 600., 480.];
        assert_eq!(widths.len(), ASPECTS.len());
        for (aspect, width) in widths.into_iter().enumerate() {
            let geometry = Geometry {
                aspect,
                ..Geometry::default()
            };
            let landscape = layout((1200, 480), LANDSCAPE, geometry).unwrap();
            assert!((landscape.visible.width - width).abs() <= 1., "{aspect}");
            assert_eq!(landscape.visible.height, 480.);
            assert!(!landscape.clips);

            let turned = Geometry {
                rotation: 90,
                ..geometry
            };
            let portrait = layout((480, 1200), LANDSCAPE, turned).unwrap();
            assert!((portrait.visible.height - width).abs() <= 1., "{aspect}");
            assert_eq!(portrait.visible.width, 480.);
            assert_eq!(portrait.layer_size, (portrait.visible.height, 480.));
        }
    }

    #[test]
    fn crop_choices_clip_the_scaled_frame_in_landscape_and_portrait() {
        for (crop, (_, ratio)) in CROPS.into_iter().enumerate() {
            for video in [LANDSCAPE, PORTRAIT] {
                let geometry = Geometry {
                    crop,
                    ..Geometry::default()
                };
                let picture = layout((780, 600), video, geometry).unwrap();
                let ratio = ratio.unwrap_or(f64::from(video.pixels.0) / f64::from(video.pixels.1));
                assert!((picture.visible.width - picture.visible.height * ratio).abs() <= 3.);
                assert!((picture.position.0 - 390.).abs() <= 1.);
                assert!((picture.position.1 - 300.).abs() <= 1.);
                assert_eq!(
                    picture.clips,
                    (ratio - f64::from(video.pixels.0) / f64::from(video.pixels.1)).abs() > 1e-6,
                );
            }
        }

        let adjust = Geometry {
            crop: 2,
            rotation: 90,
            ..Geometry::default()
        };
        let turned = layout((480, 600), LANDSCAPE, adjust).unwrap();
        assert_eq!(turned.visible, rect(0., 120., 480., 360.));
        let stretched = layout(
            (480, 600),
            LANDSCAPE,
            Geometry {
                aspect: 2,
                ..adjust
            },
        )
        .unwrap();
        assert_eq!(stretched.visible, rect(0., 165., 480., 270.));
    }

    #[test]
    fn zoom_modes_and_step_limits_use_backing_pixels() {
        let expected = [
            rect(0., 119., 1000., 562.),
            rect(0., 0., 1000., 800.),
            rect(20., 130., 960., 540.),
            rect(0., 0., 1000., 800.),
            rect(0., 0., 1000., 800.),
        ];
        for (zoom, expected) in Zoom::ALL.into_iter().zip(expected) {
            let geometry = Geometry {
                zoom,
                ..Geometry::default()
            };
            assert_eq!(
                layout((1000, 800), LANDSCAPE, geometry).unwrap().visible,
                expected
            );
        }
        for (steps, visible) in [
            (-8, rect(375., 330., 250., 140.)),
            (-1, rect(80., 164., 840., 472.)),
            (1, rect(0., 66., 1000., 668.)),
            (4, rect(0., 0., 1000., 800.)),
            (12, rect(0., 0., 1000., 800.)),
        ] {
            let geometry = Geometry {
                zoom_steps: steps,
                ..Geometry::default()
            };
            assert_eq!(
                layout((1000, 800), LANDSCAPE, geometry).unwrap().visible,
                visible
            );
        }
        let geometry = Geometry {
            zoom: Zoom::Original,
            ..Geometry::default()
        };
        let video = VideoSize {
            pixels: (360, 480),
            pixel_aspect: 0.75,
            ..PORTRAIT
        };
        let picture = layout((800, 800), video, geometry).unwrap();
        assert_eq!(picture.visible, rect(220., 80., 360., 640.));
    }

    #[test]
    fn pan_limits_clip_then_reflect_the_visible_source() {
        let geometry = Geometry {
            zoom_steps: 4,
            pan: (10, -10),
            ..Geometry::default()
        };
        let layout_for = |geometry| layout((800, 600), LANDSCAPE, geometry).unwrap();
        let picture = layout_for(geometry);
        assert_eq!(picture.visible, rect(400., 0., 400., 300.));
        assert!(picture.clips);
        assert_eq!(picture.position, (1200., -150.));
        let reflected = layout_for(Geometry {
            mirror: true,
            flip: true,
            ..geometry
        });
        assert_eq!(reflected.visible, picture.visible);
        assert_eq!(reflected.layer_size, picture.layer_size);
        assert_eq!(reflected.position, (0., 450.));
        let other_pan_limit = layout_for(Geometry {
            pan: (-10, 10),
            ..geometry
        });
        assert_eq!(other_pan_limit.visible, rect(0., 300., 400., 300.));
    }

    #[test]
    fn rotations_and_reflections_transform_around_the_destination_center() {
        let cases = [
            (0, (12., 7.)),
            (90, (-7., 12.)),
            (180, (-12., -7.)),
            (270, (7., -12.)),
        ];
        for (rotation, (x, y)) in cases {
            for flip in [false, true] {
                for mirror in [false, true] {
                    let geometry = Geometry {
                        rotation,
                        flip,
                        mirror,
                        ..Geometry::default()
                    };
                    let picture = layout((800, 1000), PORTRAIT, geometry).unwrap();
                    let [a, b, c, d] = picture.transform;
                    assert_eq!(
                        (a * 12. + c * 7., b * 12. + d * 7.),
                        (x * sign(mirror), y * sign(flip))
                    );
                    assert_eq!(
                        picture.layer_size,
                        if rotation % 180 == 0 {
                            (picture.visible.width, picture.visible.height)
                        } else {
                            (picture.visible.height, picture.visible.width)
                        },
                    );
                }
            }
        }
    }

    #[test]
    fn metadata_changes_layout_without_rotating_avplayer_twice() {
        let video = VideoSize {
            rotation: 270,
            ..LANDSCAPE
        };
        let fit = layout((800, 1000), video, Geometry::default()).unwrap();
        assert_eq!(fit.visible, rect(119., 0., 562., 1000.));
        assert_eq!(fit.transform, [1., 0., 0., 1.]);
        let adjust = Geometry {
            rotation: 90,
            ..Geometry::default()
        };
        let turned = layout((800, 1000), video, adjust).unwrap();
        assert_eq!(turned.visible, rect(0., 275., 800., 450.));
        assert_eq!(turned.layer_size, (450., 800.));
        assert_eq!(turned.transform, [0., 1., -1., 0.]);
        assert!(layout((800, 0), video, adjust).is_none());
        let arbitrary_rotation = VideoSize {
            rotation: 30,
            ..video
        };
        assert!(layout((800, 1000), arbitrary_rotation, adjust).is_none());
    }
}
