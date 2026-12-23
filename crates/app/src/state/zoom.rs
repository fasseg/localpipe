//! Which part of a picture is visible, independent of the size of the area that shows it.

use iced::{Point, Rectangle, Size, Vector};

const MAX: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    /// 1 shows the whole picture.
    pub factor: f32,
    /// The point of the picture in the middle of the area, as fractions.
    pub centre: (f32, f32),
}

impl Default for Zoom {
    fn default() -> Self {
        Self { factor: 1.0, centre: (0.5, 0.5) }
    }
}

/// How much a picture is scaled to fit completely. Small ones are not enlarged.
pub fn fit(natural: Size, area: Size) -> f32 {
    (area.width / natural.width).min(area.height / natural.height).clamp(0.001, 1.0)
}

impl Zoom {
    pub fn is_fit(&self) -> bool {
        self.factor <= 1.001
    }

    /// Where the picture is drawn.
    pub fn place(&self, natural: Size, area: Rectangle) -> Rectangle {
        let size = natural * (fit(natural, area.size()) * self.factor);
        let along = |start: f32, room: f32, length: f32, centre: f32| {
            if length <= room {
                start + (room - length) / 2.0
            } else {
                let low = start + room - length;
                (start + room / 2.0 - centre * length).clamp(low, start)
            }
        };
        Rectangle::new(
            Point::new(
                along(area.x, area.width, size.width, self.centre.0),
                along(area.y, area.height, size.height, self.centre.1),
            ),
            size,
        )
    }

    /// Moves the centre to where [`Zoom::place`] can show it, so that panning reacts at once
    /// after the edge was reached.
    fn settled(self, natural: Size, area: Rectangle) -> Self {
        let place = self.place(natural, area);
        let middle = area.center();
        Self {
            centre: ((middle.x - place.x) / place.width, (middle.y - place.y) / place.height),
            ..self
        }
    }

    /// Zooms while the point below `at` stays where it is.
    pub fn zoomed(self, by: f32, at: Point, natural: Size, area: Rectangle) -> Self {
        let factor = (self.factor * by).clamp(1.0, MAX);
        let place = self.place(natural, area);
        let point = ((at.x - place.x) / place.width, (at.y - place.y) / place.height);
        let size = natural * (fit(natural, area.size()) * factor);
        let middle = area.center();
        let centre =
            (point.0 - (at.x - middle.x) / size.width, point.1 - (at.y - middle.y) / size.height);
        Self { factor, centre }.settled(natural, area)
    }

    pub fn moved(self, by: Vector, natural: Size, area: Rectangle) -> Self {
        let place = self.place(natural, area);
        let centre = (self.centre.0 - by.x / place.width, self.centre.1 - by.y / place.height);
        Self { centre, ..self }.settled(natural, area)
    }

    /// One step with the buttons or keys, around the middle.
    pub fn stepped(self, inwards: bool) -> Self {
        let by = if inwards { 1.4 } else { 1.0 / 1.4 };
        let factor = (self.factor * by).clamp(1.0, MAX);
        // Below this the step would leave a tiny rest that nobody asked for.
        if factor < 1.05 { Self::default() } else { Self { factor, ..self } }
    }

    /// Between the whole picture and its real size.
    pub fn toggled(self, at: Point, natural: Size, area: Rectangle) -> Self {
        if !self.is_fit() {
            return Self::default();
        }
        let real = (1.0 / fit(natural, area.size())).max(2.0);
        self.zoomed(real, at, natural, area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NATURAL: Size = Size::new(2000.0, 1000.0);
    const AREA: Rectangle = Rectangle { x: 100.0, y: 50.0, width: 1000.0, height: 800.0 };

    #[test]
    fn zooming_keeps_the_point_below_the_pointer() {
        let at = Point::new(300.0, 420.0);
        let mut zoom = Zoom::default();
        let under = |zoom: Zoom| {
            let place = zoom.place(NATURAL, AREA);
            ((at.x - place.x) / place.width, (at.y - place.y) / place.height)
        };
        let start = under(zoom);
        for _ in 0..8 {
            zoom = zoom.zoomed(1.3, at, NATURAL, AREA);
        }
        let end = under(zoom);
        assert!((start.0 - end.0).abs() < 0.02, "{start:?} {end:?}");
        for _ in 0..20 {
            zoom = zoom.zoomed(0.7, at, NATURAL, AREA);
        }
        assert!(zoom.is_fit());
        assert_eq!(zoom.place(NATURAL, AREA), Zoom::default().place(NATURAL, AREA));
    }

    #[test]
    fn the_picture_never_leaves_the_area() {
        let zoom = Zoom { factor: 4.0, ..Zoom::default() };
        let far = zoom.moved(Vector::new(9_999.0, -9_999.0), NATURAL, AREA);
        let place = far.place(NATURAL, AREA);
        assert_eq!(place.x, AREA.x);
        assert!((place.y + place.height - AREA.y - AREA.height).abs() < 0.1);
        // The way back starts immediately.
        let back = far.moved(Vector::new(-10.0, 0.0), NATURAL, AREA).place(NATURAL, AREA);
        assert!((back.x - (AREA.x - 10.0)).abs() < 0.1, "{back:?}");
    }

    #[test]
    fn small_pictures_are_not_enlarged_by_default() {
        let place = Zoom::default().place(Size::new(200.0, 100.0), AREA);
        assert_eq!(place.size(), Size::new(200.0, 100.0));
    }
}
