//! The area to repaint. It is kept in small tiles, so that a brush stroke only touches a few of
//! them and an undo step only holds on to the tiles that changed.

use std::path::PathBuf;
use std::sync::Arc;

use iced::advanced::image::Handle;
use image::GrayImage;
use image::imageops::FilterType;

use crate::theme::color;

pub const TILE: u32 = 128;
/// Longer side of the mask while painting. Fine enough for a soft edge on any picture.
const MAX_SIDE: u32 = 1024;
const MAX_UNDO: usize = 60;
const OPACITY: f32 = 0.6;
pub const BRUSH: std::ops::RangeInclusive<u32> = 1..=100;
const DEFAULT_BRUSH: u32 = 30;

#[derive(Debug, Clone)]
pub enum Message {
    /// Positions are fractions of the picture.
    Begin {
        at: (f32, f32),
        erase: bool,
    },
    Move((f32, f32)),
    End,
    Brush(u32),
    /// Makes the brush larger or smaller by a few steps.
    Grow(i32),
    Eraser(bool),
    Undo,
    Redo,
    Clear,
    Invert,
}

pub struct Tile {
    /// Position and size on the mask.
    pub at: (u32, u32),
    pub size: (u32, u32),
    alpha: Vec<u8>,
    /// `None` if nothing in it is painted.
    pub overlay: Option<Handle>,
}

type Tiles = Vec<Arc<Tile>>;

pub struct Mask {
    /// Size of the picture that it belongs to.
    picture: (u32, u32),
    size: (u32, u32),
    columns: u32,
    tiles: Tiles,
    undo: Vec<Tiles>,
    redo: Vec<Tiles>,
    pub brush: u32,
    pub eraser: bool,
    /// Whether the current stroke erases, and where it was last.
    stroke: Option<(bool, (f32, f32))>,
    /// Changes with every edit, so that an old file is not used for a new mask.
    pub revision: u64,
    /// The file that holds the current state, relative to the library.
    pub saved: Option<PathBuf>,
}

impl Tile {
    fn new(at: (u32, u32), size: (u32, u32), alpha: Vec<u8>) -> Arc<Self> {
        let painted = alpha.iter().any(|a| *a > 0);
        let overlay = painted.then(|| {
            let [r, g, b, _] = color::ACCENT.into_rgba8();
            let pixels: Vec<u8> =
                alpha.iter().flat_map(|a| [r, g, b, (f32::from(*a) * OPACITY) as u8]).collect();
            Handle::from_rgba(size.0, size.1, pixels)
        });
        Arc::new(Self { at, size, alpha, overlay })
    }
}

impl Mask {
    pub fn new(picture: (u32, u32)) -> Self {
        let longest = picture.0.max(picture.1).max(1);
        let scale = (f64::from(MAX_SIDE) / f64::from(longest)).min(1.0);
        let side = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
        let size = (side(picture.0), side(picture.1));
        let columns = size.0.div_ceil(TILE);
        let tiles = (0..columns * size.1.div_ceil(TILE))
            .map(|index| {
                let at = (index % columns * TILE, index / columns * TILE);
                let extent = (TILE.min(size.0 - at.0), TILE.min(size.1 - at.1));
                Tile::new(at, extent, vec![0; (extent.0 * extent.1) as usize])
            })
            .collect();
        Self {
            picture,
            size,
            columns,
            tiles,
            undo: Vec::new(),
            redo: Vec::new(),
            brush: DEFAULT_BRUSH,
            eraser: false,
            stroke: None,
            revision: 0,
            saved: None,
        }
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Begin { at, erase } => {
                let erase = erase || self.eraser;
                self.remember();
                self.stroke = Some((erase, at));
                self.line(at, at, erase);
            }
            Message::Move(to) => {
                if let Some((erase, from)) = self.stroke {
                    self.stroke = Some((erase, to));
                    self.line(from, to, erase);
                }
            }
            Message::End => self.stroke = None,
            Message::Brush(size) => self.brush = size.clamp(*BRUSH.start(), *BRUSH.end()),
            Message::Grow(steps) => {
                // Small brushes need finer steps than large ones.
                let step = (self.brush as i32 / 8).max(1) * steps;
                let size = self.brush as i32 + step;
                self.brush = size.clamp(*BRUSH.start() as i32, *BRUSH.end() as i32) as u32;
            }
            Message::Eraser(on) => self.eraser = on,
            // The list must not change under a stroke that is still being painted.
            Message::Undo | Message::Redo if self.stroke.is_some() => {}
            Message::Undo => {
                if let Some(tiles) = self.undo.pop() {
                    self.redo.push(std::mem::replace(&mut self.tiles, tiles));
                    self.changed();
                }
            }
            Message::Redo => {
                if let Some(tiles) = self.redo.pop() {
                    self.undo.push(std::mem::replace(&mut self.tiles, tiles));
                    self.changed();
                }
            }
            Message::Clear => self.replace_all(|_| 0),
            Message::Invert => self.replace_all(|alpha| 255 - alpha),
        }
    }

    fn changed(&mut self) {
        self.revision += 1;
        self.saved = None;
    }

    fn remember(&mut self) {
        if self.undo.len() == MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(self.tiles.clone());
        self.redo.clear();
        self.changed();
    }

    fn replace_all(&mut self, change: impl Fn(u8) -> u8) {
        self.stroke = None;
        self.remember();
        for tile in &mut self.tiles {
            let alpha = tile.alpha.iter().map(|a| change(*a)).collect();
            *tile = Tile::new(tile.at, tile.size, alpha);
        }
    }

    /// Radius of the brush as a fraction of the picture's longer side.
    pub fn radius(&self) -> f32 {
        0.004 + 0.2 * (self.brush as f32 / 100.0).powf(1.5)
    }

    /// Paints everything closer than the brush radius to the line between two points.
    fn line(&mut self, from: (f32, f32), to: (f32, f32), erase: bool) {
        let (width, height) = (self.size.0 as f32, self.size.1 as f32);
        let radius = self.radius() * width.max(height);
        let a = (from.0 * width, from.1 * height);
        let b = (to.0 * width, to.1 * height);
        let reach = radius + 1.0;
        let first = |low: f32| ((low - reach).max(0.0) as u32) / TILE;
        let last = |high: f32| ((high + reach).max(0.0) as u32) / TILE;
        let rows = self.tiles.len() as u32 / self.columns;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = (dx * dx + dy * dy).max(1e-6);

        for row in first(a.1.min(b.1))..=last(a.1.max(b.1)).min(rows - 1) {
            for column in first(a.0.min(b.0))..=last(a.0.max(b.0)).min(self.columns - 1) {
                let tile = &mut self.tiles[(row * self.columns + column) as usize];
                let mut alpha = tile.alpha.clone();
                let mut touched = false;
                for (index, value) in alpha.iter_mut().enumerate() {
                    let index = index as u32;
                    let x = (tile.at.0 + index % tile.size.0) as f32 + 0.5;
                    let y = (tile.at.1 + index / tile.size.0) as f32 + 0.5;
                    let along = (((x - a.0) * dx + (y - a.1) * dy) / length).clamp(0.0, 1.0);
                    let distance = (x - a.0 - along * dx).hypot(y - a.1 - along * dy);
                    let cover = ((radius - distance + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                    let new = if erase { (*value).min(255 - cover) } else { (*value).max(cover) };
                    touched |= new != *value;
                    *value = new;
                }
                if touched {
                    *tile = Tile::new(tile.at, tile.size, alpha);
                }
            }
        }
    }

    pub fn tiles(&self) -> impl Iterator<Item = &Tile> {
        self.tiles.iter().map(Arc::as_ref)
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.iter().all(|tile| tile.overlay.is_none())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// A cheap copy that can be turned into a file on another thread.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot { picture: self.picture, size: self.size, tiles: self.tiles.clone() }
    }

    /// Takes over a mask from a file. This is not an edit, so the file stays valid.
    pub fn restore(&mut self, image: &GrayImage) {
        let (width, height) = self.size;
        let image = image::imageops::resize(image, width, height, FilterType::Triangle);
        for tile in &mut self.tiles {
            let (left, top) = tile.at;
            let alpha = (0..tile.size.0 * tile.size.1)
                .map(|i| image.get_pixel(left + i % tile.size.0, top + i / tile.size.0).0[0])
                .collect();
            *tile = Tile::new(tile.at, tile.size, alpha);
        }
    }
}

#[derive(Clone)]
pub struct Snapshot {
    picture: (u32, u32),
    size: (u32, u32),
    tiles: Tiles,
}

impl Snapshot {
    /// White where the picture is repainted, black where it is kept, in the picture's own size.
    pub fn image(&self) -> GrayImage {
        let mut image = GrayImage::new(self.size.0, self.size.1);
        for tile in &self.tiles {
            for (index, alpha) in tile.alpha.iter().enumerate() {
                let index = index as u32;
                let (x, y) = (tile.at.0 + index % tile.size.0, tile.at.1 + index / tile.size.0);
                image.put_pixel(x, y, image::Luma([*alpha]));
            }
        }
        if self.size == self.picture {
            return image;
        }
        image::imageops::resize(&image, self.picture.0, self.picture.1, FilterType::Triangle)
    }
}

impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        self.picture == other.picture
            && self.tiles.len() == other.tiles.len()
            && self.tiles.iter().zip(&other.tiles).all(|(a, b)| a.alpha == b.alpha)
    }
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Snapshot({:?})", self.picture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(mask: &Mask, x: f32, y: f32) -> u8 {
        let image = mask.snapshot().image();
        let (width, height) = image.dimensions();
        image.get_pixel((x * width as f32) as u32, (y * height as f32) as u32).0[0]
    }

    fn stroke(mask: &mut Mask, points: &[(f32, f32)], erase: bool) {
        mask.update(Message::Begin { at: points[0], erase });
        for point in &points[1..] {
            mask.update(Message::Move(*point));
        }
        mask.update(Message::End);
    }

    #[test]
    fn strokes_paint_and_erase_without_gaps() {
        let mut mask = Mask::new((1200, 800));
        assert!(mask.is_empty());
        stroke(&mut mask, &[(0.1, 0.5), (0.9, 0.5)], false);
        for x in [0.1, 0.3, 0.5, 0.7, 0.9] {
            assert_eq!(value(&mask, x, 0.5), 255, "{x}");
        }
        assert_eq!(value(&mask, 0.5, 0.05), 0);
        stroke(&mut mask, &[(0.5, 0.5)], true);
        assert_eq!((value(&mask, 0.5, 0.5), value(&mask, 0.1, 0.5)), (0, 255));
        // Leaving the picture is normal while painting its edge.
        stroke(&mut mask, &[(-0.2, -0.3), (1.4, 1.2)], false);
        assert_eq!(value(&mask, 0.999, 0.83), 255);
    }

    #[test]
    fn every_change_can_be_undone_and_repeated() {
        let mut mask = Mask::new((640, 480));
        stroke(&mut mask, &[(0.2, 0.2)], false);
        let first = mask.snapshot();
        mask.update(Message::Invert);
        assert_eq!((value(&mask, 0.2, 0.2), value(&mask, 0.9, 0.9)), (0, 255));
        let inverted = mask.snapshot();
        mask.update(Message::Clear);
        assert!(mask.is_empty());
        mask.update(Message::Undo);
        assert_eq!(mask.snapshot(), inverted);
        mask.update(Message::Undo);
        assert_eq!(mask.snapshot(), first);
        mask.update(Message::Redo);
        assert_eq!(mask.snapshot(), inverted);
        mask.update(Message::Undo);
        mask.update(Message::Undo);
        assert!(mask.is_empty() && !mask.can_undo());
        stroke(&mut mask, &[(0.5, 0.5)], false);
        assert!(!mask.can_redo(), "a new stroke ends the redo list");
    }

    #[test]
    fn a_stroke_only_replaces_the_tiles_it_touches() {
        let mut mask = Mask::new((1024, 1024));
        mask.update(Message::Brush(5));
        let before = mask.tiles.clone();
        stroke(&mut mask, &[(0.5, 0.5), (0.52, 0.5)], false);
        let changed = before.iter().zip(&mask.tiles).filter(|(a, b)| !Arc::ptr_eq(a, b)).count();
        assert!((1..=4).contains(&changed), "{changed}");
    }

    #[test]
    fn a_saved_mask_has_the_size_of_the_picture_and_can_be_loaded() {
        let mut mask = Mask::new((2000, 1000));
        stroke(&mut mask, &[(0.3, 0.4), (0.6, 0.6)], false);
        let image = mask.snapshot().image();
        assert_eq!(image.dimensions(), (2000, 1000));
        let mut other = Mask::new((2000, 1000));
        other.saved = Some("inputs/a.png".into());
        other.restore(&image);
        assert_eq!((value(&other, 0.3, 0.4), value(&other, 0.9, 0.1)), (255, 0));
        assert!(other.saved.is_some());
        other.update(Message::Invert);
        assert!(other.saved.is_none(), "an edit needs a new file");
    }

    #[test]
    fn the_brush_stays_in_its_range() {
        let mut mask = Mask::new((100, 100));
        for _ in 0..80 {
            mask.update(Message::Grow(1));
        }
        assert_eq!(mask.brush, 100);
        for _ in 0..200 {
            mask.update(Message::Grow(-1));
        }
        assert_eq!(mask.brush, 1);
    }
}
