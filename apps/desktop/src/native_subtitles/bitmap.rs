//! Positioned subtitle images in the coordinate space of the subtitle plane.

use std::sync::Arc;

/// How a subtitle plane maps onto the picture, following libmpv.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    /// libass drew it at the picture's size, already scaled and placed.
    Rendered,
    /// DVD subpictures stretch to the picture.
    Stretch,
    /// Blu-ray graphics keep their aspect: the plane takes the picture's
    /// height and is centered, except on SD video, where they stretch.
    Height,
}

#[derive(Clone, Debug)]
pub struct Bitmap {
    pub plane: (u32, u32),
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub fit: Fit,
    /// Premultiplied BGRA, `width * 4` bytes a row, as Core Animation
    /// takes it without conversion.
    pub pixels: Arc<Vec<u8>>,
}

impl PartialEq for Bitmap {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.pixels, &other.pixels)
    }
}

impl Bitmap {
    pub fn new(
        plane: (u32, u32),
        rect: (u32, u32, u32, u32),
        fit: Fit,
        bgra: Vec<u8>,
    ) -> Option<Self> {
        let (x, y, width, height) = rect;
        (width > 0 && height > 0 && bgra.len() == width as usize * height as usize * 4).then(|| {
            Self {
                plane,
                x,
                y,
                width,
                height,
                fit,
                pixels: Arc::new(bgra),
            }
        })
    }
}

pub fn premultiply(color: [u8; 3], alpha: u8) -> [u8; 4] {
    let [b, g, r] = color.map(|channel| scale(channel, alpha));
    [b, g, r, alpha]
}

pub fn scale(channel: u8, alpha: u8) -> u8 {
    ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8
}

pub fn over(dst: &mut [u8], src: [u8; 4]) {
    let inverse = 255 - src[3];
    for (dst, src) in dst.iter_mut().zip(src) {
        *dst = src + scale(*dst, inverse);
    }
}

/// A state change replaces the display, including explicit clears. A packet
/// may also supply an expiry even when no separate clear packet was muxed.
pub struct Change {
    pub start: f64,
    pub end: Option<f64>,
    pub picture: Option<Picture>,
}

pub enum Picture {
    Pgs(super::pgs::Picture),
    VobSub(super::vobsub::Picture),
    Dvb(super::dvb::Picture),
}

impl Picture {
    fn render(&self) -> Vec<Bitmap> {
        match self {
            Self::Pgs(picture) => picture.render(),
            Self::VobSub(picture) => picture.render().into_iter().collect(),
            Self::Dvb(picture) => picture.render(),
        }
    }
}

#[derive(Default)]
pub struct Timeline {
    changes: Vec<Change>,
    visible: Option<(usize, Vec<Bitmap>)>,
}

impl Timeline {
    pub fn extend(&mut self, changes: Vec<Change>) {
        let mut previous = self.changes.last().map(|change| change.start);
        let ordered = changes.iter().all(|change| {
            let ordered = previous.is_none_or(|start| start <= change.start);
            previous = Some(change.start);
            ordered
        });
        self.changes.extend(changes);
        if !ordered {
            self.changes.sort_by(|a, b| a.start.total_cmp(&b.start));
            self.visible = None;
        }
    }

    /// The images shown at `time`, decoded only when the display set
    /// changes, and when the display next changes.
    pub fn at(&mut self, time: f64) -> (Vec<Bitmap>, Option<f64>) {
        let following = self.changes.partition_point(|change| change.start <= time);
        let mut next = self.changes.get(following).map(|change| change.start);
        let Some(index) = following.checked_sub(1) else {
            return (Vec::new(), next);
        };
        let current = &self.changes[index];
        if let Some(end) = current.end {
            if end <= time {
                return (Vec::new(), next);
            }
            next = Some(next.map_or(end, |next| next.min(end)));
        }
        if !self
            .visible
            .as_ref()
            .is_some_and(|(active, _)| *active == index)
        {
            let images = current
                .picture
                .as_ref()
                .map(Picture::render)
                .unwrap_or_default();
            self.visible = Some((index, images));
        }
        (
            self.visible
                .as_ref()
                .map(|(_, images)| images.clone())
                .unwrap_or_default(),
            next,
        )
    }
}
