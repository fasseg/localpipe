//! A picture that fills its place and is cut off at the edges.
//!
//! iced has `ContentFit::Cover`, but its software renderer draws the parts that stick out.

use iced::advanced::widget::{Tree, Widget};
use iced::advanced::{Layout, Renderer as _, image, layout, mouse, renderer};
use iced::{ContentFit, Element, Fill, Length, Point, Rectangle, Renderer, Size, Theme, Vector};

use crate::state::images::Picture;
use crate::theme::radius;

pub struct Cover {
    handle: image::Handle,
}

impl Cover {
    pub fn new(picture: &Picture) -> Self {
        Self { handle: picture.handle.clone() }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Cover {
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Fill, Fill)
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(visible) = bounds.intersection(viewport) else { return };
        let Some(natural) = image::Renderer::measure_image(renderer, &self.handle) else { return };
        let natural = Size::new(natural.width as f32, natural.height as f32);
        let size = ContentFit::Cover.fit(natural, bounds.size());
        let corner = bounds.center() - Vector::new(size.width / 2.0, size.height / 2.0);
        let place = Rectangle::new(Point::new(corner.x, corner.y), size);
        let mut picture = image::Image::new(&self.handle).snap(true);
        picture.border_radius = radius::S.into();
        renderer.with_layer(visible, |renderer| {
            image::Renderer::draw_image(renderer, picture, place, bounds);
        });
    }
}

impl<'a, Message: 'a> From<Cover> for Element<'a, Message> {
    fn from(cover: Cover) -> Self {
        Self::new(cover)
    }
}
