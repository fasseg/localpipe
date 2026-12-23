//! Small drawings of building pieces.

use std::f32::consts::PI;

use iced::widget::canvas::{self, Canvas, Frame, Geometry, Path, path};
use iced::{Color, Element, Point, Radians, Rectangle, Renderer, Size, Theme, mouse};
use lp_core::material::Piece;

const SIZE: Size = Size::new(32.0, 24.0);

struct Drawing {
    piece: Piece,
    color: Color,
}

pub fn drawing<'a, Message: 'a>(piece: Piece, color: Color) -> Element<'a, Message> {
    Canvas::new(Drawing { piece, color }).width(SIZE.width).height(SIZE.height).into()
}

impl<Message> canvas::Program<Message> for Drawing {
    type State = ();

    fn draw(
        &self,
        (): &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.fill(&shape(self.piece), self.color);
        vec![frame.into_geometry()]
    }
}

/// Seen from the front, or from the side if that says more.
fn shape(piece: Piece) -> Path {
    let block = |x, y, width, height| Path::rectangle(Point::new(x, y), Size::new(width, height));
    match piece {
        Piece::Wall => block(4.0, 1.0, 24.0, 22.0),
        Piece::HalfWall => block(10.0, 1.0, 12.0, 22.0),
        Piece::Post => block(13.0, 1.0, 6.0, 22.0),
        Piece::Doorway => {
            outline(&[(4, 23), (4, 1), (28, 1), (28, 23), (21, 23), (21, 8), (11, 8), (11, 23)])
        }
        Piece::Archway => Path::new(|path| {
            path.move_to(Point::new(10.0, 23.0));
            for (x, y) in [(4.0, 23.0), (4.0, 1.0), (28.0, 1.0), (28.0, 23.0), (22.0, 23.0)] {
                path.line_to(Point::new(x, y));
            }
            path.line_to(Point::new(22.0, 12.0));
            path.ellipse(path::arc::Elliptical {
                center: Point::new(16.0, 12.0),
                radii: iced::Vector::new(6.0, 6.0),
                rotation: Radians(0.0),
                start_angle: Radians(0.0),
                end_angle: Radians(-PI),
            });
            path.line_to(Point::new(10.0, 23.0));
            path.close();
        }),
        Piece::Window => Path::new(|path| {
            for (x, y, width, height) in [
                (4.0, 1.0, 24.0, 5.0),
                (4.0, 15.0, 24.0, 8.0),
                (4.0, 6.0, 7.0, 9.0),
                (21.0, 6.0, 7.0, 9.0),
            ] {
                path.rectangle(Point::new(x, y), Size::new(width, height));
            }
        }),
        Piece::Floor => outline(&[(1, 19), (9, 9), (31, 9), (23, 19)]),
        Piece::Stairs => outline(&[
            (3, 23),
            (3, 18),
            (9, 18),
            (9, 13),
            (16, 13),
            (16, 7),
            (22, 7),
            (22, 2),
            (29, 2),
            (29, 23),
        ]),
        Piece::Ramp => outline(&[(3, 23), (29, 3), (29, 23)]),
    }
}

fn outline(corners: &[(u8, u8)]) -> Path {
    Path::new(|path| {
        for (index, (x, y)) in corners.iter().enumerate() {
            let point = Point::new(f32::from(*x), f32::from(*y));
            if index == 0 { path.move_to(point) } else { path.line_to(point) }
        }
        path.close();
    })
}
