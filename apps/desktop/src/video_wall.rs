//! Video wall: the picture split across a grid of windows, one part in
//! each, as VLC's wall filter does, so each window can go on its own
//! display and together they show one large picture.
//!
//! Nothing is copied or decoded twice. Every window composites the same
//! GPU frame: with libmpv, the IOSurface the render thread presents, which
//! [`SharedLayer`](crate::gpu_present::SharedLayer) also sets on each
//! window's layer; with AVFoundation, an extra `AVPlayerLayer` on the same
//! `AVPlayer`. Either way the window's layer is clipped and holds a layer
//! the size of the whole wall, offset by Core Animation constraints so its
//! part shows and stays in place as the window resizes.
//!
//! macOS only, where video is on a Core Animation layer; elsewhere the
//! option isn't offered.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

/// How many windows across and down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub columns: u8,
    pub rows: u8,
}

impl Grid {
    /// The layouts offered, as VLC's wall offers any count of each.
    pub const CHOICES: [Grid; 4] = [
        Grid::new(2, 1),
        Grid::new(2, 2),
        Grid::new(3, 2),
        Grid::new(3, 3),
    ];

    pub const fn new(columns: u8, rows: u8) -> Self {
        Self { columns, rows }
    }

    pub fn label(self) -> String {
        format!("{} × {}", self.columns, self.rows)
    }

    pub fn tiles(self) -> usize {
        usize::from(self.columns) * usize::from(self.rows)
    }

    /// The column and row of tile `index`, left to right, then top down.
    pub fn place(self, index: usize) -> (u8, u8) {
        let columns = usize::from(self.columns.max(1));
        ((index % columns) as u8, (index / columns) as u8)
    }
}

/// A window's content area in points, from the top-left of the area the
/// wall is laid out in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Content rectangles for the grid's windows, in tile order, filling most
/// of `area` (width, height) at the video's aspect ratio, with
/// `title_height` above each window's content for its title bar. The wall
/// as a whole keeps the picture's shape, so each part is undistorted.
pub fn layout(grid: Grid, aspect: f64, area: (f64, f64), title_height: f64) -> Vec<Rect> {
    let columns = f64::from(grid.columns.max(1));
    let rows = f64::from(grid.rows.max(1));
    let aspect = if aspect.is_finite() && aspect > 0. {
        aspect
    } else {
        16. / 9.
    };
    // Nine tenths of the area, less a title bar per row.
    let room_width = area.0 * 0.9;
    let room_height = (area.1 * 0.9 - title_height * rows).max(rows * 40.);
    let (mut width, mut height) = (room_width, room_width / aspect);
    if height > room_height {
        height = room_height;
        width = height * aspect;
    }
    let tile = (width / columns, height / rows);
    let left = (area.0 - width) / 2.;
    let top = (area.1 - (height + title_height * rows)) / 2.;
    (0..grid.tiles())
        .map(|index| {
            let (column, row) = grid.place(index);
            Rect {
                x: (left + f64::from(column) * tile.0).round(),
                y: (top + f64::from(row) * (tile.1 + title_height) + title_height).round(),
                width: tile.0.round(),
                height: tile.1.round(),
            }
        })
        .collect()
}

/// What the windows show: the frames libmpv presents, or an AVPlayer's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    Surface,
    /// The `AVPlayer` object, retained by each window's player layer.
    Player(usize),
}

#[cfg(target_os = "macos")]
pub use mac::Wall;

#[cfg(target_os = "macos")]
mod mac {
    use super::{Grid, Picture, layout};
    use crate::gpu_present::{CGPoint, CGRect, CGSize, SharedLayer};
    use crate::i18n::trf;
    use crate::video_geometry::{Geometry, VideoSize, mac::PlayerLayer};
    use anyhow::{Result, ensure};
    use objc2::encode::{Encoding, RefEncode};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::sync::Arc;

    #[repr(C)]
    struct CGColor {
        _private: [u8; 0],
    }

    // SAFETY: CGColorRef is `^{CGColor=}` in Objective-C method signatures.
    unsafe impl RefEncode for CGColor {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGColorCreateSRGB(red: f64, green: f64, blue: f64, alpha: f64) -> *mut CGColor;
        fn CGColorRelease(color: *mut CGColor);
    }

    // CAConstraintAttribute values.
    const MIN_X: i32 = 0;
    const WIDTH: i32 = 3;
    const MIN_Y: i32 = 4;
    const HEIGHT: i32 = 7;

    struct Tile {
        window: *mut AnyObject,
        /// The window's clipped root layer.
        frame: *mut AnyObject,
        /// The wall-sized layer inside it, showing the picture.
        picture: *mut AnyObject,
        player: Option<PlayerLayer>,
        column: u8,
        row: u8,
    }

    /// The open wall's windows. Main thread only.
    pub struct Wall {
        grid: Grid,
        tiles: Vec<Tile>,
        layer: Arc<SharedLayer>,
        showing: Option<Picture>,
    }

    fn ns_string(text: &str) -> *mut AnyObject {
        let text = std::ffi::CString::new(text).unwrap_or_default();
        // SAFETY: a NUL-terminated UTF-8 string; the result is autoreleased.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    fn set_black(layer: *mut AnyObject) {
        // SAFETY: a live layer; the color is copied by the layer.
        unsafe {
            let black = CGColorCreateSRGB(0., 0., 0., 1.);
            let _: () = msg_send![layer, setBackgroundColor: black.cast_const()];
            CGColorRelease(black);
        }
    }

    impl Wall {
        /// Opens the windows over the screen with the key window, in a grid
        /// at the picture's `aspect` ratio, without taking keyboard focus
        /// from the player.
        pub fn open(grid: Grid, aspect: f64, layer: Arc<SharedLayer>) -> Result<Self> {
            autoreleasepool(|_| {
                // SAFETY: AppKit and Core Animation on the main thread; every
                // object made here is retained and released in Drop.
                unsafe {
                    let screen: *mut AnyObject = msg_send![class!(NSScreen), mainScreen];
                    ensure!(!screen.is_null(), "No screen to show the wall on");
                    let visible: CGRect = msg_send![screen, visibleFrame];
                    // A titled window's title bar, from AppKit itself.
                    let probe = CGRect {
                        origin: CGPoint { x: 0., y: 0. },
                        size: CGSize {
                            width: 100.,
                            height: 100.,
                        },
                    };
                    let framed: CGRect = msg_send![
                        class!(NSWindow),
                        frameRectForContentRect: probe,
                        styleMask: STYLE
                    ];
                    let title_height = framed.size.height - probe.size.height;
                    let rects = layout(
                        grid,
                        aspect,
                        (visible.size.width, visible.size.height),
                        title_height,
                    );
                    let total = rects.len();
                    let mut tiles = Vec::with_capacity(total);
                    for (index, rect) in rects.into_iter().enumerate() {
                        let (column, row) = grid.place(index);
                        // Cocoa's screen coordinates grow upward.
                        let content = CGRect {
                            origin: CGPoint {
                                x: visible.origin.x + rect.x,
                                y: visible.origin.y + visible.size.height - rect.y - rect.height,
                            },
                            size: CGSize {
                                width: rect.width,
                                height: rect.height,
                            },
                        };
                        let window: *mut AnyObject = msg_send![class!(NSWindow), alloc];
                        let window: *mut AnyObject = msg_send![
                            window,
                            initWithContentRect: content,
                            styleMask: STYLE,
                            backing: 2usize,
                            defer: false
                        ];
                        ensure!(!window.is_null(), "Could not open a video wall window");
                        let _: () = msg_send![window, setReleasedWhenClosed: false];
                        let title = trf("Video Wall {0} of {1}", &[&(index + 1), &total]);
                        let _: () = msg_send![window, setTitle: ns_string(&title)];
                        let black: *mut AnyObject = msg_send![class!(NSColor), blackColor];
                        let _: () = msg_send![window, setBackgroundColor: black];
                        let frame: *mut AnyObject = msg_send![class!(CALayer), new];
                        set_black(frame);
                        let _: () = msg_send![frame, setMasksToBounds: true];
                        let manager: *mut AnyObject =
                            msg_send![class!(CAConstraintLayoutManager), layoutManager];
                        let _: () = msg_send![frame, setLayoutManager: manager];
                        let view: *mut AnyObject = msg_send![window, contentView];
                        // The layer first, then wantsLayer: a layer-hosting view.
                        let _: () = msg_send![view, setLayer: frame];
                        let _: () = msg_send![view, setWantsLayer: true];
                        let _: () =
                            msg_send![window, orderFront: std::ptr::null_mut::<AnyObject>()];
                        tiles.push(Tile {
                            window,
                            frame,
                            picture: std::ptr::null_mut(),
                            player: None,
                            column,
                            row,
                        });
                    }
                    // The whole picture, letterboxed, in the player meanwhile.
                    layer.set_aspect_fit(true);
                    Ok(Self {
                        grid,
                        tiles,
                        layer,
                        showing: None,
                    })
                }
            })
        }

        pub fn grid(&self) -> Grid {
            self.grid
        }

        /// Shows `picture` in every window, replacing what they showed.
        pub fn show(&mut self, picture: Picture) {
            if self.showing == Some(picture) {
                return;
            }
            self.clear_pictures();
            autoreleasepool(|_| {
                // SAFETY: live layers on the main thread, changed inside one
                // transaction; each picture layer is retained until cleared.
                unsafe {
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    for tile in &mut self.tiles {
                        let layer: *mut AnyObject = match picture {
                            Picture::Surface => {
                                let layer: *mut AnyObject = msg_send![class!(CALayer), new];
                                let _: () =
                                    msg_send![layer, setContentsGravity: ns_string("resize")];
                                set_black(layer);
                                layer
                            }
                            Picture::Player(player) => {
                                let player = PlayerLayer::new(player as *mut AnyObject);
                                let layer = player.root();
                                tile.player = Some(player);
                                layer
                            }
                        };
                        let columns = f64::from(self.grid.columns);
                        let rows = f64::from(self.grid.rows);
                        // Wall-sized, offset so this window's part shows; the
                        // layer's y axis grows upward, so the top row is
                        // offset furthest down.
                        let up = rows - 1. - f64::from(tile.row);
                        for (attribute, source, scale) in [
                            (WIDTH, WIDTH, columns),
                            (HEIGHT, HEIGHT, rows),
                            (MIN_X, WIDTH, -f64::from(tile.column)),
                            (MIN_Y, HEIGHT, -up),
                        ] {
                            let constraint: *mut AnyObject = msg_send![
                                class!(CAConstraint),
                                constraintWithAttribute: attribute,
                                relativeTo: ns_string("superlayer"),
                                attribute: source,
                                scale: scale,
                                offset: 0.0f64
                            ];
                            let _: () = msg_send![layer, addConstraint: constraint];
                        }
                        let _: () = msg_send![tile.frame, addSublayer: layer];
                        let _: () = msg_send![tile.frame, setNeedsLayout];
                        tile.picture = layer;
                        if picture == Picture::Surface {
                            self.layer.add_mirror(layer);
                        }
                    }
                    let _: () = msg_send![transaction, commit];
                }
            });
            self.showing = Some(picture);
        }

        pub fn place_player(&self, video: VideoSize, geometry: Geometry) {
            for tile in &self.tiles {
                if let Some(player) = &tile.player {
                    // SAFETY: the tile owns a live window.
                    let scale: f64 = unsafe { msg_send![tile.window, backingScaleFactor] };
                    player.place_in_tile(scale, video, geometry);
                }
            }
        }

        fn clear_pictures(&mut self) {
            autoreleasepool(|_| {
                // SAFETY: picture layers retained by `show`, released once.
                unsafe {
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    for tile in &mut self.tiles {
                        if tile.picture.is_null() {
                            continue;
                        }
                        if tile.player.take().is_none() {
                            self.layer.remove_mirror(tile.picture);
                            let _: () = msg_send![tile.picture, removeFromSuperlayer];
                            let _: () = msg_send![tile.picture, release];
                        }
                        tile.picture = std::ptr::null_mut();
                    }
                    let _: () = msg_send![transaction, commit];
                }
            });
            self.showing = None;
        }

        /// Whether someone closed one of the windows, which ends the wall.
        pub fn closed_by_user(&self) -> bool {
            self.tiles.iter().any(|tile| {
                // SAFETY: live windows on the main thread.
                unsafe {
                    let visible: bool = msg_send![tile.window, isVisible];
                    let minimized: bool = msg_send![tile.window, isMiniaturized];
                    !visible && !minimized
                }
            })
        }

        /// The physical size libmpv should draw at for every window to get
        /// full detail: the first window's backing size, times the grid.
        pub fn target(&self) -> (u32, u32) {
            let Some(tile) = self.tiles.first() else {
                return (0, 0);
            };
            // SAFETY: live window and view on the main thread.
            let (size, scale) = unsafe {
                let view: *mut AnyObject = msg_send![tile.window, contentView];
                let bounds: CGRect = msg_send![view, bounds];
                let scale: f64 = msg_send![tile.window, backingScaleFactor];
                (bounds.size, scale)
            };
            let width = size.width * scale * f64::from(self.grid.columns);
            let height = size.height * scale * f64::from(self.grid.rows);
            // IOSurfaces top out at 16384; stay well inside, keeping shape.
            let fit = (8192. / width.max(1.)).min(8192. / height.max(1.)).min(1.);
            (
                (width * fit).round().max(1.) as u32,
                (height * fit).round().max(1.) as u32,
            )
        }
    }

    // A titled, closable, minimizable, resizable window.
    const STYLE: usize = 1 | 2 | 4 | 8;

    impl Drop for Wall {
        fn drop(&mut self) {
            self.clear_pictures();
            self.layer.set_aspect_fit(false);
            autoreleasepool(|_| {
                // SAFETY: windows and layers made in `open`, released once.
                unsafe {
                    for tile in &self.tiles {
                        let _: () =
                            msg_send![tile.window, orderOut: std::ptr::null_mut::<AnyObject>()];
                        let _: () = msg_send![tile.window, close];
                        let _: () = msg_send![tile.window, release];
                        let _: () = msg_send![tile.frame, release];
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_run_left_to_right_then_down() {
        let grid = Grid::new(3, 2);
        assert_eq!(grid.tiles(), 6);
        assert_eq!(grid.place(0), (0, 0));
        assert_eq!(grid.place(2), (2, 0));
        assert_eq!(grid.place(3), (0, 1));
        assert_eq!(grid.place(5), (2, 1));
    }

    #[test]
    fn the_wall_keeps_the_picture_shape_and_fits_the_area() {
        let rects = layout(Grid::new(2, 2), 16. / 9., (1440., 875.), 28.);
        assert_eq!(rects.len(), 4);
        // Same size tiles, side by side, with a title bar between rows.
        assert!(rects.iter().all(|r| r.width == rects[0].width));
        assert_eq!(rects[1].x, rects[0].x + rects[0].width);
        assert_eq!(rects[2].y, rects[0].y + rects[0].height + 28.);
        let wall = (rects[0].width * 2., rects[0].height * 2.);
        assert!((wall.0 / wall.1 - 16. / 9.).abs() < 0.01, "{wall:?}");
        // Inside the area, centred.
        let right = rects[1].x + rects[1].width;
        let bottom = rects[3].y + rects[3].height;
        assert!(rects[0].x >= 0. && right <= 1440.);
        assert!(rects[0].y >= 28. && bottom <= 875.);
        assert!((rects[0].x - (1440. - right)).abs() <= 1.);
    }

    #[test]
    fn a_tall_area_fits_by_width_and_odd_aspects_fall_back() {
        let rects = layout(Grid::new(3, 3), 2.39, (800., 1200.), 28.);
        let width = rects[2].x + rects[2].width - rects[0].x;
        assert!((width - 720.).abs() <= 2., "{width}");
        let fallback = layout(Grid::new(2, 1), f64::NAN, (1600., 1000.), 28.);
        let wall = (fallback[0].width * 2., fallback[0].height);
        assert!((wall.0 / wall.1 - 16. / 9.).abs() < 0.01);
    }
}
