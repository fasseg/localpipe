//! Motion for work without a known end.

use std::f32::consts::TAU;
use std::time::Duration;

use iced::time::Instant;
use iced::widget::canvas::{self, Canvas, Event, Frame, Geometry, LineCap, Path, Stroke, path};
use iced::{Color, Element, Length, Point, Radians, Rectangle, Renderer, Size, Theme, mouse};

use crate::theme::color;

const FRAME: Duration = Duration::from_millis(33);

#[derive(Clone, Copy)]
enum Busy {
    Spinner(Color),
    Bar,
}

pub fn spinner<'a, Message: 'a>(size: f32, color: Color) -> Element<'a, Message> {
    Canvas::new(Busy::Spinner(color)).width(size).height(size).into()
}

pub fn busy_bar<'a, Message: 'a>() -> Element<'a, Message> {
    Canvas::new(Busy::Bar).width(Length::Fill).height(super::BAR_HEIGHT).into()
}

pub struct Clock {
    start: Instant,
    now: Instant,
}

impl Default for Clock {
    fn default() -> Self {
        let now = Instant::now();
        Self { start: now, now }
    }
}

impl<Message> canvas::Program<Message> for Busy {
    type State = Clock;

    fn update(
        &self,
        clock: &mut Clock,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let Event::Window(iced::window::Event::RedrawRequested(now)) = event else { return None };
        clock.now = *now;
        Some(canvas::Action::request_redraw_at(*now + FRAME))
    }

    fn draw(
        &self,
        clock: &Clock,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let seconds = clock.now.saturating_duration_since(clock.start).as_secs_f32();
        let mut frame = Frame::new(renderer, bounds.size());
        match self {
            Self::Spinner(color) => {
                let width = (bounds.width / 9.0).max(1.6);
                let radius = (bounds.width - width) / 2.0;
                let ring = Stroke::default().with_width(width).with_line_cap(LineCap::Round);
                frame.stroke(
                    &Path::circle(frame.center(), radius),
                    ring.with_color(color.scale_alpha(0.25)),
                );
                let start = seconds * TAU * 0.9;
                let arc = Path::new(|path| {
                    path.arc(path::Arc {
                        center: frame.center(),
                        radius,
                        start_angle: Radians(start),
                        end_angle: Radians(start + TAU * 0.28),
                    });
                });
                frame.stroke(&arc, ring.with_color(*color));
            }
            Self::Bar => {
                let track = Path::rounded_rectangle(
                    Point::ORIGIN,
                    bounds.size(),
                    (bounds.height / 2.0).into(),
                );
                frame.fill(&track, color::OUTLINE);
                let length = bounds.width * 0.3;
                let travel = (0.5 - 0.5 * (seconds * 1.6 + 1.0).cos()) * (bounds.width - length);
                let bar = Path::rounded_rectangle(
                    Point::new(travel, 0.0),
                    Size::new(length, bounds.height),
                    (bounds.height / 2.0).into(),
                );
                frame.fill(&bar, color::ACCENT);
            }
        }
        vec![frame.into_geometry()]
    }
}
